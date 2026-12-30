//! Thin adapter over the pure-Rust `doc-restoration` crate (2x super-resolution + paper whitening).
//!
//! Inference, preprocessing, protection masks, and manifest SHA-256 validation stay inside
//! `doc-restoration`; this module only adapts `pdfukei`'s RGB buffers, errors, and process cache.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use doc_restoration::{
    ModelManifest, ModelSpec, RegionPolicy, RestorationError, RestorationMethod, RestoreRequest,
    Restorer, RestorerConfig, ScaleMode, TextRegionConfig,
};
use image::{DynamicImage, RgbImage};

use crate::clean::super_res_model_store::{
    SUPER_RES_MODEL_ID, SuperResStoreContext, resolve_super_res_model_dir_with_progress,
};
use crate::ocr::model_store::ModelProgressFn;
use crate::{PdfukeiError, Result};

/// Trait boundary isolating Layer 2 from ONNX inference so tests can inject deterministic mocks.
pub trait SuperResBackend: Send + Sync {
    /// Upscale an RGB8 image (`width x height`) by 2x, returning `(rgb_2x, width * 2, height * 2)`.
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)>;

    /// Owned-buffer variant avoiding a full-page copy when the caller transfers its RGB buffer.
    fn upscale_2x_rgb_owned(
        &self,
        rgb: Vec<u8>,
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.upscale_2x_rgb(&rgb, width, height, protect_figures)
    }
}

/// Production backend delegating directly to `doc-restoration = "=0.4.1"`.
pub struct DocRestorationBackend {
    restorer: Arc<Restorer>,
    spec: ModelSpec,
}

impl DocRestorationBackend {
    /// Verify the official 2x model offline in `dir` and warm up a cached `Restorer` plan.
    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let manifest = ModelManifest::official().map_err(map_model_err)?;
        let entry = manifest.get(SUPER_RES_MODEL_ID).ok_or_else(|| {
            PdfukeiError::SuperResModel(format!(
                "Official doc-restoration manifest is missing '{SUPER_RES_MODEL_ID}'"
            ))
        })?;
        let spec = entry.to_model_spec_in_dir(dir).map_err(map_model_err)?;
        let restorer = Arc::new(
            Restorer::new(RestorerConfig {
                threads: 0,
                use_plan_cache: true,
                ..RestorerConfig::default()
            })
            .map_err(map_inference_err)?,
        );
        restorer.warmup(&spec).map_err(map_load_or_infer_err)?;
        Ok(Self { restorer, spec })
    }

    /// Move `rgb` straight into `RgbImage::from_raw` without cloning the input page buffer.
    fn restore_rgb_owned(
        &self,
        rgb: Vec<u8>,
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        let (w_u32, h_u32) = validate_input_rgb_buffer(rgb.len(), width, height)?;
        let img = RgbImage::from_raw(w_u32, h_u32, rgb).ok_or_else(|| {
            PdfukeiError::SuperResInference(format!(
                "Failed to construct RGB image for {width}x{height}"
            ))
        })?;
        let region = if protect_figures {
            RegionPolicy::TextPrioritized(TextRegionConfig::default())
        } else {
            RegionPolicy::FullPage
        };
        // `RestoreRequest::new` defaults to `BackgroundPolicy::WhitenPaper`.
        let request = RestoreRequest::new(
            ScaleMode::X2,
            RestorationMethod::OnnxModel(self.spec.clone()),
            region,
        );
        let result = self
            .restorer
            .restore_image(&DynamicImage::ImageRgb8(img), &request)
            .map_err(map_inference_err)?;
        let out_rgb = result.image.into_rgb8();
        let out_w = out_rgb.width() as usize;
        let out_h = out_rgb.height() as usize;
        validate_upscaled_dimensions(width, height, out_w, out_h)?;
        Ok((out_rgb.into_raw(), out_w, out_h))
    }
}

impl SuperResBackend for DocRestorationBackend {
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.restore_rgb_owned(rgb.to_vec(), width, height, protect_figures)
    }

    fn upscale_2x_rgb_owned(
        &self,
        rgb: Vec<u8>,
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.restore_rgb_owned(rgb, width, height, protect_figures)
    }
}

/// Validate input RGB buffer byte length and `u32` dimensions before handing to `image`.
fn validate_input_rgb_buffer(buf_len: usize, width: usize, height: usize) -> Result<(u32, u32)> {
    let expected_len = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(3))
        .ok_or_else(|| {
            PdfukeiError::SuperResInference(format!(
                "Input image dimensions overflow buffer size: {width}x{height}"
            ))
        })?;
    if width == 0 || height == 0 || buf_len != expected_len {
        return Err(PdfukeiError::SuperResInference(format!(
            "Input RGB buffer mismatch for {width}x{height} (got {buf_len} bytes, expected {expected_len})"
        )));
    }
    let w_u32 = u32::try_from(width).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Input width exceeds u32: {width}"))
    })?;
    let h_u32 = u32::try_from(height).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Input height exceeds u32: {height}"))
    })?;
    Ok((w_u32, h_u32))
}

/// Reject any super-resolution output that is not strictly `2x` the input dimensions.
pub(crate) fn validate_upscaled_dimensions(
    in_w: usize,
    in_h: usize,
    out_w: usize,
    out_h: usize,
) -> Result<()> {
    let expected_w = in_w.checked_mul(2).ok_or_else(|| {
        PdfukeiError::SuperResInference(format!("Output width overflow for input width {in_w}"))
    })?;
    let expected_h = in_h.checked_mul(2).ok_or_else(|| {
        PdfukeiError::SuperResInference(format!("Output height overflow for input height {in_h}"))
    })?;
    if out_w != expected_w || out_h != expected_h {
        return Err(PdfukeiError::SuperResInference(format!(
            "Expected 2x output {expected_w}x{expected_h} for input {in_w}x{in_h}, got {out_w}x{out_h}"
        )));
    }
    Ok(())
}

fn map_model_err(err: RestorationError) -> PdfukeiError {
    PdfukeiError::SuperResModel(err.to_string())
}

fn map_inference_err(err: RestorationError) -> PdfukeiError {
    PdfukeiError::SuperResInference(err.to_string())
}

fn map_load_or_infer_err(err: RestorationError) -> PdfukeiError {
    match err {
        RestorationError::ModelLoadError(_) => map_model_err(err),
        other => map_inference_err(other),
    }
}

static CACHED_BACKEND: Mutex<Option<(PathBuf, Arc<DocRestorationBackend>)>> = Mutex::new(None);

fn resolve_cached_backend_in_ctx(
    ctx: &SuperResStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Arc<DocRestorationBackend>> {
    let resolved = resolve_super_res_model_dir_with_progress(ctx, progress)?;
    let key = std::fs::canonicalize(&resolved.dir).unwrap_or(resolved.dir.clone());
    let mut slot = CACHED_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_key, cached)) = slot.as_ref()
        && *cached_key == key
    {
        return Ok(Arc::clone(cached));
    }
    let backend = Arc::new(DocRestorationBackend::load_from_dir(&resolved.dir)?);
    *slot = Some((key, Arc::clone(&backend)));
    Ok(backend)
}

/// Resolve the official 2x model directory and return a process-cached warmed-up backend.
pub fn resolve_cached_backend(
    explicit_dir: Option<&Path>,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Arc<DocRestorationBackend>> {
    let ctx = SuperResStoreContext::from_process_env(explicit_dir.map(Path::to_path_buf));
    resolve_cached_backend_in_ctx(&ctx, progress)
}

/// Resolve a process-cached backend from local files only; never downloads a model.
pub fn resolve_local_cached_backend(
    explicit_dir: Option<&Path>,
) -> Result<Arc<DocRestorationBackend>> {
    let mut ctx = SuperResStoreContext::from_process_env(explicit_dir.map(Path::to_path_buf));
    ctx.allow_download = false;
    resolve_cached_backend_in_ctx(&ctx, None)
}

/// Whether a process-cached backend can be resolved without downloading a model.
pub fn is_local_super_res_backend_available(explicit_dir: Option<&Path>) -> bool {
    let ctx = SuperResStoreContext::from_process_env(explicit_dir.map(Path::to_path_buf));
    crate::clean::super_res_model_store::is_super_res_model_available_locally(&ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::super_res_model_store::SUPER_RES_FILE_NAME;

    #[test]
    fn load_from_dir_rejects_missing_and_wrong_size_and_corrupt_model() {
        let tmp = tempfile::tempdir().unwrap();
        let err = DocRestorationBackend::load_from_dir(tmp.path())
            .err()
            .expect("missing model must fail");
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");

        let file = tmp.path().join(SUPER_RES_FILE_NAME);
        std::fs::write(&file, b"too-short").unwrap();
        let err = DocRestorationBackend::load_from_dir(tmp.path())
            .err()
            .expect("wrong size model must fail");
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");

        let exact_len = crate::clean::super_res_model_store::SUPER_RES_SIZE_BYTES as usize;
        std::fs::write(&file, vec![0x42u8; exact_len]).unwrap();
        let err = DocRestorationBackend::load_from_dir(tmp.path())
            .err()
            .expect("tampered model must fail");
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
    }

    #[test]
    fn validate_upscaled_dimensions_requires_exact_2x() {
        assert!(validate_upscaled_dimensions(100, 150, 200, 300).is_ok());
        let err = validate_upscaled_dimensions(100, 150, 100, 150).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResInference(_)));
        let err = validate_upscaled_dimensions(100, 150, 201, 300).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResInference(_)));
    }

    struct DelegatingMock {
        borrowed_calls: std::sync::atomic::AtomicUsize,
    }

    impl SuperResBackend for DelegatingMock {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.borrowed_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok((
                vec![rgb[0]; width * 2 * height * 2 * 3],
                width * 2,
                height * 2,
            ))
        }
    }

    #[test]
    fn upscale_2x_rgb_owned_defaults_to_borrowed_method_and_validates_inputs() {
        let mock = DelegatingMock {
            borrowed_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let (out, ow, oh) = mock
            .upscale_2x_rgb_owned(vec![7u8; 2 * 2 * 3], 2, 2, true)
            .unwrap();
        assert_eq!(
            mock.borrowed_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!((ow, oh, out.len(), out[0]), (4, 4, 48, 7));

        let err = validate_input_rgb_buffer(3, 2, 2).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResInference(_)));
        assert!(validate_input_rgb_buffer(12, 2, 2).is_ok());
    }
}
