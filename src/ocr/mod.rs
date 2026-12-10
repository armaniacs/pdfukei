//! On-device Japanese OCR pipeline (`pure-onnx-ocr` + `hayro` post-split rasterization).

pub mod model_store;
pub mod reading_order;
pub mod render;
pub mod text_normalize;

use std::path::{Path, PathBuf};

use image::DynamicImage;
use lopdf::Document;
use pure_onnx_ocr::{OcrEngine, OcrEngineBuilder, min_area_quad};

use crate::geometry::PdfRect;
use crate::splitter::{OutputPageLayout, SplitOptions, split_pdf_bytes};
use crate::{PdfukeiError, Result};

pub use model_store::{
    ModelStoreContext, OcrModelSource, OcrModelVariant, OfficialModelAsset, ResolvedModelPaths,
    resolve_model_paths,
};
pub use reading_order::{OcrRawLine, OcrTextLine, filter_and_sort_lines};
pub use render::{DEFAULT_OCR_DPI, RenderedOcrPage, render_split_document_pages};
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
    pub model: OcrModelVariant,
    pub model_dir: Option<PathBuf>,
    pub min_score: f64,
    pub dpi: f32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            model: OcrModelVariant::default(),
            model_dir: None,
            min_score: DEFAULT_OCR_MIN_SCORE,
            dpi: DEFAULT_OCR_DPI,
        }
    }
}

impl OcrOptions {
    /// Validate confidence bounds (`0.0..=1.0`) and positive finite DPI.
    pub fn validate(&self) -> Result<()> {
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
    pub model: OcrModelVariant,
    pub model_source: OcrModelSource,
    pub min_score: f64,
    pub total_lines: usize,
    pub pages: Vec<OcrPageResult>,
}

impl OcrDocumentResult {
    /// Serialize into the stable CLI/agent JSON schema under `"ocr"`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "model": self.model.as_code(),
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

    /// Warm up inference plans once for the first page's dimensions.
    fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
        Ok(())
    }

    /// Run detection + recognition on an upright RGB page image.
    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>>;
}

/// Production `pure-onnx-ocr` (`tract-onnx`) backend that initializes `OcrEngine` once,
/// runs `warmup` once on the first page size, and reuses compiled plans across pages.
pub struct PureOnnxOcrBackend {
    engine: OcrEngine,
    source: OcrModelSource,
    warmed_up: bool,
    warmup_count: usize,
    run_count: usize,
}

impl PureOnnxOcrBackend {
    /// Resolve model directories using [`ModelStoreContext::from_process_env`] and build [`OcrEngine`].
    pub fn from_options(options: &OcrOptions) -> Result<Self> {
        options.validate()?;
        let ctx = ModelStoreContext::from_process_env(options.model_dir.clone());
        let resolved = resolve_model_paths(options.model, &ctx)?;
        Self::from_resolved(&resolved)
    }

    /// Build [`OcrEngine`] directly from already-resolved `det` and `rec` model directories.
    pub fn from_resolved(resolved: &ResolvedModelPaths) -> Result<Self> {
        let engine = OcrEngineBuilder::new()
            .det_model_dir(&resolved.det_dir)
            .rec_model_dir(&resolved.rec_dir)
            .det_postprocess_from_model_config(true)
            .det_limit_side_len(DEFAULT_OCR_DET_LIMIT_SIDE_LEN)
            .build()
            .map_err(|e| {
                PdfukeiError::OcrModel(format!("Failed to initialize pure-onnx-ocr: {e}"))
            })?;

        Ok(Self {
            engine,
            source: resolved.source,
            warmed_up: false,
            warmup_count: 0,
            run_count: 0,
        })
    }

    /// Number of times `OcrEngine::warmup` was executed on this backend instance.
    pub fn warmup_count(&self) -> usize {
        self.warmup_count
    }

    /// Number of page images processed by this single `OcrEngine` instance.
    pub fn run_count(&self) -> usize {
        self.run_count
    }
}

impl OcrBackend for PureOnnxOcrBackend {
    fn model_source(&self) -> OcrModelSource {
        self.source
    }

    fn warmup_once(&mut self, width: u32, height: u32) -> Result<()> {
        if !self.warmed_up {
            self.engine.warmup(width, height).map_err(|e| {
                PdfukeiError::OcrInference(format!("OCR engine warmup failed: {e}"))
            })?;
            self.warmed_up = true;
            self.warmup_count += 1;
        }
        Ok(())
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        self.run_count += 1;
        let results = self
            .engine
            .run_from_image(image)
            .map_err(|e| PdfukeiError::OcrInference(e.to_string()))?;

        let mut lines = Vec::with_capacity(results.len());
        for r in results {
            let mut polygon: Vec<[f64; 2]> = r
                .bounding_box
                .exterior()
                .points()
                .map(|p| [p.x(), p.y()])
                .collect();
            // `geo_types::Polygon` closes its exterior ring (last == first); strip duplicate tail if >= 5 pts.
            if polygon.len() >= 5 && polygon.first() == polygon.last() {
                polygon.pop();
            }
            if polygon.len() < 4 {
                continue;
            }

            let quad = match min_area_quad(&r.bounding_box) {
                Some(q) => [
                    [q[0].0, q[0].1],
                    [q[1].0, q[1].1],
                    [q[2].0, q[2].1],
                    [q[3].0, q[3].1],
                ],
                None => fallback_aabb_quad(&polygon),
            };

            lines.push(OcrRawLine {
                text: r.text,
                confidence: f64::from(r.confidence),
                quad,
                polygon,
            });
        }
        Ok(lines)
    }
}

fn fallback_aabb_quad(polygon: &[[f64; 2]]) -> [[f64; 2]; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in polygon {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [
        [min_x, min_y],
        [max_x, min_y],
        [max_x, max_y],
        [min_x, max_y],
    ]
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
    let mut backend = PureOnnxOcrBackend::from_options(ocr_options)?;
    let (mut split_doc, report) = split_pdf_bytes(raw_bytes, split_options)?;
    extract_ocr_on_split_document(
        &mut split_doc,
        &report.output_layout,
        ocr_options,
        &mut backend,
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
    ocr_options.validate()?;
    let rendered_pages = render_split_document_pages(split_doc, output_layout, ocr_options.dpi)?;
    extract_ocr_on_rendered_pages(&rendered_pages, ocr_options, backend, progress)
}

/// Run OCR across pre-rendered output pages, warming up once and filtering/sorting lines per page.
pub fn extract_ocr_on_rendered_pages<B: OcrBackend + ?Sized>(
    rendered_pages: &[RenderedOcrPage],
    ocr_options: &OcrOptions,
    backend: &mut B,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<OcrDocumentResult> {
    ocr_options.validate()?;

    if let Some(first) = rendered_pages.first() {
        backend.warmup_once(first.width_px, first.height_px)?;
    }

    let total = rendered_pages.len();
    let mut pages = Vec::with_capacity(total);
    let mut total_lines = 0usize;

    for (idx, page) in rendered_pages.iter().enumerate() {
        let raw_lines = backend.recognize_image(&page.image)?;
        let (lines, vertical_layout) = filter_and_sort_lines(raw_lines, ocr_options.min_score);
        total_lines += lines.len();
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
        if let Some(report) = progress {
            report(idx + 1, total);
        }
    }

    Ok(OcrDocumentResult {
        model: ocr_options.model,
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
}
