use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::Parser;

/// Split two-page spreads in scanned PDFs into single pages without quality loss.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "pdfukei",
    version,
    about = "Automatically detect and split two-page spreads in scanned PDFs without quality loss"
)]
pub struct Cli {
    /// Input PDF file path
    pub input: PathBuf,

    /// Output PDF file path (defaults to <input>_single.pdf)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Right-to-left page order (for vertical Japanese books / manga: right page -> left page)
    #[arg(long)]
    pub rtl: bool,

    /// Aspect ratio threshold (width / height) to treat a page as a spread candidate
    #[arg(long, default_value_t = 1.2)]
    pub ratio: f64,

    /// Center gutter overlap ratio (e.g. 0.02 keeps 2% of total width on both sides)
    #[arg(long, default_value_t = 0.0)]
    pub overlap: f64,

    /// Skip visual gutter detection and decide solely by aspect ratio
    #[arg(long)]
    pub no_visual: bool,

    /// Maximum vertical column luminance std-dev to classify the center band as a gutter
    #[arg(long, default_value_t = 18.0)]
    pub gutter_threshold: f64,

    /// Suppress per-page detection logs
    #[arg(short, long)]
    pub quiet: bool,
}

impl Cli {
    /// Resolve the output PDF path (`<stem>_single.pdf` in the input's parent directory if omitted).
    pub fn resolved_output_path(&self) -> PathBuf {
        if let Some(ref out) = self.output {
            return out.clone();
        }
        default_output_path(&self.input)
    }

    /// Validate CLI numeric arguments.
    pub fn validate(&self) -> Result<()> {
        if !self.ratio.is_finite() || self.ratio <= 0.0 {
            bail!(
                "--ratio must be a finite positive number (got {})",
                self.ratio
            );
        }
        if !self.overlap.is_finite() || !(0.0..0.5).contains(&self.overlap) {
            bail!(
                "--overlap must be in the range [0.0, 0.5) (got {})",
                self.overlap
            );
        }
        if !self.gutter_threshold.is_finite() || self.gutter_threshold < 0.0 {
            bail!(
                "--gutter-threshold must be a finite non-negative number (got {})",
                self.gutter_threshold
            );
        }
        Ok(())
    }
}

/// Build the default output path `<input_stem>_single.pdf` alongside `input`.
pub fn default_output_path(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let file_name = format!("{stem}_single.pdf");
    match input.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_output_path_preserves_directory() {
        let p = default_output_path(Path::new("/tmp/books/sample.pdf"));
        assert_eq!(p, PathBuf::from("/tmp/books/sample_single.pdf"));
    }

    #[test]
    fn default_output_path_handles_bare_filename() {
        let p = default_output_path(Path::new("scan.pdf"));
        assert_eq!(p, PathBuf::from("scan_single.pdf"));
    }

    #[test]
    fn cli_validation_rejects_invalid_values() {
        let mut cli = Cli::parse_from(["pdfukei", "in.pdf"]);
        assert!(cli.validate().is_ok());

        cli.overlap = 0.5;
        assert!(cli.validate().is_err());

        cli.overlap = -0.01;
        assert!(cli.validate().is_err());

        cli.overlap = 0.02;
        cli.ratio = 0.0;
        assert!(cli.validate().is_err());

        cli.ratio = 1.2;
        cli.gutter_threshold = -1.0;
        assert!(cli.validate().is_err());
    }
}
