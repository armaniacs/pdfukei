//! Pure raster helpers for Layer 2 filters (illumination surface, sliding extremes,
//! bilinear sampling, clamping).

use std::collections::VecDeque;

use rayon::prelude::*;

#[inline(always)]
pub(super) fn clamp_u8(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Checked byte length `width * height * 3` of an RGB buffer.
///
/// Returns `None` when the multiplication overflows `usize` so callers can
/// converge on their existing no-op / default-value path without panicking.
#[inline]
pub(super) fn checked_rgb_len(width: usize, height: usize) -> Option<usize> {
    width.checked_mul(height).and_then(|n| n.checked_mul(3))
}

/// Rec.601 luminance re-exported from `detector::image` (single definition,
/// shared without a detector → clean back-reference).
pub(crate) use crate::detector::luma_rgb;

/// Solve `a x = b` by partial-pivoted Gauss-Jordan elimination.
///
/// Returns `None` for a singular or non-finite system. The pivot choice,
/// zero threshold (`1e-12`), normalization and elimination order match the
/// legacy per-module solvers exactly so numeric results stay bit-identical.
pub(crate) fn solve_gauss<const N: usize>(
    mut a: [[f64; N]; N],
    mut b: [f64; N],
) -> Option<[f64; N]> {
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

/// Neighborhood connectivity for connected-component traversal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ComponentConnectivity {
    Four,
    Eight,
}

#[derive(Clone, Copy)]
enum FrontierOrder {
    Stack,
    Queue,
}

/// Bounding box of one connected component in pixel coordinates (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComponentBounds {
    pub min_x: usize,
    pub min_y: usize,
    pub max_x: usize,
    pub max_y: usize,
}

impl ComponentBounds {
    pub(crate) fn width(self) -> usize {
        self.max_x - self.min_x + 1
    }

    pub(crate) fn height(self) -> usize {
        self.max_y - self.min_y + 1
    }
}

fn for_each_component_inner<E>(
    width: usize,
    height: usize,
    connectivity: ComponentConnectivity,
    frontier_order: FrontierOrder,
    is_active: impl Fn(usize) -> bool,
    mut before_start: impl FnMut(usize) -> std::result::Result<(), E>,
    mut on_component: impl FnMut(ComponentBounds, &[usize]) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    let n = width.saturating_mul(height);
    let mut visited = vec![false; n];
    let mut frontier = VecDeque::new();
    let mut pixels = Vec::new();
    for start in 0..n {
        if !is_active(start) || visited[start] {
            continue;
        }
        before_start(start)?;
        visited[start] = true;
        frontier.push_back(start);
        pixels.clear();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (width, height, 0usize, 0usize);
        loop {
            let idx = match frontier_order {
                FrontierOrder::Stack => frontier.pop_back(),
                FrontierOrder::Queue => frontier.pop_front(),
            };
            let Some(idx) = idx else {
                break;
            };
            let x = idx % width;
            let y = idx / width;
            pixels.push(idx);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            match connectivity {
                ComponentConnectivity::Four => {
                    // Legacy push order: left, right, up, down.
                    if x > 0 {
                        let n = idx - 1;
                        if is_active(n) && !visited[n] {
                            visited[n] = true;
                            frontier.push_back(n);
                        }
                    }
                    if x + 1 < width {
                        let n = idx + 1;
                        if is_active(n) && !visited[n] {
                            visited[n] = true;
                            frontier.push_back(n);
                        }
                    }
                    if y > 0 {
                        let n = idx - width;
                        if is_active(n) && !visited[n] {
                            visited[n] = true;
                            frontier.push_back(n);
                        }
                    }
                    if y + 1 < height {
                        let n = idx + width;
                        if is_active(n) && !visited[n] {
                            visited[n] = true;
                            frontier.push_back(n);
                        }
                    }
                }
                ComponentConnectivity::Eight => {
                    // Legacy push order: top-to-bottom rows, left-to-right columns.
                    let x0 = x.saturating_sub(1);
                    let x1 = (x + 1).min(width - 1);
                    let y0 = y.saturating_sub(1);
                    let y1 = (y + 1).min(height - 1);
                    for ny in y0..=y1 {
                        let row = ny * width;
                        for nx in x0..=x1 {
                            let n = row + nx;
                            if n == idx {
                                continue;
                            }
                            if is_active(n) && !visited[n] {
                                visited[n] = true;
                                frontier.push_back(n);
                            }
                        }
                    }
                }
            }
        }
        on_component(
            ComponentBounds {
                min_x,
                min_y,
                max_x,
                max_y,
            },
            &pixels,
        )?;
    }
    Ok(())
}

/// Visit every 8-connected component in row-major start order using the legacy
/// LIFO DFS and neighbor order (top-to-bottom, left-to-right).
pub(crate) fn for_each_component_8(
    width: usize,
    height: usize,
    is_active: impl Fn(usize) -> bool,
    mut on_component: impl FnMut(ComponentBounds, &[usize]),
) {
    let _ = try_for_each_component_8::<()>(
        width,
        height,
        is_active,
        |_| Ok(()),
        |bounds, pixels| {
            on_component(bounds, pixels);
            Ok(())
        },
    );
}

/// Cancellable variant of [`for_each_component_8`]; `before_start` runs for each
/// new component start (used for periodic cancellation checks).
pub(crate) fn try_for_each_component_8<E>(
    width: usize,
    height: usize,
    is_active: impl Fn(usize) -> bool,
    before_start: impl FnMut(usize) -> std::result::Result<(), E>,
    on_component: impl FnMut(ComponentBounds, &[usize]) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    for_each_component_inner(
        width,
        height,
        ComponentConnectivity::Eight,
        FrontierOrder::Stack,
        is_active,
        before_start,
        on_component,
    )
}

/// Visit every 4-connected component in row-major start order using LIFO DFS
/// with the legacy left/right/up/down push order.
pub(crate) fn for_each_component_4(
    width: usize,
    height: usize,
    is_active: impl Fn(usize) -> bool,
    mut on_component: impl FnMut(ComponentBounds, &[usize]),
) {
    let _ = for_each_component_inner::<()>(
        width,
        height,
        ComponentConnectivity::Four,
        FrontierOrder::Stack,
        is_active,
        |_| Ok(()),
        |bounds, pixels| {
            on_component(bounds, pixels);
            Ok(())
        },
    );
}

/// Visit every 4-connected component using FIFO BFS with the legacy
/// left/right/up/down push order.
pub(crate) fn for_each_component_4_bfs(
    width: usize,
    height: usize,
    is_active: impl Fn(usize) -> bool,
    mut on_component: impl FnMut(ComponentBounds, &[usize]),
) {
    let _ = for_each_component_inner::<()>(
        width,
        height,
        ComponentConnectivity::Four,
        FrontierOrder::Queue,
        is_active,
        |_| Ok(()),
        |bounds, pixels| {
            on_component(bounds, pixels);
            Ok(())
        },
    );
}

/// Build the 1/8-scale illumination map `B(x, y)` using a separable monotonic-deque
/// morphological closing (dilation then erosion) of the downscaled luminance.
pub(crate) fn estimate_illumination_map(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> (Vec<f32>, usize, usize) {
    let default_map = || (vec![255.0], 1, 1);
    let Some(expected) = checked_rgb_len(width, height) else {
        return default_map();
    };
    if width == 0 || height == 0 || rgb.len() < expected {
        return default_map();
    }
    let w8 = width.div_ceil(8).max(1);
    let h8 = height.div_ceil(8).max(1);
    let Some(map_len) = w8.checked_mul(h8) else {
        return default_map();
    };
    let mut sums = vec![0.0f64; map_len];
    let mut counts = vec![0u32; map_len];
    // Parallelize per 8x8 bucket; each bucket still accumulates its own pixels
    // in row-major order, so every f64 sum is bit-identical to the serial loop.
    if width > 0 && height > 0 {
        sums.par_iter_mut()
            .zip(counts.par_iter_mut())
            .enumerate()
            .for_each(|(bucket, (sum, count))| {
                let by = bucket / w8;
                let bx = bucket % w8;
                let y_end = ((by + 1) * 8).min(height);
                let x_end = ((bx + 1) * 8).min(width);
                for y in (by * 8)..y_end {
                    for x in (bx * 8)..x_end {
                        let idx = (y * width + x) * 3;
                        let luma = luma_rgb(
                            f64::from(rgb[idx]),
                            f64::from(rgb[idx + 1]),
                            f64::from(rgb[idx + 2]),
                        );
                        *sum += luma;
                        *count += 1;
                    }
                }
            });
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
    a: [[f64; SURFACE_TERMS]; SURFACE_TERMS],
    b: [f64; SURFACE_TERMS],
) -> Option<[f64; SURFACE_TERMS]> {
    solve_gauss(a, b)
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
#[cfg(test)]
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

/// Precomputed per-axis bilinear weights for the 1/8-scale illumination map.
/// Replaying [`sample_bilinear`] with these tables executes the identical f64
/// expressions and yields bit-identical values without per-pixel division.
pub(super) struct BackgroundSampleAxes {
    x: Vec<(usize, usize, f64)>,
    y: Vec<(usize, usize, f64)>,
}

impl BackgroundSampleAxes {
    pub(super) fn new(width: usize, height: usize, w8: usize, h8: usize) -> Self {
        let x = (0..width)
            .map(|x| {
                let fx = ((x as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, w8.saturating_sub(1) as f64);
                let x0 = fx.floor() as usize;
                (x0, (x0 + 1).min(w8.saturating_sub(1)), fx - x0 as f64)
            })
            .collect();
        let y = (0..height)
            .map(|y| {
                let fy = ((y as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, h8.saturating_sub(1) as f64);
                let y0 = fy.floor() as usize;
                (y0, (y0 + 1).min(h8.saturating_sub(1)), fy - y0 as f64)
            })
            .collect();
        Self { x, y }
    }
}

#[inline(always)]
pub(super) fn sample_background_bilinear(
    map: &[f32],
    w8: usize,
    h8: usize,
    axes: &BackgroundSampleAxes,
    x: usize,
    y: usize,
) -> f64 {
    if w8 == 0 || h8 == 0 || map.is_empty() {
        return 255.0;
    }
    let (x0, x1, tx) = axes.x[x];
    let (y0, y1, ty) = axes.y[y];
    let v00 = f64::from(map[y0 * w8 + x0]);
    let v10 = f64::from(map[y0 * w8 + x1]);
    let v01 = f64::from(map[y1 * w8 + x0]);
    let v11 = f64::from(map[y1 * w8 + x1]);
    let top = v00 * (1.0 - tx) + v10 * tx;
    let bottom = v01 * (1.0 - tx) + v11 * tx;
    top * (1.0 - ty) + bottom * ty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::enhance::{
        MAX_ANALYSIS_DIM_PX, MAX_RENDER_LONG_SIDE_PX, MAX_SUPER_RES_INPUT_LONG_SIDE_PX,
        MIN_SUPER_RES_INPUT_DPI, NATIVE_DPI_CAP_THRESHOLD, clamp_long_side_to_pixels,
        effective_super_res_input_dpi, effective_target_dpi,
    };

    #[test]
    fn checked_rgb_len_reports_exact_len_and_none_on_overflow() {
        assert_eq!(checked_rgb_len(4, 4), Some(48));
        assert_eq!(checked_rgb_len(1, 1), Some(3));
        assert_eq!(checked_rgb_len(0, 4), Some(0));
        assert_eq!(checked_rgb_len(4, 0), Some(0));
        assert_eq!(checked_rgb_len(usize::MAX, 2), None);
        assert_eq!(checked_rgb_len(2, usize::MAX), None);
        let third_overflow = usize::MAX / 3 + 1;
        assert_eq!(checked_rgb_len(third_overflow, 1), None);
        assert_eq!(checked_rgb_len(usize::MAX, usize::MAX), None);
    }

    #[test]
    fn estimate_illumination_map_falls_back_on_short_zero_and_overflow_inputs() {
        // Short buffer for positive dimensions: default background map.
        assert_eq!(
            estimate_illumination_map(&[0u8; 10], 4, 4),
            (vec![255.0], 1, 1)
        );
        // Zero dimensions keep the legacy default background.
        assert_eq!(estimate_illumination_map(&[], 0, 0), (vec![255.0], 1, 1));
        assert_eq!(estimate_illumination_map(&[], 0, 4), (vec![255.0], 1, 1));
        assert_eq!(
            estimate_illumination_map(&[0u8; 9], 4, 0),
            (vec![255.0], 1, 1)
        );
        // Overflowing dimension products must not panic (debug overflow checks).
        assert_eq!(
            estimate_illumination_map(&[], usize::MAX, 2),
            (vec![255.0], 1, 1)
        );
        assert_eq!(
            estimate_illumination_map(&[], usize::MAX, usize::MAX),
            (vec![255.0], 1, 1)
        );
        // Normal input still produces a populated map.
        let rgb = vec![255u8; 4 * 4 * 3];
        let (map, w8, h8) = estimate_illumination_map(&rgb, 4, 4);
        assert_eq!((w8, h8), (1, 1));
        assert_eq!(map.len(), 1);
        assert_eq!(map[0], 255.0);
    }

    #[test]
    fn luma_rgb_matches_rec601_for_extremes_midtones_gray_and_color() {
        assert_eq!(luma_rgb(0.0, 0.0, 0.0), 0.0);
        assert!((luma_rgb(255.0, 255.0, 255.0) - 255.0).abs() < 1e-9);
        assert!((luma_rgb(128.0, 128.0, 128.0) - 128.0).abs() < 1e-9);
        assert_eq!(luma_rgb(255.0, 0.0, 0.0), 0.299 * 255.0);
        assert_eq!(luma_rgb(0.0, 255.0, 0.0), 0.587 * 255.0);
        assert_eq!(luma_rgb(0.0, 0.0, 255.0), 0.114 * 255.0);
        let mid = luma_rgb(123.0, 45.0, 200.0);
        let legacy: f64 = 0.299 * 123.0 + 0.587 * 45.0 + 0.114 * 200.0;
        assert_eq!(mid.to_bits(), legacy.to_bits());
    }

    #[test]
    fn solve_gauss_solves_known_systems_and_uses_partial_pivoting() {
        // Known 2x2 solution with zero diagonal forces a pivot swap.
        let solved = solve_gauss::<2>([[0.0, 1.0], [1.0, 0.0]], [2.0, 3.0]).unwrap();
        assert_eq!(solved, [3.0, 2.0]);

        // 3x3 known integer solution.
        let a3 = [[2.0, 1.0, -1.0], [-3.0, -1.0, 2.0], [-2.0, 1.0, 2.0]];
        let b3 = [8.0, -11.0, -3.0];
        let x3 = solve_gauss::<3>(a3, b3).unwrap();
        for (got, want) in x3.iter().zip([2.0, 3.0, -1.0]) {
            assert!((got - want).abs() < 1e-12, "got={got} want={want}");
        }
    }

    #[test]
    fn solve_gauss_handles_singular_and_non_finite_systems() {
        assert!(solve_gauss::<2>([[1.0, 2.0], [2.0, 4.0]], [1.0, 2.0]).is_none());
        assert!(solve_gauss::<1>([[0.0]], [1.0]).is_none());
        assert!(solve_gauss::<1>([[f64::NAN]], [1.0]).is_none());
        assert!(solve_gauss::<1>([[2.0]], [f64::INFINITY]).is_none());
    }

    #[test]
    fn solve_gauss_supports_8_and_10_degree_systems() {
        // 8x8 system (homography solver size).
        let mut a8 = [[0.0f64; 8]; 8];
        for (i, row) in a8.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = if i == j {
                    4.0
                } else {
                    0.5 / (i + j + 1) as f64
                };
            }
        }
        let x8 = [1.0, -2.0, 3.0, -4.0, 5.0, -6.0, 7.0, -8.0];
        let mut b8 = [0.0f64; 8];
        for i in 0..8 {
            for j in 0..8 {
                b8[i] += a8[i][j] * x8[j];
            }
        }
        let got8 = solve_gauss::<8>(a8, b8).unwrap();
        for (got, want) in got8.iter().zip(x8) {
            assert!((got - want).abs() < 1e-10, "8x8 got={got} want={want}");
        }

        // 10x10 system (surface polynomial solver size).
        let mut a10 = [[0.0f64; 10]; 10];
        for (i, row) in a10.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = if i == j {
                    5.0
                } else {
                    0.25 / (i + j + 1) as f64
                };
            }
        }
        let x10 = [1.0, -1.5, 2.0, -2.5, 3.0, -3.5, 4.0, -4.5, 5.0, -5.5];
        let mut b10 = [0.0f64; 10];
        for i in 0..10 {
            for j in 0..10 {
                b10[i] += a10[i][j] * x10[j];
            }
        }
        let got10 = solve_gauss::<10>(a10, b10).unwrap();
        for (got, want) in got10.iter().zip(x10) {
            assert!((got - want).abs() < 1e-9, "10x10 got={got} want={want}");
        }
    }

    fn collect_components_8(
        width: usize,
        height: usize,
        mask: &[u8],
    ) -> Vec<(ComponentBounds, Vec<usize>)> {
        let mut out = Vec::new();
        for_each_component_8(
            width,
            height,
            |idx| mask[idx] != 0,
            |bounds, pixels| out.push((bounds, pixels.to_vec())),
        );
        out
    }

    #[test]
    fn for_each_component_8_handles_diagonal_isolated_boundary_and_empty() {
        // 4x4 mask: diagonal chain (0,0)-(1,1)-(2,2), isolated (3,0), boundary (0,3).
        let mask: [u8; 16] = [
            1, 0, 0, 1, //
            0, 1, 0, 0, //
            0, 0, 1, 0, //
            1, 0, 0, 0,
        ];
        let comps = collect_components_8(4, 4, &mask);
        assert_eq!(comps.len(), 3);
        assert_eq!(
            comps[0].0,
            ComponentBounds {
                min_x: 0,
                min_y: 0,
                max_x: 2,
                max_y: 2
            }
        );
        let mut first = comps[0].1.clone();
        first.sort_unstable();
        assert_eq!(first, vec![0, 5, 10]);
        assert_eq!(
            comps[1],
            (
                ComponentBounds {
                    min_x: 3,
                    min_y: 0,
                    max_x: 3,
                    max_y: 0
                },
                vec![3]
            )
        );
        assert_eq!(
            comps[2],
            (
                ComponentBounds {
                    min_x: 0,
                    min_y: 3,
                    max_x: 0,
                    max_y: 3
                },
                vec![12]
            )
        );

        // Empty input and zero dimensions yield no components.
        assert!(collect_components_8(4, 4, &[0u8; 16]).is_empty());
        assert!(collect_components_8(0, 0, &[]).is_empty());
    }

    #[test]
    fn for_each_component_4_separates_diagonals_and_bfs_matches_stack_membership() {
        let mask: [u8; 16] = [
            1, 0, 0, 1, //
            0, 1, 0, 0, //
            0, 0, 1, 0, //
            1, 0, 0, 0,
        ];
        let mut four = Vec::new();
        for_each_component_4(
            4,
            4,
            |idx| mask[idx] != 0,
            |bounds, pixels| four.push((bounds, pixels.len())),
        );
        // Diagonal chain splits into three isolated pixels; (3,0) and (0,3) add two more.
        assert_eq!(four.len(), 5);
        assert!(four.iter().all(|(_, len)| *len == 1));

        let mut bfs = Vec::new();
        for_each_component_4_bfs(
            4,
            4,
            |idx| mask[idx] != 0,
            |bounds, pixels| bfs.push((bounds, pixels.len())),
        );
        assert_eq!(four, bfs);
    }

    #[test]
    fn try_for_each_component_8_propagates_cancel_before_next_component() {
        let mask = [1u8, 0, 1];
        let mut seen = Vec::new();
        let result = try_for_each_component_8::<()>(
            3,
            1,
            |idx| mask[idx] != 0,
            |start| {
                if start == 2 {
                    return Err(());
                }
                Ok(())
            },
            |bounds, pixels| {
                seen.push((bounds, pixels.to_vec()));
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].1, vec![0]);
    }

    #[test]
    fn long_side_clamp_matches_legacy_rounding_and_cap() {
        assert_eq!(
            clamp_long_side_to_pixels(100.0, 50.0, MAX_RENDER_LONG_SIDE_PX),
            (100.0, 50.0)
        );
        assert_eq!(
            clamp_long_side_to_pixels(0.2, 0.1, MAX_RENDER_LONG_SIDE_PX),
            (1.0, 1.0)
        );
        // 8400x4200 at 4200 cap -> 4200x2100.
        assert_eq!(
            clamp_long_side_to_pixels(8400.0, 4200.0, MAX_RENDER_LONG_SIDE_PX),
            (4200.0, 2100.0)
        );
        // Super-res input cap 2100.
        assert_eq!(
            clamp_long_side_to_pixels(6300.0, 3150.0, MAX_SUPER_RES_INPUT_LONG_SIDE_PX),
            (2100.0, 1050.0)
        );
    }

    #[test]
    fn effective_dpi_helpers_preserve_native_floor_cap_and_super_res_rules() {
        // Native cap applies at >= 150 DPI.
        assert!((effective_target_dpi(600.0, Some(300.0), 842.0) - 345.0).abs() < 1e-6);
        assert_eq!(
            effective_target_dpi(300.0, Some(NATIVE_DPI_CAP_THRESHOLD), 842.0),
            300.0f64.min(NATIVE_DPI_CAP_THRESHOLD * 1.15)
        );
        assert_eq!(effective_target_dpi(300.0, Some(149.9), 842.0), 300.0);
        assert_eq!(effective_target_dpi(300.0, Some(0.0), 842.0), 300.0);
        assert_eq!(effective_target_dpi(300.0, Some(-10.0), 842.0), 300.0);
        // Long-side cap wins and 18 DPI floor always applies.
        assert!((effective_target_dpi(300.0, None, 4200.0) - 72.0).abs() < 1e-9);
        assert_eq!(effective_target_dpi(10.0, None, 842.0), 18.0);
        assert_eq!(effective_target_dpi(10.0, Some(300.0), 842.0), 18.0);

        // Super-res input halves output DPI and floors at 36 DPI.
        assert!((effective_super_res_input_dpi(300.0, None, 842.0) - 150.0).abs() < 1e-9);
        assert_eq!(
            effective_super_res_input_dpi(300.0, Some(20.0), 842.0),
            MIN_SUPER_RES_INPUT_DPI
        );
        assert_eq!(
            effective_super_res_input_dpi(300.0, Some(0.0), 842.0),
            150.0
        );
        assert!(
            (effective_super_res_input_dpi(600.0, None, 2000.0)
                - MAX_SUPER_RES_INPUT_LONG_SIDE_PX / 2000.0 * 72.0)
                .abs()
                < 1e-9
        );
        assert_eq!(effective_super_res_input_dpi(10.0, None, 842.0), 36.0);
    }

    #[test]
    fn max_analysis_dim_constant_matches_legacy_2048_cap() {
        assert_eq!(MAX_ANALYSIS_DIM_PX, 2048.0);
        assert_eq!(MAX_ANALYSIS_DIM_PX as f32, 2048.0f32);
    }

    #[test]
    fn background_sampling_axes_match_legacy_bilinear_bit_for_bit() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for (w8, h8) in [(1usize, 1usize), (2, 3), (3, 5), (7, 9)] {
            let map: Vec<f32> = (0..w8 * h8)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((seed >> 40) % 4096) as f32 / 16.0
                })
                .collect();
            for (width, height) in [(1usize, 1usize), (7, 5), (8, 8), (9, 13), (64, 48)] {
                let axes = BackgroundSampleAxes::new(width, height, w8, h8);
                for y in 0..height {
                    for x in 0..width {
                        let legacy = sample_bilinear(&map, w8, h8, x, y);
                        let fast = sample_background_bilinear(&map, w8, h8, &axes, x, y);
                        assert_eq!(
                            fast.to_bits(),
                            legacy.to_bits(),
                            "w8={w8} h8={h8} width={width} height={height} x={x} y={y}"
                        );
                    }
                }
            }
        }
    }
}
