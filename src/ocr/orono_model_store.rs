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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(test)]
use crate::ocr::model_store::ModelDownloadProgress;
use crate::ocr::model_store::{
    ENV_OCR_MODEL_DIR, ModelProgressFn, ModelStoreContext, OcrModelSource, build_http_agent,
    compute_file_sha256_hex, download_asset_with_progress, verify_optional_sha256_manifest,
};
use crate::{PdfukeiError, Result};

/// Environment variable overriding the Orono Tiny download base URL (mirrors and tests).
pub const ENV_ORONO_MODEL_BASE_URL: &str = "PDFUKEI_ORONO_MODEL_BASE_URL";

/// Immutable Hugging Face commit the pinned digests below were taken from.
pub const ORONO_HF_REVISION: &str = "c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Default download base URL: `{base}/{file_name}` resolves to a pinned asset.
pub const DEFAULT_ORONO_DOWNLOAD_BASE_URL: &str = "https://huggingface.co/Mori-kamiyama/orono-tiny/resolve/c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Subdirectory name used inside bundled, cache and explicit roots.
pub const ORONO_SUBDIR: &str = "orono-tiny";

/// Pinned Orono Tiny model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OronoAsset {
    pub file_name: &'static str,
    pub sha256_hex: &'static str,
}

/// The four files `OronoOcr::from_dir` requires, with the digests of [`ORONO_HF_REVISION`].
pub const ORONO_ASSETS: [OronoAsset; 4] = [
    OronoAsset {
        file_name: "koume_int8_light.onnx",
        sha256_hex: "a4ff316e1589d714961e9cab3c95c884ecc2a5765f5fad72c517ceaf92b6750e",
    },
    OronoAsset {
        file_name: "kibinago_v_int8.onnx",
        sha256_hex: "fbfe4b4e2830350772d9c169083cddb530f8343672651c5fde6d7fea45d0ef94",
    },
    OronoAsset {
        file_name: "kibinago_h_int8.onnx",
        sha256_hex: "f64c19aed6794bbdde06f903adea7f34d7ea82177d957d68275e6237f7ae7cb6",
    },
    OronoAsset {
        file_name: "vocab.json",
        sha256_hex: "14e1a00790f8665b46f05ed118340a22baa266490b63f48f75a1d9f311c4815e",
    },
];

/// Environment and filesystem inputs for Orono Tiny model resolution.
#[derive(Debug, Clone)]
pub struct OronoStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `file_name -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

impl OronoStoreContext {
    /// Construct from the OS environment, sharing directory and offline handling with PP-OCRv6.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        let common = ModelStoreContext::from_process_env(explicit_dir);
        let download_base_url = std::env::var(ENV_ORONO_MODEL_BASE_URL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ORONO_DOWNLOAD_BASE_URL.to_string());
        Self {
            explicit_dir: common.explicit_dir,
            env_dir: common.env_dir,
            bundled_dirs: common.bundled_dirs,
            cache_dir: common.cache_dir,
            download_base_url,
            allow_download: common.allow_download,
            expected_hashes_override: None,
        }
    }
}

/// Directory holding the four model files and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOronoModel {
    pub dir: PathBuf,
    pub source: OcrModelSource,
}

fn has_all_assets(dir: &Path) -> bool {
    ORONO_ASSETS.iter().all(|a| dir.join(a.file_name).is_file())
}

/// `root` itself, or `root/orono-tiny`, whichever holds the four files.
fn find_layout(root: &Path) -> Option<PathBuf> {
    if has_all_assets(root) {
        return Some(root.to_path_buf());
    }
    let sub = root.join(ORONO_SUBDIR);
    has_all_assets(&sub).then_some(sub)
}

fn validate_files(dir: &Path) -> Result<()> {
    for asset in &ORONO_ASSETS {
        let path = dir.join(asset.file_name);
        let meta = std::fs::metadata(&path).map_err(|e| {
            PdfukeiError::OcrModel(format!(
                "Missing required orono-tiny model file '{}': {e}",
                path.display()
            ))
        })?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(PdfukeiError::OcrModel(format!(
                "Model file '{}' is empty or not a regular file",
                path.display()
            )));
        }
    }
    Ok(())
}

fn validate_explicit_or_env_dir(root: &Path, label: &str) -> Result<PathBuf> {
    if !root.exists() {
        return Err(PdfukeiError::OcrModel(format!(
            "{label} directory '{}' does not exist",
            root.display()
        )));
    }
    if !root.is_dir() {
        return Err(PdfukeiError::OcrModel(format!(
            "{label} path '{}' is not a directory",
            root.display()
        )));
    }
    verify_optional_sha256_manifest(root)?;
    let dir = find_layout(root).ok_or_else(|| {
        let missing: Vec<&str> = ORONO_ASSETS
            .iter()
            .map(|a| a.file_name)
            .filter(|name| !root.join(name).is_file())
            .collect();
        PdfukeiError::OcrModel(format!(
            "{label} '{}' does not contain the orono-tiny model files (missing: {}), directly or under '{ORONO_SUBDIR}/'. For PP-OCRv6 models, pass --ocr-engine pp-ocrv6",
            root.display(),
            missing.join(", "),
        ))
    })?;
    validate_files(&dir)?;
    Ok(dir)
}

fn ensure_cached(
    cache_root: &Path,
    ctx: &OronoStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedOronoModel> {
    let dir = cache_root.join(ORONO_SUBDIR);
    let base_url = ctx.download_base_url.trim_end_matches('/');
    let mut agent: Option<ureq::Agent> = None;

    for (file_index, asset) in ORONO_ASSETS.iter().enumerate() {
        let expected_sha = ctx
            .expected_hashes_override
            .as_ref()
            .and_then(|m| m.get(asset.file_name).map(String::as_str))
            .unwrap_or(asset.sha256_hex);
        let target = dir.join(asset.file_name);

        if target.is_file()
            && let Ok(actual) = compute_file_sha256_hex(&target)
            && actual.eq_ignore_ascii_case(expected_sha)
        {
            continue;
        }

        if !ctx.allow_download {
            return Err(PdfukeiError::OcrModel(format!(
                "Cached OCR model file '{}' is missing or unverified and offline mode is active",
                target.display()
            )));
        }

        std::fs::create_dir_all(&dir).map_err(|e| {
            PdfukeiError::OcrModel(format!(
                "Failed to create model cache directory '{}': {e}",
                dir.display()
            ))
        })?;
        let http = agent.get_or_insert_with(|| build_http_agent(Duration::from_secs(120)));
        let url = format!("{base_url}/{}", asset.file_name);
        download_asset_with_progress(
            http,
            &url,
            &target,
            expected_sha,
            file_index,
            ORONO_ASSETS.len(),
            progress,
        )?;
    }

    validate_files(&dir)?;
    Ok(ResolvedOronoModel {
        dir,
        source: OcrModelSource::Cache,
    })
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
    if let Some(dir) = &ctx.explicit_dir {
        return Ok(ResolvedOronoModel {
            dir: validate_explicit_or_env_dir(dir, "--ocr-model-dir")?,
            source: OcrModelSource::ExplicitDir,
        });
    }
    if let Some(dir) = &ctx.env_dir {
        return Ok(ResolvedOronoModel {
            dir: validate_explicit_or_env_dir(dir, ENV_OCR_MODEL_DIR)?,
            source: OcrModelSource::EnvDir,
        });
    }
    for root in &ctx.bundled_dirs {
        if let Some(dir) = find_layout(root)
            && validate_files(&dir).is_ok()
            && verify_optional_sha256_manifest(&dir).is_ok()
        {
            return Ok(ResolvedOronoModel {
                dir,
                source: OcrModelSource::Bundled,
            });
        }
    }
    let cache_root = ctx.cache_dir.as_ref().ok_or_else(|| {
        PdfukeiError::OcrModel(
            "Could not determine OS cache directory; specify --ocr-model-dir explicitly"
                .to_string(),
        )
    })?;
    ensure_cached(cache_root, ctx, progress)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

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
        OronoStoreContext {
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
    fn missing_explicit_dir_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(tmp.path().join("nope"));
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("does not exist"), "{err}");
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

    /// Serve `<root>/<file>` for `GET /<file>`, handling at most `max_requests` connections.
    fn serve(
        root: PathBuf,
        max_requests: usize,
    ) -> (std::net::SocketAddr, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(max_requests) {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    break;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let name = path.trim_start_matches('/');
                match std::fs::read(root.join(name)) {
                    Ok(body) => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Err(_) => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        (addr, handle)
    }

    #[test]
    fn download_verifies_sha256_purges_on_mismatch_then_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let server_root = tmp.path().join("server");
        let valid = populate(&server_root, b"srv");
        // Case A fails on the first asset (1 request); case B downloads all four (4 requests).
        let (addr, handle) = serve(server_root, 5);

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
        let (addr, handle) = serve(server_root, 4);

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
