//! Reusable OCR backend lifecycle wrapper: reuses one backend across pages
//! and batch files, drops it when a contained panic unwinds through inference,
//! and lazily rebuilds a fresh backend before the next use.

use image::DynamicImage;

use crate::ocr::{OcrBackend, OcrModelSource, OcrRawLine};
use crate::{PdfukeiError, Result};

/// OCR backend holder for the batch loop that survives contained panics.
///
/// The loop reuses one OCR backend across files (model load and warmup are
/// the expensive part). A contained panic (see [`crate::panic_guard`]) can
/// unwind through an engine's inference call, leaving third-party runtime
/// state (tract plans, ONNX sessions) in a condition nobody has verified.
/// Rather than betting on it, the holder drops the instance when a panic
/// unwinds through any of its methods and rebuilds a fresh backend from the
/// local model files before the next file's first inference. The models were
/// just used by the failed file, so the rebuild reads local files (no
/// download); the cost is one model load per panic — rare by construction —
/// while reuse across successful files stays exactly as before. Resetting
/// intentionally does not touch `ocr_measurement`, whose partial update after
/// a failure remains the accepted aggregate-report behavior.
pub struct RebuildingOcrBackend<R> {
    backend: Option<Box<dyn OcrBackend>>,
    /// Engine labels frozen from the wrapped backend. They are reported even
    /// while a panicked instance is dropped and before the next use rebuilds
    /// (e.g. a document with no renderable pages runs no inference but still
    /// labels its result). A rebuild passes the same `OcrOptions`, so the
    /// labels describe the replacement backend too.
    engine: (String, String, OcrModelSource),
    supports_page_stream: bool,
    rebuild: R,
}

impl<R: FnMut() -> anyhow::Result<Box<dyn OcrBackend>>> RebuildingOcrBackend<R> {
    /// Wrap an initial backend, freezing its engine labels for reports.
    pub fn new(backend: Box<dyn OcrBackend>, rebuild: R) -> Self {
        let engine = (
            backend.engine_id().to_string(),
            backend.model_variant().to_string(),
            backend.model_source(),
        );
        let supports_page_stream = backend.supports_page_stream();
        Self {
            backend: Some(backend),
            engine,
            supports_page_stream,
            rebuild,
        }
    }

    /// Current backend, lazily rebuilding when a previous panic dropped the
    /// instance. A rebuild failure surfaces as a regular OCR-model error.
    fn ensure_backend(&mut self) -> Result<&mut (dyn OcrBackend + 'static)> {
        if self.backend.is_none() {
            self.backend = Some((self.rebuild)().map_err(|err| {
                PdfukeiError::OcrModel(format!("OCR backend rebuild failed: {err:#}"))
            })?);
        }
        Ok(self
            .backend
            .as_mut()
            .expect("backend is present after the rebuild check")
            .as_mut())
    }

    /// Shared unwind guard for every backend call: resolve (or lazily rebuild)
    /// the backend, run `f`, and drop the instance when a panic unwinds
    /// through it. The panic is always resumed — the containment boundary
    /// (`catch_panic`) converts it into a per-file error as before — and the
    /// rebuild stays lazy until the next use.
    fn guarded<T>(&mut self, f: impl FnOnce(&mut dyn OcrBackend) -> T) -> Result<T> {
        // AssertUnwindSafe mirrors `catch_panic`: the callers capture `&mut`
        // state that is not statically unwind-safe; a panic here is resumed,
        // never swallowed.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let backend = self.ensure_backend()?;
            Ok(f(backend))
        }));
        match outcome {
            Ok(outcome) => outcome,
            Err(payload) => {
                // The panic unwound through engine internals whose state is
                // unverified: drop the instance so the next use rebuilds.
                self.backend = None;
                std::panic::resume_unwind(payload);
            }
        }
    }

    /// Run the `Result`-returning backend method `f`, dropping the instance
    /// when a panic unwinds through it. A panic is resumed — the containment
    /// boundary (`catch_panic`) converts it into a per-file error as before.
    fn with_backend<T>(&mut self, f: impl FnOnce(&mut dyn OcrBackend) -> Result<T>) -> Result<T> {
        self.guarded(f)?
    }
}

impl<R: FnMut() -> anyhow::Result<Box<dyn OcrBackend>>> OcrBackend for RebuildingOcrBackend<R> {
    fn model_source(&self) -> OcrModelSource {
        self.engine.2
    }

    fn engine_id(&self) -> &str {
        &self.engine.0
    }

    fn model_variant(&self) -> &str {
        &self.engine.1
    }

    fn warmup_once(&mut self, width: u32, height: u32) -> Result<()> {
        self.with_backend(|backend| backend.warmup_once(width, height))
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        self.with_backend(|backend| backend.recognize_image(image))
    }

    fn recognize_images(
        &mut self,
        images: &[&DynamicImage],
        on_page_done: &mut dyn FnMut(usize),
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        // `ensure_backend` runs inside the same unwind guard so a panic while
        // rebuilding or recognizing drops the instance; a rebuild failure is
        // reported as a regular OCR-model error on this batch path.
        match self.guarded(|backend| backend.recognize_images(images, on_page_done)) {
            Ok(batch) => batch,
            Err(err) => Some(Err(err)),
        }
    }

    fn supports_page_stream(&self) -> bool {
        self.supports_page_stream
    }

    fn recognize_page_stream(
        &mut self,
        total_pages: usize,
        pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
        on_page_done: &mut dyn FnMut(usize),
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        match self.guarded(|backend| {
            backend.recognize_page_stream(total_pages, pages, on_page_done, cancel)
        }) {
            Ok(batch) => batch,
            Err(err) => Some(Err(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use image::RgbImage;

    use crate::panic_guard::catch_panic;

    /// OCR double with optional panic points and an optional batch/stream mode.
    /// Counters are shared through `Rc` so tests observe re-warmups and reuse.
    struct FakeOcrBackend {
        engine_id: &'static str,
        model_variant: &'static str,
        model_source: OcrModelSource,
        supports_stream: bool,
        panic_on_warmup: bool,
        panic_on_recognize: bool,
        panic_on_batch: bool,
        panic_on_stream: bool,
        warmups: Rc<Cell<usize>>,
        recognizes: Rc<Cell<usize>>,
        batch_calls: Rc<Cell<usize>>,
        stream_calls: Rc<Cell<usize>>,
        decline_batch: bool,
        decline_stream: bool,
        error_on_recognize: bool,
    }

    impl Default for FakeOcrBackend {
        fn default() -> Self {
            Self {
                engine_id: "fake-engine",
                model_variant: "fake-variant",
                model_source: OcrModelSource::CustomBackend,
                supports_stream: false,
                panic_on_warmup: false,
                panic_on_recognize: false,
                panic_on_batch: false,
                panic_on_stream: false,
                warmups: Rc::new(Cell::new(0)),
                recognizes: Rc::new(Cell::new(0)),
                batch_calls: Rc::new(Cell::new(0)),
                stream_calls: Rc::new(Cell::new(0)),
                decline_batch: false,
                decline_stream: false,
                error_on_recognize: false,
            }
        }
    }

    impl OcrBackend for FakeOcrBackend {
        fn model_source(&self) -> OcrModelSource {
            self.model_source
        }

        fn engine_id(&self) -> &str {
            self.engine_id
        }

        fn model_variant(&self) -> &str {
            self.model_variant
        }

        fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
            self.warmups.set(self.warmups.get() + 1);
            if self.panic_on_warmup {
                panic!("boom: warmup panic");
            }
            Ok(())
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            self.recognizes.set(self.recognizes.get() + 1);
            if self.panic_on_recognize {
                panic!("boom: inference panic");
            }
            if self.error_on_recognize {
                return Err(PdfukeiError::OcrInference(
                    "boom: inference error".to_string(),
                ));
            }
            Ok(Vec::new())
        }

        fn recognize_images(
            &mut self,
            images: &[&DynamicImage],
            on_page_done: &mut dyn FnMut(usize),
        ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
            self.batch_calls.set(self.batch_calls.get() + 1);
            if self.panic_on_batch {
                panic!("boom: batch panic");
            }
            if self.decline_batch {
                return None;
            }
            let mut out = Vec::with_capacity(images.len());
            for idx in 0..images.len() {
                out.push(Vec::new());
                on_page_done(idx + 1);
            }
            Some(Ok(out))
        }

        fn supports_page_stream(&self) -> bool {
            self.supports_stream
        }

        fn recognize_page_stream(
            &mut self,
            _total_pages: usize,
            pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
            on_page_done: &mut dyn FnMut(usize),
            cancel: Option<&AtomicBool>,
        ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
            self.stream_calls.set(self.stream_calls.get() + 1);
            if self.panic_on_stream {
                panic!("boom: stream panic");
            }
            if self.decline_stream {
                return None;
            }
            let mut out = Vec::new();
            for (idx, img) in pages.enumerate() {
                if let Some(flag) = cancel
                    && flag.load(Ordering::SeqCst)
                {
                    return Some(Err(PdfukeiError::CleanCancelled));
                }
                if let Err(err) = img {
                    return Some(Err(err));
                }
                out.push(Vec::new());
                on_page_done(idx + 1);
            }
            Some(Ok(out))
        }
    }

    fn ok_image() -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::new(4, 4))
    }

    #[test]
    fn rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one() {
        // Negative verification (recorded in the PR): without the
        // `self.backend = None` drop in the shared guard's panic arm, the
        // panicked instance is reused and no rebuild/re-warmup happens,
        // failing this test.
        let first_warmups = Rc::new(Cell::new(0usize));
        let second_warmups = Rc::new(Cell::new(0usize));
        let rebuilds = Rc::new(Cell::new(0usize));
        let image = ok_image();

        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                panic_on_recognize: true,
                warmups: first_warmups.clone(),
                ..FakeOcrBackend::default()
            }),
            {
                let rebuilds = rebuilds.clone();
                let second_warmups = second_warmups.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeOcrBackend {
                        warmups: second_warmups.clone(),
                        ..FakeOcrBackend::default()
                    }) as Box<dyn OcrBackend>)
                }
            },
        );

        // File 1: warmup succeeds, then inference panics.
        backend.warmup_once(4, 4).unwrap();
        let err = catch_panic(|| backend.recognize_image(&image)).unwrap_err();
        assert!(err.to_string().contains("boom: inference panic"));
        assert_eq!(first_warmups.get(), 1);
        assert_eq!(rebuilds.get(), 0, "the rebuild is lazy until the next use");

        // File 2: the first backend use rebuilds a fresh instance and warms
        // it up again — the panicked instance is never reused.
        backend.warmup_once(4, 4).unwrap();
        assert_eq!(rebuilds.get(), 1, "the panicked instance must be rebuilt");
        assert_eq!(second_warmups.get(), 1, "the fresh instance re-warms");
        assert_eq!(
            first_warmups.get(),
            1,
            "the old instance is never touched again"
        );
    }

    #[test]
    fn rebuilding_ocr_backend_forwards_page_stream_and_drops_on_panic() {
        let calls1 = Rc::new(Cell::new(0usize));
        let calls2 = Rc::new(Cell::new(0usize));
        let rebuilds = Rc::new(Cell::new(0usize));
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                supports_stream: true,
                panic_on_stream: true,
                stream_calls: calls1.clone(),
                ..FakeOcrBackend::default()
            }),
            {
                let rebuilds = rebuilds.clone();
                let calls2 = calls2.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeOcrBackend {
                        supports_stream: true,
                        stream_calls: calls2.clone(),
                        ..FakeOcrBackend::default()
                    }) as Box<dyn OcrBackend>)
                }
            },
        );
        assert!(backend.supports_page_stream());
        let mut iter1 = std::iter::once(Ok(ok_image()));
        let err = catch_panic(|| backend.recognize_page_stream(1, &mut iter1, &mut |_| {}, None))
            .unwrap_err();
        assert!(err.to_string().contains("boom: stream panic"));
        assert_eq!(calls1.get(), 1);
        assert_eq!(rebuilds.get(), 0);
        // Frozen supports_page_stream stays true while backend is dropped.
        assert!(backend.supports_page_stream());

        let mut iter2 = std::iter::once(Ok(ok_image()));
        let res = backend
            .recognize_page_stream(1, &mut iter2, &mut |_| {}, None)
            .expect("stream result")
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(rebuilds.get(), 1);
        assert_eq!(calls2.get(), 1);
        assert_eq!(calls1.get(), 1);
    }

    #[test]
    fn labels_are_frozen_across_panic_and_rebuild() {
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                engine_id: "engine-a",
                model_variant: "variant-a",
                model_source: OcrModelSource::CustomBackend,
                supports_stream: true,
                panic_on_recognize: true,
                ..FakeOcrBackend::default()
            }),
            || {
                Ok(Box::new(FakeOcrBackend {
                    engine_id: "engine-b",
                    model_variant: "variant-b",
                    model_source: OcrModelSource::CustomBackend,
                    supports_stream: false,
                    ..FakeOcrBackend::default()
                }) as Box<dyn OcrBackend>)
            },
        );
        assert_eq!(backend.engine_id(), "engine-a");
        assert_eq!(backend.model_variant(), "variant-a");
        assert_eq!(backend.model_source(), OcrModelSource::CustomBackend);

        let image = ok_image();
        let _ = catch_panic(|| backend.recognize_image(&image)).unwrap_err();
        // Still reported from frozen labels even while the instance is dropped.
        assert_eq!(backend.engine_id(), "engine-a");
        assert_eq!(backend.model_variant(), "variant-a");
        assert!(backend.supports_page_stream());

        // Trigger the lazy rebuild; labels stay frozen to the original values.
        backend.warmup_once(4, 4).unwrap();
        assert_eq!(backend.engine_id(), "engine-a");
        assert_eq!(backend.model_variant(), "variant-a");
        assert!(backend.supports_page_stream());
    }

    #[test]
    fn recognize_images_drops_panicked_instance_and_rebuilds_lazily() {
        // Negative verification: without the shared guard's `self.backend =
        // None`, the panicked batch instance would be reused and the second
        // call would panic or skip the rebuild.
        let rebuilds = Rc::new(Cell::new(0usize));
        let second_batch_calls = Rc::new(Cell::new(0usize));
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                panic_on_batch: true,
                ..FakeOcrBackend::default()
            }),
            {
                let rebuilds = rebuilds.clone();
                let second_batch_calls = second_batch_calls.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeOcrBackend {
                        batch_calls: second_batch_calls.clone(),
                        ..FakeOcrBackend::default()
                    }) as Box<dyn OcrBackend>)
                }
            },
        );
        let img = ok_image();
        let images = [&img];
        let err = catch_panic(|| backend.recognize_images(&images, &mut |_| {})).unwrap_err();
        assert!(err.to_string().contains("boom: batch panic"));
        assert_eq!(rebuilds.get(), 0, "rebuild stays lazy after the panic");

        let mut progress = Vec::new();
        let res = backend
            .recognize_images(&images, &mut |done| progress.push(done))
            .expect("batch result")
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(progress, vec![1], "progress callback is forwarded");
        assert_eq!(rebuilds.get(), 1);
        assert_eq!(second_batch_calls.get(), 1);
    }

    #[test]
    fn recognize_images_forwards_none_fallback_and_errors() {
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                decline_batch: true,
                ..FakeOcrBackend::default()
            }),
            || panic!("rebuild must not be called"),
        );
        let img = ok_image();
        let images = [&img];
        assert!(
            backend.recognize_images(&images, &mut |_| {}).is_none(),
            "a declining backend passes None through unchanged"
        );

        let mut backend = RebuildingOcrBackend::new(Box::new(FakeOcrBackend::default()), || {
            panic!("rebuild must not be called")
        });
        // A normal Result::Err from recognize_image flows through unchanged.
        let mut backend_err = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                error_on_recognize: true,
                ..FakeOcrBackend::default()
            }),
            || panic!("rebuild must not be called"),
        );
        assert!(matches!(
            backend.recognize_images(&images, &mut |_| {}),
            Some(Ok(_))
        ));
        assert!(matches!(
            backend_err.recognize_image(&img),
            Err(PdfukeiError::OcrInference(_))
        ));
    }

    #[test]
    fn page_stream_forwards_progress_cancel_and_none_fallback() {
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                supports_stream: true,
                ..FakeOcrBackend::default()
            }),
            || panic!("rebuild must not be called"),
        );
        let mut progress = Vec::new();
        let mut iter = vec![Ok(ok_image()), Ok(ok_image())].into_iter();
        let res = backend
            .recognize_page_stream(2, &mut iter, &mut |done| progress.push(done), None)
            .expect("stream result")
            .unwrap();
        assert_eq!(res.len(), 2);
        assert_eq!(progress, vec![1, 2]);

        // Cancel flag is forwarded as-is.
        let cancel = AtomicBool::new(true);
        let mut iter = vec![Ok(ok_image())].into_iter();
        let res = backend
            .recognize_page_stream(1, &mut iter, &mut |_| {}, Some(&cancel))
            .expect("stream result");
        assert!(matches!(res, Err(PdfukeiError::CleanCancelled)));

        // None from the backend is passed through unchanged.
        let mut declining = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                supports_stream: true,
                decline_stream: true,
                ..FakeOcrBackend::default()
            }),
            || panic!("rebuild must not be called"),
        );
        let mut iter = vec![Ok(ok_image())].into_iter();
        assert!(
            declining
                .recognize_page_stream(1, &mut iter, &mut |_| {}, None)
                .is_none()
        );
    }

    #[test]
    fn rebuild_failure_maps_to_ocr_model_error_on_all_paths() {
        let rebuild_failure =
            || -> anyhow::Result<Box<dyn OcrBackend>> { anyhow::bail!("model file missing") };
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                supports_stream: true,
                panic_on_warmup: true,
                ..FakeOcrBackend::default()
            }),
            rebuild_failure,
        );
        let img = ok_image();

        // Panic through warmup drops the instance; subsequent paths must fail
        // with the mapped rebuild error wording.
        let err = catch_panic(|| backend.warmup_once(4, 4)).unwrap_err();
        assert!(err.to_string().contains("boom: warmup panic"));

        let err = backend.recognize_image(&img).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OcrModel(msg) if msg == "OCR backend rebuild failed: model file missing"),
            "unexpected error: {err:?}"
        );

        // Each failed rebuild leaves the backend absent, so the next path
        // reports the same mapped error in its own result shape.
        let images = [&img];
        let batch = backend
            .recognize_images(&images, &mut |_| {})
            .expect("rebuild failure on batch path is Some(Err(..))");
        assert!(
            matches!(&batch, Err(PdfukeiError::OcrModel(msg)) if msg == "OCR backend rebuild failed: model file missing"),
            "unexpected error: {batch:?}"
        );

        let mut iter = std::iter::once(Ok(ok_image()));
        let stream = backend
            .recognize_page_stream(1, &mut iter, &mut |_| {}, None)
            .expect("rebuild failure on stream path is Some(Err(..))");
        assert!(
            matches!(&stream, Err(PdfukeiError::OcrModel(msg)) if msg == "OCR backend rebuild failed: model file missing"),
            "unexpected error: {stream:?}"
        );
    }

    #[test]
    fn warmup_and_recognize_drop_on_panic_then_reuse_after_rebuild() {
        // Warmup panic also drops the instance and rebuilds lazily; successful
        // calls after the rebuild reuse that single new instance.
        let rebuilds = Rc::new(Cell::new(0usize));
        let second_warmups = Rc::new(Cell::new(0usize));
        let second_recognizes = Rc::new(Cell::new(0usize));
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                panic_on_warmup: true,
                ..FakeOcrBackend::default()
            }),
            {
                let rebuilds = rebuilds.clone();
                let second_warmups = second_warmups.clone();
                let second_recognizes = second_recognizes.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeOcrBackend {
                        warmups: second_warmups.clone(),
                        recognizes: second_recognizes.clone(),
                        ..FakeOcrBackend::default()
                    }) as Box<dyn OcrBackend>)
                }
            },
        );
        let err = catch_panic(|| backend.warmup_once(4, 4)).unwrap_err();
        assert!(err.to_string().contains("boom: warmup panic"));
        assert_eq!(rebuilds.get(), 0);

        let img = ok_image();
        backend.warmup_once(4, 4).unwrap();
        backend.recognize_image(&img).unwrap();
        backend.recognize_image(&img).unwrap();
        assert_eq!(rebuilds.get(), 1);
        assert_eq!(second_warmups.get(), 1);
        assert_eq!(second_recognizes.get(), 2, "fresh instance is reused");
    }

    #[test]
    fn progress_and_cancel_propagate_through_stream_rebuild() {
        let seen = RefCell::new(Vec::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeOcrBackend {
                supports_stream: true,
                panic_on_stream: true,
                ..FakeOcrBackend::default()
            }),
            || {
                Ok(Box::new(FakeOcrBackend {
                    supports_stream: true,
                    ..FakeOcrBackend::default()
                }) as Box<dyn OcrBackend>)
            },
        );
        let mut iter = std::iter::once(Ok(ok_image()));
        let _ = catch_panic(|| {
            backend.recognize_page_stream(1, &mut iter, &mut |_| {}, Some(cancel.as_ref()))
        })
        .unwrap_err();

        let mut iter = vec![Ok(ok_image()), Ok(ok_image())].into_iter();
        let res = backend
            .recognize_page_stream(
                2,
                &mut iter,
                &mut |done| seen.borrow_mut().push(done),
                Some(cancel.as_ref()),
            )
            .expect("stream result")
            .unwrap();
        assert_eq!(res.len(), 2);
        assert_eq!(*seen.borrow(), vec![1, 2]);
    }
}
