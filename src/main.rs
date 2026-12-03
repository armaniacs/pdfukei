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
        direction_mode: cli.resolved_direction_mode(),
        ratio: cli.ratio,
        overlap: cli.overlap,
        no_visual: cli.no_visual,
        gutter_threshold: cli.gutter_threshold,
        drop_blank_pages: cli.drop_blank,
        page_overrides: cli.page_overrides()?,
    };

    let report = split_pdf_file(&cli.input, &output_path, options)?;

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
