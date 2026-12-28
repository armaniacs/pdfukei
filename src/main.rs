use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Parser;

use pdfukei::ai::openai_compat::{AiNetworkEvent, NetworkReporter};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::clean::CleanReport;
use pdfukei::clean::super_res::{DocRestorationBackend, SuperResBackend, resolve_cached_backend};
use pdfukei::cli::{
    AiRequest, Cli, ensure_writable_output, file_name_of, resolve_batch_output_path,
};
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::{
    ModelDownloadProgress, OcrBackend, OcrDocumentResult, OcrOptions, build_backend_with_progress,
};
use pdfukei::pdf_text::{TextEmbedMode, TextLayerPage, extract_document_text, page_text_presence};
use pdfukei::pipeline::{
    commit_document_with_sidecar, metadata_pages, resolve_output_path, resolve_rename_decision,
    split_pdf_file_with_ocr_and_super_res, suggest_metadata_for_pages,
};
use pdfukei::preview::inspect_pdf_file;
use pdfukei::report::{
    BatchDryRunOutcome, BatchFileOutcome, RenderedReport, ReportEvent, apply_rename_dry_run_note,
    render_report,
};
use pdfukei::splitter::{
    SplitOptions, SplitReport, read_input_bytes, split_pdf_bytes_with_cancel_and_super_res,
};

/// Reusable OCR backend borrowed across pages and batch files.
type OcrBackendSlot<'a> = Option<&'a mut (dyn OcrBackend + 'static)>;

const MIB: f64 = 1024.0 * 1024.0;

/// Progress step (10% of the file, or 8 MiB when the size is unknown) used to throttle stderr lines.
fn download_progress_step(p: &ModelDownloadProgress) -> u64 {
    match p.bytes_total {
        Some(total) if total > 0 => p.bytes_done * 10 / total,
        _ => p.bytes_done / (8 * 1024 * 1024),
    }
}

#[cfg(test)]
fn format_download_progress(p: &ModelDownloadProgress) -> String {
    format_named_download_progress("OCR model", p)
}

fn format_named_download_progress(label: &str, p: &ModelDownloadProgress) -> String {
    let amount = match p.bytes_total {
        Some(total) => format!(
            "{:.1}/{:.1} MB",
            p.bytes_done as f64 / MIB,
            total as f64 / MIB
        ),
        None => format!("{:.1} MB", p.bytes_done as f64 / MIB),
    };
    format!(
        "Downloading {label}: {} ({}/{}) {amount}",
        p.file_name,
        p.file_index + 1,
        p.file_count
    )
}

/// Build a throttled stderr reporter for model download progress.
///
/// Prints at most once per 10% step (or 8 MiB when the total size is unknown),
/// keyed by file index so each file reports its own progress independently.
fn download_progress_reporter(label: &'static str) -> impl Fn(&ModelDownloadProgress) {
    let last_printed = std::cell::Cell::new(None::<(usize, u64)>);
    move |p: &ModelDownloadProgress| {
        let key = (p.file_index, download_progress_step(p));
        if last_printed.get() != Some(key) {
            last_printed.set(Some(key));
            eprintln!("{}", format_named_download_progress(label, p));
        }
    }
}

/// Build the super-resolution backend (fail-fast), printing download progress to stderr.
fn resolve_super_res_reporting_downloads(
    explicit_dir: Option<&Path>,
) -> Result<std::sync::Arc<DocRestorationBackend>> {
    let report = download_progress_reporter("super-resolution model");
    Ok(resolve_cached_backend(explicit_dir, Some(&report))?)
}

/// Build the OCR backend, printing model download progress to stderr (stdout carries the results).
fn build_backend_reporting_downloads(ocr_options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    let report = download_progress_reporter("OCR model");
    Ok(build_backend_with_progress(ocr_options, Some(&report))?)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.list_ocr_engines {
        print!(
            "{}",
            pdfukei::ocr::engine::format_engine_list(&pdfukei::ocr::engine::registry())
        );
        return Ok(());
    }
    let options = cli.to_split_options()?;
    let ocr_options = cli.to_ocr_options()?;

    if cli.inputs.len() > 1 && cli.output.is_some() {
        return Err(pdfukei::PdfukeiError::MultipleInputsWithSingleOutput.into());
    }
    cli.validate_ocr_sidecar_outputs()?;

    let super_res_backend = if options.clean.super_res {
        Some(resolve_super_res_reporting_downloads(
            options.clean.super_res_model_dir.as_deref(),
        )?)
    } else {
        None
    };
    let super_res_ref: Option<&dyn SuperResBackend> = super_res_backend
        .as_deref()
        .map(|b| b as &dyn SuperResBackend);

    let mut ocr_backend = if cli.ocr {
        Some(build_backend_reporting_downloads(&ocr_options)?)
    } else {
        None
    };

    let mut ocr_measurement: Option<OcrMeasurement> = None;
    let outcome = if cli.inputs.len() == 1 {
        run_single(
            &cli,
            &options,
            &ocr_options,
            ocr_backend.as_deref_mut(),
            super_res_ref,
            &mut ocr_measurement,
        )
    } else {
        run_batch(
            &cli,
            &options,
            &ocr_options,
            ocr_backend.as_deref_mut(),
            super_res_ref,
            &mut ocr_measurement,
        )
    };
    if cli.ocr_report {
        print_ocr_report(ocr_measurement.as_ref());
    }
    outcome
}

/// Printed to stderr so `--format json` on stdout stays machine-readable.
fn print_ocr_report(measurement: Option<&OcrMeasurement>) {
    match measurement {
        Some(measurement) => eprintln!(
            "\n{}",
            measurement.to_markdown(pdfukei::ocr::measurement::peak_rss_bytes())
        ),
        None => eprintln!("\nOCR measurement: nothing was OCR'd"),
    }
}

/// Contain one unit of untrusted-input processing: run `work` and convert a
/// panic from third-party crates (lopdf, hayro, dct-io, doc-restoration, …)
/// into a regular error, so the boundary survives and the panic flows through
/// the existing error path.
///
/// The containment unit is the per-file analysis and conversion only. Report
/// rendering and printing are never wrapped: they do not touch untrusted
/// input, and wrapping them would misreport a print failure (a closed stdout
/// surfaces as a `println!` panic because Rust ignores SIGPIPE) as an
/// analysis error. A print panic therefore unwinds as a raw panic (exit 101),
/// identically on the single and batch paths — see `src/panic_guard.rs` for
/// the full boundary contract.
fn with_panic_contained<T>(work: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    match pdfukei::panic_guard::catch_panic(work) {
        Ok(outcome) => outcome,
        Err(err) => Err(err.into()),
    }
}

fn run_single(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<()> {
    let input = cli.single_input()?;
    let ai_request = cli.ai_request()?;
    let mut ocr_backend = ocr_backend;

    if cli.dry_run {
        // Containment unit: only the untrusted-input processing, the same
        // seam as the batch `work` closure. The note and the report print
        // below stay outside it (see `with_panic_contained`).
        let dry_run_outcome = with_panic_contained(|| {
            inspect_dry_run(
                cli,
                input,
                options,
                ocr_options,
                ai_request,
                &mut ocr_backend,
                super_res_backend,
                ocr_measurement,
            )
        })?;
        if let Some(note) = apply_rename_dry_run_note(cli.format, cli.quiet, ai_request.as_ref()) {
            eprintln!("{note}");
        }
        emit_report_now(render_report(
            ReportEvent::SingleDryRun {
                outcome: &dry_run_outcome,
            },
            cli.format,
            cli.quiet,
        ));
        return Ok(());
    }

    // Containment unit: only the untrusted-input processing (split, OCR, AI
    // metadata, document save) — the same seam as the batch `work` closure.
    // The report print below stays outside it (see `with_panic_contained`).
    let outcome = with_panic_contained(|| -> Result<BatchFileOutcome> {
        let (mut doc, report, ocr_result) = split_and_extract_ocr(
            input,
            options,
            ocr_options,
            ocr_backend,
            super_res_backend,
            ocr_measurement,
        )?;
        let mut used_names = std::collections::HashSet::new();
        let base_output = cli.resolved_output_path()?;
        let (metadata, output_path) = resolve_real_output(
            cli,
            input,
            &base_output,
            ai_request,
            ocr_result.as_ref(),
            &doc,
            &mut used_names,
        )?;
        let sidecar = embed_and_save(
            input,
            &output_path,
            &mut doc,
            &report,
            ocr_result.as_ref(),
            metadata.as_ref(),
            cli.force_ocr,
            cli.ocr_sidecar.as_deref(),
            cli.force,
        )?;
        Ok(BatchFileOutcome {
            report,
            ocr_result,
            metadata,
            output_path,
            sidecar,
        })
    })?;

    emit_report_now(render_report(
        ReportEvent::SingleRun {
            input,
            outcome: &outcome,
        },
        cli.format,
        cli.quiet,
    ));
    Ok(())
}

/// Print rendered Text lines: stderr first, then stdout (historical order).
///
/// Printing is outside the panic containment: a failing stream (e.g. a stdout
/// reader that exited first) panics here and unwinds as a raw panic
/// (exit 101), never as the contained analysis error — see
/// `with_panic_contained` and `src/panic_guard.rs`.
fn print_report_lines(stderr: &[String], stdout: &[String]) {
    for line in stderr {
        eprintln!("{line}");
    }
    for line in stdout {
        println!("{line}");
    }
}

/// Emit a fully rendered report: Text lines to their streams, JSON values
/// straight to stdout (single runs and the batch summary print immediately).
/// Must be called outside the panic containment — see `print_report_lines`.
fn emit_report_now(rendered: RenderedReport) {
    match rendered {
        RenderedReport::Text { stderr, stdout } => print_report_lines(&stderr, &stdout),
        RenderedReport::Json(value) => println!("{value}"),
    }
}

/// Emit one per-file batch report: Text lines to their streams, JSON entries
/// collected into `results` for the final batch document.
fn emit_batch_entry(rendered: RenderedReport, results: &mut Vec<serde_json::Value>) {
    match rendered {
        RenderedReport::Text { stderr, stdout } => print_report_lines(&stderr, &stdout),
        RenderedReport::Json(value) => results.push(value),
    }
}

/// stderr live indicator for explicit OpenAI-compatible requests.
/// Always printed, even under `--quiet` (external communication must be visible).
fn stderr_reporter() -> NetworkReporter {
    std::sync::Arc::new(|event| match event {
        AiNetworkEvent::Started {
            base_url, model, ..
        } => {
            eprintln!("[AI] Communicating with {base_url} (model={model})...");
        }
        AiNetworkEvent::Finished {
            status_code,
            elapsed_ms,
        } => {
            let status = status_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "error".to_string());
            eprintln!("[AI] Finished ({status}, {elapsed_ms}ms)");
        }
    })
}

/// Resolve a metadata suggestion for `provider`, building the
/// OpenAI-compatible advisor (the only network path) on explicit selection.
fn resolve_suggestion(
    cli: &Cli,
    provider: AiProvider,
    input: &Path,
    pages: &[String],
) -> Result<MetadataSuggestion> {
    let request = SuggestionRequest {
        provider,
        heuristic_refine: !cli.no_ai_heuristic,
        openai: matches!(provider, AiProvider::OpenAiCompat).then(|| OpenAiCompatRequest {
            base_url: cli.ai_base_url.clone(),
            model: cli.ai_model.clone(),
            api_key_env: cli.ai_api_key_env.clone(),
            api_key_session: None,
            timeout_secs: cli.ai_timeout_secs,
            comm_log: cli.ai_comm_log.clone(),
            file_name: Some(file_name_of(input)),
            reporter: stderr_reporter(),
        }),
    };
    Ok(suggest_metadata_for_pages(pages, &request)?)
}

/// Load the input file and extract its embedded text layer (best effort).
fn embedded_text_of_input(input: &Path) -> Result<Vec<String>> {
    let raw_bytes = read_input_bytes(input)?;
    let doc = lopdf::Document::load_mem(&raw_bytes).map_err(pdfukei::PdfukeiError::PdfParse)?;
    Ok(extract_document_text(&doc))
}

/// Resolve the real-run output path, running the metadata suggestion first so
/// `--apply-rename` can redirect the file name. `base_output` is the default
/// output path (single-run resolved path or batch per-file path).
fn resolve_real_output(
    cli: &Cli,
    input: &Path,
    base_output: &Path,
    ai_request: Option<AiRequest>,
    ocr_result: Option<&OcrDocumentResult>,
    split_doc: &lopdf::Document,
    used_names: &mut std::collections::HashSet<String>,
) -> Result<(Option<MetadataSuggestion>, std::path::PathBuf)> {
    let Some(ai_request) = ai_request else {
        ensure_writable_output(input, base_output, cli.force)?;
        return Ok((None, base_output.to_path_buf()));
    };
    let apply_rename = matches!(ai_request, AiRequest::SuggestAndRename(_));
    let provider = match ai_request {
        AiRequest::Suggest(provider) | AiRequest::SuggestAndRename(provider) => provider,
    };
    let pages = metadata_pages(ocr_result, split_doc);
    let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
    if !apply_rename {
        ensure_writable_output(input, base_output, cli.force)?;
        return Ok((Some(suggestion), base_output.to_path_buf()));
    }
    let action = resolve_rename_decision(None, Some(suggestion.suggested_filename.as_str()), true);
    let (renamed, _) = resolve_output_path(input, base_output, action, used_names, cli.force)?;
    Ok((Some(suggestion), renamed))
}

/// Shared dry-run inspection path for single and batch runs. Pure data:
/// display (format, quiet, note wording) is the caller's job via
/// `pdfukei::report`.
#[allow(clippy::too_many_arguments)]
fn inspect_dry_run(
    cli: &Cli,
    input: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ai_request: Option<AiRequest>,
    ocr_backend: &mut OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<BatchDryRunOutcome> {
    let inspection = inspect_pdf_file(input, options)?;
    let (split_doc, ocr_res, text_layer, clean) = if ocr_backend.is_some() {
        let (split_doc, report, ocr_res) = split_and_extract_ocr(
            input,
            options,
            ocr_options,
            ocr_backend.as_deref_mut(),
            super_res_backend,
            ocr_measurement,
        )?;
        let text_layer = page_text_presence(&split_doc, &report.output_layout).ok();
        (Some(split_doc), ocr_res, text_layer, report.clean)
    } else {
        // Presence display & Layer 1 dry-run clean analysis split in-memory once.
        let (text_layer, clean) =
            best_effort_text_layer_and_clean(input, options, super_res_backend);
        (None, None, text_layer, clean)
    };
    let metadata = match (ai_request, ocr_res.as_ref()) {
        (Some(AiRequest::Suggest(provider)), _) => {
            let pages = match (ocr_res.as_ref(), split_doc.as_ref()) {
                (Some(ocr), _) => ocr.pages.iter().map(|p| p.full_text()).collect::<Vec<_>>(),
                (None, Some(doc)) => extract_document_text(doc),
                (None, None) => embedded_text_of_input(input)?,
            };
            Some(resolve_suggestion(cli, provider.into(), input, &pages)?)
        }
        (Some(AiRequest::SuggestAndRename(_)), _) => None,
        (None, _) => None,
    };
    Ok(BatchDryRunOutcome {
        inspection,
        ocr_result: ocr_res,
        metadata,
        text_layer,
        clean,
    })
}

/// What one batch input's processing produced. The batch loop renders the
/// matching per-file report entry from it; the variant records which mode ran
/// so the loop picks the right event.
enum BatchWorkOutcome {
    DryRun(BatchDryRunOutcome),
    Run(BatchFileOutcome),
}

/// Counters and per-file JSON entries collected by the batch loop. The batch
/// summary is rendered from this tally.
struct BatchTally {
    succeeded: usize,
    failed: usize,
    results: Vec<serde_json::Value>,
}

/// Process every batch input through `work` and collect the per-file report
/// entries. A per-file error — including a panic from `work`, contained here —
/// becomes a failure entry and the loop continues with the remaining inputs.
/// Display (report entries, the apply-rename note) happens outside the
/// contained work. Returns the tally the batch summary is rendered from.
fn run_batch_files<W>(
    cli: &Cli,
    inputs: &[PathBuf],
    ai_request: Option<AiRequest>,
    mut work: W,
) -> BatchTally
where
    W: FnMut(&Path) -> anyhow::Result<BatchWorkOutcome>,
{
    let mut tally = BatchTally {
        succeeded: 0,
        failed: 0,
        results: Vec::with_capacity(inputs.len()),
    };
    for input in inputs {
        // Containment unit: only the per-file untrusted-input processing
        // (`work`) is wrapped; rendering and printing stay outside so a panic
        // is reported through the per-file error path, not swallowed here.
        let outcome: anyhow::Result<BatchWorkOutcome> = with_panic_contained(|| work(input));
        match outcome {
            Ok(BatchWorkOutcome::DryRun(out)) => {
                tally.succeeded += 1;
                if let Some(note) =
                    apply_rename_dry_run_note(cli.format, cli.quiet, ai_request.as_ref())
                {
                    eprintln!("{note}");
                }
                emit_batch_entry(
                    render_report(
                        ReportEvent::BatchDryRunFile {
                            input,
                            outcome: &out,
                        },
                        cli.format,
                        cli.quiet,
                    ),
                    &mut tally.results,
                );
            }
            Ok(BatchWorkOutcome::Run(out)) => {
                tally.succeeded += 1;
                emit_batch_entry(
                    render_report(
                        ReportEvent::BatchRunFile {
                            input,
                            outcome: &out,
                        },
                        cli.format,
                        cli.quiet,
                    ),
                    &mut tally.results,
                );
            }
            Err(err) => {
                tally.failed += 1;
                let error = format!("{err:#}");
                let event = if cli.dry_run {
                    ReportEvent::BatchDryRunFileFailed {
                        input,
                        error: &error,
                    }
                } else {
                    ReportEvent::BatchRunFileFailed {
                        input,
                        error: &error,
                    }
                };
                emit_batch_entry(
                    render_report(event, cli.format, cli.quiet),
                    &mut tally.results,
                );
            }
        }
    }
    tally
}

fn run_batch(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    mut ocr_backend: OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<()> {
    if let Some(dup) = cli.find_duplicate_input() {
        return Err(pdfukei::PdfukeiError::DuplicateInput { path: dup }.into());
    }
    let total_files = cli.inputs.len();
    let ai_request = cli.ai_request()?;
    let mut used_names = std::collections::HashSet::new();

    // One input's work: dry-run inspection or a real split/save. Only this
    // untrusted-input processing runs inside the loop's panic containment;
    // display happens in `run_batch_files`, outside the contained work.
    let work = |input: &Path| -> anyhow::Result<BatchWorkOutcome> {
        if cli.dry_run {
            let outcome = inspect_dry_run(
                cli,
                input,
                options,
                ocr_options,
                ai_request,
                &mut ocr_backend,
                super_res_backend,
                ocr_measurement,
            )?;
            Ok(BatchWorkOutcome::DryRun(outcome))
        } else {
            let base_output = resolve_batch_output_path(input, cli.output_dir.as_deref());
            let (mut doc, report, ocr_res) = split_and_extract_ocr(
                input,
                options,
                ocr_options,
                ocr_backend.as_deref_mut(),
                super_res_backend,
                ocr_measurement,
            )?;
            let (metadata, output_path) = resolve_real_output(
                cli,
                input,
                &base_output,
                ai_request,
                ocr_res.as_ref(),
                &doc,
                &mut used_names,
            )?;
            let sidecar = embed_and_save(
                input,
                &output_path,
                &mut doc,
                &report,
                ocr_res.as_ref(),
                metadata.as_ref(),
                cli.force_ocr,
                cli.ocr_sidecar.as_deref(),
                cli.force,
            )?;
            Ok(BatchWorkOutcome::Run(BatchFileOutcome {
                report,
                ocr_result: ocr_res,
                metadata,
                output_path,
                sidecar,
            }))
        }
    };

    let tally = run_batch_files(cli, &cli.inputs, ai_request, work);

    emit_report_now(render_report(
        ReportEvent::BatchSummary {
            total_files,
            succeeded: tally.succeeded,
            failed: tally.failed,
            results: &tally.results,
        },
        cli.format,
        cli.quiet,
    ));

    if tally.failed > 0 {
        return Err(anyhow::anyhow!(
            "batch finished with {} failure(s) out of {total_files}",
            tally.failed
        ));
    }
    Ok(())
}

/// Split `input` and optionally run OCR extraction (no embedding, no saving).
fn split_and_extract_ocr(
    input: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<(lopdf::Document, SplitReport, Option<OcrDocumentResult>)> {
    let prepared = split_pdf_file_with_ocr_and_super_res(
        input,
        options,
        Some(ocr_options),
        ocr_backend,
        None,
        ocr_measurement,
        super_res_backend,
        None,
    )?;
    Ok((prepared.doc, prepared.report, prepared.ocr))
}

/// Embed the OCR text layer and AI metadata (when present), atomically save
/// the document, and optionally publish structured OCR sidecars.
#[allow(clippy::too_many_arguments)]
fn embed_and_save(
    input: &Path,
    output_path: &Path,
    doc: &mut lopdf::Document,
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    force_ocr: bool,
    sidecar_dir: Option<&Path>,
    force: bool,
) -> Result<Option<pdfukei::ocr::SidecarPaths>> {
    let sidecar = commit_document_with_sidecar(
        input,
        output_path,
        doc,
        report,
        ocr_result,
        metadata,
        TextEmbedMode::from(force_ocr),
        sidecar_dir,
        force,
    )?;
    Ok(sidecar)
}

/// Best-effort embedded-text presence and clean report for dry-run display:
/// splits in-memory once and never fails the inspection.
fn best_effort_text_layer_and_clean(
    input: &Path,
    options: &SplitOptions,
    super_res_backend: Option<&dyn SuperResBackend>,
) -> (Option<Vec<TextLayerPage>>, Option<CleanReport>) {
    let Some(raw) = read_input_bytes(input).ok() else {
        return (None, None);
    };
    let Ok((doc, report)) =
        split_pdf_bytes_with_cancel_and_super_res(raw, options, None, super_res_backend, None)
    else {
        return (None, None);
    };
    let text_layer = page_text_presence(&doc, &report.output_layout).ok();
    (text_layer, report.clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfukei::detector::DetectedDirection;
    use pdfukei::preview::PdfInspection;

    fn progress(done: u64, total: Option<u64>) -> ModelDownloadProgress {
        ModelDownloadProgress {
            file_name: "koume_int8_light.onnx".to_string(),
            file_index: 1,
            file_count: 4,
            bytes_done: done,
            bytes_total: total,
        }
    }

    #[test]
    fn download_line_shows_file_position_and_megabytes() {
        let total = 22 * 1024 * 1024;
        assert_eq!(
            format_download_progress(&progress(total / 2, Some(total))),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 11.0/22.0 MB"
        );
        assert_eq!(
            format_download_progress(&progress(1024 * 1024, None)),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 1.0 MB"
        );
    }

    #[test]
    fn download_step_throttles_to_ten_percent_steps() {
        let total = 100;
        assert_eq!(download_progress_step(&progress(0, Some(total))), 0);
        assert_eq!(download_progress_step(&progress(9, Some(total))), 0);
        assert_eq!(download_progress_step(&progress(10, Some(total))), 1);
        assert_eq!(download_progress_step(&progress(100, Some(total))), 10);
        assert_eq!(download_progress_step(&progress(5 << 20, None)), 0);
        assert_eq!(download_progress_step(&progress(9 << 20, None)), 1);
    }

    #[test]
    fn named_download_progress_keeps_label_and_amount_wording() {
        let total = 4 * 1024 * 1024;
        assert_eq!(
            format_named_download_progress(
                "super-resolution model",
                &progress(2 * 1024 * 1024, Some(total))
            ),
            "Downloading super-resolution model: koume_int8_light.onnx (2/4) 2.0/4.0 MB"
        );
        assert_eq!(
            format_named_download_progress("OCR model", &progress(1024 * 1024, None)),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 1.0 MB"
        );
    }

    #[test]
    fn panic_containment_helper_converts_panic_to_regular_error() {
        // Unit test for the with_panic_contained helper itself: an injected
        // panic becomes a regular Err carrying the payload. The run_batch loop
        // wiring around it (per-file failure entries, counters, continuation,
        // summary) is covered by
        // batch_loop_contains_injected_panic_as_per_file_failure_and_continues.
        let outcome: anyhow::Result<()> = with_panic_contained(|| {
            panic!("boom: malformed pdf");
        });
        let err = outcome.expect_err("panic must convert to Err");
        assert!(err.to_string().contains("boom: malformed pdf"));
    }

    #[test]
    fn panic_containment_helper_passes_success_through_unchanged() {
        let outcome: anyhow::Result<u32> = with_panic_contained(|| Ok(40 + 2));
        assert_eq!(outcome.unwrap(), 42);
    }

    fn loop_test_dry_run_outcome() -> BatchDryRunOutcome {
        BatchDryRunOutcome {
            inspection: PdfInspection {
                input_pages: 1,
                split_count: 0,
                dropped_count: 0,
                output_pages: 1,
                detected_direction: DetectedDirection::HorizontalLtr,
                effective_rtl: false,
                direction_reason: "loop test".to_string(),
                pages: Vec::new(),
            },
            ocr_result: None,
            metadata: None,
            text_layer: None,
            clean: None,
        }
    }

    #[test]
    fn batch_loop_contains_injected_panic_as_per_file_failure_and_continues() {
        // Negative verification (recorded in the PR): with the per-file
        // containment in run_batch_files removed, this test fails by the
        // injected panic unwinding out of the loop.
        //
        // The work closure is the injection seam: no PDF fixture can panic
        // deterministically (malformed bytes produce ordinary errors), so the
        // loop is driven directly. The first input panics like a third-party
        // renderer would; the second returns a normal dry-run outcome.
        let cli = Cli::parse_from([
            "pdfukei",
            "--dry-run",
            "--format",
            "json",
            "broken.pdf",
            "good.pdf",
        ]);
        let inputs = cli.inputs.clone();
        let mut processed = Vec::new();
        let work = |input: &Path| -> anyhow::Result<BatchWorkOutcome> {
            processed.push(input.to_path_buf());
            if input.file_name() == Some(std::ffi::OsStr::new("broken.pdf")) {
                panic!("boom: malformed pdf");
            }
            Ok(BatchWorkOutcome::DryRun(loop_test_dry_run_outcome()))
        };

        let tally = run_batch_files(&cli, &inputs, cli.ai_request().unwrap(), work);

        // The loop continued after the panic: both inputs were processed in
        // order, and the tally carries one failure plus one success.
        assert_eq!(processed, inputs, "both inputs must be processed in order");
        assert_eq!(tally.failed, 1, "the panic must count as one failure");
        assert_eq!(tally.succeeded, 1, "the good file must still succeed");
        assert_eq!(tally.results.len(), 2);
        assert_eq!(tally.results[0]["ok"], false);
        assert!(
            tally.results[0]["error"]
                .as_str()
                .unwrap()
                .contains("boom: malformed pdf"),
            "panic payload must reach the per-file error: {}",
            tally.results[0]["error"]
        );
        assert_eq!(tally.results[1]["ok"], true);

        // The batch summary is rendered from exactly this tally.
        let summary = render_report(
            ReportEvent::BatchSummary {
                total_files: inputs.len(),
                succeeded: tally.succeeded,
                failed: tally.failed,
                results: &tally.results,
            },
            cli.format,
            cli.quiet,
        );
        match summary {
            RenderedReport::Json(value) => {
                assert_eq!(value["total_files"], 2);
                assert_eq!(value["succeeded"], 1);
                assert_eq!(value["failed"], 1);
                assert_eq!(value["results"].as_array().unwrap().len(), 2);
            }
            RenderedReport::Text { .. } => panic!("json format must render a JSON summary"),
        }
    }
}
