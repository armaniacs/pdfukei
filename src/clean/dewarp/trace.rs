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

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::detector::analyze_writing_direction_vote;
use crate::{PdfukeiError, Result};

use super::model::NaturalCubicSpline;
use super::{DEFAULT_DEWARP_DEPTH, DewarpEstimate, DewarpEstimator, DewarpMesh, DewarpStatus};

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

const CONTROL_POINTS: usize = 5;
const MIN_IMAGE_DIM: usize = 64;
const MIN_GLOBAL_STDDEV: f64 = 8.0;
const EXPAND_SAMPLES: usize = 64;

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
        check_cancel(cancel)?;
        super::validate_dewarp_depth(self.depth_perception)?;

        if width < MIN_IMAGE_DIM || height < MIN_IMAGE_DIM || gray.len() < width * height {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }
        let n = width * height;
        if u8_stddev(&gray[..n]) < MIN_GLOBAL_STDDEV {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        // Stage 1: Dark-surround photographed page contour extraction.
        if let Some(est) =
            try_extract_dark_surround(gray, width, height, self.depth_perception, cancel)?
        {
            return Ok(est);
        }

        // Stage 2: Adaptive local ink binarization & writing-direction vote.
        check_cancel(cancel)?;
        let ink = adaptive_ink_mask(gray, width, height, cancel)?;
        let ink_count = ink.iter().filter(|&&b| b).count();
        let ink_density = (ink_count as f64) / (n as f64);
        if !(0.003..=0.55).contains(&ink_density) {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        let gray_f64: Vec<f64> = gray[..n].iter().map(|&b| f64::from(b)).collect();
        let v_whole = analyze_writing_direction_vote(&gray_f64, width, height, false);
        let v_halves = analyze_writing_direction_vote(&gray_f64, width, height, true);
        let is_vertical = (v_whole.usable || v_halves.usable)
            && (v_whole.vertical_score + v_halves.vertical_score)
                > (v_whole.horizontal_score + v_halves.horizontal_score) * 1.12;

        // Stage 3: Curve extraction (horizontal baselines/rules + vertical column envelopes).
        check_cancel(cancel)?;
        let (mut curves, rule_mask) =
            extract_horizontal_curves(&ink, width, height, is_vertical, cancel)?;
        if is_vertical {
            let env_curves = extract_vertical_envelopes(&ink, &rule_mask, width, height, cancel)?;
            curves.extend(env_curves);
        }

        if curves.len() < 2 {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        }

        // Stage 4: Coupled robust surface fit + curvature-preserving expansion + safety guard.
        check_cancel(cancel)?;
        fit_and_evaluate_curves(&curves, self.depth_perception)
    }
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
fn compute_opposite_tilt_ratio(mesh: &DewarpMesh) -> f64 {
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

fn compute_min_separation(mesh: &DewarpMesh) -> f64 {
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

fn flat_estimate(mesh: DewarpMesh, sag: f64, tilt: f64, residual: f64) -> DewarpEstimate {
    DewarpEstimate {
        status: DewarpStatus::FlatSkipped,
        mesh,
        max_curvature: sag,
        max_tilt: tilt,
        fit_residual: residual,
    }
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

fn u8_stddev(vals: &[u8]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut sq = 0.0f64;
    for &v in vals {
        let f = f64::from(v);
        sum += f;
        sq += f * f;
    }
    let n = vals.len() as f64;
    let mean = sum / n;
    (sq / n - mean * mean).max(0.0).sqrt()
}

fn median_u8(mut vals: Vec<u8>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mid = vals.len() / 2;
    vals.select_nth_unstable(mid);
    f64::from(vals[mid])
}

fn percentile_u8(mut vals: Vec<u8>, frac: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let idx = ((vals.len() - 1) as f64 * frac.clamp(0.0, 1.0)).round() as usize;
    vals.select_nth_unstable(idx);
    f64::from(vals[idx])
}

fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mid = vals.len() / 2;
    vals.select_nth_unstable_by(mid, f64::total_cmp);
    vals[mid]
}

// ---------------------------------------------------------------------------
// Stage 1: Dark-surround photographed page contour extraction
// ---------------------------------------------------------------------------

fn try_extract_dark_surround(
    gray: &[u8],
    width: usize,
    height: usize,
    depth_perception: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Option<DewarpEstimate>> {
    let strip_y = ((height as f64) * 0.03).round().max(2.0) as usize;
    let strip_x = ((width as f64) * 0.03).round().max(2.0) as usize;
    let top_b = median_rect(gray, width, 0, 0, width, strip_y);
    let bot_b = median_rect(gray, width, 0, height - strip_y, width, height);
    let left_b = median_rect(gray, width, 0, 0, strip_x, height);
    let right_b = median_rect(gray, width, width - strip_x, 0, width, height);

    let cx0 = width / 4;
    let cx1 = (width * 3) / 4;
    let cy0 = height / 4;
    let cy1 = (height * 3) / 4;
    let mut center_vals = Vec::with_capacity(((cx1 - cx0) * (cy1 - cy0)) / 4 + 1);
    for y in (cy0..cy1).step_by(2) {
        let row = &gray[y * width..y * width + width];
        for &px in row[cx0..cx1].iter().step_by(2) {
            center_vals.push(px);
        }
    }
    let paper_luma = percentile_u8(center_vals, 0.75);
    if paper_luma < 140.0 {
        return Ok(None);
    }
    let dark_cut = paper_luma - 45.0;
    let sides_dark = left_b < dark_cut || right_b < dark_cut;
    if !(top_b < dark_cut && bot_b < dark_cut && sides_dark) {
        return Ok(None);
    }

    let mut dark_borders = vec![top_b, bot_b];
    if left_b < dark_cut {
        dark_borders.push(left_b);
    }
    if right_b < dark_cut {
        dark_borders.push(right_b);
    }
    let border_dark_median = median_f64(&mut dark_borders);
    let paper_thresh = (0.5 * (border_dark_median + paper_luma)).clamp(60.0, 210.0) as u8;

    check_cancel(cancel)?;
    let n = width * height;
    let mut outside = vec![false; n];
    let mut queue = VecDeque::new();
    let mut push_if_dark = |x: usize, y: usize| {
        let idx = y * width + x;
        if !outside[idx] && gray[idx] < paper_thresh {
            outside[idx] = true;
            queue.push_back(idx);
        }
    };
    for x in 0..width {
        push_if_dark(x, 0);
        push_if_dark(x, height - 1);
    }
    for y in 0..height {
        push_if_dark(0, y);
        push_if_dark(width - 1, y);
    }
    let mut steps = 0usize;
    while let Some(idx) = queue.pop_front() {
        steps += 1;
        if steps.is_multiple_of(16_384) {
            check_cancel(cancel)?;
        }
        let x = idx % width;
        let y = idx / width;
        if x > 0 {
            let ni = idx - 1;
            if !outside[ni] && gray[ni] < paper_thresh {
                outside[ni] = true;
                queue.push_back(ni);
            }
        }
        if x + 1 < width {
            let ni = idx + 1;
            if !outside[ni] && gray[ni] < paper_thresh {
                outside[ni] = true;
                queue.push_back(ni);
            }
        }
        if y > 0 {
            let ni = idx - width;
            if !outside[ni] && gray[ni] < paper_thresh {
                outside[ni] = true;
                queue.push_back(ni);
            }
        }
        if y + 1 < height {
            let ni = idx + width;
            if !outside[ni] && gray[ni] < paper_thresh {
                outside[ni] = true;
                queue.push_back(ni);
            }
        }
    }

    let paper_count = outside.iter().filter(|&&o| !o).count();
    let paper_frac = (paper_count as f64) / (n as f64);
    if !(0.25..=0.96).contains(&paper_frac) {
        return Ok(None);
    }

    let min_span_px = ((width as f64) * 0.25).round() as usize;
    let mut row_spans = Vec::new();
    for y in 0..height {
        let base = y * width;
        let first = (0..width).find(|&x| !outside[base + x]);
        let last = (0..width).rev().find(|&x| !outside[base + x]);
        if let (Some(lx), Some(rx)) = (first, last)
            && rx >= lx + min_span_px
        {
            row_spans.push((y, lx, rx));
        }
    }
    if row_spans.len() < height / 5 {
        return Ok(None);
    }
    let y_top_approx = row_spans.first().unwrap().0 as f64;
    let y_bot_approx = row_spans.last().unwrap().0 as f64;
    let v_span = y_bot_approx - y_top_approx;
    if v_span < (height as f64) * 0.30 {
        return Ok(None);
    }

    let w_f = width as f64;
    let h_f = height as f64;
    let mut left_pts = Vec::new();
    let mut right_pts = Vec::new();
    for &(y, lx, rx) in &row_spans {
        let yf = y as f64;
        if yf >= y_top_approx + 0.15 * v_span && yf <= y_top_approx + 0.85 * v_span {
            left_pts.push((yf / h_f, (lx as f64) / w_f));
            right_pts.push((yf / h_f, (rx as f64) / w_f));
        }
    }
    let Some((left_m, left_c)) = fit_huber_line(&left_pts, 0.008) else {
        return Ok(None);
    };
    let Some((right_m, right_c)) = fit_huber_line(&right_pts, 0.008) else {
        return Ok(None);
    };

    let y_top_n = y_top_approx / h_f;
    let y_bot_n = y_bot_approx / h_f;
    let x_tl_approx = left_m * y_top_n + left_c;
    let x_tr_approx = right_m * y_top_n + right_c;
    let x_bl_approx = left_m * y_bot_n + left_c;
    let x_br_approx = right_m * y_bot_n + right_c;

    let top_span = x_tr_approx - x_tl_approx;
    let bot_span = x_br_approx - x_bl_approx;
    if top_span < 0.25 || bot_span < 0.25 {
        return Ok(None);
    }

    let tx_start = (((x_tl_approx + 0.03 * top_span) * w_f).round() as isize)
        .clamp(0, width as isize - 1) as usize;
    let tx_end = (((x_tr_approx - 0.03 * top_span) * w_f).round() as isize)
        .clamp(0, width as isize - 1) as usize;
    let bx_start = (((x_bl_approx + 0.03 * bot_span) * w_f).round() as isize)
        .clamp(0, width as isize - 1) as usize;
    let bx_end = (((x_br_approx - 0.03 * bot_span) * w_f).round() as isize)
        .clamp(0, width as isize - 1) as usize;
    if tx_end <= tx_start + 16 || bx_end <= bx_start + 16 {
        return Ok(None);
    }

    let mut top_contour = Vec::new();
    for x in tx_start..=tx_end {
        if let Some(y) = (0..height).find(|&y| !outside[y * width + x]) {
            top_contour.push(((x as f64) / w_f, (y as f64) / h_f));
        }
    }
    let mut bot_contour = Vec::new();
    for x in bx_start..=bx_end {
        if let Some(y) = (0..height).rev().find(|&y| !outside[y * width + x]) {
            bot_contour.push(((x as f64) / w_f, (y as f64) / h_f));
        }
    }
    let top_scan_w = (tx_end - tx_start + 1) as f64;
    let bot_scan_w = (bx_end - bx_start + 1) as f64;
    if (top_contour.len() as f64) < top_scan_w * 0.60
        || (bot_contour.len() as f64) < bot_scan_w * 0.60
    {
        return Ok(None);
    }

    let Some(top_poly) = fit_huber_poly4(&top_contour, 1e-4, 0.008) else {
        return Ok(None);
    };
    let Some(bot_poly) = fit_huber_poly4(&bot_contour, 1e-4, 0.008) else {
        return Ok(None);
    };

    // Intersect fitted top/bottom curves with left/right boundary lines (2 fixed-point steps).
    let intersect = |poly: &CenteredPoly4, m: f64, c: f64, y_init: f64| -> [f64; 2] {
        let mut y = y_init.clamp(0.0, 1.0);
        let mut x = (m * y + c).clamp(0.0, 1.0);
        for _ in 0..3 {
            y = poly.eval_clamped_x(x).clamp(0.0, 1.0);
            x = (m * y + c).clamp(0.0, 1.0);
        }
        [x, y]
    };
    let tl = intersect(&top_poly, left_m, left_c, y_top_n);
    let tr = intersect(&top_poly, right_m, right_c, y_top_n);
    let bl = intersect(&bot_poly, left_m, left_c, y_bot_n);
    let br = intersect(&bot_poly, right_m, right_c, y_bot_n);

    if tr[0] <= tl[0] + 0.25 || br[0] <= bl[0] + 0.25 {
        return Ok(None);
    }

    let sample_curve = |poly: &CenteredPoly4, x0: f64, x1: f64| -> Vec<[f64; 2]> {
        (0..CONTROL_POINTS)
            .map(|i| {
                let s = (i as f64) / ((CONTROL_POINTS - 1) as f64);
                let x = (x0 + s * (x1 - x0)).clamp(0.0, 1.0);
                let y = poly.eval_clamped_x(x).clamp(0.0, 1.0);
                [x, y]
            })
            .collect()
    };
    let mesh = DewarpMesh {
        top_pts: sample_curve(&top_poly, tl[0], tr[0]),
        bottom_pts: sample_curve(&bot_poly, bl[0], br[0]),
        depth_perception,
    };
    if mesh.validate().is_err() {
        return Ok(None);
    }

    let (top_rms, top_in) = poly_stats(&top_poly, &top_contour);
    let (bot_rms, bot_in) = poly_stats(&bot_poly, &bot_contour);
    let total_pts = (top_contour.len() + bot_contour.len()) as f64;
    let inlier_ratio = ((top_in + bot_in) as f64) / total_pts.max(1.0);
    let fit_residual = top_rms.max(bot_rms);
    let sag_ratio = mesh_max_curvature(&mesh);
    let opposite_tilt_ratio = compute_opposite_tilt_ratio(&mesh);
    let min_sep = compute_min_separation(&mesh);

    let guard = SafetyGuardInput {
        sag_ratio,
        opposite_tilt_ratio,
        fit_residual,
        inlier_ratio,
        curve_span_v: min_sep,
        min_top_bot_sep: min_sep,
    };
    let status = if should_apply_dewarp(&guard) {
        DewarpStatus::Applied
    } else {
        DewarpStatus::FlatSkipped
    };
    Ok(Some(DewarpEstimate {
        status,
        mesh,
        max_curvature: sag_ratio,
        max_tilt: opposite_tilt_ratio,
        fit_residual,
    }))
}

fn median_rect(gray: &[u8], width: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
    let mut vals = Vec::with_capacity(((x1 - x0) * (y1 - y0)) / 4 + 1);
    for y in (y0..y1).step_by(2) {
        let row = &gray[y * width..y * width + width];
        for &px in row[x0..x1].iter().step_by(2) {
            vals.push(px);
        }
    }
    if vals.is_empty() {
        for y in y0..y1 {
            vals.extend_from_slice(&gray[y * width + x0..y * width + x1]);
        }
    }
    median_u8(vals)
}

// ---------------------------------------------------------------------------
// Stage 2: Adaptive local ink binarization
// ---------------------------------------------------------------------------

fn adaptive_ink_mask(
    gray: &[u8],
    width: usize,
    height: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<bool>> {
    let stride = width + 1;
    let mut integral = vec![0u64; stride * (height + 1)];
    for y in 0..height {
        let mut row_sum = 0u64;
        let src = &gray[y * width..(y + 1) * width];
        let prev = y * stride;
        let curr = (y + 1) * stride;
        for x in 0..width {
            row_sum += u64::from(src[x]);
            integral[curr + x + 1] = integral[prev + x + 1] + row_sum;
        }
    }
    let radius = ((width.min(height) as f64) * 0.025)
        .round()
        .clamp(11.0, 35.0) as usize;
    let mut ink = vec![false; width * height];
    for y in 0..height {
        if y.is_multiple_of(64) {
            check_cancel(cancel)?;
        }
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(height);
        let dy = (y1 - y0) as u64;
        let row_top = y0 * stride;
        let row_bot = y1 * stride;
        let g_row = y * width;
        for x in 0..width {
            let px = gray[g_row + x];
            if px >= 215 {
                continue;
            }
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(width);
            let sum = integral[row_bot + x1] + integral[row_top + x0]
                - integral[row_bot + x0]
                - integral[row_top + x1];
            let count = dy * ((x1 - x0) as u64);
            let local_mean = (sum as f64) / (count as f64);
            if f64::from(px) < local_mean - 18.0 {
                ink[g_row + x] = true;
            }
        }
    }
    Ok(ink)
}

// ---------------------------------------------------------------------------
// Stage 3: Horizontal text/rule tracing & vertical Japanese column envelopes
// ---------------------------------------------------------------------------

type CurveSamples = Vec<(f64, f64)>;

fn extract_horizontal_curves(
    ink: &[bool],
    width: usize,
    height: usize,
    is_vertical: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<CurveSamples>, Vec<bool>)> {
    let n = width * height;
    let (h_gap, min_comp_w_frac, max_comp_h_frac, max_med_thick_frac) = if is_vertical {
        (
            ((width as f64) * 0.005).round().clamp(2.0, 8.0) as usize,
            0.45,
            0.12,
            0.015,
        )
    } else {
        (
            ((width as f64) * 0.022).round().clamp(6.0, 40.0) as usize,
            0.30,
            0.14,
            0.045,
        )
    };

    let mut rlsa = ink.to_vec();
    for y in 0..height {
        let base = y * width;
        let mut last_ink: Option<usize> = None;
        for x in 0..width {
            if ink[base + x] {
                if let Some(prev) = last_ink
                    && x - prev <= h_gap + 1
                {
                    for slot in &mut rlsa[base + prev + 1..base + x] {
                        *slot = true;
                    }
                }
                last_ink = Some(x);
            }
        }
    }

    let mut rule_mask = vec![false; n];
    if is_vertical {
        mark_long_thin_horizontal_runs(ink, width, height, &mut rule_mask);
    }

    let mut visited = vec![false; n];
    let mut stack = Vec::new();
    let mut curves = Vec::new();
    let min_comp_w = ((width as f64) * min_comp_w_frac).round() as usize;
    let max_comp_h = ((height as f64) * max_comp_h_frac).round() as usize;
    let max_med_thick = ((height as f64) * max_med_thick_frac).max(3.0);

    for start in 0..n {
        if !rlsa[start] || visited[start] {
            continue;
        }
        if start.is_multiple_of(16_384) {
            check_cancel(cancel)?;
        }
        visited[start] = true;
        stack.push(start);
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut comp_ink = Vec::new();
        while let Some(idx) = stack.pop() {
            let x = idx % width;
            let y = idx / width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            if ink[idx] {
                comp_ink.push((x, y));
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let ni = row + nx;
                    if rlsa[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        let cw = max_x - min_x + 1;
        let ch = max_y - min_y + 1;
        if cw < min_comp_w || ch > max_comp_h || comp_ink.len() < 16 {
            continue;
        }

        let med_thick = median_column_ink_thickness(&comp_ink, min_x, cw);
        if med_thick > max_med_thick {
            continue;
        }

        // Mask accepted thin horizontal rules before vertical RLSA so columns never fuse.
        if is_vertical {
            for &(x, y) in &comp_ink {
                let y0 = y.saturating_sub(2);
                let y1 = (y + 2).min(height - 1);
                for my in y0..=y1 {
                    rule_mask[my * width + x] = true;
                }
            }
        }

        if let Some(trace) = trace_component_centerline(&comp_ink, min_x, cw, width, height) {
            curves.push(trace);
        }
    }

    Ok((curves, rule_mask))
}

fn mark_long_thin_horizontal_runs(
    ink: &[bool],
    width: usize,
    height: usize,
    rule_mask: &mut [bool],
) {
    let min_run = ((width as f64) * 0.12).round().max(12.0) as usize;
    let max_thick = ((height as f64) * 0.015).round().max(3.0) as usize;
    for y in 0..height {
        let base = y * width;
        let mut x = 0usize;
        while x < width {
            if !ink[base + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && ink[base + x] {
                x += 1;
            }
            if x - start >= min_run {
                let mut thin_cols = 0usize;
                for rx in start..x {
                    let mut span = 0usize;
                    let mut ty = y;
                    while ty > 0 && ink[(ty - 1) * width + rx] && span <= max_thick {
                        ty -= 1;
                        span += 1;
                    }
                    let mut by = y;
                    while by + 1 < height && ink[(by + 1) * width + rx] && span <= max_thick {
                        by += 1;
                        span += 1;
                    }
                    if span < max_thick {
                        thin_cols += 1;
                    }
                }
                if thin_cols * 4 >= (x - start) * 3 {
                    let y0 = y.saturating_sub(2);
                    let y1 = (y + 2).min(height - 1);
                    for my in y0..=y1 {
                        for slot in &mut rule_mask[my * width + start..my * width + x] {
                            *slot = true;
                        }
                    }
                }
            }
        }
    }
}

fn median_column_ink_thickness(comp_ink: &[(usize, usize)], min_x: usize, cw: usize) -> f64 {
    let mut col_min = vec![usize::MAX; cw];
    let mut col_max = vec![0usize; cw];
    let mut col_seen = vec![false; cw];
    for &(x, y) in comp_ink {
        let c = x - min_x;
        col_seen[c] = true;
        col_min[c] = col_min[c].min(y);
        col_max[c] = col_max[c].max(y);
    }
    let mut spans = Vec::with_capacity(cw);
    for c in 0..cw {
        if col_seen[c] {
            spans.push((col_max[c] - col_min[c] + 1) as f64);
        }
    }
    median_f64(&mut spans)
}

fn trace_component_centerline(
    comp_ink: &[(usize, usize)],
    min_x: usize,
    cw: usize,
    width: usize,
    height: usize,
) -> Option<CurveSamples> {
    let bins = 48usize.min(cw.max(1));
    let mut sum_x = vec![0.0f64; bins];
    let mut sum_y = vec![0.0f64; bins];
    let mut count = vec![0usize; bins];
    for &(x, y) in comp_ink {
        let b = ((x - min_x) * bins / cw).min(bins - 1);
        sum_x[b] += x as f64;
        sum_y[b] += y as f64;
        count[b] += 1;
    }
    let w_f = width as f64;
    let h_f = height as f64;
    let mut raw = Vec::with_capacity(bins);
    for b in 0..bins {
        if count[b] > 0 {
            raw.push((
                sum_x[b] / (count[b] as f64) / w_f,
                sum_y[b] / (count[b] as f64) / h_f,
            ));
        }
    }
    if raw.len() < 12 {
        return None;
    }

    // 5-point median smoothing on y to suppress ascenders/descenders and slight noise.
    let mut smoothed = Vec::with_capacity(raw.len());
    let mut win = Vec::with_capacity(5);
    for i in 0..raw.len() {
        win.clear();
        let lo = i.saturating_sub(2);
        let hi = (i + 2).min(raw.len() - 1);
        for &(_, y) in &raw[lo..=hi] {
            win.push(y);
        }
        smoothed.push((raw[i].0, median_f64(&mut win)));
    }

    // Reject jagged/stepped traces typical of merged grids or graphics.
    let mut max_step = 0.0f64;
    for pair in smoothed.windows(2) {
        max_step = max_step.max((pair[1].1 - pair[0].1).abs());
    }
    if max_step > 0.035 {
        return None;
    }
    Some(smoothed)
}

fn extract_vertical_envelopes(
    ink: &[bool],
    rule_mask: &[bool],
    width: usize,
    height: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<CurveSamples>> {
    let n = width * height;
    let mut vert_ink = vec![false; n];
    for i in 0..n {
        vert_ink[i] = ink[i] && !rule_mask[i];
    }

    // Calibrated PBI-30 vertical RLSA gap (0.016 * h prevents fusing across margins).
    let v_gap = ((height as f64) * 0.016).round().clamp(4.0, 32.0) as usize;
    let mut rlsa = vert_ink.clone();
    for x in 0..width {
        let mut last_ink: Option<usize> = None;
        for y in 0..height {
            if vert_ink[y * width + x] {
                if let Some(prev) = last_ink
                    && y - prev <= v_gap + 1
                {
                    for my in prev + 1..y {
                        rlsa[my * width + x] = true;
                    }
                }
                last_ink = Some(y);
            }
        }
    }

    let min_ch = ((height as f64) * 0.25).round() as usize;
    let max_cw = ((width as f64) * 0.08).round().max(4.0) as usize;
    let mut visited = vec![false; n];
    let mut stack = Vec::new();
    let mut top_pts = Vec::new();
    let mut bot_pts = Vec::new();
    let w_f = width as f64;
    let h_f = height as f64;

    for start in 0..n {
        if !rlsa[start] || visited[start] {
            continue;
        }
        if start.is_multiple_of(16_384) {
            check_cancel(cancel)?;
        }
        visited[start] = true;
        stack.push(start);
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut col_ink = Vec::new();
        while let Some(idx) = stack.pop() {
            let x = idx % width;
            let y = idx / width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            if vert_ink[idx] {
                col_ink.push((x, y));
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let ni = row + nx;
                    if rlsa[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        let cw = max_x - min_x + 1;
        let ch = max_y - min_y + 1;
        if ch < min_ch || cw > max_cw || ch < cw * 3 || col_ink.is_empty() {
            continue;
        }
        let ink_min_y = col_ink.iter().map(|&(_, y)| y).min().unwrap();
        let ink_max_y = col_ink.iter().map(|&(_, y)| y).max().unwrap();
        let top_band = ink_min_y + (ch / 12).max(4);
        let bot_band = ink_max_y.saturating_sub((ch / 12).max(4));
        let mean_x = |pred: &dyn Fn(usize) -> bool| -> f64 {
            let mut sx = 0.0;
            let mut cnt = 0usize;
            for &(x, y) in &col_ink {
                if pred(y) {
                    sx += x as f64;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                sx / (cnt as f64)
            } else {
                0.5 * ((min_x + max_x) as f64)
            }
        };
        top_pts.push((mean_x(&|y| y <= top_band) / w_f, (ink_min_y as f64) / h_f));
        bot_pts.push((mean_x(&|y| y >= bot_band) / w_f, (ink_max_y as f64) / h_f));
    }

    if top_pts.len() < 5 {
        return Ok(Vec::new());
    }
    top_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    bot_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let span_x = top_pts.last().unwrap().0 - top_pts.first().unwrap().0;
    if span_x < 0.40 {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    if let Some(env) = fit_robust_envelope(&top_pts) {
        out.push(env);
    }
    if let Some(env) = fit_robust_envelope(&bot_pts) {
        out.push(env);
    }
    Ok(out)
}

/// Robustly fit a smooth head/tail envelope across vertical-column endpoints,
/// rejecting indented paragraph starts and short paragraph ends.
fn fit_robust_envelope(pts: &[(f64, f64)]) -> Option<CurveSamples> {
    if pts.len() < 5 {
        return None;
    }
    let ridge = if pts.len() < 8 { 5e-4 } else { 1e-4 };
    // First-pass deterministic RANSAC over quadratic fits to isolate the main envelope.
    let n = pts.len();
    let x_lo = pts.first()?.0;
    let x_hi = pts.last()?.0;
    let x_span = x_hi - x_lo;
    if x_span < 0.30 {
        return None;
    }
    let to_t = |x: f64| 2.0 * (x - x_lo) / x_span - 1.0;

    let mut best_inliers: Vec<usize> = Vec::new();
    let stride = if n > 14 { 2 } else { 1 };
    let idx_list: Vec<usize> = (0..n).step_by(stride).collect();
    for a in 0..idx_list.len() {
        for b in (a + 1)..idx_list.len() {
            for c in (b + 1)..idx_list.len() {
                let p0 = pts[idx_list[a]];
                let p1 = pts[idx_list[b]];
                let p2 = pts[idx_list[c]];
                if (p1.0 - p0.0).abs() < 0.04 || (p2.0 - p1.0).abs() < 0.04 {
                    continue;
                }
                let sample = [p0, p1, p2];
                let Some(quad) = fit_quad_3pts(&sample, to_t) else {
                    continue;
                };
                let inliers: Vec<usize> = pts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &(x, y))| {
                        let t = to_t(x);
                        let y_hat = quad[0] + t * (quad[1] + t * quad[2]);
                        ((y - y_hat).abs() <= 0.016).then_some(i)
                    })
                    .collect();
                if inliers.len() > best_inliers.len() {
                    best_inliers = inliers;
                }
            }
        }
    }
    if best_inliers.len() < 5 {
        return None;
    }
    let inlier_pts: Vec<(f64, f64)> = best_inliers.iter().map(|&i| pts[i]).collect();
    let in_span = inlier_pts.last()?.0 - inlier_pts.first()?.0;
    if in_span < 0.35 {
        return None;
    }
    let poly = fit_huber_poly4(&inlier_pts, ridge, 0.012)?;
    let refined: Vec<(f64, f64)> = pts
        .iter()
        .copied()
        .filter(|&(x, y)| (y - poly.eval_clamped_x(x)).abs() <= 0.014)
        .collect();
    if refined.len() < 5 {
        return None;
    }
    Some(refined)
}

fn fit_quad_3pts(sample: &[(f64, f64); 3], to_t: impl Fn(f64) -> f64) -> Option<[f64; 3]> {
    let mut a = [[0.0f64; 3]; 3];
    let mut b = [0.0f64; 3];
    for (i, &(x, y)) in sample.iter().enumerate() {
        let t = to_t(x);
        a[i] = [1.0, t, t * t];
        b[i] = y;
    }
    solve_gauss::<3>(a, b)
}

// ---------------------------------------------------------------------------
// Stage 4: Coupled 10-parameter robust surface fitting & margin expansion
// ---------------------------------------------------------------------------

fn fit_and_evaluate_curves(
    curves: &[CurveSamples],
    depth_perception: f64,
) -> Result<DewarpEstimate> {
    let mut x_lo = f64::INFINITY;
    let mut x_hi = f64::NEG_INFINITY;
    let mut mids = Vec::with_capacity(curves.len());
    for c in curves {
        let mut ys = Vec::with_capacity(c.len());
        for &(x, y) in c {
            x_lo = x_lo.min(x);
            x_hi = x_hi.max(x);
            ys.push(y);
        }
        mids.push(median_f64(&mut ys));
    }
    let x_span = x_hi - x_lo;
    if !x_span.is_finite() || x_span < 0.30 {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    let y_min = mids.iter().copied().fold(f64::INFINITY, f64::min);
    let y_max = mids.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let curve_span_v = y_max - y_min;
    if !curve_span_v.is_finite() || curve_span_v < MIN_CURVE_SPAN_V {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    let mut lambdas: Vec<f64> = mids.iter().map(|&y| (y - y_min) / curve_span_v).collect();
    let to_t = |x: f64| 2.0 * (x - x_lo) / x_span - 1.0;

    // 10-parameter coupled model: (1 - lam) * f_top(t) + lam * f_bot(t).
    let d2_pen = poly4_d2_penalty();
    let ridge = 1e-4;
    let mut theta = [0.0f64; 10];
    theta[0] = y_min;
    theta[5] = y_max;

    let mut total_pts = 0usize;
    for c in curves {
        total_pts += c.len();
    }
    if total_pts < 10 {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    for iter in 0..6 {
        let mut ata = [[0.0f64; 10]; 10];
        let mut atb = [0.0f64; 10];
        for (ci, curve) in curves.iter().enumerate() {
            let lam = lambdas[ci];
            let w_top = 1.0 - lam;
            for &(x, y) in curve {
                let t = to_t(x);
                let phi = poly4_basis(t);
                let y_hat = dot5(&theta[0..5], &phi) * w_top + dot5(&theta[5..10], &phi) * lam;
                let weight = if iter == 0 {
                    1.0
                } else {
                    robust_weight((y - y_hat).abs(), 0.008, iter >= 2)
                };
                if weight <= 0.0 {
                    continue;
                }
                let mut row = [0.0f64; 10];
                for j in 0..5 {
                    row[j] = w_top * phi[j];
                    row[5 + j] = lam * phi[j];
                }
                for r in 0..10 {
                    let wr = weight * row[r];
                    atb[r] += wr * y;
                    for col in r..10 {
                        ata[r][col] += wr * row[col];
                    }
                }
            }
        }
        for r in 0..10 {
            for col in 0..r {
                ata[r][col] = ata[col][r];
            }
        }
        for j in 0..5 {
            ata[j][j] += 1e-6;
            ata[5 + j][5 + j] += 1e-6;
            for k in 0..5 {
                let p = ridge * d2_pen[j][k];
                ata[j][k] += p;
                ata[5 + j][5 + k] += p;
            }
        }
        let Some(next_theta) = solve_gauss::<10>(ata, atb) else {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        };
        theta = next_theta;

        // Analytically update each curve's vertical coordinate lambda_c.
        let mut l_min = f64::INFINITY;
        let mut l_max = f64::NEG_INFINITY;
        for (ci, curve) in curves.iter().enumerate() {
            let mut num = 0.0f64;
            let mut den = 0.0f64;
            for &(x, y) in curve {
                let t = to_t(x);
                let phi = poly4_basis(t);
                let tv = dot5(&theta[0..5], &phi);
                let bv = dot5(&theta[5..10], &phi);
                let diff = bv - tv;
                let y_hat = tv + lambdas[ci] * diff;
                let w = robust_weight((y - y_hat).abs(), 0.008, iter >= 2);
                num += w * diff * (y - tv);
                den += w * diff * diff;
            }
            if den > 1e-9 {
                lambdas[ci] = (num / den).clamp(-0.5, 1.5);
            }
            l_min = l_min.min(lambdas[ci]);
            l_max = l_max.max(lambdas[ci]);
        }
        if iter < 5 && (l_max - l_min) > 0.05 {
            let span = l_max - l_min;
            for lam in &mut lambdas {
                *lam = (*lam - l_min) / span;
            }
        }
    }

    let l_min = lambdas.iter().copied().fold(f64::INFINITY, f64::min);
    let l_max = lambdas.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut top_c = [0.0f64; 5];
    let mut bot_c = [0.0f64; 5];
    for j in 0..5 {
        top_c[j] = (1.0 - l_min) * theta[j] + l_min * theta[5 + j];
        bot_c[j] = (1.0 - l_max) * theta[j] + l_max * theta[5 + j];
    }

    // Residual & inlier ratio across all traced points.
    let mut sq_sum = 0.0f64;
    let mut inliers = 0usize;
    for (ci, curve) in curves.iter().enumerate() {
        let lam = lambdas[ci];
        for &(x, y) in curve {
            let phi = poly4_basis(to_t(x));
            let y_hat = (1.0 - lam) * dot5(&theta[0..5], &phi) + lam * dot5(&theta[5..10], &phi);
            let res = (y - y_hat).abs();
            if res <= MAX_RESIDUAL_NORM {
                inliers += 1;
                sq_sum += res * res;
            }
        }
    }
    let inlier_ratio = (inliers as f64) / (total_pts as f64);
    let fit_residual = if inliers > 0 {
        (sq_sum / (inliers as f64)).sqrt()
    } else {
        1.0
    };

    let top_poly = CenteredPoly4 {
        coeffs: top_c,
        x_lo,
        x_hi,
    };
    let bot_poly = CenteredPoly4 {
        coeffs: bot_c,
        x_lo,
        x_hi,
    };

    // PBI-30 Pitfall #2: curvature-preserving margin expansion across [0, 1].
    let mut m_top = f64::INFINITY;
    let mut m_bot = f64::INFINITY;
    for k in 0..=EXPAND_SAMPLES {
        let x = (k as f64) / (EXPAND_SAMPLES as f64);
        let ty = top_poly.eval_extrapolated_damped(x);
        let by = bot_poly.eval_extrapolated_damped(x);
        let hc = by - ty;
        if !hc.is_finite() || hc <= 0.05 {
            return Ok(flat_estimate(
                DewarpMesh::identity(),
                0.0,
                0.0,
                fit_residual,
            ));
        }
        m_top = m_top.min(ty / hc);
        m_bot = m_bot.min((1.0 - by) / hc);
    }
    let m_top = m_top.max(0.0);
    let m_bot = m_bot.max(0.0);

    let mut top_pts = Vec::with_capacity(CONTROL_POINTS);
    let mut bot_pts = Vec::with_capacity(CONTROL_POINTS);
    for i in 0..CONTROL_POINTS {
        let x = (i as f64) / ((CONTROL_POINTS - 1) as f64);
        let ty = top_poly.eval_extrapolated_damped(x);
        let by = bot_poly.eval_extrapolated_damped(x);
        let hc = (by - ty).max(0.05);
        top_pts.push([x, (ty - m_top * hc).clamp(0.0, 1.0)]);
        bot_pts.push([x, (by + m_bot * hc).clamp(0.0, 1.0)]);
    }

    let mesh = DewarpMesh {
        top_pts,
        bottom_pts: bot_pts,
        depth_perception,
    };
    if mesh.validate().is_err() {
        return Ok(flat_estimate(
            DewarpMesh::identity(),
            0.0,
            0.0,
            fit_residual,
        ));
    }

    let sag_ratio = mesh_max_curvature(&mesh);
    let opposite_tilt_ratio = compute_opposite_tilt_ratio(&mesh);
    let min_top_bot_sep = compute_min_separation(&mesh);
    let guard = SafetyGuardInput {
        sag_ratio,
        opposite_tilt_ratio,
        fit_residual,
        inlier_ratio,
        curve_span_v,
        min_top_bot_sep,
    };
    let status = if should_apply_dewarp(&guard) {
        DewarpStatus::Applied
    } else {
        DewarpStatus::FlatSkipped
    };
    Ok(DewarpEstimate {
        status,
        mesh,
        max_curvature: sag_ratio,
        max_tilt: opposite_tilt_ratio,
        fit_residual,
    })
}

// ---------------------------------------------------------------------------
// Polynomial & linear algebra helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct CenteredPoly4 {
    coeffs: [f64; 5],
    x_lo: f64,
    x_hi: f64,
}

impl CenteredPoly4 {
    fn to_t(self, x: f64) -> f64 {
        let span = (self.x_hi - self.x_lo).max(1e-6);
        2.0 * (x - self.x_lo) / span - 1.0
    }

    fn eval_t(&self, t: f64) -> f64 {
        let c = &self.coeffs;
        c[0] + t * (c[1] + t * (c[2] + t * (c[3] + t * c[4])))
    }

    fn slope_t(&self, t: f64) -> f64 {
        let c = &self.coeffs;
        c[1] + t * (2.0 * c[2] + t * (3.0 * c[3] + t * 4.0 * c[4]))
    }

    fn eval_clamped_x(&self, x: f64) -> f64 {
        let t = self.to_t(x).clamp(-1.05, 1.05);
        self.eval_t(t)
    }

    fn eval_extrapolated_damped(&self, x: f64) -> f64 {
        let span = (self.x_hi - self.x_lo).max(1e-6);
        let t = self.to_t(x);
        if (-1.0..=1.0).contains(&t) {
            return self.eval_t(t);
        }
        let edge_t = if t < -1.0 { -1.0 } else { 1.0 };
        let dt = t - edge_t;
        let dx_per_dt = 0.5 * span;
        let slope_dx = (self.slope_t(edge_t) / dx_per_dt).clamp(-0.6, 0.6);
        let dx = dt * dx_per_dt;
        self.eval_t(edge_t) + slope_dx * dx
    }
}

fn poly4_basis(t: f64) -> [f64; 5] {
    let t2 = t * t;
    [1.0, t, t2, t2 * t, t2 * t2]
}

fn dot5(a: &[f64], b: &[f64; 5]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] + a[4] * b[4]
}

/// Exact integral over `[-1, 1]` of `p''(t) p''(t)^T` for degree-4 monomial basis.
fn poly4_d2_penalty() -> [[f64; 5]; 5] {
    let mut pen = [[0.0f64; 5]; 5];
    // p''(t) = [0, 0, 2, 6t, 12t^2]
    pen[2][2] = 8.0; // int_{-1}^1 4 dt
    pen[2][4] = 16.0; // int_{-1}^1 24 t^2 dt
    pen[4][2] = 16.0;
    pen[3][3] = 24.0; // int_{-1}^1 36 t^2 dt
    pen[4][4] = 57.6; // int_{-1}^1 144 t^4 dt
    pen
}

fn robust_weight(abs_res: f64, delta: f64, tukey_tail: bool) -> f64 {
    if tukey_tail {
        let cutoff = delta * 3.5;
        if abs_res >= cutoff {
            return 0.0;
        }
        let u = abs_res / cutoff;
        let t = 1.0 - u * u;
        t * t
    } else if abs_res <= delta {
        1.0
    } else {
        delta / abs_res
    }
}

fn fit_huber_line(pts: &[(f64, f64)], delta: f64) -> Option<(f64, f64)> {
    if pts.len() < 4 {
        return None;
    }
    let mut m = 0.0f64;
    let mut c = pts.iter().map(|&(_, y)| y).sum::<f64>() / (pts.len() as f64);
    for iter in 0..6 {
        let mut ata = [[0.0f64; 2]; 2];
        let mut atb = [0.0f64; 2];
        for &(x, y) in pts {
            let w = if iter == 0 {
                1.0
            } else {
                robust_weight((y - (m * x + c)).abs(), delta, iter >= 3)
            };
            ata[0][0] += w * x * x;
            ata[0][1] += w * x;
            ata[1][1] += w;
            atb[0] += w * x * y;
            atb[1] += w * y;
        }
        ata[1][0] = ata[0][1];
        ata[0][0] += 1e-8;
        ata[1][1] += 1e-8;
        let sol = solve_gauss::<2>(ata, atb)?;
        m = sol[0];
        c = sol[1];
    }
    Some((m, c))
}

fn fit_huber_poly4(pts: &[(f64, f64)], ridge: f64, delta: f64) -> Option<CenteredPoly4> {
    if pts.len() < 5 {
        return None;
    }
    let x_lo = pts.iter().map(|&(x, _)| x).fold(f64::INFINITY, f64::min);
    let x_hi = pts
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = x_hi - x_lo;
    if !span.is_finite() || span < 1e-4 {
        return None;
    }
    let d2_pen = poly4_d2_penalty();
    let mut coeffs = [0.0f64; 5];
    coeffs[0] = pts.iter().map(|&(_, y)| y).sum::<f64>() / (pts.len() as f64);

    for iter in 0..6 {
        let mut ata = [[0.0f64; 5]; 5];
        let mut atb = [0.0f64; 5];
        for &(x, y) in pts {
            let t = 2.0 * (x - x_lo) / span - 1.0;
            let phi = poly4_basis(t);
            let w = if iter == 0 {
                1.0
            } else {
                robust_weight((y - dot5(&coeffs, &phi)).abs(), delta, iter >= 3)
            };
            if w <= 0.0 {
                continue;
            }
            for r in 0..5 {
                let wr = w * phi[r];
                atb[r] += wr * y;
                for col in r..5 {
                    ata[r][col] += wr * phi[col];
                }
            }
        }
        for r in 0..5 {
            for col in 0..r {
                ata[r][col] = ata[col][r];
            }
            ata[r][r] += 1e-6;
            for col in 0..5 {
                ata[r][col] += ridge * d2_pen[r][col];
            }
        }
        coeffs = solve_gauss::<5>(ata, atb)?;
    }
    Some(CenteredPoly4 { coeffs, x_lo, x_hi })
}

fn poly_stats(poly: &CenteredPoly4, pts: &[(f64, f64)]) -> (f64, usize) {
    let mut sq = 0.0f64;
    let mut inliers = 0usize;
    for &(x, y) in pts {
        let res = (y - poly.eval_clamped_x(x)).abs();
        if res <= MAX_RESIDUAL_NORM {
            inliers += 1;
            sq += res * res;
        }
    }
    let rms = if inliers > 0 {
        (sq / (inliers as f64)).sqrt()
    } else {
        1.0
    };
    (rms, inliers)
}

fn solve_gauss<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let mut piv = col;
        let mut max_v = a[col][col].abs();
        for (row, rvals) in a.iter().enumerate().skip(col + 1) {
            let v = rvals[col].abs();
            if v > max_v {
                max_v = v;
                piv = row;
            }
        }
        if !max_v.is_finite() || max_v < 1e-12 {
            return None;
        }
        if piv != col {
            a.swap(col, piv);
            b.swap(col, piv);
        }
        let denom = a[col][col];
        for slot in &mut a[col][col..] {
            *slot /= denom;
        }
        b[col] /= denom;
        for row in 0..N {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor.abs() > 0.0 {
                for k in col..N {
                    a[row][k] -= factor * a[col][k];
                }
                b[row] -= factor * b[col];
            }
        }
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_dot(gray: &mut [u8], w: usize, h: usize, cx: f64, cy: f64, r: f64, val: u8) {
        let x0 = (cx - r).floor().max(0.0) as usize;
        let x1 = (cx + r).ceil().min((w - 1) as f64) as usize;
        let y0 = (cy - r).floor().max(0.0) as usize;
        let y1 = (cy + r).ceil().min((h - 1) as f64) as usize;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d2 = (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2);
                if d2 <= r * r {
                    let i = y * w + x;
                    gray[i] = gray[i].min(val);
                }
            }
        }
    }

    #[test]
    fn safety_guard_boundary_values_and_rigid_skew() {
        let base = SafetyGuardInput {
            sag_ratio: 0.0046,
            opposite_tilt_ratio: 0.0,
            fit_residual: 0.002,
            inlier_ratio: 0.90,
            curve_span_v: 0.60,
            min_top_bot_sep: 0.70,
        };
        assert!(should_apply_dewarp(&base));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            sag_ratio: 0.0044,
            ..base
        }));
        assert!(should_apply_dewarp(&SafetyGuardInput {
            sag_ratio: 0.0,
            opposite_tilt_ratio: 0.016,
            ..base
        }));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            sag_ratio: 0.0,
            opposite_tilt_ratio: 0.014,
            ..base
        }));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            fit_residual: 0.016,
            ..base
        }));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            inlier_ratio: 0.50,
            ..base
        }));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            curve_span_v: 0.19,
            ..base
        }));
        assert!(!should_apply_dewarp(&SafetyGuardInput {
            min_top_bot_sep: 0.29,
            ..base
        }));

        // Rigid 0.8 deg and 3.0 deg skew have zero opposite tilt ratio.
        let skew_mesh = DewarpMesh {
            top_pts: vec![[0.0, 0.05], [0.5, 0.075], [1.0, 0.10]],
            bottom_pts: vec![[0.0, 0.90], [0.5, 0.925], [1.0, 0.95]],
            depth_perception: 2.0,
        };
        assert!(compute_opposite_tilt_ratio(&skew_mesh) < 1e-9);
        assert!(mesh_max_curvature(&skew_mesh) < 1e-9);
    }

    #[test]
    fn dark_surround_trapezoid_and_curl_is_detected_accurately() {
        let (w, h) = (400usize, 560usize);
        let mut gray = vec![35u8; w * h];
        for y in 0..h {
            let yn = y as f64 / h as f64;
            let xl = 0.12 - 0.04 * yn;
            let xr = 0.88 + 0.04 * yn;
            for x in 0..w {
                let xn = x as f64 / w as f64;
                if xn >= xl && xn <= xr {
                    let s = (xn - xl) / (xr - xl);
                    let yt = 0.09 - 0.03 * (std::f64::consts::PI * s).sin();
                    let yb = 0.91 + 0.03 * (std::f64::consts::PI * s).sin();
                    if yn >= yt && yn <= yb {
                        gray[y * w + x] = 240;
                    }
                }
            }
        }
        let est = GeometricDewarpEstimator::default()
            .estimate(&gray, w, h, None)
            .unwrap();
        assert_eq!(est.status, DewarpStatus::Applied);
        assert!(est.max_curvature > 0.015, "sag={}", est.max_curvature);
        assert!(est.max_tilt > 0.05, "tilt={}", est.max_tilt);
        assert!((est.mesh.top_pts[0][0] - 0.12).abs() < 0.03);
        assert!((est.mesh.top_pts[4][0] - 0.88).abs() < 0.03);
    }

    #[test]
    fn horizontal_curved_text_lines_are_detected_while_flat_is_skipped() {
        let (w, h) = (420usize, 580usize);
        let build = |curl_amp: f64| -> Vec<u8> {
            let mut g = vec![248u8; w * h];
            for line in 0..14 {
                let base_v = 0.10 + (line as f64) * 0.06;
                let y_scale = 2.0 * (base_v - 0.5);
                for x in 36..(w - 36) {
                    let u = x as f64 / w as f64;
                    if (x / 7) % 3 == 2 {
                        continue;
                    }
                    let dy = curl_amp * y_scale * (-u / 0.30).exp();
                    let cy = (base_v + dy) * h as f64;
                    draw_dot(&mut g, w, h, x as f64, cy, 1.6, 30);
                }
            }
            g
        };

        let est = GeometricDewarpEstimator::default();
        let curved = est.estimate(&build(0.06), w, h, None).unwrap();
        assert_eq!(curved.status, DewarpStatus::Applied);
        assert!(curved.max_curvature >= MIN_SAG_RATIO);

        let flat = est.estimate(&build(0.0), w, h, None).unwrap();
        assert_eq!(flat.status, DewarpStatus::FlatSkipped);
    }

    #[test]
    fn vertical_japanese_columns_with_and_without_rules_are_detected() {
        let (w, h) = (420usize, 580usize);
        let build = |with_rules: bool| -> Vec<u8> {
            let mut g = vec![248u8; w * h];
            let arch = |u: f64| 0.06 * (-(1.0 - u) / 0.28).exp();
            if with_rules {
                for x in 32..(w - 32) {
                    let u = x as f64 / w as f64;
                    let yt = (0.09 - arch(u)) * h as f64;
                    let yb = (0.91 + arch(u)) * h as f64;
                    draw_dot(&mut g, w, h, x as f64, yt, 1.2, 25);
                    draw_dot(&mut g, w, h, x as f64, yb, 1.2, 25);
                }
            }
            for col in 0..14 {
                let u = 0.10 + (col as f64) * 0.062;
                let x = u * w as f64;
                let y_top = (0.14 - arch(u)) * h as f64;
                let y_bot = (0.86 + arch(u)) * h as f64;
                let mut y = y_top;
                let mut k = 0usize;
                while y <= y_bot {
                    if k % 3 != 2 {
                        draw_dot(&mut g, w, h, x, y, 2.0, 25);
                    }
                    y += 5.0;
                    k += 1;
                }
            }
            g
        };

        let est = GeometricDewarpEstimator::default();
        for with_rules in [false, true] {
            let res = est.estimate(&build(with_rules), w, h, None).unwrap();
            assert_eq!(
                res.status,
                DewarpStatus::Applied,
                "expected Applied for vertical page (with_rules={with_rules}), got {res:?}"
            );
            assert!(res.max_curvature >= MIN_SAG_RATIO);
        }
    }

    #[test]
    fn blank_gradient_and_cancel_flag_behave_safely() {
        let (w, h) = (320usize, 440usize);
        let mut grad = vec![240u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f64 / w as f64) - 0.5;
                let dy = (y as f64 / h as f64) - 0.5;
                let d = (dx * dx + dy * dy).sqrt();
                grad[y * w + x] = (245.0 - 45.0 * d).clamp(0.0, 255.0) as u8;
            }
        }
        let est = GeometricDewarpEstimator::default();
        let res = est.estimate(&grad, w, h, None).unwrap();
        assert_eq!(res.status, DewarpStatus::FlatSkipped);

        let cancel = AtomicBool::new(true);
        assert!(matches!(
            est.estimate(&grad, w, h, Some(&cancel)),
            Err(PdfukeiError::CleanCancelled)
        ));
    }

    #[test]
    fn outlier_curve_is_rejected_by_robust_surface_fit() {
        let mut curves = Vec::new();
        for line in 0..10 {
            let base = 0.12 + (line as f64) * 0.08;
            let pts: CurveSamples = (0..32)
                .map(|i| {
                    let x = 0.08 + 0.84 * (i as f64 / 31.0);
                    let y = base + 0.02 * (x - 0.5).powi(2) * (base - 0.5) * 4.0;
                    (x, y)
                })
                .collect();
            curves.push(pts);
        }
        // Inject one strongly contradictory curved outlier.
        let outlier: CurveSamples = (0..32)
            .map(|i| {
                let x = 0.08 + 0.84 * (i as f64 / 31.0);
                (x, 0.50 + 0.08 * (std::f64::consts::PI * x).sin())
            })
            .collect();
        curves.push(outlier);

        let res = fit_and_evaluate_curves(&curves, DEFAULT_DEWARP_DEPTH).unwrap();
        assert!(
            res.fit_residual < MAX_RESIDUAL_NORM,
            "outlier should not inflate inlier residual: {}",
            res.fit_residual
        );
    }
}
