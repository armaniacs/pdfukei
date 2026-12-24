//! Model resolution and SHA-256 verified caching for `doc-restoration` ONNX models.
//!
//! Search priority mirrors [`crate::ocr::orono_model_store`]:
//! 1. Explicit `--restore-model-dir` (strict: never falls back when specified and invalid).
//! 2. `PDFUKEI_RESTORE_MODEL_DIR` (strict).
//! 3. Bundled `ocr-models/doc-restoration` beside the executable.
//! 4. OS cache `ocr-models/doc-restoration`, downloading pinned assets on demand when online.
//!
//! Inference, manifest schema checks, and final SHA-256 verification are delegated to
//! `doc_restoration::ModelManifest::official()` and `ModelEntry::to_model_spec_in_dir()`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use doc_restoration::ModelManifest;

use crate::ocr::model_store::{
    ModelAsset, ModelProgressFn, ModelStoreContext, OcrModelSource, assets_present_in_dir,
    ensure_cached_assets, ensure_explicit_dir_root, validate_nonempty_files,
    verify_optional_sha256_manifest,
};
use crate::{PdfukeiError, Result};

/// Environment variable overriding `--restore-model-dir` when omitted.
pub const ENV_RESTORE_MODEL_DIR: &str = "PDFUKEI_RESTORE_MODEL_DIR";

/// Environment variable overriding the download base URL (mirrors and tests).
pub const ENV_RESTORE_MODEL_BASE_URL: &str = "PDFUKEI_RESTORE_MODEL_BASE_URL";

/// Default GitHub Release base URL hosting official v0.1.0 ONNX models.
pub const DEFAULT_RESTORE_DOWNLOAD_BASE_URL: &str =
    "https://github.com/armaniacs/doc-restoration-rs/releases/download/v0.1.0";

/// Subdirectory name used inside bundled, cache, and explicit roots.
pub const RESTORE_SUBDIR: &str = "doc-restoration";

/// Official 1x model ID (`text-first-1x-aux-v0.1.0`, `tile=256`).
pub const RESTORE_1X_MODEL_ID: &str = "text-first-1x-aux-v0.1.0";

/// Official 2x CLI-recommended model ID (`text-first-2x-t128-v0.1.0`, `tile=128`).
pub const RESTORE_2X_MODEL_ID: &str = "text-first-2x-t128-v0.1.0";

/// Pinned official `doc-restoration` v0.1.0 model files used by `pdfukei`.
pub const RESTORE_ASSETS: [ModelAsset; 2] = [
    ModelAsset {
        repo_dir: "",
        file_name: "doc-restoration-1x-auxmask-v0.1.0.onnx",
        sha256_hex: "dad50eb51f14df1abb795850140b6a7fddeffc5e716d44366444c398fc56995e",
    },
    ModelAsset {
        repo_dir: "",
        file_name: "doc-restoration-2x-textfirst-t128-v0.1.0.onnx",
        sha256_hex: "65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3",
    },
];

/// Return the pinned [`ModelAsset`] for an official `model_id`.
pub fn asset_for_model_id(model_id: &str) -> Result<ModelAsset> {
    match model_id {
        RESTORE_1X_MODEL_ID => Ok(RESTORE_ASSETS[0]),
        RESTORE_2X_MODEL_ID => Ok(RESTORE_ASSETS[1]),
        other => Err(PdfukeiError::RestoreModel(format!(
            "Unknown restoration model id '{other}'"
        ))),
    }
}

/// Environment and filesystem inputs for restoration model resolution.
#[derive(Debug, Clone)]
pub struct RestoreStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `file_name -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

impl RestoreStoreContext {
    /// Construct from process environment, sharing cache/offline policy with OCR stores.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        let common = ModelStoreContext::from_process_env(explicit_dir);
        let env_dir = std::env::var_os(ENV_RESTORE_MODEL_DIR)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let download_base_url = std::env::var(ENV_RESTORE_MODEL_BASE_URL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_RESTORE_DOWNLOAD_BASE_URL.to_string());
        Self {
            explicit_dir: common.explicit_dir,
            env_dir,
            bundled_dirs: common.bundled_dirs,
            cache_dir: common.cache_dir,
            download_base_url,
            allow_download: common.allow_download,
            expected_hashes_override: None,
        }
    }
}

/// Resolved directory holding the requested ONNX model file and its tier source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRestoreModel {
    pub dir: PathBuf,
    pub source: OcrModelSource,
}

fn map_store_error(err: PdfukeiError) -> PdfukeiError {
    match err {
        PdfukeiError::OcrModel(msg) => PdfukeiError::RestoreModel(
            msg.replace("--ocr-model-dir", "--restore-model-dir")
                .replace("Cached OCR model file", "Cached restoration model file"),
        ),
        other => other,
    }
}

fn find_layout(root: &Path, asset: ModelAsset) -> Option<PathBuf> {
    if assets_present_in_dir(root, &[asset]) {
        return Some(root.to_path_buf());
    }
    let sub = root.join(RESTORE_SUBDIR);
    assets_present_in_dir(&sub, &[asset]).then_some(sub)
}

fn validate_explicit_or_env_dir(root: &Path, asset: ModelAsset, label: &str) -> Result<PathBuf> {
    ensure_explicit_dir_root(root, label).map_err(map_store_error)?;
    let dir = find_layout(root, asset).ok_or_else(|| {
        PdfukeiError::RestoreModel(format!(
            "{label} '{}' does not contain '{}' directly or under '{RESTORE_SUBDIR}/'",
            root.display(),
            asset.file_name,
        ))
    })?;
    validate_nonempty_files(&dir, [asset.file_name], "doc-restoration").map_err(map_store_error)?;
    Ok(dir)
}

fn ensure_cached(
    cache_root: &Path,
    asset: ModelAsset,
    ctx: &RestoreStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<PathBuf> {
    let dir = cache_root.join(RESTORE_SUBDIR);
    ensure_cached_assets(
        &dir,
        &ctx.download_base_url,
        &[asset],
        ctx.allow_download,
        ctx.expected_hashes_override.as_ref(),
        progress,
        |base_url, a| format!("{base_url}/{}", a.file_name),
    )
    .map_err(map_store_error)?;
    validate_nonempty_files(&dir, [asset.file_name], "doc-restoration").map_err(map_store_error)?;
    Ok(dir)
}

/// Resolve the directory holding `model_id` using the strict 4-tier order.
pub fn resolve_restore_model_dir(
    ctx: &RestoreStoreContext,
    model_id: &str,
) -> Result<ResolvedRestoreModel> {
    resolve_restore_model_dir_with_progress(ctx, model_id, None)
}

/// [`resolve_restore_model_dir`] reporting download progress when fetching into OS cache.
pub fn resolve_restore_model_dir_with_progress(
    ctx: &RestoreStoreContext,
    model_id: &str,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedRestoreModel> {
    let asset = asset_for_model_id(model_id)?;
    if let Some(dir) = ctx.explicit_dir.as_deref() {
        return Ok(ResolvedRestoreModel {
            dir: validate_explicit_or_env_dir(dir, asset, "--restore-model-dir")?,
            source: OcrModelSource::ExplicitDir,
        });
    }
    if let Some(dir) = ctx.env_dir.as_deref() {
        return Ok(ResolvedRestoreModel {
            dir: validate_explicit_or_env_dir(dir, asset, ENV_RESTORE_MODEL_DIR)?,
            source: OcrModelSource::EnvDir,
        });
    }
    for bundled_root in &ctx.bundled_dirs {
        if let Some(dir) = find_layout(bundled_root, asset)
            && validate_nonempty_files(&dir, [asset.file_name], "doc-restoration").is_ok()
            && verify_optional_sha256_manifest(&dir).is_ok()
        {
            return Ok(ResolvedRestoreModel {
                dir,
                source: OcrModelSource::Bundled,
            });
        }
    }
    let cache_root = ctx.cache_dir.as_deref().ok_or_else(|| {
        PdfukeiError::RestoreModel(
            "Could not determine OS cache directory; specify --restore-model-dir explicitly"
                .to_string(),
        )
    })?;
    Ok(ResolvedRestoreModel {
        dir: ensure_cached(cache_root, asset, ctx, progress)?,
        source: OcrModelSource::Cache,
    })
}

/// Verify that our pinned constants stay identical to `doc-restoration`'s embedded manifest.
pub fn verify_official_manifest_parity() -> Result<()> {
    let manifest = ModelManifest::official()
        .map_err(|e| PdfukeiError::RestoreModel(format!("official manifest error: {e}")))?;
    for (model_id, asset) in [
        (RESTORE_1X_MODEL_ID, RESTORE_ASSETS[0]),
        (RESTORE_2X_MODEL_ID, RESTORE_ASSETS[1]),
    ] {
        let entry = manifest.get(model_id).ok_or_else(|| {
            PdfukeiError::RestoreModel(format!("missing official manifest entry: {model_id}"))
        })?;
        let expected_url = format!("{DEFAULT_RESTORE_DOWNLOAD_BASE_URL}/{}", asset.file_name);
        if entry.filename != asset.file_name
            || !entry.sha256.eq_ignore_ascii_case(asset.sha256_hex)
            || entry.url != expected_url
        {
            return Err(PdfukeiError::RestoreModel(format!(
                "manifest drift for {model_id}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::model_store::{compute_file_sha256_hex, test_support::serve_files};

    #[test]
    fn constants_match_doc_restoration_official_manifest() {
        verify_official_manifest_parity().expect("official manifest parity");
    }

    #[test]
    fn explicit_dir_rejects_missing_and_empty_and_accepts_subdir() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx_missing = RestoreStoreContext {
            explicit_dir: Some(tmp.path().join("nope")),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: DEFAULT_RESTORE_DOWNLOAD_BASE_URL.to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        assert!(matches!(
            resolve_restore_model_dir(&ctx_missing, RESTORE_1X_MODEL_ID),
            Err(PdfukeiError::RestoreModel(_))
        ));

        let sub = tmp.path().join(RESTORE_SUBDIR);
        std::fs::create_dir_all(&sub).unwrap();
        let model_path = sub.join(RESTORE_ASSETS[0].file_name);
        std::fs::write(&model_path, b"").unwrap();
        let ctx_empty = RestoreStoreContext {
            explicit_dir: Some(tmp.path().to_path_buf()),
            ..ctx_missing.clone()
        };
        assert!(matches!(
            resolve_restore_model_dir(&ctx_empty, RESTORE_1X_MODEL_ID),
            Err(PdfukeiError::RestoreModel(_))
        ));

        std::fs::write(&model_path, b"dummy").unwrap();
        let resolved = resolve_restore_model_dir(&ctx_empty, RESTORE_1X_MODEL_ID).unwrap();
        assert_eq!(resolved.dir, sub);
        assert_eq!(resolved.source, OcrModelSource::ExplicitDir);
    }

    #[test]
    fn cache_download_verifies_sha256_reuses_cache_and_respects_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join("cache");
        let payload = b"hermetic-onnx-bytes".to_vec();
        let payload_file = tmp.path().join("payload.bin");
        std::fs::write(&payload_file, &payload).unwrap();
        let sha = compute_file_sha256_hex(&payload_file).unwrap();
        let mut overrides = BTreeMap::new();
        overrides.insert(RESTORE_ASSETS[0].file_name.to_string(), sha);

        // Offline fails clearly when cache is empty.
        let offline_ctx = RestoreStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(cache_dir.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(overrides.clone()),
        };
        assert!(matches!(
            resolve_restore_model_dir(&offline_ctx, RESTORE_1X_MODEL_ID),
            Err(PdfukeiError::RestoreModel(_))
        ));

        let serve_root = tmp.path().join("serve");
        std::fs::create_dir_all(&serve_root).unwrap();
        std::fs::write(serve_root.join(RESTORE_ASSETS[0].file_name), &payload).unwrap();
        let (addr, _server) = serve_files(serve_root, 1);
        let online_ctx = RestoreStoreContext {
            download_base_url: format!("http://{addr}"),
            allow_download: true,
            ..offline_ctx.clone()
        };
        let resolved = resolve_restore_model_dir(&online_ctx, RESTORE_1X_MODEL_ID).unwrap();
        assert_eq!(resolved.source, OcrModelSource::Cache);
        assert!(resolved.dir.join(RESTORE_ASSETS[0].file_name).is_file());

        // Subsequent offline call reuses the verified cached file.
        let reused = resolve_restore_model_dir(&offline_ctx, RESTORE_1X_MODEL_ID).unwrap();
        assert_eq!(reused.dir, resolved.dir);
    }
}
