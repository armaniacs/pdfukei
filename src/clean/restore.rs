//! Thin shared core adapter delegating document restoration to `doc-restoration`.
//!
//! No inference, masking, or manifest validation logic is duplicated here.

use std::path::Path;
use std::str::FromStr;

use doc_restoration::{
    ClassicalConfig, ModelManifest, RegionPolicy, RestorationError, RestorationMethod,
    RestoreRequest, Restorer, RestorerConfig, ScaleMode, TextRegionConfig,
};
use image::{DynamicImage, RgbImage};

use crate::clean::restoration_model_store::{
    RESTORE_1X_MODEL_ID, RESTORE_2X_MODEL_ID, RestoreStoreContext, resolve_restore_model_dir,
};
use crate::{PdfukeiError, Result};

/// Opt-in Layer 2 document restoration mode (`--restore-text`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreMode {
    /// Disabled (default): zero restoration code runs and output stays byte-identical.
    #[default]
    Off,
    /// Official v0.1.0 1x ONNX restoration model (`text-first-1x-aux-v0.1.0`).
    #[serde(rename = "1x")]
    Onnx1x,
    /// Official v0.1.0 2x ONNX super-resolution model (`text-first-2x-t128-v0.1.0`).
    #[serde(rename = "2x")]
    Onnx2x,
    /// Pure-Rust classical 1x print-like restoration (no model file required).
    #[serde(rename = "classical-1x")]
    Classical1x,
    /// Pure-Rust classical 2x print-like restoration (no model file required).
    #[serde(rename = "classical-2x")]
    Classical2x,
}

impl RestoreMode {
    /// Canonical CLI/JSON string identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Onnx1x => "1x",
            Self::Onnx2x => "2x",
            Self::Classical1x => "classical-1x",
            Self::Classical2x => "classical-2x",
        }
    }

    /// Official model id for ONNX modes, or `None` for off/classical modes.
    pub fn official_model_id(self) -> Option<&'static str> {
        match self {
            Self::Onnx1x => Some(RESTORE_1X_MODEL_ID),
            Self::Onnx2x => Some(RESTORE_2X_MODEL_ID),
            Self::Off | Self::Classical1x | Self::Classical2x => None,
        }
    }

    /// Whether this mode performs restoration at all.
    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

impl FromStr for RestoreMode {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "off" => Ok(Self::Off),
            "1x" => Ok(Self::Onnx1x),
            "2x" => Ok(Self::Onnx2x),
            "classical-1x" => Ok(Self::Classical1x),
            "classical-2x" => Ok(Self::Classical2x),
            other => Err(PdfukeiError::InvalidRestoreMode(other.to_string())),
        }
    }
}

/// Region policy for `--restore-region`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreRegion {
    /// Text-prioritized soft mask protecting photos and monochrome halftones.
    #[default]
    TextFirst,
    /// Uniform restoration across the whole page (useful for heavy shadows in 1x).
    FullPage,
}

impl RestoreRegion {
    /// Canonical CLI/JSON string identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TextFirst => "text-first",
            Self::FullPage => "full-page",
        }
    }
}

impl FromStr for RestoreRegion {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "text-first" => Ok(Self::TextFirst),
            "full-page" => Ok(Self::FullPage),
            other => Err(PdfukeiError::InvalidRestoreRegion(other.to_string())),
        }
    }
}

fn map_restoration_error(err: RestorationError) -> PdfukeiError {
    match err {
        RestorationError::ModelLoadError(msg) => PdfukeiError::RestoreModel(msg),
        other => PdfukeiError::RestoreInference(other.to_string()),
    }
}

/// Reusable prepared `doc-restoration` session shared across pages of one document.
pub struct DocRestorationAdapter {
    restorer: Restorer,
    request: RestoreRequest,
}

impl DocRestorationAdapter {
    /// Prepare a restoration session up front before mutating any PDF page.
    ///
    /// Returns `Ok(None)` when `mode == RestoreMode::Off`.
    pub fn prepare(
        mode: RestoreMode,
        region: RestoreRegion,
        explicit_model_dir: Option<&Path>,
    ) -> Result<Option<Self>> {
        if !mode.is_enabled() {
            return Ok(None);
        }
        let policy = match region {
            RestoreRegion::TextFirst => RegionPolicy::TextPrioritized(TextRegionConfig::default()),
            RestoreRegion::FullPage => RegionPolicy::FullPage,
        };
        let restorer = Restorer::new(RestorerConfig {
            threads: 0,
            use_plan_cache: true,
            ..RestorerConfig::default()
        })
        .map_err(map_restoration_error)?;

        let request = match mode {
            RestoreMode::Off => unreachable!(),
            RestoreMode::Classical1x => RestoreRequest {
                scale: ScaleMode::X1,
                method: RestorationMethod::Classical(ClassicalConfig::default()),
                region: policy,
            },
            RestoreMode::Classical2x => RestoreRequest {
                scale: ScaleMode::X2,
                method: RestorationMethod::Classical(ClassicalConfig::default()),
                region: policy,
            },
            RestoreMode::Onnx1x | RestoreMode::Onnx2x => {
                let model_id = mode.official_model_id().expect("onnx mode has model id");
                let ctx = RestoreStoreContext::from_process_env(
                    explicit_model_dir.map(Path::to_path_buf),
                );
                let resolved = resolve_restore_model_dir(&ctx, model_id)?;
                let manifest = ModelManifest::official().map_err(map_restoration_error)?;
                let entry = manifest.get(model_id).ok_or_else(|| {
                    PdfukeiError::RestoreModel(format!("unknown official model id: {model_id}"))
                })?;
                let spec = entry
                    .to_model_spec_in_dir(&resolved.dir)
                    .map_err(map_restoration_error)?;
                restorer.warmup(&spec).map_err(map_restoration_error)?;
                RestoreRequest {
                    scale: spec.scale,
                    method: RestorationMethod::OnnxModel(spec),
                    region: policy,
                }
            }
        };
        Ok(Some(Self { restorer, request }))
    }

    /// Restore one interleaved RGB8 buffer, returning `(out_rgb, out_width, out_height)`.
    pub fn restore_rgb(&self, rgb: &[u8], width: u32, height: u32) -> Result<(Vec<u8>, u32, u32)> {
        let img = RgbImage::from_raw(width, height, rgb.to_vec()).ok_or_else(|| {
            PdfukeiError::RestoreInference(format!(
                "RGB buffer length {} does not match {width}x{height}x3",
                rgb.len()
            ))
        })?;
        let out = self
            .restorer
            .restore_image(&DynamicImage::ImageRgb8(img), &self.request)
            .map_err(map_restoration_error)?;
        let out_rgb = out.image.into_rgb8();
        let (ow, oh) = out_rgb.dimensions();
        Ok((out_rgb.into_raw(), ow, oh))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_enums_round_trip_and_reject_unknown() {
        for mode in [
            RestoreMode::Off,
            RestoreMode::Onnx1x,
            RestoreMode::Onnx2x,
            RestoreMode::Classical1x,
            RestoreMode::Classical2x,
        ] {
            assert_eq!(RestoreMode::from_str(mode.as_str()).unwrap(), mode);
        }
        assert!(matches!(
            RestoreMode::from_str("bogus"),
            Err(PdfukeiError::InvalidRestoreMode(_))
        ));
        for region in [RestoreRegion::TextFirst, RestoreRegion::FullPage] {
            assert_eq!(RestoreRegion::from_str(region.as_str()).unwrap(), region);
        }
        assert!(matches!(
            RestoreRegion::from_str("invalid"),
            Err(PdfukeiError::InvalidRestoreRegion(_))
        ));
    }

    #[test]
    fn classical_adapter_restores_1x_and_2x_without_models() {
        let img = vec![220u8; 32 * 24 * 3];
        let a1 = DocRestorationAdapter::prepare(
            RestoreMode::Classical1x,
            RestoreRegion::TextFirst,
            None,
        )
        .unwrap()
        .expect("classical 1x enabled");
        let (out1, w1, h1) = a1.restore_rgb(&img, 32, 24).unwrap();
        assert_eq!((w1, h1), (32, 24));
        assert_eq!(out1.len(), 32 * 24 * 3);

        let a2 =
            DocRestorationAdapter::prepare(RestoreMode::Classical2x, RestoreRegion::FullPage, None)
                .unwrap()
                .expect("classical 2x enabled");
        let (out2, w2, h2) = a2.restore_rgb(&img, 32, 24).unwrap();
        assert_eq!((w2, h2), (64, 48));
        assert_eq!(out2.len(), 64 * 48 * 3);
    }

    #[test]
    fn off_mode_returns_none_and_missing_onnx_dir_fails_explicitly() {
        assert!(
            DocRestorationAdapter::prepare(RestoreMode::Off, RestoreRegion::TextFirst, None)
                .unwrap()
                .is_none()
        );
        let missing = Path::new("/nonexistent/pdfukei-restore-models-missing");
        assert!(matches!(
            DocRestorationAdapter::prepare(
                RestoreMode::Onnx1x,
                RestoreRegion::TextFirst,
                Some(missing)
            ),
            Err(PdfukeiError::RestoreModel(_))
        ));
    }
}
