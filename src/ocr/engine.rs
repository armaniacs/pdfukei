//! OCR engine registry: engine id -> model variants -> backend factory.

use super::model_store::ModelProgressFn;
use super::{OcrBackend, OcrOptions};
use crate::{PdfukeiError, Result};

/// Engine used when none is requested.
pub const DEFAULT_ENGINE_ID: &str = "orono-tiny";

/// Environment variable selecting the engine when `--ocr-engine` is omitted.
pub const ENV_OCR_ENGINE: &str = "PDFUKEI_OCR_ENGINE";

/// Builds a ready-to-run backend for an already-validated `variant`.
///
/// `progress` receives model download notifications; factories that download nothing ignore it.
pub type BackendFactory =
    fn(&OcrOptions, &str, Option<ModelProgressFn<'_>>) -> Result<Box<dyn OcrBackend>>;

/// Execution profile controlling OCR concurrency and memory budget tuning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OcrExecutionProfile {
    /// Interactive CLI/GUI foreground OCR (balances speed and peak RSS).
    #[default]
    Foreground,
    /// Speculative background OCR (throttled to avoid starving foreground work).
    Background,
}

/// Static description of one OCR engine compiled into this build.
///
/// Every field is mandatory and descriptors are built with struct literals, so
/// adding an engine without filling in all factories (including
/// [`Self::build_local_speculative`]) is a compile-time E0063 error.
#[derive(Clone, Copy)]
pub struct EngineDescriptor {
    pub id: &'static str,
    pub variants: &'static [&'static str],
    pub default_variant: &'static str,
    pub build: BackendFactory,
    /// Build a backend using only locally present models (never downloads).
    pub build_local: BackendFactory,
    /// Build a local-only backend throttled for speculative background execution.
    /// Kept separate from [`Self::build_local`] so background tuning cannot be lost.
    pub build_local_speculative: BackendFactory,
    /// Whether the engine's model files for the already-resolved `variant` are
    /// present locally (no download). Implementations must not re-resolve the
    /// variant from `options.model`; `resolve_engine` is the single source of truth.
    pub is_locally_ready: fn(&OcrOptions, &str) -> bool,
}

/// Engines compiled into this build. Optional engines are appended behind `#[cfg(feature = ...)]`.
pub fn registry() -> Vec<EngineDescriptor> {
    // The default engine comes first: the GUI renders engines in registry order.
    vec![
        super::engines::orono_tiny::DESCRIPTOR,
        super::engines::pp_ocrv6::DESCRIPTOR,
    ]
}

/// Look up `engine` in `registry` and validate `model` (engine default when `None`).
pub fn resolve_engine<'a>(
    registry: &'a [EngineDescriptor],
    engine: &str,
    model: Option<&str>,
) -> Result<(&'a EngineDescriptor, &'static str)> {
    let desc =
        registry
            .iter()
            .find(|d| d.id == engine)
            .ok_or_else(|| PdfukeiError::UnknownOcrEngine {
                id: engine.to_string(),
                available: registry.iter().map(|d| d.id).collect::<Vec<_>>().join(", "),
            })?;
    let variant = match model {
        None => desc.default_variant,
        Some(m) => desc
            .variants
            .iter()
            .copied()
            .find(|v| *v == m)
            .ok_or_else(|| PdfukeiError::UnsupportedOcrModel {
                engine: desc.id.to_string(),
                variant: m.to_string(),
                supported: desc.variants.join(", "),
            })?,
    };
    Ok((desc, variant))
}

/// Build a backend from an explicit registry (used by tests to inject engines).
pub fn build_backend_in(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
) -> Result<Box<dyn OcrBackend>> {
    build_backend_in_with_progress(registry, options, None)
}

/// [`build_backend_in`] reporting model download progress to `progress`.
pub fn build_backend_in_with_progress(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Box<dyn OcrBackend>> {
    options.validate_bounds()?;
    let (desc, variant) = resolve_engine(registry, &options.engine, options.model.as_deref())?;
    (desc.build)(options, variant, progress)
}

/// Build the backend selected by `options.engine` / `options.model` from the compiled-in registry.
pub fn build_backend(options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    build_backend_with_progress(options, None)
}

/// [`build_backend`] reporting model download progress to `progress`.
pub fn build_backend_with_progress(
    options: &OcrOptions,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Box<dyn OcrBackend>> {
    build_backend_in_with_progress(&registry(), options, progress)
}

/// Build the selected backend without any possibility of network download.
pub fn build_local_backend(options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    build_local_backend_in(&registry(), options)
}

/// [`build_local_backend`] from an explicit registry (used by tests to inject engines).
pub fn build_local_backend_in(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
) -> Result<Box<dyn OcrBackend>> {
    options.validate_bounds()?;
    let (desc, variant) = resolve_engine(registry, &options.engine, options.model.as_deref())?;
    (desc.build_local)(options, variant, None)
}

/// Build the selected backend for speculative background execution without network download.
pub fn build_local_speculative_backend(options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    build_local_speculative_backend_in(&registry(), options)
}

/// [`build_local_speculative_backend`] from an explicit registry (used by tests to inject engines).
pub fn build_local_speculative_backend_in(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
) -> Result<Box<dyn OcrBackend>> {
    options.validate_bounds()?;
    let (desc, variant) = resolve_engine(registry, &options.engine, options.model.as_deref())?;
    (desc.build_local_speculative)(options, variant, None)
}

/// Human-readable engine list printed by `--list-ocr-engines`.
pub fn format_engine_list(registry: &[EngineDescriptor]) -> String {
    registry
        .iter()
        .map(|d| {
            let note = if d.id == DEFAULT_ENGINE_ID {
                " [recommended, default engine]"
            } else {
                ""
            };
            format!(
                "{}: variants {} (default: {}){}\n",
                d.id,
                d.variants.join(", "),
                d.default_variant,
                note
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod test_support {
    use image::DynamicImage;

    use super::*;
    use crate::ocr::OcrRawLine;
    use crate::ocr::model_store::ModelDownloadProgress;

    pub struct DummyBackend {
        variant: String,
    }

    impl OcrBackend for DummyBackend {
        fn engine_id(&self) -> &str {
            "dummy"
        }

        fn model_variant(&self) -> &str {
            &self.variant
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            let quad = [[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]];
            Ok(vec![OcrRawLine {
                text: "dummy".to_string(),
                confidence: 0.9,
                quad,
                polygon: quad.to_vec(),
            }])
        }
    }

    pub(super) fn build_dummy(
        _options: &OcrOptions,
        variant: &str,
        progress: Option<ModelProgressFn<'_>>,
    ) -> Result<Box<dyn OcrBackend>> {
        if let Some(report) = progress {
            report(&ModelDownloadProgress {
                file_name: "dummy.bin".to_string(),
                file_index: 0,
                file_count: 1,
                bytes_done: 0,
                bytes_total: None,
            });
        }
        Ok(Box::new(DummyBackend {
            variant: variant.to_string(),
        }))
    }

    fn dummy_local_ready(_options: &OcrOptions, _variant: &str) -> bool {
        false
    }

    pub const DUMMY: EngineDescriptor = EngineDescriptor {
        id: "dummy",
        variants: &["tiny", "big"],
        default_variant: "tiny",
        build: build_dummy,
        build_local: build_dummy,
        build_local_speculative: build_dummy,
        is_locally_ready: dummy_local_ready,
    };
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::test_support::DUMMY;
    use super::*;

    static LOCAL_CALLS: AtomicUsize = AtomicUsize::new(0);
    static LOCAL_SPECULATIVE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static LOCAL_VARIANT: Mutex<Option<String>> = Mutex::new(None);
    static LOCAL_SPECULATIVE_VARIANT: Mutex<Option<String>> = Mutex::new(None);
    static READY_VARIANT: Mutex<Option<String>> = Mutex::new(None);

    fn record_local(
        options: &OcrOptions,
        variant: &str,
        progress: Option<ModelProgressFn<'_>>,
    ) -> Result<Box<dyn OcrBackend>> {
        LOCAL_CALLS.fetch_add(1, Ordering::SeqCst);
        *LOCAL_VARIANT.lock().unwrap() = Some(variant.to_string());
        super::test_support::build_dummy(options, variant, progress)
    }

    fn record_local_speculative(
        options: &OcrOptions,
        variant: &str,
        progress: Option<ModelProgressFn<'_>>,
    ) -> Result<Box<dyn OcrBackend>> {
        LOCAL_SPECULATIVE_CALLS.fetch_add(1, Ordering::SeqCst);
        *LOCAL_SPECULATIVE_VARIANT.lock().unwrap() = Some(variant.to_string());
        super::test_support::build_dummy(options, variant, progress)
    }

    fn record_ready(_options: &OcrOptions, variant: &str) -> bool {
        *READY_VARIANT.lock().unwrap() = Some(variant.to_string());
        true
    }

    const RECORDING: EngineDescriptor = EngineDescriptor {
        id: "recording",
        variants: &["tiny", "big"],
        default_variant: "tiny",
        build: super::test_support::build_dummy,
        build_local: record_local,
        build_local_speculative: record_local_speculative,
        is_locally_ready: record_ready,
    };

    #[test]
    fn default_build_registers_orono_tiny_first_then_pp_ocrv6() {
        let reg = registry();
        assert_eq!(reg.len(), 2);
        assert_eq!(DEFAULT_ENGINE_ID, "orono-tiny");
        assert_eq!(reg[0].id, DEFAULT_ENGINE_ID);
        assert_eq!(reg[0].variants, &["tiny"]);
        assert_eq!(reg[0].default_variant, "tiny");
        assert_eq!(reg[1].id, "pp-ocrv6");
        assert_eq!(reg[1].variants, &["small", "medium"]);
        assert_eq!(reg[1].default_variant, "medium");
    }

    #[test]
    fn format_engine_list_marks_default_engine_as_recommended() {
        let text = format_engine_list(&registry());
        assert_eq!(
            text,
            "orono-tiny: variants tiny (default: tiny) [recommended, default engine]\n\
             pp-ocrv6: variants small, medium (default: medium)\n"
        );
    }

    #[test]
    fn resolve_uses_default_variant_when_model_omitted() {
        let reg = [DUMMY];
        let (desc, variant) = resolve_engine(&reg, "dummy", None).unwrap();
        assert_eq!(desc.id, "dummy");
        assert_eq!(variant, "tiny");
        let (_, variant) = resolve_engine(&reg, "dummy", Some("big")).unwrap();
        assert_eq!(variant, "big");
    }

    #[test]
    fn resolve_rejects_unknown_engine_listing_available_ids() {
        let reg = [DUMMY];
        let err = resolve_engine(&reg, "nope", None).err().unwrap();
        assert!(matches!(err, PdfukeiError::UnknownOcrEngine { .. }));
        let msg = err.to_string();
        assert!(msg.contains("'nope'"), "{msg}");
        assert!(msg.contains("available: dummy"), "{msg}");
        assert!(msg.contains("cargo feature"), "{msg}");
    }

    #[test]
    fn resolve_rejects_unsupported_variant_listing_supported() {
        let reg = [DUMMY];
        let err = resolve_engine(&reg, "dummy", Some("xl")).err().unwrap();
        assert!(matches!(err, PdfukeiError::UnsupportedOcrModel { .. }));
        assert_eq!(
            err.to_string(),
            "OCR engine 'dummy' does not support model variant 'xl' (supported: tiny, big)"
        );
    }

    #[test]
    fn build_backend_in_dispatches_to_selected_engine() {
        let opts = OcrOptions {
            engine: "dummy".to_string(),
            model: Some("big".to_string()),
            ..OcrOptions::default()
        };
        let backend = build_backend_in(&[DUMMY], &opts).unwrap();
        assert_eq!(backend.engine_id(), "dummy");
        assert_eq!(backend.model_variant(), "big");
    }

    #[test]
    fn build_backend_in_with_progress_passes_callback_to_factory() {
        let opts = OcrOptions {
            engine: "dummy".to_string(),
            ..OcrOptions::default()
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let cb = |p: &super::super::model_store::ModelDownloadProgress| {
            seen.borrow_mut().push(p.file_name.clone());
        };
        build_backend_in_with_progress(&[DUMMY], &opts, Some(&cb)).unwrap();
        assert_eq!(*seen.borrow(), vec!["dummy.bin".to_string()]);

        build_backend_in_with_progress(&[DUMMY], &opts, None).unwrap();
        assert_eq!(seen.borrow().len(), 1);
    }

    #[test]
    fn build_backend_in_validates_bounds_before_engine_lookup() {
        let opts = OcrOptions {
            engine: "nope".to_string(),
            min_score: 2.0,
            ..OcrOptions::default()
        };
        let err = build_backend_in(&[DUMMY], &opts).err().unwrap();
        assert!(matches!(err, PdfukeiError::InvalidOcrMinScore(_)), "{err}");
    }

    #[test]
    fn local_and_speculative_builders_dispatch_to_their_own_factory() {
        LOCAL_CALLS.store(0, Ordering::SeqCst);
        LOCAL_SPECULATIVE_CALLS.store(0, Ordering::SeqCst);
        *LOCAL_VARIANT.lock().unwrap() = None;
        *LOCAL_SPECULATIVE_VARIANT.lock().unwrap() = None;

        let opts = OcrOptions {
            engine: "recording".to_string(),
            model: Some("big".to_string()),
            ..OcrOptions::default()
        };
        let backend = build_local_backend_in(&[RECORDING], &opts).unwrap();
        assert_eq!(backend.engine_id(), "dummy");
        assert_eq!(backend.model_variant(), "big");
        assert_eq!(LOCAL_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(LOCAL_SPECULATIVE_CALLS.load(Ordering::SeqCst), 0);
        assert_eq!(LOCAL_VARIANT.lock().unwrap().as_deref(), Some("big"));

        let backend = build_local_speculative_backend_in(&[RECORDING], &opts).unwrap();
        assert_eq!(backend.engine_id(), "dummy");
        assert_eq!(backend.model_variant(), "big");
        assert_eq!(LOCAL_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(LOCAL_SPECULATIVE_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(
            LOCAL_SPECULATIVE_VARIANT.lock().unwrap().as_deref(),
            Some("big")
        );

        // Omitted model resolves to the default variant once and passes it through.
        let default_opts = OcrOptions {
            engine: "recording".to_string(),
            ..OcrOptions::default()
        };
        let backend = build_local_speculative_backend_in(&[RECORDING], &default_opts).unwrap();
        assert_eq!(backend.model_variant(), "tiny");
        assert_eq!(LOCAL_SPECULATIVE_CALLS.load(Ordering::SeqCst), 2);
        assert_eq!(
            LOCAL_SPECULATIVE_VARIANT.lock().unwrap().as_deref(),
            Some("tiny")
        );
    }

    #[test]
    fn is_locally_ready_receives_resolved_variant() {
        *READY_VARIANT.lock().unwrap() = None;
        let opts = OcrOptions {
            engine: "recording".to_string(),
            model: Some("big".to_string()),
            ..OcrOptions::default()
        };
        let (desc, variant) =
            resolve_engine(&[RECORDING], &opts.engine, opts.model.as_deref()).unwrap();
        assert_eq!(variant, "big");
        assert!((desc.is_locally_ready)(&opts, variant));
        assert_eq!(READY_VARIANT.lock().unwrap().as_deref(), Some("big"));
    }

    #[test]
    fn local_builders_preserve_unknown_engine_and_unsupported_variant_errors() {
        let unknown = OcrOptions {
            engine: "nope".to_string(),
            ..OcrOptions::default()
        };
        let spec_err = build_local_speculative_backend_in(&[DUMMY], &unknown)
            .err()
            .unwrap();
        assert!(matches!(spec_err, PdfukeiError::UnknownOcrEngine { .. }));
        assert!(spec_err.to_string().contains("available: dummy"));
        let local_err = build_local_backend_in(&[DUMMY], &unknown).err().unwrap();
        assert!(matches!(local_err, PdfukeiError::UnknownOcrEngine { .. }));
        assert_eq!(local_err.to_string(), spec_err.to_string());

        let bad = OcrOptions {
            engine: "dummy".to_string(),
            model: Some("xl".to_string()),
            ..OcrOptions::default()
        };
        let spec_err = build_local_speculative_backend_in(&[DUMMY], &bad)
            .err()
            .unwrap();
        assert!(matches!(spec_err, PdfukeiError::UnsupportedOcrModel { .. }));
        assert_eq!(
            spec_err.to_string(),
            "OCR engine 'dummy' does not support model variant 'xl' (supported: tiny, big)"
        );
        assert!(!(DUMMY.is_locally_ready)(&bad, "tiny"));
    }

    #[test]
    fn format_engine_list_shows_variants_and_default() {
        let text = format_engine_list(&[DUMMY]);
        assert_eq!(text, "dummy: variants tiny, big (default: tiny)\n");
    }
}
