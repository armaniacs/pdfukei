//! Shared output-path naming and overwrite-guard policy for the CLI and GUI.
//!
//! Frontend-neutral by design: this module owns how output PDFs are named
//! (`<stem>_single.pdf`, optional output directory), how user-facing file
//! names are derived, how duplicate batch inputs are detected, and when an
//! output may be written (same-file refusal, existing-output refusal unless
//! forced, `--apply-rename` suffixing). The CLI and the GUI both call these
//! functions so their contracts cannot drift; each presentation layer keeps
//! its own process I/O.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::clean::CleanOptions;
use crate::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use crate::splitter::SplitOptions;
use crate::{PdfukeiError, Result};

/// Build validated core [`SplitOptions`] from resolved parameters.
///
/// Single construction rule shared by the CLI
/// ([`Cli::to_split_options`](crate::cli::Cli::to_split_options)) and the GUI
/// (`GuiSplitOptions::to_core`): `rtl` is derived from the resolved
/// [`DirectionMode`] (`Rtl` implies `rtl: true`), so both frontends produce
/// identical options from identical logical settings. The resolved direction
/// is unchanged relative to the previous CLI behavior (`--rtl` forces `Rtl`),
/// therefore existing outputs are byte-identical.
#[allow(clippy::too_many_arguments)]
pub fn build_split_options(
    direction_mode: DirectionMode,
    ratio: f64,
    overlap: f64,
    no_visual: bool,
    gutter_threshold: f64,
    drop_blank_pages: bool,
    prune_dropped_pages: bool,
    redact_hidden: bool,
    page_overrides: BTreeMap<usize, PageOverride>,
) -> Result<SplitOptions> {
    let options = SplitOptions {
        rtl: direction_mode == DirectionMode::Rtl,
        direction_mode,
        ratio,
        overlap,
        no_visual,
        no_split: false,
        gutter_threshold,
        drop_blank_pages,
        prune_dropped_pages,
        redact_hidden,
        page_overrides,
        split_axis: SplitAxisMode::Auto,
        vertical_order: VerticalOrder::TopToBottom,
        clean: CleanOptions::default(),
    };
    options.validate()?;
    Ok(options)
}

/// File name portion of a path for user-facing messages (`"unknown.pdf"` fallback).
pub fn file_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown.pdf")
        .to_string()
}

/// Derive `<input_stem>_single.pdf` (`"output_single.pdf"` fallback).
fn default_output_file_name(input: &Path) -> String {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    format!("{stem}_single.pdf")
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
    let file_name = default_output_file_name(input);
    match input.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

/// Resolve one batch output path: `<stem>_single.pdf` inside `output_dir`
/// when set, otherwise the input's own default output path.
pub fn resolve_batch_output_path(input: &Path, output_dir: Option<&Path>) -> PathBuf {
    match output_dir {
        Some(dir) => dir.join(default_output_file_name(input)),
        None => default_output_path(input),
    }
}

/// Find the first path whose resolved identity repeats an earlier entry.
///
/// Shared by the CLI batch and the GUI batch so both reject the same
/// (including symlink-resolved) duplicate inputs.
pub fn find_duplicate_input(inputs: &[PathBuf]) -> Option<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    for input in inputs {
        if !seen.insert(resolved_identity(input)) {
            return Some(input.clone());
        }
    }
    None
}

/// Resolve the file identity used for same-file and duplicate detection.
///
/// `canonicalize` (symlink-aware) when the path exists, otherwise the
/// lexical `absolute` path. Both sides of every comparison in this module
/// go through this function, so mixed existing/missing paths stay comparable.
/// Pure check: reads nothing except resolving the path itself.
fn resolved_identity(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// Enforce the overwrite guard for a single input/output pair.
///
/// Same-identity pairs (symlink-aware, see `resolved_identity`) are always
/// refused; existing outputs require `force`. Pure check: writes nothing.
pub fn ensure_writable_output(input: &Path, output: &Path, force: bool) -> Result<()> {
    if resolved_identity(input) == resolved_identity(output) {
        return Err(PdfukeiError::OutputSameAsInput {
            path: output.to_path_buf(),
        });
    }
    if !force && output.exists() {
        return Err(PdfukeiError::OutputExists {
            path: output.to_path_buf(),
        });
    }
    Ok(())
}

/// Resolve the output path for `--apply-rename`: the directory of
/// `base_output` with file name `<suggested>.pdf`, suffixed (`_2`, `_3`, …)
/// while the name is taken by this batch or by an existing file.
///
/// `used_names` tracks lowercase file names already assigned in this batch so
/// two similar documents never claim the same name. A candidate resolving to
/// the input itself is refused outright (never suffixed): renaming onto the
/// source would destroy it.
pub fn resolve_renamed_output(
    input: &Path,
    base_output: &Path,
    suggested: &str,
    used_names: &mut std::collections::HashSet<String>,
    force: bool,
) -> Result<PathBuf> {
    let parent = base_output.parent().filter(|p| !p.as_os_str().is_empty());
    let mut counter = 1u32;
    loop {
        let stem = if counter == 1 {
            suggested.to_string()
        } else {
            format!("{suggested}_{counter}")
        };
        let file_name = format!("{stem}.pdf");
        let candidate = match parent {
            Some(dir) => dir.join(&file_name),
            None => PathBuf::from(&file_name),
        };
        if counter > 9999 {
            return Err(PdfukeiError::OutputExists { path: candidate });
        }
        match ensure_writable_output(input, &candidate, force) {
            Ok(()) => {
                if !used_names.insert(file_name.to_lowercase()) {
                    counter += 1;
                    continue;
                }
                return Ok(candidate);
            }
            Err(PdfukeiError::OutputExists { .. }) => {
                counter += 1;
            }
            Err(other) => return Err(other),
        }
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
    fn resolve_batch_output_path_uses_output_dir_when_set() {
        let input = Path::new("/tmp/books/vol01.pdf");
        assert_eq!(
            resolve_batch_output_path(input, None),
            PathBuf::from("/tmp/books/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, Some(Path::new("/tmp/out"))),
            PathBuf::from("/tmp/out/vol01_single.pdf")
        );
    }

    #[test]
    fn renamed_output_suffixes_collisions_and_guards_input() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let base = dir.path().join("scan_single.pdf");
        let mut used = std::collections::HashSet::new();

        let first =
            resolve_renamed_output(&input, &base, "請求書_2026-12-09", &mut used, false).unwrap();
        assert_eq!(first.file_name().unwrap(), "請求書_2026-12-09.pdf");
        // Same suggestion twice in one batch gets a numeric suffix.
        let second =
            resolve_renamed_output(&input, &base, "請求書_2026-12-09", &mut used, false).unwrap();
        assert_eq!(second.file_name().unwrap(), "請求書_2026-12-09_2.pdf");
        // An existing file on disk is suffixed unless --force overwrites it.
        std::fs::write(dir.path().join("見積.pdf"), b"existing").unwrap();
        let suffixed = resolve_renamed_output(&input, &base, "見積", &mut used, false).unwrap();
        assert_eq!(suffixed.file_name().unwrap(), "見積_2.pdf");
        let forced = resolve_renamed_output(&input, &base, "見積", &mut used, true).unwrap();
        assert_eq!(forced.file_name().unwrap(), "見積.pdf");
        // Renaming onto the input itself is refused, never suffixed.
        let same = resolve_renamed_output(&input, &input, "scan", &mut used, true);
        assert!(matches!(same, Err(PdfukeiError::OutputSameAsInput { .. })));
    }
}
