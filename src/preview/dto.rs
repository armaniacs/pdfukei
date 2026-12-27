//! JSON DTOs and conversions for PDF inspection and text-layer summaries.

use serde::Serialize;

use crate::detector::PageOverride;
use crate::json_contract::snake_case_keys;
use crate::pdf_text::TextLayerPage;

use super::{PageInspection, PdfInspection};

/// One inspected page serialized for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInspectionDto {
    pub page_number: usize,
    pub display_width: f64,
    pub display_height: f64,
    pub aspect_ratio: f64,
    pub rotation_degrees: i64,
    pub should_split: bool,
    pub auto_should_split: bool,
    pub action: &'static str,
    pub auto_action: &'static str,
    pub whole_page_blank: bool,
    pub left_half_blank: bool,
    pub right_half_blank: bool,
    pub top_half_blank: bool,
    pub bottom_half_blank: bool,
    pub split_axis: &'static str,
    pub split_frac: Option<f64>,
    pub manual_override: Option<&'static str>,
    pub reason_code: &'static str,
    pub reason_text: String,
    pub log_line: String,
}

impl From<&PageInspection> for PageInspectionDto {
    fn from(pg: &PageInspection) -> Self {
        // Destructure without `..` so adding a PageInspection field forces
        // updating this single mapping (CLI/GUI contract cannot drift).
        let PageInspection {
            page_number,
            display_width,
            display_height,
            aspect_ratio,
            rotation_degrees,
            should_split,
            auto_should_split,
            action,
            auto_action,
            whole_page_blank,
            left_half_blank,
            right_half_blank,
            top_half_blank,
            bottom_half_blank,
            split_axis,
            split_frac,
            manual_override,
            reason_code,
            reason_text,
            log_line,
        } = pg;
        Self {
            page_number: *page_number,
            display_width: *display_width,
            display_height: *display_height,
            aspect_ratio: *aspect_ratio,
            rotation_degrees: *rotation_degrees,
            should_split: *should_split,
            auto_should_split: *auto_should_split,
            action,
            auto_action,
            whole_page_blank: *whole_page_blank,
            left_half_blank: *left_half_blank,
            right_half_blank: *right_half_blank,
            top_half_blank: *top_half_blank,
            bottom_half_blank: *bottom_half_blank,
            split_axis,
            split_frac: *split_frac,
            manual_override: manual_override.map(PageOverride::as_code),
            reason_code,
            reason_text: reason_text.clone(),
            log_line: log_line.clone(),
        }
    }
}

/// Document-level inspection DTO serialized for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectionDto {
    pub input_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub output_pages: usize,
    pub detected_direction: &'static str,
    pub effective_rtl: bool,
    pub direction_reason: String,
    pub pages: Vec<PageInspectionDto>,
}

impl From<&PdfInspection> for InspectionDto {
    fn from(inspection: &PdfInspection) -> Self {
        let PdfInspection {
            input_pages,
            split_count,
            dropped_count,
            output_pages,
            detected_direction,
            effective_rtl,
            direction_reason,
            pages,
        } = inspection;
        Self {
            input_pages: *input_pages,
            split_count: *split_count,
            dropped_count: *dropped_count,
            output_pages: *output_pages,
            detected_direction: detected_direction.code(),
            effective_rtl: *effective_rtl,
            direction_reason: direction_reason.clone(),
            pages: pages.iter().map(PageInspectionDto::from).collect(),
        }
    }
}

/// One text-layer page entry for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerPageDto {
    pub output_page_number: usize,
    pub source_input_page: usize,
    pub has_text_layer: bool,
}

/// Text-layer presence summary for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerSummaryDto {
    pub pages_with_text: usize,
    pub total_output_pages: usize,
    pub pages: Vec<TextLayerPageDto>,
}

impl TextLayerSummaryDto {
    /// Summarize output pages that already carry a text layer.
    pub fn from_pages(pages: &[TextLayerPage]) -> Self {
        let present: Vec<TextLayerPageDto> = pages
            .iter()
            .filter(|pg| pg.has_text_layer)
            .map(|pg| TextLayerPageDto {
                output_page_number: pg.output_page_number,
                source_input_page: pg.source_input_page,
                has_text_layer: true,
            })
            .collect();
        Self {
            pages_with_text: present.len(),
            total_output_pages: pages.len(),
            pages: present,
        }
    }
}

/// Full inspection response for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectResponseDto {
    pub path: String,
    pub file_name: String,
    #[serde(flatten)]
    pub inspection: InspectionDto,
    pub text_layer: Option<TextLayerSummaryDto>,
}

impl InspectResponseDto {
    pub fn new(
        path: String,
        file_name: String,
        inspection: &PdfInspection,
        text_layer: Option<TextLayerSummaryDto>,
    ) -> Self {
        Self {
            path,
            file_name,
            inspection: InspectionDto::from(inspection),
            text_layer,
        }
    }
}

/// Render a [`PdfInspection`] as a machine-readable JSON value.
///
/// The key set is the stable contract for agents and scripts: document-level
/// counts plus one entry per page with `action`, `auto_action`, `reason_code`,
/// and `manual_override` (`null` when the decision is fully automatic).
pub fn inspection_to_json(inspection: &PdfInspection) -> serde_json::Value {
    let mut value = snake_case_keys(
        serde_json::to_value(InspectionDto::from(inspection))
            .expect("InspectionDto is serializable"),
    );
    if let Some(pages) = value
        .get_mut("pages")
        .and_then(|pages| pages.as_array_mut())
    {
        for page in pages {
            if let Some(object) = page.as_object_mut() {
                // The CLI contract predates `log_line` and stays stable.
                object.remove("log_line");
            }
        }
    }
    value
}

/// Machine-readable embedded-text presence object for CLI dry-run JSON output.
pub fn text_layer_summary_to_json(pages: &[TextLayerPage]) -> serde_json::Value {
    snake_case_keys(
        serde_json::to_value(TextLayerSummaryDto::from_pages(pages))
            .expect("TextLayerSummaryDto is serializable"),
    )
}
