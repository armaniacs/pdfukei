//! On-device Japanese OCR pipeline (pluggable engines + `hayro` post-split rasterization).
//!
//! [`session`] owns the reusable backend lifecycle: reuse across pages and
//! batch files, panic-triggered drop, and lazy local rebuild before next use.

pub mod engine;
pub mod engines;
pub mod measurement;
pub mod model_store;
pub mod orono_model_store;
pub mod reading_order;
pub mod render;
pub mod session;
pub mod sidecar;
pub mod text_normalize;

use std::path::PathBuf;
use std::sync::{Mutex, mpsc};

use hayro::RenderCache;
use image::DynamicImage;
use lopdf::Document;
use sha2::{Digest, Sha256};

use crate::cancel::check_cancel;
use crate::fingerprint::{digest_f64, digest_str};
use crate::geometry::PdfRect;
use crate::render_session::{page_at, parse_pdf_for_render};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

pub use engine::{DEFAULT_ENGINE_ID, EngineDescriptor, build_backend, build_backend_with_progress};
pub use engines::pp_ocrv6::PureOnnxOcrBackend;
pub use model_store::{
    ModelDownloadProgress, ModelStoreContext, OcrModelSource, OcrModelVariant, OfficialModelAsset,
    ResolvedModelPaths, resolve_model_paths,
};
pub use reading_order::{OcrRawLine, OcrTextLine, filter_and_sort_lines};
pub use render::{
    DEFAULT_OCR_DPI, RenderedOcrPage, render_split_document_pages,
    render_split_document_pages_with_cancel,
};
pub use session::RebuildingOcrBackend;
pub use sidecar::{
    OcrSidecar, SidecarPaths, format_ocr_sidecar, sidecar_paths, validate_sidecar_output,
};
pub use text_normalize::normalize_ocr_text;

/// Default minimum CTC token confidence threshold (`[0.0, 1.0]`).
pub const DEFAULT_OCR_MIN_SCORE: f64 = 0.5;

/// Default detection max side length (`det_limit_side_len`) passed to `pure-onnx-ocr`.
///
/// Higher than the library's 960px default so small Japanese kana (`っ`, `ー`)
/// and dense exam layouts remain crisp during DBNet text detection.
pub const DEFAULT_OCR_DET_LIMIT_SIDE_LEN: u32 = 1536;

/// User-configurable options for on-device OCR extraction.
#[derive(Debug, Clone)]
pub struct OcrOptions {
    /// Engine id from [`engine::registry`] (see [`DEFAULT_ENGINE_ID`]).
    pub engine: String,
    /// Model variant within `engine`; the engine default when `None`.
    pub model: Option<String>,
    pub model_dir: Option<PathBuf>,
    pub min_score: f64,
    pub dpi: f32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            engine: DEFAULT_ENGINE_ID.to_string(),
            model: None,
            model_dir: None,
            min_score: DEFAULT_OCR_MIN_SCORE,
            dpi: DEFAULT_OCR_DPI,
        }
    }
}

impl OcrOptions {
    /// Feed the canonical fingerprint representation of OCR options.
    pub(crate) fn fingerprint(&self, h: &mut Sha256) {
        digest_str(h, &self.engine);
        match &self.model {
            Some(model) => {
                h.update([1]);
                digest_str(h, model);
            }
            None => h.update([0]),
        }
        match &self.model_dir {
            Some(dir) => {
                h.update([1]);
                digest_str(h, &dir.to_string_lossy());
            }
            None => h.update([0]),
        }
        digest_f64(h, self.min_score);
        digest_f64(h, f64::from(self.dpi));
    }

    /// Validate engine/variant against the compiled-in registry, then numeric bounds.
    pub fn validate(&self) -> Result<()> {
        self.validate_bounds()?;
        engine::resolve_engine(&engine::registry(), &self.engine, self.model.as_deref())?;
        Ok(())
    }

    /// Validate confidence bounds (`0.0..=1.0`) and positive finite DPI only.
    pub(crate) fn validate_bounds(&self) -> Result<()> {
        if !self.min_score.is_finite() || !(0.0..=1.0).contains(&self.min_score) {
            return Err(PdfukeiError::InvalidOcrMinScore(self.min_score));
        }
        if !self.dpi.is_finite() || self.dpi <= 0.0 {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR render DPI must be finite and positive (got {})",
                self.dpi
            )));
        }
        Ok(())
    }
}

/// OCR result for one post-split output page.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrPageResult {
    /// 1-based page number in the post-split output PDF.
    pub output_page_number: usize,
    /// 1-based page number in the original input PDF.
    pub source_input_page: usize,
    /// Rasterized image width in pixels (`px`) used as the coordinate basis of `lines`.
    pub image_width_px: u32,
    /// Rasterized image height in pixels (`px`) used as the coordinate basis of `lines`.
    pub image_height_px: u32,
    /// Effective `CropBox` (or `MediaBox`) of this output page in PDF points (`pt`).
    pub crop_box: PdfRect,
    /// Normalized `/Rotate` of this output page (`0`, `90`, `180`, `270`).
    pub rotation_degrees: i64,
    /// `true` when the page lines were classified and sorted as Japanese vertical columns.
    pub vertical_layout: bool,
    /// Filtered, reading-order-sorted text lines on this output page.
    pub lines: Vec<OcrTextLine>,
}

impl OcrPageResult {
    /// Concatenate all sorted lines on this page separated by `\n`.
    pub fn full_text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Document-level OCR extraction report across all post-split output pages.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrDocumentResult {
    pub engine: String,
    pub model: String,
    pub model_source: OcrModelSource,
    pub min_score: f64,
    pub total_lines: usize,
    pub pages: Vec<OcrPageResult>,
}

impl OcrDocumentResult {
    /// Serialize into the stable CLI/agent JSON schema under `"ocr"`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "engine": self.engine,
            "model": self.model,
            "model_source": self.model_source.as_code(),
            "min_score": self.min_score,
            "total_lines": self.total_lines,
            "pages": self.pages.iter().map(|pg| serde_json::json!({
                "output_page_number": pg.output_page_number,
                "source_input_page": pg.source_input_page,
                "image_width_px": pg.image_width_px,
                "image_height_px": pg.image_height_px,
                "rotation_degrees": pg.rotation_degrees,
                "vertical_layout": pg.vertical_layout,
                "crop_box": [pg.crop_box.x0, pg.crop_box.y0, pg.crop_box.x1, pg.crop_box.y1],
                "text": pg.full_text(),
                "lines": pg.lines.iter().map(|line| serde_json::json!({
                    "text": line.text,
                    "confidence": line.confidence,
                    "vertical": line.vertical,
                    "quad": line.quad,
                    "polygon": line.polygon,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// Pluggable OCR inference backend so unit/integration tests can swap mocks while production
/// reuses a single warmed-up [`PureOnnxOcrBackend`] across pages and batch files.
pub trait OcrBackend {
    /// Where the underlying model was loaded from.
    fn model_source(&self) -> OcrModelSource {
        OcrModelSource::CustomBackend
    }

    /// Registry id of the engine behind this backend (`"custom"` for injected test doubles).
    fn engine_id(&self) -> &str {
        "custom"
    }

    /// Model variant label reported in results (`"custom"` for injected test doubles).
    fn model_variant(&self) -> &str {
        "custom"
    }

    /// Warm up inference plans once for the first page's dimensions.
    fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
        Ok(())
    }

    /// Run detection + recognition on an upright RGB page image.
    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>>;

    /// Optionally recognize multiple pages in one call, returning raw lines per page in input order.
    ///
    /// `on_page_done` receives the cumulative number of completed pages (completion order).
    /// Returning `None` falls back to repeated [`OcrBackend::recognize_image`] calls.
    fn recognize_images(
        &mut self,
        _images: &[&DynamicImage],
        _on_page_done: &mut dyn FnMut(usize),
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        None
    }

    /// Whether this backend consumes pages lazily via [`OcrBackend::recognize_page_stream`].
    fn supports_page_stream(&self) -> bool {
        false
    }

    /// Optionally recognize `total_pages` pulled lazily from `pages` so callers avoid
    /// holding every rasterized page image in memory simultaneously.
    fn recognize_page_stream(
        &mut self,
        _total_pages: usize,
        _pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
        _on_page_done: &mut dyn FnMut(usize),
        _cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        None
    }
}

/// [`extract_ocr_on_split_document_with_progress`] with per-page progress reporting.
///
/// `progress`, when set, is invoked as `progress(done_pages, total_pages)`
/// after each output page finishes inference (rendering included in page 1).
pub fn extract_ocr_on_split_document_with_progress<B: OcrBackend + ?Sized>(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<OcrDocumentResult> {
    extract_ocr_on_split_document_with_progress_and_cancel(
        split_doc,
        output_layout,
        ocr_options,
        backend,
        progress,
        None,
    )
}

/// [`extract_ocr_on_split_document_with_progress`] with cooperative cancellation
/// checked at page boundaries (rendering and per-page inference).
pub fn extract_ocr_on_split_document_with_progress_and_cancel<B: OcrBackend + ?Sized>(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<OcrDocumentResult> {
    let all: Vec<usize> = (0..output_layout.len()).collect();
    extract_ocr_on_selected_pages_with_progress_and_cancel(
        split_doc,
        output_layout,
        &all,
        ocr_options,
        backend,
        progress,
        cancel,
    )
}

/// Extract OCR only for the 0-based `selected_indices` within `output_layout`.
///
/// Returned [`OcrPageResult`] entries preserve the original
/// `output_page_number` / `source_input_page` metadata from `output_layout`
/// while reporting progress against `selected_indices.len()`. Used by metadata
/// suggestion previews so documents longer than 5 pages avoid OCR work on
/// middle pages discarded by [`crate::ai::heuristic::sampled_page_indices`].
pub fn extract_ocr_on_selected_pages_with_progress_and_cancel<B: OcrBackend + ?Sized>(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    selected_indices: &[usize],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<OcrDocumentResult> {
    ocr_options.validate()?;
    check_cancel(cancel)?;
    let total = output_layout.len();
    for &idx in selected_indices {
        if idx >= total {
            return Err(PdfukeiError::PdfStructure(format!(
                "Selected OCR page index ({idx}) is out of range for output layout count ({total})"
            )));
        }
    }
    let selected_total = selected_indices.len();
    if total == 0 || selected_total == 0 {
        return Ok(OcrDocumentResult {
            engine: backend.engine_id().to_string(),
            model: backend.model_variant().to_string(),
            model_source: backend.model_source(),
            min_score: ocr_options.min_score,
            total_lines: 0,
            pages: Vec::new(),
        });
    }

    let pdf_bytes = render::serialize_split_document_for_ocr(split_doc)?;
    let pdf = parse_pdf_for_render(
        std::sync::Arc::clone(&pdf_bytes),
        "split PDF with hayro for OCR",
    )?;
    let pages = pdf.pages();
    if pages.len() != total {
        return Err(PdfukeiError::PdfStructure(format!(
            "Split PDF page count ({}) does not match output layout count ({total})",
            pages.len()
        )));
    }
    let base_scale = render::ocr_base_scale(ocr_options.dpi);
    let cache = RenderCache::new();

    check_cancel(cancel)?;
    let first_idx = selected_indices[0];
    let first_page = page_at(pages, first_idx)?;
    let (first_image, first_w, first_h) =
        render::render_hayro_ocr_page(first_page, &cache, base_scale)?;
    backend.warmup_once(first_w, first_h)?;
    check_cancel(cancel)?;

    let mut accumulator = OcrPageAccumulator::new(selected_total, ocr_options.min_score);
    if backend.supports_page_stream() {
        // `hayro::RenderCache` is `!Send`; drop the initial session and open a fresh one
        // inside the producer thread so pages stream lazily with bounded peak RSS.
        drop(cache);
        drop(pdf);
        let remaining_indices: Vec<usize> = selected_indices[1..].to_vec();
        let (raw_pages, dims) = run_streaming_ocr(
            selected_total,
            first_image,
            (first_w, first_h),
            backend,
            progress,
            cancel,
            move |tx| {
                let prod_pdf = match parse_pdf_for_render(pdf_bytes, "split PDF with hayro for OCR")
                {
                    Ok(pdf) => pdf,
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        return;
                    }
                };
                let prod_pages = prod_pdf.pages();
                if prod_pages.len() != total {
                    let _ = tx.send(Err(PdfukeiError::PdfStructure(format!(
                        "Split PDF page count ({}) does not match output layout count ({total})",
                        prod_pages.len()
                    ))));
                    return;
                }
                let prod_cache = RenderCache::new();
                for (stream_pos, page_idx) in remaining_indices.into_iter().enumerate() {
                    if let Err(err) = check_cancel(cancel) {
                        let _ = tx.send(Err(err));
                        break;
                    }
                    let rendered = page_at(prod_pages, page_idx).and_then(|page| {
                        render::render_hayro_ocr_page(page, &prod_cache, base_scale)
                    });
                    match rendered {
                        Ok((img, w, h)) => {
                            // Index `dims` (len == selected_total) by stream position, not `page_idx`.
                            if tx.send(Ok((stream_pos + 1, img, w, h))).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(Err(err));
                            break;
                        }
                    }
                }
            },
        )?;
        if raw_pages.len() != selected_total {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR backend returned {} page results for {selected_total} input pages",
                raw_pages.len()
            )));
        }
        for ((layout, (w, h)), raw_lines) in selected_indices
            .iter()
            .map(|&idx| output_layout[idx])
            .zip(dims)
            .zip(raw_pages)
        {
            check_cancel(cancel)?;
            accumulator.push_page_meta(layout, w, h, raw_lines);
        }
    } else {
        let first_lines = backend.recognize_image(&first_image)?;
        drop(first_image);
        check_cancel(cancel)?;
        accumulator.push_page_meta(output_layout[first_idx], first_w, first_h, first_lines);
        if let Some(report) = progress {
            report(1, selected_total);
        }
        for (pos, &page_idx) in selected_indices.iter().enumerate().skip(1) {
            check_cancel(cancel)?;
            let page = page_at(pages, page_idx)?;
            let (image, w, h) = render::render_hayro_ocr_page(page, &cache, base_scale)?;
            check_cancel(cancel)?;
            let raw_lines = backend.recognize_image(&image)?;
            drop(image);
            check_cancel(cancel)?;
            accumulator.push_page_meta(output_layout[page_idx], w, h, raw_lines);
            if let Some(report) = progress {
                report(pos + 1, selected_total);
            }
        }
    }

    Ok(OcrDocumentResult {
        engine: backend.engine_id().to_string(),
        model: backend.model_variant().to_string(),
        model_source: backend.model_source(),
        min_score: ocr_options.min_score,
        total_lines: accumulator.total_lines,
        pages: accumulator.pages,
    })
}

/// Result of one streaming OCR run: raw lines per page plus recorded pixel dimensions.
type StreamingOcrOutput = (Vec<Vec<OcrRawLine>>, Vec<(u32, u32)>);

/// Stream page `0` (already rendered) and pages `1..total` from a scoped producer
/// over `mpsc::sync_channel(0)` so peak live page memory stays tightly bounded.
fn run_streaming_ocr<B: OcrBackend + ?Sized, P>(
    total: usize,
    first_image: DynamicImage,
    first_dims: (u32, u32),
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    produce_remaining: P,
) -> Result<StreamingOcrOutput>
where
    P: FnOnce(&mpsc::SyncSender<Result<(usize, DynamicImage, u32, u32)>>) + Send,
{
    let dims = Mutex::new(vec![(0u32, 0u32); total]);
    dims.lock().unwrap_or_else(|e| e.into_inner())[0] = first_dims;

    let result = std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel::<Result<(usize, DynamicImage, u32, u32)>>(0);
        if total > 1 {
            scope.spawn(move || {
                produce_remaining(&tx);
                drop(tx);
            });
        } else {
            drop(tx);
        }

        // Move `rx` into `stream_iter` (so it is `Send`) and drop the iterator
        // before `std::thread::scope` joins the producer so early return on
        // cancel / error / `Break` never deadlocks on `sync_channel(0)`.
        let mut first = Some(first_image);
        let dims = &dims;
        let mut stream_iter = std::iter::from_fn(move || {
            if let Some(img) = first.take() {
                return Some(Ok(img));
            }
            match rx.recv() {
                Ok(Ok((idx, img, w, h))) => {
                    let mut guard = dims.lock().unwrap_or_else(|e| e.into_inner());
                    if idx < guard.len() {
                        guard[idx] = (w, h);
                    }
                    Some(Ok(img))
                }
                Ok(Err(err)) => Some(Err(err)),
                Err(_) => None,
            }
        });
        backend.recognize_page_stream(
            total,
            &mut stream_iter,
            &mut |done| {
                if let Some(report) = progress {
                    report(done, total);
                }
            },
            cancel,
        )
    });

    let raw_pages = result.ok_or_else(|| {
        PdfukeiError::OcrInference(
            "streaming OCR backend declined recognize_page_stream".to_string(),
        )
    })??;
    let dims = dims.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok((raw_pages, dims))
}

/// Accumulates filtered/sorted per-page OCR output shared by batch and sequential paths.
struct OcrPageAccumulator {
    pages: Vec<OcrPageResult>,
    total_lines: usize,
    min_score: f64,
}

impl OcrPageAccumulator {
    fn new(capacity: usize, min_score: f64) -> Self {
        Self {
            pages: Vec::with_capacity(capacity),
            total_lines: 0,
            min_score,
        }
    }

    #[cfg(test)]
    fn push_page(&mut self, page: &RenderedOcrPage, raw_lines: Vec<OcrRawLine>) {
        self.push_page_meta(page.layout, page.width_px, page.height_px, raw_lines);
    }

    fn push_page_meta(
        &mut self,
        layout: OutputPageLayout,
        width_px: u32,
        height_px: u32,
        raw_lines: Vec<OcrRawLine>,
    ) {
        let (lines, vertical_layout) = filter_and_sort_lines(raw_lines, self.min_score);
        self.total_lines += lines.len();
        self.pages.push(OcrPageResult {
            output_page_number: layout.output_page_number,
            source_input_page: layout.source_input_page,
            image_width_px: width_px,
            image_height_px: height_px,
            crop_box: layout.crop_box,
            rotation_degrees: layout.rotation.degrees(),
            vertical_layout,
            lines,
        });
    }
}

/// Run OCR across pre-rendered output pages, warming up once and filtering/sorting lines per page.
// 本番経路は [`extract_ocr_on_split_document_with_progress_and_cancel`] の遅延供給を使う。
// この関数は ocr 内の単体テスト専用のため非テストビルドから除去する。
#[cfg(test)]
pub(crate) fn extract_ocr_on_rendered_pages<B: OcrBackend + ?Sized>(
    rendered_pages: &[RenderedOcrPage],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<OcrDocumentResult> {
    extract_ocr_on_rendered_pages_with_cancel(rendered_pages, ocr_options, backend, progress, None)
}

/// [`extract_ocr_on_rendered_pages`] with cooperative cancellation checked at
/// page boundaries.
#[cfg(test)]
pub(crate) fn extract_ocr_on_rendered_pages_with_cancel<B: OcrBackend + ?Sized>(
    rendered_pages: &[RenderedOcrPage],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<OcrDocumentResult> {
    ocr_options.validate()?;
    check_cancel(cancel)?;

    if let Some(first) = rendered_pages.first() {
        backend.warmup_once(first.width_px, first.height_px)?;
    }
    check_cancel(cancel)?;

    let total = rendered_pages.len();
    let mut accumulator = OcrPageAccumulator::new(total, ocr_options.min_score);

    let images: Vec<&DynamicImage> = rendered_pages.iter().map(|p| &p.image).collect();
    let batch = backend.recognize_images(&images, &mut |done| {
        if let Some(report) = progress {
            report(done, total);
        }
    });
    if let Some(batch) = batch {
        check_cancel(cancel)?;
        let raw_pages = batch?;
        if raw_pages.len() != total {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR backend returned {} page results for {total} input pages",
                raw_pages.len()
            )));
        }
        for (page, raw_lines) in rendered_pages.iter().zip(raw_pages) {
            check_cancel(cancel)?;
            accumulator.push_page(page, raw_lines);
        }
    } else {
        for (idx, page) in rendered_pages.iter().enumerate() {
            check_cancel(cancel)?;
            let raw_lines = backend.recognize_image(&page.image)?;
            check_cancel(cancel)?;
            accumulator.push_page(page, raw_lines);
            if let Some(report) = progress {
                report(idx + 1, total);
            }
        }
    }

    Ok(OcrDocumentResult {
        engine: backend.engine_id().to_string(),
        model: backend.model_variant().to_string(),
        model_source: backend.model_source(),
        min_score: ocr_options.min_score,
        total_lines: accumulator.total_lines,
        pages: accumulator.pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rotation;
    use image::RgbImage;

    struct CountingMockBackend {
        warmups: usize,
        runs: usize,
    }

    impl OcrBackend for CountingMockBackend {
        fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
            if self.warmups == 0 {
                self.warmups += 1;
            }
            Ok(())
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            self.runs += 1;
            let page_idx = self.runs;
            Ok(vec![
                OcrRawLine {
                    text: format!("p{page_idx}_keep"),
                    confidence: 0.85,
                    quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                    polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                },
                OcrRawLine {
                    text: format!("p{page_idx}_noise"),
                    confidence: 0.30,
                    quad: [[10.0, 60.0], [120.0, 60.0], [120.0, 85.0], [10.0, 85.0]],
                    polygon: vec![[10.0, 60.0], [120.0, 60.0], [120.0, 85.0], [10.0, 85.0]],
                },
            ])
        }
    }

    #[test]
    fn dummy_engine_flows_through_pipeline_and_json() {
        use crate::ocr::engine::{build_backend_in, test_support::DUMMY};

        let dummy_img = DynamicImage::ImageRgb8(RgbImage::new(200, 300));
        let rendered = vec![RenderedOcrPage {
            layout: OutputPageLayout {
                output_page_number: 1,
                source_input_page: 1,
                crop_box: PdfRect::new(0.0, 0.0, 400.0, 600.0),
                rotation: Rotation::Deg0,
            },
            image: dummy_img,
            width_px: 200,
            height_px: 300,
        }];
        let opts = OcrOptions {
            engine: "dummy".to_string(),
            ..OcrOptions::default()
        };
        let mut backend = build_backend_in(&[DUMMY], &opts).unwrap();
        // Pipeline validation runs against the compiled-in registry, so it uses default options.
        let res =
            extract_ocr_on_rendered_pages(&rendered, &OcrOptions::default(), &mut *backend, None)
                .unwrap();

        assert_eq!(res.engine, "dummy");
        assert_eq!(res.model, "tiny");
        assert_eq!(res.total_lines, 1);
        let json = res.to_json();
        assert_eq!(json["engine"], "dummy");
        assert_eq!(json["model"], "tiny");
        assert_eq!(json["pages"][0]["text"], "dummy");
    }

    #[test]
    fn options_validate_rejects_unknown_engine_and_variant() {
        let bad_engine = OcrOptions {
            engine: "nope".to_string(),
            ..OcrOptions::default()
        };
        assert!(matches!(
            bad_engine.validate(),
            Err(PdfukeiError::UnknownOcrEngine { .. })
        ));
        let bad_variant = OcrOptions {
            model: Some("xl".to_string()),
            ..OcrOptions::default()
        };
        assert!(matches!(
            bad_variant.validate(),
            Err(PdfukeiError::UnsupportedOcrModel { .. })
        ));
    }

    #[test]
    fn ocr_options_validate_bounds() {
        let mut opts = OcrOptions::default();
        assert!(opts.validate().is_ok());

        for valid in [0.0, 0.5, 1.0] {
            opts.min_score = valid;
            assert!(opts.validate().is_ok(), "min_score={valid} must be valid");
        }

        for invalid in [-0.01, 1.01, f64::NAN, f64::INFINITY] {
            opts.min_score = invalid;
            assert!(
                matches!(opts.validate(), Err(PdfukeiError::InvalidOcrMinScore(_))),
                "min_score={invalid} must be rejected"
            );
        }
    }

    #[test]
    fn progress_callback_reports_each_page() {
        let dummy_img = DynamicImage::ImageRgb8(RgbImage::new(200, 300));
        let rendered: Vec<RenderedOcrPage> = (1..=3)
            .map(|n| RenderedOcrPage {
                layout: OutputPageLayout {
                    output_page_number: n,
                    source_input_page: n.div_ceil(2),
                    crop_box: PdfRect::new(0.0, 0.0, 400.0, 600.0),
                    rotation: Rotation::Deg0,
                },
                image: dummy_img.clone(),
                width_px: 200,
                height_px: 300,
            })
            .collect();

        let mut backend = CountingMockBackend {
            warmups: 0,
            runs: 0,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        extract_ocr_on_rendered_pages(
            &rendered,
            &OcrOptions::default(),
            &mut backend,
            Some(&|done, total| seen.borrow_mut().push((done, total))),
        )
        .unwrap();
        assert_eq!(*seen.borrow(), vec![(1, 3), (2, 3), (3, 3)]);
    }

    #[test]
    fn multi_page_pipeline_warms_up_once_and_reuses_backend() {
        let dummy_img = DynamicImage::ImageRgb8(RgbImage::new(200, 300));
        let rendered: Vec<RenderedOcrPage> = (1..=3)
            .map(|n| RenderedOcrPage {
                layout: OutputPageLayout {
                    output_page_number: n,
                    source_input_page: n.div_ceil(2),
                    crop_box: PdfRect::new(0.0, 0.0, 400.0, 600.0),
                    rotation: Rotation::Deg0,
                },
                image: dummy_img.clone(),
                width_px: 200,
                height_px: 300,
            })
            .collect();

        let mut backend = CountingMockBackend {
            warmups: 0,
            runs: 0,
        };
        let doc_res =
            extract_ocr_on_rendered_pages(&rendered, &OcrOptions::default(), &mut backend, None)
                .unwrap();

        assert_eq!(backend.warmups, 1, "engine warmup must execute once");
        assert_eq!(
            backend.runs, 3,
            "same backend instance reused for all 3 pages"
        );
        assert_eq!(doc_res.total_lines, 3);
        assert_eq!(doc_res.pages[0].lines[0].text, "p1_keep");
        assert_eq!(doc_res.pages[2].lines[0].text, "p3_keep");
    }

    struct BatchMockBackend {
        sequential_calls: usize,
    }

    impl OcrBackend for BatchMockBackend {
        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            self.sequential_calls += 1;
            Ok(Vec::new())
        }

        fn recognize_images(
            &mut self,
            images: &[&DynamicImage],
            on_page_done: &mut dyn FnMut(usize),
        ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
            let total = images.len();
            let mut out = Vec::with_capacity(total);
            for idx in 0..total {
                let line = |text: String, confidence: f64| OcrRawLine {
                    text,
                    confidence,
                    quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                    polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                };
                out.push(vec![
                    line(format!("batch_p{}_keep", idx + 1), 0.85),
                    line(format!("batch_p{}_noise", idx + 1), 0.30),
                ]);
                on_page_done(idx + 1);
            }
            Some(Ok(out))
        }
    }

    #[test]
    fn batch_backend_path_preserves_order_filtering_and_progress() {
        let dummy_img = DynamicImage::ImageRgb8(RgbImage::new(200, 300));
        let rendered: Vec<RenderedOcrPage> = (1..=3)
            .map(|n| RenderedOcrPage {
                layout: OutputPageLayout {
                    output_page_number: n,
                    source_input_page: n.div_ceil(2),
                    crop_box: PdfRect::new(0.0, 0.0, 400.0, 600.0),
                    rotation: Rotation::Deg0,
                },
                image: dummy_img.clone(),
                width_px: 200,
                height_px: 300,
            })
            .collect();
        let mut backend = BatchMockBackend {
            sequential_calls: 0,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let res = extract_ocr_on_rendered_pages(
            &rendered,
            &OcrOptions::default(),
            &mut backend,
            Some(&|done, total| seen.borrow_mut().push((done, total))),
        )
        .unwrap();
        assert_eq!(backend.sequential_calls, 0, "batch path must be used");
        assert_eq!(*seen.borrow(), vec![(1, 3), (2, 3), (3, 3)]);
        assert_eq!(res.total_lines, 3);
        for (idx, page) in res.pages.iter().enumerate() {
            assert_eq!(page.output_page_number, idx + 1);
            assert_eq!(page.lines.len(), 1);
            assert_eq!(page.lines[0].text, format!("batch_p{}_keep", idx + 1));
        }
    }

    struct StreamingMockBackend {
        live: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        peak: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        cancel_after_page: Option<(usize, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    }

    impl OcrBackend for StreamingMockBackend {
        fn supports_page_stream(&self) -> bool {
            true
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            panic!("streaming path must not call recognize_image");
        }

        fn recognize_page_stream(
            &mut self,
            total_pages: usize,
            pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
            on_page_done: &mut dyn FnMut(usize),
            cancel: Option<&std::sync::atomic::AtomicBool>,
        ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
            let mut out = Vec::with_capacity(total_pages);
            for (idx, item) in pages.enumerate() {
                if let Err(err) = check_cancel(cancel) {
                    return Some(Err(err));
                }
                let img = match item {
                    Ok(img) => img,
                    Err(err) => return Some(Err(err)),
                };
                // Track live pages currently held across producer + consumer.
                let cur = self.live.load(std::sync::atomic::Ordering::SeqCst);
                self.peak
                    .fetch_max(cur, std::sync::atomic::Ordering::SeqCst);
                out.push(vec![
                    OcrRawLine {
                        text: format!("stream_p{}_keep", idx + 1),
                        confidence: 0.9,
                        quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                        polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                    },
                    OcrRawLine {
                        text: format!("stream_p{}_noise", idx + 1),
                        confidence: 0.2,
                        quad: [[10.0, 60.0], [120.0, 60.0], [120.0, 85.0], [10.0, 85.0]],
                        polygon: vec![[10.0, 60.0], [120.0, 60.0], [120.0, 85.0], [10.0, 85.0]],
                    },
                ]);
                let width = img.width();
                drop(img);
                self.live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                assert!(width > 0);
                on_page_done(idx + 1);
                if let Some((target, flag)) = &self.cancel_after_page
                    && idx + 1 == *target
                {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            Some(Ok(out))
        }
    }

    #[test]
    fn streaming_ocr_bounds_live_pages_preserves_order_and_progress() {
        let live = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let peak = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let mut backend = StreamingMockBackend {
            live: live.clone(),
            peak: peak.clone(),
            cancel_after_page: None,
        };
        let total = 8usize;
        let seen = std::cell::RefCell::new(Vec::new());
        let first_img = DynamicImage::ImageRgb8(RgbImage::new(16, 16));
        let prod_live = live.clone();
        let (raw_pages, dims) = run_streaming_ocr(
            total,
            first_img,
            (16, 16),
            &mut backend,
            Some(&|done, t| seen.borrow_mut().push((done, t))),
            None,
            move |tx| {
                for idx in 1..total {
                    prod_live.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let img = DynamicImage::ImageRgb8(RgbImage::new(16 + idx as u32, 16));
                    if tx.send(Ok((idx, img, 16 + idx as u32, 16))).is_err() {
                        prod_live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        break;
                    }
                }
            },
        )
        .unwrap();
        assert_eq!(live.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            peak.load(std::sync::atomic::Ordering::SeqCst) <= 2,
            "peak live pages must be <= 2, got {}",
            peak.load(std::sync::atomic::Ordering::SeqCst)
        );
        assert_eq!(
            *seen.borrow(),
            (1..=total).map(|d| (d, total)).collect::<Vec<_>>()
        );
        assert_eq!(raw_pages.len(), total);
        assert_eq!(dims[7], (23, 16));
        assert_eq!(raw_pages[0][0].text, "stream_p1_keep");
        assert_eq!(raw_pages[7][0].text, "stream_p8_keep");
    }

    #[test]
    fn streaming_ocr_cancel_and_producer_error_finish_without_deadlock() {
        // Cancel after page 2 stops producer cleanly without deadlocking sync_channel(0).
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let live = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let peak = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let mut backend = StreamingMockBackend {
            live: live.clone(),
            peak,
            cancel_after_page: Some((2, cancel.clone())),
        };
        let first_img = DynamicImage::ImageRgb8(RgbImage::new(8, 8));
        let err = run_streaming_ocr(
            8,
            first_img,
            (8, 8),
            &mut backend,
            None,
            Some(&cancel),
            |tx| {
                for idx in 1..8usize {
                    let img = DynamicImage::ImageRgb8(RgbImage::new(8, 8));
                    if tx.send(Ok((idx, img, 8, 8))).is_err() {
                        break;
                    }
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");

        // Producer error propagates to caller without hanging.
        let mut err_backend = StreamingMockBackend {
            live: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            peak: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            cancel_after_page: None,
        };
        let first_img = DynamicImage::ImageRgb8(RgbImage::new(8, 8));
        let err = run_streaming_ocr(4, first_img, (8, 8), &mut err_backend, None, None, |tx| {
            let _ = tx.send(Err(PdfukeiError::VisualRender("boom".to_string())));
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::VisualRender(_)), "{err:?}");
    }

    #[test]
    fn split_doc_non_streaming_backend_processes_pages_sequentially() {
        use lopdf::dictionary;
        let mut doc = lopdf::Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        let mut layout = Vec::new();
        for i in 1..=3usize {
            let content_id = doc.add_object(lopdf::Stream::new(dictionary! {}, Vec::new()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
                "Contents" => content_id,
                "Resources" => dictionary! {},
            });
            kids.push(lopdf::Object::Reference(page_id));
            layout.push(OutputPageLayout {
                output_page_number: i,
                source_input_page: i,
                crop_box: PdfRect::new(0.0, 0.0, 200.0, 200.0),
                rotation: Rotation::Deg0,
            });
        }
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => 3,
            }),
        );
        let cat_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", cat_id);

        let mut backend = CountingMockBackend {
            warmups: 0,
            runs: 0,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let opts = OcrOptions {
            dpi: 72.0,
            ..OcrOptions::default()
        };
        let res = extract_ocr_on_split_document_with_progress_and_cancel(
            &mut doc,
            &layout,
            &opts,
            &mut backend,
            Some(&|done, total| seen.borrow_mut().push((done, total))),
            None,
        )
        .unwrap();
        assert_eq!(backend.warmups, 1);
        assert_eq!(backend.runs, 3);
        assert_eq!(*seen.borrow(), vec![(1, 3), (2, 3), (3, 3)]);
        assert_eq!(res.total_lines, 3);
        assert_eq!(res.pages[0].lines[0].text, "p1_keep");
        assert_eq!(res.pages[2].lines[0].text, "p3_keep");
    }

    fn build_distinct_width_doc_and_layout(page_count: usize) -> (Document, Vec<OutputPageLayout>) {
        use lopdf::dictionary;
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        let mut layout = Vec::new();
        for i in 0..page_count {
            let width = (100 + i * 10) as f64;
            let content_id = doc.add_object(lopdf::Stream::new(dictionary! {}, Vec::new()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), (width as i64).into(), 100.into()],
                "Contents" => content_id,
                "Resources" => dictionary! {},
            });
            kids.push(lopdf::Object::Reference(page_id));
            layout.push(OutputPageLayout {
                output_page_number: i + 1,
                source_input_page: i + 1,
                crop_box: PdfRect::new(0.0, 0.0, width, 100.0),
                rotation: Rotation::Deg0,
            });
        }
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => page_count as i64,
            }),
        );
        let cat_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", cat_id);
        (doc, layout)
    }

    struct WidthTaggedMockBackend {
        streaming: bool,
        warmups: usize,
        seen_pages: usize,
    }

    impl WidthTaggedMockBackend {
        fn raw_lines_for_image(image: &DynamicImage) -> Vec<OcrRawLine> {
            let idx = (image.width().saturating_sub(100)) / 10;
            let text = match idx {
                0 => "2026年度 テスト中学校 入学試験問題 社会",
                11 => "テスト中学校 解答用紙",
                _ => "本文テキスト",
            };
            vec![OcrRawLine {
                text: format!("{text} (p{})", idx + 1),
                confidence: 0.95,
                quad: [[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
                polygon: vec![[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
            }]
        }
    }

    impl OcrBackend for WidthTaggedMockBackend {
        fn supports_page_stream(&self) -> bool {
            self.streaming
        }

        fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
            self.warmups += 1;
            Ok(())
        }

        fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            self.seen_pages += 1;
            Ok(Self::raw_lines_for_image(image))
        }

        fn recognize_page_stream(
            &mut self,
            total_pages: usize,
            pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
            on_page_done: &mut dyn FnMut(usize),
            cancel: Option<&std::sync::atomic::AtomicBool>,
        ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
            let mut out = Vec::with_capacity(total_pages);
            for (pos, item) in pages.enumerate() {
                if let Err(err) = check_cancel(cancel) {
                    return Some(Err(err));
                }
                let img = match item {
                    Ok(img) => img,
                    Err(err) => return Some(Err(err)),
                };
                self.seen_pages += 1;
                out.push(Self::raw_lines_for_image(&img));
                on_page_done(pos + 1);
            }
            Some(Ok(out))
        }
    }

    #[test]
    fn extract_ocr_on_selected_pages_runs_only_sampled_pages_in_streaming_and_sequential_modes() {
        let opts = OcrOptions {
            dpi: 72.0,
            ..OcrOptions::default()
        };
        let selected = crate::ai::heuristic::sampled_page_indices(12);
        assert_eq!(selected, vec![0, 1, 2, 10, 11]);

        let (mut full_doc, full_layout) = build_distinct_width_doc_and_layout(12);
        let mut full_backend = WidthTaggedMockBackend {
            streaming: false,
            warmups: 0,
            seen_pages: 0,
        };
        let full_res = extract_ocr_on_split_document_with_progress_and_cancel(
            &mut full_doc,
            &full_layout,
            &opts,
            &mut full_backend,
            None,
            None,
        )
        .unwrap();
        assert_eq!(full_backend.seen_pages, 12);
        let full_pages: Vec<String> = full_res.pages.iter().map(|p| p.full_text()).collect();
        let full_refs: Vec<&str> = full_pages.iter().map(String::as_str).collect();

        for streaming in [false, true] {
            let (mut doc, layout) = build_distinct_width_doc_and_layout(12);
            let mut backend = WidthTaggedMockBackend {
                streaming,
                warmups: 0,
                seen_pages: 0,
            };
            let seen_progress = std::cell::RefCell::new(Vec::new());
            let res = extract_ocr_on_selected_pages_with_progress_and_cancel(
                &mut doc,
                &layout,
                &selected,
                &opts,
                &mut backend,
                Some(&|done, total| seen_progress.borrow_mut().push((done, total))),
                None,
            )
            .unwrap();
            assert_eq!(backend.warmups, 1, "streaming={streaming}");
            assert_eq!(backend.seen_pages, 5, "streaming={streaming}");
            assert_eq!(
                *seen_progress.borrow(),
                vec![(1, 5), (2, 5), (3, 5), (4, 5), (5, 5)],
                "streaming={streaming}"
            );
            let nums: Vec<usize> = res.pages.iter().map(|p| p.output_page_number).collect();
            assert_eq!(nums, vec![1, 2, 3, 11, 12], "streaming={streaming}");
            assert_eq!(res.pages[4].image_width_px, 210, "streaming={streaming}");

            let mut sparse_pages = vec![String::new(); layout.len()];
            for (&page_idx, page) in selected.iter().zip(&res.pages) {
                sparse_pages[page_idx] = page.full_text();
            }
            let sparse_refs: Vec<&str> = sparse_pages.iter().map(String::as_str).collect();
            assert_eq!(
                crate::ai::metadata_context(&sparse_pages),
                crate::ai::metadata_context(&full_pages),
                "streaming={streaming}"
            );
            assert_eq!(
                crate::ai::heuristic::sample_apple_context(&sparse_refs),
                crate::ai::heuristic::sample_apple_context(&full_refs),
                "streaming={streaming}"
            );
            assert_eq!(
                crate::ai::heuristic::suggest_for_text(&crate::ai::metadata_context(&sparse_pages)),
                crate::ai::heuristic::suggest_for_text(&crate::ai::metadata_context(&full_pages)),
                "streaming={streaming}"
            );
        }

        // Empty selection does zero backend calls; out-of-bounds fails cleanly.
        let (mut empty_sel_doc, empty_sel_layout) = build_distinct_width_doc_and_layout(3);
        let mut backend = WidthTaggedMockBackend {
            streaming: false,
            warmups: 0,
            seen_pages: 0,
        };
        let empty_res = extract_ocr_on_selected_pages_with_progress_and_cancel(
            &mut empty_sel_doc,
            &empty_sel_layout,
            &[],
            &opts,
            &mut backend,
            None,
            None,
        )
        .unwrap();
        assert_eq!(empty_res.pages.len(), 0);
        assert_eq!(backend.warmups, 0);
        assert_eq!(backend.seen_pages, 0);

        let err = extract_ocr_on_selected_pages_with_progress_and_cancel(
            &mut empty_sel_doc,
            &empty_sel_layout,
            &[0, 3],
            &opts,
            &mut backend,
            None,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)), "{err:?}");

        let (mut zero_doc, zero_layout) = build_distinct_width_doc_and_layout(0);
        let err = extract_ocr_on_selected_pages_with_progress_and_cancel(
            &mut zero_doc,
            &zero_layout,
            &[0],
            &opts,
            &mut backend,
            None,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)), "{err:?}");
    }
}
