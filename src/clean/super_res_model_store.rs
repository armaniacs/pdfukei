//! Four-tier `doc-restoration` 2x super-resolution model resolution and SHA-256 verified caching.
//!
//! Search priority mirrors [`crate::ocr::orono_model_store`]:
//! 1. Explicit `--super-res-model-dir` (strict: never falls back when specified and invalid).
//! 2. `PDFUKEI_SUPER_RES_MODEL_DIR` (strict).
//! 3. Bundled `restoration-models/doc-restoration` beside the executable (macOS `.app/Contents/Resources/`).
//! 4. OS cache `restoration-models/doc-restoration`, downloading the pinned official ONNX asset on demand.
//!
//! Network I/O, `.part` atomic staging, and SHA-256 verification reuse [`crate::ocr::model_store`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::ocr::model_store::{
    ENV_OCR_OFFLINE, ModelAsset, ModelProgressFn, OcrModelSource, assets_present_in_dir,
    default_bundled_candidate_dirs_in, default_os_cache_dir_in, ensure_cached_assets,
    ensure_explicit_dir_root, resolve_tiered_source_labeled, validate_nonempty_files,
    verify_optional_sha256_manifest,
};
#[cfg(test)]
use crate::ocr::model_store::{
    ModelDownloadProgress, compute_file_sha256_hex, test_support::serve_files,
};
use crate::{PdfukeiError, Result};

/// Environment variable overriding `--super-res-model-dir` when the CLI flag is omitted.
pub const ENV_SUPER_RES_MODEL_DIR: &str = "PDFUKEI_SUPER_RES_MODEL_DIR";

/// Environment variable overriding the super-resolution model download base URL (mirrors and tests).
pub const ENV_SUPER_RES_MODEL_BASE_URL: &str = "PDFUKEI_SUPER_RES_MODEL_BASE_URL";

/// Environment variable disabling on-demand super-resolution model downloads (`"1"`, `"true"`, `"yes"`).
pub const ENV_SUPER_RES_OFFLINE: &str = "PDFUKEI_SUPER_RES_OFFLINE";

/// Official model ID in `doc_restoration::ModelManifest::official()`.
pub const SUPER_RES_MODEL_ID: &str = "text-first-2x-t128-v0.1.0";

/// GitHub Release tag hosting the official v0.1.0 ONNX models (compatible with crate 0.2.0).
pub const SUPER_RES_RELEASE_TAG: &str = "v0.1.0";

/// Top-level directory name under bundled resources and OS user cache.
pub const SUPER_RES_ROOT_SUBDIR: &str = "restoration-models";

/// Subdirectory name used inside bundled, cache, and explicit roots.
pub const SUPER_RES_SUBDIR: &str = "doc-restoration";

/// Official 2x text-first ONNX filename (tile size 128, overlap 16, opset 17).
pub const SUPER_RES_FILE_NAME: &str = "doc-restoration-2x-textfirst-t128-v0.1.0.onnx";

/// Exact byte length of [`SUPER_RES_FILE_NAME`].
pub const SUPER_RES_SIZE_BYTES: u64 = 567_351;

/// Pinned SHA-256 digest of [`SUPER_RES_FILE_NAME`].
pub const SUPER_RES_SHA256_HEX: &str =
    "65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3";

/// Default download base URL: `{base}/{file_name}` resolves to the pinned GitHub Release asset.
pub const DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL: &str =
    "https://github.com/armaniacs/doc-restoration-rs/releases/download/v0.1.0";

/// The single official 2x super-resolution model asset required by `--super-res`.
pub const SUPER_RES_ASSETS: [ModelAsset; 1] = [ModelAsset {
    repo_dir: "",
    file_name: SUPER_RES_FILE_NAME,
    sha256_hex: SUPER_RES_SHA256_HEX,
}];

fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

fn map_store_error(err: PdfukeiError) -> PdfukeiError {
    match err {
        PdfukeiError::OcrModel(msg) => PdfukeiError::SuperResModel(
            msg.replace(
                "Cached OCR model file",
                "Cached super-resolution model file",
            )
            .replace("--ocr-model-dir", "--super-res-model-dir"),
        ),
        other => other,
    }
}

/// Environment and filesystem inputs for super-resolution model resolution.
#[derive(Debug, Clone)]
pub struct SuperResStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `file_name -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

impl SuperResStoreContext {
    /// Construct the default resolution context from OS environment and executable path.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        let env_dir = std::env::var_os(ENV_SUPER_RES_MODEL_DIR)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let download_base_url = std::env::var(ENV_SUPER_RES_MODEL_BASE_URL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL.to_string());
        let offline = env_is_truthy(ENV_SUPER_RES_OFFLINE) || env_is_truthy(ENV_OCR_OFFLINE);
        Self {
            explicit_dir,
            env_dir,
            bundled_dirs: default_bundled_candidate_dirs_in(SUPER_RES_ROOT_SUBDIR),
            cache_dir: default_os_cache_dir_in(SUPER_RES_ROOT_SUBDIR),
            download_base_url,
            allow_download: !offline,
            expected_hashes_override: None,
        }
    }
}

/// Directory holding the super-resolution ONNX model and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSuperResModel {
    pub dir: PathBuf,
    pub source: OcrModelSource,
}

fn has_all_assets(dir: &Path) -> bool {
    assets_present_in_dir(dir, &SUPER_RES_ASSETS)
}

/// `root` itself, or `root/doc-restoration`, whichever holds the ONNX file.
fn find_layout(root: &Path) -> Option<PathBuf> {
    if has_all_assets(root) {
        return Some(root.to_path_buf());
    }
    let sub = root.join(SUPER_RES_SUBDIR);
    has_all_assets(&sub).then_some(sub)
}

fn validate_files(dir: &Path) -> Result<()> {
    validate_nonempty_files(
        dir,
        SUPER_RES_ASSETS.iter().map(|asset| asset.file_name),
        SUPER_RES_SUBDIR,
    )
    .map_err(map_store_error)
}

fn validate_explicit_or_env_dir(root: &Path, label: &str) -> Result<PathBuf> {
    ensure_explicit_dir_root(root, label).map_err(map_store_error)?;
    let dir = find_layout(root).ok_or_else(|| {
        PdfukeiError::SuperResModel(format!(
            "{label} '{}' does not contain '{SUPER_RES_FILE_NAME}', directly or under '{SUPER_RES_SUBDIR}/'",
            root.display()
        ))
    })?;
    validate_files(&dir)?;
    verify_optional_sha256_manifest(&dir).map_err(map_store_error)?;
    Ok(dir)
}

fn ensure_cached(
    cache_root: &Path,
    ctx: &SuperResStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<PathBuf> {
    let dir = cache_root.join(SUPER_RES_SUBDIR);
    ensure_cached_assets(
        &dir,
        &ctx.download_base_url,
        &SUPER_RES_ASSETS,
        ctx.allow_download,
        ctx.expected_hashes_override.as_ref(),
        progress,
        |base_url, asset| format!("{base_url}/{}", asset.file_name),
    )
    .map_err(map_store_error)?;
    validate_files(&dir)?;
    Ok(dir)
}

/// Resolve the directory containing [`SUPER_RES_FILE_NAME`].
pub fn resolve_super_res_model_dir(ctx: &SuperResStoreContext) -> Result<ResolvedSuperResModel> {
    resolve_super_res_model_dir_with_progress(ctx, None)
}

/// [`resolve_super_res_model_dir`] reporting download progress; cache hits stay silent.
pub fn resolve_super_res_model_dir_with_progress(
    ctx: &SuperResStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedSuperResModel> {
    let (dir, source) = resolve_tiered_source_labeled(
        ctx.explicit_dir.as_deref(),
        ctx.env_dir.as_deref(),
        &ctx.bundled_dirs,
        ctx.cache_dir.as_deref(),
        "--super-res-model-dir",
        ENV_SUPER_RES_MODEL_DIR,
        validate_explicit_or_env_dir,
        |root| {
            let dir = find_layout(root)?;
            (validate_files(&dir).is_ok() && verify_optional_sha256_manifest(&dir).is_ok())
                .then_some(dir)
        },
        |cache_root| ensure_cached(cache_root, ctx, progress),
        || {
            PdfukeiError::SuperResModel(
                "Could not determine OS cache directory; specify --super-res-model-dir explicitly"
                    .to_string(),
            )
        },
    )?;
    Ok(ResolvedSuperResModel { dir, source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc_restoration::{ModelManifest, ScaleMode};

    fn populate(dir: &Path, tag: &[u8]) -> BTreeMap<String, String> {
        std::fs::create_dir_all(dir).unwrap();
        let mut hashes = BTreeMap::new();
        for asset in &SUPER_RES_ASSETS {
            let mut payload = Vec::from(tag);
            payload.extend_from_slice(asset.file_name.as_bytes());
            let path = dir.join(asset.file_name);
            std::fs::write(&path, &payload).unwrap();
            hashes.insert(
                asset.file_name.to_string(),
                compute_file_sha256_hex(&path).unwrap(),
            );
        }
        hashes
    }

    fn ctx(tmp: &Path) -> SuperResStoreContext {
        SuperResStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(tmp.join("cache")),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        }
    }

    #[test]
    fn constants_match_doc_restoration_official_manifest() {
        let manifest = ModelManifest::official().expect("official manifest");
        assert_eq!(manifest.release_tag, SUPER_RES_RELEASE_TAG);
        let entry = manifest
            .get(SUPER_RES_MODEL_ID)
            .expect("official 2x t128 model entry");
        assert_eq!(entry.filename, SUPER_RES_FILE_NAME);
        assert_eq!(entry.scale, ScaleMode::X2);
        assert_eq!(entry.size_bytes, SUPER_RES_SIZE_BYTES);
        assert_eq!(entry.sha256, SUPER_RES_SHA256_HEX);
        assert_eq!(
            entry.url,
            format!("{DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL}/{SUPER_RES_FILE_NAME}")
        );
        assert_eq!(SUPER_RES_ASSETS.len(), 1);
        assert_eq!(SUPER_RES_ASSETS[0].file_name, SUPER_RES_FILE_NAME);
        assert_eq!(SUPER_RES_ASSETS[0].sha256_hex, SUPER_RES_SHA256_HEX);
    }

    #[test]
    fn explicit_dir_accepts_flat_and_subdir_layouts() {
        let tmp = tempfile::tempdir().unwrap();
        let flat = tmp.path().join("flat");
        populate(&flat, b"flat");
        let nested = tmp.path().join("nested");
        populate(&nested.join(SUPER_RES_SUBDIR), b"nested");

        for (root, expected) in [
            (&flat, flat.clone()),
            (&nested, nested.join(SUPER_RES_SUBDIR)),
        ] {
            let mut c = ctx(tmp.path());
            c.explicit_dir = Some(root.clone());
            let r = resolve_super_res_model_dir(&c).unwrap();
            assert_eq!(r.source, OcrModelSource::ExplicitDir);
            assert_eq!(r.dir, expected);
        }
    }

    #[test]
    fn explicit_dir_failure_never_falls_back_to_bundled_or_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let bundled = tmp.path().join("bundled");
        populate(&bundled.join(SUPER_RES_SUBDIR), b"bundled");

        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(empty);
        c.bundled_dirs = vec![bundled];
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)));
        let msg = err.to_string();
        assert!(msg.contains("--super-res-model-dir"), "{msg}");
        assert!(msg.contains(SUPER_RES_FILE_NAME), "{msg}");
    }

    #[test]
    fn explicit_dir_sha256sums_mismatch_and_traversal_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bad");
        populate(&dir, b"payload");
        std::fs::write(
            dir.join("SHA256SUMS"),
            format!("{}  {SUPER_RES_FILE_NAME}\n", "0".repeat(64)),
        )
        .unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(dir.clone());
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)));
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");

        let outside = tmp.path().join("outside.txt");
        std::fs::write(&outside, b"secret").unwrap();
        let outside_hex = compute_file_sha256_hex(&outside).unwrap();
        std::fs::write(
            dir.join("SHA256SUMS"),
            format!("{outside_hex}  ../outside.txt\n"),
        )
        .unwrap();
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("Invalid path"), "{err}");
    }

    #[test]
    fn priority_explicit_over_env_over_bundled_over_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let env = tmp.path().join("env");
        let bundled = tmp.path().join("bundled");
        populate(&explicit, b"explicit");
        populate(&env, b"env");
        populate(&bundled.join(SUPER_RES_SUBDIR), b"bundled");
        let cache_hashes = populate(&tmp.path().join("cache").join(SUPER_RES_SUBDIR), b"cache");

        let mut c = ctx(tmp.path());
        c.expected_hashes_override = Some(cache_hashes);
        c.explicit_dir = Some(explicit);
        c.env_dir = Some(env.clone());
        c.bundled_dirs = vec![bundled.clone()];
        assert_eq!(
            resolve_super_res_model_dir(&c).unwrap().source,
            OcrModelSource::ExplicitDir
        );

        c.explicit_dir = None;
        let r = resolve_super_res_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::EnvDir);
        assert_eq!(r.dir, env);

        c.env_dir = None;
        let r = resolve_super_res_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Bundled);
        assert_eq!(r.dir, bundled.join(SUPER_RES_SUBDIR));

        c.bundled_dirs = vec![tmp.path().join("no_bundled")];
        let r = resolve_super_res_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        assert_eq!(r.dir, tmp.path().join("cache").join(SUPER_RES_SUBDIR));
    }

    #[test]
    fn offline_mode_rejects_missing_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let err = resolve_super_res_model_dir(&ctx(tmp.path())).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)));
        let msg = err.to_string();
        assert!(msg.contains("offline mode is active"), "{msg}");
        assert!(msg.contains("super-resolution"), "{msg}");
    }

    #[test]
    fn download_verifies_sha256_purges_on_mismatch_then_succeeds_and_caches_silently() {
        let tmp = tempfile::tempdir().unwrap();
        let server_root = tmp.path().join("server");
        let valid = populate(&server_root, b"srv");
        let (addr, handle) = serve_files(server_root, 2);

        // Case A: wrong digest leaves zero .part or target files.
        let bad_cache = tmp.path().join("bad_cache");
        let mut wrong = BTreeMap::new();
        wrong.insert(SUPER_RES_FILE_NAME.to_string(), "f".repeat(64));
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(bad_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(wrong);
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)));
        assert!(
            err.to_string().contains("SHA-256 verification failed"),
            "{err}"
        );
        let leftovers: Vec<_> = std::fs::read_dir(bad_cache.join(SUPER_RES_SUBDIR))
            .map(|rd| rd.filter_map(|e| e.ok()).collect())
            .unwrap_or_default();
        assert!(
            leftovers.is_empty(),
            "no .part or target file may remain: {leftovers:?}"
        );

        // Case B: valid digest downloads with progress events.
        let good_cache = tmp.path().join("good_cache");
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(good_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(valid);
        let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
        let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
        let r = resolve_super_res_model_dir_with_progress(&c, Some(&cb)).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        assert!(r.dir.join(SUPER_RES_FILE_NAME).is_file());
        let got = events.borrow();
        assert!(got.len() >= 2, "{got:?}");
        assert_eq!(got.first().unwrap().bytes_done, 0);
        assert_eq!(
            got.last().unwrap().bytes_total,
            Some(got.last().unwrap().bytes_done)
        );
        handle.join().expect("test HTTP server thread panicked");

        // Case C: verified cache hit produces no progress and needs no network.
        drop(got);
        events.borrow_mut().clear();
        c.download_base_url = "http://127.0.0.1:9".to_string();
        resolve_super_res_model_dir_with_progress(&c, Some(&cb)).unwrap();
        assert!(events.borrow().is_empty());
    }
}
