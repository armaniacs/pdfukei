//! Stage 1: dark-surround photographed page contour extraction.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;

use crate::Result;

use super::super::{DewarpEstimate, DewarpMesh, DewarpStatus};
use super::CONTROL_POINTS;
use super::fit::{CenteredPoly4, fit_huber_line, fit_huber_poly4, poly_stats};
use super::guard::{
    SafetyGuardInput, check_cancel, compute_min_separation, compute_opposite_tilt_ratio,
    mesh_max_curvature, should_apply_dewarp,
};
use super::ink::{median_f64, median_u8, percentile_u8};

// ---------------------------------------------------------------------------
// Stage 1: Dark-surround photographed page contour extraction
// ---------------------------------------------------------------------------

type CurvePoints = Vec<(f64, f64)>;

/// Geometry of the fitted left/right page edges and the top/bottom contour scan ranges.
struct PageSideGeometry {
    left_m: f64,
    left_c: f64,
    right_m: f64,
    right_c: f64,
    y_top_n: f64,
    y_bot_n: f64,
    tx_start: usize,
    tx_end: usize,
    bx_start: usize,
    bx_end: usize,
}

/// Estimate the paper/dark-surround threshold from border strips and center paper.
fn surround_paper_threshold(gray: &[u8], width: usize, height: usize) -> Option<u8> {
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
        return None;
    }
    let dark_cut = paper_luma - 45.0;
    let sides_dark = left_b < dark_cut || right_b < dark_cut;
    if !(top_b < dark_cut && bot_b < dark_cut && sides_dark) {
        return None;
    }

    let mut dark_borders = vec![top_b, bot_b];
    if left_b < dark_cut {
        dark_borders.push(left_b);
    }
    if right_b < dark_cut {
        dark_borders.push(right_b);
    }
    let border_dark_median = median_f64(&mut dark_borders);
    Some((0.5 * (border_dark_median + paper_luma)).clamp(60.0, 210.0) as u8)
}

/// Flood-fill dark border pixels inward, marking the outside surround.
fn flood_dark_surround(
    gray: &[u8],
    width: usize,
    height: usize,
    paper_thresh: u8,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<bool>> {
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
    Ok(outside)
}

/// Find per-row horizontal paper spans (first/last non-surround pixel).
fn find_row_spans(outside: &[bool], width: usize, height: usize) -> Vec<(usize, usize, usize)> {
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
    row_spans
}

/// Fit left/right boundary lines to row spans and derive the top/bottom scan ranges.
fn fit_side_geometry(
    row_spans: &[(usize, usize, usize)],
    width: usize,
    height: usize,
    y_top_approx: f64,
    v_span: f64,
) -> Option<PageSideGeometry> {
    let w_f = width as f64;
    let h_f = height as f64;
    let mut left_pts = Vec::new();
    let mut right_pts = Vec::new();
    for &(y, lx, rx) in row_spans {
        let yf = y as f64;
        if yf >= y_top_approx + 0.15 * v_span && yf <= y_top_approx + 0.85 * v_span {
            left_pts.push((yf / h_f, (lx as f64) / w_f));
            right_pts.push((yf / h_f, (rx as f64) / w_f));
        }
    }
    let (left_m, left_c) = fit_huber_line(&left_pts, 0.008)?;
    let (right_m, right_c) = fit_huber_line(&right_pts, 0.008)?;

    let y_top_approx_n = y_top_approx / h_f;
    let y_bot_approx_n = (row_spans.last().unwrap().0 as f64) / h_f;
    let x_tl_approx = left_m * y_top_approx_n + left_c;
    let x_tr_approx = right_m * y_top_approx_n + right_c;
    let x_bl_approx = left_m * y_bot_approx_n + left_c;
    let x_br_approx = right_m * y_bot_approx_n + right_c;

    let top_span = x_tr_approx - x_tl_approx;
    let bot_span = x_br_approx - x_bl_approx;
    if top_span < 0.25 || bot_span < 0.25 {
        return None;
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
        return None;
    }
    Some(PageSideGeometry {
        left_m,
        left_c,
        right_m,
        right_c,
        y_top_n: y_top_approx_n,
        y_bot_n: y_bot_approx_n,
        tx_start,
        tx_end,
        bx_start,
        bx_end,
    })
}

/// Scan the top and bottom paper boundary contours across the fitted ranges.
fn extract_contours(
    outside: &[bool],
    width: usize,
    height: usize,
    geom: &PageSideGeometry,
) -> Option<(CurvePoints, CurvePoints)> {
    let w_f = width as f64;
    let h_f = height as f64;
    let mut top_contour = Vec::new();
    for x in geom.tx_start..=geom.tx_end {
        if let Some(y) = (0..height).find(|&y| !outside[y * width + x]) {
            top_contour.push(((x as f64) / w_f, (y as f64) / h_f));
        }
    }
    let mut bot_contour = Vec::new();
    for x in geom.bx_start..=geom.bx_end {
        if let Some(y) = (0..height).rev().find(|&y| !outside[y * width + x]) {
            bot_contour.push(((x as f64) / w_f, (y as f64) / h_f));
        }
    }
    let top_scan_w = (geom.tx_end - geom.tx_start + 1) as f64;
    let bot_scan_w = (geom.bx_end - geom.bx_start + 1) as f64;
    if (top_contour.len() as f64) < top_scan_w * 0.60
        || (bot_contour.len() as f64) < bot_scan_w * 0.60
    {
        return None;
    }
    Some((top_contour, bot_contour))
}

/// Intersect a fitted top/bottom curve with a side boundary line (fixed-point steps).
fn intersect_side_line(poly: &CenteredPoly4, m: f64, c: f64, y_init: f64) -> [f64; 2] {
    let mut y = y_init.clamp(0.0, 1.0);
    let mut x = (m * y + c).clamp(0.0, 1.0);
    for _ in 0..3 {
        y = poly.eval_clamped_x(x).clamp(0.0, 1.0);
        x = (m * y + c).clamp(0.0, 1.0);
    }
    [x, y]
}

/// Uniformly sample a fitted curve between two normalized x coordinates.
fn sample_curve(poly: &CenteredPoly4, x0: f64, x1: f64) -> Vec<[f64; 2]> {
    (0..CONTROL_POINTS)
        .map(|i| {
            let s = (i as f64) / ((CONTROL_POINTS - 1) as f64);
            let x = (x0 + s * (x1 - x0)).clamp(0.0, 1.0);
            let y = poly.eval_clamped_x(x).clamp(0.0, 1.0);
            [x, y]
        })
        .collect()
}

/// Compute residual/tilt metrics and apply the flat-page safety guard.
fn evaluate_contour_mesh(
    mesh: DewarpMesh,
    top_poly: &CenteredPoly4,
    bot_poly: &CenteredPoly4,
    top_contour: &[(f64, f64)],
    bot_contour: &[(f64, f64)],
) -> DewarpEstimate {
    let (top_rms, top_in) = poly_stats(top_poly, top_contour);
    let (bot_rms, bot_in) = poly_stats(bot_poly, bot_contour);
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
    DewarpEstimate {
        status,
        mesh,
        max_curvature: sag_ratio,
        max_tilt: opposite_tilt_ratio,
        fit_residual,
    }
}

pub(super) fn try_extract_dark_surround(
    gray: &[u8],
    width: usize,
    height: usize,
    depth_perception: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Option<DewarpEstimate>> {
    let Some(paper_thresh) = surround_paper_threshold(gray, width, height) else {
        return Ok(None);
    };

    let outside = flood_dark_surround(gray, width, height, paper_thresh, cancel)?;

    let n = width * height;
    let paper_count = outside.iter().filter(|&&o| !o).count();
    let paper_frac = (paper_count as f64) / (n as f64);
    if !(0.25..=0.96).contains(&paper_frac) {
        return Ok(None);
    }

    let row_spans = find_row_spans(&outside, width, height);
    if row_spans.len() < height / 5 {
        return Ok(None);
    }
    let y_top_approx = row_spans.first().unwrap().0 as f64;
    let y_bot_approx = row_spans.last().unwrap().0 as f64;
    let v_span = y_bot_approx - y_top_approx;
    if v_span < (height as f64) * 0.30 {
        return Ok(None);
    }

    let Some(geom) = fit_side_geometry(&row_spans, width, height, y_top_approx, v_span) else {
        return Ok(None);
    };
    let Some((top_contour, bot_contour)) = extract_contours(&outside, width, height, &geom) else {
        return Ok(None);
    };

    let Some(top_poly) = fit_huber_poly4(&top_contour, 1e-4, 0.008) else {
        return Ok(None);
    };
    let Some(bot_poly) = fit_huber_poly4(&bot_contour, 1e-4, 0.008) else {
        return Ok(None);
    };

    // Intersect fitted top/bottom curves with left/right boundary lines (2 fixed-point steps).
    let tl = intersect_side_line(&top_poly, geom.left_m, geom.left_c, geom.y_top_n);
    let tr = intersect_side_line(&top_poly, geom.right_m, geom.right_c, geom.y_top_n);
    let bl = intersect_side_line(&bot_poly, geom.left_m, geom.left_c, geom.y_bot_n);
    let br = intersect_side_line(&bot_poly, geom.right_m, geom.right_c, geom.y_bot_n);

    if tr[0] <= tl[0] + 0.25 || br[0] <= bl[0] + 0.25 {
        return Ok(None);
    }

    let mesh = DewarpMesh {
        top_pts: sample_curve(&top_poly, tl[0], tr[0]),
        bottom_pts: sample_curve(&bot_poly, bl[0], br[0]),
        depth_perception,
    };
    if mesh.validate().is_err() {
        return Ok(None);
    }

    Ok(Some(evaluate_contour_mesh(
        mesh,
        &top_poly,
        &bot_poly,
        &top_contour,
        &bot_contour,
    )))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PdfukeiError;

    fn dark_border_page(width: usize, height: usize) -> Vec<u8> {
        let mut gray = vec![240u8; width * height];
        for y in 0..height {
            for x in 0..width {
                if y < 2 || y + 2 >= height || x < 2 || x + 2 >= width {
                    gray[y * width + x] = 10;
                }
            }
        }
        gray
    }

    #[test]
    fn surround_paper_threshold_rejects_uniform_and_accepts_dark_border() {
        let uniform = vec![240u8; 32 * 32];
        assert_eq!(surround_paper_threshold(&uniform, 32, 32), None);

        let bordered = dark_border_page(32, 32);
        assert_eq!(surround_paper_threshold(&bordered, 32, 32), Some(125));
    }

    #[test]
    fn flood_dark_surround_marks_border_and_honors_cancel() {
        let bordered = dark_border_page(32, 32);
        let outside = flood_dark_surround(&bordered, 32, 32, 125, None).unwrap();
        assert!(outside[0]);
        assert!(outside[31]);
        assert!(!outside[16 * 32 + 16]);

        let cancelled = AtomicBool::new(true);
        let err = flood_dark_surround(&bordered, 32, 32, 125, Some(&cancelled)).unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));
    }

    #[test]
    fn try_extract_dark_surround_returns_none_for_flat_and_cancels_before_flood() {
        let uniform = vec![240u8; 32 * 32];
        assert!(
            try_extract_dark_surround(&uniform, 32, 32, 0.5, None)
                .unwrap()
                .is_none()
        );

        let bordered = dark_border_page(32, 32);
        let cancelled = AtomicBool::new(true);
        let err = try_extract_dark_surround(&bordered, 32, 32, 0.5, Some(&cancelled)).unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));
    }
}
