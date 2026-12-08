use anyhow::Result;
use clap::Parser;

use pdfukei::cli::{Cli, OutputFormat};
use pdfukei::preview::inspect_pdf_file;
use pdfukei::splitter::split_pdf_file;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let options = cli.to_split_options()?;

    if cli.dry_run {
        let inspection = inspect_pdf_file(&cli.input, &options)?;
        match cli.format {
            OutputFormat::Json => {
                println!("{}", pdfukei::preview::inspection_to_json(&inspection));
            }
            OutputFormat::Text => {
                if !cli.quiet {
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
        return Ok(());
    }

    let output_path = cli.resolve_output_path_for_write()?;

    let report = split_pdf_file(&cli.input, &output_path, &options)?;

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
