//! Command-line argument definitions and validation for the `pdfukei` binary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clap::{Parser, ValueEnum};

use crate::detector::{DirectionMode, PageOverride};
use crate::splitter::SplitOptions;
use crate::{PdfukeiError, Result};

/// CLI reading direction option (`auto` detects vertical vs horizontal layout automatically).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliDirection {
    /// Auto-detect vertical (RTL) vs horizontal (LTR) writing direction
    #[default]
    Auto,
    /// Left-to-right (horizontal text: left page -> right page)
    Ltr,
    /// Right-to-left (vertical Japanese text / manga: right page -> left page)
    Rtl,
}

impl From<CliDirection> for DirectionMode {
    fn from(value: CliDirection) -> Self {
        match value {
            CliDirection::Auto => Self::Auto,
            CliDirection::Ltr => Self::Ltr,
            CliDirection::Rtl => Self::Rtl,
        }
    }
}

/// Machine-readable output format for inspection reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum OutputFormat {
    /// Human-readable per-page logs (default, backward compatible).
    #[default]
    Text,
    /// Single JSON document for agents and scripts.
    Json,
}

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

    /// Right-to-left page order (shorthand for --direction rtl)
    #[arg(long)]
    pub rtl: bool,

    /// Page reading order: auto (detect vertical/horizontal), ltr, or rtl
    #[arg(long, value_enum, default_value_t = CliDirection::Auto)]
    pub direction: CliDirection,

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

    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads
    #[arg(long)]
    pub drop_blank: bool,

    /// Comma-separated 1-based page numbers to force-keep as single pages (e.g. 1,9)
    #[arg(long, value_delimiter = ',')]
    pub keep_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to force-split into two pages (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub split_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the left half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub left_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the right half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub right_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to force-drop from the output PDF (e.g. 1,10)
    #[arg(long, value_delimiter = ',')]
    pub drop_pages: Vec<usize>,

    /// Allow overwriting an existing output file (refused by default)
    #[arg(long)]
    pub force: bool,

    /// Suppress per-page detection logs
    #[arg(short, long)]
    pub quiet: bool,

    /// Inspect and report page decisions without writing any output file
    /// (dry run for agents and humans; safe to run before splitting)
    #[arg(long)]
    pub dry_run: bool,

    /// Inspection report format for `--dry-run` (`text` or `json`;
    /// `json` is always printed even with `--quiet`)
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

impl Cli {
    /// Resolve the output PDF path (`<stem>_single.pdf` in the input's parent directory if omitted).
    pub fn resolved_output_path(&self) -> PathBuf {
        if let Some(ref out) = self.output {
            return out.clone();
        }
        default_output_path(&self.input)
    }

    /// Resolve the output path and enforce the overwrite guard.
    ///
    /// - Input and output resolving to the same absolute path is always
    ///   refused (even with `--force`): it would destroy the source document.
    /// - An existing output file is refused unless `--force` is given.
    pub fn resolve_output_path_for_write(&self) -> Result<PathBuf> {
        let output = self.resolved_output_path();
        let absolute_input =
            std::path::absolute(&self.input).map_err(|source| PdfukeiError::Io {
                path: self.input.clone(),
                source,
            })?;
        let absolute_output = std::path::absolute(&output).map_err(|source| PdfukeiError::Io {
            path: output.clone(),
            source,
        })?;
        if absolute_input == absolute_output {
            return Err(PdfukeiError::OutputSameAsInput { path: output });
        }
        if !self.force && output.exists() {
            return Err(PdfukeiError::OutputExists { path: output });
        }
        Ok(output)
    }

    /// Resolve effective direction mode (`--rtl` overrides `--direction`).
    pub fn resolved_direction_mode(&self) -> DirectionMode {
        if self.rtl {
            DirectionMode::Rtl
        } else {
            self.direction.into()
        }
    }

    /// Build the per-page override map from `--keep-pages`, `--split-pages`, and `--drop-pages`.
    pub fn page_overrides(&self) -> Result<BTreeMap<usize, PageOverride>> {
        let mut map = BTreeMap::new();
        let groups: [(&str, &[usize], PageOverride); 5] = [
            ("--keep-pages", &self.keep_pages, PageOverride::ForceKeep),
            ("--split-pages", &self.split_pages, PageOverride::ForceSplit),
            (
                "--left-pages",
                &self.left_pages,
                PageOverride::ForceLeftOnly,
            ),
            (
                "--right-pages",
                &self.right_pages,
                PageOverride::ForceRightOnly,
            ),
            ("--drop-pages", &self.drop_pages, PageOverride::ForceDrop),
        ];
        for (flag, pages, action) in groups {
            for &p in pages {
                if p == 0 {
                    return Err(PdfukeiError::ZeroPageNumber { flag });
                }
                if let Some(prev) = map.insert(p, action)
                    && prev != action
                {
                    return Err(PdfukeiError::ConflictingPageOverride(p));
                }
            }
        }
        Ok(map)
    }

    /// Build and validate core [`SplitOptions`] from parsed CLI arguments.
    pub fn to_split_options(&self) -> Result<SplitOptions> {
        let options = SplitOptions {
            rtl: self.rtl,
            direction_mode: self.resolved_direction_mode(),
            ratio: self.ratio,
            overlap: self.overlap,
            no_visual: self.no_visual,
            gutter_threshold: self.gutter_threshold,
            drop_blank_pages: self.drop_blank,
            page_overrides: self.page_overrides()?,
        };
        options.validate()?;
        Ok(options)
    }

    /// Validate CLI numeric arguments and page override flags.
    pub fn validate(&self) -> Result<()> {
        let _ = self.to_split_options()?;
        Ok(())
    }
}

/// Build the default output path `<input_stem>_single.pdf` alongside `input`.
///
/// ```
/// use std::path::{Path, PathBuf};
/// use pdfukei::cli::default_output_path;
///
/// assert_eq!(
///     default_output_path(Path::new("/tmp/book.pdf")),
///     PathBuf::from("/tmp/book_single.pdf")
/// );
/// assert_eq!(
///     default_output_path(Path::new("scan.pdf")),
///     PathBuf::from("scan_single.pdf")
/// );
/// ```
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
        assert!(matches!(
            cli.validate(),
            Err(PdfukeiError::InvalidOverlap(_))
        ));

        cli.overlap = -0.01;
        assert!(matches!(
            cli.validate(),
            Err(PdfukeiError::InvalidOverlap(_))
        ));

        cli.overlap = 0.02;
        cli.ratio = 0.0;
        assert!(matches!(cli.validate(), Err(PdfukeiError::InvalidRatio(_))));

        cli.ratio = 1.2;
        cli.gutter_threshold = -1.0;
        assert!(matches!(
            cli.validate(),
            Err(PdfukeiError::InvalidGutterThreshold(_))
        ));
    }

    #[test]
    fn cli_parses_direction_and_page_overrides() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--direction",
            "rtl",
            "--keep-pages",
            "1,9",
            "--split-pages",
            "3",
            "exam.pdf",
        ]);
        assert!(cli.validate().is_ok());
        assert_eq!(cli.resolved_direction_mode(), DirectionMode::Rtl);
        let overrides = cli.page_overrides().expect("valid overrides should parse");
        assert_eq!(overrides.get(&1), Some(&PageOverride::ForceKeep));
        assert_eq!(overrides.get(&9), Some(&PageOverride::ForceKeep));
        assert_eq!(overrides.get(&3), Some(&PageOverride::ForceSplit));

        let conflicting = Cli::parse_from([
            "pdfukei",
            "--keep-pages",
            "2",
            "--split-pages",
            "2",
            "a.pdf",
        ]);
        assert!(matches!(
            conflicting.validate(),
            Err(PdfukeiError::ConflictingPageOverride(2))
        ));

        let zero_page = Cli::parse_from(["pdfukei", "--drop-pages", "0", "a.pdf"]);
        assert!(matches!(
            zero_page.validate(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--drop-pages"
            })
        ));
    }

    #[test]
    fn cli_left_right_pages_map_and_conflict() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--left-pages",
            "2",
            "--right-pages",
            "3",
            "exam.pdf",
        ]);
        assert!(cli.validate().is_ok());
        let overrides = cli.page_overrides().expect("valid overrides should parse");
        assert_eq!(overrides.get(&2), Some(&PageOverride::ForceLeftOnly));
        assert_eq!(overrides.get(&3), Some(&PageOverride::ForceRightOnly));

        let conflicting =
            Cli::parse_from(["pdfukei", "--keep-pages", "2", "--left-pages", "2", "a.pdf"]);
        assert!(matches!(
            conflicting.validate(),
            Err(PdfukeiError::ConflictingPageOverride(2))
        ));

        let zero = Cli::parse_from(["pdfukei", "--right-pages", "0", "a.pdf"]);
        assert!(matches!(
            zero.validate(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--right-pages"
            })
        ));
    }

    #[test]
    fn cli_overwrite_guard_rejects_same_path_and_existing_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("in.pdf");
        std::fs::write(&input, b"dummy").expect("write input");

        // Same input and output path is always refused, even with --force.
        for force in [false, true] {
            let cli = Cli {
                force,
                ..Cli::parse_from(["pdfukei", input.to_str().unwrap()])
            };
            // Default output differs, so override explicitly via -o.
            let cli = Cli {
                output: Some(input.clone()),
                ..cli
            };
            assert!(matches!(
                cli.resolve_output_path_for_write(),
                Err(PdfukeiError::OutputSameAsInput { .. })
            ));
        }

        // Existing output without --force is refused; with --force it passes.
        let output = dir.path().join("out.pdf");
        std::fs::write(&output, b"existing").expect("write output");
        let cli = Cli::parse_from([
            "pdfukei",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(matches!(
            cli.resolve_output_path_for_write(),
            Err(PdfukeiError::OutputExists { .. })
        ));
        let forced = Cli::parse_from([
            "pdfukei",
            "--force",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(forced.resolve_output_path_for_write().is_ok());

        // Missing output passes without --force.
        let fresh = Cli::parse_from([
            "pdfukei",
            "-o",
            dir.path().join("fresh.pdf").to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(fresh.resolve_output_path_for_write().is_ok());
    }

    #[test]
    fn cli_dry_run_and_format_flags_parse() {
        let default_cli = Cli::parse_from(["pdfukei", "in.pdf"]);
        assert!(!default_cli.dry_run);
        assert_eq!(default_cli.format, OutputFormat::Text);

        let json_cli = Cli::parse_from(["pdfukei", "--dry-run", "--format", "json", "in.pdf"]);
        assert!(json_cli.dry_run);
        assert_eq!(json_cli.format, OutputFormat::Json);
        assert!(json_cli.validate().is_ok());

        let bad_format = Cli::try_parse_from(["pdfukei", "--format", "yaml", "in.pdf"]);
        assert!(bad_format.is_err());
    }
}
