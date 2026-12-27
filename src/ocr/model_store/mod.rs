//! Three-tier PP-OCRv6 model resolution and SHA-256 verified on-demand caching.
//!
//! Search priority:
//! 1. Explicit `--ocr-model-dir` (or `PDFUKEI_OCR_MODEL_DIR` environment variable).
//!    Never falls back to bundled/cache or network when explicitly specified and invalid.
//! 2. Bundled `ocr-models` directory beside the executable (e.g. macOS `.app/Contents/Resources/ocr-models`
//!    or Windows `ocr-models` beside `pdfukei-gui.exe`).
//! 3. OS standard user cache directory, downloading official PP-OCRv6 ONNX assets on demand
//!    to a temporary `.part` file, verifying SHA-256 digests, and atomically renaming.

mod context;
mod download;
mod manifest;
mod pinned;
mod ppocr;

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

pub use context::{
    DEFAULT_MODEL_DOWNLOAD_BASE_URL, ENV_OCR_MODEL_BASE_URL, ENV_OCR_MODEL_DIR, ENV_OCR_OFFLINE,
    ModelAsset, ModelStoreContext, OcrModelSource, OcrModelVariant, OfficialModelAsset,
    ResolvedModelPaths, bundled_candidate_dirs_for_exe, default_bundled_candidate_dirs,
    default_os_cache_dir,
};
// Preserve the full `pub(crate)` re-export surface of the former single-file module.
#[allow(unused_imports)]
pub(crate) use context::{
    SharedResult, SharedStoreError, bundled_candidate_dirs_for_exe_in,
    default_bundled_candidate_dirs_in, default_os_cache_dir_in, resolve_tiered_source,
    resolve_tiered_source_labeled,
};
#[cfg(test)]
pub(crate) use download::download_and_verify_atomic;
#[allow(unused_imports)]
pub(crate) use download::{
    MAX_MODEL_DOWNLOAD_BYTES, PROGRESS_STEP_BYTES, download_asset_with_progress,
    ensure_cached_assets,
};
pub use download::{ModelDownloadProgress, ModelProgressFn};
pub use manifest::compute_file_sha256_hex;
#[allow(unused_imports)]
pub(crate) use manifest::{
    assets_present_in_dir, ensure_explicit_dir_root_shared, validate_nonempty_files,
    verify_optional_sha256_manifest,
};
pub use pinned::{PinnedStoreContext, ResolvedPinnedModel};
pub(crate) use pinned::{
    PinnedStoreDomain, PinnedStoreSpec, is_pinned_store_available_locally, resolve_pinned_store,
};
pub(crate) use ppocr::is_pp_ocr_model_available_locally;
pub use ppocr::{resolve_model_paths, resolve_model_paths_with_progress};
