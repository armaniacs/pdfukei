//! PP-OCRv6 engine backed by `pure-onnx-ocr` (`tract-onnx`).

use image::DynamicImage;
use pure_onnx_ocr::{OcrEngine, OcrEngineBuilder, min_area_quad};

use crate::ocr::engine::EngineDescriptor;
use crate::ocr::model_store::{
    ModelProgressFn, ModelStoreContext, OcrModelSource, OcrModelVariant, ResolvedModelPaths,
    is_pp_ocr_model_available_locally, resolve_model_paths_with_progress,
};
use crate::ocr::{DEFAULT_OCR_DET_LIMIT_SIDE_LEN, OcrBackend, OcrOptions, OcrRawLine};
use crate::{PdfukeiError, Result};

/// Registry id of this engine.
pub const ENGINE_ID: &str = "pp-ocrv6";

/// Registry entry for PP-OCRv6 (`small` / `medium`).
pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_ID,
    variants: &["small", "medium"],
    default_variant: "medium",
    build: build_backend,
    build_local: build_backend_local,
    is_locally_ready,
};

fn is_locally_ready(options: &OcrOptions) -> bool {
    let variant_name = options
        .model
        .as_deref()
        .unwrap_or(DESCRIPTOR.default_variant);
    let Ok(variant) = variant_name.parse::<OcrModelVariant>() else {
        return false;
    };
    let ctx = ModelStoreContext::from_process_env(options.model_dir.clone());
    is_pp_ocr_model_available_locally(variant, &ctx)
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
    variant: &str,
    progress: Option<ModelProgressFn<'_>>,
    allow_download: bool,
) -> Result<Box<dyn OcrBackend>> {
    let variant: OcrModelVariant = variant.parse()?;
    let ctx = context_with_download_policy(options, allow_download);
    let resolved = resolve_model_paths_with_progress(variant, &ctx, progress)?;
    Ok(Box::new(PureOnnxOcrBackend::from_resolved(&resolved)?))
}

fn context_with_download_policy(options: &OcrOptions, allow_download: bool) -> ModelStoreContext {
    let mut ctx = ModelStoreContext::from_process_env(options.model_dir.clone());
    ctx.allow_download &= allow_download;
    ctx
}

/// Production `pure-onnx-ocr` (`tract-onnx`) backend that initializes `OcrEngine` once,
/// runs `warmup` once on the first page size, and reuses compiled plans across pages.
pub struct PureOnnxOcrBackend {
    engine: OcrEngine,
    source: OcrModelSource,
    variant: OcrModelVariant,
    warmed_up: bool,
    warmup_count: usize,
    run_count: usize,
}

impl PureOnnxOcrBackend {
    /// Build [`OcrEngine`] directly from already-resolved `det` and `rec` model directories.
    pub fn from_resolved(resolved: &ResolvedModelPaths) -> Result<Self> {
        let engine = OcrEngineBuilder::new()
            .det_model_dir(&resolved.det_dir)
            .rec_model_dir(&resolved.rec_dir)
            .det_postprocess_from_model_config(true)
            .det_limit_side_len(DEFAULT_OCR_DET_LIMIT_SIDE_LEN)
            .build()
            .map_err(|e| {
                PdfukeiError::OcrModel(format!("Failed to initialize pure-onnx-ocr: {e}"))
            })?;

        Ok(Self {
            engine,
            source: resolved.source,
            variant: resolved.variant,
            warmed_up: false,
            warmup_count: 0,
            run_count: 0,
        })
    }

    /// Number of times `OcrEngine::warmup` was executed on this backend instance.
    pub fn warmup_count(&self) -> usize {
        self.warmup_count
    }

    /// Number of page images processed by this single `OcrEngine` instance.
    pub fn run_count(&self) -> usize {
        self.run_count
    }
}

impl OcrBackend for PureOnnxOcrBackend {
    fn model_source(&self) -> OcrModelSource {
        self.source
    }

    fn engine_id(&self) -> &str {
        ENGINE_ID
    }

    fn model_variant(&self) -> &str {
        self.variant.as_code()
    }

    fn warmup_once(&mut self, width: u32, height: u32) -> Result<()> {
        if !self.warmed_up {
            self.engine.warmup(width, height).map_err(|e| {
                PdfukeiError::OcrInference(format!("OCR engine warmup failed: {e}"))
            })?;
            self.warmed_up = true;
            self.warmup_count += 1;
        }
        Ok(())
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        self.run_count += 1;
        let results = self
            .engine
            .run_from_image(image)
            .map_err(|e| PdfukeiError::OcrInference(e.to_string()))?;

        let mut lines = Vec::with_capacity(results.len());
        for r in results {
            let mut polygon: Vec<[f64; 2]> = r
                .bounding_box
                .exterior()
                .points()
                .map(|p| [p.x(), p.y()])
                .collect();
            // `geo_types::Polygon` closes its exterior ring (last == first); strip duplicate tail if >= 5 pts.
            if polygon.len() >= 5 && polygon.first() == polygon.last() {
                polygon.pop();
            }
            if polygon.len() < 4 {
                continue;
            }

            let quad = match min_area_quad(&r.bounding_box) {
                Some(q) => [
                    [q[0].0, q[0].1],
                    [q[1].0, q[1].1],
                    [q[2].0, q[2].1],
                    [q[3].0, q[3].1],
                ],
                None => fallback_aabb_quad(&polygon),
            };

            lines.push(OcrRawLine {
                text: r.text,
                confidence: f64::from(r.confidence),
                quad,
                polygon,
            });
        }
        Ok(lines)
    }
}

fn fallback_aabb_quad(polygon: &[[f64; 2]]) -> [[f64; 2]; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in polygon {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [
        [min_x, min_y],
        [max_x, min_y],
        [max_x, max_y],
        [min_x, max_y],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_backend_and_local_differ_only_in_download_permission() {
        let options = OcrOptions {
            model_dir: Some(std::path::PathBuf::from("/tmp/pdfukei-test-pp-ocr-model")),
            ..OcrOptions::default()
        };
        let baseline = ModelStoreContext::from_process_env(options.model_dir.clone());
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
    fn descriptor_variants_match_model_store_enum() {
        for v in DESCRIPTOR.variants {
            assert!(v.parse::<OcrModelVariant>().is_ok(), "variant {v}");
        }
        assert_eq!(
            DESCRIPTOR.default_variant,
            OcrModelVariant::default().as_code()
        );
    }
}
