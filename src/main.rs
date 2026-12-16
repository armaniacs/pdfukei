use std::path::Path;

use anyhow::Result;
use clap::Parser;

use pdfukei::ai::heuristic::sample_context;
use pdfukei::ai::openai_compat::{
    AiNetworkEvent, NetworkReporter, OpenAiCompatAdvisor, OpenAiCompatConfig,
};
use pdfukei::ai::{
    AiProvider, MetadataAdvisor, MetadataSuggestion, refine_with_heuristic,
    suggest_for_provider_with_options,
};
use pdfukei::cli::{
    AiRequest, Cli, OutputFormat, ensure_writable_output, file_name_of, resolve_batch_output_path,
    resolve_renamed_output,
};
use pdfukei::metadata::embed_ai_metadata;
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::{
    ModelDownloadProgress, OcrBackend, OcrDocumentResult, OcrOptions, build_backend_with_progress,
    extract_ocr_on_split_document,
};
use pdfukei::pdf_text::{
    TextEmbedMode, TextLayerPage, embed_transparent_text_layer, extract_document_text,
    page_text_presence,
};
use pdfukei::preview::inspect_pdf_file;
use pdfukei::splitter::{SplitOptions, SplitReport, save_split_document, split_pdf_bytes};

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
    let amount = match p.bytes_total {
        Some(total) => format!(
            "{:.1}/{:.1} MB",
            p.bytes_done as f64 / MIB,
            total as f64 / MIB
        ),
        None => format!("{:.1} MB", p.bytes_done as f64 / MIB),
    };
    format!(
        "Downloading OCR model: {} ({}/{}) {amount}",
        p.file_name,
        p.file_index + 1,
        p.file_count
    )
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
            &mut ocr_measurement,
        )
    } else {
        run_batch(
            &cli,
            &options,
            &ocr_options,
            ocr_backend.as_deref_mut(),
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
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<()> {
    let input = cli.single_input()?;
    let ai_request = cli.ai_request()?;

    if cli.dry_run {
        let inspection = inspect_pdf_file(input, options)?;
        let (split_doc, ocr_result, text_layer) = if ocr_backend.is_some() {
            let (split_doc, report, ocr_result) =
                split_and_extract_ocr(input, options, ocr_options, ocr_backend, ocr_measurement)?;
            let text_layer = page_text_presence(&split_doc, &report.output_layout).ok();
            (Some(split_doc), ocr_result, text_layer)
        } else {
            // Presence display splits in-memory; never fails the inspection.
            let text_layer = best_effort_text_layer(input, options);
            (None, None, text_layer)
        };
        let metadata = match (ai_request, ocr_result.as_ref()) {
            (Some(AiRequest::Suggest(provider)), _) => {
                let pages = match (ocr_result.as_ref(), split_doc.as_ref()) {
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
        print_inspection(
            &inspection,
            ocr_result.as_ref(),
            metadata.as_ref(),
            cli.format,
            cli.quiet,
            text_layer.as_deref(),
        );
        return Ok(());
    }

    let (mut doc, report, ocr_result) =
        split_and_extract_ocr(input, options, ocr_options, ocr_backend, ocr_measurement)?;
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
    embed_and_save(
        input,
        &output_path,
        &mut doc,
        &report,
        ocr_result.as_ref(),
        metadata.as_ref(),
        cli.force_ocr,
    )?;

    match cli.format {
        OutputFormat::Json => {
            let mut summary = split_summary_json(input, &output_path, &report);
            if let Some(ref ocr) = ocr_result {
                summary["ocr"] = ocr.to_json();
            }
            if let Some(ref meta) = metadata {
                summary["metadata"] = meta.to_json();
            }
            println!("{summary}");
        }
        OutputFormat::Text => {
            if !cli.quiet {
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
    let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
    let context = sample_context(&refs);
    let heuristic_refine = !cli.no_ai_heuristic;
    match provider {
        AiProvider::OpenAiCompat => {
            let config = OpenAiCompatConfig::resolve(
                cli.ai_base_url.clone(),
                cli.ai_model.clone(),
                &cli.ai_api_key_env,
                cli.ai_timeout_secs,
                cli.ai_comm_log.clone(),
            )?;
            let advisor =
                OpenAiCompatAdvisor::new(config, Some(file_name_of(input)), stderr_reporter());
            let suggestion = advisor.suggest(&context)?;
            Ok(if heuristic_refine {
                refine_with_heuristic(suggestion, &context)
            } else {
                suggestion
            })
        }
        other => Ok(suggest_for_provider_with_options(
            other,
            &context,
            heuristic_refine,
        )?),
    }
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
            let pages: Vec<String> = match ocr_result {
                Some(ocr) => ocr.pages.iter().map(|p| p.full_text()).collect(),
                None => extract_document_text(split_doc),
            };
            let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
            ensure_writable_output(input, base_output, cli.force)?;
            Ok((Some(suggestion), base_output.to_path_buf()))
        }
        Some(AiRequest::SuggestAndRename(provider)) => {
            let pages: Vec<String> = match ocr_result {
                Some(ocr) => ocr.pages.iter().map(|p| p.full_text()).collect(),
                None => extract_document_text(split_doc),
            };
            let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
            let renamed = resolve_renamed_output(
                input,
                base_output,
                &suggestion.suggested_filename,
                used_names,
                cli.force,
            )?;
            Ok((Some(suggestion), renamed))
        }
    }
}

/// Best-effort dry-run outcome for one batch input: inspection, OCR result,
/// metadata suggestion, and embedded-text presence (never fails the inspection).
type BatchDryRunOutcome = (
    pdfukei::preview::PdfInspection,
    Option<OcrDocumentResult>,
    Option<MetadataSuggestion>,
    Option<Vec<TextLayerPage>>,
);

fn run_batch(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    mut ocr_backend: OcrBackendSlot<'_>,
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
            let dry_outcome: anyhow::Result<BatchDryRunOutcome> = (|| {
                let inspection = inspect_pdf_file(input, options)?;
                let (split_doc, ocr_res, text_layer) = if ocr_backend.is_some() {
                    let (split_doc, report, ocr_res) = split_and_extract_ocr(
                        input,
                        options,
                        ocr_options,
                        ocr_backend.as_deref_mut(),
                        ocr_measurement,
                    )?;
                    let text_layer = page_text_presence(&split_doc, &report.output_layout).ok();
                    (Some(split_doc), ocr_res, text_layer)
                } else {
                    // Presence display splits in-memory; never fails the inspection.
                    let text_layer = best_effort_text_layer(input, options);
                    (None, None, text_layer)
                };
                let metadata = match (ai_request, ocr_res.as_ref()) {
                    (Some(AiRequest::Suggest(provider)), _) => {
                        let pages = match (ocr_res.as_ref(), split_doc.as_ref()) {
                            (Some(ocr), _) => {
                                ocr.pages.iter().map(|p| p.full_text()).collect::<Vec<_>>()
                            }
                            (None, Some(doc)) => extract_document_text(doc),
                            (None, None) => embedded_text_of_input(input)?,
                        };
                        Some(resolve_suggestion(cli, provider.into(), input, &pages)?)
                    }
                    _ => None,
                };
                Ok((inspection, ocr_res, metadata, text_layer))
            })();

            match dry_outcome {
                Ok((inspection, ocr_res, metadata, text_layer)) => {
                    succeeded += 1;
                    if cli.format == OutputFormat::Text && !cli.quiet {
                        println!("== {}: inspect ok ==", input.display());
                        println!("Direction: {}", inspection.direction_reason);
                        for det in &inspection.pages {
                            println!("{}", det.log_line);
                        }
                        if let Some(ref ocr) = ocr_res {
                            print_ocr_text_summary(ocr);
                        }
                        if let Some(ref pages) = text_layer {
                            print_text_layer_summary(pages);
                        }
                        if let Some(ref meta) = metadata {
                            print_metadata_summary(meta);
                        }
                        if matches!(ai_request, Some(AiRequest::SuggestAndRename(_))) {
                            eprintln!(
                                "note: --apply-rename applies to real runs only (ignored with --dry-run)"
                            );
                        }
                    }
                    let mut insp_json = pdfukei::preview::inspection_to_json(&inspection);
                    if let Some(ref ocr) = ocr_res {
                        insp_json["ocr"] = ocr.to_json();
                    }
                    if let Some(ref meta) = metadata {
                        insp_json["metadata"] = meta.to_json();
                    }
                    if let Some(ref pages) = text_layer {
                        insp_json["text_layer"] = text_layer_json(pages);
                    }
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

        let outcome: anyhow::Result<(
            SplitReport,
            Option<OcrDocumentResult>,
            Option<MetadataSuggestion>,
            std::path::PathBuf,
        )> = (|| {
            let base_output = resolve_batch_output_path(input, cli.output_dir.as_deref());
            let (mut doc, report, ocr_res) = split_and_extract_ocr(
                input,
                options,
                ocr_options,
                ocr_backend.as_deref_mut(),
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
            embed_and_save(
                input,
                &output_path,
                &mut doc,
                &report,
                ocr_res.as_ref(),
                metadata.as_ref(),
                cli.force_ocr,
            )?;
            Ok((report, ocr_res, metadata, output_path))
        })();
        match outcome {
            Ok((report, ocr_res, metadata, output_path)) => {
                succeeded += 1;
                if cli.format == OutputFormat::Text && !cli.quiet {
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
                }
                let mut entry = split_summary_json(input, &output_path, &report);
                if let Some(ref ocr) = ocr_res {
                    entry["ocr"] = ocr.to_json();
                }
                if let Some(ref meta) = metadata {
                    entry["metadata"] = meta.to_json();
                }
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

/// Split `input` and optionally run OCR extraction (no embedding, no saving).
fn split_and_extract_ocr(
    input: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: OcrBackendSlot<'_>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<(lopdf::Document, SplitReport, Option<OcrDocumentResult>)> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    let (mut doc, report) = split_pdf_bytes(raw_bytes, options)?;
    let ocr_result = if let Some(backend) = ocr_backend {
        let started = std::time::Instant::now();
        let result =
            extract_ocr_on_split_document(&mut doc, &report.output_layout, ocr_options, backend)?;
        OcrMeasurement::accumulate(ocr_measurement, &result, started.elapsed());
        Some(result)
    } else {
        None
    };
    Ok((doc, report, ocr_result))
}

/// Embed the OCR text layer and AI metadata (when present), then atomically
/// save the document.
fn embed_and_save(
    input: &Path,
    output_path: &Path,
    doc: &mut lopdf::Document,
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    force_ocr: bool,
) -> Result<()> {
    if let Some(ocr) = ocr_result {
        embed_transparent_text_layer(
            doc,
            &report.output_layout,
            &ocr.pages,
            TextEmbedMode::from(force_ocr),
        )
        .map_err(|e| pdfukei::PdfukeiError::TransparentText(format!("{e:#}")))?;
    }
    if let Some(meta) = metadata {
        embed_ai_metadata(doc, meta);
    }
    save_split_document(input, output_path, doc)?;
    Ok(())
}

/// Machine-readable embedded-text presence object for dry-run JSON output.
fn text_layer_json(pages: &[TextLayerPage]) -> serde_json::Value {
    serde_json::json!({
        "pages_with_text": pages.iter().filter(|p| p.has_text_layer).count(),
        "total_output_pages": pages.len(),
        "pages": pages.iter().filter(|p| p.has_text_layer).map(|p| serde_json::json!({
            "output_page_number": p.output_page_number,
            "source_input_page": p.source_input_page,
            "has_text_layer": p.has_text_layer,
        })).collect::<Vec<_>>(),
    })
}

/// Best-effort embedded-text presence for dry-run display: splits in-memory
/// and never fails the inspection (`None` means "not computed").
fn best_effort_text_layer(input: &Path, options: &SplitOptions) -> Option<Vec<TextLayerPage>> {
    let raw = std::fs::read(input)
        .map_err(|source| pdfukei::PdfukeiError::Io {
            path: input.to_path_buf(),
            source,
        })
        .ok()?;
    let (doc, report) = split_pdf_bytes(raw, options).ok()?;
    page_text_presence(&doc, &report.output_layout).ok()
}

fn print_inspection(
    inspection: &pdfukei::preview::PdfInspection,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    format: OutputFormat,
    quiet: bool,
    text_layer: Option<&[TextLayerPage]>,
) {
    match format {
        OutputFormat::Json => {
            let mut v = pdfukei::preview::inspection_to_json(inspection);
            if let Some(ocr) = ocr_result {
                v["ocr"] = ocr.to_json();
            }
            if let Some(meta) = metadata {
                v["metadata"] = meta.to_json();
            }
            if let Some(pages) = text_layer {
                v["text_layer"] = text_layer_json(pages);
            }
            println!("{v}");
        }
        OutputFormat::Text => {
            if !quiet {
                println!("Direction: {}", inspection.direction_reason);
                for det in &inspection.pages {
                    println!("{}", det.log_line);
                }
                if let Some(ocr) = ocr_result {
                    print_ocr_text_summary(ocr);
                }
                if let Some(pages) = text_layer {
                    print_text_layer_summary(pages);
                }
                if let Some(meta) = metadata {
                    print_metadata_summary(meta);
                }
                println!(
                    "Would process: {} input page(s) -> {} output page(s) ({} spread(s) split, order={})",
                    inspection.input_pages,
                    inspection.output_pages,
                    inspection.split_count,
                    if inspection.effective_rtl {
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
