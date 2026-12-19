//! On-device Japanese OCR pipeline (pluggable engines + `hayro` post-split rasterization).

pub mod engine;
pub mod engines;
pub mod measurement;
pub mod model_store;
pub mod orono_model_store;
pub mod reading_order;
pub mod render;
pub mod text_normalize;

use std::path::{Path, PathBuf};

use image::DynamicImage;
use lopdf::Document;
use sha2::{Digest, Sha256};

use crate::fingerprint::{digest_f64, digest_str};

use crate::geometry::PdfRect;
use crate::splitter::{OutputPageLayout, SplitOptions, split_pdf_bytes};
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
    /// Experimental: redraw high-confidence OCR lines as visible vector text.
    pub retypeset: bool,
    /// Optional explicit font file for experimental OCR retypesetting.
    pub retypeset_font: Option<PathBuf>,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            engine: DEFAULT_ENGINE_ID.to_string(),
            model: None,
            model_dir: None,
            min_score: DEFAULT_OCR_MIN_SCORE,
            dpi: DEFAULT_OCR_DPI,
            retypeset: false,
            retypeset_font: None,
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
        h.update([u8::from(self.retypeset)]);
        match &self.retypeset_font {
            Some(path) => {
                h.update([1]);
                digest_str(h, &path.to_string_lossy());
            }
            None => h.update([0]),
        }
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
}

/// Run spread splitting in memory and extract OCR across all resulting output pages from a PDF file.
pub fn extract_ocr_from_pdf_file(
    input: &Path,
    split_options: &SplitOptions,
    ocr_options: &OcrOptions,
) -> Result<OcrDocumentResult> {
    split_options.validate()?;
    ocr_options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    let mut backend = build_backend(ocr_options)?;
    let (mut split_doc, report) = split_pdf_bytes(raw_bytes, split_options)?;
    extract_ocr_on_split_document(
        &mut split_doc,
        &report.output_layout,
        ocr_options,
        &mut *backend,
    )
}

/// Run OCR across an already-split `lopdf::Document` using a caller-owned (reusable) [`OcrBackend`].
pub fn extract_ocr_on_split_document<B: OcrBackend + ?Sized>(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut B,
) -> Result<OcrDocumentResult> {
    extract_ocr_on_split_document_with_progress(
        split_doc,
        output_layout,
        ocr_options,
        backend,
        None,
    )
}

/// [`extract_ocr_on_split_document`] with per-page progress reporting.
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
    ocr_options.validate()?;
    check_ocr_cancel(cancel)?;
    let rendered_pages =
        render_split_document_pages_with_cancel(split_doc, output_layout, ocr_options.dpi, cancel)?;
    extract_ocr_on_rendered_pages_with_cancel(
        &rendered_pages,
        ocr_options,
        backend,
        progress,
        cancel,
    )
}

fn check_ocr_cancel(cancel: Option<&std::sync::atomic::AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

fn push_ocr_page_result(
    pages: &mut Vec<OcrPageResult>,
    total_lines: &mut usize,
    page: &RenderedOcrPage,
    raw_lines: Vec<OcrRawLine>,
    min_score: f64,
) {
    let (lines, vertical_layout) = filter_and_sort_lines(raw_lines, min_score);
    *total_lines += lines.len();
    pages.push(OcrPageResult {
        output_page_number: page.layout.output_page_number,
        source_input_page: page.layout.source_input_page,
        image_width_px: page.width_px,
        image_height_px: page.height_px,
        crop_box: page.layout.crop_box,
        rotation_degrees: page.layout.rotation.degrees(),
        vertical_layout,
        lines,
    });
}

/// Run OCR across pre-rendered output pages, warming up once and filtering/sorting lines per page.
pub fn extract_ocr_on_rendered_pages<B: OcrBackend + ?Sized>(
    rendered_pages: &[RenderedOcrPage],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<OcrDocumentResult> {
    extract_ocr_on_rendered_pages_with_cancel(rendered_pages, ocr_options, backend, progress, None)
}

/// [`extract_ocr_on_rendered_pages`] with cooperative cancellation checked at
/// page boundaries.
pub fn extract_ocr_on_rendered_pages_with_cancel<B: OcrBackend + ?Sized>(
    rendered_pages: &[RenderedOcrPage],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<OcrDocumentResult> {
    ocr_options.validate()?;
    check_ocr_cancel(cancel)?;

    if let Some(first) = rendered_pages.first() {
        backend.warmup_once(first.width_px, first.height_px)?;
    }
    check_ocr_cancel(cancel)?;

    let total = rendered_pages.len();
    let mut pages = Vec::with_capacity(total);
    let mut total_lines = 0usize;

    let images: Vec<&DynamicImage> = rendered_pages.iter().map(|p| &p.image).collect();
    let batch = backend.recognize_images(&images, &mut |done| {
        if let Some(report) = progress {
            report(done, total);
        }
    });
    if let Some(batch) = batch {
        check_ocr_cancel(cancel)?;
        let raw_pages = batch?;
        if raw_pages.len() != total {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR backend returned {} page results for {total} input pages",
                raw_pages.len()
            )));
        }
        for (page, raw_lines) in rendered_pages.iter().zip(raw_pages) {
            check_ocr_cancel(cancel)?;
            push_ocr_page_result(
                &mut pages,
                &mut total_lines,
                page,
                raw_lines,
                ocr_options.min_score,
            );
        }
    } else {
        for (idx, page) in rendered_pages.iter().enumerate() {
            check_ocr_cancel(cancel)?;
            let raw_lines = backend.recognize_image(&page.image)?;
            check_ocr_cancel(cancel)?;
            push_ocr_page_result(
                &mut pages,
                &mut total_lines,
                page,
                raw_lines,
                ocr_options.min_score,
            );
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
        total_lines,
        pages,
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
}
