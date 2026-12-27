//! PP-OCRv6 model layout discovery, local availability checking, and resolution.

use std::path::{Path, PathBuf};

use super::context::{
    ENV_OCR_MODEL_DIR, ModelStoreContext, OcrModelVariant, ResolvedModelPaths, SharedResult,
    SharedStoreError, resolve_tiered_source,
};
use super::download::{ModelProgressFn, ensure_cached_assets};
use super::manifest::{
    assets_verified_under, ensure_explicit_dir_root_shared, validate_nonempty_files,
    verify_optional_sha256_manifest,
};
use crate::{PdfukeiError, Result};

const PP_OCR_STAGE_FILES: [&str; 2] = ["inference.onnx", "inference.yml"];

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
    let both_dirs = |det: &Path, rec: &Path| det.is_dir() && rec.is_dir();
    let official_det = root.join(variant.official_det_dir_name());
    let official_rec = root.join(variant.official_rec_dir_name());
    if both_dirs(&official_det, &official_rec) {
        return Some((official_det, official_rec));
    }

    let sub_root = root.join(variant.as_code());
    let sub_det = sub_root.join("det");
    let sub_rec = sub_root.join("rec");
    if both_dirs(&sub_det, &sub_rec) {
        return Some((sub_det, sub_rec));
    }

    if allow_direct_det_rec {
        let direct_det = root.join("det");
        let direct_rec = root.join("rec");
        if both_dirs(&direct_det, &direct_rec) {
            return Some((direct_det, direct_rec));
        }
    }

    None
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
    if let Some(root) = ctx.explicit_dir.as_deref() {
        return validate_explicit_or_env_dir_shared(root, variant, "--ocr-model-dir").is_ok();
    }
    if let Some(root) = ctx.env_dir.as_deref() {
        return validate_explicit_or_env_dir_shared(root, variant, ENV_OCR_MODEL_DIR).is_ok();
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
    assets_verified_under(
        variant.official_assets(),
        cache_root,
        ctx.expected_hashes_override.as_ref(),
    )
}

fn validate_stage_files_shared(det_dir: &Path, rec_dir: &Path) -> SharedResult<()> {
    for (stage, dir) in [("det", det_dir), ("rec", rec_dir)] {
        validate_nonempty_files(dir, PP_OCR_STAGE_FILES, stage)?;
    }
    Ok(())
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
