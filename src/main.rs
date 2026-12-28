use std::path::Path;

use anyhow::Result;
use clap::Parser;

use pdfukei::ai::openai_compat::{AiNetworkEvent, NetworkReporter};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::clean::CleanReport;
use pdfukei::clean::super_res::{DocRestorationBackend, SuperResBackend, resolve_cached_backend};
use pdfukei::cli::{
    AiRequest, Cli, OutputFormat, ensure_writable_output, file_name_of, resolve_batch_output_path,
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
        with_panic_contained(|| {
            run_single(
                &cli,
                &options,
                &ocr_options,
                ocr_backend.as_deref_mut(),
                super_res_ref,
                &mut ocr_measurement,
            )
        })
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

/// Run one unit of work (single input or one batch file), containing any
/// panic from third-party crates as a regular error so the batch or process
/// survives and the panic flows through the existing error path.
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
        let dry_run_outcome = inspect_dry_run(
            cli,
            input,
            options,
            ocr_options,
            ai_request,
            &mut ocr_backend,
            super_res_backend,
            ocr_measurement,
        )?;
        print_inspection(&dry_run_outcome, cli.format, cli.quiet);
        return Ok(());
    }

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

    match cli.format {
        OutputFormat::Json => {
            let mut summary = split_summary_json(input, &output_path, &report);
            attach_optional_report_fields(
                &mut summary,
                ocr_result.as_ref(),
                metadata.as_ref(),
                None,
                report.clean.as_ref(),
            );
            println!("{summary}");
        }
        OutputFormat::Text => {
            if !cli.quiet {
                if let Some(ref clean) = report.clean {
                    print_clean_warnings(clean);
                }
                println!("Direction: {}", report.direction_reason);
                for det in &report.detections {
                    println!("{}", det.format_log());
                }
                if let Some(ref ocr) = ocr_result {
                    print_ocr_text_summary(ocr);
                }
                if let Some(ref meta) = metadata {
                    print_metadata_summary(meta);
                }
                println!(
                    "Done: {} input page(s) -> {} output page(s) ({} spread(s) split, order={}) -> {}",
                    report.input_pages,
                    report.output_pages,
                    report.split_count,
                    if report.effective_rtl { "RTL" } else { "LTR" },
                    output_path.display()
                );
                if let Some(ref sidecar) = sidecar {
                    println!(
                        "OCR sidecar: {} , {}",
                        sidecar.markdown.display(),
                        sidecar.html.display()
                    );
                }
            }
        }
    }
    Ok(())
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

/// Best-effort dry-run outcome for one batch input: inspection, OCR result,
/// metadata suggestion, embedded-text presence, and scan-cleanup telemetry.
struct BatchDryRunOutcome {
    inspection: pdfukei::preview::PdfInspection,
    ocr_result: Option<OcrDocumentResult>,
    metadata: Option<MetadataSuggestion>,
    text_layer: Option<Vec<TextLayerPage>>,
    clean: Option<CleanReport>,
}

/// Shared dry-run inspection path for single and batch runs.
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
        (Some(AiRequest::SuggestAndRename(_)), _) => {
            if cli.format == OutputFormat::Text && !cli.quiet {
                eprintln!(
                    "note: --apply-rename applies to real runs only (ignored with --dry-run)"
                );
            }
            None
        }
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
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut results = Vec::with_capacity(total_files);
    let ai_request = cli.ai_request()?;
    let mut used_names = std::collections::HashSet::new();

    for input in &cli.inputs {
        if cli.dry_run {
            let dry_outcome = inspect_dry_run(
                cli,
                input,
                options,
                ocr_options,
                ai_request,
                &mut ocr_backend,
                super_res_backend,
                ocr_measurement,
            );

            match dry_outcome {
                Ok(out) => {
                    succeeded += 1;
                    if cli.format == OutputFormat::Text && !cli.quiet {
                        print_inspection_leading_notes(&out);
                        println!("== {}: inspect ok ==", input.display());
                        print_inspection_body(&out);
                    }
                    let insp_json = inspection_json(&out);
                    results.push(serde_json::json!({
                        "input": input.to_string_lossy(),
                        "file_name": file_name_of(input),
                        "ok": true,
                        "error": serde_json::Value::Null,
                        "inspection": insp_json,
                    }));
                }
                Err(err) => {
                    failed += 1;
                    results.push(batch_error_json(input, &format!("{err:#}")));
                }
            }
            continue;
        }

        let outcome: anyhow::Result<BatchFileOutcome> = with_panic_contained(|| {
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
            Ok(BatchFileOutcome {
                report,
                ocr_res,
                metadata,
                output_path,
                sidecar,
            })
        });
        match outcome {
            Ok(BatchFileOutcome {
                report,
                ocr_res,
                metadata,
                output_path,
                sidecar,
            }) => {
                succeeded += 1;
                if cli.format == OutputFormat::Text && !cli.quiet {
                    if let Some(ref clean) = report.clean {
                        print_clean_warnings(clean);
                    }
                    println!(
                        "Done: {} ({}p -> {}p, {} split) -> {}",
                        input.display(),
                        report.input_pages,
                        report.output_pages,
                        report.split_count,
                        output_path.display()
                    );
                    if let Some(ref ocr) = ocr_res {
                        print_ocr_text_summary(ocr);
                    }
                    if let Some(ref meta) = metadata {
                        print_metadata_summary(meta);
                    }
                    if let Some(ref sidecar) = sidecar {
                        println!(
                            "OCR sidecar: {} , {}",
                            sidecar.markdown.display(),
                            sidecar.html.display()
                        );
                    }
                }
                let mut entry = split_summary_json(input, &output_path, &report);
                attach_optional_report_fields(
                    &mut entry,
                    ocr_res.as_ref(),
                    metadata.as_ref(),
                    None,
                    report.clean.as_ref(),
                );
                results.push(entry);
            }
            Err(err) => {
                failed += 1;
                results.push(batch_error_json(input, &format!("{err:#}")));
                if cli.format == OutputFormat::Text && !cli.quiet {
                    eprintln!("Failed: {}: {err:#}", input.display());
                }
            }
        }
    }

    match cli.format {
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::json!({
                    "total_files": total_files,
                    "succeeded": succeeded,
                    "failed": failed,
                    "results": results,
                })
            );
        }
        OutputFormat::Text => {
            if !cli.quiet {
                println!("Batch: {succeeded}/{total_files} succeeded, {failed} failed");
            }
        }
    }

    if failed > 0 {
        return Err(anyhow::anyhow!(
            "batch finished with {failed} failure(s) out of {total_files}"
        ));
    }
    Ok(())
}

/// Collected per-file result for a real batch run.
struct BatchFileOutcome {
    report: SplitReport,
    ocr_res: Option<OcrDocumentResult>,
    metadata: Option<MetadataSuggestion>,
    output_path: std::path::PathBuf,
    sidecar: Option<pdfukei::ocr::SidecarPaths>,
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

fn print_clean_warnings(clean: &CleanReport) {
    for w in &clean.warnings {
        eprintln!("{w}");
    }
}

fn print_lines(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
}

/// Print stderr warnings (if any) shared by single and batch dry-run displays.
fn print_inspection_leading_notes(out: &BatchDryRunOutcome) {
    if let Some(ref clean) = out.clean {
        print_clean_warnings(clean);
    }
}

/// Stdout lines shared by single and batch dry-run text output, in contract order.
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

/// Common stdout body for single (`--dry-run`) and batch dry-run text output.
fn print_inspection_body(out: &BatchDryRunOutcome) {
    print_lines(&inspection_body_lines(out));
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

/// JSON value for dry-run inspection with the same optional report fields.
fn inspection_json(out: &BatchDryRunOutcome) -> serde_json::Value {
    let mut value = pdfukei::preview::inspection_to_json(&out.inspection);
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
        target["text_layer"] = pdfukei::preview::text_layer_summary_to_json(pages);
    }
    if let Some(clean) = clean {
        target["clean"] = clean.summary.to_json();
    }
}

fn print_inspection(out: &BatchDryRunOutcome, format: OutputFormat, quiet: bool) {
    match format {
        OutputFormat::Json => {
            println!("{}", inspection_json(out));
        }
        OutputFormat::Text => {
            if !quiet {
                print_inspection_leading_notes(out);
                print_inspection_body(out);
                println!("{}", would_process_line(out));
            }
        }
    }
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

fn print_metadata_summary(meta: &MetadataSuggestion) {
    print_lines(&metadata_summary_lines(meta));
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

fn print_ocr_text_summary(ocr: &OcrDocumentResult) {
    print_lines(&ocr_text_summary_lines(ocr));
}

/// Build the per-file failure entry for batch `--format json` output.
///
/// Contract: same keys as [`split_summary_json`] with `output: null`,
/// `ok: false`, an `error` message, zero counts, `effective_rtl: false` and
/// an empty `direction_reason`. The documented key layout lives in
/// `docs/cli.html` (`#json-output`); update it together with this function.
fn batch_error_json(input: &std::path::Path, error: &str) -> serde_json::Value {
    serde_json::json!({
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
    })
}

/// Build the per-file success entry for batch `--format json` output.
///
/// Contract: `input` / `file_name` / `output` / `ok: true` / `error: null` /
/// counts / `effective_rtl` / `direction_reason`. The documented key layout
/// lives in `docs/cli.html` (`#json-output`); update it together with this
/// function. Dry-run results carry `inspection` (see
/// [`pdfukei::preview::inspection_to_json`]) instead and have no `output` key.
fn split_summary_json(
    input: &std::path::Path,
    output: &std::path::Path,
    report: &pdfukei::splitter::SplitReport,
) -> serde_json::Value {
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

    fn sample_dry_run_outcome() -> BatchDryRunOutcome {
        use pdfukei::clean::{CleanPageDto, CleanSummaryDto};
        use pdfukei::detector::DetectedDirection;
        use pdfukei::geometry::PdfRect;
        use pdfukei::ocr::model_store::OcrModelSource;
        use pdfukei::ocr::{OcrPageResult, OcrTextLine};
        use pdfukei::preview::{PageInspection, PdfInspection};

        BatchDryRunOutcome {
            inspection: PdfInspection {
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
            },
            ocr_result: Some(OcrDocumentResult {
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
            }),
            metadata: Some(MetadataSuggestion {
                suggested_filename: "invoice".to_string(),
                category: "請求書".to_string(),
                summary: "請求書の要約".to_string(),
                provider_used: "heuristic".to_string(),
                fallback_reason: Some("offline".to_string()),
            }),
            text_layer: Some(vec![TextLayerPage {
                output_page_number: 1,
                source_input_page: 1,
                has_text_layer: true,
            }]),
            clean: Some(CleanReport {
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
                        skipped_reason: Some(pdfukei::clean::CleanSkipReason::UserOverride),
                        dewarp_status: None,
                        dewarp_curvature: None,
                        dewarp_mesh: None,
                        ink_black_point: None,
                        ink_applied: None,
                        figure_protected_ratio: None,
                    }],
                },
                warnings: vec!["clean warning".to_string()],
            }),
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
    fn batch_file_panic_is_contained_as_per_file_error() {
        // The per-file closure and single-input path route through this helper;
        // an injected panic must become a regular Err (recorded per-file by
        // run_batch) instead of unwinding out of the loop.
        let outcome: anyhow::Result<()> = with_panic_contained(|| {
            panic!("boom: malformed pdf");
        });
        let err = outcome.expect_err("panic must convert to Err");
        assert!(err.to_string().contains("boom: malformed pdf"));
    }

    #[test]
    fn batch_file_success_passes_through_panic_containment_unchanged() {
        let outcome: anyhow::Result<u32> = with_panic_contained(|| Ok(40 + 2));
        assert_eq!(outcome.unwrap(), 42);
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
}
