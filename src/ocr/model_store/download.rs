//! On-demand HTTP download, progress reporting, size capping, and atomic `.part` staging.
//!
//! This is the only submodule under `src/ocr/model_store/` allowed to use the HTTP client.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::context::{ModelAsset, SharedResult, SharedStoreError, cached_model_missing_message};
use super::manifest::{bytes_to_lower_hex, compute_file_sha256_hex_shared};
use crate::net::build_http_agent;
use crate::{PdfukeiError, Result};

/// Progress of one model file download, reported while models are fetched into the cache.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelDownloadProgress {
    pub file_name: String,
    /// 0-based position among all pinned assets (already cached files keep their index).
    pub file_index: usize,
    /// Number of pinned assets, whether or not they need downloading.
    pub file_count: usize,
    pub bytes_done: u64,
    /// `Content-Length` of the response; `None` when the server did not send one.
    pub bytes_total: Option<u64>,
}

/// Receiver of [`ModelDownloadProgress`] notifications.
pub type ModelProgressFn<'a> = &'a dyn Fn(&ModelDownloadProgress);

/// Minimum number of received bytes between two notifications of the same file.
pub(crate) const PROGRESS_STEP_BYTES: u64 = 256 * 1024;

/// Upper bound on a single model file download (512 MiB).
///
/// Real PP-OCRv6 medium assets total ~139 MiB, so this leaves ample headroom while
/// preventing a broken or malicious mirror from filling the disk before SHA-256
/// verification can run.
pub(crate) const MAX_MODEL_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

/// Adds `incoming` bytes to `current`, returning `None` when the result would exceed
/// `max_bytes` or overflow `u64`.
pub(super) fn checked_download_total(current: u64, incoming: usize, max_bytes: u64) -> Option<u64> {
    current
        .checked_add(u64::try_from(incoming).ok()?)
        .filter(|&total| total <= max_bytes)
}

/// Download `url` into `target` while reporting [`ModelDownloadProgress`] for the pinned asset
/// at `file_index` of `file_count`.
pub(crate) fn download_asset_with_progress(
    agent: &ureq::Agent,
    url: &str,
    target: &Path,
    expected_sha256: &str,
    file_index: usize,
    file_count: usize,
    progress: Option<ModelProgressFn<'_>>,
) -> SharedResult<()> {
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_string();
    let hook = |bytes_done: u64, bytes_total: Option<u64>| {
        if let Some(report) = progress {
            report(&ModelDownloadProgress {
                file_name: file_name.clone(),
                file_index,
                file_count,
                bytes_done,
                bytes_total,
            });
        }
    };
    let hook_ref: Option<&dyn Fn(u64, Option<u64>)> = progress.map(|_| &hook as _);
    download_and_verify_atomic_shared(
        agent,
        url,
        target,
        expected_sha256,
        MAX_MODEL_DOWNLOAD_BYTES,
        hook_ref,
    )
}

/// Verify one cached asset or download it (shared offline + atomic SHA-256 rules).
#[allow(clippy::too_many_arguments)]
fn ensure_cached_asset(
    target_path: &Path,
    url: &str,
    expected_sha256: &str,
    allow_download: bool,
    agent: &mut Option<ureq::Agent>,
    file_index: usize,
    file_count: usize,
    progress: Option<ModelProgressFn<'_>>,
    missing_error: &dyn Fn(&Path) -> SharedStoreError,
) -> SharedResult<()> {
    if target_path.is_file()
        && let Ok(actual) = compute_file_sha256_hex_shared(target_path)
        && actual.eq_ignore_ascii_case(expected_sha256)
    {
        return Ok(());
    }
    if !allow_download {
        return Err(missing_error(target_path));
    }
    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| {
        SharedStoreError::new(format!(
            "Failed to create model cache directory '{}': {e}",
            parent.display()
        ))
    })?;
    let http = agent.get_or_insert_with(|| build_http_agent(Duration::from_secs(120), true));
    download_asset_with_progress(
        http,
        url,
        target_path,
        expected_sha256,
        file_index,
        file_count,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ensure_cached_assets_impl(
    cache_root: &Path,
    base_url: &str,
    assets: &[ModelAsset],
    allow_download: bool,
    expected_hashes_override: Option<&BTreeMap<String, String>>,
    progress: Option<ModelProgressFn<'_>>,
    asset_url: &mut dyn FnMut(&str, &ModelAsset) -> String,
    missing_error: &dyn Fn(&Path) -> SharedStoreError,
) -> SharedResult<()> {
    let base_url = base_url.trim_end_matches('/');
    let mut agent: Option<ureq::Agent> = None;
    for (file_index, asset) in assets.iter().enumerate() {
        let expected_sha = asset.expected_sha256(expected_hashes_override);
        let target_path = asset.target_path(cache_root);
        let url = asset_url(base_url, asset);
        ensure_cached_asset(
            &target_path,
            &url,
            expected_sha,
            allow_download,
            &mut agent,
            file_index,
            assets.len(),
            progress,
            missing_error,
        )?;
    }
    Ok(())
}

/// Verify or download each pinned asset under `cache_root`, sharing progress indexes
/// (`file_index` across all assets, cached ones included) and the offline/atomic rules.
///
/// Engine-specific URL construction and sequential layout validation stay with the caller.
pub(crate) fn ensure_cached_assets(
    cache_root: &Path,
    base_url: &str,
    assets: &[ModelAsset],
    allow_download: bool,
    expected_hashes_override: Option<&BTreeMap<String, String>>,
    progress: Option<ModelProgressFn<'_>>,
    mut asset_url: impl FnMut(&str, &ModelAsset) -> String,
) -> Result<()> {
    let missing_error =
        |path: &Path| SharedStoreError::new(cached_model_missing_message("OCR", path));
    ensure_cached_assets_impl(
        cache_root,
        base_url,
        assets,
        allow_download,
        expected_hashes_override,
        progress,
        &mut asset_url,
        &missing_error,
    )
    .map_err(|e| PdfukeiError::OcrModel(e.into_message()))
}

#[cfg(test)]
pub(crate) fn download_and_verify_atomic(
    agent: &ureq::Agent,
    url: &str,
    target_path: &Path,
    expected_sha256: &str,
    max_bytes: u64,
    on_progress: Option<&dyn Fn(u64, Option<u64>)>,
) -> Result<()> {
    download_and_verify_atomic_shared(
        agent,
        url,
        target_path,
        expected_sha256,
        max_bytes,
        on_progress,
    )
    .map_err(|e| PdfukeiError::OcrModel(e.into_message()))
}

fn download_and_verify_atomic_shared(
    agent: &ureq::Agent,
    url: &str,
    target_path: &Path,
    expected_sha256: &str,
    max_bytes: u64,
    on_progress: Option<&dyn Fn(u64, Option<u64>)>,
) -> SharedResult<()> {
    (|| {
        let mut resp = agent.get(url).call().map_err(|e| {
            SharedStoreError::new(format!("Failed to download OCR model from '{url}': {e}"))
        })?;

        let content_length = resp.body().content_length();
        if let Some(len) = content_length
            && len > max_bytes
        {
            return Err(SharedStoreError::new(format!(
                "Download from '{url}' exceeds maximum allowed size of {max_bytes} bytes (Content-Length: {len})"
            )));
        }

        let (staged, mut file) =
            crate::safe_fs::StagedFile::create(target_path, "part").map_err(|e| {
                SharedStoreError::new(format!(
                    "Failed to create temporary download file for '{}': {e}",
                    target_path.display()
                ))
            })?;
        let part_path = staged.temp_path().to_path_buf();

        let mut hasher = Sha256::new();
        let mut reader = resp.body_mut().as_reader();
        let mut buf = [0u8; 64 * 1024];
        let mut total_bytes = 0u64;
        let mut last_reported = 0u64;
        if let Some(report) = on_progress {
            report(0, content_length);
        }
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                SharedStoreError::new(format!("Network read error downloading '{url}': {e}"))
            })?;
            if n == 0 {
                break;
            }
            let Some(next_total) = checked_download_total(total_bytes, n, max_bytes) else {
                return Err(SharedStoreError::new(format!(
                    "Download from '{url}' exceeds maximum allowed size of {max_bytes} bytes"
                )));
            };
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| {
                SharedStoreError::new(format!(
                    "Failed writing temporary model file '{}': {e}",
                    part_path.display()
                ))
            })?;
            total_bytes = next_total;
            if let Some(report) = on_progress
                && total_bytes - last_reported >= PROGRESS_STEP_BYTES
            {
                report(total_bytes, content_length);
                last_reported = total_bytes;
            }
        }
        if let Some(report) = on_progress
            && (total_bytes != last_reported || content_length.is_none())
        {
            report(total_bytes, content_length.or(Some(total_bytes)));
        }
        file.flush().map_err(|e| {
            SharedStoreError::new(format!(
                "Failed flushing temporary model file '{}': {e}",
                part_path.display()
            ))
        })?;
        drop(file);

        if total_bytes == 0 {
            return Err(SharedStoreError::new(format!(
                "Downloaded empty payload from '{url}'"
            )));
        }

        let actual_hex = bytes_to_lower_hex(&hasher.finalize());
        if !actual_hex.eq_ignore_ascii_case(expected_sha256) {
            return Err(SharedStoreError::new(format!(
                "SHA-256 verification failed for '{url}' (expected {}, got {actual_hex})",
                expected_sha256.to_ascii_lowercase()
            )));
        }

        staged.commit().map_err(|e| {
            SharedStoreError::new(format!(
                "Failed to finalize model file '{}': {e}",
                target_path.display()
            ))
        })?;
        Ok(())
    })()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_missing_cache_file_uses_shared_ocr_wording() {
        let dir = tempfile::tempdir().unwrap();
        let asset = ModelAsset {
            repo_dir: "",
            file_name: "missing.onnx",
            sha256_hex: "00",
        };
        let err = ensure_cached_assets(
            dir.path(),
            "http://127.0.0.1:9",
            &[asset],
            false,
            None,
            None,
            |base_url, asset| format!("{base_url}/{}", asset.file_name),
        )
        .unwrap_err();
        let message = match err {
            PdfukeiError::OcrModel(message) => message,
            other => panic!("expected OcrModel error, got {other:?}"),
        };
        assert_eq!(
            message,
            format!(
                "Cached OCR model file '{}' is missing or unverified and offline mode is active",
                dir.path().join("missing.onnx").display()
            )
        );
    }
}
