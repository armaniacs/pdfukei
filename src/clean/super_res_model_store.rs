//! Four-tier `doc-restoration` 2x super-resolution model resolution and SHA-256 verified caching.
//!
//! Search priority mirrors [`crate::ocr::orono_model_store`]:
//! 1. Explicit `--super-res-model-dir` (strict: never falls back when specified and invalid).
//! 2. `PDFUKEI_SUPER_RES_MODEL_DIR` (strict).
//! 3. Bundled `restoration-models/doc-restoration` beside the executable (macOS `.app/Contents/Resources/`).
//! 4. OS cache `restoration-models/doc-restoration`, downloading the pinned official ONNX asset on demand.
//!
//! Network I/O, `.part` atomic staging, and SHA-256 verification reuse [`crate::ocr::model_store`].

use std::path::PathBuf;

#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use crate::PdfukeiError;
use crate::Result;
use crate::ocr::model_store::{
    ENV_OCR_OFFLINE, ModelAsset, ModelProgressFn, PinnedStoreContext, PinnedStoreDomain,
    PinnedStoreSpec, ResolvedPinnedModel, is_pinned_store_available_locally, resolve_pinned_store,
};
#[cfg(test)]
use crate::ocr::model_store::{
    ModelDownloadProgress, OcrModelSource, compute_file_sha256_hex, test_support::serve_files,
};

/// Environment variable overriding `--super-res-model-dir` when the CLI flag is omitted.
pub const ENV_SUPER_RES_MODEL_DIR: &str = "PDFUKEI_SUPER_RES_MODEL_DIR";

/// Environment variable overriding the super-resolution model download base URL (mirrors and tests).
pub const ENV_SUPER_RES_MODEL_BASE_URL: &str = "PDFUKEI_SUPER_RES_MODEL_BASE_URL";

/// Environment variable disabling on-demand super-resolution model downloads (`"1"`, `"true"`, `"yes"`).
pub const ENV_SUPER_RES_OFFLINE: &str = "PDFUKEI_SUPER_RES_OFFLINE";

/// Official model ID in `doc_restoration::ModelManifest::official()`.
pub const SUPER_RES_MODEL_ID: &str = "text-first-2x-t128-v0.1.0";

/// GitHub Release tag hosting the official v0.1.0 ONNX models (compatible with crate 0.3.0).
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

const SUPER_RES_STORE_SPEC: PinnedStoreSpec = PinnedStoreSpec {
    domain: PinnedStoreDomain::SuperRes,
    flag: "--super-res-model-dir",
    env_dir: ENV_SUPER_RES_MODEL_DIR,
    env_base_url: ENV_SUPER_RES_MODEL_BASE_URL,
    offline_envs: &[ENV_SUPER_RES_OFFLINE, ENV_OCR_OFFLINE],
    root_subdir: SUPER_RES_ROOT_SUBDIR,
    subdir: SUPER_RES_SUBDIR,
    assets: &SUPER_RES_ASSETS,
    default_base_url: DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL,
    verify_manifest_in_layout_on_explicit: true,
};

/// Environment and filesystem inputs for super-resolution model resolution.
#[derive(Debug, Clone)]
pub struct SuperResStoreContext(PinnedStoreContext);

impl std::ops::Deref for SuperResStoreContext {
    type Target = PinnedStoreContext;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for SuperResStoreContext {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl SuperResStoreContext {
    /// Construct the default resolution context from OS environment and executable path.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        Self(SUPER_RES_STORE_SPEC.context_from_process_env(explicit_dir))
    }
}

/// Directory holding the super-resolution ONNX model and where it came from.
pub type ResolvedSuperResModel = ResolvedPinnedModel;

/// Resolve the directory containing [`SUPER_RES_FILE_NAME`].
pub fn resolve_super_res_model_dir(ctx: &SuperResStoreContext) -> Result<ResolvedSuperResModel> {
    resolve_super_res_model_dir_with_progress(ctx, None)
}

/// [`resolve_super_res_model_dir`] reporting download progress; cache hits stay silent.
pub fn resolve_super_res_model_dir_with_progress(
    ctx: &SuperResStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedSuperResModel> {
    resolve_pinned_store(&ctx.0, SUPER_RES_STORE_SPEC, progress)
}

/// Whether the super-resolution model already exists locally (no download).
pub fn is_super_res_model_available_locally(ctx: &SuperResStoreContext) -> bool {
    is_pinned_store_available_locally(&ctx.0, SUPER_RES_STORE_SPEC)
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
        SuperResStoreContext(PinnedStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(tmp.join("cache")),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        })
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
    fn pinned_error_messages_keep_domain_and_wording() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no_such_model");
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(missing.clone());
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            format!(
                "Super-resolution model error: --super-res-model-dir directory '{}' does not exist",
                missing.display()
            )
        );

        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        c.explicit_dir = Some(empty.clone());
        let err = resolve_super_res_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            format!(
                "Super-resolution model error: --super-res-model-dir '{}' does not contain '{SUPER_RES_FILE_NAME}', directly or under '{SUPER_RES_SUBDIR}/'",
                empty.display()
            )
        );

        let err = resolve_super_res_model_dir(&ctx(tmp.path())).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
        let target = tmp
            .path()
            .join("cache")
            .join(SUPER_RES_SUBDIR)
            .join(SUPER_RES_FILE_NAME);
        assert_eq!(
            err.to_string(),
            format!(
                "Super-resolution model error: Cached super-resolution model file '{}' is missing or unverified and offline mode is active",
                target.display()
            )
        );
    }

    #[test]
    fn local_availability_uses_explicit_layout_without_download() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = ctx(tmp.path());
        assert!(!is_super_res_model_available_locally(&c));

        let explicit = tmp.path().join("explicit");
        populate(&explicit, b"local");
        c.explicit_dir = Some(explicit);
        assert!(is_super_res_model_available_locally(&c));
    }

    #[test]
    fn local_availability_is_strict_and_verifies_cache_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit_bad = tmp.path().join("explicit_bad");
        std::fs::create_dir_all(&explicit_bad).unwrap();
        let bundled = tmp.path().join("bundled");
        populate(&bundled.join(SUPER_RES_SUBDIR), b"bundled");
        let cache_hashes = populate(&tmp.path().join("cache").join(SUPER_RES_SUBDIR), b"cache");

        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(explicit_bad);
        c.bundled_dirs = vec![bundled];
        c.expected_hashes_override = Some(cache_hashes.clone());
        assert!(!is_super_res_model_available_locally(&c));
        assert!(resolve_super_res_model_dir(&c).is_err());

        c.explicit_dir = None;
        assert!(is_super_res_model_available_locally(&c));
        c.bundled_dirs = vec![tmp.path().join("no_bundled")];
        // A cache populated with non-pinned test payloads only counts with the
        // matching test override; tampered or empty cached files never count.
        assert!(is_super_res_model_available_locally(&c));
        c.expected_hashes_override = None;
        assert!(!is_super_res_model_available_locally(&c));
        c.expected_hashes_override = Some(cache_hashes);
        let cached_file = tmp
            .path()
            .join("cache")
            .join(SUPER_RES_SUBDIR)
            .join(SUPER_RES_FILE_NAME);
        let cached = std::fs::read(&cached_file).unwrap();
        std::fs::write(&cached_file, b"tampered").unwrap();
        assert!(!is_super_res_model_available_locally(&c));
        std::fs::write(&cached_file, b"").unwrap();
        assert!(!is_super_res_model_available_locally(&c));
        std::fs::write(&cached_file, cached).unwrap();
        assert!(is_super_res_model_available_locally(&c));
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
