//! Orono Tiny engine backed by the `orono-tiny` crate (`tract` runtime, pure Rust).

use std::ops::ControlFlow;

use image::DynamicImage;
use orono_tiny::{OronoConfig, OronoOcr, PagesOptions, TextLine};

use crate::ocr::engine::EngineDescriptor;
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
    is_locally_ready,
};

fn is_locally_ready(options: &OcrOptions) -> bool {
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

fn context_with_download_policy(options: &OcrOptions, allow_download: bool) -> OronoStoreContext {
    let mut ctx = OronoStoreContext::from_process_env(options.model_dir.clone());
    ctx.allow_download &= allow_download;
    ctx
}

/// `OcrBackend` over one [`OronoOcr`] instance reused across pages.
pub struct OronoBackend {
    ocr: OronoOcr,
    source: OcrModelSource,
    warmed_up: bool,
}

impl OronoBackend {
    /// Load the four model files from `dir` (digests are verified by `orono-tiny`).
    pub fn from_dir(dir: &std::path::Path, source: OcrModelSource) -> Result<Self> {
        let ocr = OronoOcr::from_dir(dir, OronoConfig::default())
            .map_err(|e| PdfukeiError::OcrModel(format!("Failed to initialize orono-tiny: {e}")))?;
        Ok(Self {
            ocr,
            source,
            warmed_up: false,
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
        // The detector always letterboxes onto a fixed 1024x1024 canvas, so the page size is irrelevant.
        if !self.warmed_up {
            self.ocr.warmup().map_err(|e| {
                PdfukeiError::OcrInference(format!("OCR engine warmup failed: {e}"))
            })?;
            self.warmed_up = true;
        }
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
        self.ocr.recognize_pages_with(
            images.iter().copied(),
            &PagesOptions::default(),
            |index, result| {
                slots[index] = Some(
                    result
                        .map(|lines| lines.into_iter().map(to_raw_line).collect())
                        .map_err(|e| PdfukeiError::OcrInference(e.to_string())),
                );
                done += 1;
                on_page_done(done);
                ControlFlow::Continue(())
            },
        );
        let mut pages = Vec::with_capacity(total);
        for slot in slots {
            match slot {
                Some(Ok(lines)) => pages.push(lines),
                Some(Err(err)) => return Some(Err(err)),
                None => {
                    return Some(Err(PdfukeiError::OcrInference(
                        "orono-tiny did not return a result for every page".to_string(),
                    )));
                }
            }
        }
        Some(Ok(pages))
    }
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
}
