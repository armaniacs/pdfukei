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

/// Resolved split-option inputs shared by the CLI and the GUI before
/// validation and before each frontend's own extras (`no_split`,
/// `split_axis`, `vertical_order`, `clean`) are layered on.
///
/// Constructed by the CLI
/// ([`Cli::to_split_options`](crate::cli::Cli::to_split_options)) and the GUI
/// (`GuiSplitOptions::to_core`). Adding a field here is what the exhaustive
/// destructuring in [`build_split_options`] protects: a new `SplitSettings`
/// field is a compile error until it participates in the shared construction
/// rule. `SplitOptions` fields that are not in `SplitSettings` (`no_split`,
/// `split_axis`, `vertical_order`, `clean`) are layered on afterwards by each
/// frontend and are outside this compile-time guarantee.
pub struct SplitSettings {
    pub direction_mode: DirectionMode,
    pub ratio: f64,
    pub overlap: f64,
    pub no_visual: bool,
    pub gutter_threshold: f64,
    pub drop_blank_pages: bool,
    pub prune_dropped_pages: bool,
    pub redact_hidden: bool,
    pub page_overrides: BTreeMap<usize, PageOverride>,
}

/// Build validated core [`SplitOptions`] from resolved parameters.
///
/// Single construction rule shared by the CLI
/// ([`Cli::to_split_options`](crate::cli::Cli::to_split_options)) and the GUI
/// (`GuiSplitOptions::to_core`): `rtl` is derived from the resolved
/// [`DirectionMode`] (`Rtl` implies `rtl: true`), so both frontends produce
/// identical options from identical logical settings. The resolved direction
/// is unchanged relative to the previous CLI behavior (`--rtl` forces `Rtl`),
/// therefore existing outputs are byte-identical.
///
/// The exhaustive destructuring below protects only the [`SplitSettings`]
/// fields: a new option goes here first and the compile error finds every
/// call site. The remaining [`SplitOptions`] fields (`no_split`, `split_axis`,
/// `vertical_order`, `clean`) are not part of [`SplitSettings`] — each
/// frontend layers its own values on the returned options afterwards.
pub fn build_split_options(settings: SplitSettings) -> Result<SplitOptions> {
    // Exhaustive destructuring (no `..`): a newly added `SplitSettings` field
    // is a compile error here until it participates in the shared
    // construction rule, so a new split option cannot be silently dropped.
    let SplitSettings {
        direction_mode,
        ratio,
        overlap,
        no_visual,
        gutter_threshold,
        drop_blank_pages,
        prune_dropped_pages,
        redact_hidden,
        page_overrides,
    } = settings;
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
/// use pdfukei::output_policy::default_output_path;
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
///
/// The reservation made here is *provisional*: it exists from resolve time so
/// same-suggestion files in one batch can never claim the same name, and the
/// caller must bracket the document write in a [`RenamedReservation`] and
/// [`commit`](RenamedReservation::commit) it after the write succeeds. A
/// reservation whose file never gets written (any `Err`, or a panic unwinding
/// through the panic containment) is released on drop, so failed files cannot
/// leave ghost names that force needless `_2` suffixes onto later files.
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

/// A provisional rename reservation from [`resolve_renamed_output`] that is
/// released unless the caller confirms it after a successful write.
///
/// # Design: reserve at resolve time, release when the write never happens
///
/// `resolve_renamed_output` inserts the candidate into `used_names` the
/// moment it is resolved. Reserving early is what keeps two files with the
/// same suggestion in one batch from claiming the same name, and it needs no
/// coordination with the write path. The cost is that a file which reserves
/// and then never writes — any `Err` after the resolve, or a panic unwinding
/// through the panic containment — would otherwise leave a ghost reservation:
/// a name no output ever uses, forcing a needless `_2` suffix onto later
/// files with the same suggestion.
///
/// The write path therefore brackets the document write with this guard:
/// [`RenamedReservation::commit`] keeps the reservation after the write
/// succeeded, while dropping the guard without committing — including during
/// panic unwinding — removes exactly the reserved name (lowercase, matching
/// the insert normalization) and leaves every other reservation untouched.
///
/// Responsibility split: this module owns the reservation lifecycle (insert
/// at resolve time, release here); each frontend owns the write and brackets
/// it the same way — the CLI batch loop around `embed_and_save`, and the GUI
/// batch inside its save stage (`SingleFileContext::commit`). Both commit the
/// reservation after a successful save and release it on drop when the write
/// never happens (any `Err`, or a panic unwinding through the panic
/// containment).
pub struct RenamedReservation<'a> {
    reserved: Option<String>,
    used_names: &'a mut std::collections::HashSet<String>,
}

impl<'a> RenamedReservation<'a> {
    /// Track the reservation for `output_path` when it was a rename
    /// (`renamed`); non-renamed outputs never reserve a name.
    pub fn acquire(
        renamed: bool,
        output_path: &Path,
        used_names: &'a mut std::collections::HashSet<String>,
    ) -> Self {
        let reserved = if renamed {
            output_path
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
        } else {
            None
        };
        Self {
            reserved,
            used_names,
        }
    }

    /// Keep the reservation: the document was written under this name.
    pub fn commit(mut self) {
        self.reserved = None;
    }
}

impl Drop for RenamedReservation<'_> {
    fn drop(&mut self) {
        if let Some(name) = self.reserved.take() {
            self.used_names.remove(&name);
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
    fn build_split_options_derives_rtl_and_frontend_agnostic_defaults() {
        let options = build_split_options(SplitSettings {
            direction_mode: DirectionMode::Rtl,
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: true,
            prune_dropped_pages: true,
            redact_hidden: true,
            page_overrides: BTreeMap::new(),
        })
        .expect("valid options");
        // `rtl: true` is derived from the resolved direction mode.
        assert!(options.rtl);
        assert_eq!(options.direction_mode, DirectionMode::Rtl);
        assert_eq!(options.resolved_direction_mode(), DirectionMode::Rtl);
        // The non-shared fields stay at the construction defaults; the CLI and
        // the GUI layer their own `no_split` / `split_axis` / `vertical_order` /
        // `clean` on top.
        assert!(!options.no_split);
        assert_eq!(options.split_axis, SplitAxisMode::Auto);
        assert_eq!(options.vertical_order, VerticalOrder::TopToBottom);
        assert_eq!(options.clean, CleanOptions::default());
    }

    #[test]
    fn build_split_options_validates_through_the_shared_rule() {
        // Out-of-core overlap is rejected by the single shared validation.
        let invalid_overlap = build_split_options(SplitSettings {
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.5,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: BTreeMap::new(),
        });
        assert!(invalid_overlap.is_err());

        // A 0 page number is rejected the same way.
        let zero_page = build_split_options(SplitSettings {
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: [(0, PageOverride::ForceKeep)].into_iter().collect(),
        });
        assert!(zero_page.is_err());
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

    #[test]
    fn renamed_reservation_commit_keeps_name_for_later_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let base = dir.path().join("scan_single.pdf");
        let mut used = std::collections::HashSet::new();

        let first = resolve_renamed_output(&input, &base, "請求書", &mut used, false).unwrap();
        {
            let reservation = RenamedReservation::acquire(true, &first, &mut used);
            // The write succeeded: the reservation survives the guard.
            reservation.commit();
        }
        // The committed reservation keeps protecting the name: the same
        // suggestion still gets a numeric suffix (existing collision contract).
        let second = resolve_renamed_output(&input, &base, "請求書", &mut used, false).unwrap();
        assert_eq!(second.file_name().unwrap(), "請求書_2.pdf");
    }

    #[test]
    fn renamed_reservation_drop_releases_only_the_reserved_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let base = dir.path().join("scan_single.pdf");
        let mut used = std::collections::HashSet::new();

        let failed = resolve_renamed_output(&input, &base, "請求書", &mut used, false).unwrap();
        resolve_renamed_output(&input, &base, "見積", &mut used, false).unwrap();
        {
            // The write for `failed` never happens: dropping without commit
            // releases exactly its name and keeps every other reservation.
            let _reservation = RenamedReservation::acquire(true, &failed, &mut used);
        }
        assert!(
            !used.contains("請求書.pdf"),
            "the failed name must be freed"
        );
        assert!(used.contains("見積.pdf"), "other reservations must survive");
        // The freed name is reusable without a suffix.
        let retry = resolve_renamed_output(&input, &base, "請求書", &mut used, false).unwrap();
        assert_eq!(retry.file_name().unwrap(), "請求書.pdf");
    }

    #[test]
    fn renamed_reservation_releases_during_panic_unwind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let base = dir.path().join("scan_single.pdf");
        let mut used = std::collections::HashSet::new();

        let first = resolve_renamed_output(&input, &base, "請求書", &mut used, false).unwrap();
        let caught = crate::panic_guard::catch_panic(|| {
            let _reservation = RenamedReservation::acquire(true, &first, &mut used);
            panic!("boom: write panicked");
        });
        assert!(caught.is_err(), "the panic must propagate as an error");
        assert!(
            !used.contains("請求書.pdf"),
            "a panic unwinding past the write must release the reservation"
        );
    }
}
