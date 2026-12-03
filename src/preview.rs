use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;

use crate::detector::{
    DetectedDirection, DetectorConfig, DropReason, HalfKeepReason, KeepReason, PageMetrics,
    PageOverride, SplitDecision, SplitReason, analyze_document,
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
    pub auto_should_split: bool,
    /// Action code: `"split"`, `"keep"`, `"left"`, `"right"`, or `"drop"`.
    pub action: &'static str,
    /// Automatic action code before manual override.
    pub auto_action: &'static str,
    pub whole_page_blank: bool,
    pub left_half_blank: bool,
    pub right_half_blank: bool,
    pub manual_override: Option<PageOverride>,
    pub reason_code: &'static str,
    pub reason_text: String,
    pub log_line: String,
}

/// Full document inspection result without writing an output PDF.
#[derive(Debug, Clone)]
pub struct PdfInspection {
    pub input_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub output_pages: usize,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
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
        direction_mode: options.resolved_direction_mode(),
        drop_blank_pages: options.drop_blank_pages,
        page_overrides: options.page_overrides.clone(),
    };
    let analysis = analyze_document(&doc, pdf_bytes, &metrics, &config)?;

    let mut split_count = 0usize;
    let mut dropped_count = 0usize;
    let mut output_pages = 0usize;
    let mut pages = Vec::with_capacity(analysis.detections.len());

    for ((metric, rot_deg), det) in metrics
        .iter()
        .zip(rotations)
        .zip(analysis.detections.iter())
    {
        let should_split = det.decision.should_split();
        if should_split {
            split_count += 1;
        }
        if matches!(
            det.decision,
            SplitDecision::DropPage(_)
                | SplitDecision::KeepLeftOnly(_)
                | SplitDecision::KeepRightOnly(_)
        ) {
            dropped_count += 1;
        }
        output_pages += det.decision.output_page_count();

        let (reason_code, reason_text) = describe_decision(&det.decision);
        pages.push(PageInspection {
            page_number: metric.page_number,
            display_width: metric.display_width,
            display_height: metric.display_height,
            aspect_ratio: det.aspect_ratio,
            rotation_degrees: rot_deg,
            should_split,
            auto_should_split: det.auto_decision.should_split(),
            action: decision_action_code(&det.decision),
            auto_action: decision_action_code(&det.auto_decision),
            whole_page_blank: det.whole_page_blank,
            left_half_blank: det.left_half_blank,
            right_half_blank: det.right_half_blank,
            manual_override: det.manual_override,
            reason_code,
            reason_text,
            log_line: det.format_log(),
        });
    }

    let input_pages = pages.len();

    Ok(PdfInspection {
        input_pages,
        split_count,
        dropped_count,
        output_pages,
        detected_direction: analysis.detected_direction,
        effective_rtl: analysis.effective_rtl,
        direction_reason: analysis.direction_reason,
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

fn decision_action_code(decision: &SplitDecision) -> &'static str {
    match decision {
        SplitDecision::SplitSpread(_) => "split",
        SplitDecision::KeepSingle(_) => "keep",
        SplitDecision::KeepLeftOnly(_) => "left",
        SplitDecision::KeepRightOnly(_) => "right",
        SplitDecision::DropPage(_) => "drop",
    }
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
        SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
            vertical_rules,
            horizontal_rules,
            crossing_lines,
        }) => (
            "keep_answer_sheet",
            format!(
                "解答用紙・グリッド構造を検出（縦罫={vertical_rules}, 横罫={horizontal_rules}, 中央横断={crossing_lines}）"
            ),
        ),
        SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
            contiguous_cols,
            required_cols,
        }) => (
            "keep_narrow_gap",
            format!(
                "単ページ維持（中央の白隙間が狭いためノド対象外: {contiguous_cols}px < {required_cols}px）"
            ),
        ),
        SplitDecision::KeepSingle(KeepReason::ManualOverride) => {
            ("keep_manual", "手動指定により単ページ維持".to_string())
        }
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
        SplitDecision::SplitSpread(SplitReason::ManualOverride) => {
            ("split_manual", "手動指定により2分割".to_string())
        }
        SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => (
            "left_blank_right",
            format!("左ページのみ出力（右半分がほぼ白紙: σ={blank_half_stddev:.1}）"),
        ),
        SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride) => (
            "left_manual",
            "手動指定により左半分のみ出力（右半分を削除）".to_string(),
        ),
        SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => (
            "right_blank_left",
            format!("右ページのみ出力（左半分がほぼ白紙: σ={blank_half_stddev:.1}）"),
        ),
        SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride) => (
            "right_manual",
            "手動指定により右半分のみ出力（左半分を削除）".to_string(),
        ),
        SplitDecision::DropPage(DropReason::BlankPage { page_stddev }) => (
            "drop_blank",
            format!("ほぼ白紙のためページ削除（全体σ={page_stddev:.1}）"),
        ),
        SplitDecision::DropPage(DropReason::ManualOverride) => {
            ("drop_manual", "手動指定によりページ削除".to_string())
        }
    }
}
