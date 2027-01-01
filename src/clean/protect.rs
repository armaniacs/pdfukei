//! Pure-Rust continuous figure and photo protection map for Layer 2 cleanup.
//!
//! Computes a DPI-invariant low-resolution map `protect(x, y) in [0.0, 1.0]`
//! separating natural/halftone photos, light-gray shaded diagrams, and
//! sustained color graphics from text strokes, thin black-and-white line art,
//! thin colored text, and paper grain. Apache-2.0 clean-room (`std` only).

use rayon::prelude::*;

use crate::clean::enhance::raster::for_each_component_8;
use crate::pixel::{BilinearAxisTable, sample_bilinear_protection_f32};

/// Target physical resolution (DPI) for multiscale low-pass downscaling.
/// Turns 150–300 DPI offset halftone dot grids into continuous midtones.
const ANALYSIS_DPI: f64 = 75.0;
/// Physical tile edge length in millimeters (~8 px at 75 DPI).
const TILE_MM: f64 = 2.7;
/// Chroma thresholds for sustained color-area detection.
const CHROMA_PIXEL_MIN: u8 = 28;
const CHROMA_PIXEL_LUMA_MAX: u8 = 245;
const CHROMA_PIXEL_BRIGHT_MIN: u8 = 50;
const CHROMA_NEIGHBOR_MIN: u8 = 22;
const CHROMA_NEIGHBOR_COUNT: u8 = 5;
const CHROMA_TILE_FRAC: f64 = 0.14;
/// Relative luminance drop below `paper_mode` for flat gray-shaded fills.
const GRAY_DROP_MIN: i32 = 12;
const GRAY_DROP_MAX: i32 = 95;
const GRAY_CHROMA_MAX: u8 = 22;
const FLAT_GRAY_GRAD_MAX: u16 = 14;
const LIGHT_GRAY_TILE_FRAC: f64 = 0.28;
const LIGHT_GRAY_EDGE_MAX: f64 = 0.30;
const STEP_EDGE_GRAD: u16 = 7;
const VIGNETTE_BOUNDARY_STEP_PX: u16 = 4;
const VIGNETTE_BOUNDARY_LUMA_JUMP: f32 = 10.0;
/// Continuous dark photo / halftone midtone thresholds.
const DARK_SOLID_HIGH: u8 = 155;
const DARK_SOLID_GRAD_MAX: u16 = 24;
const DARK_SOLID_TILE_FRAC: f64 = 0.18;
const DARK_SOLID_EDGE_MAX: f64 = 0.55;
const MIDTONE_LOW: u8 = 55;
const MIDTONE_HIGH: u8 = 225;
const MIDTONE_FLAT_GRAD_MAX: u16 = 22;
const MIDTONE_FLAT_FRAC: f64 = 0.22;
const ENTROPY_MIN: f64 = 1.85;
const NON_BIMODAL_MID_MIN: f64 = 0.18;
const STRONG_EDGE_GRAD: u16 = 40;
/// Connected-component filter requiring genuine 2D extent (rejects 1-tile bar scans/underlines).
const CANDIDATE_THRESHOLD: f32 = 0.35;
const MIN_COMPONENT_TILES: usize = 4;
const MIN_COMPONENT_EXTENT: usize = 2;
/// Post-processing dilation and feathering constants.
const DILATION_NEIGHBOR_SCALE: f32 = 0.85;
const FEATHER_RADIUS: usize = 1;
const ZERO_EPS: f32 = 0.02;

/// Continuous spatial protection weights in `[0.0, 1.0]` over a tile grid.
#[derive(Debug, Clone, PartialEq)]
pub struct FigureProtectionMap {
    grid_w: usize,
    grid_h: usize,
    values: Vec<f32>,
    protected_ratio: f64,
}

impl FigureProtectionMap {
    /// Return an empty zero-protection map (`is_empty() == true`).
    pub fn empty() -> Self {
        Self {
            grid_w: 0,
            grid_h: 0,
            values: Vec::new(),
            protected_ratio: 0.0,
        }
    }

    /// Construct a map directly from normalized grid values (used in unit tests and custom estimators).
    pub fn from_grid(grid_w: usize, grid_h: usize, values: Vec<f32>) -> Self {
        if grid_w == 0 || grid_h == 0 || grid_w.checked_mul(grid_h) != Some(values.len()) {
            return Self::empty();
        }
        let clamped: Vec<f32> = values.into_iter().map(|v| v.clamp(0.0, 1.0)).collect();
        let prot_cnt = clamped.iter().filter(|&&v| v >= 0.5).count();
        let protected_ratio = prot_cnt as f64 / (grid_w * grid_h) as f64;
        Self {
            grid_w,
            grid_h,
            values: clamped,
            protected_ratio,
        }
    }

    /// Tile grid dimensions `(grid_w, grid_h)`.
    pub fn grid_size(&self) -> (usize, usize) {
        (self.grid_w, self.grid_h)
    }

    /// Raw row-major tile weights in `[0.0, 1.0]`.
    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// Fraction of grid tiles whose protection weight is at least `0.5`.
    pub fn protected_ratio(&self) -> f64 {
        self.protected_ratio
    }

    /// Return `true` when every tile weight is `0.0` (enables fast pass-through).
    pub fn is_empty(&self) -> bool {
        self.values.iter().all(|&v| v == 0.0)
    }

    /// Sample protection weight at full-resolution pixel `(x, y)` using bilinear interpolation.
    #[inline]
    pub fn sample_bilinear(&self, x: usize, y: usize, width: usize, height: usize) -> f32 {
        if self.grid_w == 0 || self.grid_h == 0 || self.values.is_empty() {
            return 0.0;
        }
        let mw = self.grid_w;
        let mh = self.grid_h;
        let fx = if width <= 1 {
            0.0
        } else {
            (x as f64 + 0.5) * mw as f64 / width as f64 - 0.5
        }
        .clamp(0.0, (mw - 1) as f64);
        let fy = if height <= 1 {
            0.0
        } else {
            (y as f64 + 0.5) * mh as f64 / height as f64 - 0.5
        }
        .clamp(0.0, (mh - 1) as f64);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(mw - 1);
        let y1 = (y0 + 1).min(mh - 1);
        let tx = (fx - x0 as f64) as f32;
        let ty = (fy - y0 as f64) as f32;
        let top = self.values[y0 * mw + x0] * (1.0 - tx) + self.values[y0 * mw + x1] * tx;
        let bot = self.values[y1 * mw + x0] * (1.0 - tx) + self.values[y1 * mw + x1] * tx;
        top * (1.0 - ty) + bot * ty
    }

    /// Precompute per-axis bilinear sampling weights for a page of `width x height`.
    pub(crate) fn sampling_table(&self, width: usize, height: usize) -> ProtectionSamplingTable {
        if self.grid_w == 0
            || self.grid_h == 0
            || self.values.is_empty()
            || width == 0
            || height == 0
        {
            return ProtectionSamplingTable::default();
        }
        let table =
            BilinearAxisTable::<f32>::from_protection_grid(width, height, self.grid_w, self.grid_h);
        debug_assert_eq!(table.x.len(), width);
        debug_assert_eq!(table.y.len(), height);
        table
    }

    /// Sample using precomputed [`ProtectionSamplingTable`] weights, replaying the
    /// exact f32 operations of [`FigureProtectionMap::sample_bilinear`].
    ///
    /// Tables that are empty, built for a different page size, or whose axis /
    /// value lengths are inconsistent with the map grid fall back to `0.0`
    /// instead of panicking on out-of-bounds indexing.
    #[inline(always)]
    pub(crate) fn sample_bilinear_with(
        &self,
        table: &ProtectionSamplingTable,
        x: usize,
        y: usize,
    ) -> f32 {
        sample_bilinear_protection_f32(&self.values, self.grid_w, self.grid_h, table, x, y)
            .unwrap_or(0.0)
    }
}

/// Per-axis bilinear weights for [`FigureProtectionMap`] sampling.
pub(crate) type ProtectionSamplingTable = BilinearAxisTable<f32>;

/// Pluggable boundary for estimating continuous figure/photo protection maps.
///
/// Mirrors [`crate::clean::dewarp::DewarpEstimator`] so an optional layout-detection
/// model (e.g. ONNX via `tract`) can replace the default pure-Rust signal estimator
/// without changing Layer 2 integration logic.
pub trait FigureProtectionEstimator: Send + Sync {
    fn estimate(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        target_dpi: f64,
    ) -> FigureProtectionMap;
}

/// Default zero-model pure-Rust estimator using multiscale signal features.
#[derive(Debug, Default, Clone, Copy)]
pub struct SignalFigureProtectionEstimator;

impl FigureProtectionEstimator for SignalFigureProtectionEstimator {
    fn estimate(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        target_dpi: f64,
    ) -> FigureProtectionMap {
        let Some(expected) = width.checked_mul(height).and_then(|n| n.checked_mul(3)) else {
            return FigureProtectionMap::empty();
        };
        if width == 0 || height == 0 || rgb.len() < expected {
            return FigureProtectionMap::empty();
        }
        let dpi = if target_dpi.is_finite() {
            target_dpi.max(18.0)
        } else {
            150.0
        };
        let scale = (ANALYSIS_DPI / dpi).min(1.0);
        let dw = ((width as f64 * scale).round() as usize).max(1);
        let dh = ((height as f64 * scale).round() as usize).max(1);
        let tile_px = ((ANALYSIS_DPI * TILE_MM / 25.4).round() as usize).max(4);
        let gw = dw.div_ceil(tile_px).max(1);
        let gh = dh.div_ceil(tile_px).max(1);

        let (ds_luma, ds_chroma, paper_mode) =
            downscale_row_strip(&rgb[..expected], width, height, dw, dh);

        let mut tiles = vec![TileScore::default(); gw * gh];
        tiles.par_iter_mut().enumerate().for_each(|(ti, slot)| {
            let ty = ti / gw;
            let tx = ti % gw;
            let y0 = ty * tile_px;
            let y1 = (y0 + tile_px).min(dh);
            let x0 = tx * tile_px;
            let x1 = (x0 + tile_px).min(dw);
            *slot = score_tile(&ds_luma, &ds_chroma, dw, dh, x0, y0, x1, y1, paper_mode);
        });

        suppress_border_vignette_gray_fill(&mut tiles, gw, gh);
        let mut raw: Vec<f32> = tiles
            .iter()
            .map(|t| {
                let mut s = t.primary.max(t.gray_fill);
                if t.midtone_boost && s > 0.0 {
                    s = s.max(0.95);
                }
                s
            })
            .collect();

        filter_components_2d(&mut raw, gw, gh);
        let dilated = dilate_neighbors(&raw, &tiles, gw, gh, DILATION_NEIGHBOR_SCALE);
        let mut smooth = box_blur_separable(&dilated, gw, gh, FEATHER_RADIUS, 2);
        for v in &mut smooth {
            if *v < ZERO_EPS {
                *v = 0.0;
            }
        }
        FigureProtectionMap::from_grid(gw, gh, smooth)
    }
}

/// Single-pass box-average downscale using one L1-resident row-strip
/// accumulator per output row band.
///
/// Source rows are partitioned by their `dy = (y * dh) / h` mapping, so each
/// output row band accumulates exactly the pixels the serial reference fed it
/// in the same order; band bounds use `div_ceil` to match that mapping. Bands
/// write disjoint `ds_*` rows in parallel, reset their per-band histogram, and
/// merge integer histograms afterward, keeping the result bit-identical.
fn downscale_row_strip(
    rgb: &[u8],
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
) -> (Vec<u8>, Vec<u8>, i32) {
    let x_map: Vec<usize> = (0..w).map(|x| (x * dw) / w).collect();
    let mut ds_luma = vec![255u8; dw * dh];
    let mut ds_chroma = vec![0u8; dw * dh];
    // Degenerate sizes keep the legacy result: an empty histogram yields
    // `paper_mode = 254` and untouched (white/achromatic) output rows.
    if dw == 0 || dh == 0 {
        return (ds_luma, ds_chroma, 254);
    }

    let hists: Vec<[u32; 256]> = ds_luma
        .par_chunks_mut(dw)
        .zip(ds_chroma.par_chunks_mut(dw))
        .enumerate()
        .map_init(
            || {
                (
                    vec![0u32; dw],
                    vec![0u32; dw],
                    vec![0u32; dw],
                    vec![0u16; dw],
                    [0u32; 256],
                )
            },
            |(r_row, g_row, b_row, c_row, hist), (dy, (luma_band, chroma_band))| {
                // `map_init` state is reused by a worker thread across bands, so
                // the local histogram must be reset or every band after the
                // first one on that thread would double-count earlier bands.
                hist.fill(0);
                // Ceil bounds make band `dy` hold exactly the rows the serial
                // reference maps to `dy = (y * dh) / h`; floor bounds would
                // shift rows into the next band whenever `h % dh != 0`.
                let y0 = (dy * h).div_ceil(dh);
                let y1 = ((dy + 1) * h).div_ceil(dh);
                if y0 < y1 {
                    for y in y0..y1 {
                        let row_src = &rgb[y * w * 3..(y + 1) * w * 3];
                        for (px, &dx) in row_src.as_chunks::<3>().0.iter().zip(x_map.iter()) {
                            r_row[dx] += u32::from(px[0]);
                            g_row[dx] += u32::from(px[1]);
                            b_row[dx] += u32::from(px[2]);
                            c_row[dx] += 1;
                        }
                    }
                    for dx in 0..dw {
                        let c = u32::from(c_row[dx]).max(1);
                        let r = (r_row[dx] / c) as u8;
                        let g = (g_row[dx] / c) as u8;
                        let b = (b_row[dx] / c) as u8;
                        let y = ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128)
                            >> 8) as u8;
                        luma_band[dx] = y;
                        chroma_band[dx] = r.max(g).max(b) - r.min(g).min(b);
                        hist[usize::from(y)] += 1;
                        r_row[dx] = 0;
                        g_row[dx] = 0;
                        b_row[dx] = 0;
                        c_row[dx] = 0;
                    }
                }
                *hist
            },
        )
        .collect();

    let mut hist = [0u32; 256];
    for local in &hists {
        for (total, &count) in hist.iter_mut().zip(local.iter()) {
            *total += count;
        }
    }

    let mut paper_mode = 254i32;
    let mut best_cnt = 0u32;
    for (lum, &cnt) in hist.iter().enumerate().skip(180) {
        if cnt > best_cnt {
            best_cnt = cnt;
            paper_mode = lum as i32;
        }
    }
    (ds_luma, ds_chroma, paper_mode)
}

#[derive(Clone, Copy, Default)]
struct TileScore {
    primary: f32,
    gray_fill: f32,
    midtone_boost: bool,
    mean_luma: f32,
    step_px_cnt: u16,
    has_chroma: bool,
}

#[allow(clippy::too_many_arguments)]
fn score_tile(
    ds_luma: &[u8],
    ds_chroma: &[u8],
    dw: usize,
    dh: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    paper_mode: i32,
) -> TileScore {
    let mut total = 0usize;
    let mut solid_chroma_cnt = 0usize;
    let mut flat_gray_cnt = 0usize;
    let mut dark_solid_cnt = 0usize;
    let mut midtone_flat_cnt = 0usize;
    let mut midtone_cnt = 0usize;
    let mut strong_edge_cnt = 0usize;
    let mut bimodal_cnt = 0usize;
    let mut luma_sum = 0u32;
    let mut step_px_cnt = 0u16;
    let mut has_chroma = false;
    let mut hist = [0u32; 16];

    for y in y0..y1 {
        let row = y * dw;
        let ym = y.saturating_sub(1) * dw;
        let yp = (y + 1).min(dh - 1) * dw;
        for x in x0..x1 {
            let i = row + x;
            let lum = ds_luma[i];
            let chr = ds_chroma[i];
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(dw - 1);
            let dx = u16::from(ds_luma[row + xp].abs_diff(ds_luma[row + xm]));
            let dy = u16::from(ds_luma[yp + x].abs_diff(ds_luma[ym + x]));
            let grad = (dx + dy) >> 1;

            total += 1;
            luma_sum += u32::from(lum);
            if grad >= STEP_EDGE_GRAD {
                step_px_cnt = step_px_cnt.saturating_add(1);
            }
            if chr >= CHROMA_PIXEL_MIN {
                has_chroma = true;
            }
            hist[usize::from(lum >> 4)] += 1;

            if (chr >= CHROMA_PIXEL_MIN && lum < CHROMA_PIXEL_LUMA_MAX)
                || chr >= CHROMA_PIXEL_BRIGHT_MIN
            {
                let mut nb = 0u8;
                for ny in [ym, row, yp] {
                    for nx in [xm, x, xp] {
                        if ny == row && nx == x {
                            continue;
                        }
                        if ds_chroma[ny + nx] >= CHROMA_NEIGHBOR_MIN {
                            nb += 1;
                        }
                    }
                }
                if nb >= CHROMA_NEIGHBOR_COUNT {
                    solid_chroma_cnt += 1;
                }
            }

            let drop = paper_mode - i32::from(lum);
            if (GRAY_DROP_MIN..=GRAY_DROP_MAX).contains(&drop)
                && chr < GRAY_CHROMA_MAX
                && grad <= FLAT_GRAY_GRAD_MAX
            {
                flat_gray_cnt += 1;
            }
            if lum < DARK_SOLID_HIGH && grad <= DARK_SOLID_GRAD_MAX {
                dark_solid_cnt += 1;
            }
            if (MIDTONE_LOW..=MIDTONE_HIGH).contains(&lum) {
                midtone_cnt += 1;
                if grad <= MIDTONE_FLAT_GRAD_MAX {
                    midtone_flat_cnt += 1;
                }
            }
            if !(90..230).contains(&lum) {
                bimodal_cnt += 1;
            }
            if grad >= STRONG_EDGE_GRAD {
                strong_edge_cnt += 1;
            }
        }
    }
    if total == 0 {
        return TileScore::default();
    }

    let tf = total as f64;
    let chroma_frac = solid_chroma_cnt as f64 / tf;
    let flat_gray_frac = flat_gray_cnt as f64 / tf;
    let dark_solid_frac = dark_solid_cnt as f64 / tf;
    let midtone_frac = midtone_cnt as f64 / tf;
    let midtone_flat_frac = midtone_flat_cnt as f64 / tf;
    let edge_frac = strong_edge_cnt as f64 / tf;
    let non_bimodal_frac = 1.0 - (bimodal_cnt as f64 / tf);

    let mut entropy = 0.0f64;
    for &c in &hist {
        if c > 0 {
            let p = f64::from(c) / tf;
            entropy -= p * p.log2();
        }
    }

    let chroma_score = if chroma_frac >= CHROMA_TILE_FRAC {
        ((chroma_frac - CHROMA_TILE_FRAC * 0.5) / CHROMA_TILE_FRAC).clamp(0.35, 1.0)
    } else {
        0.0
    };
    let photo_fire = (dark_solid_frac >= DARK_SOLID_TILE_FRAC && edge_frac < DARK_SOLID_EDGE_MAX)
        || (midtone_flat_frac >= MIDTONE_FLAT_FRAC
            && entropy >= ENTROPY_MIN
            && non_bimodal_frac >= NON_BIMODAL_MID_MIN);
    let photo_score = if photo_fire {
        let s1 = ((dark_solid_frac - 0.10) / 0.25).clamp(0.35, 1.0);
        let s2 = ((midtone_flat_frac - 0.12) / 0.28).clamp(0.35, 1.0);
        s1.max(s2)
    } else {
        0.0
    };
    let gray_fill_score =
        if flat_gray_frac >= LIGHT_GRAY_TILE_FRAC && edge_frac <= LIGHT_GRAY_EDGE_MAX {
            ((flat_gray_frac - 0.15) / 0.35).clamp(0.35, 1.0)
        } else {
            0.0
        };

    TileScore {
        primary: chroma_score.max(photo_score) as f32,
        gray_fill: gray_fill_score as f32,
        midtone_boost: midtone_frac >= 0.45 && edge_frac < 0.25,
        mean_luma: luma_sum as f32 / tf as f32,
        step_px_cnt,
        has_chroma,
    }
}

/// Suppress smooth border-touching radial vignetting triggered solely by `gray_fill`.
/// Crisp bounded shaded diagrams touching a page margin remain protected.
fn suppress_border_vignette_gray_fill(tiles: &mut [TileScore], gw: usize, gh: usize) {
    let active: Vec<bool> = tiles
        .iter()
        .map(|t| t.gray_fill >= CANDIDATE_THRESHOLD && t.primary < CANDIDATE_THRESHOLD)
        .collect();
    let mut comp_id = vec![0usize; gw * gh];
    let mut next_id = 1usize;

    for_each_component_8(
        gw,
        gh,
        |idx| active[idx],
        |bounds, comp| {
            let cur_id = next_id;
            next_id += 1;
            for &idx in comp {
                comp_id[idx] = cur_id;
            }
            if bounds.min_x > 0
                && bounds.max_x + 1 < gw
                && bounds.min_y > 0
                && bounds.max_y + 1 < gh
            {
                return;
            }
            let mut brighter_edges = 0usize;
            let mut crisp_edges = 0usize;
            for &idx in comp {
                let x = idx % gw;
                let y = idx / gw;
                let cur_lum = tiles[idx].mean_luma;
                let cur_step = tiles[idx].step_px_cnt;
                for (dx, dy) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || (nx as usize) >= gw || (ny as usize) >= gh {
                        continue;
                    }
                    let n = ny as usize * gw + nx as usize;
                    if comp_id[n] == cur_id || tiles[n].primary >= CANDIDATE_THRESHOLD {
                        continue;
                    }
                    let nb_lum = tiles[n].mean_luma;
                    if nb_lum > cur_lum {
                        brighter_edges += 1;
                        if cur_step.saturating_add(tiles[n].step_px_cnt)
                            >= VIGNETTE_BOUNDARY_STEP_PX
                            || (nb_lum - cur_lum) >= VIGNETTE_BOUNDARY_LUMA_JUMP
                        {
                            crisp_edges += 1;
                        }
                    }
                }
            }
            if brighter_edges > 0 && crisp_edges * 2 < brighter_edges {
                for &idx in comp {
                    tiles[idx].gray_fill = 0.0;
                }
            }
        },
    );
}

/// Retain only 8-connected components meeting both minimum tile count and 2D extent.
fn filter_components_2d(raw: &mut [f32], gw: usize, gh: usize) {
    let cand: Vec<bool> = raw.iter().map(|&v| v >= CANDIDATE_THRESHOLD).collect();
    let mut keep = vec![false; gw * gh];

    for_each_component_8(
        gw,
        gh,
        |idx| cand[idx],
        |bounds, comp| {
            if comp.len() >= MIN_COMPONENT_TILES
                && bounds.width() >= MIN_COMPONENT_EXTENT
                && bounds.height() >= MIN_COMPONENT_EXTENT
            {
                for &idx in comp {
                    keep[idx] = true;
                }
            }
        },
    );

    for (slot, &ok) in raw.iter_mut().zip(keep.iter()) {
        *slot = if ok { (*slot * 1.25).min(1.0) } else { 0.0 };
    }
}

fn dilate_neighbors(
    src: &[f32],
    tiles: &[TileScore],
    gw: usize,
    gh: usize,
    scale: f32,
) -> Vec<f32> {
    let mut out = src.to_vec();
    for y in 0..gh {
        for x in 0..gw {
            let idx = y * gw + x;
            if src[idx] == 0.0 && tiles[idx].step_px_cnt == 0 && !tiles[idx].has_chroma {
                continue;
            }
            let mut mx = src[idx];
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    let nx = (x as isize + dx).clamp(0, gw as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, gh as isize - 1) as usize;
                    mx = mx.max(src[ny * gw + nx] * scale);
                }
            }
            out[idx] = mx;
        }
    }
    out
}

fn box_blur_separable(src: &[f32], gw: usize, gh: usize, radius: usize, passes: usize) -> Vec<f32> {
    let mut buf = src.to_vec();
    if radius == 0 || passes == 0 {
        return buf;
    }
    let mut tmp = vec![0.0f32; gw * gh];
    for _ in 0..passes {
        for y in 0..gh {
            let row = y * gw;
            for x in 0..gw {
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(gw - 1);
                let mut s = 0.0f32;
                for xx in x0..=x1 {
                    s += buf[row + xx];
                }
                tmp[row + x] = s / (x1 - x0 + 1) as f32;
            }
        }
        for y in 0..gh {
            let y0 = y.saturating_sub(radius);
            let y1 = (y + radius).min(gh - 1);
            let denom = (y1 - y0 + 1) as f32;
            for x in 0..gw {
                let mut s = 0.0f32;
                for yy in y0..=y1 {
                    s += tmp[yy * gw + x];
                }
                buf[y * gw + x] = (s / denom).clamp(0.0, 1.0);
            }
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_rgb(w: usize, h: usize, color: [u8; 3]) -> Vec<u8> {
        color.into_iter().cycle().take(w * h * 3).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_rect(
        rgb: &mut [u8],
        w: usize,
        h: usize,
        x0: usize,
        y0: usize,
        x1: usize,
        y1: usize,
        c: [u8; 3],
    ) {
        for y in y0.min(h)..y1.min(h) {
            for x in x0.min(w)..x1.min(w) {
                let i = (y * w + x) * 3;
                rgb[i..i + 3].copy_from_slice(&c);
            }
        }
    }

    fn mean_in_rect(
        map: &FigureProtectionMap,
        iw: usize,
        ih: usize,
        x0: usize,
        y0: usize,
        x1: usize,
        y1: usize,
    ) -> f64 {
        let (gw, gh) = map.grid_size();
        if gw == 0 || gh == 0 {
            return 0.0;
        }
        let gx0 = (x0 * gw / iw.max(1)).min(gw - 1);
        let gx1 = (x1 * gw).div_ceil(iw.max(1)).min(gw);
        let gy0 = (y0 * gh / ih.max(1)).min(gh - 1);
        let gy1 = (y1 * gh).div_ceil(ih.max(1)).min(gh);
        let mut sum = 0.0f64;
        let mut cnt = 0usize;
        for gy in gy0..gy1 {
            for gx in gx0..gx1 {
                sum += f64::from(map.values()[gy * gw + gx]);
                cnt += 1;
            }
        }
        if cnt == 0 { 0.0 } else { sum / cnt as f64 }
    }

    #[test]
    fn empty_and_truncated_buffers_return_empty_map() {
        let est = SignalFigureProtectionEstimator;
        assert!(est.estimate(&[], 0, 0, 150.0).is_empty());
        assert!(est.estimate(&[255; 10], 100, 100, 150.0).is_empty());
        assert_eq!(
            FigureProtectionMap::empty().sample_bilinear(0, 0, 10, 10),
            0.0
        );
    }

    #[test]
    fn bilinear_sampling_clamps_to_grid_boundaries() {
        let map = FigureProtectionMap::from_grid(2, 2, vec![0.0, 1.0, 0.0, 1.0]);
        assert!((map.protected_ratio() - 0.5).abs() < 1e-9);
        assert_eq!(map.sample_bilinear(0, 0, 100, 100), 0.0);
        assert_eq!(map.sample_bilinear(99, 99, 100, 100), 1.0);
        assert!((map.sample_bilinear(50, 50, 100, 100) - 0.5).abs() < 0.05);
    }

    #[test]
    fn sampling_table_falls_back_on_default_short_and_inconsistent_tables() {
        let map = FigureProtectionMap::from_grid(2, 2, vec![0.0, 1.0, 0.0, 1.0]);

        // Default table (width/height 0, empty axes) must not index out of bounds.
        let default_table = ProtectionSamplingTable::default();
        assert_eq!(map.sample_bilinear_with(&default_table, 0, 0), 0.0);
        assert_eq!(map.sample_bilinear_with(&default_table, 5, 7), 0.0);

        // Table built for a smaller page than the queried pixel.
        let small_table = map.sampling_table(4, 4);
        assert_eq!(map.sample_bilinear_with(&small_table, 4, 0), 0.0);
        assert_eq!(map.sample_bilinear_with(&small_table, 0, 4), 0.0);
        assert_eq!(map.sample_bilinear_with(&small_table, 99, 99), 0.0);
        // In-range lookup on the valid table still works.
        assert!(map.sample_bilinear_with(&small_table, 3, 3) > 0.0);

        // Declared dimensions larger than the stored axis vectors.
        let short_axes = ProtectionSamplingTable {
            width: 4,
            height: 4,
            x: small_table.x[..2].to_vec(),
            y: small_table.y[..2].to_vec(),
        };
        assert_eq!(map.sample_bilinear_with(&short_axes, 3, 3), 0.0);

        // Axis entry whose grid indices exceed the map grid.
        let bad_entry = ProtectionSamplingTable {
            width: 2,
            height: 2,
            x: vec![(0, 0, 0.0), (5, 5, 0.0)],
            y: vec![(0, 0, 0.0), (0, 0, 0.0)],
        };
        assert_eq!(map.sample_bilinear_with(&bad_entry, 1, 0), 0.0);

        // Map whose values buffer is shorter than grid_w * grid_h.
        let truncated_map = FigureProtectionMap {
            grid_w: 2,
            grid_h: 2,
            values: vec![0.5],
            protected_ratio: 0.0,
        };
        let valid_table = map.sampling_table(4, 4);
        assert_eq!(truncated_map.sample_bilinear_with(&valid_table, 3, 3), 0.0);
    }

    #[test]
    fn sampling_table_matches_legacy_bilinear_bit_for_bit() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        for (gw, gh) in [(1usize, 1usize), (2, 2), (5, 3), (17, 11)] {
            let values: Vec<f32> = (0..gw * gh)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((seed >> 40) % 1000) as f32 / 1000.0
                })
                .collect();
            let map = FigureProtectionMap::from_grid(gw, gh, values);
            for (width, height) in [(1usize, 1usize), (2, 3), (7, 5), (40, 33), (120, 80)] {
                let table = map.sampling_table(width, height);
                for y in 0..height {
                    for x in 0..width {
                        let legacy = map.sample_bilinear(x, y, width, height);
                        let fast = map.sample_bilinear_with(&table, x, y);
                        assert_eq!(
                            fast.to_bits(),
                            legacy.to_bits(),
                            "grid={gw}x{gh} width={width} height={height} x={x} y={y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn detects_color_mono_halftone_pale_gray_and_yellow_figures() {
        let est = SignalFigureProtectionEstimator;
        let (w, h) = (1200, 1600);

        // Dark color photo
        let mut color_photo = fill_rgb(w, h, [254, 254, 254]);
        for y in 740..1080 {
            for x in 280..920 {
                let fx = (x - 280) as f64 / 640.0;
                let fy = (y - 740) as f64 / 340.0;
                let r = (72.0 + 60.0 * fx + 25.0 * (fy * 6.0).sin()).clamp(40.0, 190.0) as u8;
                let g = (58.0 + 42.0 * fx + 18.0 * (fy * 8.0).cos()).clamp(30.0, 160.0) as u8;
                let b = (48.0 + 30.0 * fx + 12.0 * (fx * 10.0).sin()).clamp(25.0, 140.0) as u8;
                let i = (y * w + x) * 3;
                color_photo[i..i + 3].copy_from_slice(&[r, g, b]);
            }
        }
        let pm = est.estimate(&color_photo, w, h, 150.0);
        assert!(mean_in_rect(&pm, w, h, 300, 760, 900, 1060) >= 0.85);

        // Monochrome continuous photo
        let mut mono = fill_rgb(w, h, [254, 254, 254]);
        for y in 740..1080 {
            for x in 280..920 {
                let fx = (x - 280) as f64 / 640.0;
                let fy = (y - 740) as f64 / 340.0;
                let v = (65.0 + 135.0 * fx * (0.4 + 0.6 * fy) + 18.0 * (fx * 12.0).sin())
                    .clamp(40.0, 220.0) as u8;
                let i = (y * w + x) * 3;
                mono[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let pm = est.estimate(&mono, w, h, 150.0);
        assert!(mean_in_rect(&pm, w, h, 300, 760, 900, 1060) >= 0.85);

        // 300 DPI halftone photo
        let (w3, h3) = (1200, 1600);
        let mut ht = fill_rgb(w3, h3, [254, 254, 254]);
        for y in 600..1100 {
            for x in 280..920 {
                let fx = (x - 280) as f64 / 640.0;
                let fy = (y - 600) as f64 / 500.0;
                let tone = 0.25 + 0.50 * fx * (0.5 + 0.5 * fy);
                let dist =
                    (((x % 4) as f64 - 1.5).powi(2) + ((y % 4) as f64 - 1.5).powi(2)).sqrt() / 2.2;
                let v = if dist < tone { 20u8 } else { 250u8 };
                let i = (y * w3 + x) * 3;
                ht[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let pm = est.estimate(&ht, w3, h3, 300.0);
        assert!(mean_in_rect(&pm, w3, h3, 320, 640, 880, 1060) >= 0.70);

        // Pale gray shaded diagrams (202 & 238) + yellow high-luma color band
        let mut fig = fill_rgb(w, h, [254, 254, 254]);
        draw_rect(&mut fig, w, h, 250, 400, 550, 700, [202, 202, 202]);
        draw_rect(&mut fig, w, h, 650, 400, 950, 700, [238, 238, 238]);
        draw_rect(&mut fig, w, h, 200, 900, 1000, 960, [245, 220, 40]);
        let pm = est.estimate(&fig, w, h, 150.0);
        assert!(mean_in_rect(&pm, w, h, 270, 420, 530, 680) >= 0.85);
        assert!(mean_in_rect(&pm, w, h, 670, 420, 930, 680) >= 0.85);
        assert!(mean_in_rect(&pm, w, h, 220, 910, 980, 950) >= 0.80);
    }

    #[test]
    fn rejects_bar_scans_thin_lineart_red_text_and_offwhite_paper() {
        let est = SignalFigureProtectionEstimator;

        // Horizontal 4px bar scan (clean_ink regression anchor)
        let (bw, bh) = (240, 320);
        let mut bars = fill_rgb(bw, bh, [245, 245, 245]);
        for y in (0..bh).filter(|y| y % 24 < 4) {
            for x in 0..bw {
                let i = (y * bw + x) * 3;
                bars[i..i + 3].copy_from_slice(&[140, 140, 140]);
            }
        }
        assert!(est.estimate(&bars, bw, bh, 72.0).is_empty());

        // Thin B&W optical line-art
        let (w, h) = (1200, 1600);
        let mut optical = fill_rgb(w, h, [254, 254, 254]);
        for t in 0..300 {
            draw_rect(
                &mut optical,
                w,
                h,
                400 + t / 2,
                1000 - t,
                402 + t / 2,
                1002 - t,
                [110, 110, 110],
            );
            draw_rect(
                &mut optical,
                w,
                h,
                550 + t / 2,
                700 + t,
                552 + t / 2,
                702 + t,
                [110, 110, 110],
            );
        }
        draw_rect(&mut optical, w, h, 400, 1000, 700, 1002, [110, 110, 110]);
        for x in (180..1020).step_by(12) {
            draw_rect(&mut optical, w, h, x, 850, x + 6, 852, [120, 120, 120]);
        }
        assert!(est.estimate(&optical, w, h, 150.0).is_empty());

        // Thin 1px red text
        let mut red_text = fill_rgb(w, h, [254, 254, 254]);
        let mut yy = 700;
        while yy + 16 < 900 {
            let mut xx = 100;
            while xx + 14 < 1100 {
                draw_rect(&mut red_text, w, h, xx, yy, xx + 14, yy + 1, [205, 30, 30]);
                draw_rect(
                    &mut red_text,
                    w,
                    h,
                    xx,
                    yy + 7,
                    xx + 14,
                    yy + 8,
                    [205, 30, 30],
                );
                draw_rect(
                    &mut red_text,
                    w,
                    h,
                    xx + 6,
                    yy,
                    xx + 7,
                    yy + 16,
                    [205, 30, 30],
                );
                xx += 20;
            }
            yy += 48;
        }
        assert!(est.estimate(&red_text, w, h, 150.0).is_empty());

        // Warm off-white paper background
        let warm = fill_rgb(w, h, [240, 237, 232]);
        assert!(est.estimate(&warm, w, h, 150.0).is_empty());
    }

    #[test]
    fn rejects_smooth_radial_vignette_while_keeping_border_touching_gray_diagram() {
        let est = SignalFigureProtectionEstimator;
        let (vw, vh) = (333usize, 444usize);
        let mut vig = vec![0u8; vw * vh * 3];
        for y in 0..vh {
            for x in 0..vw {
                let fx = x as f64 / (vw - 1) as f64 - 0.5;
                let fy = y as f64 / (vh - 1) as f64 - 0.5;
                let r = ((fx * fx + fy * fy).sqrt() / std::f64::consts::FRAC_1_SQRT_2).min(1.0);
                let v = (235.0 - 75.0 * r).round() as u8;
                let i = (y * vw + x) * 3;
                vig[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        assert!(est.estimate(&vig, vw, vh, 100.0).is_empty());

        let (w, h) = (1200usize, 1600usize);
        let mut border_fig = fill_rgb(w, h, [254, 254, 254]);
        draw_rect(&mut border_fig, w, h, 0, 0, 300, 300, [202, 202, 202]);
        let pm = est.estimate(&border_fig, w, h, 150.0);
        assert!(mean_in_rect(&pm, w, h, 20, 20, 280, 280) >= 0.85);
    }

    #[test]
    fn downscale_scales_with_target_dpi_for_consistent_grid_size() {
        let est = SignalFigureProtectionEstimator;
        let p150 = fill_rgb(1240, 1754, [254, 254, 254]);
        let p300 = fill_rgb(2480, 3508, [254, 254, 254]);
        let m150 = est.estimate(&p150, 1240, 1754, 150.0);
        let m300 = est.estimate(&p300, 2480, 3508, 300.0);
        assert_eq!(m150.grid_size(), m300.grid_size());
    }

    /// Serial reference for [`downscale_row_strip`] (v0.11.0 semantics): rows
    /// are assigned to `dy = (y * dh) / h`, each band flushes its accumulators
    /// into the shared histogram in order, and empty bands stay untouched.
    fn downscale_row_strip_reference(
        rgb: &[u8],
        w: usize,
        h: usize,
        dw: usize,
        dh: usize,
    ) -> (Vec<u8>, Vec<u8>, i32) {
        let x_map: Vec<usize> = (0..w).map(|x| (x * dw) / w).collect();
        let mut r_row = vec![0u32; dw];
        let mut g_row = vec![0u32; dw];
        let mut b_row = vec![0u32; dw];
        let mut c_row = vec![0u16; dw];
        let mut ds_luma = vec![255u8; dw * dh];
        let mut ds_chroma = vec![0u8; dw * dh];
        let mut hist = [0u32; 256];
        if dw == 0 || dh == 0 {
            return (ds_luma, ds_chroma, 254);
        }
        let flush = |dy: usize,
                     r_row: &mut [u32],
                     g_row: &mut [u32],
                     b_row: &mut [u32],
                     c_row: &mut [u16],
                     ds_luma: &mut [u8],
                     ds_chroma: &mut [u8],
                     hist: &mut [u32; 256]| {
            let base = dy * dw;
            for dx in 0..dw {
                let c = u32::from(c_row[dx]).max(1);
                let r = (r_row[dx] / c) as u8;
                let g = (g_row[dx] / c) as u8;
                let b = (b_row[dx] / c) as u8;
                let y =
                    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8;
                ds_luma[base + dx] = y;
                ds_chroma[base + dx] = r.max(g).max(b) - r.min(g).min(b);
                hist[usize::from(y)] += 1;
                r_row[dx] = 0;
                g_row[dx] = 0;
                b_row[dx] = 0;
                c_row[dx] = 0;
            }
        };
        let mut cur_dy = 0usize;
        for y in 0..h {
            let dy = (y * dh) / h;
            if dy != cur_dy {
                flush(
                    cur_dy,
                    &mut r_row,
                    &mut g_row,
                    &mut b_row,
                    &mut c_row,
                    &mut ds_luma,
                    &mut ds_chroma,
                    &mut hist,
                );
                cur_dy = dy;
            }
            let row_src = &rgb[y * w * 3..(y + 1) * w * 3];
            for (px, &dx) in row_src.as_chunks::<3>().0.iter().zip(x_map.iter()) {
                r_row[dx] += u32::from(px[0]);
                g_row[dx] += u32::from(px[1]);
                b_row[dx] += u32::from(px[2]);
                c_row[dx] += 1;
            }
        }
        flush(
            cur_dy,
            &mut r_row,
            &mut g_row,
            &mut b_row,
            &mut c_row,
            &mut ds_luma,
            &mut ds_chroma,
            &mut hist,
        );
        let mut paper_mode = 254i32;
        let mut best_cnt = 0u32;
        for (lum, &cnt) in hist.iter().enumerate().skip(180) {
            if cnt > best_cnt {
                best_cnt = cnt;
                paper_mode = lum as i32;
            }
        }
        (ds_luma, ds_chroma, paper_mode)
    }

    /// The parallel band implementation must stay bit-identical to the serial
    /// reference. Sizes are chosen so that `h % dh != 0` (ceil band bounds),
    /// `h < dh` (empty bands), and band counts far above the worker count
    /// (thread-reused `map_init` state) are all exercised.
    #[test]
    fn downscale_row_strip_matches_serial_reference_bit_for_bit() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next_byte = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u8
        };
        for (w, h, dw, dh) in [
            (1usize, 1usize, 1usize, 1usize),
            (64, 64, 16, 16),
            (37, 53, 11, 9),
            (97, 61, 23, 17),
            (333, 444, 167, 222),
            (10, 3, 7, 16),
        ] {
            let rgb: Vec<u8> = (0..w * h * 3).map(|_| next_byte()).collect();
            let (got_luma, got_chroma, got_mode) = downscale_row_strip(&rgb, w, h, dw, dh);
            let (want_luma, want_chroma, want_mode) =
                downscale_row_strip_reference(&rgb, w, h, dw, dh);
            assert_eq!(got_luma, want_luma, "luma {w}x{h}->{dw}x{dh}");
            assert_eq!(got_chroma, want_chroma, "chroma {w}x{h}->{dw}x{dh}");
            assert_eq!(got_mode, want_mode, "paper_mode {w}x{h}->{dw}x{dh}");
        }
    }
}
