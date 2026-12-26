//! Flat-page safety guards, shared geometry metrics, and cancellation checks.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::{PdfukeiError, Result};

use super::super::model::NaturalCubicSpline;
use super::super::{DewarpEstimate, DewarpMesh, DewarpStatus};
use super::EXPAND_SAMPLES;

/// Minimum normalized maximum chord sag to treat a page as curved (`PBI-30`).
pub const MIN_SAG_RATIO: f64 = 0.0045;
/// Minimum rotation-invariant opposite trapezoidal tilt to treat a page as perspective-warped (`PBI-30`).
pub const MIN_TILT_RATIO: f64 = 0.015;
/// Maximum allowed IRLS inlier RMS residual in normalized page-height units (`PBI-30`).
pub const MAX_RESIDUAL_NORM: f64 = 0.015;
/// Minimum fraction of traced points that must be inliers to accept a warp estimate.
pub const MIN_INLIER_RATIO: f64 = 0.55;
/// Minimum vertical span covered by traced text/rule curves (`PBI-30`).
pub const MIN_CURVE_SPAN_V: f64 = 0.20;
/// Minimum normalized vertical separation between fitted top and bottom page boundaries (`PBI-30`).
pub const MIN_TOP_BOT_SEPARATION: f64 = 0.30;

/// Inputs to the pure flat-page safety guard predicate [`should_apply_dewarp`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct SafetyGuardInput {
    pub sag_ratio: f64,
    pub opposite_tilt_ratio: f64,
    pub fit_residual: f64,
    pub inlier_ratio: f64,
    pub curve_span_v: f64,
    pub min_top_bot_sep: f64,
}

/// Decide whether a fitted page surface should be unrolled or safely skipped as flat.
pub(crate) fn should_apply_dewarp(input: &SafetyGuardInput) -> bool {
    let all_finite = input.sag_ratio.is_finite()
        && input.opposite_tilt_ratio.is_finite()
        && input.fit_residual.is_finite()
        && input.inlier_ratio.is_finite()
        && input.curve_span_v.is_finite()
        && input.min_top_bot_sep.is_finite();
    if !all_finite {
        return false;
    }
    if input.fit_residual > MAX_RESIDUAL_NORM
        || input.inlier_ratio < MIN_INLIER_RATIO
        || input.curve_span_v < MIN_CURVE_SPAN_V
        || input.min_top_bot_sep < MIN_TOP_BOT_SEPARATION
    {
        return false;
    }
    input.sag_ratio >= MIN_SAG_RATIO || input.opposite_tilt_ratio >= MIN_TILT_RATIO
}

/// Compute maximum normalized chord sag across the top and bottom spline curves of `mesh`.
pub fn mesh_max_curvature(mesh: &DewarpMesh) -> f64 {
    let top_sag = curve_max_sag(&mesh.top_pts);
    let bot_sag = curve_max_sag(&mesh.bottom_pts);
    top_sag.max(bot_sag)
}

fn curve_max_sag(pts: &[[f64; 2]]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let Ok(spline) = NaturalCubicSpline::fit(pts) else {
        return 0.0;
    };
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
        return 0.0;
    };
    let dx = last[0] - first[0];
    if dx.abs() < 1e-6 {
        return 0.0;
    }
    let mut max_sag = 0.0f64;
    for k in 0..=EXPAND_SAMPLES {
        let s = (k as f64) / (EXPAND_SAMPLES as f64);
        let x = first[0] + s * dx;
        let chord_y = first[1] + s * (last[1] - first[1]);
        let sag = (spline.eval(x) - chord_y).abs();
        if sag.is_finite() {
            max_sag = max_sag.max(sag);
        }
    }
    max_sag
}

/// Rotation-invariant opposite trapezoidal tilt ratio (0 for any rigid skew angle).
pub(super) fn compute_opposite_tilt_ratio(mesh: &DewarpMesh) -> f64 {
    let (Some(&tl), Some(&tr), Some(&bl), Some(&br)) = (
        mesh.top_pts.first(),
        mesh.top_pts.last(),
        mesh.bottom_pts.first(),
        mesh.bottom_pts.last(),
    ) else {
        return 0.0;
    };
    let vert_trapezoid = ((br[1] - bl[1]) - (tr[1] - tl[1])).abs();
    let horiz_trapezoid = ((br[0] - tr[0]) - (bl[0] - tl[0])).abs();
    vert_trapezoid.max(horiz_trapezoid)
}

pub(super) fn compute_min_separation(mesh: &DewarpMesh) -> f64 {
    let (Ok(top_s), Ok(bot_s)) = (
        NaturalCubicSpline::fit(&mesh.top_pts),
        NaturalCubicSpline::fit(&mesh.bottom_pts),
    ) else {
        return 0.0;
    };
    let (tl, tr, bl, br) = (
        mesh.top_pts[0],
        mesh.top_pts[mesh.top_pts.len() - 1],
        mesh.bottom_pts[0],
        mesh.bottom_pts[mesh.bottom_pts.len() - 1],
    );
    let mut min_sep = f64::INFINITY;
    for k in 0..=EXPAND_SAMPLES {
        let s = (k as f64) / (EXPAND_SAMPLES as f64);
        let tx = tl[0] + s * (tr[0] - tl[0]);
        let bx = bl[0] + s * (br[0] - bl[0]);
        let sep = bot_s.eval(bx) - top_s.eval(tx);
        if !sep.is_finite() {
            return 0.0;
        }
        min_sep = min_sep.min(sep);
    }
    min_sep.max(0.0)
}

pub(super) fn flat_estimate(
    mesh: DewarpMesh,
    sag: f64,
    tilt: f64,
    residual: f64,
) -> DewarpEstimate {
    DewarpEstimate {
        status: DewarpStatus::FlatSkipped,
        mesh,
        max_curvature: sag,
        max_tilt: tilt,
        fit_residual: residual,
    }
}

pub(super) fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}
