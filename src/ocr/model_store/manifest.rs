//! Local model directory validation, SHA-256 hashing, and manifest path safety checks.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use super::context::{ModelAsset, SharedResult, SharedStoreError};
use crate::{PdfukeiError, Result};

/// Common pre-check for an explicit or environment-specified model directory:
/// exists, is a directory, and passes the optional `SHA256SUMS` manifest.
pub(crate) fn ensure_explicit_dir_root_shared(root: &Path, label: &str) -> SharedResult<()> {
    if !root.exists() {
        return Err(SharedStoreError::new(format!(
            "{label} directory '{}' does not exist",
            root.display()
        )));
    }
    if !root.is_dir() {
        return Err(SharedStoreError::new(format!(
            "{label} path '{}' is not a directory",
            root.display()
        )));
    }
    verify_optional_sha256_manifest(root)
}

/// Verify every named file exists directly under `dir`, is a regular file and is non-empty.
///
/// `missing_context` is interpolated into `"Missing required {missing_context} model file ..."`
/// so each store keeps its existing stage/engine-specific error wording.
pub(crate) fn validate_nonempty_files<'a>(
    dir: &Path,
    file_names: impl IntoIterator<Item = &'a str>,
    missing_context: &str,
) -> SharedResult<()> {
    for file_name in file_names {
        let path = dir.join(file_name);
        let meta = std::fs::metadata(&path).map_err(|e| {
            SharedStoreError::new(format!(
                "Missing required {missing_context} model file '{}': {e}",
                path.display()
            ))
        })?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(SharedStoreError::new(format!(
                "Model file '{}' is empty or not a regular file",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Whether every pinned asset exists as a regular file directly under `dir`.
pub(crate) fn assets_present_in_dir(dir: &Path, assets: &[ModelAsset]) -> bool {
    assets.iter().all(|a| dir.join(a.file_name).is_file())
}

/// Whether every pinned asset under `root` hashes to its expected (optionally overridden) SHA-256.
pub(super) fn assets_verified_under(
    assets: &[ModelAsset],
    root: &Path,
    overrides: Option<&BTreeMap<String, String>>,
) -> bool {
    assets.iter().all(|asset| {
        compute_file_sha256_hex_shared(&asset.target_path(root))
            .is_ok_and(|actual| actual.eq_ignore_ascii_case(asset.expected_sha256(overrides)))
    })
}

/// If `SHA256SUMS` or `SHA256SUMS.txt` exists in `root`, verify every listed relative file.
pub(crate) fn verify_optional_sha256_manifest(root: &Path) -> SharedResult<()> {
    for manifest_name in ["SHA256SUMS", "SHA256SUMS.txt"] {
        let manifest_path = root.join(manifest_name);
        if !manifest_path.is_file() {
            continue;
        }
        let content = std::fs::read_to_string(&manifest_path).map_err(|e| {
            SharedStoreError::new(format!(
                "Failed to read checksum manifest '{}': {e}",
                manifest_path.display()
            ))
        })?;
        for (line_idx, raw_line) in content.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(expected_hex) = parts.next() else {
                continue;
            };
            let Some(rel_raw) = parts.next() else {
                return Err(SharedStoreError::new(format!(
                    "Malformed line {} in '{}'",
                    line_idx + 1,
                    manifest_path.display()
                )));
            };
            let rel_clean = rel_raw.trim_start_matches('*');
            let target =
                resolve_manifest_relative_path(root, &manifest_path, line_idx + 1, rel_clean)?;
            let actual_hex = compute_file_sha256_hex_shared(&target)?;
            if !actual_hex.eq_ignore_ascii_case(expected_hex) {
                return Err(SharedStoreError::new(format!(
                    "SHA-256 mismatch for '{}' (expected {})",
                    target.display(),
                    expected_hex.to_ascii_lowercase()
                )));
            }
        }
    }
    Ok(())
}

/// Resolve a manifest entry, rejecting absolute paths, parent traversal, Windows prefixes and
/// symlinks that escape `root`. The returned path is canonicalized and guaranteed to be a file
/// inside `root`.
pub(super) fn resolve_manifest_relative_path(
    root: &Path,
    manifest_path: &Path,
    line_number: usize,
    rel: &str,
) -> SharedResult<PathBuf> {
    let invalid = || {
        SharedStoreError::new(format!(
            "Invalid path '{rel}' on line {line_number} in '{}': manifest paths must be relative and stay within the model directory",
            manifest_path.display()
        ))
    };
    if rel.is_empty()
        || rel.contains('\\')
        || has_windows_drive_prefix(rel)
        || Path::new(rel).components().any(|component| {
            matches!(
                component,
                Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
                    | Component::CurDir
            )
        })
    {
        return Err(invalid());
    }

    let canonical_root = std::fs::canonicalize(root).map_err(|e| {
        SharedStoreError::new(format!(
            "Failed to resolve model directory '{}': {e}",
            root.display()
        ))
    })?;
    let candidate = canonical_root.join(rel);
    let canonical_target = std::fs::canonicalize(&candidate).map_err(|e| {
        SharedStoreError::new(format!(
            "Failed to resolve model file '{}' listed in '{}': {e}",
            candidate.display(),
            manifest_path.display()
        ))
    })?;
    if canonical_target == canonical_root || !canonical_target.starts_with(&canonical_root) {
        return Err(invalid());
    }
    let metadata = std::fs::metadata(&canonical_target).map_err(|e| {
        SharedStoreError::new(format!(
            "Failed to inspect model file '{}' listed in '{}': {e}",
            canonical_target.display(),
            manifest_path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(invalid());
    }
    Ok(canonical_target)
}

pub(super) fn has_windows_drive_prefix(rel: &str) -> bool {
    let bytes = rel.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Compute lowercase hex SHA-256 digest of a file on disk.
pub fn compute_file_sha256_hex(path: &Path) -> Result<String> {
    compute_file_sha256_hex_shared(path).map_err(|e| PdfukeiError::OcrModel(e.into_message()))
}

pub(super) fn compute_file_sha256_hex_shared(path: &Path) -> SharedResult<String> {
    let mut file = std::fs::File::open(path).map_err(|e| {
        SharedStoreError::new(format!(
            "Failed to open '{}' for hashing: {e}",
            path.display()
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            SharedStoreError::new(format!(
                "Failed reading '{}' for hashing: {e}",
                path.display()
            ))
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(bytes_to_lower_hex(&hasher.finalize()))
}

pub(super) fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
