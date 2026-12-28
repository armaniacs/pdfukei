//! Shared model store types, environment defaults, path candidates, and tier combinators.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::{PdfukeiError, Result};

/// Domain-neutral error for shared model-store validation, hashing, and download helpers.
///
/// Each store converts it once at its owning boundary into domain-specific
/// [`PdfukeiError`] variants while keeping the exact user-facing message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedStoreError(String);

impl SharedStoreError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub(crate) fn into_message(self) -> String {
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
    /// Injected custom [`crate::ocr::OcrBackend`] implementation.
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
pub(super) struct ProcessEnvDefaults {
    pub(super) env_dir: Option<PathBuf>,
    pub(super) bundled_dirs: Vec<PathBuf>,
    pub(super) cache_dir: Option<PathBuf>,
    pub(super) download_base_url: String,
    pub(super) allow_download: bool,
}

/// Single truthiness interpretation for offline-style environment variables.
fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Single env construction path for [`ModelStoreContext`] and [`super::PinnedStoreContext`].
pub(super) fn process_env_defaults(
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

/// Single offline-cache error wording shared by every model store.
///
/// `label` preserves each domain's existing noun (`OCR`, `super-resolution`).
pub(crate) fn cached_model_missing_message(label: &str, target_path: &Path) -> String {
    format!(
        "Cached {label} model file '{}' is missing or unverified and offline mode is active",
        target_path.display()
    )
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

/// Whether a model store is locally available, using the same tier precedence
/// as [`resolve_tiered_source_labeled`]: explicit and env directories are
/// strict (an invalid one never falls back), the first valid bundled candidate
/// wins, and the cache is checked last.
#[allow(clippy::too_many_arguments)]
pub(crate) fn is_tiered_source_available_locally(
    explicit_dir: Option<&Path>,
    env_dir: Option<&Path>,
    bundled_dirs: &[PathBuf],
    explicit_label: &str,
    env_label: &str,
    mut validate_explicit: impl FnMut(&Path, &str) -> bool,
    mut bundled_available: impl FnMut(&Path) -> bool,
    cache_available: impl FnOnce() -> bool,
) -> bool {
    if let Some(dir) = explicit_dir {
        return validate_explicit(dir, explicit_label);
    }
    if let Some(dir) = env_dir {
        return validate_explicit(dir, env_label);
    }
    if bundled_dirs.iter().any(|root| bundled_available(root)) {
        return true;
    }
    cache_available()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_local_availability_follows_tier_precedence() {
        let flag = "--flag";
        let env = "ENV";
        // Explicit is strict: an invalid explicit dir never falls back.
        assert!(!is_tiered_source_available_locally(
            Some(Path::new("explicit")),
            Some(Path::new("env")),
            &[PathBuf::from("bundled")],
            flag,
            env,
            |root, label| {
                assert_eq!(root, Path::new("explicit"));
                assert_eq!(label, flag);
                false
            },
            |_| panic!("bundled must not be checked after explicit"),
            || panic!("cache must not be checked after explicit"),
        ));
        // Env is strict as well and receives the env label.
        assert!(!is_tiered_source_available_locally(
            None,
            Some(Path::new("env")),
            &[PathBuf::from("bundled")],
            flag,
            env,
            |root, label| {
                assert_eq!(root, Path::new("env"));
                assert_eq!(label, env);
                false
            },
            |_| panic!("bundled must not be checked after env"),
            || panic!("cache must not be checked after env"),
        ));
        // Bundled candidates are checked in order; cache is only a last resort.
        let checked = std::cell::RefCell::new(Vec::new());
        let available = is_tiered_source_available_locally(
            None,
            None,
            &[PathBuf::from("first"), PathBuf::from("second")],
            flag,
            env,
            |_, _| unreachable!(),
            |root| {
                checked.borrow_mut().push(root.to_path_buf());
                root == Path::new("second")
            },
            || {
                checked.borrow_mut().push(PathBuf::from("cache"));
                true
            },
        );
        assert!(available);
        assert_eq!(
            checked.into_inner(),
            vec![PathBuf::from("first"), PathBuf::from("second")]
        );
        // Invalid bundled dirs fall through to the cache check.
        assert!(is_tiered_source_available_locally(
            None,
            None,
            &[PathBuf::from("invalid")],
            flag,
            env,
            |_, _| unreachable!(),
            |_| false,
            || true,
        ));
    }
}
