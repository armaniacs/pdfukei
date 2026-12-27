//! Pinned single-root model store specification and 4-tier resolution (orono-tiny, super-res).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::context::{
    ModelAsset, OcrModelSource, SharedResult, SharedStoreError, process_env_defaults,
    resolve_tiered_source_labeled,
};
use super::download::{ModelProgressFn, ensure_cached_assets_impl};
use super::manifest::{
    assets_present_in_dir, assets_verified_under, ensure_explicit_dir_root_shared,
    validate_nonempty_files, verify_optional_sha256_manifest,
};
use crate::{PdfukeiError, Result};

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

    /// `root` itself, or `root/<subdir>`, whichever holds the pinned files.
    fn find_layout(self, root: &Path) -> Option<PathBuf> {
        if assets_present_in_dir(root, self.assets) {
            return Some(root.to_path_buf());
        }
        let sub = root.join(self.subdir);
        assets_present_in_dir(&sub, self.assets).then_some(sub)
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
        ensure_explicit_dir_root_shared(root, label)?;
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

    /// Whether the OS cache already holds every pinned asset with its expected SHA-256.
    fn cached_assets_are_verified(self, ctx: &PinnedStoreContext) -> bool {
        let Some(root) = ctx.cache_dir.as_deref() else {
            return false;
        };
        let dir = root.join(self.subdir);
        if self.validate_files_shared(&dir).is_err() {
            return false;
        }
        assets_verified_under(self.assets, &dir, ctx.expected_hashes_override.as_ref())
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
    if let Some(root) = ctx.explicit_dir.as_deref() {
        return spec.validate_explicit_or_env_dir(root, spec.flag).is_ok();
    }
    if let Some(root) = ctx.env_dir.as_deref() {
        return spec
            .validate_explicit_or_env_dir(root, spec.env_dir)
            .is_ok();
    }
    if ctx
        .bundled_dirs
        .iter()
        .any(|root| spec.valid_bundled_layout(root).is_some())
    {
        return true;
    }
    spec.cached_assets_are_verified(ctx)
}
