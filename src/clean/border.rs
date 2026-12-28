//! Outer black-border / spine-streak removal and answer-sheet-safe content box detection.

use std::collections::VecDeque;

use super::NormalizedRect;
use super::deskew::{INNER_STATS_MARGIN_FRAC, adaptive_dark_threshold, inner_margin_region};
use super::geometry_plan::FULL_CONTENT_BOX;

const MIN_DIM_PX: usize = 32;
const OUTER_BAND_FRAC: f64 = 0.12;
const OUTER_BAND_DARK_DENSITY: f64 = 0.60;
const INNER_PROTECT_MIN_FRAC: f64 = 0.15;
const INNER_PROTECT_MAX_FRAC: f64 = 0.85;
const PROTECT_FRAME_MIN_INNER_FRAC: f64 = 0.35;
const PROTECT_FRAME_MAX_FILL: f64 = 0.25;
const GUTTER_BAND_FRAC: f64 = 0.05;
const MIN_CONTENT_AREA_FRAC: f64 = 0.10;
const SAFETY_PADDING_MM: f64 = 2.5;

/// Detect normalized `[0, 1]` content bounding box in upright top-left display space,
/// stripping outer black borders and narrow spine streaks while protecting answer-sheet grids.
pub fn detect_content_box(
    gray: &[f64],
    width: usize,
    height: usize,
    effective_dpi: f64,
) -> NormalizedRect {
    let full = FULL_CONTENT_BOX;
    if width < MIN_DIM_PX || height < MIN_DIM_PX || gray.len() < width * height {
        return full;
    }

    let Some((ix0, ix1, iy0, iy1)) = inner_margin_region(width, height, INNER_STATS_MARGIN_FRAC)
    else {
        return full;
    };

    let thresh = adaptive_dark_threshold(gray, width, ix0, ix1, iy0, iy1);

    let mut is_dark = vec![false; width * height];
    for (idx, &v) in gray[..width * height].iter().enumerate() {
        is_dark[idx] = v < thresh;
    }

    let (strip_l, strip_r, strip_t, strip_b) =
        detect_outer_high_density_bands(&is_dark, width, height);

    let inner_x0 = ((width as f64) * INNER_PROTECT_MIN_FRAC).round() as usize;
    let inner_x1 = ((width as f64) * INNER_PROTECT_MAX_FRAC).round() as usize;
    let inner_y0 = ((height as f64) * INNER_PROTECT_MIN_FRAC).round() as usize;
    let inner_y1 = ((height as f64) * INNER_PROTECT_MAX_FRAC).round() as usize;

    let gutter_l_end = ((width as f64) * GUTTER_BAND_FRAC).round() as usize;
    let gutter_r_start = width.saturating_sub(gutter_l_end);
    let min_gutter_streak_h = ((height as f64) * 0.08).round() as usize;

    let outer_dust_x = ((width as f64) * 0.04).round() as usize;
    let outer_dust_y = ((height as f64) * 0.04).round() as usize;
    let min_body_dust = if effective_dpi < 120.0 { 4 } else { 8 };
    let min_outer_dust = if effective_dpi < 120.0 { 8 } else { 16 };

    let mut visited = vec![false; width * height];
    let mut queue = VecDeque::new();
    let mut kept_bbox: Option<(usize, usize, usize, usize)> = None;

    for sy in 0..height {
        for sx in 0..width {
            let start = sy * width + sx;
            if !is_dark[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            queue.push_back((sx, sy));

            let mut area = 0usize;
            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut inner_cnt = 0usize;

            while let Some((x, y)) = queue.pop_front() {
                area += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                if (inner_x0..inner_x1).contains(&x) && (inner_y0..inner_y1).contains(&y) {
                    inner_cnt += 1;
                }

                if x > 0 {
                    let n = y * width + (x - 1);
                    if is_dark[n] && !visited[n] {
                        visited[n] = true;
                        queue.push_back((x - 1, y));
                    }
                }
                if x + 1 < width {
                    let n = y * width + (x + 1);
                    if is_dark[n] && !visited[n] {
                        visited[n] = true;
                        queue.push_back((x + 1, y));
                    }
                }
                if y > 0 {
                    let n = (y - 1) * width + x;
                    if is_dark[n] && !visited[n] {
                        visited[n] = true;
                        queue.push_back((x, y - 1));
                    }
                }
                if y + 1 < height {
                    let n = (y + 1) * width + x;
                    if is_dark[n] && !visited[n] {
                        visited[n] = true;
                        queue.push_back((x, y + 1));
                    }
                }
            }

            let bw = max_x - min_x + 1;
            let bh = max_y - min_y + 1;
            let fill = (area as f64) / ((bw * bh) as f64);
            let inner_frac = (inner_cnt as f64) / (area as f64);
            let touches_border =
                min_x == 0 || min_y == 0 || max_x + 1 == width || max_y + 1 == height;

            // Calibrated answer-sheet outer frame protection (distinguishes wide grids
            // spanning into the interior from U/L-shaped black edge borders).
            let is_protected_frame =
                inner_frac > PROTECT_FRAME_MIN_INNER_FRAC && fill < PROTECT_FRAME_MAX_FILL;

            if touches_border && !is_protected_frame {
                continue;
            }

            let inside_stripped_band =
                max_x < strip_l || min_x >= strip_r || max_y < strip_t || min_y >= strip_b;
            if !is_protected_frame && inside_stripped_band {
                continue;
            }

            // Exclude narrow vertical spine streaks inside outer 5% horizontal bands.
            let in_gutter_band = max_x < gutter_l_end || min_x >= gutter_r_start;
            if in_gutter_band && bh >= min_gutter_streak_h && bh > 6 * bw {
                continue;
            }

            // Exclude isolated speck dust (stricter inside outer 4% band).
            let in_outer_4pct = max_x < outer_dust_x
                || min_x >= width.saturating_sub(outer_dust_x)
                || max_y < outer_dust_y
                || min_y >= height.saturating_sub(outer_dust_y);
            if area <= min_body_dust || (in_outer_4pct && area <= min_outer_dust) {
                continue;
            }

            kept_bbox = Some(match kept_bbox {
                None => (min_x, min_y, max_x + 1, max_y + 1),
                Some((bx0, by0, bx1, by1)) => (
                    bx0.min(min_x),
                    by0.min(min_y),
                    bx1.max(max_x + 1),
                    by1.max(max_y + 1),
                ),
            });
        }
    }

    let Some((bx0, by0, bx1, by1)) = kept_bbox else {
        return full;
    };
    let box_area = (bx1.saturating_sub(bx0)) * (by1.saturating_sub(by0));
    if (box_area as f64) < ((width * height) as f64) * MIN_CONTENT_AREA_FRAC {
        return full;
    }

    let pad_px = (SAFETY_PADDING_MM / 25.4) * effective_dpi.clamp(72.0, 300.0);
    let x0 = ((bx0 as f64 - pad_px).max(0.0)) / (width as f64);
    let y0 = ((by0 as f64 - pad_px).max(0.0)) / (height as f64);
    let x1 = ((bx1 as f64 + pad_px).min(width as f64)) / (width as f64);
    let y1 = ((by1 as f64 + pad_px).min(height as f64)) / (height as f64);

    if x1 <= x0 || y1 <= y0 {
        full
    } else {
        NormalizedRect { x0, y0, x1, y1 }
    }
}

fn detect_outer_high_density_bands(
    is_dark: &[bool],
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    let band_x = ((width as f64) * OUTER_BAND_FRAC).round() as usize;
    let band_y = ((height as f64) * OUTER_BAND_FRAC).round() as usize;

    let mut strip_l = 0usize;
    for x in 0..band_x {
        let dark = (0..height).filter(|&y| is_dark[y * width + x]).count();
        if (dark as f64) / (height as f64) > OUTER_BAND_DARK_DENSITY {
            strip_l = x + 1;
        } else {
            break;
        }
    }

    let mut strip_r = width;
    for dx in 0..band_x {
        let x = width - 1 - dx;
        let dark = (0..height).filter(|&y| is_dark[y * width + x]).count();
        if (dark as f64) / (height as f64) > OUTER_BAND_DARK_DENSITY {
            strip_r = x;
        } else {
            break;
        }
    }

    let mut strip_t = 0usize;
    for y in 0..band_y {
        let dark = is_dark[y * width..(y + 1) * width]
            .iter()
            .filter(|&&d| d)
            .count();
        if (dark as f64) / (width as f64) > OUTER_BAND_DARK_DENSITY {
            strip_t = y + 1;
        } else {
            break;
        }
    }

    let mut strip_b = height;
    for dy in 0..band_y {
        let y = height - 1 - dy;
        let dark = is_dark[y * width..(y + 1) * width]
            .iter()
            .filter(|&&d| d)
            .count();
        if (dark as f64) / (width as f64) > OUTER_BAND_DARK_DENSITY {
            strip_b = y;
        } else {
            break;
        }
    }

    (strip_l, strip_r, strip_t, strip_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_connected_u_border_and_gutter_streak_while_keeping_body_with_padding() {
        let w = 600;
        let h = 850;
        let mut img = vec![255.0; w * h];

        // Connected 8px U-shaped black scanner border on top, right, and bottom edges.
        for y in 0..8 {
            for x in 0..w {
                img[y * w + x] = 0.0;
                img[(h - 1 - y) * w + x] = 0.0;
            }
        }
        for y in 0..h {
            for x in (w - 8)..w {
                img[y * w + x] = 0.0;
            }
        }

        // Detached vertical gutter streak inside left 5% band (x=14..16, y=120..500).
        for y in 120..500 {
            for x in 14..16 {
                img[y * w + x] = 15.0;
            }
        }

        // Isolated speck dust inside outer 4% band (3x3 = 9px <= 16).
        for y in 20..23 {
            for x in 12..15 {
                img[y * w + x] = 10.0;
            }
        }

        // Real body content inside [100..500, 120..730].
        for row in 0..20 {
            let y0 = 120 + row * 30;
            for y in y0..(y0 + 10) {
                for x in 100..500 {
                    img[y * w + x] = 25.0;
                }
            }
        }

        let rect = detect_content_box(&img, w, h, 150.0);
        // Padding at 150 DPI is ~14.76px (~0.0246 of 600w, ~0.0174 of 850h).
        // Content spans x=[100..500] -> [0.14..0.86], excluded border at edges & left streak.
        assert!(
            rect.x0 > 0.10 && rect.x0 < 100.0 / (w as f64),
            "rect={rect:?}"
        );
        assert!(
            rect.x1 > 500.0 / (w as f64) && rect.x1 < 0.90,
            "rect={rect:?}"
        );
        assert!(
            rect.y0 > 0.10 && rect.y0 < 120.0 / (h as f64),
            "rect={rect:?}"
        );
        assert!(
            rect.y1 > 700.0 / (h as f64) && rect.y1 < 0.90,
            "rect={rect:?}"
        );
    }

    #[test]
    fn protects_answer_sheet_outer_grid_touching_border() {
        let w = 600;
        let h = 800;
        let mut img = vec![255.0; w * h];

        // Outer border right on edge x=0..w-1, y=0..h-1 connected to dense inner grid lines
        // spanning [15%..85%] -> touches_border=true, inner_frac > 0.35, fill < 0.25.
        for x in 0..w {
            img[x] = 30.0;
            img[(h - 1) * w + x] = 30.0;
        }
        for y in 0..h {
            img[y * w] = 30.0;
            img[y * w + (w - 1)] = 30.0;
        }
        for col in 1..6 {
            let x = col * (w / 6);
            for y in 0..h {
                img[y * w + x] = 30.0;
            }
        }
        for row in 1..8 {
            let y = row * (h / 8);
            for x in 0..w {
                img[y * w + x] = 30.0;
            }
        }

        let rect = detect_content_box(&img, w, h, 150.0);
        // The edge-touching answer grid must stay intact across full width & height.
        assert!(rect.x0 <= 0.01 && rect.x1 >= 0.99, "rect={rect:?}");
        assert!(rect.y0 <= 0.01 && rect.y1 >= 0.99, "rect={rect:?}");
    }

    #[test]
    fn falls_back_to_full_page_when_remaining_area_below_threshold() {
        let w = 500;
        let h = 700;
        let mut img = vec![255.0; w * h];
        // Tiny 20x20 mark in the middle (< 10% bounding area).
        for y in 300..320 {
            for x in 240..260 {
                img[y * w + x] = 10.0;
            }
        }
        let rect = detect_content_box(&img, w, h, 150.0);
        assert_eq!(rect, FULL_CONTENT_BOX);
        assert_eq!(
            rect,
            NormalizedRect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0
            }
        );
    }

    #[test]
    fn shared_full_box_and_threshold_helpers_match_legacy_values() {
        assert_eq!(
            FULL_CONTENT_BOX,
            NormalizedRect {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0
            }
        );
        assert_eq!(
            detect_content_box(&[0.0; 16], 16, 1, 150.0),
            FULL_CONTENT_BOX
        );
        let w = 600;
        let h = 850;
        let img: Vec<f64> = (0..w * h).map(|i| ((i * 29) % 256) as f64).collect();
        let (ix0, ix1, iy0, iy1) = inner_margin_region(w, h, INNER_STATS_MARGIN_FRAC).unwrap();
        assert_eq!(
            (ix0, ix1, iy0, iy1),
            (
                ((w as f64) * 0.05).round() as usize,
                (((w as f64) * 0.95).round() as usize).min(w),
                ((h as f64) * 0.05).round() as usize,
                (((h as f64) * 0.95).round() as usize).min(h),
            )
        );
        let (mean, stddev) = super::super::deskew::region_mean_stddev(&img, w, ix0, ix1, iy0, iy1);
        let legacy_thresh = (mean - 0.5 * stddev.max(12.0)).min(220.0);
        let shared_thresh = adaptive_dark_threshold(&img, w, ix0, ix1, iy0, iy1);
        assert_eq!(shared_thresh.to_bits(), legacy_thresh.to_bits());
    }
}
