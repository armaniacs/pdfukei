//! Three-tier PP-OCRv6 model resolution and SHA-256 verified on-demand caching.
//!
//! Search priority:
//! 1. Explicit `--ocr-model-dir` (or `PDFUKEI_OCR_MODEL_DIR` environment variable).
//!    Never falls back to bundled/cache or network when explicitly specified and invalid.
//! 2. Bundled `ocr-models` directory beside the executable (e.g. macOS `.app/Contents/Resources/ocr-models`
//!    or Windows `ocr-models` beside `pdfukei-gui.exe`).
//! 3. OS standard user cache directory, downloading official PP-OCRv6 ONNX assets on demand
//!    to a temporary `.part` file, verifying SHA-256 digests, and atomically renaming.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::net::build_http_agent;
use crate::{PdfukeiError, Result};

/// Domain-neutral error for shared model-store validation, hashing, and download helpers.
///
/// Each store converts it once at its owning boundary into domain-specific
/// [`PdfukeiError`] variants while keeping the exact user-facing message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedStoreError(String);

impl SharedStoreError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    fn into_message(self) -> String {
        self.0
    }
}

impl fmt::Display for SharedStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub(crate) type SharedResult<T> = std::result::Result<T, SharedStoreError>;

/// Default Hugging Face organization base URL hosting official PaddleOCR ONNX exports.
pub const DEFAULT_MODEL_DOWNLOAD_BASE_URL: &str = "https://huggingface.co/PaddlePaddle";

/// Environment variable overriding `--ocr-model-dir` when the CLI flag is omitted.
pub const ENV_OCR_MODEL_DIR: &str = "PDFUKEI_OCR_MODEL_DIR";

/// Environment variable overriding the model download base URL (useful for mirrors/tests).
pub const ENV_OCR_MODEL_BASE_URL: &str = "PDFUKEI_OCR_MODEL_BASE_URL";

/// Environment variable disabling on-demand model downloads when set to `"1"` or `"true"`.
pub const ENV_OCR_OFFLINE: &str = "PDFUKEI_OCR_OFFLINE";

/// Supported PP-OCRv6 Japanese-capable model size variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OcrModelVariant {
    /// `PP-OCRv6_small_{det,rec}_onnx` (~31 MB total; faster lightweight model).
    Small,
    /// `PP-OCRv6_medium_{det,rec}_onnx` (~139 MB total; default higher Japanese accuracy).
    #[default]
    Medium,
}

impl OcrModelVariant {
    /// Stable lowercase identifier (`"small"` or `"medium"`).
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
        }
    }

    /// Official Hugging Face detection repository directory name.
    pub fn official_det_dir_name(self) -> &'static str {
        match self {
            Self::Small => "PP-OCRv6_small_det_onnx",
            Self::Medium => "PP-OCRv6_medium_det_onnx",
        }
    }

    /// Official Hugging Face recognition repository directory name.
    pub fn official_rec_dir_name(self) -> &'static str {
        match self {
            Self::Small => "PP-OCRv6_small_rec_onnx",
            Self::Medium => "PP-OCRv6_medium_rec_onnx",
        }
    }

    /// Pinned official Hugging Face assets and SHA-256 digests for this model variant.
    pub fn official_assets(self) -> &'static [OfficialModelAsset; 4] {
        match self {
            Self::Small => &SMALL_OFFICIAL_ASSETS,
            Self::Medium => &MEDIUM_OFFICIAL_ASSETS,
        }
    }
}

impl fmt::Display for OcrModelVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_code())
    }
}

impl FromStr for OcrModelVariant {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "small" => Ok(Self::Small),
            "medium" => Ok(Self::Medium),
            other => Err(PdfukeiError::InvalidOcrModel(other.to_string())),
        }
    }
}

/// Where the active OCR model files were resolved from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrModelSource {
    /// Explicit `--ocr-model-dir` flag / option.
    ExplicitDir,
    /// `PDFUKEI_OCR_MODEL_DIR` environment variable.
    EnvDir,
    /// Application-bundled `ocr-models` directory relative to the executable.
    Bundled,
    /// OS standard user cache directory (reused or downloaded on demand).
    Cache,
    /// Injected custom [`super::OcrBackend`] implementation.
    CustomBackend,
}

impl OcrModelSource {
    /// Stable machine-readable source code for JSON output.
    pub fn as_code(self) -> &'static str {
        match self {
            Self::ExplicitDir => "explicit_dir",
            Self::EnvDir => "env_dir",
            Self::Bundled => "bundled",
            Self::Cache => "cache",
            Self::CustomBackend => "custom_backend",
        }
    }
}

/// Pinned model file metadata shared by PP-OCRv6 and orono-tiny.
///
/// `repo_dir` is the directory relative to the model root; it is empty when the
/// store places every file directly in the root (orono-tiny).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelAsset {
    pub repo_dir: &'static str,
    pub file_name: &'static str,
    pub sha256_hex: &'static str,
}

/// PP-OCRv6 asset metadata alias kept for the existing public API.
pub type OfficialModelAsset = ModelAsset;

impl ModelAsset {
    /// Path relative to the model root using `/` separators (also the test override key).
    pub(crate) fn relative_path(&self) -> String {
        if self.repo_dir.is_empty() {
            self.file_name.to_string()
        } else {
            format!("{}/{}", self.repo_dir, self.file_name)
        }
    }

    /// Destination path of this asset under `root`.
    pub(crate) fn target_path(&self, root: &Path) -> PathBuf {
        if self.repo_dir.is_empty() {
            root.join(self.file_name)
        } else {
            root.join(self.repo_dir).join(self.file_name)
        }
    }

    /// Expected SHA-256 digest, preferring a hermetic test override keyed by relative path.
    pub(crate) fn expected_sha256<'a>(
        &'a self,
        expected_hashes_override: Option<&'a BTreeMap<String, String>>,
    ) -> &'a str {
        expected_hashes_override
            .and_then(|m| m.get(&self.relative_path()))
            .map(String::as_str)
            .unwrap_or(self.sha256_hex)
    }
}

const SMALL_OFFICIAL_ASSETS: [OfficialModelAsset; 4] = [
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_small_det_onnx",
        file_name: "inference.onnx",
        sha256_hex: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_small_det_onnx",
        file_name: "inference.yml",
        sha256_hex: "193f435274bf9f0b5f71a929bbfbcf148282df7e633b34e7c373e8f44741b516",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_small_rec_onnx",
        file_name: "inference.onnx",
        sha256_hex: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_small_rec_onnx",
        file_name: "inference.yml",
        sha256_hex: "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1",
    },
];

const MEDIUM_OFFICIAL_ASSETS: [OfficialModelAsset; 4] = [
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_medium_det_onnx",
        file_name: "inference.onnx",
        sha256_hex: "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_medium_det_onnx",
        file_name: "inference.yml",
        sha256_hex: "7298d5ead546584af2504d03355f881ac7a7bc0eb1e282d3e159277c1d0af871",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_medium_rec_onnx",
        file_name: "inference.onnx",
        sha256_hex: "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
    },
    OfficialModelAsset {
        repo_dir: "PP-OCRv6_medium_rec_onnx",
        file_name: "inference.yml",
        sha256_hex: "991b700facf5b50a7de193468207d5f4255b538dde0d312ae3b7c7a9b6873129",
    },
];

/// Validated `det` and `rec` directories ready to feed into `pure_onnx_ocr::OcrEngineBuilder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelPaths {
    pub variant: OcrModelVariant,
    pub source: OcrModelSource,
    pub det_dir: PathBuf,
    pub rec_dir: PathBuf,
}

/// Environment and filesystem inputs for deterministic 3-tier model resolution.
#[derive(Debug, Clone)]
pub struct ModelStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `<repo_dir>/<file_name> -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

/// Raw process-environment defaults shared by every model store context builder.
#[derive(Debug, Clone)]
struct ProcessEnvDefaults {
    env_dir: Option<PathBuf>,
    bundled_dirs: Vec<PathBuf>,
    cache_dir: Option<PathBuf>,
    download_base_url: String,
    allow_download: bool,
}

/// Single truthiness interpretation for offline-style environment variables.
fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Single env construction path for [`ModelStoreContext`] and [`PinnedStoreContext`].
fn process_env_defaults(
    env_dir_var: &str,
    env_base_url_var: &str,
    offline_envs: &[&str],
    default_base_url: &str,
    root_subdir: &str,
) -> ProcessEnvDefaults {
    let env_dir = std::env::var_os(env_dir_var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let download_base_url = std::env::var(env_base_url_var)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_base_url.to_string());
    let offline = offline_envs.iter().any(|name| env_is_truthy(name));
    ProcessEnvDefaults {
        env_dir,
        bundled_dirs: default_bundled_candidate_dirs_in(root_subdir),
        cache_dir: default_os_cache_dir_in(root_subdir),
        download_base_url,
        allow_download: !offline,
    }
}

impl ModelStoreContext {
    /// Construct the default runtime resolution context from OS environment and executable path.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        let defaults = process_env_defaults(
            ENV_OCR_MODEL_DIR,
            ENV_OCR_MODEL_BASE_URL,
            &[ENV_OCR_OFFLINE],
            DEFAULT_MODEL_DOWNLOAD_BASE_URL,
            "ocr-models",
        );

        Self {
            explicit_dir,
            env_dir: defaults.env_dir,
            bundled_dirs: defaults.bundled_dirs,
            cache_dir: defaults.cache_dir,
            download_base_url: defaults.download_base_url,
            allow_download: defaults.allow_download,
            expected_hashes_override: None,
        }
    }
}

/// Candidate bundled `ocr-models` directories relative to the running executable.
pub fn default_bundled_candidate_dirs() -> Vec<PathBuf> {
    default_bundled_candidate_dirs_in("ocr-models")
}

/// Candidate bundled `<root_subdir>` directories relative to the running executable.
pub(crate) fn default_bundled_candidate_dirs_in(root_subdir: &str) -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    bundled_candidate_dirs_for_exe_in(&exe, root_subdir)
}

/// Pure helper computing bundled `ocr-models` candidate directories for a given executable path.
pub fn bundled_candidate_dirs_for_exe(exe_path: &Path) -> Vec<PathBuf> {
    bundled_candidate_dirs_for_exe_in(exe_path, "ocr-models")
}

/// Pure helper computing bundled `<root_subdir>` candidate directories for a given executable path.
pub(crate) fn bundled_candidate_dirs_for_exe_in(
    exe_path: &Path,
    root_subdir: &str,
) -> Vec<PathBuf> {
    let Some(exe_dir) = exe_path.parent() else {
        return Vec::new();
    };
    let mut dirs = vec![
        exe_dir.join(root_subdir),
        exe_dir.join("resources").join(root_subdir),
    ];
    // macOS `.app/Contents/MacOS/<bin>` -> `.app/Contents/Resources/<root_subdir>`
    if let Some(contents_dir) = exe_dir.parent() {
        dirs.push(contents_dir.join("Resources").join(root_subdir));
        dirs.push(
            contents_dir
                .join("Resources")
                .join("resources")
                .join(root_subdir),
        );
    }
    dirs
}

/// Default OS user cache directory for `pdfukei` OCR models.
pub fn default_os_cache_dir() -> Option<PathBuf> {
    default_os_cache_dir_in("ocr-models")
}

/// Default OS user cache directory under `pdfukei/<root_subdir>`.
pub(crate) fn default_os_cache_dir_in(root_subdir: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("pdfukei").join(root_subdir));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Caches")
                    .join("pdfukei")
                    .join(root_subdir)
            })
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(local).join("pdfukei").join(root_subdir));
        }
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(|p| {
                PathBuf::from(p)
                    .join("AppData")
                    .join("Local")
                    .join("pdfukei")
                    .join(root_subdir)
            })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("pdfukei").join(root_subdir));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join(".cache")
                    .join("pdfukei")
                    .join(root_subdir)
            })
    }
}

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
fn checked_download_total(current: u64, incoming: usize, max_bytes: u64) -> Option<u64> {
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

/// Shared tier order: explicit dir -> env dir -> bundled dirs -> OS cache.
///
/// Explicit/env failures propagate (strict: never fall back); bundled
/// candidates are tried in order and skipped when invalid.
pub(crate) fn resolve_tiered_source<T>(
    explicit_dir: Option<&Path>,
    env_dir: Option<&Path>,
    bundled_dirs: &[PathBuf],
    cache_dir: Option<&Path>,
    resolve_explicit: impl FnMut(&Path, &str) -> Result<T>,
    resolve_bundled: impl FnMut(&Path) -> Option<T>,
    resolve_cache: impl FnOnce(&Path) -> Result<T>,
) -> Result<(T, OcrModelSource)> {
    resolve_tiered_source_labeled(
        explicit_dir,
        env_dir,
        bundled_dirs,
        cache_dir,
        "--ocr-model-dir",
        ENV_OCR_MODEL_DIR,
        resolve_explicit,
        resolve_bundled,
        resolve_cache,
        || {
            PdfukeiError::OcrModel(
                "Could not determine OS cache directory; specify --ocr-model-dir explicitly"
                    .to_string(),
            )
        },
    )
}

/// Parameterized variant of [`resolve_tiered_source`] allowing custom flag/env labels and error type.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_tiered_source_labeled<T>(
    explicit_dir: Option<&Path>,
    env_dir: Option<&Path>,
    bundled_dirs: &[PathBuf],
    cache_dir: Option<&Path>,
    explicit_label: &str,
    env_label: &str,
    mut resolve_explicit: impl FnMut(&Path, &str) -> Result<T>,
    mut resolve_bundled: impl FnMut(&Path) -> Option<T>,
    resolve_cache: impl FnOnce(&Path) -> Result<T>,
    missing_cache_err: impl FnOnce() -> PdfukeiError,
) -> Result<(T, OcrModelSource)> {
    if let Some(dir) = explicit_dir {
        return Ok((
            resolve_explicit(dir, explicit_label)?,
            OcrModelSource::ExplicitDir,
        ));
    }
    if let Some(dir) = env_dir {
        return Ok((resolve_explicit(dir, env_label)?, OcrModelSource::EnvDir));
    }
    for bundled_root in bundled_dirs {
        if let Some(value) = resolve_bundled(bundled_root) {
            return Ok((value, OcrModelSource::Bundled));
        }
    }
    let cache_root = cache_dir.ok_or_else(missing_cache_err)?;
    Ok((resolve_cache(cache_root)?, OcrModelSource::Cache))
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
fn ensure_cached_assets_impl(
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
    let missing_error = |path: &Path| {
        SharedStoreError::new(format!(
            "Cached OCR model file '{}' is missing or unverified and offline mode is active",
            path.display()
        ))
    };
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

/// Domain-specific error family and wording for a pinned single-root model store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinnedStoreDomain {
    Ocr,
    SuperRes,
}

impl PinnedStoreDomain {
    fn error(self, message: String) -> PdfukeiError {
        match self {
            Self::Ocr => PdfukeiError::OcrModel(message),
            Self::SuperRes => PdfukeiError::SuperResModel(message),
        }
    }

    /// Single boundary conversion from domain-neutral shared errors to this store's error type.
    fn shared_error(self, err: SharedStoreError) -> PdfukeiError {
        self.error(err.into_message())
    }

    fn cached_missing_message(self, target_path: &Path) -> String {
        match self {
            Self::Ocr => format!(
                "Cached OCR model file '{}' is missing or unverified and offline mode is active",
                target_path.display()
            ),
            Self::SuperRes => format!(
                "Cached super-resolution model file '{}' is missing or unverified and offline mode is active",
                target_path.display()
            ),
        }
    }
}

/// Specification for a model store with pinned assets under a single root/subdir layout.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PinnedStoreSpec {
    pub(crate) domain: PinnedStoreDomain,
    pub(crate) flag: &'static str,
    pub(crate) env_dir: &'static str,
    pub(crate) env_base_url: &'static str,
    pub(crate) offline_envs: &'static [&'static str],
    pub(crate) root_subdir: &'static str,
    pub(crate) subdir: &'static str,
    pub(crate) assets: &'static [ModelAsset],
    pub(crate) default_base_url: &'static str,
    /// Whether explicit/env directories must also verify a manifest inside the resolved layout subdir.
    pub(crate) verify_manifest_in_layout_on_explicit: bool,
}

/// Environment and filesystem inputs shared by pinned single-root model stores.
#[derive(Debug, Clone)]
pub struct PinnedStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `file_name -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

/// Directory holding a pinned model's files and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPinnedModel {
    pub dir: PathBuf,
    pub source: OcrModelSource,
}

impl PinnedStoreSpec {
    pub(crate) fn context_from_process_env(
        self,
        explicit_dir: Option<PathBuf>,
    ) -> PinnedStoreContext {
        let defaults = process_env_defaults(
            self.env_dir,
            self.env_base_url,
            self.offline_envs,
            self.default_base_url,
            self.root_subdir,
        );
        PinnedStoreContext {
            explicit_dir,
            env_dir: defaults.env_dir,
            bundled_dirs: defaults.bundled_dirs,
            cache_dir: defaults.cache_dir,
            download_base_url: defaults.download_base_url,
            allow_download: defaults.allow_download,
            expected_hashes_override: None,
        }
    }

    fn has_all_assets(self, dir: &Path) -> bool {
        assets_present_in_dir(dir, self.assets)
    }

    /// `root` itself, or `root/<subdir>`, whichever holds the pinned files.
    fn find_layout(self, root: &Path) -> Option<PathBuf> {
        if self.has_all_assets(root) {
            return Some(root.to_path_buf());
        }
        let sub = root.join(self.subdir);
        self.has_all_assets(&sub).then_some(sub)
    }

    fn validate_files_shared(self, dir: &Path) -> SharedResult<()> {
        validate_nonempty_files(
            dir,
            self.assets.iter().map(|asset| asset.file_name),
            self.subdir,
        )
    }

    fn missing_layout_message(self, root: &Path, label: &str) -> String {
        match self.domain {
            PinnedStoreDomain::Ocr => {
                let missing: Vec<&str> = self
                    .assets
                    .iter()
                    .map(|a| a.file_name)
                    .filter(|name| !root.join(name).is_file())
                    .collect();
                format!(
                    "{label} '{}' does not contain the orono-tiny model files (missing: {}), directly or under '{}/'. For PP-OCRv6 models, pass --ocr-engine pp-ocrv6",
                    root.display(),
                    missing.join(", "),
                    self.subdir,
                )
            }
            PinnedStoreDomain::SuperRes => format!(
                "{label} '{}' does not contain '{}', directly or under '{}/'",
                root.display(),
                self.assets.first().map_or("model", |a| a.file_name),
                self.subdir,
            ),
        }
    }

    fn validate_explicit_or_env_dir_shared(
        self,
        root: &Path,
        label: &str,
    ) -> SharedResult<PathBuf> {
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
        verify_optional_sha256_manifest(root)?;
        let dir = self
            .find_layout(root)
            .ok_or_else(|| SharedStoreError::new(self.missing_layout_message(root, label)))?;
        self.validate_files_shared(&dir)?;
        if self.verify_manifest_in_layout_on_explicit {
            verify_optional_sha256_manifest(&dir)?;
        }
        Ok(dir)
    }

    fn validate_explicit_or_env_dir(self, root: &Path, label: &str) -> Result<PathBuf> {
        self.validate_explicit_or_env_dir_shared(root, label)
            .map_err(|e| self.domain.shared_error(e))
    }

    /// Whether `root` is acceptable as a bundled (non-strict) candidate: layout,
    /// non-empty files, and any optional checksum manifest must validate.
    fn valid_bundled_layout(self, root: &Path) -> Option<PathBuf> {
        let dir = self.find_layout(root)?;
        (self.validate_files_shared(&dir).is_ok() && verify_optional_sha256_manifest(&dir).is_ok())
            .then_some(dir)
    }

    fn bundled_root_is_valid(self, root: &Path) -> bool {
        self.valid_bundled_layout(root).is_some()
    }

    /// Whether the OS cache already holds every pinned asset with its expected SHA-256.
    fn cached_assets_are_verified(self, ctx: &PinnedStoreContext) -> bool {
        let Some(root) = ctx.cache_dir.as_deref() else {
            return false;
        };
        let dir = root.join(self.subdir);
        if self.validate_files_shared(&dir).is_err() {
            return false;
        }
        self.assets.iter().all(|asset| {
            compute_file_sha256_hex_shared(&asset.target_path(&dir))
                .map(|actual| {
                    actual.eq_ignore_ascii_case(
                        asset.expected_sha256(ctx.expected_hashes_override.as_ref()),
                    )
                })
                .unwrap_or(false)
        })
    }

    fn ensure_cached(
        self,
        cache_root: &Path,
        ctx: &PinnedStoreContext,
        progress: Option<ModelProgressFn<'_>>,
    ) -> Result<PathBuf> {
        let dir = cache_root.join(self.subdir);
        let missing_error =
            |path: &Path| SharedStoreError::new(self.domain.cached_missing_message(path));
        let mut asset_url =
            |base_url: &str, asset: &ModelAsset| format!("{base_url}/{}", asset.file_name);
        let result = (|| -> SharedResult<PathBuf> {
            ensure_cached_assets_impl(
                &dir,
                &ctx.download_base_url,
                self.assets,
                ctx.allow_download,
                ctx.expected_hashes_override.as_ref(),
                progress,
                &mut asset_url,
                &missing_error,
            )?;
            self.validate_files_shared(&dir)?;
            Ok(dir)
        })();
        result.map_err(|e| self.domain.shared_error(e))
    }
}

/// Resolve a pinned single-root model store with the shared 4-tier priority and caching rules.
pub(crate) fn resolve_pinned_store(
    ctx: &PinnedStoreContext,
    spec: PinnedStoreSpec,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedPinnedModel> {
    let (dir, source) = resolve_tiered_source_labeled(
        ctx.explicit_dir.as_deref(),
        ctx.env_dir.as_deref(),
        &ctx.bundled_dirs,
        ctx.cache_dir.as_deref(),
        spec.flag,
        spec.env_dir,
        |root, label| spec.validate_explicit_or_env_dir(root, label),
        |root| spec.valid_bundled_layout(root),
        |cache_root| spec.ensure_cached(cache_root, ctx, progress),
        || {
            spec.domain.error(format!(
                "Could not determine OS cache directory; specify {} explicitly",
                spec.flag
            ))
        },
    )?;
    Ok(ResolvedPinnedModel { dir, source })
}

/// Whether a pinned model is already present locally without downloading.
///
/// Mirrors [`resolve_pinned_store`] precedence and validation exactly: explicit
/// and env directories are strict (an invalid one never falls back), bundled
/// candidates are skipped when invalid, and the cache must hold every pinned
/// asset with its expected SHA-256.
pub(crate) fn is_pinned_store_available_locally(
    ctx: &PinnedStoreContext,
    spec: PinnedStoreSpec,
) -> bool {
    if ctx.explicit_dir.is_some() {
        return ctx
            .explicit_dir
            .as_deref()
            .is_some_and(|root| spec.validate_explicit_or_env_dir(root, spec.flag).is_ok());
    }
    if ctx.env_dir.is_some() {
        return ctx.env_dir.as_deref().is_some_and(|root| {
            spec.validate_explicit_or_env_dir(root, spec.env_dir)
                .is_ok()
        });
    }
    if ctx
        .bundled_dirs
        .iter()
        .any(|root| spec.bundled_root_is_valid(root))
    {
        return true;
    }
    spec.cached_assets_are_verified(ctx)
}

/// Resolve PP-OCRv6 `det` and `rec` model directories following the strict 3-tier order.
pub fn resolve_model_paths(
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
) -> Result<ResolvedModelPaths> {
    resolve_model_paths_with_progress(variant, ctx, None)
}

/// [`resolve_model_paths`] reporting download progress; cached files produce no notifications.
pub fn resolve_model_paths_with_progress(
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<ResolvedModelPaths> {
    let ((det_dir, rec_dir), source) = resolve_tiered_source(
        ctx.explicit_dir.as_deref(),
        ctx.env_dir.as_deref(),
        &ctx.bundled_dirs,
        ctx.cache_dir.as_deref(),
        |root, label| validate_explicit_or_env_dir(root, variant, label),
        |bundled_root| pp_ocr_bundled_layout_if_valid(bundled_root, variant),
        |cache_root| ensure_cached_official_model(cache_root, variant, ctx, progress),
    )?;
    Ok(ResolvedModelPaths {
        variant,
        source,
        det_dir,
        rec_dir,
    })
}

fn validate_explicit_or_env_dir_shared(
    root: &Path,
    variant: OcrModelVariant,
    label: &str,
) -> SharedResult<(PathBuf, PathBuf)> {
    ensure_explicit_dir_root_shared(root, label)?;

    let (det_dir, rec_dir) = find_variant_layout_in_root(root, variant, true).ok_or_else(|| {
        SharedStoreError::new(format!(
            "{label} '{}' does not contain expected PP-OCRv6 model directories (expected '{}/' + '{}/', or '{}/det' + '{}/rec', or 'det/' + 'rec/')",
            root.display(),
            variant.official_det_dir_name(),
            variant.official_rec_dir_name(),
            variant.as_code(),
            variant.as_code(),
        ))
    })?;

    validate_stage_files_shared(&det_dir, &rec_dir)?;
    Ok((det_dir, rec_dir))
}

fn validate_explicit_or_env_dir(
    root: &Path,
    variant: OcrModelVariant,
    label: &str,
) -> Result<(PathBuf, PathBuf)> {
    validate_explicit_or_env_dir_shared(root, variant, label)
        .map_err(|e| PdfukeiError::OcrModel(e.into_message()))
}

/// Layout and validation shared by resolved bundled checks and local availability.
fn pp_ocr_bundled_layout_if_valid(
    bundled_root: &Path,
    variant: OcrModelVariant,
) -> Option<(PathBuf, PathBuf)> {
    let (det_dir, rec_dir) = find_variant_layout_in_root(bundled_root, variant, false)?;
    (validate_stage_files_shared(&det_dir, &rec_dir).is_ok()
        && verify_optional_sha256_manifest(bundled_root).is_ok())
    .then_some((det_dir, rec_dir))
}

/// Locate `(det_dir, rec_dir)` inside `root` supporting:
/// - Layout A: `<root>/PP-OCRv6_<variant>_det_onnx` + `<root>/PP-OCRv6_<variant>_rec_onnx`
/// - Layout B: `<root>/<variant>/det` + `<root>/<variant>/rec`
/// - Layout C (`allow_direct_det_rec == true`): `<root>/det` + `<root>/rec`
fn find_variant_layout_in_root(
    root: &Path,
    variant: OcrModelVariant,
    allow_direct_det_rec: bool,
) -> Option<(PathBuf, PathBuf)> {
    let official_det = root.join(variant.official_det_dir_name());
    let official_rec = root.join(variant.official_rec_dir_name());
    if official_det.is_dir() && official_rec.is_dir() {
        return Some((official_det, official_rec));
    }

    let sub_root = root.join(variant.as_code());
    let sub_det = sub_root.join("det");
    let sub_rec = sub_root.join("rec");
    if sub_det.is_dir() && sub_rec.is_dir() {
        return Some((sub_det, sub_rec));
    }

    if allow_direct_det_rec {
        let direct_det = root.join("det");
        let direct_rec = root.join("rec");
        if direct_det.is_dir() && direct_rec.is_dir() {
            return Some((direct_det, direct_rec));
        }
    }

    None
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

/// Whether a PP-OCRv6 variant is already present locally without downloading.
///
/// Mirrors [`resolve_model_paths`] precedence and validation exactly: explicit
/// and env directories are strict (an invalid one never falls back), bundled
/// candidates are skipped when invalid, and the cache must hold every pinned
/// asset with its expected SHA-256 and non-empty stage files.
pub(crate) fn is_pp_ocr_model_available_locally(
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
) -> bool {
    if ctx.explicit_dir.is_some() {
        return ctx.explicit_dir.as_deref().is_some_and(|root| {
            validate_explicit_or_env_dir_shared(root, variant, "--ocr-model-dir").is_ok()
        });
    }
    if ctx.env_dir.is_some() {
        return ctx.env_dir.as_deref().is_some_and(|root| {
            validate_explicit_or_env_dir_shared(root, variant, ENV_OCR_MODEL_DIR).is_ok()
        });
    }
    if ctx
        .bundled_dirs
        .iter()
        .any(|root| pp_ocr_bundled_layout_if_valid(root, variant).is_some())
    {
        return true;
    }
    ctx.cache_dir
        .as_deref()
        .is_some_and(|root| cached_official_assets_are_verified(root, variant, ctx))
}

/// Whether the OS cache holds every pinned PP-OCRv6 asset under its official layout
/// with matching SHA-256 digests and non-empty stage files.
fn cached_official_assets_are_verified(
    cache_root: &Path,
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
) -> bool {
    let det_dir = cache_root.join(variant.official_det_dir_name());
    let rec_dir = cache_root.join(variant.official_rec_dir_name());
    if validate_stage_files_shared(&det_dir, &rec_dir).is_err() {
        return false;
    }
    variant.official_assets().iter().all(|asset| {
        compute_file_sha256_hex_shared(&asset.target_path(cache_root))
            .map(|actual| {
                actual.eq_ignore_ascii_case(
                    asset.expected_sha256(ctx.expected_hashes_override.as_ref()),
                )
            })
            .unwrap_or(false)
    })
}

/// Whether every pinned asset exists as a regular file directly under `dir`.
pub(crate) fn assets_present_in_dir(dir: &Path, assets: &[ModelAsset]) -> bool {
    assets.iter().all(|a| dir.join(a.file_name).is_file())
}

const PP_OCR_STAGE_FILES: [&str; 2] = ["inference.onnx", "inference.yml"];

fn validate_stage_files_shared(det_dir: &Path, rec_dir: &Path) -> SharedResult<()> {
    for (stage, dir) in [("det", det_dir), ("rec", rec_dir)] {
        validate_nonempty_files(dir, PP_OCR_STAGE_FILES, stage)?;
    }
    Ok(())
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
fn resolve_manifest_relative_path(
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

fn has_windows_drive_prefix(rel: &str) -> bool {
    let bytes = rel.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn ensure_cached_official_model(
    cache_root: &Path,
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<(PathBuf, PathBuf)> {
    ensure_cached_assets(
        cache_root,
        &ctx.download_base_url,
        variant.official_assets(),
        ctx.allow_download,
        ctx.expected_hashes_override.as_ref(),
        progress,
        |base_url, asset| {
            format!(
                "{base_url}/{}/resolve/main/{}",
                asset.repo_dir, asset.file_name
            )
        },
    )?;

    let det_dir = cache_root.join(variant.official_det_dir_name());
    let rec_dir = cache_root.join(variant.official_rec_dir_name());
    validate_stage_files_shared(&det_dir, &rec_dir)
        .map_err(|e| PdfukeiError::OcrModel(e.into_message()))?;

    Ok((det_dir, rec_dir))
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

/// Compute lowercase hex SHA-256 digest of a file on disk.
pub fn compute_file_sha256_hex(path: &Path) -> Result<String> {
    compute_file_sha256_hex_shared(path).map_err(|e| PdfukeiError::OcrModel(e.into_message()))
}

fn compute_file_sha256_hex_shared(path: &Path) -> SharedResult<String> {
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

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Shared test-only helpers for PP-OCRv6 and orono-tiny model store tests.
#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::SocketAddr;
    use std::path::{Path, PathBuf};

    use sha2::{Digest, Sha256};

    use super::bytes_to_lower_hex;
    use crate::net::test_server::TestTcpServer;

    enum TestHttpResponse {
        /// `200 OK` with an optional `Content-Length` header.
        Ok { body: Vec<u8>, content_length: bool },
        /// `404 Not Found` with an empty body.
        NotFound,
    }

    /// The single localhost HTTP/1.1 test server used by all model store tests.
    fn serve_with_handler(
        max_requests: usize,
        handler: impl Fn(&str) -> TestHttpResponse + Send + 'static,
    ) -> (SocketAddr, TestTcpServer) {
        let server = TestTcpServer::spawn(max_requests, move |mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut req_line = String::new();
            if reader.read_line(&mut req_line).is_err() {
                return;
            }
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = req_line.split_whitespace().nth(1).unwrap_or("/");
            match handler(path) {
                TestHttpResponse::Ok {
                    body,
                    content_length: true,
                } => {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                }
                TestHttpResponse::Ok {
                    body,
                    content_length: false,
                } => {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                    for chunk in body.chunks(4 * 1024) {
                        if stream.write_all(chunk).is_err() {
                            break;
                        }
                    }
                    let _ = stream.flush();
                }
                TestHttpResponse::NotFound => {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });
        let addr = server.addr();
        (addr, server)
    }

    /// Serve an in-memory map of `path without leading '/' -> body`; unknown paths return 404.
    pub(crate) fn serve_bodies(
        files: BTreeMap<String, Vec<u8>>,
        max_requests: usize,
    ) -> (SocketAddr, TestTcpServer) {
        serve_with_handler(max_requests, move |path| {
            let key = path.trim_start_matches('/');
            match files.get(key) {
                Some(body) => TestHttpResponse::Ok {
                    body: body.clone(),
                    content_length: true,
                },
                None => TestHttpResponse::NotFound,
            }
        })
    }

    /// Serve files from `<root>/<path without leading '/'>`; missing files return 404.
    pub(crate) fn serve_files(root: PathBuf, max_requests: usize) -> (SocketAddr, TestTcpServer) {
        serve_with_handler(max_requests, move |path| {
            let name = path.trim_start_matches('/');
            match std::fs::read(root.join(name)) {
                Ok(body) => TestHttpResponse::Ok {
                    body,
                    content_length: true,
                },
                Err(_) => TestHttpResponse::NotFound,
            }
        })
    }

    /// Serve each request body without `Content-Length` and close the connection after the body.
    pub(crate) fn serve_without_content_length(
        body: Vec<u8>,
        max_requests: usize,
    ) -> (SocketAddr, TestTcpServer) {
        serve_with_handler(max_requests, move |_| TestHttpResponse::Ok {
            body: body.clone(),
            content_length: false,
        })
    }

    pub(crate) fn sha_hex(bytes: &[u8]) -> String {
        bytes_to_lower_hex(&Sha256::digest(bytes))
    }

    pub(crate) fn assert_no_part_or_target(dir: &Path, target: &Path) {
        assert!(!target.exists(), "target must not be created: {target:?}");
        if dir.exists() {
            let leftover: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                leftover.is_empty(),
                "no .part or final file may remain after failure: {leftover:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{
        assert_no_part_or_target, serve_bodies, serve_without_content_length, sha_hex,
    };
    use super::*;

    fn populate_official_layout(
        root: &Path,
        variant: OcrModelVariant,
        tag: &[u8],
    ) -> BTreeMap<String, String> {
        let mut hashes = BTreeMap::new();
        for asset in variant.official_assets() {
            let dir = root.join(asset.repo_dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut payload = Vec::from(tag);
            payload.extend_from_slice(asset.repo_dir.as_bytes());
            payload.extend_from_slice(asset.file_name.as_bytes());
            let path = dir.join(asset.file_name);
            std::fs::write(&path, &payload).unwrap();
            let hex = compute_file_sha256_hex(&path).unwrap();
            hashes.insert(format!("{}/{}", asset.repo_dir, asset.file_name), hex);
        }
        hashes
    }

    /// Assert that local availability is the exact truth value of offline resolution.
    fn assert_pp_ocr_availability_matches_resolver(
        variant: OcrModelVariant,
        ctx: &ModelStoreContext,
    ) -> bool {
        let available = is_pp_ocr_model_available_locally(variant, ctx);
        let resolved = resolve_model_paths(variant, ctx);
        assert_eq!(
            available,
            resolved.is_ok(),
            "availability ({available}) must match resolver result ({:?})",
            resolved.err().map(|e| e.to_string())
        );
        available
    }

    #[test]
    fn model_store_priority_explicit_over_bundled_over_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let bundled = tmp.path().join("bundled");
        let cache = tmp.path().join("cache");

        populate_official_layout(&explicit, OcrModelVariant::Small, b"explicit");
        populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");
        let cache_hashes = populate_official_layout(&cache, OcrModelVariant::Small, b"cache");

        // 1. Explicit wins over bundled and cache
        let ctx1 = ModelStoreContext {
            explicit_dir: Some(explicit.clone()),
            env_dir: None,
            bundled_dirs: vec![bundled.clone()],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes.clone()),
        };
        let r1 = resolve_model_paths(OcrModelVariant::Small, &ctx1).unwrap();
        assert_eq!(r1.source, OcrModelSource::ExplicitDir);
        assert!(r1.det_dir.starts_with(&explicit));

        // 2. Bundled wins over cache when explicit/env are unset
        let ctx2 = ModelStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: vec![bundled.clone()],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes.clone()),
        };
        let r2 = resolve_model_paths(OcrModelVariant::Small, &ctx2).unwrap();
        assert_eq!(r2.source, OcrModelSource::Bundled);
        assert!(r2.det_dir.starts_with(&bundled));

        // 3. Cache is used when bundled does not have the requested variant
        let ctx3 = ModelStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: vec![tmp.path().join("no_bundled")],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes),
        };
        let r3 = resolve_model_paths(OcrModelVariant::Small, &ctx3).unwrap();
        assert_eq!(r3.source, OcrModelSource::Cache);
        assert!(r3.det_dir.starts_with(&cache));
    }

    #[test]
    fn pp_ocr_local_availability_keeps_explicit_and_env_strict_and_rejects_empty_files() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let bundled = tmp.path().join("bundled");
        let cache = tmp.path().join("cache");
        populate_official_layout(&explicit, OcrModelVariant::Small, b"explicit");
        populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");
        let cache_hashes = populate_official_layout(&cache, OcrModelVariant::Small, b"cache");

        let mut ctx = ModelStoreContext {
            explicit_dir: Some(explicit),
            env_dir: None,
            bundled_dirs: vec![bundled.clone()],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes),
        };
        assert!(is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));

        let broken_explicit = tmp.path().join("broken_explicit");
        std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
        ctx.explicit_dir = Some(broken_explicit);
        assert!(!is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        assert!(resolve_model_paths(OcrModelVariant::Small, &ctx).is_err());

        let broken_env = tmp.path().join("broken_env");
        std::fs::create_dir_all(&broken_env).unwrap();
        ctx.explicit_dir = None;
        ctx.env_dir = Some(broken_env);
        assert!(!is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        assert!(resolve_model_paths(OcrModelVariant::Small, &ctx).is_err());

        ctx.env_dir = None;
        let cache_dir = ctx.cache_dir.take();
        assert!(is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        let empty_file = bundled
            .join("PP-OCRv6_small_det_onnx")
            .join("inference.onnx");
        let original = std::fs::read(&empty_file).unwrap();
        std::fs::write(&empty_file, b"").unwrap();
        assert!(!is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        std::fs::write(&empty_file, original).unwrap();
        assert!(is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));

        ctx.cache_dir = cache_dir;
        ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
        assert!(is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        let cached_file = cache.join("PP-OCRv6_small_det_onnx").join("inference.onnx");
        let cached = std::fs::read(&cached_file).unwrap();
        std::fs::write(&cached_file, b"").unwrap();
        assert!(!is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
        std::fs::write(&cached_file, cached).unwrap();
        assert!(is_pp_ocr_model_available_locally(
            OcrModelVariant::Small,
            &ctx
        ));
    }

    #[test]
    fn pp_ocr_v6_availability_matches_resolver_for_valid_explicit_env_bundled_and_cache() {
        for variant in [OcrModelVariant::Small, OcrModelVariant::Medium] {
            let tmp = tempfile::tempdir().unwrap();
            let explicit = tmp.path().join("explicit");
            let env = tmp.path().join("env");
            let bundled = tmp.path().join("bundled");
            let cache = tmp.path().join("cache");
            populate_official_layout(&explicit, variant, b"explicit");
            populate_official_layout(&env, variant, b"env");
            populate_official_layout(&bundled, variant, b"bundled");
            let cache_hashes = populate_official_layout(&cache, variant, b"cache");

            let mut ctx = ModelStoreContext {
                explicit_dir: Some(explicit.clone()),
                env_dir: Some(env.clone()),
                bundled_dirs: vec![bundled.clone()],
                cache_dir: Some(cache.clone()),
                download_base_url: "http://127.0.0.1:9".to_string(),
                allow_download: false,
                expected_hashes_override: Some(cache_hashes),
            };

            let r = resolve_model_paths(variant, &ctx).unwrap();
            assert_eq!(r.source, OcrModelSource::ExplicitDir);
            assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

            ctx.explicit_dir = None;
            let r = resolve_model_paths(variant, &ctx).unwrap();
            assert_eq!(r.source, OcrModelSource::EnvDir);
            assert_eq!(r.det_dir, env.join(variant.official_det_dir_name()));
            assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

            ctx.env_dir = None;
            let r = resolve_model_paths(variant, &ctx).unwrap();
            assert_eq!(r.source, OcrModelSource::Bundled);
            assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

            ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
            let r = resolve_model_paths(variant, &ctx).unwrap();
            assert_eq!(r.source, OcrModelSource::Cache);
            assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        }
    }

    #[test]
    fn pp_ocr_v6_availability_rejects_empty_file_bad_manifest_and_tampered_cache() {
        let variant = OcrModelVariant::Small;
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        populate_official_layout(&explicit, variant, b"payload");
        let bundled = tmp.path().join("bundled");
        populate_official_layout(&bundled, variant, b"bundled");
        let env = tmp.path().join("env");
        populate_official_layout(&env, variant, b"env");
        let cache = tmp.path().join("cache");
        let cache_hashes = populate_official_layout(&cache, variant, b"cache");

        let mut ctx = ModelStoreContext {
            explicit_dir: Some(explicit.clone()),
            env_dir: Some(env.clone()),
            bundled_dirs: vec![bundled.clone()],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes),
        };
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        // Empty explicit file: strict (no fallback to valid env/bundled/cache).
        let det_onnx = explicit
            .join(variant.official_det_dir_name())
            .join("inference.onnx");
        let original = std::fs::read(&det_onnx).unwrap();
        std::fs::write(&det_onnx, b"").unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        std::fs::write(&det_onnx, &original).unwrap();

        // Bad explicit manifest: digest mismatch and malformed line are both rejected.
        let manifest = explicit.join("SHA256SUMS");
        std::fs::write(
            &manifest,
            format!(
                "{}  {}/inference.onnx\n",
                "0".repeat(64),
                variant.official_det_dir_name()
            ),
        )
        .unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        let err = resolve_model_paths(variant, &ctx).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
        std::fs::write(&manifest, "not-a-valid-manifest-line\n").unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        let err = resolve_model_paths(variant, &ctx).unwrap_err();
        assert!(err.to_string().contains("Malformed line"), "{err}");
        std::fs::remove_file(&manifest).unwrap();
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        // Empty or bad-manifest bundled candidates are skipped when no valid cache exists.
        ctx.explicit_dir = None;
        ctx.env_dir = None;
        ctx.cache_dir = Some(tmp.path().join("empty_cache"));
        let bundled_onnx = bundled
            .join(variant.official_det_dir_name())
            .join("inference.onnx");
        let original_bundled = std::fs::read(&bundled_onnx).unwrap();
        std::fs::write(&bundled_onnx, b"").unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        std::fs::write(&bundled_onnx, &original_bundled).unwrap();
        let bundled_manifest = bundled.join("SHA256SUMS");
        std::fs::write(
            &bundled_manifest,
            format!(
                "{}  {}/inference.onnx\n",
                "0".repeat(64),
                variant.official_det_dir_name()
            ),
        )
        .unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        std::fs::remove_file(&bundled_manifest).unwrap();
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        // Tampered non-empty cache file: offline resolver errors and availability is false.
        ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
        ctx.cache_dir = Some(cache.clone());
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        let cached_file = cache
            .join(variant.official_det_dir_name())
            .join("inference.onnx");
        let cached = std::fs::read(&cached_file).unwrap();
        std::fs::write(&cached_file, b"tampered-nonempty").unwrap();
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        let err = resolve_model_paths(variant, &ctx).unwrap_err();
        assert!(err.to_string().contains("offline mode is active"), "{err}");
        std::fs::write(&cached_file, cached).unwrap();
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    }

    #[test]
    fn pp_ocr_v6_invalid_explicit_or_env_never_falls_back_to_bundled_or_cache() {
        let variant = OcrModelVariant::Small;
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled");
        populate_official_layout(&bundled, variant, b"bundled");
        let cache = tmp.path().join("cache");
        let cache_hashes = populate_official_layout(&cache, variant, b"cache");
        let valid_env = tmp.path().join("env");
        populate_official_layout(&valid_env, variant, b"env");

        let mut ctx = ModelStoreContext {
            explicit_dir: None,
            env_dir: Some(valid_env),
            bundled_dirs: vec![bundled],
            cache_dir: Some(cache),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes),
        };
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        // Invalid explicit (missing layout) is strict: no fallback to env, bundled or cache.
        let broken_explicit = tmp.path().join("broken_explicit");
        std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
        ctx.explicit_dir = Some(broken_explicit);
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        assert!(resolve_model_paths(variant, &ctx).is_err());

        // Invalid explicit with a bad manifest is also strict.
        let bad_manifest_explicit = tmp.path().join("bad_manifest_explicit");
        populate_official_layout(&bad_manifest_explicit, variant, b"explicit");
        std::fs::write(
            bad_manifest_explicit.join("SHA256SUMS"),
            "not-a-valid-manifest-line\n",
        )
        .unwrap();
        ctx.explicit_dir = Some(bad_manifest_explicit);
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        // Invalid env (bad manifest) is strict too: no fallback to bundled or cache.
        ctx.explicit_dir = None;
        let broken_env = tmp.path().join("broken_env");
        populate_official_layout(&broken_env, variant, b"env-broken");
        std::fs::write(
            broken_env.join("SHA256SUMS"),
            format!(
                "{}  {}/inference.onnx\n",
                "0".repeat(64),
                variant.official_det_dir_name()
            ),
        )
        .unwrap();
        ctx.env_dir = Some(broken_env);
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
        assert!(resolve_model_paths(variant, &ctx).is_err());

        // Missing env directory is strict as well.
        ctx.env_dir = Some(tmp.path().join("no_such_env"));
        assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    }

    #[test]
    fn explicit_dir_failure_never_falls_back_to_bundled_or_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let broken_explicit = tmp.path().join("broken_explicit");
        std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
        // Missing inference.onnx / rec dir!
        let bundled = tmp.path().join("bundled");
        populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");

        let ctx = ModelStoreContext {
            explicit_dir: Some(broken_explicit),
            env_dir: None,
            bundled_dirs: vec![bundled],
            cache_dir: Some(tmp.path().join("cache")),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)));
        assert!(err.to_string().contains("--ocr-model-dir"));
    }

    #[test]
    fn explicit_dir_sha256_manifest_mismatch_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit_bad_sha");
        populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
        std::fs::write(
            explicit.join("SHA256SUMS"),
            "0000000000000000000000000000000000000000000000000000000000000000  PP-OCRv6_small_det_onnx/inference.onnx\n",
        )
        .unwrap();

        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"));
    }

    #[test]
    fn mismatch_error_does_not_leak_computed_file_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit_hash_leak");
        populate_official_layout(&explicit, OcrModelVariant::Small, b"secret-payload");
        let target = explicit.join("PP-OCRv6_small_det_onnx/inference.onnx");
        let actual_hex = compute_file_sha256_hex(&target).unwrap();
        std::fs::write(
            explicit.join("SHA256SUMS"),
            format!(
                "{}  PP-OCRv6_small_det_onnx/inference.onnx\n",
                "0".repeat(64)
            ),
        )
        .unwrap();

        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("SHA-256 mismatch"), "{msg}");
        assert!(
            !msg.to_ascii_lowercase().contains(&actual_hex),
            "actual hash leaked in error: {msg}"
        );
    }

    #[test]
    fn manifest_rejects_parent_dir_and_never_hashes_outside_file() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.txt");
        std::fs::write(&outside, b"outside-secret").unwrap();
        let outside_hex = compute_file_sha256_hex(&outside).unwrap();

        for manifest_name in ["SHA256SUMS", "SHA256SUMS.txt"] {
            let explicit = tmp.path().join(format!("explicit_{manifest_name}"));
            populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
            // Listing the real outside hash must not become a hash oracle, and a
            // missing outside path must not reach the hashing code path either.
            std::fs::write(
                explicit.join(manifest_name),
                format!("{outside_hex}  ../outside.txt\n"),
            )
            .unwrap();

            let ctx = ModelStoreContext {
                explicit_dir: Some(explicit.clone()),
                env_dir: None,
                bundled_dirs: Vec::new(),
                cache_dir: None,
                download_base_url: "http://127.0.0.1:9".to_string(),
                allow_download: false,
                expected_hashes_override: None,
            };
            let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("Invalid path"), "{msg}");
            assert!(
                !msg.to_ascii_lowercase().contains(&outside_hex),
                "outside hash leaked: {msg}"
            );

            std::fs::write(
                explicit.join(manifest_name),
                format!("{}  ../does_not_exist.txt\n", "0".repeat(64)),
            )
            .unwrap();
            let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("Invalid path"), "{msg}");
            assert!(!msg.contains("Failed to open"), "{msg}");
        }
    }

    #[test]
    fn manifest_rejects_absolute_paths_and_windows_forms() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("absolute_outside.txt");
        std::fs::write(&outside, b"absolute-secret").unwrap();
        let outside_hex = compute_file_sha256_hex(&outside).unwrap();

        let absolute = outside.display().to_string();
        let traversal_forms = [
            absolute.clone(),
            "/etc/passwd".to_string(),
            r"C:\Windows\System32\drivers\etc\hosts".to_string(),
            "C:/Windows/System32/drivers/etc/hosts".to_string(),
            r"..\outside.txt".to_string(),
            "*../outside.txt".to_string(),
        ];
        for (idx, listed) in traversal_forms.iter().enumerate() {
            let explicit = tmp.path().join(format!("explicit_abs_{idx}"));
            populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
            std::fs::write(
                explicit.join("SHA256SUMS"),
                format!("{}  {listed}\n", "0".repeat(64)),
            )
            .unwrap();
            let ctx = ModelStoreContext {
                explicit_dir: Some(explicit),
                env_dir: None,
                bundled_dirs: Vec::new(),
                cache_dir: None,
                download_base_url: "http://127.0.0.1:9".to_string(),
                allow_download: false,
                expected_hashes_override: None,
            };
            let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("Invalid path"), "{listed}: {msg}");
            assert!(
                !msg.to_ascii_lowercase().contains(&outside_hex),
                "{listed}: outside hash leaked: {msg}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn manifest_rejects_symlink_escaping_model_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("symlink_outside.txt");
        std::fs::write(&outside, b"symlink-secret").unwrap();
        let outside_hex = compute_file_sha256_hex(&outside).unwrap();

        let explicit = tmp.path().join("explicit_symlink");
        populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
        let link = explicit.join("escape.txt");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::fs::write(
            explicit.join("SHA256SUMS"),
            format!("{outside_hex}  escape.txt\n"),
        )
        .unwrap();

        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid path"), "{msg}");
        assert!(
            !msg.to_ascii_lowercase().contains(&outside_hex),
            "outside hash leaked: {msg}"
        );
    }

    #[test]
    fn manifest_accepts_valid_relative_paths_for_both_manifest_names() {
        for manifest_name in ["SHA256SUMS", "SHA256SUMS.txt"] {
            let tmp = tempfile::tempdir().unwrap();
            let explicit = tmp.path().join("explicit_valid");
            let hashes = populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
            let mut manifest = String::new();
            for (rel, hex) in &hashes {
                manifest.push_str(&format!("{hex}  {rel}\n"));
            }
            std::fs::write(explicit.join(manifest_name), manifest).unwrap();

            let ctx = ModelStoreContext {
                explicit_dir: Some(explicit.clone()),
                env_dir: None,
                bundled_dirs: Vec::new(),
                cache_dir: None,
                download_base_url: "http://127.0.0.1:9".to_string(),
                allow_download: false,
                expected_hashes_override: None,
            };
            let resolved = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap();
            assert_eq!(resolved.source, OcrModelSource::ExplicitDir);
            assert!(resolved.det_dir.starts_with(&explicit));
        }
    }

    #[test]
    fn on_demand_download_verifies_sha256_and_cleans_up_part_file_on_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        let server_files = tmp.path().join("server");
        let valid_hashes = populate_official_layout(&server_files, OcrModelVariant::Small, b"srv");

        let mut bodies = BTreeMap::new();
        for asset in OcrModelVariant::Small.official_assets() {
            bodies.insert(
                format!("{}/resolve/main/{}", asset.repo_dir, asset.file_name),
                std::fs::read(server_files.join(asset.repo_dir).join(asset.file_name)).unwrap(),
            );
        }
        // Serves up to 5 requests: case A fails on the first asset, case B downloads 4.
        let (addr, handle) = serve_bodies(bodies, 5);

        // Case A: Wrong expected hash -> download must fail AND remove `.part` file
        let bad_cache = tmp.path().join("bad_cache");
        let mut wrong_hashes = valid_hashes.clone();
        wrong_hashes.insert(
            "PP-OCRv6_small_det_onnx/inference.onnx".to_string(),
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string(),
        );
        let bad_ctx = ModelStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(bad_cache.clone()),
            download_base_url: format!("http://{addr}"),
            allow_download: true,
            expected_hashes_override: Some(wrong_hashes),
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &bad_ctx).unwrap_err();
        assert!(err.to_string().contains("SHA-256 verification failed"));
        let det_cache_dir = bad_cache.join("PP-OCRv6_small_det_onnx");
        if det_cache_dir.exists() {
            let leftover: Vec<_> = std::fs::read_dir(&det_cache_dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .collect();
            assert!(
                leftover.is_empty(),
                "corrupted .part or final file must be purged on SHA-256 mismatch: {leftover:?}"
            );
        }

        // Case B: Valid expected hashes -> all 4 files download and verify cleanly
        let good_cache = tmp.path().join("good_cache");
        let good_ctx = ModelStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(good_cache.clone()),
            download_base_url: format!("http://{addr}"),
            allow_download: true,
            expected_hashes_override: Some(valid_hashes),
        };
        let resolved = resolve_model_paths(OcrModelVariant::Small, &good_ctx).unwrap();
        assert_eq!(resolved.source, OcrModelSource::Cache);
        assert!(resolved.det_dir.join("inference.onnx").is_file());
        assert!(resolved.rec_dir.join("inference.yml").is_file());

        let _ = handle.join();
    }

    #[cfg(unix)]
    #[test]
    fn download_creates_private_part_and_ignores_part_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let body = vec![9u8; 8 * 1024];
        let mut files = BTreeMap::new();
        files.insert("secure.bin".to_string(), body.clone());
        let (addr, handle) = serve_bodies(files, 1);
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("secure.bin");
        let victim = tmp.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        // Predictable part-style symlink in the cache directory.
        let part_symlink = tmp
            .path()
            .join(format!(".secure.bin.part.{}", std::process::id()));
        symlink(&victim, &part_symlink).unwrap();
        let agent = build_http_agent(Duration::from_secs(10), true);

        let seen_modes = std::cell::RefCell::new(Vec::new());
        let hook = |_done: u64, _total: Option<u64>| {
            for entry in std::fs::read_dir(tmp.path()).unwrap().flatten() {
                let entry_path = entry.path();
                if entry_path == part_symlink {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains(".part") {
                    let meta = std::fs::symlink_metadata(&entry_path).unwrap();
                    seen_modes
                        .borrow_mut()
                        .push(meta.permissions().mode() & 0o777);
                }
            }
        };
        download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/secure.bin"),
            &target,
            &sha_hex(&body),
            body.len() as u64,
            Some(&hook),
        )
        .unwrap();
        handle.join().unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), body);
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"untouched",
            "download must not follow a pre-existing .part symlink"
        );
        let modes = seen_modes.into_inner();
        assert!(!modes.is_empty(), "expected to observe a .part file");
        assert!(
            modes.iter().all(|m| *m == 0o600),
            ".part temp file must be created with 0600: {modes:?}"
        );
    }

    #[test]
    fn download_rejects_oversized_content_length_before_writing() {
        let body = vec![3u8; 4096];
        let mut files = BTreeMap::new();
        files.insert("oversized.bin".to_string(), body.clone());
        let (addr, handle) = serve_bodies(files, 1);
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("oversized.bin");
        let agent = build_http_agent(Duration::from_secs(10), true);

        let err = download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/oversized.bin"),
            &target,
            &sha_hex(&body),
            1024,
            None,
        )
        .unwrap_err();
        handle.join().unwrap();

        let msg = err.to_string();
        assert!(msg.contains("exceeds maximum"), "{msg}");
        assert!(msg.contains("1024"), "{msg}");
        assert!(msg.contains("http://"), "URL should be included: {msg}");
        assert_no_part_or_target(tmp.path(), &target);
    }

    #[test]
    fn download_rejects_stream_without_content_length_when_limit_exceeded() {
        let body = vec![5u8; 256 * 1024];
        let (addr, handle) = serve_without_content_length(body.clone(), 1);
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("stream.bin");
        let agent = build_http_agent(Duration::from_secs(10), true);

        let limit = 16 * 1024u64;
        let err = download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/stream.bin"),
            &target,
            &sha_hex(&body),
            limit,
            None,
        )
        .unwrap_err();
        handle.join().unwrap();

        let msg = err.to_string();
        assert!(msg.contains("exceeds maximum"), "{msg}");
        assert!(msg.contains(&limit.to_string()), "{msg}");
        assert_no_part_or_target(tmp.path(), &target);
    }

    #[test]
    fn download_without_content_length_within_limit_succeeds() {
        let body = vec![6u8; 3 * 1024];
        let (addr, handle) = serve_without_content_length(body.clone(), 1);
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("stream_ok.bin");
        let agent = build_http_agent(Duration::from_secs(10), true);

        download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/stream_ok.bin"),
            &target,
            &sha_hex(&body),
            body.len() as u64,
            None,
        )
        .unwrap();
        handle.join().unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), body);
    }

    #[test]
    fn download_limit_boundary_allows_exact_limit_and_rejects_one_over() {
        let body = vec![8u8; 1024];
        let expected_hex = sha_hex(&body);

        let mut files = BTreeMap::new();
        files.insert("exact.bin".to_string(), body.clone());
        let (addr, handle) = serve_bodies(files, 1);
        let tmp = tempfile::tempdir().unwrap();
        let ok_target = tmp.path().join("exact.bin");
        let agent = build_http_agent(Duration::from_secs(10), true);
        download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/exact.bin"),
            &ok_target,
            &expected_hex,
            body.len() as u64,
            None,
        )
        .unwrap();
        handle.join().unwrap();
        assert_eq!(std::fs::read(&ok_target).unwrap(), body);

        let mut files = BTreeMap::new();
        files.insert("too_big.bin".to_string(), body.clone());
        let (addr, handle) = serve_bodies(files, 1);
        let bad_dir = tmp.path().join("bad");
        std::fs::create_dir_all(&bad_dir).unwrap();
        let bad_target = bad_dir.join("too_big.bin");
        let err = download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/too_big.bin"),
            &bad_target,
            &expected_hex,
            body.len() as u64 - 1,
            None,
        )
        .unwrap_err();
        handle.join().unwrap();
        assert!(err.to_string().contains("exceeds maximum"), "{err}");
        assert_no_part_or_target(&bad_dir, &bad_target);
    }

    #[test]
    fn checked_download_total_enforces_limit_boundaries() {
        assert_eq!(checked_download_total(0, 0, 1024), Some(0));
        assert_eq!(checked_download_total(1023, 1, 1024), Some(1024));
        assert_eq!(checked_download_total(1024, 0, 1024), Some(1024));
        assert_eq!(checked_download_total(1024, 1, 1024), None);
        assert_eq!(checked_download_total(0, 1025, 1024), None);
        assert_eq!(checked_download_total(u64::MAX, 1, u64::MAX), None);
    }

    #[test]
    fn download_reports_throttled_monotonic_progress_ending_at_total() {
        let body = vec![7u8; 700 * 1024];
        let mut files = BTreeMap::new();
        files.insert("big.bin".to_string(), body.clone());
        let (addr, handle) = serve_bodies(files, 1);
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("big.bin");
        let agent = build_http_agent(Duration::from_secs(10), true);

        let events = std::cell::RefCell::new(Vec::new());
        let hook = |done: u64, total: Option<u64>| events.borrow_mut().push((done, total));
        download_and_verify_atomic(
            &agent,
            &format!("http://{addr}/big.bin"),
            &target,
            &sha_hex(&body),
            MAX_MODEL_DOWNLOAD_BYTES,
            Some(&hook),
        )
        .unwrap();
        handle.join().unwrap();

        let events = events.into_inner();
        let total = body.len() as u64;
        assert_eq!(events.first(), Some(&(0, Some(total))));
        assert_eq!(events.last(), Some(&(total, Some(total))));
        assert!(
            events.len() >= 3,
            "expected intermediate events: {events:?}"
        );
        assert!(events.windows(2).all(|w| w[0].0 < w[1].0), "{events:?}");
        assert!(
            events
                .windows(2)
                .all(|w| w[1].0 - w[0].0 >= PROGRESS_STEP_BYTES || w[1].0 == total),
            "{events:?}"
        );
    }

    #[test]
    fn resolve_with_progress_reports_per_file_and_cache_hit_is_silent() {
        let tmp = tempfile::tempdir().unwrap();
        let server_files = tmp.path().join("server");
        let hashes = populate_official_layout(&server_files, OcrModelVariant::Small, b"srv");
        let mut bodies = BTreeMap::new();
        for asset in OcrModelVariant::Small.official_assets() {
            bodies.insert(
                format!("{}/resolve/main/{}", asset.repo_dir, asset.file_name),
                std::fs::read(server_files.join(asset.repo_dir).join(asset.file_name)).unwrap(),
            );
        }
        let (addr, handle) = serve_bodies(bodies, 4);

        let cache = tmp.path().join("cache");
        let ctx = ModelStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(cache),
            download_base_url: format!("http://{addr}"),
            allow_download: true,
            expected_hashes_override: Some(hashes),
        };

        let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
        let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
        resolve_model_paths_with_progress(OcrModelVariant::Small, &ctx, Some(&cb)).unwrap();
        handle.join().unwrap();

        let got = events.borrow().clone();
        assert!(!got.is_empty());
        for idx in 0..4usize {
            let per_file: Vec<_> = got.iter().filter(|p| p.file_index == idx).collect();
            assert!(per_file.len() >= 2, "file {idx}: {per_file:?}");
            assert!(per_file.iter().all(|p| p.file_count == 4));
            assert_eq!(per_file.first().unwrap().bytes_done, 0);
            let last = per_file.last().unwrap();
            assert_eq!(Some(last.bytes_done), last.bytes_total);
            assert!(
                per_file
                    .windows(2)
                    .all(|w| w[0].bytes_done <= w[1].bytes_done)
            );
        }
        assert!(got.windows(2).all(|w| w[0].file_index <= w[1].file_index));
        assert_eq!(got[0].file_name, "inference.onnx");

        // Everything is cached and verified now: no server, no notifications.
        events.borrow_mut().clear();
        let offline = ModelStoreContext {
            download_base_url: "http://127.0.0.1:9".to_string(),
            ..ctx
        };
        resolve_model_paths_with_progress(OcrModelVariant::Small, &offline, Some(&cb)).unwrap();
        assert!(events.borrow().is_empty());
    }

    #[test]
    fn validate_nonempty_files_rejects_missing_empty_and_non_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let err = validate_nonempty_files(dir, ["inference.onnx"], "det").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Missing required det model file"), "{msg}");
        assert!(msg.contains("inference.onnx"), "{msg}");

        std::fs::write(dir.join("inference.onnx"), b"").unwrap();
        let err = validate_nonempty_files(dir, ["inference.onnx"], "det").unwrap_err();
        assert!(
            err.to_string().contains("empty or not a regular file"),
            "{err}"
        );

        std::fs::create_dir_all(dir.join("dir_as_file")).unwrap();
        let err = validate_nonempty_files(dir, ["dir_as_file"], "orono-tiny").unwrap_err();
        assert!(
            err.to_string().contains("empty or not a regular file"),
            "{err}"
        );

        std::fs::write(dir.join("ok.onnx"), b"payload").unwrap();
        validate_nonempty_files(dir, ["ok.onnx"], "det").unwrap();
    }

    #[test]
    fn model_asset_descriptor_resolves_relative_paths_and_overrides() {
        let nested = ModelAsset {
            repo_dir: "repo",
            file_name: "inference.onnx",
            sha256_hex: "aa",
        };
        let flat = ModelAsset {
            repo_dir: "",
            file_name: "vocab.json",
            sha256_hex: "bb",
        };
        assert_eq!(nested.relative_path(), "repo/inference.onnx");
        assert_eq!(flat.relative_path(), "vocab.json");
        assert_eq!(
            nested.target_path(Path::new("/root")),
            PathBuf::from("/root/repo/inference.onnx")
        );
        assert_eq!(
            flat.target_path(Path::new("/root")),
            PathBuf::from("/root/vocab.json")
        );
        let mut overrides = BTreeMap::new();
        overrides.insert("repo/inference.onnx".to_string(), "cc".to_string());
        assert_eq!(nested.expected_sha256(Some(&overrides)), "cc");
        assert_eq!(flat.expected_sha256(Some(&overrides)), "bb");
    }

    #[test]
    fn ensure_cached_assets_reuses_verified_and_rejects_unverified_offline() {
        let body = b"hello";
        let sha: &'static str = Box::leak(sha_hex(body).into_boxed_str());
        let assets = [ModelAsset {
            repo_dir: "eng",
            file_name: "weights.bin",
            sha256_hex: sha,
        }];
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let target = cache.join("eng").join("weights.bin");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, body).unwrap();

        ensure_cached_assets(
            &cache,
            "http://127.0.0.1:9",
            &assets,
            false,
            None,
            None,
            |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
        )
        .unwrap();

        std::fs::write(&target, b"tampered").unwrap();
        let err = ensure_cached_assets(
            &cache,
            "http://127.0.0.1:9",
            &assets,
            false,
            None,
            None,
            |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("offline mode is active"), "{msg}");
        assert!(msg.contains("weights.bin"), "{msg}");
    }

    #[test]
    fn ensure_cached_assets_reports_progress_and_rejects_sha_mismatch() {
        let body_a = vec![1u8; 1024];
        let body_b = vec![2u8; 2048];
        let sha_a: &'static str = Box::leak(sha_hex(&body_a).into_boxed_str());
        let sha_b: &'static str = Box::leak(sha_hex(&body_b).into_boxed_str());
        let assets = [
            ModelAsset {
                repo_dir: "eng",
                file_name: "a.bin",
                sha256_hex: sha_a,
            },
            ModelAsset {
                repo_dir: "",
                file_name: "b.bin",
                sha256_hex: sha_b,
            },
        ];
        let mut files = BTreeMap::new();
        files.insert("eng/a.bin".to_string(), body_a.clone());
        files.insert("b.bin".to_string(), body_b.clone());
        let (addr, handle) = serve_bodies(files, 2);
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
        let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
        ensure_cached_assets(
            &cache,
            &format!("http://{addr}"),
            &assets,
            true,
            None,
            Some(&cb),
            |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
        )
        .unwrap();
        handle.join().unwrap();

        assert_eq!(std::fs::read(cache.join("eng/a.bin")).unwrap(), body_a);
        assert_eq!(std::fs::read(cache.join("b.bin")).unwrap(), body_b);
        let got = events.borrow().clone();
        for (idx, name) in [(0, "a.bin"), (1, "b.bin")] {
            let per_file: Vec<_> = got.iter().filter(|p| p.file_index == idx).collect();
            assert!(!per_file.is_empty(), "{name}: {per_file:?}");
            assert!(
                per_file
                    .iter()
                    .all(|p| p.file_count == 2 && p.file_name == name)
            );
            assert_eq!(per_file.first().unwrap().bytes_done, 0);
            let last = per_file.last().unwrap();
            assert_eq!(Some(last.bytes_done), last.bytes_total);
            assert!(
                per_file
                    .windows(2)
                    .all(|w| w[0].bytes_done <= w[1].bytes_done)
            );
        }

        let mut mismatch_files = BTreeMap::new();
        mismatch_files.insert("eng/a.bin".to_string(), body_a.clone());
        let (addr, handle) = serve_bodies(mismatch_files, 1);
        let bad_cache = tmp.path().join("bad_cache");
        let mut overrides = BTreeMap::new();
        overrides.insert("eng/a.bin".to_string(), "f".repeat(64));
        let err = ensure_cached_assets(
            &bad_cache,
            &format!("http://{addr}"),
            &assets[..1],
            true,
            Some(&overrides),
            None,
            |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
        )
        .unwrap_err();
        handle.join().unwrap();
        assert!(
            err.to_string().contains("SHA-256 verification failed"),
            "{err}"
        );
        assert_no_part_or_target(&bad_cache.join("eng"), &bad_cache.join("eng/a.bin"));
    }
}
