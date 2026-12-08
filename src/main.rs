use anyhow::Result;
use clap::Parser;

use pdfukei::cli::OutputFormat;
use pdfukei::cli::{Cli, ensure_writable_output, file_name_of, resolve_batch_output_path};
use pdfukei::preview::inspect_pdf_file;
use pdfukei::splitter::split_pdf_file;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let options = cli.to_split_options()?;

    if cli.inputs.len() > 1 && cli.output.is_some() {
        return Err(pdfukei::PdfukeiError::MultipleInputsWithSingleOutput.into());
    }

    if cli.inputs.len() == 1 {
        return run_single(&cli, &options);
    }

    run_batch(&cli, &options)
}

fn run_single(cli: &Cli, options: &pdfukei::splitter::SplitOptions) -> Result<()> {
    let input = cli.single_input()?;

    if cli.dry_run {
        let inspection = inspect_pdf_file(input, options)?;
        print_inspection(&inspection, cli.format, cli.quiet);
        return Ok(());
    }

    let output_path = cli.resolve_output_path_for_write()?;
    let report = split_pdf_file(input, &output_path, options)?;

    if !cli.quiet {
        println!("Direction: {}", report.direction_reason);
        for det in &report.detections {
            println!("{}", det.format_log());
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
    Ok(())
}

fn run_batch(cli: &Cli, options: &pdfukei::splitter::SplitOptions) -> Result<()> {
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
            match inspect_pdf_file(input, options) {
                Ok(inspection) => {
                    succeeded += 1;
                    if cli.format == OutputFormat::Text && !cli.quiet {
                        println!("== {}: inspect ok ==", input.display());
                        println!("Direction: {}", inspection.direction_reason);
                        for det in &inspection.pages {
                            println!("{}", det.log_line);
                        }
                    }
                    results.push(serde_json::json!({
                        "input": input.to_string_lossy(),
                        "file_name": file_name_of(input),
                        "ok": true,
                        "error": serde_json::Value::Null,
                        "inspection": pdfukei::preview::inspection_to_json(&inspection),
                    }));
                }
                Err(err) => {
                    failed += 1;
                    results.push(batch_error_json(input, &format!("{err:#}")));
                }
            }
            continue;
        }

        let outcome: anyhow::Result<pdfukei::splitter::SplitReport> = (|| {
            ensure_writable_output(input, &output, cli.force)?;
            Ok(split_pdf_file(input, &output, options)?)
        })();
        match outcome {
            Ok(report) => {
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
                }
                results.push(split_summary_json(input, &output, &report));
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

fn print_inspection(
    inspection: &pdfukei::preview::PdfInspection,
    format: OutputFormat,
    quiet: bool,
) {
    match format {
        OutputFormat::Json => {
            println!("{}", pdfukei::preview::inspection_to_json(inspection));
        }
        OutputFormat::Text => {
            if !quiet {
                println!("Direction: {}", inspection.direction_reason);
                for det in &inspection.pages {
                    println!("{}", det.log_line);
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
