//! Layer 2 page execution: shared job context, hayro render session, per-page
//! render→RGB→dewarp→post-dewarp Layer 1→super-res→encode pipeline, and PDF
//! page replacement/GC orchestration.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Pages;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;

use crate::cancel::check_cancel;
use crate::clean::super_res::SuperResBackend;
use crate::geometry::{PdfRect, Rotation};
use crate::ocr::render::rgba_premul_to_rgb_on_white;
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
    estimate_native_dpi, push_pass_through_layer2_dto, push_skipped_layer2_dto,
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
    CleanMode, CleanOptions, CleanPageDto, CleanReport, CleanSummaryDto, ColorClass,
    PageCleanModeOverride,
};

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

/// One hayro render session over the serialized split PDF, reused across pages.
struct Layer2PageSession<'a> {
    pdf: &'a Pdf,
    pages: &'a Pages<'a>,
    cache: RenderCache<'a>,
    interpreter: InterpreterSettings,
    render_settings: RenderSettings,
}

impl<'a> Layer2PageSession<'a> {
    fn new(pdf: &'a Pdf) -> Self {
        let pages: &'a Pages<'a> = pdf.pages();
        Self {
            pdf,
            pages,
            cache: RenderCache::new(),
            interpreter: InterpreterSettings::default(),
            render_settings: RenderSettings::default(),
        }
    }

    /// Render and process one output page through
    /// render → RGB → dewarp → post-dewarp Layer 1 → super-res → encode.
    fn process_page(
        &self,
        job: &Layer2Job<'_>,
        request: Layer2PageRequest,
    ) -> Result<Layer2ProcessedPage> {
        debug_assert_eq!(self.pdf.pages().len(), self.pages.len());
        let page = self
            .pages
            .get(request.idx)
            .ok_or(PdfukeiError::PageOutOfRange {
                page: request.idx + 1,
                total: self.pages.len(),
            })?;
        let pixmap = render(
            page,
            &self.cache,
            &self.interpreter,
            &self.render_settings,
            &PixmapSettings {
                x_scale: request.render_plan.render_scale,
                y_scale: request.render_plan.render_scale,
                ..Default::default()
            },
        );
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
        let mut raster = PageRaster {
            rgb,
            width,
            height,
            disp_w: request.disp_w,
            disp_h: request.disp_h,
        };

        let resolved = job.resolved_dewarp.get(&request.out_num);
        let dewarp_applied = resolved.is_some_and(ResolvedPageDewarp::has_applied_mesh);
        let dewarp_status = apply_dewarp_to_rgb(
            &mut raster,
            resolved,
            dewarp_applied,
            request.render_plan.max_in_long_side,
            job.cancel,
        )?;

        let (skew_deg, content_box) =
            if dewarp_status == Some(DewarpStatus::Applied) && job.clean.is_layer1_enabled() {
                apply_post_dewarp_layer1_rgb(
                    &mut raster.rgb,
                    &mut raster.width,
                    &mut raster.height,
                    &mut raster.disp_w,
                    &mut raster.disp_h,
                    request.render_plan.target_dpi,
                    job.clean,
                    request.out_num,
                    job.single_kept[request.idx],
                    request.unified_canvas,
                )
            } else {
                (0.0, None)
            };

        if job.clean.super_res
            && let Some(backend) = job.super_res_backend
        {
            apply_super_res_to_page(&mut raster, job.clean, backend, job.cancel)?;
        }
        let encoded = encode_layer2_page(
            &mut raster,
            job.clean,
            request.out_num,
            request.render_plan.target_dpi,
        )?;

        Ok(Layer2ProcessedPage {
            disp_w: raster.disp_w,
            disp_h: raster.disp_h,
            dewarp_status,
            skew_deg,
            content_box,
            encoded,
        })
    }
}

pub(super) fn apply_layer2_pages(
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
    let indices = job.indices;
    let clean = job.clean;
    let single_kept = job.single_kept;
    let resolved_dewarp = job.resolved_dewarp;
    let mut dto_pages = Vec::with_capacity(indices.len());
    let mut warnings = Vec::new();
    let unified_canvas = if clean.is_layer1_enabled() && clean.unify_margins {
        Some(unified_target_size_for_layout(
            doc,
            output_layout,
            &ordered_page_ids,
            single_kept,
            clean,
        )?)
    } else {
        None
    };

    let reachable_before = crate::redact::reachable_objects(doc);

    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for Layer 2 whitening: {e}"
        ))
    })?;
    let pdf = Pdf::new(Arc::new(pdf_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to parse split PDF with hayro for Layer 2 whitening: {e:?}"
        ))
    })?;
    let session = Layer2PageSession::new(&pdf);
    let mut any_replaced = false;
    let mut processed_raster_pages = 0usize;

    for (&idx, &skip) in indices.iter().zip(skip_reasons.iter()) {
        check_cancel(job.cancel)?;
        let layout = &mut output_layout[idx];
        let out_num = layout.output_page_number;
        let page_id = ordered_page_ids[idx];
        let resolved = resolved_dewarp.get(&out_num);
        let dewarp_applied = resolved.is_some_and(ResolvedPageDewarp::has_applied_mesh);

        if let Some(reason) = skip {
            push_skipped_layer2_dto(&mut dto_pages, &mut warnings, layout, reason, resolved);
            continue;
        }
        if !dewarp_applied && !clean.page_needs_layer2_without_dewarp(out_num) {
            push_pass_through_layer2_dto(&mut dto_pages, layout, resolved);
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
        let processed = session.process_page(
            job,
            Layer2PageRequest {
                idx,
                out_num,
                disp_w,
                disp_h,
                render_plan,
                unified_canvas,
            },
        )?;

        check_cancel(job.cancel)?;
        replace_page_with_image(
            doc,
            page_id,
            processed.disp_w,
            processed.disp_h,
            &processed.encoded.encoded,
        )?;
        update_layout_after_replace(layout, processed.disp_w, processed.disp_h);
        any_replaced = true;
        processed_raster_pages += 1;
        if let Some(cb) = job.on_page {
            cb(processed_raster_pages, total_raster_pages);
        }

        dto_pages.push(processed_page_dto(layout, resolved, &processed));
    }

    drop(session);
    drop(pdf);

    if any_replaced {
        let reachable_after = crate::redact::reachable_objects(doc);
        for id in reachable_before.difference(&reachable_after) {
            doc.objects.remove(id);
        }
    }

    Ok(CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: false,
            layer2_enabled: true,
            pages: dto_pages,
        },
        warnings,
    })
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
    let mut dto = CleanPageDto::empty(layout);
    dto.skew_deg = processed.skew_deg;
    dto.content_box = processed.content_box;
    dto.detected_color_space = Some(processed.encoded.color_class);
    dto.effective_clean_mode = Some(processed.encoded.effective_mode);
    dto.dewarp_status = processed.dewarp_status;
    dto.dewarp_curvature = resolved.and_then(|d| d.curvature);
    dto.dewarp_mesh = resolved.and_then(|d| d.mesh.clone());
    dto.ink_black_point = processed.encoded.ink_black_point;
    dto.ink_applied = processed.encoded.ink_applied;
    dto.figure_protected_ratio = processed.encoded.figure_protected_ratio;
    dto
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
    let (out_rgb, out_w, out_h) =
        backend.upscale_2x_rgb(&page.rgb, in_w, in_h, clean.protect_figures)?;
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

fn encode_layer2_page(
    page: &mut PageRaster,
    clean: &CleanOptions,
    out_num: usize,
    target_dpi: f64,
) -> Result<EncodedLayer2Page> {
    encode_layer2_page_rgb(
        &mut page.rgb,
        page.width,
        page.height,
        clean,
        out_num,
        target_dpi,
    )
}

/// Encode one rendered RGB page buffer through the Layer 2 filter pipeline.
fn encode_layer2_page_rgb(
    rgb: &mut [u8],
    width: u32,
    height: u32,
    clean: &CleanOptions,
    out_num: usize,
    target_dpi: f64,
) -> Result<EncodedLayer2Page> {
    let w = width as usize;
    let h = height as usize;
    let effective_dpi = if clean.super_res {
        target_dpi * 2.0
    } else {
        target_dpi
    };
    // `doc-restoration 0.3.0` defaults to `BackgroundPolicy::WhitenPaper`; skip `whiten_rgb_*`
    // when super-resolution is active to prevent double whitening.
    let effective_whiten = clean.whiten && !clean.super_res;
    let enhancement_active = clean.enhance_text && clean.enhance_strength > 0.0;
    let protection = build_protection_map(
        rgb,
        w,
        h,
        clean,
        effective_dpi,
        effective_whiten,
        enhancement_active,
    );
    let protect = protection.as_ref();
    let ink_outcome = apply_whiten_and_ink_filters(
        rgb,
        w,
        h,
        clean,
        effective_whiten,
        enhancement_active,
        protect,
    );
    apply_enhance_and_despeckle_filters(rgb, w, h, clean, effective_dpi, protect, ink_outcome);

    let color_class = classify_color(rgb);
    let mode = effective_mode_for_page(clean, out_num);
    let (encoded, effective_mode) =
        encode_page_image(rgb, width, height, color_class, mode, effective_dpi)?;
    Ok(EncodedLayer2Page {
        encoded,
        effective_mode,
        color_class,
        ink_black_point: ink_outcome.map(|o| o.black_point),
        ink_applied: ink_outcome.map(|o| o.applied),
        figure_protected_ratio: protection
            .as_ref()
            .map(|m| (m.protected_ratio() * 10_000.0).round() / 10_000.0),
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
    use std::sync::atomic::AtomicBool;

    use lopdf::{Object, Stream, dictionary};

    fn session_test_doc() -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = b"q 0.95 g 0 0 72 72 re f Q\n".to_vec();
        let content_id = doc.add_object(Stream::new(dictionary! {}, content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.0.into(), 72.0.into(), 72.0.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        doc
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
        };
        let plan = Layer2RenderPlan::compute(72.0, None, 72.0, false);
        let processed = session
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
        assert_eq!(dto.effective_clean_mode, Some(CleanMode::Gray));
        assert_eq!(dto.detected_color_space, Some(ColorClass::Gray));
        assert_eq!(dto.skipped_reason, None);
        assert_eq!(dto.dewarp_status, None);
        assert_eq!(dto.dewarp_curvature, None);
        assert_eq!(dto.dewarp_mesh, None);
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
}
