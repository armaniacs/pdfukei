use std::path::Path;

use anyhow::Result;
use clap::Parser;

use pdfukei::cli::OutputFormat;
use pdfukei::cli::{Cli, ensure_writable_output, file_name_of, resolve_batch_output_path};
use pdfukei::ocr::{
    OcrDocumentResult, OcrOptions, PureOnnxOcrBackend, extract_ocr_on_split_document,
};
use pdfukei::pdf_text::embed_transparent_text_layer;
use pdfukei::preview::inspect_pdf_file;
use pdfukei::splitter::{SplitOptions, SplitReport, save_split_document, split_pdf_bytes};

fn main() -> Result<()> {
    let cli = Cli::parse();
    let options = cli.to_split_options()?;
    let ocr_options = cli.to_ocr_options()?;

    if cli.inputs.len() > 1 && cli.output.is_some() {
        return Err(pdfukei::PdfukeiError::MultipleInputsWithSingleOutput.into());
    }

    let mut ocr_backend = if cli.ocr {
        Some(PureOnnxOcrBackend::from_options(&ocr_options)?)
    } else {
        None
    };

    if cli.inputs.len() == 1 {
        return run_single(&cli, &options, &ocr_options, ocr_backend.as_mut());
    }

    run_batch(&cli, &options, &ocr_options, ocr_backend.as_mut())
}

fn run_single(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: Option<&mut PureOnnxOcrBackend>,
) -> Result<()> {
    let input = cli.single_input()?;

    if cli.dry_run {
        let inspection = inspect_pdf_file(input, options)?;
        let ocr_result = if let Some(backend) = ocr_backend {
            let raw_bytes = std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
                path: input.to_path_buf(),
                source,
            })?;
            let (mut split_doc, report) = split_pdf_bytes(raw_bytes, options)?;
            Some(extract_ocr_on_split_document(
                &mut split_doc,
                &report.output_layout,
                ocr_options,
                backend,
            )?)
        } else {
            None
        };
        print_inspection(&inspection, ocr_result.as_ref(), cli.format, cli.quiet);
        return Ok(());
    }

    let output_path = cli.resolve_output_path_for_write()?;
    let (report, ocr_result) = execute_split_and_optional_ocr(
        input,
        &output_path,
        options,
        ocr_options,
        ocr_backend,
        cli.force_ocr,
    )?;

    match cli.format {
        OutputFormat::Json => {
            let mut summary = split_summary_json(input, &output_path, &report);
            if let Some(ref ocr) = ocr_result {
                summary["ocr"] = ocr.to_json();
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

fn run_batch(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    mut ocr_backend: Option<&mut PureOnnxOcrBackend>,
) -> Result<()> {
    if let Some(dup) = cli.find_duplicate_input() {
        return Err(pdfukei::PdfukeiError::DuplicateInput { path: dup }.into());
    }
    let total_files = cli.inputs.len();
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut results = Vec::with_capacity(total_files);

    for input in &cli.inputs {
        let output = resolve_batch_output_path(input, cli.output_dir.as_deref());
        if cli.dry_run {
            let dry_outcome: anyhow::Result<(
                pdfukei::preview::PdfInspection,
                Option<OcrDocumentResult>,
            )> = (|| {
                let inspection = inspect_pdf_file(input, options)?;
                let ocr_res = if let Some(backend) = ocr_backend.as_deref_mut() {
                    let raw_bytes =
                        std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
                            path: input.to_path_buf(),
                            source,
                        })?;
                    let (mut split_doc, report) = split_pdf_bytes(raw_bytes, options)?;
                    Some(extract_ocr_on_split_document(
                        &mut split_doc,
                        &report.output_layout,
                        ocr_options,
                        backend,
                    )?)
                } else {
                    None
                };
                Ok((inspection, ocr_res))
            })();

            match dry_outcome {
                Ok((inspection, ocr_res)) => {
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
                    }
                    let mut insp_json = pdfukei::preview::inspection_to_json(&inspection);
                    if let Some(ref ocr) = ocr_res {
                        insp_json["ocr"] = ocr.to_json();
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

        let outcome: anyhow::Result<(SplitReport, Option<OcrDocumentResult>)> = (|| {
            ensure_writable_output(input, &output, cli.force)?;
            execute_split_and_optional_ocr(
                input,
                &output,
                options,
                ocr_options,
                ocr_backend.as_deref_mut(),
                cli.force_ocr,
            )
        })();
        match outcome {
            Ok((report, ocr_res)) => {
                succeeded += 1;
                if cli.format == OutputFormat::Text && !cli.quiet {
                    println!(
                        "Done: {} ({}p -> {}p, {} split) -> {}",
                        input.display(),
                        report.input_pages,
                        report.output_pages,
                        report.split_count,
                        output.display()
                    );
                    if let Some(ref ocr) = ocr_res {
                        print_ocr_text_summary(ocr);
                    }
                }
                let mut entry = split_summary_json(input, &output, &report);
                if let Some(ref ocr) = ocr_res {
                    entry["ocr"] = ocr.to_json();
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

fn execute_split_and_optional_ocr(
    input: &Path,
    output_path: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: Option<&mut PureOnnxOcrBackend>,
    force_ocr: bool,
) -> Result<(SplitReport, Option<OcrDocumentResult>)> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    let (mut doc, report) = split_pdf_bytes(raw_bytes, options)?;
    let ocr_result = if let Some(backend) = ocr_backend {
        Some(extract_ocr_on_split_document(
            &mut doc,
            &report.output_layout,
            ocr_options,
            backend,
        )?)
    } else {
        None
    };
    if let Some(ref ocr) = ocr_result {
        embed_transparent_text_layer(&mut doc, &report.output_layout, &ocr.pages, force_ocr)
            .map_err(|e| pdfukei::PdfukeiError::TransparentText(format!("{e:#}")))?;
    }

    save_split_document(input, output_path, &mut doc)?;
    Ok((report, ocr_result))
}

fn print_inspection(
    inspection: &pdfukei::preview::PdfInspection,
    ocr_result: Option<&OcrDocumentResult>,
    format: OutputFormat,
    quiet: bool,
) {
    match format {
        OutputFormat::Json => {
            let mut v = pdfukei::preview::inspection_to_json(inspection);
            if let Some(ocr) = ocr_result {
                v["ocr"] = ocr.to_json();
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

fn print_ocr_text_summary(ocr: &OcrDocumentResult) {
    println!(
        "OCR: model={} (source={}, min_score={:.2}, total_lines={})",
        ocr.model.as_code(),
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
