use anyhow::Result;
use clap::Parser;

use pdfukei::cli::Cli;
use pdfukei::splitter::split_pdf_file;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let options = cli.to_split_options()?;
    let output_path = cli.resolved_output_path();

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
