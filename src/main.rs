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
use pdfukei::splitter::{SplitOptions, SplitReport, split_pdf_bytes_with_cancel_and_super_res};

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

/// Build the super-resolution backend (fail-fast), printing download progress to stderr.
fn resolve_super_res_reporting_downloads(
    explicit_dir: Option<&Path>,
) -> Result<std::sync::Arc<DocRestorationBackend>> {
    let last_printed = std::cell::Cell::new(None::<(usize, u64)>);
    let report = |p: &ModelDownloadProgress| {
        let key = (p.file_index, download_progress_step(p));
        if last_printed.get() != Some(key) {
            last_printed.set(Some(key));
            eprintln!(
                "{}",
                format_named_download_progress("super-resolution model", p)
            );
        }
    };
    Ok(resolve_cached_backend(explicit_dir, Some(&report))?)
}

/// Build the OCR backend, printing model download progress to stderr (stdout carries the results).
fn build_backend_reporting_downloads(ocr_options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    let last_printed = std::cell::Cell::new(None::<(usize, u64)>);
    let report = |p: &ModelDownloadProgress| {
        let key = (p.file_index, download_progress_step(p));
        if last_printed.get() != Some(key) {
            last_printed.set(Some(key));
            eprintln!("{}", format_download_progress(p));
        }
    };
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
    let raw_bytes = std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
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
    match ai_request {
        None => {
            ensure_writable_output(input, base_output, cli.force)?;
            Ok((None, base_output.to_path_buf()))
        }
        Some(AiRequest::Suggest(provider)) => {
            let pages = metadata_pages(ocr_result, split_doc);
            let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
            ensure_writable_output(input, base_output, cli.force)?;
            Ok((Some(suggestion), base_output.to_path_buf()))
        }
        Some(AiRequest::SuggestAndRename(provider)) => {
            let pages = metadata_pages(ocr_result, split_doc);
            let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
            let action =
                resolve_rename_decision(None, Some(suggestion.suggested_filename.as_str()), true);
            let (renamed, _renamed_flag) =
                resolve_output_path(input, base_output, action, used_names, cli.force)?;
            Ok((Some(suggestion), renamed))
        }
    }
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
                        if let Some(ref clean) = out.clean {
                            print_clean_warnings(clean);
                        }
                        println!("== {}: inspect ok ==", input.display());
                        println!("Direction: {}", out.inspection.direction_reason);
                        for det in &out.inspection.pages {
                            println!("{}", det.log_line);
                        }
                        if let Some(ref ocr) = out.ocr_result {
                            print_ocr_text_summary(ocr);
                        }
                        if let Some(ref pages) = out.text_layer {
                            print_text_layer_summary(pages);
                        }
                        if let Some(ref meta) = out.metadata {
                            print_metadata_summary(meta);
                        }
                    }
                    let mut insp_json = pdfukei::preview::inspection_to_json(&out.inspection);
                    attach_optional_report_fields(
                        &mut insp_json,
                        out.ocr_result.as_ref(),
                        out.metadata.as_ref(),
                        out.text_layer.as_deref(),
                        out.clean.as_ref(),
                    );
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

        let outcome: anyhow::Result<BatchFileOutcome> = (|| {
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
        })();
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
    Ok(commit_document_with_sidecar(
        input,
        output_path,
        doc,
        report,
        ocr_result,
        metadata,
        TextEmbedMode::from(force_ocr),
        sidecar_dir,
        force,
    )
    .map_err(|e| match e {
        pdfukei::PdfukeiError::TransparentText(_) | pdfukei::PdfukeiError::Io { .. } => e,
        other => other,
    })?)
}

/// Best-effort embedded-text presence and clean report for dry-run display:
/// splits in-memory once and never fails the inspection.
fn best_effort_text_layer_and_clean(
    input: &Path,
    options: &SplitOptions,
    super_res_backend: Option<&dyn SuperResBackend>,
) -> (Option<Vec<TextLayerPage>>, Option<CleanReport>) {
    let Some(raw) = std::fs::read(input)
        .map_err(|source| pdfukei::PdfukeiError::Io {
            path: input.to_path_buf(),
            source,
        })
        .ok()
    else {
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
            let mut v = pdfukei::preview::inspection_to_json(&out.inspection);
            attach_optional_report_fields(
                &mut v,
                out.ocr_result.as_ref(),
                out.metadata.as_ref(),
                out.text_layer.as_deref(),
                out.clean.as_ref(),
            );
            println!("{v}");
        }
        OutputFormat::Text => {
            if !quiet {
                if let Some(ref clean) = out.clean {
                    print_clean_warnings(clean);
                }
                println!("Direction: {}", out.inspection.direction_reason);
                for det in &out.inspection.pages {
                    println!("{}", det.log_line);
                }
                if let Some(ref ocr) = out.ocr_result {
                    print_ocr_text_summary(ocr);
                }
                if let Some(ref pages) = out.text_layer {
                    print_text_layer_summary(pages);
                }
                if let Some(ref meta) = out.metadata {
                    print_metadata_summary(meta);
                }
                println!(
                    "Would process: {} input page(s) -> {} output page(s) ({} spread(s) split, order={})",
                    out.inspection.input_pages,
                    out.inspection.output_pages,
                    out.inspection.split_count,
                    if out.inspection.effective_rtl {
                        "RTL"
                    } else {
                        "LTR"
                    },
                );
            }
        }
    }
}

/// One-line embedded-text presence summary for dry-run text output.
fn print_text_layer_summary(pages: &[TextLayerPage]) {
    let with_text: Vec<usize> = pages
        .iter()
        .filter(|p| p.has_text_layer)
        .map(|p| p.output_page_number)
        .collect();
    if with_text.is_empty() {
        println!(
            "Text layer: 0/{} output page(s) have embedded text",
            pages.len()
        );
    } else {
        let list = with_text
            .iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "Text layer: {}/{} output page(s) have embedded text ({list})",
            with_text.len(),
            pages.len()
        );
    }
}

fn print_metadata_summary(meta: &MetadataSuggestion) {
    println!(
        "Metadata: {} [{}] (provider={})",
        meta.suggested_filename, meta.category, meta.provider_used,
    );
    if !meta.summary.is_empty() {
        println!("  Summary: {}", meta.summary);
    }
    if let Some(ref reason) = meta.fallback_reason {
        println!("  Fallback: {reason}");
    }
}

fn print_ocr_text_summary(ocr: &OcrDocumentResult) {
    println!(
        "OCR: engine={} model={} (source={}, min_score={:.2}, total_lines={})",
        ocr.engine,
        ocr.model,
        ocr.model_source.as_code(),
        ocr.min_score,
        ocr.total_lines,
    );
    for pg in &ocr.pages {
        println!(
            "  Output page {:>4} (from input page {}): {} line(s){}",
            pg.output_page_number,
            pg.source_input_page,
            pg.lines.len(),
            if pg.vertical_layout {
                " [vertical]"
            } else {
                ""
            },
        );
        for line in &pg.lines {
            println!("    [{:.2}] {}", line.confidence, line.text);
        }
    }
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
}
