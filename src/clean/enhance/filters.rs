//! Pure Layer 2 pixel filters (color classification, whitening, ink darkening,
//! text readability enhancement, despeckling). No PDF, filesystem, or network I/O.

use rayon::prelude::*;

use super::raster::{
    BackgroundSampleAxes, checked_rgb_len, clamp_u8, estimate_illumination_map, luma_rgb,
    sample_background_bilinear,
};
use super::{
    COLOR_RATIO_THRESHOLD, ENHANCE_DARK_GAIN, ENHANCE_DETAIL_LARGE_WEIGHT,
    ENHANCE_DETAIL_NOISE_FLOOR, ENHANCE_DETAIL_RADIUS_LARGE, ENHANCE_DETAIL_RADIUS_SMALL,
    ENHANCE_DETAIL_SMALL_WEIGHT, ENHANCE_INTEGRATED_DARK_GAIN_SCALE,
    ENHANCE_INTEGRATED_DARK_SATURATION_AMOUNT, ENHANCE_LIGHT_GAIN, ENHANCE_MIN_BG,
    INK_BLACK_POINT_CAP, INK_BLACK_POINT_FLOOR, INK_BLACK_POINT_FULL, INK_BLACK_POINT_PERCENTILE,
    INK_GAMMA_MAX, INK_PAPER_CUTOFF_LUMA, INK_PAPER_FLOOR, INK_SOFT_TAIL_START, INK_USM_ALPHA,
    INK_USM_NOISE_FLOOR, INK_USM_RADIUS, InkContrastOutcome, MIN_UNPROTECTED_NON_PAPER_FRACTION,
    PROTECTED_INK_BLACK_POINT_PERCENTILE,
};
use crate::clean::ColorClass;
use crate::clean::protect::FigureProtectionMap;

/// Classify an RGB buffer as `Color` when enough chromatic pixels are present.
pub(crate) fn classify_color(rgb: &[u8]) -> ColorClass {
    let total = rgb.len() / 3;
    if total == 0 {
        return ColorClass::Gray;
    }
    let chromatic = rgb
        .par_chunks_exact(3)
        .filter(|px| {
            let max = px[0].max(px[1]).max(px[2]);
            let min = px[0].min(px[1]).min(px[2]);
            max - min > 24 && min < 220
        })
        .count();
    if chromatic as f64 / total as f64 >= COLOR_RATIO_THRESHOLD {
        ColorClass::Color
    } else {
        ColorClass::Gray
    }
}

/// Sauvola local adaptive binarization returning `true` for dark pixels.
///
/// Uses sliding-window sums equivalent to integral images in `O(W x H)` time
/// and `O(W)` memory: window radius `(15 * target_dpi / 300).max(5)`, `k = 0.25`,
/// `R = 128`: `T = mean * (1 + k * (stddev / R - 1))`; pixel is dark when `luma < T`.
pub(crate) fn sauvola_dark_mask(
    rgb: &[u8],
    width: usize,
    height: usize,
    target_dpi: f64,
) -> Vec<bool> {
    let mut dark = vec![false; width * height];
    if width == 0 || height == 0 {
        return dark;
    }
    let luma = rgb_to_luma(rgb);
    let win_r = (15.0 * target_dpi / 300.0).round().max(5.0) as usize;

    // Split rows into independent bands. Window sums are exact integer sums, so
    // seeding each band from the clamped vertical window yields bit-identical
    // per-pixel thresholds to the legacy sequential rolling accumulator.
    let bands = (rayon::current_num_threads().max(1) * 2).min(height).max(1);
    let band_rows = height.div_ceil(bands).max(1);
    dark.par_chunks_mut(band_rows * width)
        .enumerate()
        .for_each_init(
            || (vec![0u64; width], vec![0u64; width]),
            |(col_sum, col_sq), (band_idx, band)| {
                col_sum.fill(0);
                col_sq.fill(0);
                let y_start = band_idx * band_rows;
                let add_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
                    let base = row * width;
                    for x in 0..width {
                        let v = u64::from(luma[base + x]);
                        col_sum[x] += v;
                        col_sq[x] += v * v;
                    }
                };
                let sub_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
                    let base = row * width;
                    for x in 0..width {
                        let v = u64::from(luma[base + x]);
                        col_sum[x] -= v;
                        col_sq[x] -= v * v;
                    }
                };
                let first_row = y_start.saturating_sub(win_r);
                let last_row = (y_start + win_r).min(height - 1);
                for row in first_row..=last_row {
                    add_row(row, col_sum, col_sq);
                }
                let mut pref_sum = vec![0u64; width + 1];
                let mut pref_sq = vec![0u64; width + 1];
                for (local_row, out_row) in band.chunks_mut(width).enumerate() {
                    let y = y_start + local_row;
                    if y > y_start {
                        let add_y = y + win_r;
                        if add_y < height {
                            add_row(add_y, col_sum, col_sq);
                        }
                        if y > win_r {
                            sub_row(y - win_r - 1, col_sum, col_sq);
                        }
                    }
                    pref_sum[0] = 0;
                    pref_sq[0] = 0;
                    for x in 0..width {
                        pref_sum[x + 1] = pref_sum[x] + col_sum[x];
                        pref_sq[x + 1] = pref_sq[x] + col_sq[x];
                    }
                    let y0 = y.saturating_sub(win_r);
                    let y1 = (y + win_r).min(height - 1);
                    let rows = (y1 - y0 + 1) as f64;
                    for x in 0..width {
                        let x0 = x.saturating_sub(win_r);
                        let x1 = (x + win_r).min(width - 1);
                        let count = rows * ((x1 - x0 + 1) as f64);
                        let sum = (pref_sum[x1 + 1] - pref_sum[x0]) as f64;
                        let sq = (pref_sq[x1 + 1] - pref_sq[x0]) as f64;
                        let mean = sum / count;
                        let variance = (sq / count - mean * mean).max(0.0);
                        let stddev = variance.sqrt();
                        let threshold = mean * (1.0 + 0.25 * (stddev / 128.0 - 1.0));
                        let lum = f64::from(luma[y * width + x]);
                        // Sauvola's local threshold falls below the mean in flat regions;
                        // keep thick dark stroke interiors (uniform dark, low variance) black,
                        // but never classify genuinely bright paper (e.g. a dark vignette
                        // corner around luminance 115) as ink just because its mean is low.
                        let flat_dark_region = stddev < 12.0 && mean < 80.0 && lum < 96.0;
                        out_row[x] = lum < threshold || flat_dark_region;
                    }
                }
            },
        );
    dark
}

/// Remove only completely isolated small dark components (bounding box at most
/// `3 x 3 px` at 300 DPI scaled) with no other dark pixel in a surrounding ring
/// of radius `max(round(8 * scale), 4)`. Punctuation, dakuten, and ruby dots near
/// strokes fall inside that ring and are preserved.
pub(crate) fn despeckle_rgb_in_place(rgb: &mut [u8], width: usize, height: usize, target_dpi: f64) {
    if width == 0 || height == 0 {
        return;
    }
    let mut dark = sauvola_dark_mask(rgb, width, height, target_dpi);
    let scale = (target_dpi / 300.0).max(0.5);
    let max_dim = (3.0 * scale).round() as usize;
    let ring = ((8.0 * scale).round() as usize).max(4);

    let to_remove = isolated_small_component_indices(&dark, width, height, max_dim, ring);
    for idx in to_remove {
        dark[idx] = false;
        let base = idx * 3;
        rgb[base] = 255;
        rgb[base + 1] = 255;
        rgb[base + 2] = 255;
    }
}

/// Pixel indices of every 4-connected dark component whose bounding box fits
/// `max_dim` in both dimensions and whose surrounding ring contains no other
/// dark pixel of the *original* mask.
///
/// Replaces the legacy per-pixel DFS with run-length union-find labeling:
/// every maximal horizontal run of dark pixels becomes a node, runs overlapping
/// the previous row merge, and each component's decision depends only on its
/// own bounds plus the original mask, so the removal set matches the legacy
/// row-major DFS scan exactly (the paint below is order-free).
fn isolated_small_component_indices(
    dark: &[bool],
    width: usize,
    height: usize,
    max_dim: usize,
    ring: usize,
) -> Vec<usize> {
    // Union-find over run labels with union-by-min so canonical roots stay in
    // row-major discovery order.
    struct Dsu {
        parent: Vec<u32>,
    }
    impl Dsu {
        fn new_label(&mut self) -> u32 {
            let fresh = self.parent.len() as u32;
            self.parent.push(fresh);
            fresh
        }
        fn find(&mut self, mut label: u32) -> u32 {
            while self.parent[label as usize] != label {
                let grandparent = self.parent[self.parent[label as usize] as usize];
                self.parent[label as usize] = grandparent;
                label = grandparent;
            }
            label
        }
        /// Merge two roots; the smaller label stays canonical.
        fn union(&mut self, a: u32, b: u32) -> u32 {
            if a == b {
                return a;
            }
            if a < b {
                self.parent[b as usize] = a;
                a
            } else {
                self.parent[a as usize] = b;
                b
            }
        }
    }

    let mut dsu = Dsu { parent: Vec::new() };
    // Maximal horizontal runs of the previous/current row: (x0, x1, label),
    // sorted by `x0` because runs are discovered left to right.
    let mut prev_runs: Vec<(usize, usize, u32)> = Vec::new();
    let mut curr_runs: Vec<(usize, usize, u32)> = Vec::new();
    // Every run of the page: (y, x0, x1, label). Rewritten to the canonical
    // root once labeling finishes.
    let mut all_runs: Vec<(usize, usize, usize, u32)> = Vec::new();

    for y in 0..height {
        curr_runs.clear();
        let row = y * width;
        let mut x = 0usize;
        let mut prev_pos = 0usize;
        while x < width {
            if !dark[row + x] {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < width && dark[row + x] {
                x += 1;
            }
            let x1 = x - 1;
            // Runs that ended before this one starts cannot overlap any later
            // run of this row either, so they are skipped permanently.
            while prev_pos < prev_runs.len() && prev_runs[prev_pos].1 < x0 {
                prev_pos += 1;
            }
            let mut root: Option<u32> = None;
            let mut scan = prev_pos;
            while scan < prev_runs.len() && prev_runs[scan].0 <= x1 {
                let prev_root = dsu.find(prev_runs[scan].2);
                root = Some(match root {
                    None => prev_root,
                    Some(existing) => dsu.union(existing, prev_root),
                });
                scan += 1;
            }
            let label = root.unwrap_or_else(|| dsu.new_label());
            curr_runs.push((x0, x1, label));
            all_runs.push((y, x0, x1, label));
        }
        std::mem::swap(&mut prev_runs, &mut curr_runs);
    }

    // Per-canonical-root bounds, then order-free isolation verdicts.
    let label_count = dsu.parent.len();
    let mut bounds = vec![(usize::MAX, usize::MAX, 0usize, 0usize); label_count];
    for &mut (y, x0, x1, ref mut label) in all_runs.iter_mut() {
        let root = dsu.find(*label);
        *label = root;
        let entry = &mut bounds[root as usize];
        entry.0 = entry.0.min(x0);
        entry.1 = entry.1.min(y);
        entry.2 = entry.2.max(x1);
        entry.3 = entry.3.max(y);
    }
    // The isolation verdict depends only on the component's own bounds and the
    // original mask, so the parallel evaluation yields the same removal set as
    // the legacy row-major DFS visit order.
    let isolated: Vec<bool> = (0..label_count)
        .into_par_iter()
        .map(|label| {
            if dsu.parent[label] != label as u32 {
                return false;
            }
            let (min_x, min_y, max_x, max_y) = bounds[label];
            if max_x - min_x + 1 > max_dim || max_y - min_y + 1 > max_dim {
                return false;
            }
            let rx0 = min_x.saturating_sub(ring);
            let rx1 = (max_x + ring).min(width - 1);
            let ry0 = min_y.saturating_sub(ring);
            let ry1 = (max_y + ring).min(height - 1);
            for ry in ry0..=ry1 {
                let row = ry * width;
                for rx in rx0..=rx1 {
                    if rx >= min_x && rx <= max_x && ry >= min_y && ry <= max_y {
                        continue;
                    }
                    if dark[row + rx] {
                        return false;
                    }
                }
            }
            true
        })
        .collect();

    let mut to_remove: Vec<usize> = Vec::new();
    for &(y, x0, x1, label) in &all_runs {
        if isolated[label as usize] {
            to_remove.extend(y * width + x0..=y * width + x1);
        }
    }
    to_remove
}

/// Convert RGB8 to luminance (`0.299 R + 0.587 G + 0.114 B`).
pub(crate) fn rgb_to_luma(rgb: &[u8]) -> Vec<u8> {
    rgb.par_chunks_exact(3)
        .map(|px| {
            let y = luma_rgb(f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
            y.round().clamp(0.0, 255.0) as u8
        })
        .collect()
}

/// Soft whitening tone curve: maps normalized luminance `y_norm` to `[0, 255]`.
pub(crate) fn soft_tone_curve(y_norm: f64, strength: f64) -> f64 {
    let white_point = 250.0 - 30.0 * strength;
    let black_point = 15.0 * strength;
    let denom = (white_point - black_point).max(1e-6);
    ((y_norm - black_point) / denom).clamp(0.0, 1.0) * 255.0
}

/// Estimate the ink black point as a low percentile of the normalized luma
/// histogram, clamped to `INK_BLACK_POINT_CAP` so a nearly blank page cannot be
/// crushed by treating paper noise as ink.
pub(crate) fn estimate_ink_black_point(hist: &[u64; 256]) -> u8 {
    estimate_hist_percentile_capped(hist, INK_BLACK_POINT_PERCENTILE)
}

/// Estimate the ink black point from unprotected non-paper pixels (`S2_20`).
///
/// Returns `None` when the page lacks enough non-paper unprotected pixels
/// (nearly blank or full-page photo) so paper noise is never treated as ink.
pub(crate) fn estimate_protected_ink_black_point(
    hist_unprot_np: &[u64; 256],
    unprot_total: u64,
    unprot_non_paper: u64,
) -> Option<u8> {
    if unprot_total == 0
        || (unprot_non_paper as f64 / unprot_total as f64) < MIN_UNPROTECTED_NON_PAPER_FRACTION
    {
        return None;
    }
    Some(estimate_hist_percentile_capped(
        hist_unprot_np,
        PROTECTED_INK_BLACK_POINT_PERCENTILE,
    ))
}

pub(super) fn estimate_hist_percentile_capped(hist: &[u64; 256], percentile: f64) -> u8 {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return 0;
    }
    let target = (((total as f64) * percentile / 100.0).ceil()).max(1.0) as u64;
    let mut acc = 0u64;
    for (value, &count) in hist.iter().enumerate() {
        acc += count;
        if acc >= target {
            return (value as f64).min(INK_BLACK_POINT_CAP) as u8;
        }
    }
    INK_BLACK_POINT_CAP as u8
}

/// Fade the correction out for pages whose ink is already dark so strokes are
/// not thickened or crushed.
pub(super) fn ink_correction_trust(black_point: f64) -> f64 {
    ((black_point - INK_BLACK_POINT_FLOOR) / (INK_BLACK_POINT_FULL - INK_BLACK_POINT_FLOOR))
        .clamp(0.0, 1.0)
}

/// Compute `enhance_text`'s dark-side gain scale after the ink-contrast pass.
///
/// Returns `1.0` whenever `darken_ink` was not requested or did not apply
/// (`applied == false`), and smoothly ramps down to
/// [`ENHANCE_INTEGRATED_DARK_GAIN_SCALE`] as the effective ink correction
/// amount grows toward [`ENHANCE_INTEGRATED_DARK_SATURATION_AMOUNT`].
pub(crate) fn integrated_enhance_dark_gain_scale(
    ink_outcome: Option<InkContrastOutcome>,
    ink_strength: f64,
) -> f64 {
    let Some(outcome) = ink_outcome.filter(|o| o.applied) else {
        return 1.0;
    };
    let strength = if ink_strength.is_finite() {
        ink_strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let effective_amount = strength * ink_correction_trust(f64::from(outcome.black_point));
    let t = (effective_amount / ENHANCE_INTEGRATED_DARK_SATURATION_AMOUNT).clamp(0.0, 1.0);
    1.0 + (ENHANCE_INTEGRATED_DARK_GAIN_SCALE - 1.0) * t
}

/// Ink contrast tone curve in illumination-normalized luminance space.
///
/// Broad power gamma built from the estimated `black_point` and `strength`,
/// with a smooth attenuation tail in `[INK_SOFT_TAIL_START, INK_PAPER_FLOOR]`
/// so midtones darken uniformly while the paper floor stays untouched. Pins
/// `0` and `255`, is identity at zero strength or `black_point <= 32`, and is
/// monotone non-decreasing for every input.
pub(crate) fn ink_tone_curve(y: f64, black_point: f64, strength: f64) -> f64 {
    let y = y.clamp(0.0, 255.0);
    let black_point = black_point.clamp(0.0, 255.0);
    let amount = (strength.clamp(0.0, 1.0) * ink_correction_trust(black_point)).clamp(0.0, 1.0);
    if amount <= 0.0 || black_point <= 0.0 || black_point >= INK_PAPER_FLOOR {
        return y;
    }
    let target_black = (black_point * (1.0 - amount)).max(1.0);
    let gamma = ((target_black / INK_PAPER_FLOOR).ln() / (black_point / INK_PAPER_FLOOR).ln())
        .clamp(1.0, INK_GAMMA_MAX);
    if gamma <= 1.0 || y >= INK_PAPER_FLOOR {
        return y;
    }
    let yg = INK_PAPER_FLOOR * (y / INK_PAPER_FLOOR).powf(gamma);
    let t = ((y - INK_SOFT_TAIL_START) / (INK_PAPER_FLOOR - INK_SOFT_TAIL_START)).clamp(0.0, 1.0);
    let w = 1.0 - t * t * (3.0 - 2.0 * t);
    (y + (yg - y) * w).clamp(0.0, 255.0)
}

/// Chroma-dependent ink weight: neutral ink gets full effect, saturated marks
/// (small legends, color glyphs) are attenuated to 15% so hue and lightness
/// stay close to the original.
pub(super) fn chroma_ink_weight(r: f64, g: f64, b: f64) -> f64 {
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    ((56.0 - chroma) / 36.0).clamp(0.15, 1.0)
}

/// Chroma gate for the high-luma guard: neutral pixels (`chroma <= 16`) get
/// weight `1.0`, saturated pixels (`chroma >= 40`) get `0.0`.
pub(super) fn high_luma_chroma_gate(chroma: f64) -> f64 {
    ((40.0 - chroma) / 24.0).clamp(0.0, 1.0)
}

/// High-luma chroma guard weight `t` toward neutral luminance.
pub(super) fn high_luma_guard_weight(y_out: f64, chroma: f64) -> f64 {
    high_luma_ramp(y_out) * high_luma_chroma_gate(chroma)
}

/// Raw high-luma ramp `((y_out - 238) / 17).clamp(0, 1)` without chroma gate.
fn high_luma_ramp(y_out: f64) -> f64 {
    ((y_out - 238.0) / 17.0).clamp(0.0, 1.0)
}

/// Blend original `(r, g, b)` with processed `(tr, tg, tb)` by protection
/// weight `p`: `original * p + processed * (1 - p)`.
fn blend_with_protection(
    original: (f64, f64, f64),
    processed: (f64, f64, f64),
    p: f64,
) -> (f64, f64, f64) {
    (
        original.0 * p + processed.0 * (1.0 - p),
        original.1 * p + processed.1 * (1.0 - p),
        original.2 * p + processed.2 * (1.0 - p),
    )
}

/// Separable box mean over a `width x height` f32 buffer with clamped edges.
/// Uses per-row prefix sums plus an in-place vertical sliding window so total
/// work is `O(W * H)` and peak memory is the output buffer plus one reusable
/// column-major scratch buffer.
pub(super) fn box_mean_separable_f32(
    src: &[f32],
    width: usize,
    height: usize,
    radius: usize,
) -> Vec<f32> {
    if width == 0 || height == 0 || src.len() < width.saturating_mul(height) {
        return Vec::new();
    }
    let n = width * height;
    let mut buf = box_mean_horizontal_pass(src, width, height, radius);
    let mut columns = vec![0.0f32; n];
    box_mean_vertical_pass_in_place(&mut buf, &mut columns, width, height, radius);
    buf
}

/// Two box means over the same source with different radii, sharing a single
/// row-prefix pass. Both outputs are bit-identical to calling
/// [`box_mean_separable_f32`] twice because every f64 add, subtract, divide,
/// and cast happens in the same order per row and per column.
#[cfg(test)]
pub(super) fn box_mean_separable_pair_f32(
    src: &[f32],
    width: usize,
    height: usize,
    radius_a: usize,
    radius_b: usize,
) -> (Vec<f32>, Vec<f32>) {
    if width == 0 || height == 0 || src.len() < width.saturating_mul(height) {
        return (Vec::new(), Vec::new());
    }
    let n = width * height;
    let (mut out_a, mut out_b) =
        box_mean_horizontal_pair_pass(src, width, height, radius_a, radius_b);
    let mut columns = vec![0.0f32; n];
    box_mean_vertical_pass_in_place(&mut out_a, &mut columns, width, height, radius_a);
    box_mean_vertical_pass_in_place(&mut out_b, &mut columns, width, height, radius_b);
    (out_a, out_b)
}

/// Two box means over the same owned source with different radii, sharing a
/// single row-prefix pass. Consumes `src` and drops it before allocating the
/// reusable column-major vertical-pass scratch buffer, keeping peak memory at
/// 3 full-resolution `f32` buffers instead of 6.
///
/// Both outputs are bit-identical to calling [`box_mean_separable_f32`] twice
/// because every f64 add, subtract, divide, and cast happens in the same order
/// per row and per column.
pub(super) fn box_mean_separable_pair_f32_consuming(
    src: Vec<f32>,
    width: usize,
    height: usize,
    radius_a: usize,
    radius_b: usize,
) -> (Vec<f32>, Vec<f32>) {
    if width == 0 || height == 0 || src.len() < width.saturating_mul(height) {
        return (Vec::new(), Vec::new());
    }
    let n = width * height;
    let (mut out_a, mut out_b) =
        box_mean_horizontal_pair_pass(&src, width, height, radius_a, radius_b);
    drop(src);
    let mut columns = vec![0.0f32; n];
    box_mean_vertical_pass_in_place(&mut out_a, &mut columns, width, height, radius_a);
    box_mean_vertical_pass_in_place(&mut out_b, &mut columns, width, height, radius_b);
    (out_a, out_b)
}

/// Row-parallel horizontal box mean for two radii sharing one prefix-sum pass.
fn box_mean_horizontal_pair_pass(
    src: &[f32],
    width: usize,
    height: usize,
    radius_a: usize,
    radius_b: usize,
) -> (Vec<f32>, Vec<f32>) {
    let n = width * height;
    let mut out_a = vec![0.0f32; n];
    let mut out_b = vec![0.0f32; n];
    out_a
        .par_chunks_mut(width)
        .zip(out_b.par_chunks_mut(width))
        .enumerate()
        .for_each_init(
            || vec![0.0f64; width + 1],
            |prefix, (y, (row_a, row_b))| {
                let row = &src[y * width..(y + 1) * width];
                prefix[0] = 0.0;
                for x in 0..width {
                    prefix[x + 1] = prefix[x] + f64::from(row[x]);
                }
                for (x, slot) in row_a.iter_mut().enumerate() {
                    let x0 = x.saturating_sub(radius_a);
                    let x1 = (x + radius_a).min(width - 1);
                    let sum = prefix[x1 + 1] - prefix[x0];
                    *slot = (sum / (x1 - x0 + 1) as f64) as f32;
                }
                for (x, slot) in row_b.iter_mut().enumerate() {
                    let x0 = x.saturating_sub(radius_b);
                    let x1 = (x + radius_b).min(width - 1);
                    let sum = prefix[x1 + 1] - prefix[x0];
                    *slot = (sum / (x1 - x0 + 1) as f64) as f32;
                }
            },
        );
    (out_a, out_b)
}

/// Row-parallel horizontal box mean with clamped edges (prefix sums per row).
fn box_mean_horizontal_pass(src: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    let n = width * height;
    let mut out = vec![0.0f32; n];
    out.par_chunks_mut(width).enumerate().for_each_init(
        || vec![0.0f64; width + 1],
        |prefix, (y, out_row)| {
            let row = &src[y * width..(y + 1) * width];
            prefix[0] = 0.0;
            for x in 0..width {
                prefix[x + 1] = prefix[x] + f64::from(row[x]);
            }
            for (x, slot) in out_row.iter_mut().enumerate() {
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(width - 1);
                let sum = prefix[x1 + 1] - prefix[x0];
                *slot = (sum / (x1 - x0 + 1) as f64) as f32;
            }
        },
    );
    out
}

/// Vertical sliding-window box mean executed in place using caller-provided
/// column-major scratch (`columns.len() == width * height`).
///
/// Each column replays the exact same f64 running-window operations as the
/// serial loop, preserving bit-identical output. Results land in `columns`,
/// then [`scatter_transpose_f32`] moves them back to row-major in `buf`.
fn box_mean_vertical_pass_in_place(
    buf: &mut [f32],
    columns: &mut [f32],
    width: usize,
    height: usize,
    radius: usize,
) {
    columns
        .par_chunks_mut(height)
        .enumerate()
        .for_each(|(x, column)| {
            let mut window = 0.0f64;
            for y in 0..=radius.min(height - 1) {
                window += f64::from(buf[y * width + x]);
            }
            for (y, slot) in column.iter_mut().enumerate() {
                if y > 0 {
                    if y > radius {
                        window -= f64::from(buf[(y - radius - 1) * width + x]);
                    }
                    let add = y + radius;
                    if add < height {
                        window += f64::from(buf[add * width + x]);
                    }
                }
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(height - 1);
                *slot = (window / (y1 - y0 + 1) as f64) as f32;
            }
        });
    scatter_transpose_f32(columns, buf, width, height);
}

/// Transpose the column-major scratch (`columns[x * height + y]`) into the
/// row-major `out[y * width + x]` with cache-blocked tiles.
///
/// Pure data movement, so the result is bit-identical to the previous
/// element-wise scatter. The tile walk keeps both the scratch reads and the
/// output writes contiguous instead of fetching a full cache line per element
/// at a `height * 4` byte stride.
fn scatter_transpose_f32(columns: &[f32], out: &mut [f32], width: usize, height: usize) {
    const TILE: usize = 32;
    if width == 0 || height == 0 {
        return;
    }
    out.par_chunks_mut(TILE * width)
        .enumerate()
        .for_each(|(ty, band_rows)| {
            let y0 = ty * TILE;
            let rows = band_rows.len() / width;
            let mut tile = [0.0f32; TILE * TILE];
            for tx in 0..width.div_ceil(TILE) {
                let x0 = tx * TILE;
                let x1 = (x0 + TILE).min(width);
                let band_width = x1 - x0;
                // Read the source tile column by column: contiguous per column.
                for x in x0..x1 {
                    let base = x * height;
                    for (yi, y) in (y0..y0 + rows).enumerate() {
                        tile[yi * band_width + (x - x0)] = columns[base + y];
                    }
                }
                // Write the staged tile row by row: contiguous per row.
                for yi in 0..rows {
                    let out_row = &mut band_rows[yi * width..(yi + 1) * width];
                    for (xi, slot) in out_row[x0..x1].iter_mut().enumerate() {
                        *slot = tile[yi * band_width + xi];
                    }
                }
            }
        });
}

/// Minimum fraction of bright, low-chroma pixels required to trust the page
/// as paper-backed. Full-bleed photos and large colorful maps fall below this
/// threshold and are left un-whitened instead of being bleached white.
const MIN_PAPER_CANDIDATE_FRACTION: f64 = 0.10;

/// Fraction of pixels that look like paper (bright and near-achromatic).
pub(super) fn paper_candidate_fraction(rgb: &[u8], width: usize, height: usize) -> f64 {
    let Some(expected) = checked_rgb_len(width, height) else {
        return 0.0;
    };
    if expected == 0 || rgb.len() < expected {
        return 0.0;
    }
    let total = width * height;
    if total == 0 {
        return 0.0;
    }
    let paper = rgb
        .par_chunks_exact(3)
        .take(total)
        .filter(|px| {
            let max = px[0].max(px[1]).max(px[2]);
            let min = px[0].min(px[1]).min(px[2]);
            max - min <= 24
                && luma_rgb(f64::from(px[0]), f64::from(px[1]), f64::from(px[2])) >= 100.0
        })
        .count();
    paper as f64 / total as f64
}

/// Whiten paper background in place (legacy path without figure protection).
pub(crate) fn whiten_rgb_in_place(rgb: &mut [u8], width: usize, height: usize, strength: f64) {
    whiten_rgb_impl(rgb, width, height, strength, None);
}

/// Whiten paper background in place with continuous figure protection (`W1` blend)
/// and high-luminance chromatic preservation (`chroma_gate`).
pub(crate) fn whiten_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: &FigureProtectionMap,
) {
    whiten_rgb_impl(rgb, width, height, strength, Some(protection));
}

pub(super) fn whiten_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: Option<&FigureProtectionMap>,
) {
    let Some(expected) = checked_rgb_len(width, height) else {
        return;
    };
    if width == 0 || height == 0 || rgb.len() < expected {
        return;
    }
    if paper_candidate_fraction(rgb, width, height) < MIN_PAPER_CANDIDATE_FRACTION {
        return;
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let background_axes = BackgroundSampleAxes::new(width, height, w8, h8);
    let strength = strength.clamp(0.0, 1.0);
    let use_chroma_guard = protection.is_some();
    let active_map = protection.filter(|m| !m.is_empty());
    let map_table = active_map.map(|m| m.sampling_table(width, height));
    let protection = active_map.zip(map_table.as_ref());
    let rows = &mut rgb[..expected];
    rows.par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..width {
                let idx = x * 3;
                let r = f64::from(row[idx]);
                let g = f64::from(row[idx + 1]);
                let b = f64::from(row[idx + 2]);
                let luma = luma_rgb(r, g, b);
                let bg = sample_background_bilinear(&background, w8, h8, &background_axes, x, y)
                    .max(32.0);
                let y_norm = (luma * 255.0 / bg).min(255.0);
                let y_out = soft_tone_curve(y_norm, strength);
                let gain = y_out / y_norm.max(1.0);
                let scale = 255.0 / bg * gain;
                let rn = r * scale;
                let gn = g * scale;
                let bn = b * scale;
                let t = if use_chroma_guard {
                    high_luma_guard_weight(y_out, r.max(g).max(b) - r.min(g).min(b))
                } else {
                    high_luma_ramp(y_out)
                };
                let wr = rn * (1.0 - t) + y_out * t;
                let wg = gn * (1.0 - t) + y_out * t;
                let wb = bn * (1.0 - t) + y_out * t;
                let (out_r, out_g, out_b) = if let Some((map, table)) = protection {
                    let p = f64::from(map.sample_bilinear_with(table, x, y));
                    blend_with_protection((r, g, b), (wr, wg, wb), p)
                } else {
                    (wr, wg, wb)
                };
                row[idx] = clamp_u8(out_r);
                row[idx + 1] = clamp_u8(out_g);
                row[idx + 2] = clamp_u8(out_b);
            }
        });
}

/// Apply the opt-in ink contrast curve in place (legacy whole-page black point).
pub(crate) fn darken_ink_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(rgb, width, height, false, 0.0, strength, None, false)
}

/// Apply the opt-in ink contrast curve in place with continuous figure protection:
/// estimates black point over unprotected non-paper pixels (`S2_20`) and attenuates
/// luminance shifts by `(1.0 - p)`.
pub(crate) fn darken_ink_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: &FigureProtectionMap,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        false,
        0.0,
        strength,
        Some(protection),
        false,
    )
}

/// Unified single-pass whiten + darken-ink correction (no figure protection).
pub(crate) fn whiten_and_darken_ink_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_strength: f64,
    ink_strength: f64,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        true,
        whiten_strength,
        ink_strength,
        None,
        false,
    )
}

/// Unified single-pass whiten + darken-ink correction with continuous figure
/// protection (`W1` blend) and the small-color chroma attenuation gate.
pub(crate) fn whiten_and_darken_ink_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_strength: f64,
    ink_strength: f64,
    protection: &FigureProtectionMap,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        true,
        whiten_strength,
        ink_strength,
        Some(protection),
        false,
    )
}

/// Estimate illumination and normalize every pixel's luminance to `[0, 255]`.
pub(super) fn normalize_illumination_luma(rgb: &[u8], width: usize, height: usize) -> Vec<f32> {
    let Some(expected) = checked_rgb_len(width, height) else {
        return Vec::new();
    };
    if width == 0 || height == 0 || rgb.len() < expected {
        return Vec::new();
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let background_axes = BackgroundSampleAxes::new(width, height, w8, h8);
    let mut y_norm = vec![0.0f32; width * height];
    y_norm
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, slot) in row.iter_mut().enumerate() {
                let i = y * width + x;
                let idx = i * 3;
                let luma = luma_rgb(
                    f64::from(rgb[idx]),
                    f64::from(rgb[idx + 1]),
                    f64::from(rgb[idx + 2]),
                );
                let bg = sample_background_bilinear(&background, w8, h8, &background_axes, x, y)
                    .max(32.0);
                *slot = (luma * 255.0 / bg).min(255.0) as f32;
            }
        });
    y_norm
}

/// Estimate the ink black point from the normalized luma buffer, using
/// unprotected non-paper pixels when figure protection is present.
pub(super) fn estimate_darken_ink_black_point(
    y_norm: &[f32],
    width: usize,
    height: usize,
    has_protection: bool,
    active_map: Option<&FigureProtectionMap>,
) -> Option<u8> {
    if has_protection {
        if width == 0 || height == 0 {
            return estimate_protected_ink_black_point(&[0u64; 256], 0, 0);
        }
        let map_table = active_map.map(|m| m.sampling_table(width, height));
        let protection = active_map.zip(map_table.as_ref());
        let (hist_unprot_np, unprot_total, unprot_np) = y_norm
            .par_chunks(width)
            .take(height)
            .enumerate()
            .fold(
                || ([0u64; 256], 0u64, 0u64),
                |(mut hist, mut total, mut np), (y, row)| {
                    for (x, &value) in row.iter().enumerate() {
                        let p = protection
                            .map_or(0.0, |(map, table)| map.sample_bilinear_with(table, x, y));
                        if p >= 0.5 {
                            continue;
                        }
                        let normalized = f64::from(value);
                        total += 1;
                        if normalized < INK_PAPER_CUTOFF_LUMA {
                            hist[normalized.round().clamp(0.0, 255.0) as usize] += 1;
                            np += 1;
                        }
                    }
                    (hist, total, np)
                },
            )
            .reduce(
                || ([0u64; 256], 0u64, 0u64),
                |(mut a_hist, a_total, a_np), (b_hist, b_total, b_np)| {
                    for (slot, value) in a_hist.iter_mut().zip(b_hist.iter()) {
                        *slot += *value;
                    }
                    (a_hist, a_total + b_total, a_np + b_np)
                },
            );
        estimate_protected_ink_black_point(&hist_unprot_np, unprot_total, unprot_np)
    } else {
        let hist = y_norm
            .par_chunks(4096)
            .map(|chunk| {
                let mut hist = [0u64; 256];
                for &normalized in chunk {
                    hist[f64::from(normalized).round().clamp(0.0, 255.0) as usize] += 1;
                }
                hist
            })
            .reduce(
                || [0u64; 256],
                |mut a, b| {
                    for (slot, value) in a.iter_mut().zip(b.iter()) {
                        *slot += *value;
                    }
                    a
                },
            );
        Some(estimate_ink_black_point(&hist))
    }
}

/// Dark-side unsharp-mask step in normalized luminance space.
pub(super) fn usm_pre_ink_luma(yn: f64, ink_weight: f64, valley: f64, amount: f64) -> f64 {
    (yn - INK_USM_ALPHA * amount * ink_weight * valley).max(0.0)
}

/// Apply the ink tone curve below the paper floor, or whiten the paper tail.
#[allow(clippy::too_many_arguments)]
pub(super) fn tone_map_ink_luma(
    yn: f64,
    y_pre: f64,
    black_point: u8,
    ink_strength: f64,
    ink_weight: f64,
    do_whiten: bool,
    white_point: f64,
) -> f64 {
    if y_pre <= INK_PAPER_FLOOR {
        let y_ink = ink_tone_curve(y_pre, f64::from(black_point), ink_strength);
        yn + (y_ink - yn) * ink_weight
    } else if do_whiten {
        let t_w =
            ((y_pre - INK_PAPER_FLOOR) / (white_point - INK_PAPER_FLOOR).max(1e-6)).clamp(0.0, 1.0);
        let s_w = t_w * t_w * (3.0 - 2.0 * t_w);
        INK_PAPER_FLOOR + s_w * (255.0 - INK_PAPER_FLOOR)
    } else {
        y_pre
    }
}

/// Scale original RGB to the tone-mapped luma while preserving chroma, with the
/// high-luma chroma guard pulling neutral paper to pure white.
pub(super) fn guard_ink_rgb_chroma(
    r: f64,
    g: f64,
    b: f64,
    luma: f64,
    chroma: f64,
    y_out: f64,
) -> (f64, f64, f64) {
    let t = high_luma_guard_weight(y_out, chroma);
    if luma < 1e-6 || (r == g && g == b) {
        (y_out, y_out, y_out)
    } else {
        let scale = y_out / luma;
        let rn = r * scale;
        let gn = g * scale;
        let bn = b * scale;
        (
            rn * (1.0 - t) + y_out * t,
            gn * (1.0 - t) + y_out * t,
            bn * (1.0 - t) + y_out * t,
        )
    }
}

/// Single in-place pass applying the ink tone curve, optional paper whitening,
/// chroma-preserving scaling, and figure-protection blending.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_darken_ink_tone_pass(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    y_norm: &[f32],
    local_mean: Option<&[f32]>,
    black_point: u8,
    ink_strength: f64,
    amount: f64,
    do_whiten: bool,
    white_point: f64,
    active_map: Option<&FigureProtectionMap>,
) {
    let Some(expected) = checked_rgb_len(width, height) else {
        return;
    };
    if width == 0 || height == 0 || rgb.len() < expected {
        return;
    }
    let pixels = width * height;
    if y_norm.len() < pixels || local_mean.is_some_and(|mean| mean.len() < pixels) {
        return;
    }
    let map_table = active_map.map(|m| m.sampling_table(width, height));
    let protection = active_map.zip(map_table.as_ref());
    let rows = &mut rgb[..expected];
    rows.par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..width {
                let i = y * width + x;
                let idx = x * 3;
                let r = f64::from(row[idx]);
                let g = f64::from(row[idx + 1]);
                let b = f64::from(row[idx + 2]);
                let luma = luma_rgb(r, g, b);
                let chroma = r.max(g).max(b) - r.min(g).min(b);
                let ink_weight = chroma_ink_weight(r, g, b);
                let yn = f64::from(y_norm[i]);
                let valley = local_mean.map_or(0.0, |mean| {
                    (f64::from(mean[i]) - yn - INK_USM_NOISE_FLOOR).max(0.0)
                });
                let y_pre = usm_pre_ink_luma(yn, ink_weight, valley, amount);
                let y_out = tone_map_ink_luma(
                    yn,
                    y_pre,
                    black_point,
                    ink_strength,
                    ink_weight,
                    do_whiten,
                    white_point,
                );

                // High-luma chromatic guard: neutral paper is pushed to pure white
                // while bright colored graphics (e.g. high-luma yellow) keep chroma.
                let (tr, tg, tb) = guard_ink_rgb_chroma(r, g, b, luma, chroma, y_out);

                let (out_r, out_g, out_b) = if let Some((map, table)) = protection {
                    let p = f64::from(map.sample_bilinear_with(table, x, y));
                    blend_with_protection((r, g, b), (tr, tg, tb), p)
                } else {
                    (tr, tg, tb)
                };
                row[idx] = clamp_u8(out_r);
                row[idx + 1] = clamp_u8(out_g);
                row[idx + 2] = clamp_u8(out_b);
            }
        });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn darken_ink_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_requested: bool,
    whiten_strength: f64,
    ink_strength: f64,
    protection: Option<&FigureProtectionMap>,
    suppress_usm: bool,
) -> InkContrastOutcome {
    let no_op = InkContrastOutcome {
        black_point: 0,
        applied: false,
    };
    let Some(expected) = checked_rgb_len(width, height) else {
        return no_op;
    };
    if width == 0 || height == 0 || rgb.len() < expected {
        return no_op;
    }
    let active_map = protection.filter(|m| !m.is_empty());

    // Single illumination-normalized luminance pass shared by black-point
    // estimation, the dark-side 3x3 USM, gamma, and paper-tail whitening.
    let y_norm = normalize_illumination_luma(rgb, width, height);

    let black_point =
        estimate_darken_ink_black_point(&y_norm, width, height, protection.is_some(), active_map);
    let Some(black_point) = black_point else {
        if whiten_requested {
            whiten_rgb_impl(rgb, width, height, whiten_strength, protection);
        }
        return no_op;
    };

    let amount = ink_strength.clamp(0.0, 1.0) * ink_correction_trust(f64::from(black_point));
    if amount <= 0.0 {
        if whiten_requested {
            whiten_rgb_impl(rgb, width, height, whiten_strength, protection);
        }
        return InkContrastOutcome {
            black_point,
            applied: false,
        };
    }

    let do_whiten = whiten_requested
        && paper_candidate_fraction(rgb, width, height) >= MIN_PAPER_CANDIDATE_FRACTION;
    let white_point = 252.0 - 10.0 * whiten_strength.clamp(0.0, 1.0);
    let local_mean = if suppress_usm {
        None
    } else {
        Some(box_mean_separable_f32(
            &y_norm,
            width,
            height,
            INK_USM_RADIUS,
        ))
    };

    apply_darken_ink_tone_pass(
        rgb,
        width,
        height,
        &y_norm,
        local_mean.as_deref(),
        black_point,
        ink_strength,
        amount,
        do_whiten,
        white_point,
        active_map,
    );
    InkContrastOutcome {
        black_point,
        applied: true,
    }
}

/// Apply PBI-18 C2 text readability enhancement in place (single-pass multi-scale
/// asymmetric USM with a fixed dead-zone and a paper-background output ceiling).
///
/// Peak memory: 3 full-resolution `f32` buffers (`y_norm` is dropped once both
/// horizontal box-mean buffers are populated, before allocating one reusable
/// column-major scratch buffer for the in-place vertical pass); the
/// illumination map is 1/8-scale.
/// Deterministic, O(W*H) on a fixed arithmetic order.
pub(crate) fn enhance_text_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: Option<&FigureProtectionMap>,
) {
    enhance_text_rgb_impl(rgb, width, height, strength, 1.0, protection);
}

pub(super) fn enhance_text_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    dark_gain_scale: f64,
    protection: Option<&FigureProtectionMap>,
) {
    let Some(expected) = checked_rgb_len(width, height) else {
        return;
    };
    if width == 0 || height == 0 || rgb.len() < expected || !strength.is_finite() || strength <= 0.0
    {
        return;
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let background_axes = BackgroundSampleAxes::new(width, height, w8, h8);
    let active_map = protection.filter(|m| !m.is_empty());
    let map_table = active_map.map(|m| m.sampling_table(width, height));
    let protection = active_map.zip(map_table.as_ref());
    let n = width * height;

    // Full-res f32 buffer 1/3: illumination-normalized luminance.
    let mut y_norm = vec![0.0f32; n];
    y_norm
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, slot) in row.iter_mut().enumerate() {
                let i = y * width + x;
                let idx = i * 3;
                let luma = luma_rgb(
                    f64::from(rgb[idx]),
                    f64::from(rgb[idx + 1]),
                    f64::from(rgb[idx + 2]),
                );
                let bg = sample_background_bilinear(&background, w8, h8, &background_axes, x, y)
                    .max(ENHANCE_MIN_BG);
                *slot = (luma * 255.0 / bg) as f32;
            }
        });

    // Consume `y_norm` so it is dropped before allocating the vertical-pass
    // column scratch buffer, keeping peak memory at 3 full-res f32 buffers.
    let (mean_small, mean_large) = box_mean_separable_pair_f32_consuming(
        y_norm,
        width,
        height,
        ENHANCE_DETAIL_RADIUS_SMALL,
        ENHANCE_DETAIL_RADIUS_LARGE,
    );

    let s = strength.clamp(0.0, 1.0);
    let dark_gain = ENHANCE_DARK_GAIN * s * dark_gain_scale.clamp(0.0, 1.0);
    let light_gain = ENHANCE_LIGHT_GAIN * s;
    let rows = &mut rgb[..expected];
    rows.par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..width {
                let i = y * width + x;
                let idx = x * 3;
                let r = f64::from(row[idx]);
                let g = f64::from(row[idx + 1]);
                let b = f64::from(row[idx + 2]);
                let luma = luma_rgb(r, g, b);
                // Preserve a pure-black pixel and avoid division by zero.
                if luma < 1e-6 {
                    continue;
                }
                let bg = sample_background_bilinear(&background, w8, h8, &background_axes, x, y)
                    .max(ENHANCE_MIN_BG);
                let z = luma * 255.0 / bg;
                let detail = ENHANCE_DETAIL_SMALL_WEIGHT * (z - f64::from(mean_small[i]))
                    + ENHANCE_DETAIL_LARGE_WEIGHT * (z - f64::from(mean_large[i]));
                let ink_weight = chroma_ink_weight(r, g, b);
                let delta_z = if detail < 0.0 {
                    -dark_gain * ink_weight * (-detail - ENHANCE_DETAIL_NOISE_FLOOR).max(0.0)
                } else {
                    light_gain * ink_weight * (detail - ENHANCE_DETAIL_NOISE_FLOOR).max(0.0)
                };
                let delta = delta_z * bg / 255.0;
                // Never exceed the estimated local paper background (or an already
                // brighter input pixel, which is left unchanged rather than haloed).
                let ceiling = 255.0_f64.min(luma.max(bg));
                let out_y = (luma + delta).min(ceiling).clamp(0.0, 255.0);
                let gray = r == g && g == b;
                let (tr, tg, tb) = if gray {
                    (out_y, out_y, out_y)
                } else {
                    let scale = out_y / luma;
                    (r * scale, g * scale, b * scale)
                };
                let (out_r, out_g, out_b) = if let Some((map, table)) = protection {
                    let p = f64::from(map.sample_bilinear_with(table, x, y));
                    blend_with_protection((r, g, b), (tr, tg, tb), p)
                } else {
                    (tr, tg, tb)
                };
                if gray {
                    let v = clamp_u8(out_r);
                    row[idx] = v;
                    row[idx + 1] = v;
                    row[idx + 2] = v;
                } else {
                    row[idx] = clamp_u8(out_r);
                    row[idx + 1] = clamp_u8(out_g);
                    row[idx + 2] = clamp_u8(out_b);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serial per-column reference of the vertical pass plus the original
    /// element-wise row-major scatter, used to prove the strip/tile parallel
    /// rewrite is bit-identical.
    fn box_mean_serial_reference(
        src: &[f32],
        width: usize,
        height: usize,
        radius: usize,
    ) -> Vec<f32> {
        let n = width * height;
        let mut out = vec![0.0f32; n];
        for y in 0..height {
            let row = &src[y * width..(y + 1) * width];
            let mut prefix = vec![0.0f64; width + 1];
            for x in 0..width {
                prefix[x + 1] = prefix[x] + f64::from(row[x]);
            }
            for (x, slot) in out[y * width..(y + 1) * width].iter_mut().enumerate() {
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(width - 1);
                let sum = prefix[x1 + 1] - prefix[x0];
                *slot = (sum / (x1 - x0 + 1) as f64) as f32;
            }
        }
        let mut columns = vec![0.0f32; n];
        for x in 0..width {
            let mut window = 0.0f64;
            for y in 0..=radius.min(height - 1) {
                window += f64::from(out[y * width + x]);
            }
            for y in 0..height {
                if y > 0 {
                    if y > radius {
                        window -= f64::from(out[(y - radius - 1) * width + x]);
                    }
                    let add = y + radius;
                    if add < height {
                        window += f64::from(out[add * width + x]);
                    }
                }
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(height - 1);
                columns[x * height + y] = (window / (y1 - y0 + 1) as f64) as f32;
            }
        }
        for y in 0..height {
            for x in 0..width {
                out[y * width + x] = columns[x * height + y];
            }
        }
        out
    }

    /// Small deterministic pseudo-random f32 values that stay well-formed for
    /// f64 accumulation (no NaN/inf amplification).
    fn pseudo_random_buffer(width: usize, height: usize, seed: u64) -> Vec<f32> {
        let n = width * height;
        let mut state = seed | 1;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) % 4096) as f32 / 16.0
            })
            .collect()
    }

    #[test]
    fn box_mean_matches_serial_reference_across_shapes_and_radii() {
        let shapes = [
            (1usize, 1usize),
            (7, 5),
            (32, 32),
            (33, 17),
            (64, 3),
            (3, 64),
            (129, 65),
            (70, 130),
        ];
        let radii = [0usize, 1, 3, 7, 40];
        for (width, height) in shapes {
            let src = pseudo_random_buffer(width, height, (width as u64) << 8 | height as u64);
            for radius in radii {
                let got = box_mean_separable_f32(&src, width, height, radius);
                let want = box_mean_serial_reference(&src, width, height, radius);
                assert_eq!(got.len(), want.len(), "len {width}x{height} r{radius}");
                if got != want {
                    panic!("bit mismatch at {width}x{height} r{radius}");
                }
            }
        }
    }

    #[test]
    fn box_mean_pair_matches_two_single_calls_bit_for_bit() {
        let shapes = [(7usize, 5usize), (33, 17), (129, 65), (70, 130)];
        let radii = [(1usize, 3usize), (0, 7), (7, 1)];
        for (width, height) in shapes {
            let src = pseudo_random_buffer(width, height, (width as u64) << 16 | height as u64);
            for (radius_a, radius_b) in radii {
                let (got_a, got_b) =
                    box_mean_separable_pair_f32(&src, width, height, radius_a, radius_b);
                let want_a = box_mean_separable_f32(&src, width, height, radius_a);
                let want_b = box_mean_separable_f32(&src, width, height, radius_b);
                assert_eq!(got_a, want_a, "pair a {width}x{height} r{radius_a}");
                assert_eq!(got_b, want_b, "pair b {width}x{height} r{radius_b}");
            }
        }
    }

    #[test]
    fn box_mean_pair_consuming_matches_serial_reference_bit_for_bit() {
        let shapes = [
            (1usize, 1usize),
            (7, 5),
            (32, 32),
            (33, 17),
            (64, 3),
            (3, 64),
            (129, 65),
            (70, 130),
        ];
        let radii = [(0usize, 0usize), (1, 3), (0, 7), (7, 1), (3, 40)];
        for (width, height) in shapes {
            let src = pseudo_random_buffer(width, height, (width as u64) << 24 | height as u64);
            for (radius_a, radius_b) in radii {
                let (got_a, got_b) = box_mean_separable_pair_f32_consuming(
                    src.clone(),
                    width,
                    height,
                    radius_a,
                    radius_b,
                );
                let want_a = box_mean_serial_reference(&src, width, height, radius_a);
                let want_b = box_mean_serial_reference(&src, width, height, radius_b);
                assert_eq!(
                    got_a, want_a,
                    "consuming pair a {width}x{height} r{radius_a}"
                );
                assert_eq!(
                    got_b, want_b,
                    "consuming pair b {width}x{height} r{radius_b}"
                );
            }
        }
        assert_eq!(
            box_mean_separable_pair_f32_consuming(vec![1.0; 10], 4, 4, 1, 3),
            (Vec::new(), Vec::new())
        );
        assert_eq!(
            box_mean_separable_pair_f32_consuming(Vec::new(), 0, 4, 1, 3),
            (Vec::new(), Vec::new())
        );
    }

    /// Legacy DFS-based despeckle reference (the original decision logic) used
    /// to prove the run-length union-find rewrite removes exactly the same
    /// pixels.
    fn despeckle_legacy_reference(
        rgb: &[u8],
        width: usize,
        height: usize,
        target_dpi: f64,
    ) -> Vec<u8> {
        use crate::clean::enhance::raster::for_each_component_4;

        let mut out = rgb.to_vec();
        let dark = sauvola_dark_mask(rgb, width, height, target_dpi);
        let scale = (target_dpi / 300.0).max(0.5);
        let max_dim = (3.0 * scale).round() as usize;
        let ring = ((8.0 * scale).round() as usize).max(4);
        let mut to_remove: Vec<usize> = Vec::new();
        for_each_component_4(
            width,
            height,
            |idx| dark[idx],
            |bounds, component| {
                let bw = bounds.width();
                let bh = bounds.height();
                if bw > max_dim || bh > max_dim {
                    return;
                }
                let (min_x, min_y, max_x, max_y) =
                    (bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y);
                let rx0 = min_x.saturating_sub(ring);
                let rx1 = (max_x + ring).min(width - 1);
                let ry0 = min_y.saturating_sub(ring);
                let ry1 = (max_y + ring).min(height - 1);
                let mut isolated = true;
                'ring: for ry in ry0..=ry1 {
                    for rx in rx0..=rx1 {
                        if rx >= min_x && rx <= max_x && ry >= min_y && ry <= max_y {
                            continue;
                        }
                        if dark[ry * width + rx] {
                            isolated = false;
                            break 'ring;
                        }
                    }
                }
                if isolated {
                    to_remove.extend_from_slice(component);
                }
            },
        );
        for idx in to_remove {
            let base = idx * 3;
            out[base] = 255;
            out[base + 1] = 255;
            out[base + 2] = 255;
        }
        out
    }

    /// Paper-white buffer with deterministic isolated specks and short strokes.
    fn speckled_rgb(width: usize, height: usize, seed: u64) -> Vec<u8> {
        let mut rgb = vec![245u8; width * height * 3];
        let mut state = seed | 1;
        for y in 0..height {
            for x in 0..width {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let roll = (state >> 33) % 100;
                let idx = (y * width + x) * 3;
                if roll < 6 {
                    rgb[idx] = 20;
                    rgb[idx + 1] = 20;
                    rgb[idx + 2] = 20;
                } else if roll < 8 && x + 3 < width {
                    for dx in 0..3 {
                        let j = idx + dx * 3;
                        rgb[j] = 25;
                        rgb[j + 1] = 25;
                        rgb[j + 2] = 25;
                    }
                }
            }
        }
        rgb
    }

    #[test]
    fn despeckle_matches_legacy_dfs_reference() {
        for (width, height, seed, dpi) in [
            (64usize, 48usize, 1u64, 300.0f64),
            (130, 70, 2, 300.0),
            (33, 90, 3, 150.0),
            (71, 71, 4, 600.0),
        ] {
            let rgb = speckled_rgb(width, height, seed);
            let mut got = rgb.clone();
            despeckle_rgb_in_place(&mut got, width, height, dpi);
            let want = despeckle_legacy_reference(&rgb, width, height, dpi);
            assert_eq!(
                got, want,
                "despeckle mismatch {width}x{height} seed {seed} dpi {dpi}"
            );
        }
    }

    #[test]
    fn high_luma_chroma_gate_and_weight_match_boundaries() {
        assert_eq!(high_luma_chroma_gate(0.0), 1.0);
        assert_eq!(high_luma_chroma_gate(16.0), 1.0);
        assert_eq!(high_luma_chroma_gate(28.0), 0.5);
        assert_eq!(high_luma_chroma_gate(40.0), 0.0);
        assert_eq!(high_luma_chroma_gate(100.0), 0.0);

        assert_eq!(high_luma_guard_weight(238.0, 16.0), 0.0);
        assert_eq!(high_luma_guard_weight(200.0, 16.0), 0.0);
        assert_eq!(high_luma_guard_weight(246.5, 16.0), 0.5);
        assert_eq!(high_luma_guard_weight(255.0, 16.0), 1.0);
        assert_eq!(high_luma_guard_weight(255.0, 28.0), 0.5);
        assert_eq!(high_luma_guard_weight(255.0, 40.0), 0.0);
        assert_eq!(high_luma_guard_weight(246.5, 28.0), 0.25);
    }

    #[test]
    fn blend_with_protection_honors_p_zero_half_one() {
        let original = (10.0, 20.0, 30.0);
        let processed = (100.0, 200.0, 250.0);
        assert_eq!(blend_with_protection(original, processed, 0.0), processed);
        assert_eq!(blend_with_protection(original, processed, 1.0), original);
        assert_eq!(
            blend_with_protection(original, processed, 0.5),
            (55.0, 110.0, 140.0)
        );
    }

    #[test]
    fn rgb_to_luma_uses_shared_rec601_formula() {
        assert_eq!(rgb_to_luma(&[0, 0, 0, 255, 255, 255]), vec![0, 255]);
        assert_eq!(rgb_to_luma(&[128, 128, 128]), vec![128]);
        assert_eq!(rgb_to_luma(&[255, 0, 0]), vec![76]);
    }

    #[test]
    fn layer2_filter_entries_are_noop_on_short_zero_and_overflow_inputs() {
        let short_rgb = vec![200u8; 10]; // 4x4 needs 48 bytes
        let original = short_rgb.clone();

        let mut rgb = short_rgb.clone();
        whiten_rgb_impl(&mut rgb, 4, 4, 1.0, None);
        assert_eq!(rgb, original);
        let mut rgb = short_rgb.clone();
        whiten_rgb_impl(&mut rgb, usize::MAX, 2, 1.0, None);
        assert_eq!(rgb, original);
        let mut rgb = short_rgb.clone();
        whiten_rgb_impl(&mut rgb, 0, 4, 1.0, None);
        assert_eq!(rgb, original);

        let mut rgb = short_rgb.clone();
        let outcome = darken_ink_rgb_impl(&mut rgb, 4, 4, true, 1.0, 1.0, None, false);
        assert_eq!((outcome.black_point, outcome.applied), (0, false));
        assert_eq!(rgb, original);
        let mut rgb = short_rgb.clone();
        let outcome = darken_ink_rgb_impl(&mut rgb, usize::MAX, 2, false, 0.0, 1.0, None, false);
        assert_eq!((outcome.black_point, outcome.applied), (0, false));
        assert_eq!(rgb, original);

        let mut rgb = short_rgb.clone();
        apply_darken_ink_tone_pass(
            &mut rgb,
            4,
            4,
            &[128.0; 16],
            None,
            160,
            1.0,
            1.0,
            false,
            252.0,
            None,
        );
        assert_eq!(rgb, original);
        let mut rgb = short_rgb.clone();
        apply_darken_ink_tone_pass(
            &mut rgb,
            usize::MAX,
            2,
            &[128.0; 16],
            None,
            160,
            1.0,
            1.0,
            false,
            252.0,
            None,
        );
        assert_eq!(rgb, original);
        let mut rgb = short_rgb.clone();
        apply_darken_ink_tone_pass(
            &mut rgb,
            0,
            4,
            &[128.0; 16],
            None,
            160,
            1.0,
            1.0,
            false,
            252.0,
            None,
        );
        assert_eq!(rgb, original);

        // Full RGB buffer but short y_norm / local_mean must also no-op.
        let mut rgb = vec![128u8; 4 * 4 * 3];
        let original = rgb.clone();
        apply_darken_ink_tone_pass(
            &mut rgb,
            4,
            4,
            &[128.0; 4],
            None,
            160,
            1.0,
            1.0,
            false,
            252.0,
            None,
        );
        assert_eq!(rgb, original);
        let y_norm = vec![128.0f32; 16];
        let local_mean = vec![128.0f32; 10];
        apply_darken_ink_tone_pass(
            &mut rgb,
            4,
            4,
            &y_norm,
            Some(&local_mean),
            160,
            1.0,
            1.0,
            false,
            252.0,
            None,
        );
        assert_eq!(rgb, original);

        // Enhance-text early return on short / overflow inputs.
        let mut enh = short_rgb.clone();
        enhance_text_rgb_impl(&mut enh, 4, 4, 1.0, 1.0, None);
        assert_eq!(enh, short_rgb);
        let mut enh = short_rgb.clone();
        enhance_text_rgb_impl(&mut enh, usize::MAX, 2, 1.0, 1.0, None);
        assert_eq!(enh, short_rgb);
    }

    #[test]
    fn reference_entries_return_defaults_for_degenerate_inputs() {
        assert!(normalize_illumination_luma(&[255u8; 10], 4, 4).is_empty());
        assert!(normalize_illumination_luma(&[], 0, 0).is_empty());
        assert!(normalize_illumination_luma(&[], 0, 4).is_empty());
        assert!(normalize_illumination_luma(&[], 4, 0).is_empty());
        assert!(normalize_illumination_luma(&[], usize::MAX, 2).is_empty());
        assert!(normalize_illumination_luma(&[], usize::MAX, usize::MAX).is_empty());

        assert_eq!(paper_candidate_fraction(&[255u8; 10], 4, 4), 0.0);
        assert_eq!(paper_candidate_fraction(&[], 0, 0), 0.0);
        assert_eq!(paper_candidate_fraction(&[], 0, 4), 0.0);
        assert_eq!(paper_candidate_fraction(&[], usize::MAX, 2), 0.0);
        assert_eq!(paper_candidate_fraction(&[], usize::MAX, usize::MAX), 0.0);
    }

    #[test]
    fn normal_inputs_keep_expected_outputs() {
        // Normal 2x2 paper: paper candidate fraction and luma normalization stay exact.
        let paper = vec![240u8; 2 * 2 * 3];
        assert!((paper_candidate_fraction(&paper, 2, 2) - 1.0).abs() < 1e-9);
        let y = normalize_illumination_luma(&paper, 2, 2);
        assert_eq!(y.len(), 4);
        assert!(y.iter().all(|&v| (v - 255.0).abs() < 1e-6));

        // Normal whitening of a uniform light-gray page keeps pixels identical to
        // the pre-guard output (pure white after the soft tone curve).
        let mut rgb = vec![240u8; 4 * 4 * 3];
        whiten_rgb_impl(&mut rgb, 4, 4, 1.0, None);
        assert!(rgb.iter().all(|&v| v == 255));

        // Normal ink pass on a full buffer completes and reports applied.
        let mut rgb = vec![240u8; 4 * 4 * 3];
        let outcome = darken_ink_rgb_impl(&mut rgb, 4, 4, false, 0.0, 1.0, None, false);
        assert!(outcome.applied);
        assert_eq!(rgb.len(), 4 * 4 * 3);

        // Empty protection map behaves like no protection.
        let empty_map = crate::clean::protect::FigureProtectionMap::empty();
        let mut protected = vec![240u8; 4 * 4 * 3];
        whiten_rgb_impl(&mut protected, 4, 4, 1.0, Some(&empty_map));
        let mut plain = vec![240u8; 4 * 4 * 3];
        whiten_rgb_impl(&mut plain, 4, 4, 1.0, None);
        assert_eq!(protected, plain);
    }

    #[test]
    fn sauvola_dark_mask_matches_serial_reference_across_row_bands() {
        // Local copy of the legacy sequential accumulator used as the oracle.
        fn serial_reference(rgb: &[u8], width: usize, height: usize, dpi: f64) -> Vec<bool> {
            let luma = rgb_to_luma(rgb);
            let win_r = (15.0 * dpi / 300.0).round().max(5.0) as usize;
            let mut dark = vec![false; width * height];
            let mut col_sum = vec![0u64; width];
            let mut col_sq = vec![0u64; width];
            let add_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
                let base = row * width;
                for x in 0..width {
                    let v = u64::from(luma[base + x]);
                    col_sum[x] += v;
                    col_sq[x] += v * v;
                }
            };
            let sub_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
                let base = row * width;
                for x in 0..width {
                    let v = u64::from(luma[base + x]);
                    col_sum[x] -= v;
                    col_sq[x] -= v * v;
                }
            };
            for row in 0..=win_r.min(height - 1) {
                add_row(row, &mut col_sum, &mut col_sq);
            }
            let mut pref_sum = vec![0u64; width + 1];
            let mut pref_sq = vec![0u64; width + 1];
            for y in 0..height {
                if y > 0 {
                    let add_y = y + win_r;
                    if add_y < height {
                        add_row(add_y, &mut col_sum, &mut col_sq);
                    }
                    if y > win_r {
                        sub_row(y - win_r - 1, &mut col_sum, &mut col_sq);
                    }
                }
                pref_sum[0] = 0;
                pref_sq[0] = 0;
                for x in 0..width {
                    pref_sum[x + 1] = pref_sum[x] + col_sum[x];
                    pref_sq[x + 1] = pref_sq[x] + col_sq[x];
                }
                let y0 = y.saturating_sub(win_r);
                let y1 = (y + win_r).min(height - 1);
                let rows = (y1 - y0 + 1) as f64;
                for x in 0..width {
                    let x0 = x.saturating_sub(win_r);
                    let x1 = (x + win_r).min(width - 1);
                    let count = rows * ((x1 - x0 + 1) as f64);
                    let sum = (pref_sum[x1 + 1] - pref_sum[x0]) as f64;
                    let sq = (pref_sq[x1 + 1] - pref_sq[x0]) as f64;
                    let mean = sum / count;
                    let variance = (sq / count - mean * mean).max(0.0);
                    let stddev = variance.sqrt();
                    let threshold = mean * (1.0 + 0.25 * (stddev / 128.0 - 1.0));
                    let lum = f64::from(luma[y * width + x]);
                    let flat_dark_region = stddev < 12.0 && mean < 80.0 && lum < 96.0;
                    dark[y * width + x] = lum < threshold || flat_dark_region;
                }
            }
            dark
        }

        for (width, height, dpi) in [(73usize, 101usize, 300.0), (13, 7, 150.0), (129, 64, 300.0)] {
            let mut rgb = vec![0u8; width * height * 3];
            let mut seed = 0xdead_beef_cafe_1234u64;
            for y in 0..height {
                for x in 0..width {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let base = 205 + ((x * 31 + y * 17) % 45) as u8;
                    let is_ink = (x % 11 == 3 && y % 7 != 0) || (seed >> 60) == 0;
                    let v = if is_ink {
                        (20 + ((seed >> 40) % 90) as u8).min(base)
                    } else {
                        base
                    };
                    let i = (y * width + x) * 3;
                    rgb[i] = v;
                    rgb[i + 1] = v.saturating_sub(3);
                    rgb[i + 2] = v.saturating_add(2);
                }
            }
            let expected = serial_reference(&rgb, width, height, dpi);
            let actual = sauvola_dark_mask(&rgb, width, height, dpi);
            assert_eq!(actual, expected, "width={width} height={height} dpi={dpi}");
        }
    }
}
