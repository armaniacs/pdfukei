//! Thin adapter over the pure-Rust `doc-restoration` crate (2x super-resolution + paper whitening).
//!
//! Inference, preprocessing, protection masks, and manifest SHA-256 validation stay inside
//! `doc-restoration`; this module only adapts `pdfukei`'s RGB buffers, errors, and process cache.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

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

/// Production backend delegating directly to `doc-restoration = "=0.4.3"`.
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

type CachedSuperResBackend = Arc<dyn SuperResBackend>;

static CACHED_BACKEND: Mutex<Option<(PathBuf, CachedSuperResBackend)>> = Mutex::new(None);

/// Set when a contained panic invalidated the cached backend. The next
/// resolution is forced to local model files only, so a panic never triggers a
/// download; a successful load clears the flag.
static RELOAD_LOCAL_ONLY: AtomicBool = AtomicBool::new(false);

/// Drop the process-cached super-res backend after a contained panic unwound
/// through inference. The next resolution reloads it from the local model
/// files without downloading. The lock recovers from poisoning so a panic can
/// never wedge the cache.
pub fn invalidate_cached_backend() {
    let mut slot = CACHED_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
    *slot = None;
    RELOAD_LOCAL_ONLY.store(true, Ordering::SeqCst);
}

/// Super-resolution backend holder that survives contained panics: the
/// panicking instance is dropped and the process cache invalidated, and the
/// next call lazily rebuilds from local model files. Normal calls reuse the
/// cached backend and keep the load count and output unchanged.
pub struct RebuildingSuperResBackend {
    current: RwLock<Option<CachedSuperResBackend>>,
    rebuild: Box<dyn Fn() -> Result<CachedSuperResBackend> + Send + Sync>,
}

impl std::fmt::Debug for RebuildingSuperResBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let has_backend = self
            .current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        f.debug_struct("RebuildingSuperResBackend")
            .field("has_backend", &has_backend)
            .finish()
    }
}

impl RebuildingSuperResBackend {
    /// Wrap an initial backend with a local-only rebuild closure.
    pub fn new(
        initial: CachedSuperResBackend,
        rebuild: impl Fn() -> Result<CachedSuperResBackend> + Send + Sync + 'static,
    ) -> Self {
        Self {
            current: RwLock::new(Some(initial)),
            rebuild: Box::new(rebuild),
        }
    }

    fn current(&self) -> Result<CachedSuperResBackend> {
        if let Some(backend) = self
            .current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Ok(backend);
        }
        let mut slot = self.current.write().unwrap_or_else(|e| e.into_inner());
        if let Some(backend) = slot.clone() {
            return Ok(backend);
        }
        let backend = (self.rebuild)()?;
        *slot = Some(Arc::clone(&backend));
        Ok(backend)
    }

    fn clear_if_same(&self, panicked: &CachedSuperResBackend) {
        let mut slot = self.current.write().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, panicked))
        {
            *slot = None;
        }
    }

    fn guarded<T>(&self, f: impl FnOnce(&dyn SuperResBackend) -> Result<T>) -> Result<T> {
        let backend = self.current()?;
        // AssertUnwindSafe mirrors `catch_panic`: a panic is resumed below,
        // never swallowed, and the broken instance is discarded first.
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(backend.as_ref())));
        match outcome {
            Ok(result) => result,
            Err(payload) => {
                self.clear_if_same(&backend);
                invalidate_cached_backend();
                std::panic::resume_unwind(payload);
            }
        }
    }
}

impl SuperResBackend for RebuildingSuperResBackend {
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.guarded(|backend| backend.upscale_2x_rgb(rgb, width, height, protect_figures))
    }

    fn upscale_2x_rgb_owned(
        &self,
        rgb: Vec<u8>,
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.guarded(|backend| backend.upscale_2x_rgb_owned(rgb, width, height, protect_figures))
    }
}

fn get_or_load_cached(
    slot: &mut Option<(PathBuf, CachedSuperResBackend)>,
    key: &Path,
    load: impl FnOnce() -> Result<CachedSuperResBackend>,
) -> Result<CachedSuperResBackend> {
    if let Some((cached_key, cached)) = slot.as_ref()
        && cached_key.as_path() == key
    {
        return Ok(Arc::clone(cached));
    }
    let backend = load()?;
    *slot = Some((key.to_path_buf(), Arc::clone(&backend)));
    Ok(backend)
}

fn apply_panic_local_only_policy(ctx: &mut SuperResStoreContext) {
    if RELOAD_LOCAL_ONLY.load(Ordering::SeqCst) {
        ctx.allow_download = false;
    }
}

fn mark_backend_loaded() {
    RELOAD_LOCAL_ONLY.store(false, Ordering::SeqCst);
}

fn resolve_cached_backend_in_ctx(
    ctx: &SuperResStoreContext,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<CachedSuperResBackend> {
    let resolved = resolve_super_res_model_dir_with_progress(ctx, progress)?;
    let key = std::fs::canonicalize(&resolved.dir).unwrap_or(resolved.dir.clone());
    let mut slot = CACHED_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
    let backend = get_or_load_cached(&mut slot, &key, || {
        let backend: CachedSuperResBackend =
            Arc::new(DocRestorationBackend::load_from_dir(&resolved.dir)?);
        Ok(backend)
    })?;
    mark_backend_loaded();
    Ok(backend)
}

fn wrap_rebuilding(
    initial: CachedSuperResBackend,
    explicit_dir: Option<&Path>,
) -> Arc<RebuildingSuperResBackend> {
    let explicit = explicit_dir.map(Path::to_path_buf);
    Arc::new(RebuildingSuperResBackend::new(initial, move || {
        resolve_local_cached_backend_raw(explicit.as_deref())
    }))
}

/// Resolve the official 2x model directory and return a process-cached warmed-up backend.
pub fn resolve_cached_backend(
    explicit_dir: Option<&Path>,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Arc<RebuildingSuperResBackend>> {
    let mut ctx = SuperResStoreContext::from_process_env(explicit_dir.map(Path::to_path_buf));
    apply_panic_local_only_policy(&mut ctx);
    let raw = resolve_cached_backend_in_ctx(&ctx, progress)?;
    Ok(wrap_rebuilding(raw, explicit_dir))
}

fn resolve_local_cached_backend_raw(explicit_dir: Option<&Path>) -> Result<CachedSuperResBackend> {
    let mut ctx = SuperResStoreContext::from_process_env(explicit_dir.map(Path::to_path_buf));
    ctx.allow_download = false;
    resolve_cached_backend_in_ctx(&ctx, None)
}

/// Resolve a process-cached backend from local files only; never downloads a model.
pub fn resolve_local_cached_backend(
    explicit_dir: Option<&Path>,
) -> Result<Arc<RebuildingSuperResBackend>> {
    let raw = resolve_local_cached_backend_raw(explicit_dir)?;
    Ok(wrap_rebuilding(raw, explicit_dir))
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

    use std::sync::atomic::AtomicUsize;

    static CACHE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn reset_cache_state() {
        *CACHED_BACKEND.lock().unwrap_or_else(|e| e.into_inner()) = None;
        RELOAD_LOCAL_ONLY.store(false, Ordering::SeqCst);
    }

    struct CacheStateGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for CacheStateGuard {
        fn drop(&mut self) {
            reset_cache_state();
        }
    }

    fn cache_state_guard() -> CacheStateGuard {
        let lock = CACHE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cache_state();
        CacheStateGuard { _lock: lock }
    }

    #[derive(Default)]
    struct MockCounters {
        borrowed_calls: AtomicUsize,
        owned_calls: AtomicUsize,
    }

    struct PanicMockBackend {
        counters: Arc<MockCounters>,
        panic_borrowed: bool,
        panic_owned: bool,
    }

    impl PanicMockBackend {
        fn ok() -> (Self, Arc<MockCounters>) {
            let counters = Arc::new(MockCounters::default());
            (
                Self {
                    counters: Arc::clone(&counters),
                    panic_borrowed: false,
                    panic_owned: false,
                },
                counters,
            )
        }

        fn output(rgb: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
            let fill = rgb.first().copied().unwrap_or(0);
            (
                vec![fill; width * 2 * height * 2 * 3],
                width * 2,
                height * 2,
            )
        }
    }

    impl SuperResBackend for PanicMockBackend {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.counters.borrowed_calls.fetch_add(1, Ordering::SeqCst);
            if self.panic_borrowed {
                panic!("mock super-res borrowed panic");
            }
            Ok(Self::output(rgb, width, height))
        }

        fn upscale_2x_rgb_owned(
            &self,
            rgb: Vec<u8>,
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.counters.owned_calls.fetch_add(1, Ordering::SeqCst);
            if self.panic_owned {
                panic!("mock super-res owned panic");
            }
            Ok(Self::output(&rgb, width, height))
        }
    }

    fn assert_wrapper_panic_invalidates_and_rebuilds(owned: bool) {
        let _guard = cache_state_guard();
        let mut panicking_mock = PanicMockBackend::ok().0;
        panicking_mock.panic_borrowed = !owned;
        panicking_mock.panic_owned = owned;
        let initial: CachedSuperResBackend = Arc::new(panicking_mock);

        let key = PathBuf::from("/test/super-res/cache-key");
        *CACHED_BACKEND.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((key, Arc::clone(&initial)));

        let rebuilds = Arc::new(AtomicUsize::new(0));
        let rebuilds_for_closure = Arc::clone(&rebuilds);
        let wrapper = RebuildingSuperResBackend::new(initial, move || {
            rebuilds_for_closure.fetch_add(1, Ordering::SeqCst);
            let (mock, _counters) = PanicMockBackend::ok();
            Ok(Arc::new(mock) as CachedSuperResBackend)
        });

        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if owned {
                let _ = wrapper.upscale_2x_rgb_owned(vec![7u8; 12], 2, 2, true);
            } else {
                let _ = wrapper.upscale_2x_rgb(&[7u8; 12], 2, 2, true);
            }
        }));
        assert!(outcome.is_err(), "panic must be resumed, not swallowed");
        assert!(
            CACHED_BACKEND
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none(),
            "panic must clear the process cache"
        );
        assert!(RELOAD_LOCAL_ONLY.load(Ordering::SeqCst));
        assert_eq!(
            rebuilds.load(Ordering::SeqCst),
            0,
            "rebuild stays lazy until the next call"
        );

        let (out, out_w, out_h) = if owned {
            wrapper
                .upscale_2x_rgb_owned(vec![9u8; 12], 2, 2, true)
                .unwrap()
        } else {
            wrapper.upscale_2x_rgb(&[9u8; 12], 2, 2, true).unwrap()
        };
        assert_eq!((out_w, out_h, out.len(), out[0]), (4, 4, 48, 9));
        assert_eq!(
            rebuilds.load(Ordering::SeqCst),
            1,
            "next call must rebuild exactly once"
        );

        if owned {
            wrapper
                .upscale_2x_rgb_owned(vec![9u8; 12], 2, 2, true)
                .unwrap();
        } else {
            wrapper.upscale_2x_rgb(&[9u8; 12], 2, 2, true).unwrap();
        }
        assert_eq!(
            rebuilds.load(Ordering::SeqCst),
            1,
            "later calls reuse the rebuilt backend"
        );
    }

    #[test]
    fn panic_in_upscale_2x_rgb_invalidates_cache_and_rebuilds_on_next_call() {
        assert_wrapper_panic_invalidates_and_rebuilds(false);
    }

    #[test]
    fn panic_in_upscale_2x_rgb_owned_invalidates_cache_and_rebuilds_on_next_call() {
        assert_wrapper_panic_invalidates_and_rebuilds(true);
    }

    #[test]
    fn wrapper_reuses_healthy_backend_without_reloading() {
        let _guard = cache_state_guard();
        let (mock, counters) = PanicMockBackend::ok();
        let loads = Arc::new(AtomicUsize::new(0));
        let loads_for_closure = Arc::clone(&loads);
        let wrapper = RebuildingSuperResBackend::new(Arc::new(mock), move || {
            loads_for_closure.fetch_add(1, Ordering::SeqCst);
            let (rebuilt, _) = PanicMockBackend::ok();
            Ok(Arc::new(rebuilt) as CachedSuperResBackend)
        });

        for _ in 0..2 {
            wrapper.upscale_2x_rgb(&[7u8; 12], 2, 2, true).unwrap();
        }
        for _ in 0..3 {
            wrapper
                .upscale_2x_rgb_owned(vec![7u8; 12], 2, 2, true)
                .unwrap();
        }
        assert_eq!(loads.load(Ordering::SeqCst), 0);
        assert_eq!(counters.borrowed_calls.load(Ordering::SeqCst), 2);
        assert_eq!(counters.owned_calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn cache_reuses_hit_and_reloads_after_invalidation_with_local_only_policy() {
        let _guard = cache_state_guard();
        let key = PathBuf::from("/test/super-res/cache-key");
        let mut slot: Option<(PathBuf, CachedSuperResBackend)> = None;
        let loads = AtomicUsize::new(0);
        for _ in 0..3 {
            let backend = get_or_load_cached(&mut slot, &key, || {
                loads.fetch_add(1, Ordering::SeqCst);
                let (mock, _) = PanicMockBackend::ok();
                Ok(Arc::new(mock) as CachedSuperResBackend)
            })
            .unwrap();
            let _ = backend.upscale_2x_rgb(&[1u8; 12], 2, 2, true).unwrap();
        }
        assert_eq!(loads.load(Ordering::SeqCst), 1, "hits load only once");

        let mut ctx = SuperResStoreContext::from_process_env(None);
        ctx.allow_download = true;
        apply_panic_local_only_policy(&mut ctx);
        assert!(ctx.allow_download, "normal loads may still download");

        invalidate_cached_backend();
        let mut ctx = SuperResStoreContext::from_process_env(None);
        ctx.allow_download = true;
        apply_panic_local_only_policy(&mut ctx);
        assert!(
            !ctx.allow_download,
            "resolution after a panic must be local-only"
        );
        assert!(slot.is_some());
        slot = None;
        let backend = get_or_load_cached(&mut slot, &key, || {
            loads.fetch_add(1, Ordering::SeqCst);
            let (mock, _) = PanicMockBackend::ok();
            Ok(Arc::new(mock) as CachedSuperResBackend)
        })
        .unwrap();
        let _ = backend.upscale_2x_rgb(&[2u8; 12], 2, 2, true).unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 2, "miss reloads once");

        mark_backend_loaded();
        assert!(!RELOAD_LOCAL_ONLY.load(Ordering::SeqCst));
    }

    #[test]
    fn resolution_after_invalidation_returns_super_res_model_error_without_download() {
        let _guard = cache_state_guard();
        invalidate_cached_backend();
        let tmp = tempfile::tempdir().unwrap();
        let err = resolve_cached_backend(Some(tmp.path()), None).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
        assert!(
            RELOAD_LOCAL_ONLY.load(Ordering::SeqCst),
            "a failed local reload must not fall back to downloading"
        );
        let err = resolve_local_cached_backend(Some(tmp.path())).unwrap_err();
        assert!(matches!(err, PdfukeiError::SuperResModel(_)), "{err:?}");
    }

    #[test]
    fn invalidate_cached_backend_recovers_from_poisoned_lock() {
        let _guard = cache_state_guard();
        let poisoned = std::panic::catch_unwind(|| {
            let _slot = CACHED_BACKEND.lock().unwrap();
            panic!("poison backend cache lock");
        });
        assert!(poisoned.is_err());
        invalidate_cached_backend();
        assert!(
            CACHED_BACKEND
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
        );
        CACHED_BACKEND.clear_poison();
    }
}
