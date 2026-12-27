//! Non-destructive PDF inspection and single-load text-layer summary helpers.

use std::path::Path;

use crate::Result;
use crate::detector::{DetectedDirection, PageOverride, SplitDecision};
use crate::pdf_text::{TextLayerPage, has_existing_text_operations};
use crate::splitter::{LoadedAnalysis, SplitOptions, load_and_analyze};

use super::{TextLayerSummaryDto, read_input_bytes};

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
    pub top_half_blank: bool,
    pub bottom_half_blank: bool,
    /// Axis the page is cut along: `"lr"` or `"tb"`.
    pub split_axis: &'static str,
    /// Visual split position (from the left edge for `lr`, from the top edge for `tb`).
    pub split_frac: Option<f64>,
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

/// Inspection result paired with the GUI text-layer summary, generated from a
/// single file read and a single `load_and_analyze` pass.
#[derive(Debug, Clone)]
pub struct PdfInspectionWithTextLayer {
    pub inspection: PdfInspection,
    pub text_layer: Option<TextLayerSummaryDto>,
}

/// Inspect a PDF file and classify every page without modifying or saving any file.
pub fn inspect_pdf_file(input: &Path, options: &SplitOptions) -> Result<PdfInspection> {
    options.validate()?;
    let raw_bytes = read_input_bytes(input)?;
    inspect_pdf_bytes(raw_bytes, options)
}

/// In-memory PDF inspection.
pub fn inspect_pdf_bytes(raw_bytes: Vec<u8>, options: &SplitOptions) -> Result<PdfInspection> {
    let loaded = load_and_analyze(raw_bytes, options, None)?;
    Ok(inspection_from_loaded(&loaded))
}

/// Inspect a PDF file and return both the inspection result and the
/// best-effort text-layer summary for the post-split output pages.
///
/// Reads and analyzes the file exactly once; the text-layer summary is mapped
/// through the same decisions as `splitter::split_pdf_bytes` without running a
/// second parse. Keeps the previous best-effort contract: split-level failures
/// (all pages dropped, redaction error) yield `text_layer: None`, while a
/// per-page text-presence error yields `Some(empty summary)`.
pub fn inspect_pdf_file_with_text_layer(
    input: &Path,
    options: &SplitOptions,
) -> Result<PdfInspectionWithTextLayer> {
    options.validate()?;
    let raw_bytes = read_input_bytes(input)?;
    inspect_pdf_bytes_with_text_layer(raw_bytes, options)
}

/// In-memory variant of [`inspect_pdf_file_with_text_layer`].
pub fn inspect_pdf_bytes_with_text_layer(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
) -> Result<PdfInspectionWithTextLayer> {
    let loaded = load_and_analyze(raw_bytes, options, None)?;
    let inspection = inspection_from_loaded(&loaded);
    let text_layer = text_layer_summary_from_loaded(loaded, options);
    Ok(PdfInspectionWithTextLayer {
        inspection,
        text_layer,
    })
}

fn inspection_from_loaded(loaded: &LoadedAnalysis) -> PdfInspection {
    let analysis = &loaded.analysis;
    let mut split_count = 0usize;
    let mut dropped_count = 0usize;
    let mut output_pages = 0usize;
    let mut pages = Vec::with_capacity(analysis.detections.len());

    for ((metric, info), det) in loaded
        .metrics
        .iter()
        .zip(loaded.page_infos.iter())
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
                | SplitDecision::KeepTopOnly(_)
                | SplitDecision::KeepBottomOnly(_)
        ) {
            dropped_count += 1;
        }
        output_pages += det.decision.output_page_count();

        let (reason_code, reason_text) = (det.decision.reason_code(), det.decision.reason_text());
        pages.push(PageInspection {
            page_number: metric.page_number,
            display_width: metric.display_width,
            display_height: metric.display_height,
            aspect_ratio: det.aspect_ratio,
            rotation_degrees: info.rotation.degrees(),
            should_split,
            auto_should_split: det.auto_decision.should_split(),
            action: det.decision.action_code(),
            auto_action: det.auto_decision.action_code(),
            whole_page_blank: det.whole_page_blank,
            left_half_blank: det.left_half_blank,
            right_half_blank: det.right_half_blank,
            top_half_blank: det.top_half_blank,
            bottom_half_blank: det.bottom_half_blank,
            split_axis: match det.decision.axis() {
                crate::geometry::SplitAxis::LeftRight => "lr",
                crate::geometry::SplitAxis::TopBottom => "tb",
            },
            split_frac: det.split_frac,
            manual_override: det.manual_override,
            reason_code,
            reason_text,
            log_line: det.format_log(),
        });
    }

    let input_pages = pages.len();

    PdfInspection {
        input_pages,
        split_count,
        dropped_count,
        output_pages,
        detected_direction: analysis.detected_direction,
        effective_rtl: analysis.effective_rtl,
        direction_reason: analysis.direction_reason.clone(),
        pages,
    }
}

/// Map the already-loaded analysis onto the post-split output page layout and
/// report embedded-text presence, mirroring `splitter::split_pdf_bytes` +
/// `pdf_text::page_text_presence` without reading or parsing the PDF again.
fn text_layer_summary_from_loaded(
    mut loaded: LoadedAnalysis,
    options: &SplitOptions,
) -> Option<TextLayerSummaryDto> {
    let planned = crate::splitter::plan_output_pages(
        &loaded.doc,
        &loaded.page_infos,
        &loaded.analysis.detections,
        options,
        loaded.analysis.effective_rtl,
    )
    .ok()?;
    let redact_targets: Vec<crate::redact::RedactPageTarget> =
        planned.iter().filter_map(|page| page.redaction).collect();
    let output_sources: Vec<usize> = planned.iter().map(|page| page.source_index).collect();

    if output_sources.is_empty() {
        return None;
    }

    if !redact_targets.is_empty()
        && crate::redact::redact_pages(&mut loaded.doc, &redact_targets).is_err()
    {
        return None;
    }

    let mut pages = Vec::with_capacity(output_sources.len());
    for (offset, source_index) in output_sources.into_iter().enumerate() {
        let info = &loaded.page_infos[source_index];
        let has_text_layer = match has_existing_text_operations(&loaded.doc, info.page_id) {
            Ok(has_text_layer) => has_text_layer,
            Err(_) => return Some(TextLayerSummaryDto::from_pages(&[])),
        };
        pages.push(TextLayerPage {
            output_page_number: offset + 1,
            source_input_page: info.page_number,
            has_text_layer,
        });
    }
    Some(TextLayerSummaryDto::from_pages(&pages))
}
