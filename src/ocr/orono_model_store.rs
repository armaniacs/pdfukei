//! Orono Tiny model resolution.
//!
//! Search priority mirrors [`super::model_store`]:
//! 1. Explicit `--ocr-model-dir` (strict: never falls back when specified and invalid).
//! 2. `PDFUKEI_OCR_MODEL_DIR` (strict).
//! 3. Bundled `ocr-models/orono-tiny` beside the executable.
//! 4. OS cache `ocr-models/orono-tiny`, downloading the four pinned assets on demand.
//!
//! A directory is accepted when it holds the four files directly or under an `orono-tiny/`
//! subdirectory. Explicit, env and bundled directories are not hashed here: `orono_tiny::OronoOcr`
//! verifies the pinned SHA-256 digests itself when it loads them.

use std::path::PathBuf;

#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use crate::PdfukeiError;
use crate::Result;
use crate::ocr::model_store::{
    ENV_OCR_MODEL_DIR, ENV_OCR_OFFLINE, ModelProgressFn, PinnedStoreContext, PinnedStoreDomain,
    PinnedStoreSpec, ResolvedPinnedModel, is_pinned_store_available_locally, resolve_pinned_store,
};
#[cfg(test)]
use crate::ocr::model_store::{
    ModelDownloadProgress, OcrModelSource, compute_file_sha256_hex, test_support::serve_files,
};

/// Environment variable overriding the Orono Tiny download base URL (mirrors and tests).
pub const ENV_ORONO_MODEL_BASE_URL: &str = "PDFUKEI_ORONO_MODEL_BASE_URL";

/// Immutable Hugging Face commit the pinned digests below were taken from.
pub const ORONO_HF_REVISION: &str = "c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Default download base URL: `{base}/{file_name}` resolves to a pinned asset.
pub const DEFAULT_ORONO_DOWNLOAD_BASE_URL: &str = "https://huggingface.co/Mori-kamiyama/orono-tiny/resolve/c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Subdirectory name used inside bundled, cache and explicit roots.
pub const ORONO_SUBDIR: &str = "orono-tiny";

/// Pinned Orono Tiny model file (shared descriptor; `repo_dir` is empty).
pub use crate::ocr::model_store::ModelAsset as OronoAsset;

/// The four files `OronoOcr::from_dir` requires, with the digests of [`ORONO_HF_REVISION`].
pub const ORONO_ASSETS: [OronoAsset; 4] = [
    OronoAsset {
        repo_dir: "",
        file_name: "koume_int8_light.onnx",
        sha256_hex: "a4ff316e1589d714961e9cab3c95c884ecc2a5765f5fad72c517ceaf92b6750e",
    },
    OronoAsset {
        repo_dir: "",
        file_name: "kibinago_v_int8.onnx",
        sha256_hex: "fbfe4b4e2830350772d9c169083cddb530f8343672651c5fde6d7fea45d0ef94",
    },
    OronoAsset {
        repo_dir: "",
        file_name: "kibinago_h_int8.onnx",
        sha256_hex: "f64c19aed6794bbdde06f903adea7f34d7ea82177d957d68275e6237f7ae7cb6",
    },
    OronoAsset {
        repo_dir: "",
        file_name: "vocab.json",
        sha256_hex: "14e1a00790f8665b46f05ed118340a22baa266490b63f48f75a1d9f311c4815e",
    },
];

const ORONO_STORE_SPEC: PinnedStoreSpec = PinnedStoreSpec {
    domain: PinnedStoreDomain::Ocr,
    flag: "--ocr-model-dir",
    env_dir: ENV_OCR_MODEL_DIR,
    env_base_url: ENV_ORONO_MODEL_BASE_URL,
    offline_envs: &[ENV_OCR_OFFLINE],
    root_subdir: "ocr-models",
    subdir: ORONO_SUBDIR,
    assets: &ORONO_ASSETS,
    default_base_url: DEFAULT_ORONO_DOWNLOAD_BASE_URL,
    verify_manifest_in_layout_on_explicit: false,
};

/// Environment and filesystem inputs for Orono Tiny model resolution.
#[derive(Debug, Clone)]
pub struct OronoStoreContext(PinnedStoreContext);

impl std::ops::Deref for OronoStoreContext {
    type Target = PinnedStoreContext;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for OronoStoreContext {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl OronoStoreContext {
    /// Construct the default resolution context from OS environment and executable path.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        Self(ORONO_STORE_SPEC.context_from_process_env(explicit_dir))
    }
}

/// Directory holding the four model files and where it came from.
pub type ResolvedOronoModel = ResolvedPinnedModel;

/// Whether the orono-tiny model is already present locally without downloading.
pub(crate) fn is_orono_model_available_locally(ctx: &OronoStoreContext) -> bool {
    is_pinned_store_available_locally(&ctx.0, ORONO_STORE_SPEC)
}

/// Resolve the directory to pass to `OronoOcr::from_dir`.
pub fn resolve_orono_model_dir(ctx: &OronoStoreContext) -> Result<ResolvedOronoModel> {
    resolve_orono_model_dir_with_progress(ctx, None)
}

/// [`resolve_orono_model_dir`] reporting download progress; cached files produce no notifications.
pub fn resolve_orono_model_dir_with_progress(
    ctx: &OronoStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedOronoModel> {
    resolve_pinned_store(&ctx.0, ORONO_STORE_SPEC, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write the four files with distinct payloads; return `file_name -> sha256`.
    fn populate(dir: &Path, tag: &[u8]) -> BTreeMap<String, String> {
        std::fs::create_dir_all(dir).unwrap();
        let mut hashes = BTreeMap::new();
        for asset in &ORONO_ASSETS {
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

    fn ctx(tmp: &Path) -> OronoStoreContext {
        OronoStoreContext(PinnedStoreContext {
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
    fn pinned_assets_are_the_four_files_orono_tiny_loads() {
        let names: Vec<_> = ORONO_ASSETS.iter().map(|a| a.file_name).collect();
        assert_eq!(
            names,
            [
                "koume_int8_light.onnx",
                "kibinago_v_int8.onnx",
                "kibinago_h_int8.onnx",
                "vocab.json"
            ]
        );
        for asset in &ORONO_ASSETS {
            assert_eq!(asset.sha256_hex.len(), 64, "{}", asset.file_name);
            assert!(asset.sha256_hex.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert!(DEFAULT_ORONO_DOWNLOAD_BASE_URL.ends_with(ORONO_HF_REVISION));
    }

    #[test]
    fn explicit_dir_accepts_flat_and_orono_tiny_subdir_layouts() {
        let tmp = tempfile::tempdir().unwrap();
        let flat = tmp.path().join("flat");
        populate(&flat, b"flat");
        let nested = tmp.path().join("nested");
        populate(&nested.join(ORONO_SUBDIR), b"nested");

        for (root, expected) in [(&flat, flat.clone()), (&nested, nested.join(ORONO_SUBDIR))] {
            let mut c = ctx(tmp.path());
            c.explicit_dir = Some(root.clone());
            let r = resolve_orono_model_dir(&c).unwrap();
            assert_eq!(r.source, OcrModelSource::ExplicitDir);
            assert_eq!(r.dir, expected);
        }
    }

    #[test]
    fn explicit_dir_failure_never_falls_back_to_bundled_or_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let broken = tmp.path().join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("vocab.json"), b"{}").unwrap();
        let bundled = tmp.path().join("bundled");
        populate(&bundled.join(ORONO_SUBDIR), b"bundled");

        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(broken);
        c.bundled_dirs = vec![bundled];
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)));
        let msg = err.to_string();
        assert!(msg.contains("--ocr-model-dir"), "{msg}");
        assert!(msg.contains("koume_int8_light.onnx"), "{msg}");
        assert!(msg.contains("--ocr-engine pp-ocrv6"), "{msg}");
    }

    #[test]
    fn explicit_dir_sha256sums_mismatch_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bad");
        populate(&dir, b"payload");
        std::fs::write(
            dir.join("SHA256SUMS"),
            "0000000000000000000000000000000000000000000000000000000000000000  vocab.json\n",
        )
        .unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(dir);
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
    }

    #[test]
    fn explicit_dir_sha256sums_rejects_parent_dir_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.txt");
        std::fs::write(&outside, b"orono-outside-secret").unwrap();
        let outside_hex = compute_file_sha256_hex(&outside).unwrap();

        let dir = tmp.path().join("model");
        populate(&dir, b"payload");
        std::fs::write(
            dir.join("SHA256SUMS"),
            format!("{outside_hex}  ../outside.txt\n"),
        )
        .unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(dir);
        let err = resolve_orono_model_dir(&c).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid path"), "{msg}");
        assert!(
            !msg.to_ascii_lowercase().contains(&outside_hex),
            "outside hash leaked: {msg}"
        );
    }

    #[test]
    fn missing_explicit_dir_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(tmp.path().join("nope"));
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("does not exist"), "{err}");
    }

    #[test]
    fn pinned_error_messages_keep_domain_and_wording() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no_such_model");
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(missing.clone());
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            format!(
                "OCR model error: --ocr-model-dir directory '{}' does not exist",
                missing.display()
            )
        );

        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        c.explicit_dir = Some(empty.clone());
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)), "{err:?}");
        let msg = err.to_string();
        for token in [
            "--ocr-model-dir",
            "does not contain the orono-tiny model files",
            "missing: koume_int8_light.onnx, kibinago_v_int8.onnx, kibinago_h_int8.onnx, vocab.json",
            "directly or under 'orono-tiny/'",
            "For PP-OCRv6 models, pass --ocr-engine pp-ocrv6",
        ] {
            assert!(msg.contains(token), "missing {token:?}: {msg}");
        }

        let err = resolve_orono_model_dir(&ctx(tmp.path())).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)), "{err:?}");
        let target = tmp
            .path()
            .join("cache")
            .join(ORONO_SUBDIR)
            .join("koume_int8_light.onnx");
        assert_eq!(
            err.to_string(),
            format!(
                "OCR model error: Cached OCR model file '{}' is missing or unverified and offline mode is active",
                target.display()
            )
        );
    }

    #[test]
    fn priority_explicit_over_env_over_bundled_over_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let env = tmp.path().join("env");
        let bundled = tmp.path().join("bundled");
        populate(&explicit, b"explicit");
        populate(&env, b"env");
        populate(&bundled.join(ORONO_SUBDIR), b"bundled");
        let cache_hashes = populate(&tmp.path().join("cache").join(ORONO_SUBDIR), b"cache");

        let mut c = ctx(tmp.path());
        c.expected_hashes_override = Some(cache_hashes);
        c.explicit_dir = Some(explicit.clone());
        c.env_dir = Some(env.clone());
        c.bundled_dirs = vec![bundled.clone()];
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::ExplicitDir);

        c.explicit_dir = None;
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::EnvDir);
        assert_eq!(r.dir, env);

        c.env_dir = None;
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Bundled);
        assert_eq!(r.dir, bundled.join(ORONO_SUBDIR));

        c.bundled_dirs = vec![tmp.path().join("no_bundled")];
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        assert_eq!(r.dir, tmp.path().join("cache").join(ORONO_SUBDIR));
    }

    #[test]
    fn offline_mode_rejects_unverified_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let c = ctx(tmp.path());
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("offline mode is active"), "{err}");
    }

    #[test]
    fn download_verifies_sha256_purges_on_mismatch_then_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let server_root = tmp.path().join("server");
        let valid = populate(&server_root, b"srv");
        // Case A fails on the first asset (1 request); case B downloads all four (4 requests).
        let (addr, handle) = serve_files(server_root, 5);

        // Case A: a wrong expected digest fails and leaves nothing behind.
        let bad_cache = tmp.path().join("bad_cache");
        let mut wrong = valid.clone();
        wrong.insert("koume_int8_light.onnx".to_string(), "f".repeat(64));
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(bad_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(wrong);
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(
            err.to_string().contains("SHA-256 verification failed"),
            "{err}"
        );
        let leftovers: Vec<_> = std::fs::read_dir(bad_cache.join(ORONO_SUBDIR))
            .map(|rd| rd.filter_map(|e| e.ok()).collect())
            .unwrap_or_default();
        assert!(
            leftovers.is_empty(),
            "no .part or final file may remain: {leftovers:?}"
        );

        // Case B: valid digests download and verify all four files.
        let good_cache = tmp.path().join("good_cache");
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(good_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(valid);
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        for asset in &ORONO_ASSETS {
            assert!(r.dir.join(asset.file_name).is_file(), "{}", asset.file_name);
        }
        handle.join().expect("test HTTP server thread panicked");
    }

    #[test]
    fn local_availability_matches_resolver_rules_and_keeps_explicit_env_strict() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = ctx(tmp.path());
        assert!(!is_orono_model_available_locally(&c));

        // Valid explicit dir wins.
        let explicit = tmp.path().join("explicit");
        populate(&explicit, b"explicit");
        c.explicit_dir = Some(explicit);
        assert!(is_orono_model_available_locally(&c));
        assert!(resolve_orono_model_dir(&c).is_ok());

        // Invalid explicit dir must NOT fall through to bundled or cache.
        let broken = tmp.path().join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("vocab.json"), b"{}").unwrap();
        let bundled = tmp.path().join("bundled");
        populate(&bundled.join(ORONO_SUBDIR), b"bundled");
        let cache_hashes = populate(&tmp.path().join("cache").join(ORONO_SUBDIR), b"cache");
        c.explicit_dir = Some(broken.clone());
        c.bundled_dirs = vec![bundled.clone()];
        c.env_dir = Some(tmp.path().join("env"));
        c.expected_hashes_override = Some(cache_hashes.clone());
        assert!(!is_orono_model_available_locally(&c));
        assert!(resolve_orono_model_dir(&c).is_err());

        // Invalid env dir is strict too (never falls back to bundled/cache).
        c.explicit_dir = None;
        assert!(!is_orono_model_available_locally(&c));
        let env = tmp.path().join("env");
        c.env_dir = Some(env);
        assert!(!is_orono_model_available_locally(&c));

        // Bundled candidate works, but empty files or a bad manifest invalidate it.
        c.env_dir = None;
        let cache_dir = c.cache_dir.take();
        assert!(is_orono_model_available_locally(&c));
        let bundled_model = bundled.join(ORONO_SUBDIR);
        let first = bundled_model.join(ORONO_ASSETS[0].file_name);
        let original = std::fs::read(&first).unwrap();
        std::fs::write(&first, b"").unwrap();
        assert!(!is_orono_model_available_locally(&c));
        std::fs::write(&first, &original).unwrap();
        std::fs::write(
            bundled_model.join("SHA256SUMS"),
            "0000000000000000000000000000000000000000000000000000000000000000  vocab.json\n",
        )
        .unwrap();
        assert!(!is_orono_model_available_locally(&c));
        std::fs::remove_file(bundled_model.join("SHA256SUMS")).unwrap();
        assert!(is_orono_model_available_locally(&c));

        // Cache requires every asset to match the expected SHA-256 (or test override).
        c.cache_dir = cache_dir;
        c.bundled_dirs = vec![tmp.path().join("no_bundled")];
        assert!(is_orono_model_available_locally(&c));
        c.expected_hashes_override = None;
        assert!(!is_orono_model_available_locally(&c));
        c.expected_hashes_override = Some(cache_hashes);
        let cache_file = tmp
            .path()
            .join("cache")
            .join(ORONO_SUBDIR)
            .join(ORONO_ASSETS[0].file_name);
        let cached = std::fs::read(&cache_file).unwrap();
        std::fs::write(&cache_file, b"tampered").unwrap();
        assert!(!is_orono_model_available_locally(&c));
        std::fs::write(&cache_file, b"").unwrap();
        assert!(!is_orono_model_available_locally(&c));
        std::fs::write(&cache_file, cached).unwrap();
        assert!(is_orono_model_available_locally(&c));
    }

    /// Guards against the digests above drifting from those the pinned crate verifies.
    #[test]
    fn pinned_crate_rejects_files_with_unexpected_digest_using_our_detector_digest() {
        let tmp = tempfile::tempdir().unwrap();
        populate(tmp.path(), b"dummy");
        let err =
            match orono_tiny::OronoOcr::from_dir(tmp.path(), orono_tiny::OronoConfig::default()) {
                Ok(_) => panic!("dummy files must not load"),
                Err(e) => e,
            };
        match err {
            orono_tiny::OronoError::ChecksumMismatch { expected, .. } => {
                assert_eq!(expected, ORONO_ASSETS[0].sha256_hex);
            }
            other => panic!("expected ChecksumMismatch, got {other:?}"),
        }
    }

    #[test]
    fn verified_cache_is_reused_without_network() {
        let tmp = tempfile::tempdir().unwrap();
        let hashes = populate(&tmp.path().join("cache").join(ORONO_SUBDIR), b"cached");
        let mut c = ctx(tmp.path());
        c.expected_hashes_override = Some(hashes);
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
    }

    #[test]
    fn download_reports_progress_per_file_and_cache_hit_is_silent() {
        let tmp = tempfile::tempdir().unwrap();
        let server_root = tmp.path().join("server");
        let valid = populate(&server_root, b"srv");
        let (addr, handle) = serve_files(server_root, 4);

        let mut c = ctx(tmp.path());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(valid);

        let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
        let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
        resolve_orono_model_dir_with_progress(&c, Some(&cb)).unwrap();
        handle.join().unwrap();

        let got = events.borrow().clone();
        for (idx, asset) in ORONO_ASSETS.iter().enumerate() {
            let per_file: Vec<_> = got.iter().filter(|p| p.file_index == idx).collect();
            assert!(per_file.len() >= 2, "{}: {per_file:?}", asset.file_name);
            assert!(per_file.iter().all(|p| p.file_count == 4));
            assert!(per_file.iter().all(|p| p.file_name == asset.file_name));
            assert_eq!(per_file.first().unwrap().bytes_done, 0);
            let last = per_file.last().unwrap();
            assert_eq!(Some(last.bytes_done), last.bytes_total);
            assert!(
                per_file
                    .windows(2)
                    .all(|w| w[0].bytes_done <= w[1].bytes_done)
            );
        }

        events.borrow_mut().clear();
        c.download_base_url = "http://127.0.0.1:9".to_string();
        resolve_orono_model_dir_with_progress(&c, Some(&cb)).unwrap();
        assert!(events.borrow().is_empty());
    }
}
