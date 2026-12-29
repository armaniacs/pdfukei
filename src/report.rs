//! CLI report assembly: report events rendered as Text lines or JSON values.
//!
//! Every piece of Text wording and JSON entry assembly for the CLI lives
//! here: [`render_report`] holds the single [`OutputFormat`] match, the
//! apply-rename note rides the rendered fragment it precedes, and the
//! per-file failure message is assembled by `error_chain_message` —
//! callers hand over events and emit what [`render_report`] returns. Two
//! boundaries remain in the binary on purpose:
//!
//! - Emitting a [`RenderedReport`] is a two-arm match in the binary
//!   (`emit_report_now` for single runs and the batch summary,
//!   `emit_batch_entry` for per-file batch entries). A new `RenderedReport`
//!   variant must add an arm to both; the non-exhaustive matches make the
//!   compiler point at them.
//! - [`ReportEvent::BatchSummary`] takes the per-file entries as
//!   already-rendered [`serde_json::Value`]s, not typed outcomes: the batch
//!   loop collects each file's JSON entry as it is rendered, so the typed
//!   data is gone by summary time. The summary folds those values in
//!   verbatim, which freezes the per-file JSON shape as the interchange
//!   format between the loop and the summary.
//!
//! JSON entries stay assembled with the [`serde_json::json!`] macro rather
//! than serde structs: optional keys (`ocr` / `metadata` / `text_layer` /
//! `clean`, the batch summary's `panicked` panic count, and the per-file
//! failure's `panic_location` position) are attached after the base object
//! exists, mirroring the historical contract. Key order is a workspace
//! premise, recorded here because the goldens depend on it: `serde_json`'s
//! default map is a `BTreeMap` and the `preserve_order` feature is NOT
//! enabled anywhere in this workspace, so every document serializes in
//! sorted key order (which is why `panicked` lands between `failed` and
//! `results`). Enabling `serde_json/preserve_order`, directly or through a
//! future dependency, would switch every JSON document to insertion order
//! and break the golden tests wholesale. The documented key layout lives in
//! `docs/cli.html` (`#json-output`); the docs_site guard restores the
//! golden JSON and fails CI when the docs' key lists drift, so updating
//! `batch_error_json` / `split_summary_json` without the docs is caught.

use std::path::Path;

use anyhow::Error;
use clap::ValueEnum;

use crate::ai::MetadataSuggestion;
use crate::clean::CleanReport;
use crate::ocr::{OcrDocumentResult, SidecarPaths};
use crate::output_policy::file_name_of;
use crate::pdf_text::TextLayerPage;
use crate::preview::{PdfInspection, inspection_to_json, text_layer_summary_to_json};
use crate::splitter::SplitReport;

/// Machine-readable output format for inspection reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum OutputFormat {
    /// Human-readable per-page logs (default, backward compatible).
    #[default]
    Text,
    /// Single JSON document for agents and scripts.
    Json,
}

/// Collected per-file result for a real run: split statistics, OCR result,
/// metadata suggestion, output path, and sidecar. One real run — single or
/// batch — processes exactly one file, so both modes share this outcome and
/// the report events [`ReportEvent::SingleRun`] / [`ReportEvent::BatchRunFile`].
///
/// The clean telemetry lives inside [`SplitReport`] (`report.clean`) because
/// the splitter produces it as part of the split, while the dry-run outcome
/// keeps its clean report top-level (see [`DryRunOutcome`]); both render to
/// the same top-level `clean` JSON key, so the asymmetry never shows in the
/// output contract (`docs/cli.html#json-output`).
pub struct RunOutcome {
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
/// Single and batch dry runs build the same struct, so its two construction
/// sites produce one shared shape.
///
/// The field layout mirrors how the data is produced, not a normalized
/// schema, and the JSON contract depends on it: `clean` sits top-level
/// because the dry-run clean analysis comes from a separate best-effort
/// in-memory split (it never flows through [`SplitReport`]), and
/// `text_layer` exists only here because embedded-text presence is a
/// dry-run-only report item — real-run entries never carry the key (see
/// `run_entry_json`). All optional fields still render at the same
/// top-level JSON keys for both modes, so this shape is part of the
/// documented contract (`docs/cli.html#json-output`); do not "symmetrize"
/// it.
pub struct DryRunOutcome {
    pub inspection: PdfInspection,
    pub ocr_result: Option<OcrDocumentResult>,
    pub metadata: Option<MetadataSuggestion>,
    /// Embedded-text presence: a dry-run-only report item by contract.
    pub text_layer: Option<Vec<TextLayerPage>>,
    /// Scan-cleanup telemetry, collected outside [`SplitReport`] on the
    /// dry-run path; renders at the same top-level `clean` key as real runs.
    pub clean: Option<CleanReport>,
}

/// One reportable CLI event, rendered by [`render_report`].
pub enum ReportEvent<'a> {
    /// Single-input dry run: body lines plus the `Would process` trailer.
    /// `apply_rename_requested` prepends the stderr note that renaming needs
    /// a real run (see `apply_rename_dry_run_note`).
    SingleDryRun {
        outcome: &'a DryRunOutcome,
        apply_rename_requested: bool,
    },
    /// Batch dry-run file success: `inspect ok` header plus body lines. The
    /// rename note (see `apply_rename_dry_run_note`) precedes each
    /// successful file's report, so a multi-file batch prints it per file.
    BatchDryRunFile {
        input: &'a Path,
        outcome: &'a DryRunOutcome,
        apply_rename_requested: bool,
    },
    /// Batch dry-run file failure: JSON entry only (dry-run failures print no
    /// Text output). `error` is rendered through `error_chain_message`;
    /// `panic_location` is the recorded `src/…:line:col` panic position when
    /// the failure was a contained panic whose position could be attributed;
    /// Text rendering ignores it.
    BatchDryRunFileFailed {
        input: &'a Path,
        error: &'a Error,
        panic_location: Option<&'a str>,
    },
    /// Single real-run success: Direction/detections, Done line, OCR,
    /// metadata, sidecar.
    SingleRun {
        input: &'a Path,
        outcome: &'a RunOutcome,
    },
    /// Batch real-run file success: Done line, OCR, metadata, sidecar.
    BatchRunFile {
        input: &'a Path,
        outcome: &'a RunOutcome,
    },
    /// Batch real-run file failure: JSON entry plus the `Failed:` stderr line.
    /// `error` is rendered through `error_chain_message`; `panic_location`
    /// carries the recorded panic position for a contained panic failure (see
    /// `batch_error_json`); Text rendering ignores it.
    BatchRunFileFailed {
        input: &'a Path,
        error: &'a Error,
        panic_location: Option<&'a str>,
    },
    /// Final batch summary; JSON mode folds `results` into one document.
    /// `results` holds the already-rendered per-file JSON entries, not typed
    /// outcomes (the batch loop collects each entry as it is rendered — see
    /// the module doc). `panicked` counts the failures that were contained
    /// panics (a subset of `failed`); it is a JSON-only key, omitted when 0,
    /// and never changes the Text summary line.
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
            let (mut stderr, stdout) = event_text_lines(&event, quiet);
            // The apply-rename note rides the same rendered fragment as the
            // report it precedes: `RenderedReport::Text` flushes stderr
            // before stdout, so making it the fragment's first stderr line
            // keeps the historical "note → report body" stream order with no
            // separate print site. JSON mode never renders Text lines, so
            // the note cannot leak into machine-readable output.
            if let Some(note) =
                apply_rename_dry_run_note(format, quiet, event.apply_rename_requested())
            {
                stderr.insert(0, note.to_string());
            }
            RenderedReport::Text { stderr, stdout }
        }
    }
}

impl ReportEvent<'_> {
    /// Whether the run behind this event requested `--apply-rename`. Only
    /// the dry-run success events carry the flag: the note is a dry-run-only
    /// display and the batch loop emits it once per successful file.
    fn apply_rename_requested(&self) -> bool {
        match self {
            ReportEvent::SingleDryRun {
                apply_rename_requested,
                ..
            }
            | ReportEvent::BatchDryRunFile {
                apply_rename_requested,
                ..
            } => *apply_rename_requested,
            _ => false,
        }
    }
}

/// The stderr note printed before a dry-run report when `--apply-rename` was
/// requested: renaming applies to real runs only. `None` when silent (JSON
/// mode and quiet Text print nothing).
fn apply_rename_dry_run_note(
    format: OutputFormat,
    quiet: bool,
    rename_requested: bool,
) -> Option<&'static str> {
    (rename_requested && format == OutputFormat::Text && !quiet)
        .then_some("note: --apply-rename applies to real runs only (ignored with --dry-run)")
}

/// Text lines for `event`: stderr lines first, stdout lines second.
fn event_text_lines(event: &ReportEvent<'_>, quiet: bool) -> (Vec<String>, Vec<String>) {
    if quiet {
        return (Vec::new(), Vec::new());
    }
    match event {
        ReportEvent::SingleDryRun { outcome, .. } => {
            let mut stdout = inspection_body_lines(outcome);
            stdout.push(would_process_line(outcome));
            (clean_warning_lines(outcome.clean.as_ref()), stdout)
        }
        ReportEvent::BatchDryRunFile { input, outcome, .. } => {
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
            vec![format!(
                "Failed: {}: {}",
                input.display(),
                error_chain_message(error)
            )],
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
        ReportEvent::SingleDryRun { outcome, .. } => inspection_json(outcome),
        ReportEvent::BatchDryRunFile { input, outcome, .. } => serde_json::json!({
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
        } => batch_error_json(input, &error_chain_message(error), *panic_location),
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

/// Build the per-file success JSON entry for a real run. `text_layer` is
/// passed as `None` on purpose: embedded-text presence is a dry-run-only
/// report item, so real-run entries never carry the key (see
/// [`DryRunOutcome`]). The optional fields render at the same top-level keys
/// as dry-run entries; the documented key layout lives in `docs/cli.html`
/// (`#json-output`).
fn run_entry_json(input: &Path, outcome: &RunOutcome) -> serde_json::Value {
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
fn inspection_body_lines(out: &DryRunOutcome) -> Vec<String> {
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

fn would_process_line(out: &DryRunOutcome) -> String {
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
fn inspection_json(out: &DryRunOutcome) -> serde_json::Value {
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

/// The failure message for a per-file error: anyhow's alternate Display — the
/// `cause: root` chain joined with ": ". This is the report-side half of the
/// error contract: the JSON `error` value and the Text `Failed:` line both
/// render exactly this string, so the assembly lives here with the rest of
/// the wording instead of at the call sites.
fn error_chain_message(err: &Error) -> String {
    format!("{err:#}")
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

    fn sample_run_outcome() -> RunOutcome {
        RunOutcome {
            report: sample_report(),
            ocr_result: Some(sample_ocr_result()),
            metadata: Some(sample_metadata()),
            output_path: std::path::PathBuf::from("out.pdf"),
            sidecar: None,
        }
    }

    fn sample_dry_run_outcome() -> DryRunOutcome {
        DryRunOutcome {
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
        // The trailer's exact wording is delegated to the golden tests:
        // GOLDEN_SINGLE_DRY_RUN_TEXT pins "Would process: 3 input page(s)
        // -> 4 output page(s) (1 spread(s) split, order=LTR)" byte-for-byte,
        // so re-pinning the full sentence here would double the edit surface
        // for wording changes. The unit keeps only the value mapping the
        // golden cannot attribute: counts and the order branch come from
        // the outcome fields, not from constants.
        let trailer = would_process_line(&out);
        assert!(trailer.starts_with("Would process: 2 "), "{trailer}");
        assert!(trailer.contains("3 output page(s)"), "{trailer}");
        assert!(trailer.ends_with("order=LTR)"), "{trailer}");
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

        let empty = DryRunOutcome {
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

        let bare = RunOutcome {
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
            apply_rename_requested: false,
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
        // The per-file Done line's wording is delegated to the golden tests
        // (GOLDEN_BATCH_SUCCESS_TEXT pins the full sentence byte-for-byte).
        // The unit keeps the stream split and the unit-unique facts: the
        // Done line leads stdout with the outcome's counts, and the OCR +
        // metadata lines the goldens never exercise follow it in order.
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchRunFile {
                input: Path::new("in.pdf"),
                outcome: &outcome,
            },
            false,
        );
        assert_eq!(stderr, vec!["clean warning".to_string()]);
        let done = &stdout[0];
        assert!(
            done.starts_with("Done: "),
            "Done line must lead stdout: {done:?}"
        );
        assert!(done.contains("2p -> 3p"), "input/output counts: {done:?}");
        assert!(done.contains("1 split"), "split count: {done:?}");
        assert!(done.ends_with("out.pdf"), "output path: {done:?}");
        assert_eq!(
            &stdout[1..],
            vec![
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

        // Failure wording goes to stderr only. The Failed line's exact
        // wording is delegated to the golden tests (GOLDEN_BATCH_MIXED_TEXT_
        // STDERR pins the full sentence byte-for-byte); the unit keeps the
        // stream split and the verbatim error usage: exactly one stderr line
        // ending with the error chain, nothing on stdout. A panic failure
        // with a recorded position keeps the same Text line (the position is
        // a JSON-only field, never appended to the wording), and the message
        // is anyhow's alternate chain format assembled report-side via
        // `error_chain_message`.
        for (error, panic_location) in [
            (anyhow::anyhow!("boom"), None),
            (
                anyhow::anyhow!("unexpected panic while processing: boom"),
                Some("src/main.rs:986:17"),
            ),
        ] {
            let (stderr, stdout) = event_text_lines(
                &ReportEvent::BatchRunFileFailed {
                    input: Path::new("in.pdf"),
                    error: &error,
                    panic_location,
                },
                false,
            );
            assert_eq!(stderr.len(), 1, "{stderr:?}");
            assert!(
                stderr[0].ends_with(&format!(": {error}")),
                "the error chain must be used verbatim, never extended: {:?}",
                stderr[0]
            );
            assert!(stdout.is_empty());
        }

        // Summary wording. The exact summary sentence is delegated to the
        // golden tests (GOLDEN_BATCH_MIXED_TEXT_STDOUT pins "Batch: 1/2
        // succeeded, 1 failed" byte-for-byte); the unit keeps the stream
        // split and the unit-unique fact that the Text summary line is
        // unaffected by the JSON-only panic count.
        let summary = |panicked: usize| {
            event_text_lines(
                &ReportEvent::BatchSummary {
                    total_files: 2,
                    succeeded: 1,
                    failed: 1,
                    panicked,
                    results: &[],
                },
                false,
            )
        };
        let (stderr, stdout) = summary(0);
        assert!(stderr.is_empty(), "the summary goes to stdout: {stderr:?}");
        assert_eq!(stdout.len(), 1, "{stdout:?}");
        assert!(stdout[0].starts_with("Batch: "), "{stdout:?}");
        let (panicked_stderr, panicked_stdout) = summary(1);
        assert!(panicked_stderr.is_empty());
        assert_eq!(
            stdout, panicked_stdout,
            "the panic count is a JSON-only extension and must not alter the Text summary"
        );
    }

    #[test]
    fn dry_run_file_text_has_header_and_body_without_trailer() {
        let out = sample_dry_run_outcome();
        let (stderr, stdout) = event_text_lines(
            &ReportEvent::BatchDryRunFile {
                input: Path::new("in.pdf"),
                outcome: &out,
                apply_rename_requested: false,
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
                error: &anyhow::anyhow!("boom"),
                panic_location: Some("src/main.rs:986:17"),
            },
            false,
        );
        assert!(stderr.is_empty() && stdout.is_empty());
    }

    #[test]
    fn apply_rename_note_shows_only_for_unquiet_text_dry_runs() {
        // The pure predicate: rename requested, Text, non-quiet. The
        // fragment placement (stderr head, before the body) and the JSON
        // suppression are pinned at the render level by
        // `dry_run_note_leads_the_stderr_of_the_fragment_it_precedes` and
        // `dry_run_note_is_never_rendered_in_json_mode`.
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, false, true),
            Some("note: --apply-rename applies to real runs only (ignored with --dry-run)")
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, true, true),
            None
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Json, false, true),
            None
        );
        assert_eq!(
            apply_rename_dry_run_note(OutputFormat::Text, false, false),
            None
        );
    }

    #[test]
    fn dry_run_note_leads_the_stderr_of_the_fragment_it_precedes() {
        // Timing pin: the note is the first stderr line of the SAME rendered
        // fragment as the dry-run report (single and batch file alike), so
        // the historical "note → report body" stream order is structural.
        // Reverting the note to a caller-side `eprintln!` (the pre-unification
        // third path) empties the fragment's stderr and fails this test.
        let out = sample_dry_run_outcome();
        let note = "note: --apply-rename applies to real runs only (ignored with --dry-run)";

        let rendered = render_report(
            ReportEvent::SingleDryRun {
                outcome: &out,
                apply_rename_requested: true,
            },
            OutputFormat::Text,
            false,
        );
        let RenderedReport::Text { stderr, stdout } = rendered else {
            panic!("text format must render a Text fragment");
        };
        assert_eq!(stderr.first().map(String::as_str), Some(note));
        // The note precedes the rest of the fragment: clean warnings, then
        // the stdout body with its `Would process` trailer.
        assert_eq!(stderr.get(1).map(String::as_str), Some("clean warning"));
        assert_eq!(stdout[0], "Direction: horizontal text");
        let trailer = stdout.last().expect("body has the trailer");
        assert!(
            trailer.starts_with("Would process: "),
            "the note must precede the report, not sit after it: {trailer}"
        );

        // Batch: each successful file's report carries the note the same way.
        let rendered = render_report(
            ReportEvent::BatchDryRunFile {
                input: Path::new("in.pdf"),
                outcome: &out,
                apply_rename_requested: true,
            },
            OutputFormat::Text,
            false,
        );
        let RenderedReport::Text { stderr, stdout } = rendered else {
            panic!("text format must render a Text fragment");
        };
        assert_eq!(stderr.first().map(String::as_str), Some(note));
        assert_eq!(stdout[0], "== in.pdf: inspect ok ==");

        // Real-run and failure events never carry the note.
        let run = sample_run_outcome();
        let rendered = render_report(
            ReportEvent::BatchRunFile {
                input: Path::new("in.pdf"),
                outcome: &run,
            },
            OutputFormat::Text,
            false,
        );
        let RenderedReport::Text { stderr, .. } = rendered else {
            panic!("text format must render a Text fragment");
        };
        assert_eq!(stderr, vec!["clean warning".to_string()]);
    }

    #[test]
    fn dry_run_note_is_never_rendered_in_json_mode() {
        // JSON-mode pin: a rename-requested dry run renders a JSON value that
        // carries no note anywhere, so machine-readable output stays clean
        // even when the Text note is due.
        let out = sample_dry_run_outcome();
        let events = [
            ReportEvent::SingleDryRun {
                outcome: &out,
                apply_rename_requested: true,
            },
            ReportEvent::BatchDryRunFile {
                input: Path::new("in.pdf"),
                outcome: &out,
                apply_rename_requested: true,
            },
        ];
        for event in events {
            let rendered = render_report(event, OutputFormat::Json, false);
            let RenderedReport::Json(value) = rendered else {
                panic!("json format must render a JSON fragment");
            };
            let serialized = value.to_string();
            assert!(
                !serialized.contains("--apply-rename"),
                "the apply-rename note must not reach JSON output: {serialized}"
            );
        }
    }

    #[test]
    fn error_chain_message_keeps_the_anyhow_alternate_chain_format() {
        // The per-file failure message is assembled report-side, in exactly
        // anyhow's alternate Display (`outer: root` chain joined with ": ").
        // Swapping it for plain `to_string()` (root only) or any other format
        // breaks the JSON `error` contract byte-for-byte.
        let err = anyhow::anyhow!("root cause").context("outer context");
        assert_eq!(error_chain_message(&err), "outer context: root cause");
        assert_ne!(error_chain_message(&err), err.to_string());

        // The failure events render the same chain message into the JSON
        // `error` value (the Text `Failed:` line uses the identical string).
        let value = event_json(&ReportEvent::BatchRunFileFailed {
            input: Path::new("in.pdf"),
            error: &err,
            panic_location: None,
        });
        assert_eq!(value["error"], "outer context: root cause");
    }
}
