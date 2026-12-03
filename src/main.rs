use anyhow::Result;
use clap::Parser;

use pdfukei::cli::Cli;
use pdfukei::splitter::{SplitOptions, split_pdf_file};

fn main() -> Result<()> {
    let cli = Cli::parse();
    cli.validate()?;

    let output_path = cli.resolved_output_path();
    let options = SplitOptions {
        rtl: cli.rtl,
        ratio: cli.ratio,
        overlap: cli.overlap,
        no_visual: cli.no_visual,
        gutter_threshold: cli.gutter_threshold,
    };

    let report = split_pdf_file(&cli.input, &output_path, options)?;

    if !cli.quiet {
        for det in &report.detections {
            println!("{}", det.format_log());
        }
        println!(
            "Done: {} input page(s) -> {} output page(s) ({} spread(s) split) -> {}",
            report.input_pages,
            report.output_pages,
            report.split_count,
            output_path.display()
        );
    }

    Ok(())
}
