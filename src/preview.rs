use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;

use crate::detector::{
    DetectorConfig, KeepReason, PageMetrics, SplitDecision, SplitReason, detect_pages,
};
use crate::splitter::{SplitOptions, read_page_effective_box, read_page_rotation};

/// Per-page inspection result suitable for GUI previews and tables.
#[derive(Debug, Clone)]
pub struct PageInspection {
    pub page_number: usize,
    pub display_width: f64,
    pub display_height: f64,
    pub aspect_ratio: f64,
    pub rotation_degrees: i64,
    pub should_split: bool,
    pub reason_code: &'static str,
    pub reason_text: String,
    pub log_line: String,
}

/// Full document inspection result without writing an output PDF.
#[derive(Debug, Clone)]
pub struct PdfInspection {
    pub input_pages: usize,
    pub split_count: usize,
    pub output_pages: usize,
    pub pages: Vec<PageInspection>,
}

/// Rasterized PNG preview of a single PDF page.
#[derive(Debug, Clone)]
pub struct RenderedPreview {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Inspect a PDF file and classify every page without modifying or saving any file.
pub fn inspect_pdf_file(input: &Path, options: SplitOptions) -> Result<PdfInspection> {
    let raw_bytes =
        std::fs::read(input).with_context(|| format!("Failed to read PDF: {}", input.display()))?;
    inspect_pdf_bytes(raw_bytes, options)
}

/// In-memory PDF inspection.
pub fn inspect_pdf_bytes(raw_bytes: Vec<u8>, options: SplitOptions) -> Result<PdfInspection> {
    let pdf_bytes = Arc::new(raw_bytes);
    let doc = Document::load_mem(&pdf_bytes).context("Failed to parse PDF with lopdf")?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        bail!("Input PDF contains no pages");
    }

    let mut metrics = Vec::with_capacity(page_map.len());
    let mut rotations = Vec::with_capacity(page_map.len());

    for (page_num, page_id) in page_map {
        let effective_box = read_page_effective_box(&doc, page_id)
            .with_context(|| format!("Failed to read page box on page {page_num}"))?;
        let rotation = read_page_rotation(&doc, page_id)
            .with_context(|| format!("Failed to read /Rotate on page {page_num}"))?;
        let (display_width, display_height) = effective_box.display_size(rotation);
        metrics.push(PageMetrics {
            page_number: page_num as usize,
            display_width,
            display_height,
        });
        rotations.push(rotation.degrees());
    }

    let config = DetectorConfig {
        ratio: options.ratio,
        no_visual: options.no_visual,
        gutter_threshold: options.gutter_threshold,
    };
    let detections = detect_pages(pdf_bytes, &metrics, config)?;

    let mut split_count = 0usize;
    let mut pages = Vec::with_capacity(detections.len());

    for ((metric, rot_deg), det) in metrics.iter().zip(rotations).zip(detections.iter()) {
        let should_split = det.decision.should_split();
        if should_split {
            split_count += 1;
        }
        let (reason_code, reason_text) = describe_decision(&det.decision);
        pages.push(PageInspection {
            page_number: metric.page_number,
            display_width: metric.display_width,
            display_height: metric.display_height,
            aspect_ratio: det.aspect_ratio,
            rotation_degrees: rot_deg,
            should_split,
            reason_code,
            reason_text,
            log_line: det.format_log(),
        });
    }

    let input_pages = pages.len();
    let output_pages = input_pages + split_count;

    Ok(PdfInspection {
        input_pages,
        split_count,
        output_pages,
        pages,
    })
}

/// Render a 1-based page from a PDF file into a PNG image scaled to fit `max_width`.
pub fn render_page_preview_png(
    input: &Path,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    if page_number == 0 {
        bail!("page_number must be 1-based");
    }
    let raw_bytes =
        std::fs::read(input).with_context(|| format!("Failed to read PDF: {}", input.display()))?;
    render_page_preview_png_bytes(raw_bytes, page_number, max_width)
}

/// In-memory PNG preview renderer for a 1-based page number.
pub fn render_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    if page_number == 0 {
        bail!("page_number must be 1-based");
    }
    let pdf = Pdf::new(Arc::new(raw_bytes))
        .map_err(|e| anyhow!("Failed to parse PDF for preview rendering: {e:?}"))?;
    let pages = pdf.pages();
    let page = pages
        .get(page_number - 1)
        .ok_or_else(|| anyhow!("Page {page_number} out of range (total {})", pages.len()))?;

    let (base_w, _base_h) = page.render_dimensions();
    let target_w = max_width.clamp(200.0, 2000.0);
    let scale = if base_w > 0.0 {
        (target_w / base_w).clamp(0.4, 2.0)
    } else {
        1.0
    };

    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..Default::default()
        },
    );

    let width = pixmap.width() as u32;
    let height = pixmap.height() as u32;
    let png_bytes = pixmap
        .into_png()
        .map_err(|e| anyhow!("Failed to encode preview PNG: {e:?}"))?;

    Ok(RenderedPreview {
        png_bytes,
        width,
        height,
    })
}

fn describe_decision(decision: &SplitDecision) -> (&'static str, String) {
    match decision {
        SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold) => (
            "keep_ratio",
            "単ページ維持（アスペクト比がしきい値未満）".to_string(),
        ),
        SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev }) => (
            "keep_blank",
            format!("単ページ維持（白紙判定: 全体σ={page_stddev:.1}）"),
        ),
        SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
            min_col_stddev,
            page_stddev,
        }) => (
            "keep_figure",
            format!(
                "横長図表として維持（中央に描画あり: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
            ),
        ),
        SplitDecision::KeepSingle(KeepReason::RenderError { message }) => (
            "keep_error",
            format!("単ページ維持（レンダリング失敗: {message}）"),
        ),
        SplitDecision::SplitSpread(SplitReason::AspectRatioOnly) => (
            "split_ratio",
            "見開き分割（アスペクト比判定のみ）".to_string(),
        ),
        SplitDecision::SplitSpread(SplitReason::VisualGutter {
            min_col_stddev,
            page_stddev,
        }) => (
            "split_gutter",
            format!("見開き分割（ノド検出: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"),
        ),
    }
}
