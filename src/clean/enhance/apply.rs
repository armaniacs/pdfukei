//! Layer 2 page execution: shared job context, hayro render session, per-page
//! render→RGB→dewarp→post-dewarp Layer 1→super-res→encode pipeline, and PDF
//! page replacement/GC orchestration.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

use hayro::RenderCache;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Pages;
use lopdf::{Document, ObjectId};

use crate::cancel::check_cancel;
use crate::clean::super_res::SuperResBackend;
use crate::geometry::{PdfRect, Rotation};
use crate::panic_guard::{WorkerPanic, catch_worker_panic, resume_worker_panic};
use crate::pixel::rgba_premul_to_rgb_on_white;
use crate::render_session::{page_at, parse_pdf_for_render, render_page_scaled};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::filters::{
    classify_color, darken_ink_rgb_impl, darken_ink_rgb_in_place,
    darken_ink_rgb_in_place_with_protection, despeckle_rgb_in_place, enhance_text_rgb_impl,
    enhance_text_rgb_in_place, integrated_enhance_dark_gain_scale, rgb_to_luma, sauvola_dark_mask,
    whiten_and_darken_ink_rgb_in_place, whiten_and_darken_ink_rgb_in_place_with_protection,
    whiten_rgb_in_place, whiten_rgb_in_place_with_protection,
};
use super::post_dewarp::apply_post_dewarp_layer1_rgb;
use super::{
    InkContrastOutcome, Layer2RasterPlan, Layer2RenderPlan, clamp_long_side_to_pixels,
    estimate_native_dpi, layer2_clean_report, push_pass_through_layer2_dto,
    push_skipped_layer2_dto,
};
use crate::clean::compose::unified_target_size_for_layout;
use crate::clean::dewarp::{
    CylindricalDewarpModel, DewarpStatus, ResolvedPageDewarp, dewarp_rgb_catmull_rom,
};
use crate::clean::encode::{
    EncodedPageImage, encode_ccitt_g4, encode_jpeg_gray, encode_jpeg_rgb, replace_page_with_image,
};
use crate::clean::protect::{
    FigureProtectionEstimator, FigureProtectionMap, SignalFigureProtectionEstimator,
};
use crate::clean::{
    CleanMode, CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, ColorClass,
    PageCleanModeOverride,
};

/// Bound page-level super-resolution workers to avoid memory spikes and contention.
///
/// Stage 1 benchmarks (16 pages, `doc-restoration 0.4.1`) measured 1.62x speedup at
/// 2 workers (`threads: 0`, 1544 MiB RSS) vs diminishing efficiency and 2.15-2.30 GiB
/// RSS at 3-4 workers. Speculative runs stay at 1 worker so they never starve foreground work.
pub(crate) fn super_res_page_workers(
    available_parallelism: usize,
    total_raster_pages: usize,
    speculative: bool,
) -> usize {
    if speculative || total_raster_pages <= 1 {
        1
    } else if available_parallelism >= 4 {
        2
    } else {
        1
    }
}

/// Shared argument context for one Layer 2 run (production or preview).
pub(super) struct Layer2Job<'a> {
    pub(super) indices: &'a [usize],
    pub(super) clean: &'a CleanOptions,
    pub(super) single_kept: &'a [bool],
    pub(super) resolved_dewarp: &'a BTreeMap<usize, ResolvedPageDewarp>,
    pub(super) cancel: Option<&'a AtomicBool>,
    pub(super) super_res_backend: Option<&'a dyn SuperResBackend>,
    pub(super) use_super_res_render_budget: bool,
    pub(super) on_page: Option<&'a dyn Fn(usize, usize)>,
    pub(super) speculative: bool,
}

/// `Copy + Sync` slice of [`Layer2Job`] passed to page workers without `on_page`.
#[derive(Clone, Copy)]
struct Layer2WorkerContext<'a> {
    clean: &'a CleanOptions,
    single_kept: &'a [bool],
    resolved_dewarp: &'a BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&'a AtomicBool>,
    super_res_backend: Option<&'a dyn SuperResBackend>,
}

impl<'a> Layer2Job<'a> {
    fn worker_context(&self) -> Layer2WorkerContext<'a> {
        Layer2WorkerContext {
            clean: self.clean,
            single_kept: self.single_kept,
            resolved_dewarp: self.resolved_dewarp,
            cancel: self.cancel,
            super_res_backend: self.super_res_backend,
        }
    }
}

/// Per-page inputs for [`Layer2PageSession::process_page`].
struct Layer2PageRequest {
    idx: usize,
    out_num: usize,
    disp_w: f64,
    disp_h: f64,
    render_plan: Layer2RenderPlan,
    unified_canvas: Option<(f64, f64)>,
}

/// Result of one rendered/encoded Layer 2 page, ready for PDF replacement.
#[derive(Debug)]
struct Layer2ProcessedPage {
    disp_w: f64,
    disp_h: f64,
    dewarp_status: Option<DewarpStatus>,
    skew_deg: f64,
    content_box: Option<[f64; 4]>,
    encoded: EncodedLayer2Page,
}

/// Mutable RGB page buffer plus its current display geometry in PDF points.
struct PageRaster {
    rgb: Vec<u8>,
    width: u32,
    height: u32,
    disp_w: f64,
    disp_h: f64,
}

#[derive(Debug)]
struct EncodedLayer2Page {
    encoded: EncodedPageImage,
    effective_mode: CleanMode,
    color_class: ColorClass,
    ink_black_point: Option<u8>,
    ink_applied: Option<bool>,
    figure_protected_ratio: Option<f64>,
}

/// Self-contained encoder input produced after the parallel filter stage.
/// Sending this to the encoder worker lets JPEG/CCITT encoding overlap with
/// rendering and filtering of the next page on the main pipeline.
enum Layer2EncodeInput {
    JpegGray {
        gray: Vec<u8>,
        width: u32,
        height: u32,
    },
    JpegRgb {
        rgb: Vec<u8>,
        width: u32,
        height: u32,
    },
    Ccitt {
        dark: Vec<bool>,
        width: u32,
        height: u32,
    },
}

/// Page prepared by render → dewarp/Layer 1/super-res → pixel filters, with
/// metadata retained until the encoder returns.
struct PreparedLayer2Page {
    disp_w: f64,
    disp_h: f64,
    dewarp_status: Option<DewarpStatus>,
    skew_deg: f64,
    content_box: Option<[f64; 4]>,
    color_class: ColorClass,
    effective_mode: CleanMode,
    ink_black_point: Option<u8>,
    ink_applied: Option<bool>,
    figure_protected_ratio: Option<f64>,
    encode_input: Layer2EncodeInput,
}

/// One hayro render session over the serialized split PDF, reused across pages.
struct Layer2PageSession<'a> {
    pdf: &'a Pdf,
    pages: &'a Pages<'a>,
    cache: RenderCache<'a>,
}

impl<'a> Layer2PageSession<'a> {
    fn new(pdf: &'a Pdf) -> Self {
        let pages: &'a Pages<'a> = pdf.pages();
        Self {
            pdf,
            pages,
            cache: RenderCache::new(),
        }
    }

    /// Render one output page through `hayro` into an upright RGB buffer.
    fn render_page(&self, request: &Layer2PageRequest) -> Result<PageRaster> {
        debug_assert_eq!(self.pdf.pages().len(), self.pages.len());
        let page = page_at(self.pages, request.idx)?;
        let pixmap = render_page_scaled(page, &self.cache, request.render_plan.render_scale)?;
        let width = u32::from(pixmap.width());
        let height = u32::from(pixmap.height());
        if width == 0 || height == 0 {
            return Err(PdfukeiError::CleanEncode(format!(
                "output page {} rendered to an empty image",
                request.out_num
            )));
        }
        let rgb = rgba_premul_to_rgb_on_white(pixmap.data_as_u8_slice(), width, height).into_raw();
        drop(pixmap);
        Ok(PageRaster {
            rgb,
            width,
            height,
            disp_w: request.disp_w,
            disp_h: request.disp_h,
        })
    }

    #[cfg(test)]
    fn process_page(
        &self,
        job: &Layer2Job<'_>,
        request: Layer2PageRequest,
    ) -> Result<Layer2ProcessedPage> {
        let raster = self.render_page(&request)?;
        process_rendered_page(raster, job.worker_context(), &request)
    }
}

/// Pure CPU/inference half of one Layer 2 page (shared by serial and parallel paths).
fn process_rendered_page(
    raster: PageRaster,
    ctx: Layer2WorkerContext<'_>,
    request: &Layer2PageRequest,
) -> Result<Layer2ProcessedPage> {
    let prepared = prepare_rendered_page(raster, ctx, request)?;
    encode_prepared_layer2_page(prepared)
}

/// Render-side transforms and parallel pixel filters for one page, leaving
/// only the serial image encoding for [`encode_prepared_layer2_page`].
fn prepare_rendered_page(
    mut raster: PageRaster,
    ctx: Layer2WorkerContext<'_>,
    request: &Layer2PageRequest,
) -> Result<PreparedLayer2Page> {
    let resolved = ctx.resolved_dewarp.get(&request.out_num);
    let dewarp_applied = resolved.is_some_and(ResolvedPageDewarp::has_applied_mesh);
    let dewarp_status = apply_dewarp_to_rgb(
        &mut raster,
        resolved,
        dewarp_applied,
        request.render_plan.max_in_long_side,
        ctx.cancel,
    )?;

    let (skew_deg, content_box) =
        if dewarp_status == Some(DewarpStatus::Applied) && ctx.clean.is_layer1_enabled() {
            apply_post_dewarp_layer1_rgb(
                &mut raster.rgb,
                &mut raster.width,
                &mut raster.height,
                &mut raster.disp_w,
                &mut raster.disp_h,
                request.render_plan.target_dpi,
                ctx.clean,
                request.out_num,
                ctx.single_kept[request.idx],
                request.unified_canvas,
            )
        } else {
            (0.0, None)
        };

    if ctx.clean.super_res
        && let Some(backend) = ctx.super_res_backend
    {
        apply_super_res_to_page(&mut raster, ctx.clean, backend, ctx.cancel)?;
    }
    prepare_layer2_page_encoding(
        raster,
        ctx.clean,
        request.out_num,
        request.render_plan.target_dpi,
        dewarp_status,
        skew_deg,
        content_box,
    )
}

/// Serialize a prepared page into the final compressed image stream. Runs on
/// the dedicated encoder worker in the serial pipeline.
fn encode_prepared_layer2_page(prepared: PreparedLayer2Page) -> Result<Layer2ProcessedPage> {
    let PreparedLayer2Page {
        disp_w,
        disp_h,
        dewarp_status,
        skew_deg,
        content_box,
        color_class,
        effective_mode,
        ink_black_point,
        ink_applied,
        figure_protected_ratio,
        encode_input,
    } = prepared;
    let encoded = match encode_input {
        Layer2EncodeInput::JpegGray {
            gray,
            width,
            height,
        } => encode_jpeg_gray(&gray, width, height)?,
        Layer2EncodeInput::JpegRgb { rgb, width, height } => encode_jpeg_rgb(&rgb, width, height)?,
        Layer2EncodeInput::Ccitt {
            dark,
            width,
            height,
        } => encode_ccitt_g4(&dark, width, height)?,
    };
    Ok(Layer2ProcessedPage {
        disp_w,
        disp_h,
        dewarp_status,
        skew_deg,
        content_box,
        encoded: EncodedLayer2Page {
            encoded,
            effective_mode,
            color_class,
            ink_black_point,
            ink_applied,
            figure_protected_ratio,
        },
    })
}

pub(super) fn apply_layer2_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    plan: Layer2RasterPlan,
    job: &Layer2Job<'_>,
) -> Result<CleanReport> {
    let avail = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let workers = super_res_page_workers(avail, plan.total_raster_pages, job.speculative);
    if job.clean.super_res && job.super_res_backend.is_some() && workers > 1 {
        return apply_layer2_pages_parallel(doc, output_layout, plan, job, workers);
    }
    apply_layer2_pages_serial(doc, output_layout, plan, job)
}

/// Shared Layer 2 slot plan: the ordered commit slots and the raster requests
/// to execute (each paired with its slot position for the `pending` buffer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer2Slot {
    Skipped { idx: usize, reason: CleanSkipReason },
    PassThrough { idx: usize },
    Raster { idx: usize },
}

struct Layer2SlotPlan {
    slots: Vec<Layer2Slot>,
    requests: Vec<(usize, Layer2PageRequest)>,
}

/// Build the ordered Layer 2 slot plan shared by serial and parallel execution:
/// unified canvas computation, skip/pass-through classification, render budget
/// and per-page render requests live here only.
fn build_layer2_slots(
    doc: &Document,
    output_layout: &[OutputPageLayout],
    ordered_page_ids: &[ObjectId],
    job: &Layer2Job<'_>,
    skip_reasons: &[Option<CleanSkipReason>],
) -> Result<Layer2SlotPlan> {
    let indices = job.indices;
    let clean = job.clean;
    let resolved_dewarp = job.resolved_dewarp;
    let unified_canvas = if clean.is_layer1_enabled() && clean.unify_margins {
        Some(unified_target_size_for_layout(
            doc,
            output_layout,
            ordered_page_ids,
            job.single_kept,
            clean,
        )?)
    } else {
        None
    };

    // Build the ordered page plan up front so DTO/commit/progress order stays
    // slot-ordered even while rendering and encoding run asynchronously.
    let mut slots = Vec::with_capacity(indices.len());
    let mut requests = Vec::with_capacity(indices.len());
    for (slot_pos, (&idx, &skip)) in indices.iter().zip(skip_reasons.iter()).enumerate() {
        check_cancel(job.cancel)?;
        let layout = &output_layout[idx];
        let out_num = layout.output_page_number;
        let page_id = ordered_page_ids[idx];
        let resolved = resolved_dewarp.get(&out_num);
        let dewarp_applied = resolved.is_some_and(ResolvedPageDewarp::has_applied_mesh);

        if let Some(reason) = skip {
            slots.push(Layer2Slot::Skipped { idx, reason });
            continue;
        }
        if !dewarp_applied && !clean.page_needs_layer2_without_dewarp(out_num) {
            slots.push(Layer2Slot::PassThrough { idx });
            continue;
        }

        let (disp_w, disp_h) = layout.crop_box.display_size(layout.rotation);
        let max_side_pt = disp_w.max(disp_h);
        let native_dpi = estimate_native_dpi(doc, page_id, max_side_pt);
        let render_plan = Layer2RenderPlan::compute(
            f64::from(clean.dpi),
            native_dpi,
            max_side_pt,
            job.use_super_res_render_budget,
        );
        requests.push((
            slot_pos,
            Layer2PageRequest {
                idx,
                out_num,
                disp_w,
                disp_h,
                render_plan,
                unified_canvas,
            },
        ));
        slots.push(Layer2Slot::Raster { idx });
    }
    Ok(Layer2SlotPlan { slots, requests })
}

/// Serialize the split PDF once before Layer 2 whitespace replacement.
fn serialize_layer2_split_pdf(doc: &mut Document) -> Result<Vec<u8>> {
    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for Layer 2 whitening: {e}"
        ))
    })?;
    Ok(pdf_bytes)
}

/// Drop objects that became unreachable after page replacement. Runs only on
/// successful pipelines and only when at least one page was replaced.
fn collect_layer2_gc(doc: &mut Document, reachable_before: &HashSet<ObjectId>, any_replaced: bool) {
    if any_replaced {
        let reachable_after = crate::redact::reachable_objects(doc);
        for id in reachable_before.difference(&reachable_after) {
            doc.objects.remove(id);
        }
    }
}

struct Layer2FlushContext<'a> {
    doc: &'a mut Document,
    output_layout: &'a mut [OutputPageLayout],
    ordered_page_ids: &'a [ObjectId],
    resolved_dewarp: &'a BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&'a AtomicBool>,
    slots: &'a [Layer2Slot],
}

struct Layer2FlushState {
    dto_pages: Vec<CleanPageDto>,
    warnings: Vec<String>,
    any_replaced: bool,
    next_slot: usize,
    processed_raster_pages: usize,
}

impl Layer2FlushState {
    fn new(capacity: usize) -> Self {
        Self {
            dto_pages: Vec::with_capacity(capacity),
            warnings: Vec::new(),
            any_replaced: false,
            next_slot: 0,
            processed_raster_pages: 0,
        }
    }
}

/// Commit completed Layer 2 slots in strict slot order, shared by serial and
/// parallel strategies. Skipped/PassThrough slots commit immediately; a Raster
/// slot commits only once its result is present in `pending`, otherwise the
/// loop stops at `next_slot` until the caller supplies it.
///
/// Progress callback semantics intentionally differ by execution strategy and
/// must not be unified:
/// - serial passes `progress = Some((on_page, total))`, so `on_page` fires only
///   for Raster slots, in commit (slot) order, after PDF replacement;
/// - parallel passes `progress = None` and reports progress from its receive
///   loop in completion order (once per completed raster page) instead.
///
/// `on_raster_commit` lets the parallel strategy return one pipeline credit
/// after each committed raster page; serial passes `None`.
type Layer2CommitProgress<'a> = (&'a dyn Fn(usize, usize), usize);

fn flush_layer2_slots(
    ctx: &mut Layer2FlushContext<'_>,
    state: &mut Layer2FlushState,
    pending: &mut BTreeMap<usize, Result<Layer2ProcessedPage>>,
    progress: Option<Layer2CommitProgress<'_>>,
    mut on_raster_commit: Option<&mut dyn FnMut()>,
) -> Result<()> {
    while state.next_slot < ctx.slots.len() {
        match &ctx.slots[state.next_slot] {
            Layer2Slot::Skipped { idx, reason } => {
                let layout = &ctx.output_layout[*idx];
                let resolved = ctx.resolved_dewarp.get(&layout.output_page_number);
                push_skipped_layer2_dto(
                    &mut state.dto_pages,
                    &mut state.warnings,
                    layout,
                    *reason,
                    resolved,
                );
                state.next_slot += 1;
            }
            Layer2Slot::PassThrough { idx } => {
                let layout = &ctx.output_layout[*idx];
                let resolved = ctx.resolved_dewarp.get(&layout.output_page_number);
                push_pass_through_layer2_dto(&mut state.dto_pages, layout, resolved);
                state.next_slot += 1;
            }
            Layer2Slot::Raster { idx } => {
                let Some(result) = pending.remove(&state.next_slot) else {
                    break;
                };
                check_cancel(ctx.cancel)?;
                let processed = result?;
                let page_id = ctx.ordered_page_ids[*idx];
                replace_page_with_image(
                    ctx.doc,
                    page_id,
                    processed.disp_w,
                    processed.disp_h,
                    &processed.encoded.encoded,
                )?;
                let layout = &mut ctx.output_layout[*idx];
                update_layout_after_replace(layout, processed.disp_w, processed.disp_h);
                state.any_replaced = true;
                state.processed_raster_pages += 1;
                if let Some((cb, total)) = progress {
                    cb(state.processed_raster_pages, total);
                }
                let resolved = ctx.resolved_dewarp.get(&layout.output_page_number);
                state
                    .dto_pages
                    .push(processed_page_dto(layout, resolved, &processed));
                state.next_slot += 1;
                if let Some(callback) = on_raster_commit.as_deref_mut() {
                    callback();
                }
            }
        }
    }
    Ok(())
}

/// Serial strategy adapter: commit-order progress callback, no pipeline credit.
#[allow(clippy::too_many_arguments)]
fn flush_serial_layer2_slots(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    ordered_page_ids: &[ObjectId],
    job: &Layer2Job<'_>,
    slots: &[Layer2Slot],
    total_raster_pages: usize,
    state: &mut Layer2FlushState,
    pending: &mut BTreeMap<usize, Result<Layer2ProcessedPage>>,
) -> Result<()> {
    let mut ctx = Layer2FlushContext {
        doc,
        output_layout,
        ordered_page_ids,
        resolved_dewarp: job.resolved_dewarp,
        cancel: job.cancel,
        slots,
    };
    flush_layer2_slots(
        &mut ctx,
        state,
        pending,
        job.on_page.map(|cb| (cb, total_raster_pages)),
        None,
    )
}

fn apply_layer2_pages_serial(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    plan: Layer2RasterPlan,
    job: &Layer2Job<'_>,
) -> Result<CleanReport> {
    let Layer2RasterPlan {
        ordered_page_ids,
        skip_reasons,
        total_raster_pages,
    } = plan;
    let indices_len = job.indices.len();
    let worker_ctx = job.worker_context();
    let Layer2SlotPlan { slots, requests } =
        build_layer2_slots(doc, output_layout, &ordered_page_ids, job, &skip_reasons)?;

    let reachable_before = crate::redact::reachable_objects(doc);
    let pdf_bytes = Arc::new(serialize_layer2_split_pdf(doc)?);
    let mut state = Layer2FlushState::new(indices_len);
    let mut pending: BTreeMap<usize, Result<Layer2ProcessedPage>> = BTreeMap::new();

    // Dedicated renderer worker: hayro rendering of page N+1 overlaps with
    // parallel pixel filtering of page N on the main worker. A buffered
    // channel (depth 1) lets the renderer run one page further ahead so a
    // slow page's render does not stall the filter stage's next recv.
    let request_count = requests.len();
    let (render_tx, render_rx) =
        mpsc::sync_channel::<(usize, Result<(Layer2PageRequest, PageRaster)>)>(1);
    let cancel = job.cancel;

    // Scoped threads: if the main thread returns early or unwinds, the local
    // channel endpoints are dropped (closing both channels) before the scope
    // joins the workers, so no handle is detached and no worker blocks forever.
    let (pipeline_outcome, collect_outcome) = std::thread::scope(|scope| {
        let renderer = std::thread::Builder::new()
            .name("pdfukei-layer2-renderer".to_string())
            .spawn_scoped(scope, move || {
                run_serial_renderer(cancel, requests, pdf_bytes, render_tx)
            })
            .map_err(|e| {
                PdfukeiError::CleanEncode(format!("Failed to start Layer 2 renderer worker: {e}"))
            })?;

        // Dedicated encoder workers: serial JPEG/CCITT encoding of page N overlaps
        // with rendering of page N+1 and filtering of page N. Two workers keep
        // encoding off the critical path for fast-filter workloads such as
        // `--despeckle`, where the encode stage dominates per-page time.
        const LAYER2_ENCODE_WORKERS: usize = 2;
        let (encode_tx, encode_rx) = mpsc::sync_channel::<(usize, PreparedLayer2Page)>(1);
        let (result_tx, result_rx) = mpsc::channel::<(usize, Result<Layer2ProcessedPage>)>();
        let shared_encode_rx = Arc::new(Mutex::new(encode_rx));
        let mut encoders = Vec::with_capacity(LAYER2_ENCODE_WORKERS);
        for worker_index in 0..LAYER2_ENCODE_WORKERS {
            let rx = Arc::clone(&shared_encode_rx);
            let tx = result_tx.clone();
            let encoder = std::thread::Builder::new()
                .name(format!("pdfukei-layer2-encoder-{worker_index}"))
                .spawn_scoped(scope, move || run_encoder_worker(cancel, rx, tx));
            match encoder {
                Ok(handle) => encoders.push(handle),
                Err(err) => {
                    // Close both channels so already-running workers can exit,
                    // then join them before reporting the spawn failure.
                    drop(encode_tx);
                    drop(shared_encode_rx);
                    drop(render_rx);
                    for handle in encoders {
                        let _ = handle.join();
                    }
                    let _ = renderer.join();
                    return Err(PdfukeiError::CleanEncode(format!(
                        "Failed to start Layer 2 encoder worker: {err}"
                    )));
                }
            }
        }
        // The collect loop below ends when every sender is gone; the main
        // thread's copy of `result_tx` must not keep the channel open.
        drop(result_tx);

        let pipeline_outcome: Result<()> = (|| -> Result<()> {
            check_cancel(job.cancel)?;
            for _ in 0..request_count {
                check_cancel(job.cancel)?;
                let (slot_pos, render_result) = render_rx.recv().map_err(|_| {
                    PdfukeiError::CleanEncode(
                        "Layer 2 renderer worker stopped unexpectedly".to_string(),
                    )
                })?;
                let (request, raster) = render_result?;
                check_cancel(job.cancel)?;
                let prepared = prepare_rendered_page(raster, worker_ctx, &request)?;
                check_cancel(job.cancel)?;
                encode_tx.send((slot_pos, prepared)).map_err(|_| {
                    PdfukeiError::CleanEncode(
                        "Layer 2 encoder worker stopped unexpectedly".to_string(),
                    )
                })?;
                while let Ok((pos, result)) = result_rx.try_recv() {
                    pending.insert(pos, result);
                }
                flush_serial_layer2_slots(
                    doc,
                    output_layout,
                    &ordered_page_ids,
                    job,
                    &slots,
                    total_raster_pages,
                    &mut state,
                    &mut pending,
                )?;
            }
            Ok(())
        })();

        drop(encode_tx);
        drop(render_rx);

        let collect_outcome: Result<()> = if pipeline_outcome.is_ok() {
            (|| -> Result<()> {
                for (pos, result) in result_rx {
                    pending.insert(pos, result);
                }
                flush_serial_layer2_slots(
                    doc,
                    output_layout,
                    &ordered_page_ids,
                    job,
                    &slots,
                    total_raster_pages,
                    &mut state,
                    &mut pending,
                )?;
                if state.next_slot != slots.len() {
                    return Err(PdfukeiError::CleanEncode(format!(
                        "Layer 2 pipeline committed {} of {} pages",
                        state.next_slot,
                        slots.len()
                    )));
                }
                Ok(())
            })()
        } else {
            Ok(())
        };

        join_worker(renderer);
        for encoder in encoders {
            join_worker(encoder);
        }
        Ok::<_, PdfukeiError>((pipeline_outcome, collect_outcome))
    })?;
    pipeline_outcome?;
    collect_outcome?;

    collect_layer2_gc(doc, &reachable_before, state.any_replaced);

    Ok(layer2_clean_report(state.dto_pages, state.warnings))
}

fn run_serial_renderer(
    cancel: Option<&AtomicBool>,
    requests: Vec<(usize, Layer2PageRequest)>,
    pdf_bytes: Arc<Vec<u8>>,
    render_tx: mpsc::SyncSender<(usize, Result<(Layer2PageRequest, PageRaster)>)>,
) -> std::result::Result<(), WorkerPanic> {
    catch_worker_panic(|| {
        if let Err(err) = check_cancel(cancel) {
            if let Some((slot_pos, _)) = requests.first() {
                let _ = render_tx.send((*slot_pos, Err(err)));
            }
            return;
        }
        let pdf =
            match parse_pdf_for_render(pdf_bytes, "split PDF with hayro for Layer 2 whitening") {
                Ok(pdf) => pdf,
                Err(err) => {
                    if let Some((slot_pos, _)) = requests.first() {
                        let _ = render_tx.send((*slot_pos, Err(err)));
                    }
                    return;
                }
            };
        let session = Layer2PageSession::new(&pdf);
        for (slot_pos, request) in requests {
            if let Err(err) = check_cancel(cancel) {
                let _ = render_tx.send((slot_pos, Err(err)));
                break;
            }
            let result = session
                .render_page(&request)
                .map(|raster| (request, raster));
            if let Err(err) = check_cancel(cancel) {
                let _ = render_tx.send((slot_pos, Err(err)));
                break;
            }
            if render_tx.send((slot_pos, result)).is_err() {
                break;
            }
        }
    })
}

fn run_encoder_worker(
    cancel: Option<&AtomicBool>,
    encode_rx: Arc<Mutex<mpsc::Receiver<(usize, PreparedLayer2Page)>>>,
    result_tx: mpsc::Sender<(usize, Result<Layer2ProcessedPage>)>,
) -> std::result::Result<(), WorkerPanic> {
    catch_worker_panic(|| {
        loop {
            // Hold the mutex only while receiving so both workers can encode
            // different pages at the same time.
            let next = {
                let guard = encode_rx.lock().unwrap_or_else(|e| e.into_inner());
                guard.recv()
            };
            let Ok((slot_pos, prepared)) = next else {
                break;
            };
            if let Err(err) = check_cancel(cancel) {
                let _ = result_tx.send((slot_pos, Err(err)));
                break;
            }
            let result = encode_prepared_layer2_page(prepared);
            if result_tx.send((slot_pos, result)).is_err() {
                break;
            }
        }
    })
}

/// Join a worker that wraps its body in [`catch_worker_panic`], re-throwing any
/// captured panic on this thread with the worker's original panic location.
fn join_worker<T>(
    handle: std::thread::ScopedJoinHandle<'_, std::result::Result<T, WorkerPanic>>,
) -> T {
    match handle.join() {
        Ok(Ok(value)) => value,
        Ok(Err(worker_panic)) => resume_worker_panic(worker_panic),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Credit-based backpressure for the parallel super-resolution pipeline.
///
/// Each dispatched raster page consumes one credit, returned only when the
/// main thread commits that page in slot order. Outstanding in-flight work,
/// channel messages, and the main thread's `pending` reorder buffer therefore
/// stay bounded by the credit limit.
struct Layer2ParallelGate {
    aborted: AtomicBool,
    credits_available: Mutex<usize>,
    credit_cv: Condvar,
}

impl Layer2ParallelGate {
    fn new(credits: usize) -> Self {
        Self {
            aborted: AtomicBool::new(false),
            credits_available: Mutex::new(credits),
            credit_cv: Condvar::new(),
        }
    }

    fn abort(&self) {
        self.aborted.store(true, Ordering::Relaxed);
        // Wake a producer blocked on credit acquisition so it can observe abort.
        self.credit_cv.notify_all();
    }

    fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Relaxed)
    }

    /// Wait for one credit. Returns `false` when abort or cancellation was
    /// observed, in which case no credit is consumed.
    fn acquire_credit(&self, cancel: Option<&AtomicBool>) -> bool {
        let mut available = self
            .credits_available
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if self.is_aborted() || check_cancel(cancel).is_err() {
                return false;
            }
            if *available > 0 {
                *available -= 1;
                return true;
            }
            let (guard, _) = self
                .credit_cv
                .wait_timeout(available, Duration::from_millis(5))
                .unwrap_or_else(|e| e.into_inner());
            available = guard;
        }
    }

    fn release_credit(&self) {
        let mut available = self
            .credits_available
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *available += 1;
        self.credit_cv.notify_one();
    }
}

/// Ensure the main thread signals abort and wakes any credit waiter on every
/// exit path (early return or unwind), so the scope can join all workers.
struct AbortOnDrop<'a>(&'a Layer2ParallelGate);

impl Drop for AbortOnDrop<'_> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn layer2_parallel_credit_limit(workers: usize) -> usize {
    workers + 1
}

fn worker_panic_recorded(slot: &Mutex<Option<WorkerPanic>>) -> bool {
    slot.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Parallel strategy adapter: completion-order progress is reported by the
/// receive loop, and each committed raster page returns a pipeline credit.
#[allow(clippy::too_many_arguments)]
fn flush_parallel_layer2_slots(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    ordered_page_ids: &[ObjectId],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
    slots: &[Layer2Slot],
    state: &mut Layer2FlushState,
    pending: &mut BTreeMap<usize, Result<Layer2ProcessedPage>>,
    gate: &Layer2ParallelGate,
) -> Result<()> {
    let mut ctx = Layer2FlushContext {
        doc,
        output_layout,
        ordered_page_ids,
        resolved_dewarp,
        cancel,
        slots,
    };
    let mut release_credit = || gate.release_credit();
    flush_layer2_slots(&mut ctx, state, pending, None, Some(&mut release_credit))
}

/// Bounded producer/worker pipeline for multi-page `--super-res`.
///
/// One scoped `hayro` producer renders pages into `sync_channel(1)`, `workers`
/// threads execute `process_rendered_page` concurrently while keeping `threads: 0`
/// row-parallelism inside `doc-restoration`, and the main thread commits replaced
/// pages and DTOs in strict `0..slots.len()` order via a `BTreeMap` reorder buffer.
fn apply_layer2_pages_parallel(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    plan: Layer2RasterPlan,
    job: &Layer2Job<'_>,
    workers: usize,
) -> Result<CleanReport> {
    let Layer2RasterPlan {
        ordered_page_ids,
        skip_reasons,
        total_raster_pages,
    } = plan;
    let indices_len = job.indices.len();
    let resolved_dewarp = job.resolved_dewarp;
    let Layer2SlotPlan {
        slots,
        requests: raster_queue,
    } = build_layer2_slots(doc, output_layout, &ordered_page_ids, job, &skip_reasons)?;

    check_cancel(job.cancel)?;
    let reachable_before = crate::redact::reachable_objects(doc);
    let pdf_bytes = Arc::new(serialize_layer2_split_pdf(doc)?);

    let mut state = Layer2FlushState::new(indices_len);
    let mut pending: BTreeMap<usize, Result<Layer2ProcessedPage>> = BTreeMap::new();
    let worker_ctx = job.worker_context();

    let credit_limit = layer2_parallel_credit_limit(workers);
    let gate = Layer2ParallelGate::new(credit_limit);
    let worker_panic: Mutex<Option<WorkerPanic>> = Mutex::new(None);

    let outcome: Result<()> = std::thread::scope(|scope| {
        let (work_tx, work_rx) = mpsc::sync_channel::<(usize, Layer2PageRequest, PageRaster)>(1);
        let shared_rx = Arc::new(Mutex::new(work_rx));
        let (res_tx, res_rx) =
            mpsc::sync_channel::<(usize, Result<Layer2ProcessedPage>)>(credit_limit);

        let prod_res_tx = res_tx.clone();
        let prod_gate = &gate;
        let prod_cancel = worker_ctx.cancel;
        scope.spawn(move || {
            if check_cancel(prod_cancel).is_err() {
                return;
            }
            let pdf =
                match parse_pdf_for_render(pdf_bytes, "split PDF with hayro for Layer 2 whitening")
                {
                    Ok(pdf) => pdf,
                    Err(err) => {
                        if let Some((slot_pos, _)) = raster_queue.first() {
                            prod_gate.abort();
                            let _ = prod_res_tx.send((*slot_pos, Err(err)));
                        }
                        return;
                    }
                };
            let session = Layer2PageSession::new(&pdf);
            for (slot_pos, req) in raster_queue {
                if prod_gate.is_aborted() || check_cancel(prod_cancel).is_err() {
                    break;
                }
                if !prod_gate.acquire_credit(prod_cancel) {
                    break;
                }
                if prod_gate.is_aborted() || check_cancel(prod_cancel).is_err() {
                    prod_gate.release_credit();
                    break;
                }
                match session.render_page(&req) {
                    Ok(raster) => {
                        if work_tx.send((slot_pos, req, raster)).is_err() {
                            prod_gate.release_credit();
                            break;
                        }
                    }
                    Err(err) => {
                        prod_gate.abort();
                        let _ = prod_res_tx.send((slot_pos, Err(err)));
                        break;
                    }
                }
            }
        });

        for _ in 0..workers {
            let rx = Arc::clone(&shared_rx);
            let tx = res_tx.clone();
            let worker_gate = &gate;
            let panic_slot = &worker_panic;
            let worker_cancel = worker_ctx.cancel;
            scope.spawn(move || {
                let caught = catch_worker_panic(|| {
                    loop {
                        if worker_gate.is_aborted() {
                            break;
                        }
                        // Release the mutex immediately after receiving so inference runs in parallel.
                        let next = {
                            let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                            guard.recv()
                        };
                        let Ok((slot_pos, req, raster)) = next else {
                            break;
                        };
                        if worker_gate.is_aborted() {
                            break;
                        }
                        if let Err(err) = check_cancel(worker_cancel) {
                            worker_gate.abort();
                            let _ = tx.send((slot_pos, Err(err)));
                            break;
                        }
                        let res = process_rendered_page(raster, worker_ctx, &req);
                        if res.is_err() {
                            worker_gate.abort();
                        }
                        if tx.send((slot_pos, res)).is_err() {
                            break;
                        }
                    }
                });
                if let Err(worker_panic) = caught {
                    worker_gate.abort();
                    let mut slot = panic_slot.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.is_none() {
                        *slot = Some(worker_panic);
                    }
                }
            });
        }

        // Drop main's copies so channels close promptly once producer and workers exit.
        drop(shared_rx);
        drop(res_tx);

        // On any early return or unwind, abort wakes the credit-blocked producer
        // and dropping `res_rx` unblocks worker sends on the bounded result channel.
        let _abort_guard = AbortOnDrop(&gate);
        let mut completed_raster_pages = 0usize;
        while let Ok((slot_pos, res)) = res_rx.recv() {
            if worker_panic_recorded(&worker_panic) {
                break;
            }
            if let Err(err) = check_cancel(job.cancel) {
                gate.abort();
                return Err(err);
            }
            let processed = match res {
                Ok(processed) => processed,
                Err(err) => {
                    gate.abort();
                    return Err(err);
                }
            };
            // Parallel progress is reported in completion (receive) order, once
            // per completed raster page. This intentionally differs from the
            // serial strategy's commit-order callback in `flush_layer2_slots`.
            completed_raster_pages += 1;
            if let Some(cb) = job.on_page {
                cb(completed_raster_pages, total_raster_pages);
            }
            pending.insert(slot_pos, Ok(processed));
            if let Err(err) = flush_parallel_layer2_slots(
                doc,
                output_layout,
                &ordered_page_ids,
                resolved_dewarp,
                job.cancel,
                &slots,
                &mut state,
                &mut pending,
                &gate,
            ) {
                gate.abort();
                return Err(err);
            }
        }
        if worker_panic_recorded(&worker_panic) {
            return Ok(());
        }

        check_cancel(job.cancel)?;
        if completed_raster_pages != total_raster_pages {
            return Err(PdfukeiError::SuperResInference(format!(
                "Parallel super-resolution completed {completed_raster_pages} of {total_raster_pages} pages"
            )));
        }
        flush_parallel_layer2_slots(
            doc,
            output_layout,
            &ordered_page_ids,
            resolved_dewarp,
            job.cancel,
            &slots,
            &mut state,
            &mut pending,
            &gate,
        )
    });
    if let Some(panic) = worker_panic.into_inner().unwrap_or_else(|e| e.into_inner()) {
        resume_worker_panic(panic);
    }
    outcome?;

    collect_layer2_gc(doc, &reachable_before, state.any_replaced);

    Ok(layer2_clean_report(state.dto_pages, state.warnings))
}

fn update_layout_after_replace(layout: &mut OutputPageLayout, disp_w: f64, disp_h: f64) {
    layout.crop_box = PdfRect::new(0.0, 0.0, disp_w, disp_h);
    layout.rotation = Rotation::Deg0;
}

fn processed_page_dto(
    layout: &OutputPageLayout,
    resolved: Option<&ResolvedPageDewarp>,
    processed: &Layer2ProcessedPage,
) -> CleanPageDto {
    CleanPageDto {
        output_page_number: layout.output_page_number,
        source_input_page: layout.source_input_page,
        skew_deg: processed.skew_deg,
        content_box: processed.content_box,
        detected_color_space: Some(processed.encoded.color_class),
        effective_clean_mode: Some(processed.encoded.effective_mode),
        skipped_reason: None,
        dewarp_status: processed.dewarp_status,
        dewarp_curvature: resolved.and_then(|d| d.curvature),
        dewarp_mesh: resolved.and_then(|d| d.mesh.clone()),
        ink_black_point: processed.encoded.ink_black_point,
        ink_applied: processed.encoded.ink_applied,
        figure_protected_ratio: processed.encoded.figure_protected_ratio,
    }
}

fn apply_dewarp_to_rgb(
    page: &mut PageRaster,
    resolved: Option<&ResolvedPageDewarp>,
    dewarp_applied: bool,
    max_in_long_side: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Option<DewarpStatus>> {
    let mut status = resolved.map(|d| d.status);
    if dewarp_applied && let Some(mesh) = resolved.and_then(|d| d.mesh.as_ref()) {
        let model = CylindricalDewarpModel::new(mesh, page.width, page.height)?;
        let (dw, dh) = clamp_long_side_to_pixels(
            (f64::from(page.height) * model.out_aspect_wh).max(1.0),
            f64::from(page.height).max(1.0),
            max_in_long_side,
        );
        let dw = dw as u32;
        let dh = dh as u32;
        let warped = dewarp_rgb_catmull_rom(
            &page.rgb,
            page.width as usize,
            page.height as usize,
            dw as usize,
            dh as usize,
            &model,
            cancel,
        )?;
        page.rgb = warped;
        page.width = dw;
        page.height = dh;
        page.disp_w = page.disp_h * (f64::from(page.width) / f64::from(page.height).max(1.0));
        status = Some(DewarpStatus::Applied);
    }
    Ok(status)
}

fn apply_super_res_to_page(
    page: &mut PageRaster,
    clean: &CleanOptions,
    backend: &dyn SuperResBackend,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    check_cancel(cancel)?;
    let in_w = page.width as usize;
    let in_h = page.height as usize;
    let input_rgb = std::mem::take(&mut page.rgb);
    let (out_rgb, out_w, out_h) =
        backend.upscale_2x_rgb_owned(input_rgb, in_w, in_h, clean.protect_figures)?;
    crate::clean::super_res::validate_upscaled_dimensions(in_w, in_h, out_w, out_h)?;
    let expected_bytes = out_w
        .checked_mul(out_h)
        .and_then(|px| px.checked_mul(3))
        .ok_or_else(|| {
            PdfukeiError::SuperResInference(format!(
                "Super-resolution output dimensions overflow: {out_w}x{out_h}"
            ))
        })?;
    if out_rgb.len() != expected_bytes {
        return Err(PdfukeiError::SuperResInference(format!(
            "Super-resolution RGB buffer mismatch for {out_w}x{out_h} (got {} bytes, expected {expected_bytes})",
            out_rgb.len()
        )));
    }
    page.width = u32::try_from(out_w).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Output width exceeds u32: {out_w}"))
    })?;
    page.height = u32::try_from(out_h).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Output height exceeds u32: {out_h}"))
    })?;
    page.rgb = out_rgb;
    Ok(())
}

fn prepare_layer2_page_encoding(
    mut raster: PageRaster,
    clean: &CleanOptions,
    out_num: usize,
    target_dpi: f64,
    dewarp_status: Option<DewarpStatus>,
    skew_deg: f64,
    content_box: Option<[f64; 4]>,
) -> Result<PreparedLayer2Page> {
    let width = raster.width;
    let height = raster.height;
    let w = width as usize;
    let h = height as usize;
    let effective_dpi = if clean.super_res {
        target_dpi * 2.0
    } else {
        target_dpi
    };
    // `doc-restoration 0.4.3` defaults to `BackgroundPolicy::WhitenPaper`; skip `whiten_rgb_*`
    // when super-resolution is active to prevent double whitening.
    let effective_whiten = clean.whiten && !clean.super_res;
    let enhancement_active = clean.enhance_text && clean.enhance_strength > 0.0;
    let mut rgb = std::mem::take(&mut raster.rgb);
    let protection = build_protection_map(
        &rgb,
        w,
        h,
        clean,
        effective_dpi,
        effective_whiten,
        enhancement_active,
    );
    let protect = protection.as_ref();
    let ink_outcome = apply_whiten_and_ink_filters(
        &mut rgb,
        w,
        h,
        clean,
        effective_whiten,
        enhancement_active,
        protect,
    );
    apply_enhance_and_despeckle_filters(&mut rgb, w, h, clean, effective_dpi, protect, ink_outcome);

    let color_class = classify_color(&rgb);
    let mode = effective_mode_for_page(clean, out_num);
    let (encode_input, effective_mode) = match mode {
        CleanMode::Auto => match color_class {
            ColorClass::Gray => (
                Layer2EncodeInput::JpegGray {
                    gray: rgb_to_luma(&rgb),
                    width,
                    height,
                },
                CleanMode::Gray,
            ),
            ColorClass::Color => (
                Layer2EncodeInput::JpegRgb { rgb, width, height },
                CleanMode::Auto,
            ),
        },
        CleanMode::Gray => (
            Layer2EncodeInput::JpegGray {
                gray: rgb_to_luma(&rgb),
                width,
                height,
            },
            CleanMode::Gray,
        ),
        CleanMode::Mono => (
            Layer2EncodeInput::Ccitt {
                dark: sauvola_dark_mask(&rgb, w, h, effective_dpi),
                width,
                height,
            },
            CleanMode::Mono,
        ),
    };
    Ok(PreparedLayer2Page {
        disp_w: raster.disp_w,
        disp_h: raster.disp_h,
        dewarp_status,
        skew_deg,
        content_box,
        color_class,
        effective_mode,
        ink_black_point: ink_outcome.map(|o| o.black_point),
        ink_applied: ink_outcome.map(|o| o.applied),
        figure_protected_ratio: protection
            .as_ref()
            .map(|m| (m.protected_ratio() * 10_000.0).round() / 10_000.0),
        encode_input,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_protection_map(
    rgb: &[u8],
    width: usize,
    height: usize,
    clean: &CleanOptions,
    effective_dpi: f64,
    effective_whiten: bool,
    enhancement_active: bool,
) -> Option<FigureProtectionMap> {
    if clean.protect_figures && (effective_whiten || clean.darken_ink || enhancement_active) {
        Some(SignalFigureProtectionEstimator.estimate(rgb, width, height, effective_dpi))
    } else {
        None
    }
}

pub(super) fn apply_whiten_and_ink_filters(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    clean: &CleanOptions,
    effective_whiten: bool,
    enhancement_active: bool,
    protect: Option<&FigureProtectionMap>,
) -> Option<InkContrastOutcome> {
    if clean.darken_ink {
        if enhancement_active {
            // Suppress PBI-11's dark-side 3x3 USM when --enhance-text is active:
            // the multi-scale enhancement below replaces it in the same Layer 2
            // RGB pass (no double unsharp mask, single rasterize/encode).
            Some(darken_ink_rgb_impl(
                rgb,
                width,
                height,
                effective_whiten,
                clean.whiten_strength,
                clean.ink_strength,
                protect,
                true,
            ))
        } else if effective_whiten {
            Some(if let Some(map) = protect {
                whiten_and_darken_ink_rgb_in_place_with_protection(
                    rgb,
                    width,
                    height,
                    clean.whiten_strength,
                    clean.ink_strength,
                    map,
                )
            } else {
                whiten_and_darken_ink_rgb_in_place(
                    rgb,
                    width,
                    height,
                    clean.whiten_strength,
                    clean.ink_strength,
                )
            })
        } else if let Some(map) = protect {
            Some(darken_ink_rgb_in_place_with_protection(
                rgb,
                width,
                height,
                clean.ink_strength,
                map,
            ))
        } else {
            Some(darken_ink_rgb_in_place(
                rgb,
                width,
                height,
                clean.ink_strength,
            ))
        }
    } else {
        if effective_whiten {
            if let Some(map) = protect {
                whiten_rgb_in_place_with_protection(rgb, width, height, clean.whiten_strength, map);
            } else {
                whiten_rgb_in_place(rgb, width, height, clean.whiten_strength);
            }
        }
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_enhance_and_despeckle_filters(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    clean: &CleanOptions,
    effective_dpi: f64,
    protect: Option<&FigureProtectionMap>,
    ink_outcome: Option<InkContrastOutcome>,
) {
    if clean.enhance_text && clean.enhance_strength > 0.0 {
        let dark_gain_scale = integrated_enhance_dark_gain_scale(ink_outcome, clean.ink_strength);
        if dark_gain_scale >= 1.0 {
            enhance_text_rgb_in_place(rgb, width, height, clean.enhance_strength, protect);
        } else {
            enhance_text_rgb_impl(
                rgb,
                width,
                height,
                clean.enhance_strength,
                dark_gain_scale,
                protect,
            );
        }
    }
    if clean.despeckle {
        despeckle_rgb_in_place(rgb, width, height, effective_dpi);
    }
}

#[cfg(test)]
pub(super) fn encode_page_image(
    rgb: &[u8],
    width: u32,
    height: u32,
    color_class: ColorClass,
    mode: CleanMode,
    effective_dpi: f64,
) -> Result<(EncodedPageImage, CleanMode)> {
    let w = width as usize;
    let h = height as usize;
    match mode {
        CleanMode::Auto => match color_class {
            ColorClass::Gray => Ok((
                encode_jpeg_gray(&rgb_to_luma(rgb), width, height)?,
                CleanMode::Gray,
            )),
            ColorClass::Color => Ok((encode_jpeg_rgb(rgb, width, height)?, CleanMode::Auto)),
        },
        CleanMode::Gray => Ok((
            encode_jpeg_gray(&rgb_to_luma(rgb), width, height)?,
            CleanMode::Gray,
        )),
        CleanMode::Mono => {
            let dark = sauvola_dark_mask(rgb, w, h, effective_dpi);
            Ok((encode_ccitt_g4(&dark, width, height)?, CleanMode::Mono))
        }
    }
}

fn effective_mode_for_page(clean: &CleanOptions, out_num: usize) -> CleanMode {
    match clean.page_overrides.get(&out_num).and_then(|o| o.mode) {
        Some(PageCleanModeOverride::Auto) => CleanMode::Auto,
        Some(PageCleanModeOverride::Gray) => CleanMode::Gray,
        Some(PageCleanModeOverride::Mono) => CleanMode::Mono,
        Some(PageCleanModeOverride::Off) | None => clean.mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::time::Instant;

    use crate::test_support::{PageSpec, document_with_pages, single_page_document};

    fn session_test_doc() -> Document {
        single_page_document(
            "1.5",
            PageSpec::new(72, 72)
                .media_box(vec![0.into(), 0.0.into(), 72.0.into(), 72.0.into()])
                .content(b"q 0.95 g 0 0 72 72 re f Q\n".to_vec())
                .empty_resources(),
        )
        .0
    }

    fn session_test_layout() -> OutputPageLayout {
        OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 72.0, 72.0),
            rotation: Rotation::Deg0,
        }
    }

    fn session_test_request(idx: usize, plan: Layer2RenderPlan) -> Layer2PageRequest {
        Layer2PageRequest {
            idx,
            out_num: 1,
            disp_w: 72.0,
            disp_h: 72.0,
            render_plan: plan,
            unified_canvas: None,
        }
    }

    struct RecordingSuperRes {
        calls: Mutex<Vec<(usize, usize, bool)>>,
    }

    impl RecordingSuperRes {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl SuperResBackend for RecordingSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.calls
                .lock()
                .unwrap()
                .push((width, height, protect_figures));
            let out_w = width * 2;
            let out_h = height * 2;
            let mut out = vec![0u8; out_w * out_h * 3];
            for y in 0..height {
                for x in 0..width {
                    let src = (y * width + x) * 3;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                            out[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
                        }
                    }
                }
            }
            Ok((out, out_w, out_h))
        }
    }

    struct PanicSuperRes;

    impl SuperResBackend for PanicSuperRes {
        fn upscale_2x_rgb(
            &self,
            _rgb: &[u8],
            _width: usize,
            _height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            panic!("super-res backend must not be called");
        }
    }

    fn render_pdf_bytes(doc: &Document) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut doc = doc.clone();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn session_process_page_renders_encodes_and_updates_layout_dto() {
        let doc = session_test_doc();
        let pdf = Pdf::new(Arc::new(render_pdf_bytes(&doc))).unwrap();
        let session = Layer2PageSession::new(&pdf);
        let clean = CleanOptions {
            dpi: 72.0,
            ..Default::default()
        };
        let single = [true];
        let resolved = BTreeMap::new();
        let job = Layer2Job {
            indices: &[0],
            clean: &clean,
            single_kept: &single,
            resolved_dewarp: &resolved,
            cancel: None,
            super_res_backend: None,
            use_super_res_render_budget: clean.super_res,
            on_page: None,
            speculative: false,
        };
        let plan = Layer2RenderPlan::compute(72.0, None, 72.0, false);
        let mut processed = session
            .process_page(&job, session_test_request(0, plan))
            .unwrap();
        assert_eq!(processed.disp_w, 72.0);
        assert_eq!(processed.disp_h, 72.0);
        assert_eq!(processed.dewarp_status, None);
        assert_eq!(processed.skew_deg, 0.0);
        assert_eq!(processed.content_box, None);
        assert_eq!(processed.encoded.effective_mode, CleanMode::Gray);
        assert_eq!(processed.encoded.color_class, ColorClass::Gray);
        assert_eq!(processed.encoded.encoded.width_px, 72);
        assert_eq!(processed.encoded.encoded.height_px, 72);
        assert_eq!(processed.encoded.encoded.color_space, "DeviceGray");
        assert_eq!(processed.encoded.ink_black_point, None);
        assert_eq!(processed.encoded.ink_applied, None);
        assert_eq!(processed.encoded.figure_protected_ratio, None);

        let mut layout = session_test_layout();
        layout.rotation = Rotation::Deg90;
        layout.crop_box = PdfRect::new(1.0, 2.0, 30.0, 40.0);
        update_layout_after_replace(&mut layout, processed.disp_w, processed.disp_h);
        assert_eq!(layout.crop_box, PdfRect::new(0.0, 0.0, 72.0, 72.0));
        assert_eq!(layout.rotation, Rotation::Deg0);
        let dto = processed_page_dto(&layout, None, &processed);
        assert_eq!(dto.output_page_number, 1);
        assert_eq!(dto.source_input_page, 1);
        assert_eq!(dto.skew_deg, 0.0);
        assert_eq!(dto.content_box, None);
        assert_eq!(dto.effective_clean_mode, Some(CleanMode::Gray));
        assert_eq!(dto.detected_color_space, Some(ColorClass::Gray));
        assert_eq!(dto.skipped_reason, None);
        assert_eq!(dto.dewarp_status, None);
        assert_eq!(dto.dewarp_curvature, None);
        assert_eq!(dto.dewarp_mesh, None);
        assert_eq!(dto.ink_black_point, None);
        assert_eq!(dto.ink_applied, None);
        assert_eq!(dto.figure_protected_ratio, None);

        // Every optional telemetry field maps from the processed page / dewarp.
        processed.dewarp_status = Some(DewarpStatus::Applied);
        processed.skew_deg = -0.75;
        processed.content_box = Some([0.1, 0.2, 0.9, 0.8]);
        processed.encoded.ink_black_point = Some(140);
        processed.encoded.ink_applied = Some(true);
        processed.encoded.figure_protected_ratio = Some(0.125);
        let dewarp =
            ResolvedPageDewarp::applied(crate::clean::dewarp::DewarpMesh::identity(), 0.25);
        let dto = processed_page_dto(&layout, Some(&dewarp), &processed);
        assert_eq!(
            dto,
            CleanPageDto {
                output_page_number: 1,
                source_input_page: 1,
                skew_deg: -0.75,
                content_box: Some([0.1, 0.2, 0.9, 0.8]),
                detected_color_space: Some(ColorClass::Gray),
                effective_clean_mode: Some(CleanMode::Gray),
                skipped_reason: None,
                dewarp_status: Some(DewarpStatus::Applied),
                dewarp_curvature: Some(0.25),
                dewarp_mesh: Some(crate::clean::dewarp::DewarpMesh::identity()),
                ink_black_point: Some(140),
                ink_applied: Some(true),
                figure_protected_ratio: Some(0.125),
            }
        );
    }

    #[test]
    fn session_process_page_rejects_out_of_range_and_cancel_before_super_res() {
        let doc = session_test_doc();
        let pdf = Pdf::new(Arc::new(render_pdf_bytes(&doc))).unwrap();
        let session = Layer2PageSession::new(&pdf);
        let clean = CleanOptions {
            dpi: 72.0,
            super_res: true,
            ..Default::default()
        };
        let resolved = BTreeMap::new();
        let single = [true];

        // Out-of-range page index reports the 1-based requested page and total.
        let job = Layer2Job {
            indices: &[0],
            clean: &clean,
            single_kept: &single,
            resolved_dewarp: &resolved,
            cancel: None,
            super_res_backend: Some(&RecordingSuperRes::new()),
            use_super_res_render_budget: clean.super_res,
            on_page: None,
            speculative: false,
        };
        let plan = Layer2RenderPlan::compute(72.0, None, 72.0, true);
        let err = session
            .process_page(&job, session_test_request(1, plan))
            .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PageOutOfRange { page: 2, total: 1 }),
            "{err:?}"
        );

        // Cancellation is checked before invoking the super-res backend.
        let cancelled = AtomicBool::new(true);
        let job = Layer2Job {
            indices: &[0],
            clean: &clean,
            single_kept: &single,
            resolved_dewarp: &resolved,
            cancel: Some(&cancelled),
            super_res_backend: Some(&PanicSuperRes),
            use_super_res_render_budget: clean.super_res,
            on_page: None,
            speculative: false,
        };
        let err = session
            .process_page(&job, session_test_request(0, plan))
            .unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");

        // Active super-res path doubles pixels and forwards protect_figures.
        let backend = RecordingSuperRes::new();
        let job = Layer2Job {
            indices: &[0],
            clean: &clean,
            single_kept: &single,
            resolved_dewarp: &resolved,
            cancel: None,
            super_res_backend: Some(&backend),
            use_super_res_render_budget: clean.super_res,
            on_page: None,
            speculative: false,
        };
        let processed = session
            .process_page(&job, session_test_request(0, plan))
            .unwrap();
        assert_eq!(*backend.calls.lock().unwrap(), vec![(36, 36, true)]);
        assert_eq!(processed.encoded.encoded.width_px, 72);
        assert_eq!(processed.encoded.encoded.height_px, 72);
    }

    #[test]
    fn helper_effective_mode_and_layout_boundaries() {
        let mut clean = CleanOptions {
            mode: CleanMode::Auto,
            ..Default::default()
        };
        assert_eq!(effective_mode_for_page(&clean, 1), CleanMode::Auto);
        clean.page_overrides.insert(
            1,
            crate::clean::PageCleanOverride {
                mode: Some(PageCleanModeOverride::Gray),
                ..Default::default()
            },
        );
        clean.page_overrides.insert(
            2,
            crate::clean::PageCleanOverride {
                mode: Some(PageCleanModeOverride::Mono),
                ..Default::default()
            },
        );
        clean.page_overrides.insert(
            3,
            crate::clean::PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                ..Default::default()
            },
        );
        clean.page_overrides.insert(
            4,
            crate::clean::PageCleanOverride {
                mode: Some(PageCleanModeOverride::Auto),
                ..Default::default()
            },
        );
        clean.mode = CleanMode::Mono;
        assert_eq!(effective_mode_for_page(&clean, 1), CleanMode::Gray);
        assert_eq!(effective_mode_for_page(&clean, 2), CleanMode::Mono);
        assert_eq!(effective_mode_for_page(&clean, 3), CleanMode::Mono);
        assert_eq!(effective_mode_for_page(&clean, 4), CleanMode::Auto);
        assert_eq!(effective_mode_for_page(&clean, 99), CleanMode::Mono);

        let mut layout = session_test_layout();
        layout.rotation = Rotation::Deg270;
        layout.crop_box = PdfRect::new(5.0, 6.0, 7.0, 8.0);
        update_layout_after_replace(&mut layout, 10.0, 20.0);
        assert_eq!(layout.crop_box, PdfRect::new(0.0, 0.0, 10.0, 20.0));
        assert_eq!(layout.rotation, Rotation::Deg0);
    }

    struct OwnedOnlySuperRes {
        owned_calls: Mutex<usize>,
    }

    impl SuperResBackend for OwnedOnlySuperRes {
        fn upscale_2x_rgb(
            &self,
            _rgb: &[u8],
            _width: usize,
            _height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            panic!("apply_super_res_to_page must call upscale_2x_rgb_owned");
        }

        fn upscale_2x_rgb_owned(
            &self,
            rgb: Vec<u8>,
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            *self.owned_calls.lock().unwrap() += 1;
            let out_w = width * 2;
            let out_h = height * 2;
            let mut out = vec![0u8; out_w * out_h * 3];
            for y in 0..height {
                for x in 0..width {
                    let src = (y * width + x) * 3;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                            out[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
                        }
                    }
                }
            }
            Ok((out, out_w, out_h))
        }
    }

    #[test]
    fn super_res_page_workers_matrix_respects_speculative_pages_and_cores() {
        for avail in [0usize, 1, 2, 3, 4, 8] {
            for pages in [0usize, 1, 2, 6] {
                assert_eq!(
                    super_res_page_workers(avail, pages, true),
                    1,
                    "speculative must stay 1 worker (avail={avail}, pages={pages})"
                );
                let expected = if pages <= 1 || avail < 4 { 1 } else { 2 };
                assert_eq!(
                    super_res_page_workers(avail, pages, false),
                    expected,
                    "foreground avail={avail}, pages={pages}"
                );
            }
        }
    }

    #[test]
    fn apply_super_res_to_page_moves_owned_buffer_without_borrowed_fallback() {
        let mut raster = PageRaster {
            rgb: vec![128u8; 4 * 4 * 3],
            width: 4,
            height: 4,
            disp_w: 4.0,
            disp_h: 4.0,
        };
        let clean = CleanOptions {
            super_res: true,
            ..Default::default()
        };
        let backend = OwnedOnlySuperRes {
            owned_calls: Mutex::new(0),
        };
        apply_super_res_to_page(&mut raster, &clean, &backend, None).unwrap();
        assert_eq!(*backend.owned_calls.lock().unwrap(), 1);
        assert_eq!((raster.width, raster.height, raster.rgb.len()), (8, 8, 192));
    }

    fn upscale_copy(rgb: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
        let out_w = width * 2;
        let out_h = height * 2;
        let mut out = vec![0u8; out_w * out_h * 3];
        for y in 0..height {
            for x in 0..width {
                let src = (y * width + x) * 3;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                        out[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
                    }
                }
            }
        }
        (out, out_w, out_h)
    }

    fn multipage_doc(pages: usize, first_page_black: bool) -> Document {
        let specs = (0..pages)
            .map(|page| {
                let gray = if first_page_black && page == 0 {
                    "0"
                } else {
                    "0.9"
                };
                PageSpec::new(72, 72)
                    .media_box(vec![0.into(), 0.0.into(), 72.0.into(), 72.0.into()])
                    .content(format!("q {gray} g 0 0 72 72 re f Q\n").into_bytes())
                    .empty_resources()
            })
            .collect();
        document_with_pages("1.5", specs)
    }

    fn multipage_layouts(pages: usize) -> Vec<OutputPageLayout> {
        (0..pages)
            .map(|page| OutputPageLayout {
                output_page_number: page + 1,
                source_input_page: page + 1,
                crop_box: PdfRect::new(0.0, 0.0, 72.0, 72.0),
                rotation: Rotation::Deg0,
            })
            .collect()
    }

    fn raster_plan_for(doc: &Document, pages: usize) -> Layer2RasterPlan {
        Layer2RasterPlan {
            ordered_page_ids: doc.get_pages().into_values().collect(),
            skip_reasons: vec![None; pages],
            total_raster_pages: pages,
        }
    }

    fn prepared_page_for_encode(value: u8) -> PreparedLayer2Page {
        PreparedLayer2Page {
            disp_w: 2.0,
            disp_h: 2.0,
            dewarp_status: None,
            skew_deg: 0.0,
            content_box: None,
            color_class: ColorClass::Gray,
            effective_mode: CleanMode::Gray,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
            encode_input: Layer2EncodeInput::JpegGray {
                gray: vec![value; 4],
                width: 2,
                height: 2,
            },
        }
    }

    #[test]
    fn serial_renderer_returns_cancelled_before_parsing() {
        let cancel = AtomicBool::new(true);
        let (render_tx, render_rx) = mpsc::sync_channel(1);
        let plan = Layer2RenderPlan::compute(72.0, None, 72.0, false);
        let requests = vec![(0usize, session_test_request(0, plan))];
        // Valid-looking request but invalid PDF bytes: if parsing ran, the
        // worker would report a parse error instead of CleanCancelled.
        let result = run_serial_renderer(
            Some(&cancel),
            requests,
            Arc::new(b"not a pdf".to_vec()),
            render_tx,
        );
        assert!(result.is_ok());
        let (slot_pos, outcome) = render_rx.recv().unwrap();
        assert_eq!(slot_pos, 0);
        match outcome {
            Err(PdfukeiError::CleanCancelled) => {}
            _ => panic!("renderer must stop with CleanCancelled before parsing"),
        }
    }

    #[test]
    fn serial_encoder_checks_cancel_before_encoding_next_page() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (encode_tx, encode_rx) = mpsc::sync_channel(1);
        let (result_tx, result_rx) = mpsc::channel();
        let worker_cancel = Arc::clone(&cancel);
        let shared_rx = Arc::new(Mutex::new(encode_rx));
        let rx = Arc::clone(&shared_rx);
        let encoder = std::thread::spawn(move || {
            run_encoder_worker(Some(worker_cancel.as_ref()), rx, result_tx)
        });

        encode_tx.send((0, prepared_page_for_encode(128))).unwrap();
        let (slot_pos, first) = result_rx.recv().unwrap();
        assert_eq!(slot_pos, 0);
        assert!(first.is_ok(), "first page encodes normally");

        cancel.store(true, Ordering::Relaxed);
        encode_tx.send((1, prepared_page_for_encode(64))).unwrap();
        let (slot_pos, second) = result_rx.recv().unwrap();
        assert_eq!(slot_pos, 1);
        match second {
            Err(PdfukeiError::CleanCancelled) => {}
            _ => panic!("encoder must not encode the next page after cancellation"),
        }

        drop(encode_tx);
        assert!(encoder.join().unwrap().is_ok());
    }

    struct CancelOnFirstSuperRes {
        cancel: Arc<AtomicBool>,
        calls: AtomicUsize,
    }

    impl SuperResBackend for CancelOnFirstSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            if self.calls.fetch_add(1, Ordering::Relaxed) == 0 {
                self.cancel.store(true, Ordering::Relaxed);
            }
            Ok(upscale_copy(rgb, width, height))
        }
    }

    #[test]
    fn serial_pipeline_stops_on_cancellation_and_returns_clean_cancelled() {
        let pages = 3;
        let mut doc = multipage_doc(pages, false);
        let mut layouts = multipage_layouts(pages);
        let plan = raster_plan_for(&doc, pages);
        let indices: Vec<usize> = (0..pages).collect();
        let single_kept = vec![true; pages];
        let clean = CleanOptions {
            dpi: 72.0,
            super_res: true,
            ..Default::default()
        };
        let resolved = BTreeMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let backend = CancelOnFirstSuperRes {
            cancel: Arc::clone(&cancel),
            calls: AtomicUsize::new(0),
        };
        let job = Layer2Job {
            indices: &indices,
            clean: &clean,
            single_kept: &single_kept,
            resolved_dewarp: &resolved,
            cancel: Some(cancel.as_ref()),
            super_res_backend: Some(&backend),
            use_super_res_render_budget: true,
            on_page: None,
            speculative: false,
        };
        let err = apply_layer2_pages_serial(&mut doc, &mut layouts, plan, &job).unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");
        assert_eq!(backend.calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn join_worker_rethrows_worker_panic_with_original_location() {
        let err = crate::panic_guard::catch_panic(|| {
            std::thread::scope(|scope| {
                let handle = scope.spawn(|| -> std::result::Result<(), WorkerPanic> {
                    catch_worker_panic(|| panic!("serial worker boom"))
                });
                join_worker(handle);
            });
        })
        .unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "serial worker boom");
        let location = location
            .as_deref()
            .expect("join_worker must preserve the worker panic location");
        assert!(location.contains("apply.rs"), "{location}");
    }

    #[test]
    fn serial_main_panic_closes_channels_and_joins_workers() {
        let pages = 2;
        let mut doc = multipage_doc(pages, false);
        let mut layouts = multipage_layouts(pages);
        let plan = raster_plan_for(&doc, pages);
        let indices: Vec<usize> = (0..pages).collect();
        let single_kept = vec![true; pages];
        let clean = CleanOptions {
            dpi: 72.0,
            super_res: true,
            ..Default::default()
        };
        let resolved = BTreeMap::new();
        let err = crate::panic_guard::catch_panic(|| {
            let job = Layer2Job {
                indices: &indices,
                clean: &clean,
                single_kept: &single_kept,
                resolved_dewarp: &resolved,
                cancel: None,
                super_res_backend: Some(&PanicSuperRes),
                use_super_res_render_budget: true,
                on_page: None,
                speculative: false,
            };
            apply_layer2_pages_serial(&mut doc, &mut layouts, plan, &job)
        })
        .unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "super-res backend must not be called");
        let location = location
            .as_deref()
            .expect("the main-thread panic keeps its own location");
        assert!(location.contains("apply.rs"), "{location}");
    }

    struct BlockingFirstPageSuperRes {
        state: Mutex<BlockingState>,
        cv: Condvar,
    }

    struct BlockingState {
        calls: usize,
        released: bool,
    }

    impl BlockingFirstPageSuperRes {
        fn new() -> Self {
            Self {
                state: Mutex::new(BlockingState {
                    calls: 0,
                    released: false,
                }),
                cv: Condvar::new(),
            }
        }
    }

    impl SuperResBackend for BlockingFirstPageSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            let is_blocking_page = rgb.len() >= 3 && rgb[0] == 0 && rgb[1] == 0 && rgb[2] == 0;
            let mut state = self.state.lock().unwrap();
            state.calls += 1;
            self.cv.notify_all();
            while is_blocking_page && !state.released {
                state = self.cv.wait(state).unwrap();
            }
            drop(state);
            Ok(upscale_copy(rgb, width, height))
        }
    }

    #[test]
    fn parallel_super_res_credit_bounds_in_flight_and_commits_in_order() {
        let pages = 4;
        let workers = 2;
        let credit_limit = layer2_parallel_credit_limit(workers);
        assert_eq!(credit_limit, workers + 1);
        let mut doc = multipage_doc(pages, true);
        let mut layouts = multipage_layouts(pages);
        let plan = raster_plan_for(&doc, pages);
        let indices: Vec<usize> = (0..pages).collect();
        let single_kept = vec![true; pages];
        let clean = CleanOptions {
            dpi: 72.0,
            super_res: true,
            ..Default::default()
        };
        let resolved = BTreeMap::new();
        let backend = BlockingFirstPageSuperRes::new();
        let progress = Mutex::new(Vec::new());

        let report = std::thread::scope(|scope| {
            let backend_ref = &backend;
            let progress_ref = &progress;
            let doc_ref = &mut doc;
            let layouts_ref = &mut layouts;
            let handle = scope.spawn(move || {
                let on_page = |done: usize, total: usize| {
                    progress_ref.lock().unwrap().push((done, total));
                };
                let job = Layer2Job {
                    indices: &indices,
                    clean: &clean,
                    single_kept: &single_kept,
                    resolved_dewarp: &resolved,
                    cancel: None,
                    super_res_backend: Some(backend_ref),
                    use_super_res_render_budget: true,
                    on_page: Some(&on_page),
                    speculative: false,
                };
                apply_layer2_pages_parallel(doc_ref, layouts_ref, plan, &job, workers)
            });

            {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut state = backend.state.lock().unwrap();
                while state.calls < credit_limit {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    assert!(
                        !remaining.is_zero(),
                        "timed out waiting for credit-bounded pages; calls={}",
                        state.calls
                    );
                    let (guard, _) = backend.cv.wait_timeout(state, remaining).unwrap();
                    state = guard;
                }
                assert_eq!(state.calls, credit_limit);

                // While page 0 is blocked, no fourth page may be dispatched.
                let quiet_until = Instant::now() + Duration::from_millis(200);
                loop {
                    let remaining = quiet_until.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let (guard, _) = backend.cv.wait_timeout(state, remaining).unwrap();
                    state = guard;
                    if state.calls > credit_limit {
                        break;
                    }
                }
                assert_eq!(
                    state.calls, credit_limit,
                    "outstanding pages must stay within the credit limit while page 0 is uncommitted"
                );
                state.released = true;
                backend.cv.notify_all();
            }

            handle.join().unwrap().unwrap()
        });

        assert_eq!(backend.state.lock().unwrap().calls, pages);
        assert_eq!(
            *progress.lock().unwrap(),
            vec![(1, 4), (2, 4), (3, 4), (4, 4)]
        );
        assert_eq!(report.summary.pages.len(), pages);
        let committed: Vec<usize> = report
            .summary
            .pages
            .iter()
            .map(|page| page.output_page_number)
            .collect();
        assert_eq!(committed, vec![1, 2, 3, 4]);
    }

    struct PanicOnceSuperRes {
        panicked: AtomicBool,
        calls: AtomicUsize,
    }

    impl SuperResBackend for PanicOnceSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self
                .panicked
                .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                panic!("parallel super-res worker boom");
            }
            Ok(upscale_copy(rgb, width, height))
        }
    }

    #[test]
    fn parallel_super_res_worker_panic_aborts_remaining_pages_with_location() {
        let pages = 8;
        let workers = 2;
        let mut doc = multipage_doc(pages, false);
        let mut layouts = multipage_layouts(pages);
        let plan = raster_plan_for(&doc, pages);
        let indices: Vec<usize> = (0..pages).collect();
        let single_kept = vec![true; pages];
        let clean = CleanOptions {
            dpi: 72.0,
            super_res: true,
            ..Default::default()
        };
        let resolved = BTreeMap::new();
        let backend = PanicOnceSuperRes {
            panicked: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        };
        let err = crate::panic_guard::catch_panic(|| {
            let job = Layer2Job {
                indices: &indices,
                clean: &clean,
                single_kept: &single_kept,
                resolved_dewarp: &resolved,
                cancel: None,
                super_res_backend: Some(&backend),
                use_super_res_render_budget: true,
                on_page: None,
                speculative: false,
            };
            apply_layer2_pages_parallel(&mut doc, &mut layouts, plan, &job, workers)
        })
        .unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "parallel super-res worker boom");
        let location = location
            .as_deref()
            .expect("parallel worker panic must keep its original location");
        assert!(location.contains("apply.rs"), "{location}");
        let calls = backend.calls.load(Ordering::Relaxed);
        assert!(
            calls < pages,
            "worker panic must abort remaining pages instead of completing all {pages}; calls={calls}"
        );
    }

    #[test]
    fn build_layer2_slots_covers_skip_pass_through_canvas_budget_and_cancel() {
        let pages = 3;
        let doc = multipage_doc(pages, false);
        let layouts = multipage_layouts(pages);
        let ordered_page_ids: Vec<_> = doc.get_pages().into_values().collect();
        let indices: Vec<usize> = (0..pages).collect();
        let single_kept = vec![true; pages];
        let resolved = BTreeMap::new();

        // No Layer 2 feature, no dewarp: non-skipped pages pass through.
        let clean = CleanOptions {
            dpi: 72.0,
            ..Default::default()
        };
        let job = Layer2Job {
            indices: &indices,
            clean: &clean,
            single_kept: &single_kept,
            resolved_dewarp: &resolved,
            cancel: None,
            super_res_backend: None,
            use_super_res_render_budget: false,
            on_page: None,
            speculative: false,
        };
        let skip_reasons = vec![None, Some(CleanSkipReason::Annotations), None];
        let plan =
            build_layer2_slots(&doc, &layouts, &ordered_page_ids, &job, &skip_reasons).unwrap();
        assert_eq!(
            plan.slots,
            vec![
                Layer2Slot::PassThrough { idx: 0 },
                Layer2Slot::Skipped {
                    idx: 1,
                    reason: CleanSkipReason::Annotations
                },
                Layer2Slot::PassThrough { idx: 2 },
            ]
        );
        assert!(plan.requests.is_empty());

        // Whiten + unified margins: raster requests carry the shared canvas.
        let clean = CleanOptions {
            dpi: 72.0,
            whiten: true,
            unify_margins: true,
            ..Default::default()
        };
        let job = Layer2Job {
            clean: &clean,
            ..job
        };
        let skip_reasons = vec![Some(CleanSkipReason::UserUnit), None, None];
        let plan =
            build_layer2_slots(&doc, &layouts, &ordered_page_ids, &job, &skip_reasons).unwrap();
        assert_eq!(
            plan.slots,
            vec![
                Layer2Slot::Skipped {
                    idx: 0,
                    reason: CleanSkipReason::UserUnit
                },
                Layer2Slot::Raster { idx: 1 },
                Layer2Slot::Raster { idx: 2 },
            ]
        );
        let positions: Vec<usize> = plan.requests.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(positions, vec![1, 2]);
        let canvas = plan.requests[0].1.unified_canvas;
        assert!(canvas.is_some());
        assert!(
            plan.requests
                .iter()
                .all(|(_, req)| req.unified_canvas == canvas)
        );
        assert!(
            plan.requests
                .iter()
                .all(|(_, req)| req.render_plan.max_in_long_side
                    == super::super::MAX_RENDER_LONG_SIDE_PX)
        );

        // super-res render budget flag narrows the input long-side cap.
        let job = Layer2Job {
            use_super_res_render_budget: true,
            ..job
        };
        let skip_reasons = vec![None, None, None];
        let plan =
            build_layer2_slots(&doc, &layouts, &ordered_page_ids, &job, &skip_reasons).unwrap();
        assert_eq!(plan.requests.len(), pages);
        assert!(
            plan.requests
                .iter()
                .all(|(_, req)| req.render_plan.max_in_long_side
                    == super::super::MAX_SUPER_RES_INPUT_LONG_SIDE_PX)
        );

        // Cancellation during planning returns CleanCancelled before requests.
        let cancel = AtomicBool::new(true);
        let job = Layer2Job {
            cancel: Some(&cancel),
            ..job
        };
        let err = match build_layer2_slots(&doc, &layouts, &ordered_page_ids, &job, &skip_reasons) {
            Ok(_) => panic!("cancelled planning must not produce a slot plan"),
            Err(err) => err,
        };
        assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");
    }

    #[test]
    fn flush_layer2_slots_commits_in_order_stops_on_missing_raster_and_reports_progress() {
        let pages = 4;
        let mut doc = multipage_doc(pages, false);
        let mut layouts = multipage_layouts(pages);
        let ordered_page_ids: Vec<_> = doc.get_pages().into_values().collect();
        let resolved = BTreeMap::new();
        layouts[1].rotation = Rotation::Deg90;
        layouts[1].crop_box = PdfRect::new(1.0, 1.0, 2.0, 2.0);
        let slots = vec![
            Layer2Slot::Skipped {
                idx: 0,
                reason: CleanSkipReason::Annotations,
            },
            Layer2Slot::Raster { idx: 1 },
            Layer2Slot::PassThrough { idx: 2 },
            Layer2Slot::Raster { idx: 3 },
        ];
        let mut state = Layer2FlushState::new(pages);
        let mut pending: BTreeMap<usize, Result<Layer2ProcessedPage>> = BTreeMap::new();
        // Only the later Raster (slot 3) has arrived; slot 1 is still missing.
        pending.insert(
            3,
            Ok(encode_prepared_layer2_page(prepared_page_for_encode(40)).unwrap()),
        );
        let progress_log = std::cell::RefCell::new(Vec::new());

        // Slot 0 Skipped commits, then the loop stops at missing Raster slot 1
        // while leaving the later slot 3 result untouched in `pending`.
        {
            let mut ctx = Layer2FlushContext {
                doc: &mut doc,
                output_layout: &mut layouts,
                ordered_page_ids: &ordered_page_ids,
                resolved_dewarp: &resolved,
                cancel: None,
                slots: &slots,
            };
            let on_page = |done: usize, total: usize| {
                progress_log.borrow_mut().push((done, total));
            };
            let mut released = 0usize;
            let mut release = || released += 1;
            flush_layer2_slots(
                &mut ctx,
                &mut state,
                &mut pending,
                Some((&on_page, 2)),
                Some(&mut release),
            )
            .unwrap();
            assert_eq!(released, 0);
        }
        assert_eq!(state.next_slot, 1);
        assert!(
            pending.contains_key(&3),
            "no result may be consumed past a gap"
        );
        assert_eq!(state.dto_pages.len(), 1);
        assert_eq!(state.dto_pages[0].output_page_number, 1);
        assert_eq!(state.warnings.len(), 1);
        assert!(state.warnings[0].contains("output page 1"));
        assert_eq!(*progress_log.borrow(), Vec::<(usize, usize)>::new());
        assert!(!state.any_replaced);

        // Supplying slot 1 lets slots 1..4 commit in order; progress only fires
        // for Raster slots (slot 1 then slot 3) in commit order.
        pending.insert(
            1,
            Ok(encode_prepared_layer2_page(prepared_page_for_encode(20)).unwrap()),
        );
        {
            let mut ctx = Layer2FlushContext {
                doc: &mut doc,
                output_layout: &mut layouts,
                ordered_page_ids: &ordered_page_ids,
                resolved_dewarp: &resolved,
                cancel: None,
                slots: &slots,
            };
            let on_page = |done: usize, total: usize| {
                progress_log.borrow_mut().push((done, total));
            };
            let mut released = 0usize;
            let mut release = || released += 1;
            flush_layer2_slots(
                &mut ctx,
                &mut state,
                &mut pending,
                Some((&on_page, 2)),
                Some(&mut release),
            )
            .unwrap();
            assert_eq!(released, 2);
        }
        assert_eq!(state.next_slot, slots.len());
        assert_eq!(state.dto_pages.len(), pages);
        assert_eq!(
            state
                .dto_pages
                .iter()
                .map(|d| d.output_page_number)
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        assert_eq!(layouts[1].rotation, Rotation::Deg0);
        assert_eq!(layouts[1].crop_box, PdfRect::new(0.0, 0.0, 2.0, 2.0));
        assert_eq!(*progress_log.borrow(), vec![(1, 2), (2, 2)]);
        assert!(state.any_replaced);
    }

    #[test]
    fn flush_layer2_slots_propagates_result_errors_and_cancellation_without_commit() {
        for (cancel_flag, result, expect_cancel) in
            [(false, Err("commit boom"), false), (true, Ok(()), true)]
        {
            let mut doc = multipage_doc(1, false);
            let mut layouts = multipage_layouts(1);
            let ordered_page_ids: Vec<_> = doc.get_pages().into_values().collect();
            let resolved = BTreeMap::new();
            let slots = vec![Layer2Slot::Raster { idx: 0 }];
            let mut state = Layer2FlushState::new(1);
            let mut pending: BTreeMap<usize, Result<Layer2ProcessedPage>> = BTreeMap::new();
            pending.insert(
                0,
                match result {
                    Ok(()) => {
                        Ok(encode_prepared_layer2_page(prepared_page_for_encode(30)).unwrap())
                    }
                    Err(msg) => Err(PdfukeiError::CleanEncode(msg.to_string())),
                },
            );
            let cancel = AtomicBool::new(cancel_flag);
            let mut ctx = Layer2FlushContext {
                doc: &mut doc,
                output_layout: &mut layouts,
                ordered_page_ids: &ordered_page_ids,
                resolved_dewarp: &resolved,
                cancel: Some(&cancel),
                slots: &slots,
            };
            let err =
                flush_layer2_slots(&mut ctx, &mut state, &mut pending, None, None).unwrap_err();
            if expect_cancel {
                assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");
            } else {
                assert!(
                    matches!(&err, PdfukeiError::CleanEncode(msg) if msg == "commit boom"),
                    "{err:?}"
                );
            }
            assert_eq!(state.next_slot, 0);
            assert!(state.dto_pages.is_empty());
            assert!(!state.any_replaced);
        }
    }
}
