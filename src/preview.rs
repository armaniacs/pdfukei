//! Non-destructive PDF page inspection and PNG preview rendering for GUI/library consumers.

use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;

use crate::detector::{
    DetectedDirection, DropReason, HalfKeepReason, KeepReason, PageMetrics, PageOverride,
    SplitDecision, SplitReason, analyze_document,
};
use crate::splitter::{SplitOptions, read_page_effective_box, read_page_rotation};
use crate::{PdfukeiError, Result};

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
pub fn inspect_pdf_file(input: &Path, options: &SplitOptions) -> Result<PdfInspection> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    inspect_pdf_bytes(raw_bytes, options)
}

/// In-memory PDF inspection.
pub fn inspect_pdf_bytes(raw_bytes: Vec<u8>, options: &SplitOptions) -> Result<PdfInspection> {
    options.validate()?;

    let pdf_bytes = Arc::new(raw_bytes);
    let doc = Document::load_mem(&pdf_bytes).map_err(PdfukeiError::PdfParse)?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        return Err(PdfukeiError::EmptyPdf);
    }

    let mut metrics = Vec::with_capacity(page_map.len());
    let mut rotations = Vec::with_capacity(page_map.len());

    for (page_num, page_id) in page_map {
        let effective_box = read_page_effective_box(&doc, page_id).map_err(|e| {
            PdfukeiError::PdfStructure(format!("Failed to read page box on page {page_num}: {e}"))
        })?;
        let rotation = read_page_rotation(&doc, page_id).map_err(|e| {
            PdfukeiError::PdfStructure(format!("Failed to read /Rotate on page {page_num}: {e}"))
        })?;
        let (display_width, display_height) = effective_box.display_size(rotation);
        metrics.push(PageMetrics {
            page_number: page_num as usize,
            display_width,
            display_height,
        });
        rotations.push(rotation.degrees());
    }

    let config = options.to_detector_config();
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
            action: det.decision.action_code(),
            auto_action: det.auto_decision.action_code(),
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
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number",
        });
    }
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    render_page_preview_png_bytes(raw_bytes, page_number, max_width)
}

/// In-memory PNG preview renderer for a 1-based page number.
pub fn render_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    if page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number",
        });
    }
    let pdf = Pdf::new(Arc::new(raw_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!("Failed to parse PDF for preview rendering: {e:?}"))
    })?;
    let pages = pdf.pages();
    let page = pages
        .get(page_number - 1)
        .ok_or(PdfukeiError::PageOutOfRange {
            page: page_number,
            total: pages.len(),
        })?;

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
        .map_err(|e| PdfukeiError::VisualRender(format!("Failed to encode preview PNG: {e:?}")))?;

    Ok(RenderedPreview {
        png_bytes,
        width,
        height,
    })
}

/// Render a [`PdfInspection`] as a machine-readable JSON value.
///
/// The key set is the stable contract for agents and scripts: document-level
/// counts plus one entry per page with `action`, `auto_action`, `reason_code`,
/// and `manual_override` (`null` when the decision is fully automatic).
pub fn inspection_to_json(inspection: &PdfInspection) -> serde_json::Value {
    serde_json::json!({
        "input_pages": inspection.input_pages,
        "split_count": inspection.split_count,
        "dropped_count": inspection.dropped_count,
        "output_pages": inspection.output_pages,
        "detected_direction": inspection.detected_direction.code(),
        "effective_rtl": inspection.effective_rtl,
        "direction_reason": inspection.direction_reason,
        "pages": inspection.pages.iter().map(|pg| serde_json::json!({
            "page_number": pg.page_number,
            "display_width": pg.display_width,
            "display_height": pg.display_height,
            "aspect_ratio": pg.aspect_ratio,
            "rotation_degrees": pg.rotation_degrees,
            "should_split": pg.should_split,
            "auto_should_split": pg.auto_should_split,
            "action": pg.action,
            "auto_action": pg.auto_action,
            "whole_page_blank": pg.whole_page_blank,
            "left_half_blank": pg.left_half_blank,
            "right_half_blank": pg.right_half_blank,
            "manual_override": pg.manual_override.map(PageOverride::as_code),
            "reason_code": pg.reason_code,
            "reason_text": pg.reason_text,
        })).collect::<Vec<_>>(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_inspection() -> PdfInspection {
        PdfInspection {
            input_pages: 2,
            split_count: 1,
            dropped_count: 0,
            output_pages: 3,
            detected_direction: DetectedDirection::HorizontalLtr,
            effective_rtl: false,
            direction_reason: "test".to_string(),
            pages: vec![
                PageInspection {
                    page_number: 1,
                    display_width: 400.0,
                    display_height: 600.0,
                    aspect_ratio: 400.0 / 600.0,
                    rotation_degrees: 0,
                    should_split: false,
                    auto_should_split: false,
                    action: "keep",
                    auto_action: "keep",
                    whole_page_blank: false,
                    left_half_blank: false,
                    right_half_blank: false,
                    manual_override: None,
                    reason_code: "keep_ratio",
                    reason_text: "単ページ維持".to_string(),
                    log_line: "Page    1: KEEP".to_string(),
                },
                PageInspection {
                    page_number: 2,
                    display_width: 1000.0,
                    display_height: 600.0,
                    aspect_ratio: 1000.0 / 600.0,
                    rotation_degrees: 0,
                    should_split: true,
                    auto_should_split: true,
                    action: "split",
                    auto_action: "split",
                    whole_page_blank: false,
                    left_half_blank: false,
                    right_half_blank: false,
                    manual_override: Some(PageOverride::ForceSplit),
                    reason_code: "split_manual",
                    reason_text: "手動指定により2分割".to_string(),
                    log_line: "Page    2: SPLIT".to_string(),
                },
            ],
        }
    }

    #[test]
    fn inspection_to_json_exposes_stable_agent_contract() {
        let v = inspection_to_json(&sample_inspection());
        assert_eq!(v["input_pages"], 2);
        assert_eq!(v["split_count"], 1);
        assert_eq!(v["dropped_count"], 0);
        assert_eq!(v["output_pages"], 3);
        assert_eq!(v["detected_direction"], "horizontal_ltr");
        assert_eq!(v["effective_rtl"], false);

        let pages = v["pages"].as_array().expect("pages must be an array");
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0]["action"], "keep");
        assert_eq!(pages[0]["reason_code"], "keep_ratio");
        assert!(pages[0]["manual_override"].is_null());
        assert_eq!(pages[1]["action"], "split");
        assert_eq!(pages[1]["manual_override"], "split");
    }
}
