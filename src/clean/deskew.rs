//! Coarse-to-fine dominant-axis projection-variance skew detection (Layer 1 deskew).
//!
//! Sign convention: returned `skew_deg` is the clockwise tilt angle of page content
//! in display space (top-left origin, `+Y` downward). A horizontal line sloping
//! downward to the right by `+2.0°` returns `+2.0`. Applying `+skew_deg`
//! counter-clockwise in bottom-left-origin PDF space (or rotating pixels CCW by
//! `skew_deg` in top-left display space) restores horizontal/vertical alignment.

use rayon::prelude::*;

use crate::clean::resample::{UprightRotation, bilerp4};

const MIN_DIM_PX: usize = 32;
/// Fraction trimmed from each side before computing inner-region statistics.
pub(crate) const INNER_STATS_MARGIN_FRAC: f64 = 0.05;
const MIN_DARK_RATIO: f64 = 0.005;
const MIN_ABS_SKEW_DEG: f64 = 0.20;
const MIN_DOMINANCE_IMPROVEMENT_RATIO: f64 = 1.05;
const BIN_SIZE_PX: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DominantAxis {
    Horizontal,
    Vertical,
}

/// Detect clockwise skew angle (degrees) in `[-5.0, 5.0]` from a 150 DPI
/// upright grayscale buffer (`0.0` = no reliable skew detected).
pub fn detect_skew_deg(gray: &[f64], width: usize, height: usize) -> f64 {
    if width < MIN_DIM_PX || height < MIN_DIM_PX || gray.len() < width * height {
        return 0.0;
    }

    let Some((x0, x1, y0, y1)) = inner_margin_region(width, height, INNER_STATS_MARGIN_FRAC) else {
        return 0.0;
    };

    let thresh = adaptive_dark_threshold(gray, width, x0, x1, y0, y1);

    let cx = (width as f64) * 0.5;
    let cy = (height as f64) * 0.5;
    let mut dark_pts: Vec<(f64, f64)> = Vec::new();
    for y in y0..y1 {
        let row = &gray[y * width + x0..y * width + x1];
        for (ox, &v) in row.iter().enumerate() {
            if v < thresh {
                let x = x0 + ox;
                dark_pts.push((x as f64 - cx, y as f64 - cy));
            }
        }
    }

    let inner_area = (x1 - x0) * (y1 - y0);
    if (dark_pts.len() as f64) < (inner_area as f64) * MIN_DARK_RATIO {
        return 0.0;
    }

    let diag = ((width * width + height * height) as f64).sqrt();
    let num_bins = (diag / BIN_SIZE_PX).ceil() as usize + 4;
    let bin_center = (num_bins as f64) * 0.5;

    let (var_h0, var_v0) = rayon::join(
        || {
            let mut hist = vec![0.0f64; num_bins];
            projection_variance(
                &dark_pts,
                0.0,
                DominantAxis::Horizontal,
                bin_center,
                &mut hist,
            )
        },
        || {
            let mut hist = vec![0.0f64; num_bins];
            projection_variance(
                &dark_pts,
                0.0,
                DominantAxis::Vertical,
                bin_center,
                &mut hist,
            )
        },
    );
    let (axis, score0) = if var_h0 >= var_v0 {
        (DominantAxis::Horizontal, var_h0)
    } else {
        (DominantAxis::Vertical, var_v0)
    };
    if score0 <= 1e-9 {
        return 0.0;
    }

    // Stage 1: coarse search -5.0..=+5.0 (step 0.5). Scores are independent per
    // angle; collect in step order and fold with the legacy `>` tie-breaking.
    let coarse_scores: Vec<(f64, f64)> = (-10..=10)
        .into_par_iter()
        .map(|step| {
            let deg = (step as f64) * 0.5;
            let mut hist = vec![0.0f64; num_bins];
            let score = projection_variance(&dark_pts, deg, axis, bin_center, &mut hist);
            (deg, score)
        })
        .collect();
    let mut best_coarse_deg = 0.0f64;
    let mut best_coarse_score = f64::NEG_INFINITY;
    for (deg, score) in coarse_scores {
        if score > best_coarse_score {
            best_coarse_score = score;
            best_coarse_deg = deg;
        }
    }

    // Stage 2: fine search ±0.6 around coarse peak (step 0.05), clamped to [-5.0, 5.0].
    let fine_scores: Vec<(f64, f64)> = (-12..=12)
        .into_par_iter()
        .map(|step| {
            let deg = (best_coarse_deg + (step as f64) * 0.05).clamp(-5.0, 5.0);
            let mut hist = vec![0.0f64; num_bins];
            let score = projection_variance(&dark_pts, deg, axis, bin_center, &mut hist);
            (deg, score)
        })
        .collect();
    let mut best_deg = best_coarse_deg;
    let mut best_score = best_coarse_score;
    for (deg, score) in fine_scores {
        if score > best_score {
            best_score = score;
            best_deg = deg;
        }
    }

    if best_deg.abs() < MIN_ABS_SKEW_DEG || (best_score / score0) < MIN_DOMINANCE_IMPROVEMENT_RATIO
    {
        return 0.0;
    }

    best_deg
}

/// Bilinearly straighten a display-space grayscale image by rotating content
/// counter-clockwise by `skew_deg` around the image center (fills outside with `255.0`).
pub(crate) fn rotate_gray_upright(
    gray: &[f64],
    width: usize,
    height: usize,
    skew_deg: f64,
) -> Vec<f64> {
    if skew_deg.abs() < 1e-6 || width == 0 || height == 0 || gray.len() < width * height {
        return gray[..width.saturating_mul(height).min(gray.len())].to_vec();
    }

    let rot = UprightRotation::new(width, height, skew_deg);
    let mut out = vec![255.0; width * height];

    for dy_i in 0..height {
        for dx_i in 0..width {
            // Inverse map back into source coordinates (source content rotated CW by +skew_deg).
            let Some((ix, iy, fx, fy)) = rot.coords(dx_i, dy_i) else {
                continue;
            };
            let idx = iy * width + ix;
            let p00 = gray[idx];
            let p10 = gray[idx + 1];
            let p01 = gray[idx + width];
            let p11 = gray[idx + width + 1];
            out[dy_i * width + dx_i] = bilerp4(p00, p10, p01, p11, fx, fy);
        }
    }

    out
}

/// Rounded interior bounds `(x0, x1, y0, y1)` after trimming `margin_frac` from each side.
///
/// Returns `None` when the rounded interval is empty.
pub(crate) fn inner_margin_region(
    width: usize,
    height: usize,
    margin_frac: f64,
) -> Option<(usize, usize, usize, usize)> {
    let x0 = ((width as f64) * margin_frac).round() as usize;
    let x1 = (((width as f64) * (1.0 - margin_frac)).round() as usize).min(width);
    let y0 = ((height as f64) * margin_frac).round() as usize;
    let y1 = (((height as f64) * (1.0 - margin_frac)).round() as usize).min(height);
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some((x0, x1, y0, y1))
    }
}

/// Adaptive dark-pixel threshold `(mean - 0.5 * stddev.max(12.0)).min(220.0)`
/// computed over the interior region.
pub(crate) fn adaptive_dark_threshold(
    gray: &[f64],
    width: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> f64 {
    let (mean, stddev) = region_mean_stddev(gray, width, x0, x1, y0, y1);
    (mean - 0.5 * stddev.max(12.0)).min(220.0)
}

pub(crate) fn region_mean_stddev(
    gray: &[f64],
    width: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> (f64, f64) {
    let count = (x1 - x0) * (y1 - y0);
    if count == 0 {
        return (255.0, 0.0);
    }
    let mut sum = 0.0;
    for y in y0..y1 {
        for &v in &gray[y * width + x0..y * width + x1] {
            sum += v;
        }
    }
    let n = count as f64;
    let mean = sum / n;
    let mut sq = 0.0;
    for y in y0..y1 {
        for &v in &gray[y * width + x0..y * width + x1] {
            let d = v - mean;
            sq += d * d;
        }
    }
    (mean, (sq / n).sqrt())
}

fn projection_variance(
    pts: &[(f64, f64)],
    deg: f64,
    axis: DominantAxis,
    bin_center: f64,
    hist: &mut [f64],
) -> f64 {
    hist.fill(0.0);
    let rad = deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let len = hist.len();

    for &(dx, dy) in pts {
        let proj = match axis {
            DominantAxis::Horizontal => -dx * sin_a + dy * cos_a,
            DominantAxis::Vertical => dx * cos_a + dy * sin_a,
        };
        let bin = (proj / BIN_SIZE_PX + bin_center).round() as isize;
        if bin >= 0 && (bin as usize) < len {
            hist[bin as usize] += 1.0;
        }
    }

    let n = len as f64;
    let mean = hist.iter().sum::<f64>() / n;
    hist.iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_tilted_horizontal_lines(w: usize, h: usize, skew_deg: f64) -> Vec<f64> {
        let mut img = vec![255.0; w * h];
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.5;
        let rad = skew_deg.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        for y_base in (90..h - 90).step_by(22) {
            for dy_local in 0..5 {
                let uy = (y_base + dy_local) as f64 - cy;
                for ux_i in 80..w - 80 {
                    if ((ux_i - 80) / 14) % 5 == 4 {
                        continue;
                    }
                    let ux = ux_i as f64 - cx;
                    // Clockwise rotation in +Y-down image space:
                    let px = (ux * c - uy * s + cx).round() as isize;
                    let py = (ux * s + uy * c + cy).round() as isize;
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        img[(py as usize) * w + (px as usize)] = 20.0;
                    }
                }
            }
        }
        img
    }

    fn draw_tilted_vertical_lines(w: usize, h: usize, skew_deg: f64) -> Vec<f64> {
        let mut img = vec![255.0; w * h];
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.5;
        let rad = skew_deg.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        for x_base in (90..w - 90).step_by(24) {
            for dx_local in 0..5 {
                let ux = (x_base + dx_local) as f64 - cx;
                for uy_i in 90..h - 90 {
                    if ((uy_i - 90) / 14) % 5 == 4 {
                        continue;
                    }
                    let uy = uy_i as f64 - cy;
                    let px = (ux * c - uy * s + cx).round() as isize;
                    let py = (ux * s + uy * c + cy).round() as isize;
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        img[(py as usize) * w + (px as usize)] = 20.0;
                    }
                }
            }
        }
        img
    }

    #[test]
    fn detects_horizontal_and_vertical_skew_and_straightens_roundtrip() {
        let w = 640;
        let h = 900;

        for expected in [1.75, -2.30] {
            let img = draw_tilted_horizontal_lines(w, h, expected);
            let detected = detect_skew_deg(&img, w, h);
            assert!(
                (detected - expected).abs() <= 0.15,
                "horizontal skew={expected}, detected={detected}"
            );
            let straightened = rotate_gray_upright(&img, w, h, detected);
            let residual = detect_skew_deg(&straightened, w, h);
            assert!(
                residual.abs() < 0.20,
                "residual skew too large after straightening ({expected} -> {detected} -> {residual})"
            );
        }

        let v_img = draw_tilted_vertical_lines(w, h, 1.50);
        let v_detected = detect_skew_deg(&v_img, w, h);
        assert!(
            (v_detected - 1.50).abs() <= 0.15,
            "vertical skew=1.50, detected={v_detected}"
        );
    }

    #[test]
    fn inner_margin_region_and_threshold_match_legacy_formula_bitwise() {
        for (w, h, frac) in [
            (600usize, 850usize, INNER_STATS_MARGIN_FRAC),
            (501, 701, 0.05),
            (32, 33, 0.05),
            (320, 240, 0.10),
        ] {
            let legacy_x0 = ((w as f64) * frac).round() as usize;
            let legacy_x1 = (((w as f64) * (1.0 - frac)).round() as usize).min(w);
            let legacy_y0 = ((h as f64) * frac).round() as usize;
            let legacy_y1 = (((h as f64) * (1.0 - frac)).round() as usize).min(h);
            let expected = (legacy_x1 > legacy_x0 && legacy_y1 > legacy_y0)
                .then_some((legacy_x0, legacy_x1, legacy_y0, legacy_y1));
            assert_eq!(inner_margin_region(w, h, frac), expected);

            if let Some((x0, x1, y0, y1)) = expected {
                let mut img = vec![255.0f64; w * h];
                for y in 0..h {
                    for x in 0..w {
                        img[y * w + x] = ((x * 7 + y * 13) % 256) as f64;
                    }
                }
                let (mean, stddev) = region_mean_stddev(&img, w, x0, x1, y0, y1);
                let legacy_thresh = (mean - 0.5 * stddev.max(12.0)).min(220.0);
                let shared_thresh = adaptive_dark_threshold(&img, w, x0, x1, y0, y1);
                assert_eq!(shared_thresh.to_bits(), legacy_thresh.to_bits());
            }
        }
        assert_eq!(inner_margin_region(10, 10, 0.5), None);
    }

    #[test]
    fn guards_prevent_rotating_flat_blank_or_low_contrast_pages() {
        let w = 500;
        let h = 700;
        let flat = draw_tilted_horizontal_lines(w, h, 0.0);
        assert_eq!(detect_skew_deg(&flat, w, h), 0.0);

        let slightly_tilted = draw_tilted_horizontal_lines(w, h, 0.08);
        assert_eq!(detect_skew_deg(&slightly_tilted, w, h), 0.0);

        let blank = vec![255.0; w * h];
        assert_eq!(detect_skew_deg(&blank, w, h), 0.0);

        let too_small = vec![0.0; 20 * 20];
        assert_eq!(detect_skew_deg(&too_small, 20, 20), 0.0);
    }
}
