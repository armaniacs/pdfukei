//! Pure raster helpers for Layer 2 filters (illumination surface, sliding extremes,
//! bilinear sampling, clamping).

use std::collections::VecDeque;

pub(super) fn clamp_u8(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Build the 1/8-scale illumination map `B(x, y)` using a separable monotonic-deque
/// morphological closing (dilation then erosion) of the downscaled luminance.
pub(crate) fn estimate_illumination_map(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> (Vec<f32>, usize, usize) {
    let w8 = width.div_ceil(8).max(1);
    let h8 = height.div_ceil(8).max(1);
    let mut sums = vec![0.0f64; w8 * h8];
    let mut counts = vec![0u32; w8 * h8];
    for y in 0..height {
        let by = y / 8;
        for x in 0..width {
            let bx = x / 8;
            let idx = (y * width + x) * 3;
            let luma = 0.299 * f64::from(rgb[idx])
                + 0.587 * f64::from(rgb[idx + 1])
                + 0.114 * f64::from(rgb[idx + 2]);
            sums[by * w8 + bx] += luma;
            counts[by * w8 + bx] += 1;
        }
    }
    let luma8: Vec<f32> = sums
        .iter()
        .zip(counts.iter())
        .map(|(s, c)| {
            if *c > 0 {
                (*s / f64::from(*c)) as f32
            } else {
                255.0
            }
        })
        .collect();
    let radius = ((w8 as f64) * 0.025).round().max(2.0) as usize;

    // Closing = dilation (max) then erosion (min), separable horizontal then vertical.
    let horiz_max = sliding_rows(&luma8, w8, h8, radius, true);
    let vert_max = sliding_cols(&horiz_max, w8, h8, radius, true);
    let horiz_min = sliding_rows(&vert_max, w8, h8, radius, false);
    let closed = sliding_cols(&horiz_min, w8, h8, radius, false);
    let repaired = repair_large_foreground(&closed, w8, h8);
    (repaired, w8, h8)
}

/// Number of terms in the 2D cubic paper-surface polynomial.
const SURFACE_TERMS: usize = 10;

pub(super) fn surface_basis(u: f64, v: f64) -> [f64; SURFACE_TERMS] {
    [
        1.0,
        u,
        v,
        u * u,
        u * v,
        v * v,
        u * u * u,
        u * u * v,
        u * v * v,
        v * v * v,
    ]
}

pub(super) fn surface_eval(coef: &[f64; SURFACE_TERMS], u: f64, v: f64) -> f64 {
    let phi = surface_basis(u, v);
    let mut sum = 0.0;
    for (c, p) in coef.iter().zip(phi.iter()) {
        sum += c * p;
    }
    sum
}

pub(super) fn norm_coord(index: usize, len: usize) -> f64 {
    if len <= 1 {
        0.0
    } else {
        2.0 * index as f64 / (len - 1) as f64 - 1.0
    }
}

pub(super) fn solve_surface_system(
    mut a: [[f64; SURFACE_TERMS]; SURFACE_TERMS],
    mut b: [f64; SURFACE_TERMS],
) -> Option<[f64; SURFACE_TERMS]> {
    for col in 0..SURFACE_TERMS {
        let mut pivot = col;
        for row in (col + 1)..SURFACE_TERMS {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        let diag = a[col][col];
        for cell in &mut a[col][col..] {
            *cell /= diag;
        }
        b[col] /= diag;
        for row in 0..SURFACE_TERMS {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor == 0.0 {
                continue;
            }
            for c in col..SURFACE_TERMS {
                a[row][c] -= factor * a[col][c];
            }
            b[row] -= factor * b[col];
        }
    }
    Some(b)
}

/// Repair large dark/colored foreground regions (thicker than the closing kernel)
/// so the illumination estimate does not collapse onto the foreground itself.
///
/// A robust cubic paper-surface is fitted to non-foreground cells and substituted
/// only where the closing result is significantly below the surface; paper cells
/// (including vignetted corners) keep their local closing value.
pub(super) fn repair_large_foreground(closed: &[f32], w8: usize, h8: usize) -> Vec<f32> {
    repair_large_foreground_with_iterations(closed, w8, h8).0
}

/// Cheap O(N) pre-check: ordinary paper pages (smooth vignette or uniform)
/// have no closed-map cells far below the brightest paper value, so the
/// expensive 4-iteration cubic surface fit can be skipped. Non-finite input
/// takes the safe fallback path without running the fit.
pub(super) fn needs_surface_repair(closed: &[f32], w8: usize, h8: usize) -> bool {
    if w8 < 2 || h8 < 2 || closed.len() < w8 * h8 {
        return false;
    }
    let mut high = 0.0f32;
    for &v in closed.iter().take(w8 * h8) {
        if !v.is_finite() {
            return false;
        }
        if v > high {
            high = v;
        }
    }
    if high <= 1.0 {
        return false;
    }
    let threshold = high * 0.60;
    closed.iter().take(w8 * h8).any(|&v| v < threshold)
}

pub(super) fn repair_large_foreground_with_iterations(
    closed: &[f32],
    w8: usize,
    h8: usize,
) -> (Vec<f32>, usize) {
    let n = closed.len();
    if w8 < 2 || h8 < 2 || n == 0 {
        return (closed.to_vec(), 0);
    }
    if closed.iter().any(|v| !v.is_finite()) {
        return (
            closed
                .iter()
                .map(|&v| if v.is_finite() { v } else { 255.0 })
                .collect(),
            0,
        );
    }
    if !needs_surface_repair(closed, w8, h8) {
        return (closed.to_vec(), 0);
    }
    let mut active = vec![true; n];
    let mut surface: Option<Vec<f64>> = None;
    let mut iterations = 0usize;
    for _ in 0..4 {
        iterations += 1;
        let mut ata = [[0.0f64; SURFACE_TERMS]; SURFACE_TERMS];
        let mut atb = [0.0f64; SURFACE_TERMS];
        let mut count = 0usize;
        for y in 0..h8 {
            let v = norm_coord(y, h8);
            for x in 0..w8 {
                let i = y * w8 + x;
                if !active[i] {
                    continue;
                }
                let u = norm_coord(x, w8);
                let phi = surface_basis(u, v);
                let value = f64::from(closed[i]);
                for r in 0..SURFACE_TERMS {
                    atb[r] += phi[r] * value;
                    for c in 0..SURFACE_TERMS {
                        ata[r][c] += phi[r] * phi[c];
                    }
                }
                count += 1;
            }
        }
        if count < SURFACE_TERMS {
            break;
        }
        let Some(coef) = solve_surface_system(ata, atb) else {
            break;
        };
        let mut preds = Vec::with_capacity(n);
        for y in 0..h8 {
            let v = norm_coord(y, h8);
            for x in 0..w8 {
                let u = norm_coord(x, w8);
                preds.push(surface_eval(&coef, u, v));
            }
        }
        for i in 0..n {
            active[i] = f64::from(closed[i]) >= preds[i] - 8.0;
        }
        surface = Some(preds);
    }
    let Some(preds) = surface else {
        return (closed.to_vec(), 0);
    };
    let mut out = closed.to_vec();
    for i in 0..n {
        let pred = preds[i].clamp(1.0, 255.0);
        let c = f64::from(closed[i]);
        if c < pred * 0.92 {
            out[i] = pred as f32;
        }
    }
    (out, iterations)
}

pub(super) fn sliding_rows(
    src: &[f32],
    w: usize,
    h: usize,
    radius: usize,
    take_max: bool,
) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let res = sliding_extreme_1d(row, radius, take_max);
        out[y * w..(y + 1) * w].copy_from_slice(&res);
    }
    out
}

pub(super) fn sliding_cols(
    src: &[f32],
    w: usize,
    h: usize,
    radius: usize,
    take_max: bool,
) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    let mut col = vec![0.0f32; h];
    for x in 0..w {
        for (y, slot) in col.iter_mut().enumerate() {
            *slot = src[y * w + x];
        }
        let res = sliding_extreme_1d(&col, radius, take_max);
        for (y, value) in res.into_iter().enumerate() {
            out[y * w + x] = value;
        }
    }
    out
}

/// Sliding window max/min with edge clamping using a monotonic deque (`O(N)`).
pub(crate) fn sliding_extreme_1d(src: &[f32], radius: usize, take_max: bool) -> Vec<f32> {
    let n = src.len();
    let mut out = vec![0.0f32; n];
    if n == 0 {
        return out;
    }
    let mut deque: VecDeque<usize> = VecDeque::new();
    let mut added: isize = -1;
    for (i, slot) in out.iter_mut().enumerate() {
        let want_right = (i + radius).min(n - 1) as isize;
        while added < want_right {
            added += 1;
            let idx = added as usize;
            while let Some(&back) = deque.back() {
                let dominated = if take_max {
                    src[back] <= src[idx]
                } else {
                    src[back] >= src[idx]
                };
                if dominated {
                    deque.pop_back();
                } else {
                    break;
                }
            }
            deque.push_back(idx);
        }
        let left_bound = i.saturating_sub(radius);
        while let Some(&front) = deque.front() {
            if front < left_bound {
                deque.pop_front();
            } else {
                break;
            }
        }
        if let Some(&best) = deque.front() {
            *slot = src[best];
        }
    }
    out
}

/// Bilinear interpolation of the 1/8-scale map at full-resolution pixel `(x, y)`.
pub(crate) fn sample_bilinear(map: &[f32], w8: usize, h8: usize, x: usize, y: usize) -> f64 {
    if w8 == 0 || h8 == 0 || map.is_empty() {
        return 255.0;
    }
    let fx = ((x as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (w8 - 1) as f64);
    let fy = ((y as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (h8 - 1) as f64);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w8 - 1);
    let y1 = (y0 + 1).min(h8 - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    let v00 = f64::from(map[y0 * w8 + x0]);
    let v10 = f64::from(map[y0 * w8 + x1]);
    let v01 = f64::from(map[y1 * w8 + x0]);
    let v11 = f64::from(map[y1 * w8 + x1]);
    let top = v00 * (1.0 - tx) + v10 * tx;
    let bottom = v01 * (1.0 - tx) + v11 * tx;
    top * (1.0 - ty) + bottom * ty
}
