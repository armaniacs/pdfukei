//! Orono Tiny engine backed by the `orono-tiny` crate (`tract` runtime, pure Rust).

use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use image::DynamicImage;
use orono_tiny::{OronoConfig, OronoOcr, PagesOptions, TextLine};

use crate::cancel::check_cancel;
use crate::ocr::engine::{EngineDescriptor, OcrExecutionProfile};
use crate::ocr::model_store::{ModelProgressFn, OcrModelSource};
use crate::ocr::orono_model_store::{
    OronoStoreContext, is_orono_model_available_locally, resolve_orono_model_dir_with_progress,
};
use crate::ocr::{OcrBackend, OcrOptions, OcrRawLine};
use crate::{PdfukeiError, Result};

/// Registry id of this engine.
pub const ENGINE_ID: &str = "orono-tiny";

/// The only model variant upstream publishes.
pub const VARIANT: &str = "tiny";

/// Registry entry for Orono Tiny.
pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_ID,
    variants: &[VARIANT],
    default_variant: VARIANT,
    build: build_backend,
    build_local: build_backend_local,
    build_local_speculative: build_speculative_local_backend,
    is_locally_ready,
};

fn is_locally_ready(options: &OcrOptions, _variant: &str) -> bool {
    let ctx = OronoStoreContext::from_process_env(options.model_dir.clone());
    is_orono_model_available_locally(&ctx)
}

fn build_backend(
    options: &OcrOptions,
    variant: &str,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Box<dyn OcrBackend>> {
    build_backend_with_download(options, variant, progress, true)
}

fn build_backend_local(
    options: &OcrOptions,
    variant: &str,
    progress: Option<ModelProgressFn<'_>>,
) -> Result<Box<dyn OcrBackend>> {
    build_backend_with_download(options, variant, progress, false)
}

/// Shared factory for normal and local-only backend builds; `allow_download`
/// can only narrow the process-environment offline policy, never widen it.
fn build_backend_with_download(
    options: &OcrOptions,
    _variant: &str,
    progress: Option<ModelProgressFn<'_>>,
    allow_download: bool,
) -> Result<Box<dyn OcrBackend>> {
    let ctx = context_with_download_policy(options, allow_download);
    let resolved = resolve_orono_model_dir_with_progress(&ctx, progress)?;
    Ok(Box::new(OronoBackend::from_dir(
        &resolved.dir,
        resolved.source,
    )?))
}

/// Per-slot memory budget (352 MiB) allowing normal A4 pages (~338 MiB) in parallel
/// while serializing oversized ~4096 px pages (~368 MiB).
const PAGE_BUDGET_PER_SLOT_BYTES: usize = 352 * 1024 * 1024;

/// Computed runtime concurrency, detector thread cap, and page memory budget for `orono-tiny`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OronoRuntimeTuning {
    pub(crate) page_concurrency: usize,
    pub(crate) detector_threads: Option<usize>,
    pub(crate) page_memory_budget_bytes: Option<usize>,
}

/// Choose empirically tuned `orono-tiny` parameters for foreground or background execution.
///
/// `plan_cache_capacity` is intentionally left unset because Stage 1 benchmarks showed its
/// internal mutex serializes multi-page inference and increases peak RSS.
pub(crate) fn compute_orono_tuning(
    available_parallelism: usize,
    profile: OcrExecutionProfile,
) -> OronoRuntimeTuning {
    let avail = available_parallelism.max(1);
    match profile {
        OcrExecutionProfile::Foreground => {
            // 5 in-flight pages on 8+ logical cores measured 16p 11.24→9.20s and
            // 32p 22.80→19.31s vs 3 (identical output; +0.16–0.17 GiB peak RSS).
            let page_concurrency = if avail >= 8 {
                5
            } else if avail >= 6 {
                3
            } else {
                avail.min(2)
            };
            let page_memory_budget_bytes = (page_concurrency > 1)
                .then(|| page_concurrency.checked_mul(PAGE_BUDGET_PER_SLOT_BYTES))
                .flatten();
            OronoRuntimeTuning {
                page_concurrency,
                detector_threads: None,
                page_memory_budget_bytes,
            }
        }
        OcrExecutionProfile::Background => OronoRuntimeTuning {
            page_concurrency: 1,
            detector_threads: Some(avail.min(2)),
            page_memory_budget_bytes: None,
        },
    }
}

/// Build a local-only backend throttled for speculative background execution.
pub(crate) fn build_speculative_local_backend(
    options: &OcrOptions,
    _variant: &str,
    _progress: Option<ModelProgressFn<'_>>,
) -> Result<Box<dyn OcrBackend>> {
    let ctx = context_with_download_policy(options, false);
    let resolved = resolve_orono_model_dir_with_progress(&ctx, None)?;
    Ok(Box::new(OronoBackend::from_dir_with_profile(
        &resolved.dir,
        resolved.source,
        OcrExecutionProfile::Background,
    )?))
}

fn context_with_download_policy(options: &OcrOptions, allow_download: bool) -> OronoStoreContext {
    let mut ctx = OronoStoreContext::from_process_env(options.model_dir.clone());
    ctx.allow_download &= allow_download;
    ctx
}

/// `OcrBackend` over one [`OronoOcr`] instance reused across pages.
pub struct OronoBackend {
    ocr: OronoOcr,
    source: OcrModelSource,
    page_concurrency: usize,
}

impl OronoBackend {
    /// Load the four model files from `dir` with the foreground execution profile.
    pub fn from_dir(dir: &std::path::Path, source: OcrModelSource) -> Result<Self> {
        Self::from_dir_with_profile(dir, source, OcrExecutionProfile::Foreground)
    }

    /// Load the four model files from `dir` tuned for `profile`.
    pub fn from_dir_with_profile(
        dir: &std::path::Path,
        source: OcrModelSource,
        profile: OcrExecutionProfile,
    ) -> Result<Self> {
        let avail = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let tuning = compute_orono_tuning(avail, profile);
        let config = OronoConfig::default()
            .with_detector_threads(tuning.detector_threads)
            .with_page_memory_budget_bytes(tuning.page_memory_budget_bytes);
        let ocr = OronoOcr::from_dir(dir, config)
            .map_err(|e| PdfukeiError::OcrModel(format!("Failed to initialize orono-tiny: {e}")))?;
        Ok(Self {
            ocr,
            source,
            page_concurrency: tuning.page_concurrency,
        })
    }
}

/// Convert one upstream line into the engine-neutral raw line.
pub fn to_raw_line(line: TextLine) -> OcrRawLine {
    let quad = line.quad.map(|[x, y]| [f64::from(x), f64::from(y)]);
    let mut polygon: Vec<[f64; 2]> = line
        .polygon
        .iter()
        .map(|&[x, y]| [f64::from(x), f64::from(y)])
        .collect();
    // A contour below 4 points cannot outline a line; the rotated quad always can.
    if polygon.len() < 4 {
        polygon = quad.to_vec();
    }
    OcrRawLine {
        text: line.text,
        confidence: f64::from(line.recognition_confidence),
        quad,
        polygon,
    }
}

impl OcrBackend for OronoBackend {
    fn model_source(&self) -> OcrModelSource {
        self.source
    }

    fn engine_id(&self) -> &str {
        ENGINE_ID
    }

    fn model_variant(&self) -> &str {
        VARIANT
    }

    fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
        // `plan_cache_capacity` stays at its default (0 / shape-generic plans), so
        // the upstream `warmup()` dummy detector + 8 recognizer passes build no
        // reusable per-shape plans and only add fixed startup latency (~0.22s on
        // an 8-core Apple M1). The first real page builds the two generic plans
        // on demand through the same guarded inference path.
        Ok(())
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        let lines = self
            .ocr
            .recognize(image)
            .map_err(|e| PdfukeiError::OcrInference(e.to_string()))?;
        Ok(lines.into_iter().map(to_raw_line).collect())
    }

    fn recognize_images(
        &mut self,
        images: &[&DynamicImage],
        on_page_done: &mut dyn FnMut(usize),
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        let total = images.len();
        let mut slots: Vec<Option<Result<Vec<OcrRawLine>>>> = (0..total).map(|_| None).collect();
        let mut done = 0usize;
        let pages_opts = PagesOptions::new().with_concurrency(self.page_concurrency);
        self.ocr
            .recognize_pages_with(images.iter().copied(), &pages_opts, |index, result| {
                slots[index] = Some(
                    result
                        .map(|lines| lines.into_iter().map(to_raw_line).collect())
                        .map_err(|e| PdfukeiError::OcrInference(e.to_string())),
                );
                done += 1;
                on_page_done(done);
                ControlFlow::Continue(())
            });
        Some(drain_page_slots(slots))
    }

    fn supports_page_stream(&self) -> bool {
        true
    }

    fn recognize_page_stream(
        &mut self,
        total_pages: usize,
        pages: &mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
        on_page_done: &mut dyn FnMut(usize),
        cancel: Option<&AtomicBool>,
    ) -> Option<Result<Vec<Vec<OcrRawLine>>>> {
        struct PageStreamAdapter<'a> {
            iter: &'a mut (dyn Iterator<Item = Result<DynamicImage>> + Send),
            cancel: Option<&'a AtomicBool>,
            first_err: &'a Mutex<Option<PdfukeiError>>,
        }

        impl Iterator for PageStreamAdapter<'_> {
            type Item = DynamicImage;

            fn next(&mut self) -> Option<Self::Item> {
                if let Err(err) = check_cancel(self.cancel) {
                    record_first_err(self.first_err, err);
                    return None;
                }
                if self
                    .first_err
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some()
                {
                    return None;
                }
                match self.iter.next() {
                    Some(Ok(img)) => Some(img),
                    Some(Err(err)) => {
                        record_first_err(self.first_err, err);
                        None
                    }
                    None => None,
                }
            }
        }

        let first_err = Mutex::new(None);
        let adapter = PageStreamAdapter {
            iter: pages,
            cancel,
            first_err: &first_err,
        };
        let mut slots: Vec<Option<Result<Vec<OcrRawLine>>>> =
            (0..total_pages).map(|_| None).collect();
        let mut done = 0usize;
        let pages_opts = PagesOptions::new().with_concurrency(self.page_concurrency);
        self.ocr
            .recognize_pages_with(adapter, &pages_opts, |index, result| {
                if index >= total_pages {
                    record_first_err(
                        &first_err,
                        PdfukeiError::OcrInference(
                            "orono-tiny returned an out-of-range page index".to_string(),
                        ),
                    );
                    return ControlFlow::Break(());
                }
                let mapped = result
                    .map(|lines| lines.into_iter().map(to_raw_line).collect())
                    .map_err(|e| PdfukeiError::OcrInference(e.to_string()));
                match mapped {
                    Ok(lines) => {
                        slots[index] = Some(Ok(lines));
                    }
                    Err(err) => {
                        record_first_err(&first_err, err);
                        return ControlFlow::Break(());
                    }
                }
                if check_cancel(cancel).is_err()
                    || first_err
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_some()
                {
                    return ControlFlow::Break(());
                }
                done += 1;
                on_page_done(done);
                ControlFlow::Continue(())
            });

        if let Some(err) = first_err.into_inner().unwrap_or_else(|e| e.into_inner()) {
            return Some(Err(err));
        }
        if let Err(err) = check_cancel(cancel) {
            return Some(Err(err));
        }
        Some(drain_page_slots(slots))
    }
}

fn record_first_err(slot: &Mutex<Option<PdfukeiError>>, err: PdfukeiError) {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(err);
    }
}

fn drain_page_slots(slots: Vec<Option<Result<Vec<OcrRawLine>>>>) -> Result<Vec<Vec<OcrRawLine>>> {
    let mut pages = Vec::with_capacity(slots.len());
    let mut missing_slot = false;
    for slot in slots {
        match slot {
            Some(Ok(lines)) => pages.push(lines),
            // Surface any real page error even if an earlier slot remained unfilled
            // because `recognize_pages_with` dropped in-flight pages on `Break`.
            Some(Err(err)) => return Err(err),
            None => missing_slot = true,
        }
    }
    if missing_slot {
        return Err(PdfukeiError::OcrInference(
            "orono-tiny did not return a result for every page".to_string(),
        ));
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use orono_tiny::Orientation;

    use super::*;

    fn sample_line(polygon: Vec<[f32; 2]>) -> TextLine {
        TextLine {
            text: "縦書き".to_string(),
            orientation: Orientation::Vertical,
            quad: [[10.0, 20.0], [30.0, 20.0], [30.0, 120.0], [10.0, 120.0]],
            polygon,
            detection_score: 0.9,
            recognition_confidence: 0.75,
        }
    }

    #[test]
    fn build_backend_and_local_differ_only_in_download_permission() {
        let options = OcrOptions {
            model_dir: Some(std::path::PathBuf::from("/tmp/pdfukei-test-orono-model")),
            ..OcrOptions::default()
        };
        let baseline = OronoStoreContext::from_process_env(options.model_dir.clone());
        let normal = context_with_download_policy(&options, true);
        let local = context_with_download_policy(&options, false);
        assert_eq!(normal.explicit_dir, local.explicit_dir);
        assert_eq!(normal.env_dir, local.env_dir);
        assert_eq!(normal.bundled_dirs, local.bundled_dirs);
        assert_eq!(normal.cache_dir, local.cache_dir);
        assert_eq!(normal.download_base_url, local.download_base_url);
        assert_eq!(
            normal.expected_hashes_override,
            local.expected_hashes_override
        );
        assert_eq!(normal.allow_download, baseline.allow_download);
        assert!(!local.allow_download);
    }

    #[test]
    fn to_raw_line_maps_text_confidence_quad_and_polygon() {
        let polygon = vec![
            [9.0, 19.0],
            [31.0, 19.0],
            [31.0, 121.0],
            [9.0, 121.0],
            [9.0, 70.0],
        ];
        let raw = to_raw_line(sample_line(polygon.clone()));
        assert_eq!(raw.text, "縦書き");
        assert_eq!(raw.confidence, f64::from(0.75_f32));
        assert_eq!(
            raw.quad,
            [[10.0, 20.0], [30.0, 20.0], [30.0, 120.0], [10.0, 120.0]]
        );
        let expected: Vec<[f64; 2]> = polygon
            .iter()
            .map(|&[x, y]| [f64::from(x), f64::from(y)])
            .collect();
        assert_eq!(raw.polygon, expected);
    }

    #[test]
    fn to_raw_line_falls_back_to_quad_when_polygon_is_degenerate() {
        let raw = to_raw_line(sample_line(vec![[1.0, 2.0], [3.0, 4.0]]));
        assert_eq!(raw.polygon.len(), 4);
        assert_eq!(raw.polygon, raw.quad.to_vec());
    }

    #[test]
    fn descriptor_registers_background_factory_separately_from_foreground() {
        use crate::ocr::engine::BackendFactory;

        let local: BackendFactory = build_backend_local;
        let background: BackendFactory = build_speculative_local_backend;
        assert!(std::ptr::fn_addr_eq(DESCRIPTOR.build_local, local));
        assert!(std::ptr::fn_addr_eq(
            DESCRIPTOR.build_local_speculative,
            background
        ));
        assert!(!std::ptr::fn_addr_eq(
            DESCRIPTOR.build_local,
            DESCRIPTOR.build_local_speculative
        ));
    }

    #[test]
    fn compute_orono_tuning_matches_foreground_and_background_profiles() {
        use crate::ocr::engine::OcrExecutionProfile;

        for (avail, expected_conc, expected_budget) in [
            (0usize, 1usize, None),
            (1, 1, None),
            (2, 2, Some(2 * PAGE_BUDGET_PER_SLOT_BYTES)),
            (4, 2, Some(2 * PAGE_BUDGET_PER_SLOT_BYTES)),
            (6, 3, Some(3 * PAGE_BUDGET_PER_SLOT_BYTES)),
            (8, 5, Some(5 * PAGE_BUDGET_PER_SLOT_BYTES)),
        ] {
            let fg = compute_orono_tuning(avail, OcrExecutionProfile::Foreground);
            assert_eq!(
                fg,
                OronoRuntimeTuning {
                    page_concurrency: expected_conc,
                    detector_threads: None,
                    page_memory_budget_bytes: expected_budget,
                },
                "foreground avail={avail}"
            );

            let bg = compute_orono_tuning(avail, OcrExecutionProfile::Background);
            assert_eq!(
                bg,
                OronoRuntimeTuning {
                    page_concurrency: 1,
                    detector_threads: Some(avail.clamp(1, 2)),
                    page_memory_budget_bytes: None,
                },
                "background avail={avail}"
            );
        }
    }

    #[test]
    fn drain_page_slots_surfaces_inference_error_over_unfilled_earlier_slot() {
        let slots = vec![None, Some(Err(PdfukeiError::OcrInference("boom".into())))];
        let err = drain_page_slots(slots).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::OcrInference(ref msg) if msg == "boom"),
            "expected underlying error, got {err:?}"
        );

        let missing_only = vec![None, Some(Ok(Vec::new()))];
        let err = drain_page_slots(missing_only).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::OcrInference(ref msg) if msg.contains("did not return a result")),
            "{err:?}"
        );
    }
}
