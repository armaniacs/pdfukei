//! CLI report assembly: report events rendered as Text lines or JSON values.
//!
//! Every piece of Text wording and JSON entry assembly for the CLI lives
//! here, so adding a report item or format changes one module instead of the
//! control loops in the binary. [`render_report`] holds the single
//! [`OutputFormat`] match; callers only emit what it returns.
//!
//! JSON entries stay assembled with the [`serde_json::json!`] macro rather
//! than serde structs: optional keys (`ocr` / `metadata` / `text_layer` /
//! `clean`, the batch summary's `panicked` panic count, and the per-file
//! failure's `panic_location` position) are attached after the base object
//! exists, mirroring the historical contract, and `serde_json`'s default map
//! keeps the serialized key order stable. The documented key layout lives in
//! `docs/cli.html` (`#json-output`); update it together with
//! [`batch_error_json`] / [`split_summary_json`].

use std::path::Path;

use crate::ai::MetadataSuggestion;
use crate::clean::CleanReport;
use crate::cli::{AiRequest, OutputFormat};
use crate::ocr::{OcrDocumentResult, SidecarPaths};
use crate::output_policy::file_name_of;
use crate::pdf_text::TextLayerPage;
use crate::preview::{PdfInspection, inspection_to_json, text_layer_summary_to_json};
use crate::splitter::SplitReport;

/// Collected per-file result for a real run (single or batch).
pub struct BatchFileOutcome {
    /// Split statistics for the file (page counts, direction, clean report).
    pub report: SplitReport,
    /// OCR text extraction result when `--ocr` ran.
    pub ocr_result: Option<OcrDocumentResult>,
    /// AI metadata suggestion when requested.
    pub metadata: Option<MetadataSuggestion>,
    /// Output PDF path the document was saved to.
    pub output_path: std::path::PathBuf,
    /// OCR sidecar files when `--ocr-sidecar` was requested.
    pub sidecar: Option<SidecarPaths>,
}

/// Best-effort dry-run outcome for one input: inspection, OCR result,
/// metadata suggestion, embedded-text presence, and scan-cleanup telemetry.
pub struct BatchDryRunOutcome {
    pub inspection: PdfInspection,
    pub ocr_result: Option<OcrDocumentResult>,
    pub metadata: Option<MetadataSuggestion>,
    pub text_layer: Option<Vec<TextLayerPage>>,
    pub clean: Option<CleanReport>,
}

/// One reportable CLI event, rendered by [`render_report`].
pub enum ReportEvent<'a> {
    /// Single-input dry run: body lines plus the `Would process` trailer.
    SingleDryRun { outcome: &'a BatchDryRunOutcome },
    /// Batch dry-run file success: `inspect ok` header plus body lines.
    BatchDryRunFile {
        input: &'a Path,
        outcome: &'a BatchDryRunOutcome,
    },
    /// Batch dry-run file failure: JSON entry only (dry-run failures print no
    /// Text output). `panic_location` is the recorded `src/…:line:col` panic
    /// position when the failure was a contained panic whose position could
    /// be attributed; Text rendering ignores it.
    BatchDryRunFileFailed {
        input: &'a Path,
        error: &'a str,
        panic_location: Option<&'a str>,
    },
    /// Single real-run success: Direction/detections, Done line, OCR,
    /// metadata, sidecar.
    SingleRun {
        input: &'a Path,
        outcome: &'a BatchFileOutcome,
    },
    /// Batch real-run file success: Done line, OCR, metadata, sidecar.
    BatchRunFile {
        input: &'a Path,
        outcome: &'a BatchFileOutcome,
    },
    /// Batch real-run file failure: JSON entry plus the `Failed:` stderr line.
    /// `panic_location` carries the recorded panic position for a contained
    /// panic failure (see [`batch_error_json`]); Text rendering ignores it.
    BatchRunFileFailed {
        input: &'a Path,
        error: &'a str,
        panic_location: Option<&'a str>,
    },
    /// Final batch summary; JSON mode folds `results` into one document.
    /// `panicked` counts the failures that were contained panics (a subset of
    /// `failed`); it is a JSON-only key, omitted when 0, and never changes the
    /// Text summary line.
    BatchSummary {
        total_files: usize,
        succeeded: usize,
        failed: usize,
        panicked: usize,
        results: &'a [serde_json::Value],
    },
}

/// A rendered report fragment. Text mode yields stderr lines then stdout
/// lines to emit in order; JSON mode yields one value the caller prints
/// (single runs, batch summary) or collects into the batch results array
/// (per-file entries).
pub enum RenderedReport {
    /// Text-mode fragment: stderr lines first, then stdout lines.
    Text {
        stderr: Vec<String>,
        stdout: Vec<String>,
    },
    /// JSON-mode fragment: a value for the caller to emit or collect.
    Json(serde_json::Value),
}

/// Render `event` for `format`. This is the CLI's single `OutputFormat`
/// match: Text lines honor `quiet` (quiet Text prints nothing), JSON ignores
/// `quiet` to stay machine-readable.
pub fn render_report(event: ReportEvent<'_>, format: OutputFormat, quiet: bool) -> RenderedReport {
    match format {
        OutputFormat::Json => RenderedReport::Json(event_json(&event)),
        OutputFormat::Text => {
            let (stderr, stdout) = event_text_lines(&event, quiet);
            RenderedReport::Text { stderr, stdout }
        }
    }
}

/// The stderr note to print before a dry-run report when `--apply-rename`
/// was requested: renaming applies to real runs only. `None` when silent.
pub fn apply_rename_dry_run_note(
    format: OutputFormat,
    quiet: bool,
    ai_request: Option<&AiRequest>,
) -> Option<&'static str> {
    let rename_requested = matches!(ai_request, Some(AiRequest::SuggestAndRename(_)));
    (rename_requested && format == OutputFormat::Text && !quiet)
        .then_some("note: --apply-rename applies to real runs only (ignored with --dry-run)")
}

/// Text lines for `event`: stderr lines first, stdout lines second.
fn event_text_lines(event: &ReportEvent<'_>, quiet: bool) -> (Vec<String>, Vec<String>) {
    if quiet {
        return (Vec::new(), Vec::new());
    }
    match event {
        ReportEvent::SingleDryRun { outcome } => {
            let mut stdout = inspection_body_lines(outcome);
            stdout.push(would_process_line(outcome));
            (clean_warning_lines(outcome.clean.as_ref()), stdout)
        }
        ReportEvent::BatchDryRunFile { input, outcome } => {
            let mut stdout = vec![format!("== {}: inspect ok ==", input.display())];
            stdout.extend(inspection_body_lines(outcome));
            (clean_warning_lines(outcome.clean.as_ref()), stdout)
        }
        ReportEvent::BatchDryRunFileFailed { .. } => (Vec::new(), Vec::new()),
        ReportEvent::SingleRun { outcome, .. } => {
            let stderr = clean_warning_lines(outcome.report.clean.as_ref());
            let mut stdout = vec![format!("Direction: {}", outcome.report.direction_reason)];
            stdout.extend(outcome.report.detections.iter().map(|det| det.format_log()));
            if let Some(ref ocr) = outcome.ocr_result {
                stdout.extend(ocr_text_summary_lines(ocr));
            }
            if let Some(ref meta) = outcome.metadata {
                stdout.extend(metadata_summary_lines(meta));
            }
            stdout.push(format!(
                "Done: {} input page(s) -> {} output page(s) ({} spread(s) split, order={}) -> {}",
                outcome.report.input_pages,
                outcome.report.output_pages,
                outcome.report.split_count,
                if outcome.report.effective_rtl {
                    "RTL"
                } else {
                    "LTR"
                },
                outcome.output_path.display(),
            ));
            if let Some(ref sidecar) = outcome.sidecar {
                stdout.push(ocr_sidecar_line(sidecar));
            }
            (stderr, stdout)
        }
        ReportEvent::BatchRunFile { input, outcome } => {
            let stderr = clean_warning_lines(outcome.report.clean.as_ref());
            let mut stdout = vec![format!(
                "Done: {} ({}p -> {}p, {} split) -> {}",
                input.display(),
                outcome.report.input_pages,
                outcome.report.output_pages,
                outcome.report.split_count,
                outcome.output_path.display(),
            )];
            if let Some(ref ocr) = outcome.ocr_result {
                stdout.extend(ocr_text_summary_lines(ocr));
            }
            if let Some(ref meta) = outcome.metadata {
                stdout.extend(metadata_summary_lines(meta));
            }
            if let Some(ref sidecar) = outcome.sidecar {
                stdout.push(ocr_sidecar_line(sidecar));
            }
            (stderr, stdout)
        }
        ReportEvent::BatchRunFileFailed { input, error, .. } => (
            vec![format!("Failed: {}: {error}", input.display())],
            Vec::new(),
        ),
        ReportEvent::BatchSummary {
            total_files,
            succeeded,
            failed,
            ..
        } => (
            Vec::new(),
            vec![format!(
                "Batch: {succeeded}/{total_files} succeeded, {failed} failed"
            )],
        ),
    }
}

/// JSON value for `event`, keeping the historical key contract.
fn event_json(event: &ReportEvent<'_>) -> serde_json::Value {
    match event {
        ReportEvent::SingleDryRun { outcome } => inspection_json(outcome),
        ReportEvent::BatchDryRunFile { input, outcome } => serde_json::json!({
            "input": input.to_string_lossy(),
            "file_name": file_name_of(input),
            "ok": true,
            "error": serde_json::Value::Null,
            "inspection": inspection_json(outcome),
        }),
        ReportEvent::BatchDryRunFileFailed {
            input,
            error,
            panic_location,
        }
        | ReportEvent::BatchRunFileFailed {
            input,
            error,
            panic_location,
        } => batch_error_json(input, error, *panic_location),
        ReportEvent::SingleRun { input, outcome }
        | ReportEvent::BatchRunFile { input, outcome } => run_entry_json(input, outcome),
        ReportEvent::BatchSummary {
            total_files,
            succeeded,
            failed,
            panicked,
            results,
        } => {
            let mut value = serde_json::json!({
                "total_files": total_files,
                "succeeded": succeeded,
                "failed": failed,
                "results": results,
            });
            if *panicked > 0 {
                // JSON-only extension (docs/cli.html#json-output): the key is
                // omitted when 0 so panic-free batches stay byte-identical.
                // serde_json's default BTreeMap orders keys alphabetically,
                // so this serializes between `failed` and `results`.
                value["panicked"] = (*panicked).into();
            }
            value
        }
    }
}

/// Build the per-file success JSON entry for a real run.
fn run_entry_json(input: &Path, outcome: &BatchFileOutcome) -> serde_json::Value {
    let mut entry = split_summary_json(input, &outcome.output_path, &outcome.report);
    attach_optional_report_fields(
        &mut entry,
        outcome.ocr_result.as_ref(),
        outcome.metadata.as_ref(),
        None,
        outcome.report.clean.as_ref(),
    );
    entry
}

/// stderr lines for the clean warnings shared by Text reports.
fn clean_warning_lines(clean: Option<&CleanReport>) -> Vec<String> {
    match clean {
        Some(clean) => clean.warnings.clone(),
        None => Vec::new(),
    }
}

/// One-line OCR sidecar report shared by single and batch success output.
fn ocr_sidecar_line(sidecar: &SidecarPaths) -> String {
    format!(
        "OCR sidecar: {} , {}",
        sidecar.markdown.display(),
        sidecar.html.display()
    )
}

/// Stdout lines shared by single (`--dry-run`) and batch dry-run text output,
/// in contract order.
fn inspection_body_lines(out: &BatchDryRunOutcome) -> Vec<String> {
    let mut lines = vec![format!("Direction: {}", out.inspection.direction_reason)];
    lines.extend(out.inspection.pages.iter().map(|det| det.log_line.clone()));
    if let Some(ref ocr) = out.ocr_result {
        lines.extend(ocr_text_summary_lines(ocr));
    }
    if let Some(ref pages) = out.text_layer {
        lines.extend(text_layer_summary_lines(pages));
    }
    if let Some(ref meta) = out.metadata {
        lines.extend(metadata_summary_lines(meta));
    }
    lines
}

fn would_process_line(out: &BatchDryRunOutcome) -> String {
    format!(
        "Would process: {} input page(s) -> {} output page(s) ({} spread(s) split, order={})",
        out.inspection.input_pages,
        out.inspection.output_pages,
        out.inspection.split_count,
        if out.inspection.effective_rtl {
            "RTL"
        } else {
            "LTR"
        },
    )
}

/// One-line embedded-text presence summary for dry-run text output.
fn text_layer_summary_lines(pages: &[TextLayerPage]) -> Vec<String> {
    let with_text: Vec<usize> = pages
        .iter()
        .filter(|p| p.has_text_layer)
        .map(|p| p.output_page_number)
        .collect();
    if with_text.is_empty() {
        vec![format!(
            "Text layer: 0/{} output page(s) have embedded text",
            pages.len()
        )]
    } else {
        let list = with_text
            .iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        vec![format!(
            "Text layer: {}/{} output page(s) have embedded text ({list})",
            with_text.len(),
            pages.len()
        )]
    }
}

fn metadata_summary_lines(meta: &MetadataSuggestion) -> Vec<String> {
    let mut lines = vec![format!(
        "Metadata: {} [{}] (provider={})",
        meta.suggested_filename, meta.category, meta.provider_used,
    )];
    if !meta.summary.is_empty() {
        lines.push(format!("  Summary: {}", meta.summary));
    }
    if let Some(ref reason) = meta.fallback_reason {
        lines.push(format!("  Fallback: {reason}"));
    }
    lines
}

fn ocr_text_summary_lines(ocr: &OcrDocumentResult) -> Vec<String> {
    let mut lines = vec![format!(
        "OCR: engine={} model={} (source={}, min_score={:.2}, total_lines={})",
        ocr.engine,
        ocr.model,
        ocr.model_source.as_code(),
        ocr.min_score,
        ocr.total_lines,
    )];
    for pg in &ocr.pages {
        lines.push(format!(
            "  Output page {:>4} (from input page {}): {} line(s){}",
            pg.output_page_number,
            pg.source_input_page,
            pg.lines.len(),
            if pg.vertical_layout {
                " [vertical]"
            } else {
                ""
            },
        ));
        for line in &pg.lines {
            lines.push(format!("    [{:.2}] {}", line.confidence, line.text));
        }
    }
    lines
}

/// JSON value for dry-run inspection with the same optional report fields.
fn inspection_json(out: &BatchDryRunOutcome) -> serde_json::Value {
    let mut value = inspection_to_json(&out.inspection);
    attach_optional_report_fields(
        &mut value,
        out.ocr_result.as_ref(),
        out.metadata.as_ref(),
        out.text_layer.as_deref(),
        out.clean.as_ref(),
    );
    value
}

fn attach_optional_report_fields(
    target: &mut serde_json::Value,
    ocr: Option<&OcrDocumentResult>,
    meta: Option<&MetadataSuggestion>,
    text_layer: Option<&[TextLayerPage]>,
    clean: Option<&CleanReport>,
) {
    if let Some(ocr) = ocr {
        target["ocr"] = ocr.to_json();
    }
    if let Some(meta) = meta {
        target["metadata"] = meta.to_json();
    }
    if let Some(pages) = text_layer {
        target["text_layer"] = text_layer_summary_to_json(pages);
    }
    if let Some(clean) = clean {
        target["clean"] = clean.summary.to_json();
    }
}

/// Build the per-file failure entry for batch `--format json` output.
///
/// Contract: same keys as [`split_summary_json`] with `output: null`,
/// `ok: false`, an `error` message, zero counts, `effective_rtl: false` and
/// an empty `direction_reason`. For a contained-panic failure,
/// `panic_location` carries the recorded `src/…:line:col` position (key order
/// between `output_pages` and `split_count`); it is omitted when the position
/// could not be attributed, and the `error` string never embeds it (the CLI
/// wording and Text output stay byte-identical). The documented key layout
/// lives in `docs/cli.html` (`#json-output`); update it together with this
/// function.
fn batch_error_json(input: &Path, error: &str, panic_location: Option<&str>) -> serde_json::Value {
    let mut value = serde_json::json!({
        "input": input.to_string_lossy(),
        "file_name": file_name_of(input),
        "output": serde_json::Value::Null,
        "ok": false,
        "error": error,
        "input_pages": 0,
        "output_pages": 0,
        "split_count": 0,
        "effective_rtl": false,
        "direction_reason": "",
    });
    if let Some(location) = panic_location {
        value["panic_location"] = location.into();
    }
    value
}

/// Build the per-file success entry for batch `--format json` output.
///
/// Contract: `input` / `file_name` / `output` / `ok: true` / `error: null` /
/// counts / `effective_rtl` / `direction_reason`. The documented key layout
/// lives in `docs/cli.html` (`#json-output`); update it together with this
/// function. Dry-run results carry `inspection` (see
/// [`inspection_to_json`]) instead and have no `output` key.
fn split_summary_json(input: &Path, output: &Path, report: &SplitReport) -> serde_json::Value {
    serde_json::json!({
        "input": input.to_string_lossy(),
        "file_name": file_name_of(input),
        "output": output.to_string_lossy(),
        "ok": true,
        "error": serde_json::Value::Null,
        "input_pages": report.input_pages,
        "output_pages": report.output_pages,
        "split_count": report.split_count,
        "effective_rtl": report.effective_rtl,
        "direction_reason": report.direction_reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::{CleanPageDto, CleanSummaryDto};
    use crate::detector::DetectedDirection;
    use crate::geometry::PdfRect;
    use crate::ocr::model_store::OcrModelSource;
    use crate::ocr::{OcrPageResult, OcrTextLine};
    use crate::preview::PageInspection;

    fn sample_inspection() -> PdfInspection {
        PdfInspection {
            input_pages: 2,
            split_count: 1,
            dropped_count: 0,
            output_pages: 3,
            detected_direction: DetectedDirection::HorizontalLtr,
            effective_rtl: false,
            direction_reason: "horizontal text".to_string(),
            pages: vec![PageInspection {
                page_number: 1,
                display_width: 400.0,
                display_height: 300.0,
                aspect_ratio: 400.0 / 300.0,
                rotation_degrees: 0,
                should_split: true,
                auto_should_split: true,
                action: "split",
                auto_action: "split",
                whole_page_blank: false,
                left_half_blank: false,
                right_half_blank: false,
                top_half_blank: false,
                bottom_half_blank: false,
                split_axis: "lr",
                split_frac: Some(0.5),
                manual_override: None,
                reason_code: "wide",
                reason_text: "wide page".to_string(),
                log_line: "Page    1: SPLIT".to_string(),
            }],
        }
    }

    fn sample_ocr_result() -> OcrDocumentResult {
        OcrDocumentResult {
            engine: "custom".to_string(),
            model: "custom".to_string(),
            model_source: OcrModelSource::CustomBackend,
            min_score: 0.85,
            total_lines: 1,
            pages: vec![OcrPageResult {
                output_page_number: 1,
                source_input_page: 1,
                image_width_px: 100,
                image_height_px: 100,
                crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
                rotation_degrees: 0,
                vertical_layout: false,
                lines: vec![OcrTextLine {
                    text: "hello".to_string(),
                    confidence: 0.9,
                    quad: [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                    polygon: vec![],
                    vertical: false,
                }],
            }],
        }
    }

    fn sample_metadata() -> MetadataSuggestion {
        MetadataSuggestion {
            suggested_filename: "invoice".to_string(),
            category: "請求書".to_string(),
            summary: "請求書の要約".to_string(),
            provider_used: "heuristic".to_string(),
            fallback_reason: Some("offline".to_string()),
        }
    }

    fn sample_clean() -> CleanReport {
        CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: false,
                layer2_enabled: false,
                pages: vec![CleanPageDto {
                    output_page_number: 1,
                    source_input_page: 1,
                    skew_deg: 0.0,
                    content_box: None,
                    detected_color_space: None,
                    effective_clean_mode: None,
                    skipped_reason: Some(crate::clean::CleanSkipReason::UserOverride),
                    dewarp_status: None,
                    dewarp_curvature: None,
                    dewarp_mesh: None,
                    ink_black_point: None,
                    ink_applied: None,
                    figure_protected_ratio: None,
                }],
            },
            warnings: vec!["clean warning".to_string()],
        }
    }

    fn sample_report() -> SplitReport {
        SplitReport {
            input_pages: 2,
            output_pages: 3,
            split_count: 1,
            dropped_count: 0,
            detected_direction: DetectedDirection::HorizontalLtr,
            effective_rtl: false,
            direction_reason: "horizontal text".to_string(),
            detections: Vec::new(),
            output_layout: Vec::new(),
            clean: Some(sample_clean()),
        }
    }

    fn sample_run_outcome() -> BatchFileOutcome {
        BatchFileOutcome {
            report: sample_report(),
            ocr_result: Some(sample_ocr_result()),
            metadata: Some(sample_metadata()),
            output_path: std::path::PathBuf::from("out.pdf"),
            sidecar: None,
        }
    }

    fn sample_dry_run_outcome() -> BatchDryRunOutcome {
        BatchDryRunOutcome {
            inspection: sample_inspection(),
            ocr_result: Some(sample_ocr_result()),
            metadata: Some(sample_metadata()),
            text_layer: Some(vec![TextLayerPage {
                output_page_number: 1,
                source_input_page: 1,
                has_text_layer: true,
            }]),
            clean: Some(sample_clean()),
        }
    }

    #[test]
    fn dry_run_body_lines_keep_single_and_batch_text_contract() {
        let out = sample_dry_run_outcome();
        let body = inspection_body_lines(&out);
        assert_eq!(
            body,
            vec![
                "Direction: horizontal text".to_string(),
                "Page    1: SPLIT".to_string(),
                "OCR: engine=custom model=custom (source=custom_backend, min_score=0.85, total_lines=1)"
                    .to_string(),
                "  Output page    1 (from input page 1): 1 line(s)".to_string(),
                "    [0.90] hello".to_string(),
                "Text layer: 1/1 output page(s) have embedded text (#1)".to_string(),
                "Metadata: invoice [請求書] (provider=heuristic)".to_string(),
                "  Summary: 請求書の要約".to_string(),
                "  Fallback: offline".to_string(),
            ]
        );
        assert_eq!(
            would_process_line(&out),
            "Would process: 2 input page(s) -> 3 output page(s) (1 spread(s) split, order=LTR)"
        );
        // Batch output is the same body (with its per-file header before it);
        // single output appends the Would process line after the body.
        let mut single = body.clone();
        single.push(would_process_line(&out));
        assert_eq!(single.len(), body.len() + 1);
        assert_eq!(single[..body.len()], body[..]);
    }

    #[test]
    fn dry_run_json_helper_attaches_optional_fields_in_contract_shape() {
        let out = sample_dry_run_outcome();
        let value = inspection_json(&out);
        assert_eq!(value["direction_reason"], "horizontal text");
        assert_eq!(value["pages"][0]["action"], "split");
        assert!(value["pages"][0].get("log_line").is_none());
        assert_eq!(value["ocr"]["engine"], "custom");
        assert_eq!(value["ocr"]["pages"][0]["text"], "hello");
        assert_eq!(value["metadata"]["suggested_filename"], "invoice");
        assert_eq!(value["text_layer"]["pages_with_text"], 1);
        assert_eq!(value["text_layer"]["total_output_pages"], 1);
        assert_eq!(
            value["clean"]["pages"][0]["skipped_reason"],
            "user_override"
        );

        let empty = BatchDryRunOutcome {
            ocr_result: None,
            metadata: None,
            text_layer: None,
            clean: None,
            ..sample_dry_run_outcome()
        };
        let value = inspection_json(&empty);
        assert!(value.get("ocr").is_none());
        assert!(value.get("metadata").is_none());
        assert!(value.get("text_layer").is_none());
        assert!(value.get("clean").is_none());
        assert_eq!(
            inspection_body_lines(&empty),
            vec![
                "Direction: horizontal text".to_string(),
                "Page    1: SPLIT".to_string(),
            ]
        );
    }

    #[test]
    fn run_entry_json_keeps_success_contract_and_optional_keys() {
        let input = Path::new("/tmp/in.pdf");
        let value = run_entry_json(input, &sample_run_outcome());
        assert_eq!(value["input"], "/tmp/in.pdf");
        assert_eq!(value["file_name"], "in.pdf");
        assert_eq!(value["output"], "out.pdf");
        assert_eq!(value["ok"], true);
        assert_eq!(value["error"], serde_json::Value::Null);
        assert_eq!(value["input_pages"], 2);
        assert_eq!(value["output_pages"], 3);
        assert_eq!(value["split_count"], 1);
        assert_eq!(value["effective_rtl"], false);
        assert_eq!(value["direction_reason"], "horizontal text");
        assert_eq!(value["ocr"]["engine"], "custom");
        assert_eq!(value["metadata"]["suggested_filename"], "invoice");
        assert_eq!(
            value["clean"]["pages"][0]["skipped_reason"],
            "user_override"
        );
        assert!(
            value.get("text_layer").is_none(),
            "real-run entries never carry a text_layer key"
        );

        let bare = BatchFileOutcome {
            report: SplitReport {
                clean: None,
                ..sample_report()
            },
            ocr_result: None,
            metadata: None,
            ..sample_run_outcome()
        };
        let value = run_entry_json(input, &bare);
        assert!(value.get("ocr").is_none());
        assert!(value.get("metadata").is_none());
        assert!(value.get("clean").is_none());
    }

    #[test]
    fn batch_error_entry_keeps_zero_value_failure_contract() {
        let value = batch_error_json(Path::new("/tmp/broken.pdf"), "parse failed", None);
        assert_eq!(value["input"], "/tmp/broken.pdf");
        assert_eq!(value["file_name"], "broken.pdf");
        assert_eq!(value["output"], serde_json::Value::Null);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "parse failed");
        assert_eq!(value["input_pages"], 0);
        assert_eq!(value["output_pages"], 0);
        assert_eq!(value["split_count"], 0);
        assert_eq!(value["effective_rtl"], false);
        assert_eq!(value["direction_reason"], "");
    }

    #[test]
    fn dry_run_and_summary_entries_keep_batch_document_keys() {
        let out = sample_dry_run_outcome();
        let entry = event_json(&ReportEvent::BatchDryRunFile {
            input: Path::new("/tmp/in.pdf"),
            outcome: &out,
        });
        assert_eq!(entry["input"], "/tmp/in.pdf");
        assert_eq!(entry["file_name"], "in.pdf");
        assert_eq!(entry["ok"], true);
        assert_eq!(entry["error"], serde_json::Value::Null);
        assert_eq!(entry["inspection"]["direction_reason"], "horizontal text");

        let summary = event_json(&ReportEvent::BatchSummary {
            total_files: 2,
            succeeded: 1,
            failed: 1,
            panicked: 0,
            results: &[entry],
        });
        assert_eq!(summary["total_files"], 2);
        assert_eq!(summary["succeeded"], 1);
        assert_eq!(summary["failed"], 1);
        assert_eq!(summary["results"][0]["file_name"], "in.pdf");
    }

    #[test]
    fn batch_summary_json_counts_panics_and_omits_the_key_when_zero() {
        // JSON contract (docs/cli.html#json-output): the `panicked` count is a
        // JSON-only extension. It appears only when > 0, so panic-free batches
        // keep the historical key layout byte-identical, and it serializes
        // between `failed` and `results` (serde_json's default alphabetical
        // key order).
        let entry = batch_error_json(
            Path::new("/tmp/broken.pdf"),
            "unexpected panic while processing: boom",
            None,
        );
        let summary = event_json(&ReportEvent::BatchSummary {
            total_files: 2,
            succeeded: 1,
            failed: 1,
            panicked: 1,
            results: &[entry],
        });
        assert_eq!(summary["panicked"], 1);
        let serialized = summary.to_string();
        let failed_pos = serialized.find("\"failed\":1").expect("failed key");
        let panicked_pos = serialized.find("\"panicked\":1").expect("panicked key");
        let results_pos = serialized.find("\"results\":").expect("results key");
        assert!(
            failed_pos < panicked_pos && panicked_pos < results_pos,
            "panicked must serialize between failed and results: {serialized}"
        );

        // Panic 0 件のサマリは `panicked` キー自体を省略する（panic を含まない
        // 出力を byte-identical に保つ docs 契約）。
        let panic_free = event_json(&ReportEvent::BatchSummary {
            total_files: 2,
            succeeded: 2,
            failed: 0,
            panicked: 0,
            results: &[],
        });
        assert!(
            panic_free.get("panicked").is_none(),
            "panic-0 summary must omit the panicked key: {panic_free}"
        );
    }

    #[test]
    fn batch_error_entry_carries_panic_location_as_a_structured_field_only() {
        // The CLI error string keeps its historical wording — the panic
        // position is never appended to `error` (Text output and the
        // `unexpected panic while processing:` prefix stay byte-identical).
        // The position travels in the optional `panic_location` field, which
        // is omitted when the position could not be attributed.
        let value = batch_error_json(
            Path::new("/tmp/broken.pdf"),
            "unexpected panic while processing: boom",
            Some("src/lopdf-0.36.0/src/document.rs:123:45"),
        );
        assert_eq!(value["error"], "unexpected panic while processing: boom");
        assert!(
            !value["error"].as_str().unwrap().contains("src/"),
            "the error string must not embed the panic position: {value}"
        );
        assert_eq!(
            value["panic_location"],
            "src/lopdf-0.36.0/src/document.rs:123:45"
        );

        let unattributed = batch_error_json(
            Path::new("/tmp/broken.pdf"),
            "unexpected panic while processing: boom",
            None,
        );
        assert!(unattributed.get("panic_location").is_none());
    }

    #[test]
    fn text_lines_keep_done_batch_and_failed_wording() {
        let outcome = sample_run_outcome();
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchRunFile {
                input: Path::new("in.pdf"),
                outcome: &outcome,
            },
            false,
        );
        assert_eq!(stderr, vec!["clean warning".to_string()]);
        assert_eq!(
            stdout,
            vec![
                "Done: in.pdf (2p -> 3p, 1 split) -> out.pdf".to_string(),
                "OCR: engine=custom model=custom (source=custom_backend, min_score=0.85, total_lines=1)"
                    .to_string(),
                "  Output page    1 (from input page 1): 1 line(s)".to_string(),
                "    [0.90] hello".to_string(),
                "Metadata: invoice [請求書] (provider=heuristic)".to_string(),
                "  Summary: 請求書の要約".to_string(),
                "  Fallback: offline".to_string(),
            ]
        );

        // Quiet Text prints nothing.
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchRunFile {
                input: Path::new("in.pdf"),
                outcome: &outcome,
            },
            true,
        );
        assert!(stderr.is_empty() && stdout.is_empty());

        // Failure wording goes to stderr only. A panic failure with a recorded
        // position keeps the Text Failed line byte-identical (the position is
        // a JSON-only field).
        for (error, panic_location) in [
            ("boom", None),
            (
                "unexpected panic while processing: boom",
                Some("src/main.rs:986:17"),
            ),
        ] {
            let (stderr, stdout) = event_text_lines(
                &ReportEvent::BatchRunFileFailed {
                    input: Path::new("in.pdf"),
                    error,
                    panic_location,
                },
                false,
            );
            assert_eq!(stderr, vec![format!("Failed: in.pdf: {error}")]);
            assert!(stdout.is_empty());
        }

        // Summary wording. The Text summary line stays identical even when
        // panics occurred (the panic count is a JSON-only extension).
        let (_stderr, stdout) = event_text_lines(
            &ReportEvent::BatchSummary {
                total_files: 2,
                succeeded: 1,
                failed: 1,
                panicked: 0,
                results: &[],
            },
            false,
        );
        assert_eq!(stdout, vec!["Batch: 1/2 succeeded, 1 failed".to_string()]);
        let (_stderr, stdout) = event_text_lines(
            &ReportEvent::BatchSummary {
                total_files: 3,
                succeeded: 1,
                failed: 2,
                panicked: 1,
                results: &[],
            },
            false,
        );
        assert_eq!(stdout, vec!["Batch: 1/3 succeeded, 2 failed".to_string()]);
    }

    #[test]
    fn dry_run_file_text_has_header_and_body_without_trailer() {
        let out = sample_dry_run_outcome();
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchDryRunFile {
                input: Path::new("in.pdf"),
                outcome: &out,
            },
            false,
        );
        assert_eq!(stderr, vec!["clean warning".to_string()]);
        assert_eq!(stdout[0], "== in.pdf: inspect ok ==");
        assert!(!stdout.iter().any(|line| line.starts_with("Would process")));

        // Dry-run failures print no Text output at all — also true for a
        // panic failure that carries a recorded position.
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchDryRunFileFailed {
                input: Path::new("in.pdf"),
                error: "boom",
                panic_location: Some("src/main.rs:986:17"),
            },
            false,
        );
        assert!(stderr.is_empty() && stdout.is_empty());
    }

    #[test]
    fn apply_rename_note_shows_only_for_unquiet_text_dry_runs() {
        let rename = Some(AiRequest::SuggestAndRename(
            crate::cli::CliAiProvider::Heuristic,
        ));
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, false, rename.as_ref()),
            Some("note: --apply-rename applies to real runs only (ignored with --dry-run)")
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, true, rename.as_ref()),
            None
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Json, false, rename.as_ref()),
            None
        );
        let suggest = Some(AiRequest::Suggest(crate::cli::CliAiProvider::Heuristic));
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, false, suggest.as_ref()),
            None
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, false, None),
            None
        );
    }
}
