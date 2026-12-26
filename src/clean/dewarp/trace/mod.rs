//! Apache-2.0 clean-room geometric page surface estimator (`DewarpEstimator`).
//!
//! Combines:
//! 1. Dark-surround photographed page contour extraction (perspective + curl).
//! 2. Adaptive local ink binarization + writing-direction voting via
//!    [`crate::detector::analyze_writing_direction_vote`].
//! 3. Horizontal text/rule tracing (for horizontal layouts) or thin-rule masked
//!    vertical column head/tail envelope tracing (for vertical Japanese layouts).
//! 4. Coupled degree-4 polynomial Huber/Tukey IRLS surface fitting with
//!    second-derivative ridge regularization.
//! 5. Curvature-preserving margin expansion to `[0, 1]^2` and calibrated
//!    flat-page / skew / residual safety guards (`PBI-30`).
//!
//! Zero GPLv3 source code referenced or copied; pure Rust `std` math only.

use std::sync::atomic::AtomicBool;

use crate::Result;
use crate::detector::analyze_writing_direction_vote;

use super::{DEFAULT_DEWARP_DEPTH, DewarpEstimate, DewarpEstimator, DewarpMesh};

mod contour;
mod curves;
mod fit;
mod guard;
mod ink;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use guard::{
    MAX_RESIDUAL_NORM, MIN_CURVE_SPAN_V, MIN_INLIER_RATIO, MIN_SAG_RATIO, MIN_TILT_RATIO,
    MIN_TOP_BOT_SEPARATION, mesh_max_curvature,
};
#[allow(unused_imports)]
pub(crate) use guard::{SafetyGuardInput, should_apply_dewarp};

const CONTROL_POINTS: usize = 5;
const MIN_IMAGE_DIM: usize = 64;
const MIN_GLOBAL_STDDEV: f64 = 8.0;
const EXPAND_SAMPLES: usize = 64;

/// Pure-Rust geometric surface estimator implementing [`DewarpEstimator`].
#[derive(Debug, Clone, Copy)]
pub struct GeometricDewarpEstimator {
    pub depth_perception: f64,
}

impl Default for GeometricDewarpEstimator {
    fn default() -> Self {
        Self {
            depth_perception: DEFAULT_DEWARP_DEPTH,
        }
    }
}

impl GeometricDewarpEstimator {
    /// Construct an estimator using the supplied cylindrical depth perception factor.
    pub fn with_depth(depth_perception: f64) -> Self {
        Self { depth_perception }
    }
}

impl DewarpEstimator for GeometricDewarpEstimator {
    fn estimate(
        &self,
        gray: &[u8],
        width: usize,
        height: usize,
        cancel: Option<&AtomicBool>,
    ) -> Result<DewarpEstimate> {
        guard::check_cancel(cancel)?;
        super::validate_dewarp_depth(self.depth_perception)?;

        if width < MIN_IMAGE_DIM || height < MIN_IMAGE_DIM || gray.len() < width * height {
            return Ok(guard::flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }
        let n = width * height;
        if ink::u8_stddev(&gray[..n]) < MIN_GLOBAL_STDDEV {
            return Ok(guard::flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        // Stage 1: Dark-surround photographed page contour extraction.
        if let Some(est) =
            contour::try_extract_dark_surround(gray, width, height, self.depth_perception, cancel)?
        {
            return Ok(est);
        }

        // Stage 2: Adaptive local ink binarization & writing-direction vote.
        guard::check_cancel(cancel)?;
        let ink = ink::adaptive_ink_mask(gray, width, height, cancel)?;
        let ink_count = ink.iter().filter(|&&b| b).count();
        let ink_density = (ink_count as f64) / (n as f64);
        if !(0.003..=0.55).contains(&ink_density) {
            return Ok(guard::flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        let gray_f64: Vec<f64> = gray[..n].iter().map(|&b| f64::from(b)).collect();
        let v_whole = analyze_writing_direction_vote(&gray_f64, width, height, false);
        let v_halves = analyze_writing_direction_vote(&gray_f64, width, height, true);
        let is_vertical = (v_whole.usable || v_halves.usable)
            && (v_whole.vertical_score + v_halves.vertical_score)
                > (v_whole.horizontal_score + v_halves.horizontal_score) * 1.12;

        // Stage 3: Curve extraction (horizontal baselines/rules + vertical column envelopes).
        guard::check_cancel(cancel)?;
        let (mut curves, rule_mask) =
            curves::extract_horizontal_curves(&ink, width, height, is_vertical, cancel)?;
        if is_vertical {
            let env_curves =
                curves::extract_vertical_envelopes(&ink, &rule_mask, width, height, cancel)?;
            curves.extend(env_curves);
        }

        if curves.len() < 2 {
            return Ok(guard::flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        // Stage 4: Coupled robust surface fit + curvature-preserving expansion + safety guard.
        guard::check_cancel(cancel)?;
        fit::fit_and_evaluate_curves(&curves, self.depth_perception)
    }
}
