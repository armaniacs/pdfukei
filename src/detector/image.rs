use super::{BLANK_PAGE_STDDEV_THRESHOLD, KeepReason, RegionBlankness, SplitDecision, SplitReason};

/// Convert premultiplied RGBA8 pixels into grayscale luminance `[0.0, 255.0]`,
/// compositing transparent areas over a white background.
pub fn rgba_premul_to_grayscale_on_white(rgba: &[u8]) -> Vec<f64> {
    let mut gray = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3] as f64;
        // Premultiplied over opaque white: out = c_premul + (255 - a)
        let inv_a = 255.0 - a;
        let r = (px[0] as f64 + inv_a).min(255.0);
        let g = (px[1] as f64 + inv_a).min(255.0);
        let b = (px[2] as f64 + inv_a).min(255.0);
        gray.push(0.299 * r + 0.587 * g + 0.114 * b);
    }
    gray
}

/// Classify a rendered grayscale page image into `SplitSpread` or `KeepSingle`.
///
/// Includes Japanese exam answer-sheet protection:
/// - Rejects blank pages (`page_stddev < 10.0`).
/// - Rejects pages with content crossing the center (`min_col_stddev > gutter_threshold`).
/// - Detects ruled grid / answer-sheet forms (multiple vertical & horizontal grid lines or
///   multiple horizontal rules crossing the center band) and keeps them as single pages.
/// - Requires a contiguous low-variance gutter width (`>= 1.0%` of page width, min 2px) so
///   narrow 1-2px gaps between grid boxes are not mistaken for a book gutter.
pub fn analyze_grayscale_gutter(
    gray: &[f64],
    width: usize,
    height: usize,
    gutter_threshold: f64,
) -> SplitDecision {
    if width == 0 || height == 0 || gray.len() < width * height {
        return SplitDecision::KeepSingle(KeepReason::RenderError {
            message: "empty rasterized image".to_string(),
        });
    }

    let total_pixels = width * height;
    let page_stddev = slice_stddev(&gray[..total_pixels]);
    if page_stddev < BLANK_PAGE_STDDEV_THRESHOLD {
        return SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev });
    }

    // Exclude top 10% and bottom 10% (headers / page numbers).
    let y_start = ((height as f64) * 0.10).round() as usize;
    let y_end = (((height as f64) * 0.90).round() as usize).min(height);
    let (y_start, y_end) = if y_end > y_start {
        (y_start, y_end)
    } else {
        (0, height)
    };

    // Extract center vertical band (~4% of total width, at least 1 column).
    let band_width = ((width as f64) * 0.04).round().max(1.0) as usize;
    let half_band = band_width / 2;
    let x_center = width / 2;
    let x_start = x_center.saturating_sub(half_band);
    let x_end = (x_start + band_width).min(width);

    let mut min_col_stddev = f64::INFINITY;
    let mut cur_run = 0usize;
    let mut max_run = 0usize;

    for x in x_start..x_end {
        let col_stddev = column_stddev(gray, width, x, y_start, y_end);
        if col_stddev < min_col_stddev {
            min_col_stddev = col_stddev;
        }
        if col_stddev <= gutter_threshold {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }

    // Japanese exam answer-sheet / ruled-grid check (runs before generic content-across-center
    // so answer sheets are clearly classified even when horizontal grid rules cross the center).
    let grid = detect_grid_and_center_rules(gray, width, y_start, y_end);
    let is_exam_grid = (grid.vertical_rules >= 6 && grid.horizontal_rules >= 4)
        || (grid.vertical_rules >= 4 && grid.crossing_lines >= 2)
        || (grid.vertical_rules >= 10 && grid.crossing_lines >= 1);
    if is_exam_grid {
        return SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
            vertical_rules: grid.vertical_rules,
            horizontal_rules: grid.horizontal_rules,
            crossing_lines: grid.crossing_lines,
        });
    }

    if min_col_stddev > gutter_threshold {
        return SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
            min_col_stddev,
            page_stddev,
        });
    }

    // Require contiguous gutter width >= 1% of page width (clamped to [2, band_width]).
    let required_cols = (((width as f64) * 0.01).floor() as usize)
        .max(2)
        .min(band_width);
    if max_run < required_cols {
        return SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
            contiguous_cols: max_run,
            required_cols,
        });
    }

    SplitDecision::SplitSpread(SplitReason::VisualGutter {
        min_col_stddev,
        page_stddev,
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct GridStats {
    vertical_rules: usize,
    horizontal_rules: usize,
    crossing_lines: usize,
}

/// Update thin-line run state for a 1D scanline sweep and increment `count` when a thin line ends.
#[inline]
fn step_line_run(
    condition: bool,
    in_line: &mut bool,
    run_len: &mut usize,
    max_thickness: usize,
    count: &mut usize,
) {
    if condition {
        if *in_line {
            *run_len += 1;
        } else {
            *in_line = true;
            *run_len = 1;
        }
    } else if *in_line {
        if *run_len <= max_thickness {
            *count += 1;
        }
        *in_line = false;
        *run_len = 0;
    }
}

/// Detect long vertical/horizontal ruled lines (typical of Japanese genkoyoshi / exam answer sheets)
/// and horizontal lines crossing the center spine region in a single cache-friendly row-major sweep.
fn detect_grid_and_center_rules(
    gray: &[f64],
    width: usize,
    y_start: usize,
    y_end: usize,
) -> GridStats {
    let x_margin_l = ((width as f64) * 0.08).round() as usize;
    let x_margin_r = (((width as f64) * 0.92).round() as usize).min(width);
    let inner_w = x_margin_r.saturating_sub(x_margin_l);
    let inner_h = y_end.saturating_sub(y_start);
    if inner_w < 20 || inner_h < 20 {
        return GridStats::default();
    }

    // Threshold for faint/thin scanned grid lines (slightly below white background).
    const LINE_LUMA_THRESHOLD: f64 = 232.0;

    let cx1 = (((width as f64) * 0.56).round() as usize).min(width);
    let cx0 = (((width as f64) * 0.44).round() as usize).min(cx1);
    let center_w = cx1.saturating_sub(cx0).max(1);

    let mut col_dark = vec![0usize; inner_w];
    let mut horizontal_rules = 0usize;
    let mut in_h_line = false;
    let mut h_run_height = 0usize;

    let mut crossing_lines = 0usize;
    let mut in_cross_line = false;
    let mut cross_run_height = 0usize;

    for y in y_start..y_end {
        let row = &gray[y * width..(y + 1) * width];

        let mut dark_inner = 0usize;
        for (col_count, &px) in col_dark.iter_mut().zip(&row[x_margin_l..x_margin_r]) {
            if px < LINE_LUMA_THRESHOLD {
                *col_count += 1;
                dark_inner += 1;
            }
        }
        let is_h_rule = (dark_inner as f64) / (inner_w as f64) >= 0.30;
        step_line_run(
            is_h_rule,
            &mut in_h_line,
            &mut h_run_height,
            6,
            &mut horizontal_rules,
        );

        let dark_center = row[cx0..cx1]
            .iter()
            .filter(|&&px| px < LINE_LUMA_THRESHOLD)
            .count();
        let is_cross = (dark_center as f64) / (center_w as f64) >= 0.70;
        step_line_run(
            is_cross,
            &mut in_cross_line,
            &mut cross_run_height,
            8,
            &mut crossing_lines,
        );
    }
    if in_h_line && h_run_height <= 6 {
        horizontal_rules += 1;
    }
    if in_cross_line && cross_run_height <= 8 {
        crossing_lines += 1;
    }

    // Count distinct thin vertical ruled lines (dark along >= 45% of inner height, thickness <= 6px).
    let mut vertical_rules = 0usize;
    let mut in_v_line = false;
    let mut v_run_width = 0usize;
    for dark in col_dark {
        let is_rule_col = (dark as f64) / (inner_h as f64) >= 0.45;
        step_line_run(
            is_rule_col,
            &mut in_v_line,
            &mut v_run_width,
            6,
            &mut vertical_rules,
        );
    }
    if in_v_line && v_run_width <= 6 {
        vertical_rules += 1;
    }

    GridStats {
        vertical_rules,
        horizontal_rules,
        crossing_lines,
    }
}

/// Evaluate whether a normalized sub-region (`x0..x1`, `y0..y1` in `[0.0, 1.0]`) is nearly blank.
///
/// Margins exclude edge scan borders and center staple marks / gutter shadows.
pub fn analyze_region_blankness(
    gray: &[f64],
    width: usize,
    height: usize,
    x0_frac: f64,
    x1_frac: f64,
    y0_frac: f64,
    y1_frac: f64,
) -> RegionBlankness {
    if width == 0 || height == 0 || gray.len() < width * height {
        return RegionBlankness {
            stddev: 0.0,
            dark_ratio: 0.0,
            is_blank: false,
        };
    }

    let x0 = ((width as f64) * x0_frac).round() as usize;
    let x1 = (((width as f64) * x1_frac).round() as usize).min(width);
    let y0 = ((height as f64) * y0_frac).round() as usize;
    let y1 = (((height as f64) * y1_frac).round() as usize).min(height);

    if x1 <= x0 || y1 <= y0 {
        return RegionBlankness {
            stddev: 0.0,
            dark_ratio: 0.0,
            is_blank: false,
        };
    }

    let mut sum = 0.0;
    let mut dark = 0usize;
    let count = (x1 - x0) * (y1 - y0);

    for y in y0..y1 {
        let row = &gray[y * width + x0..y * width + x1];
        for &v in row {
            sum += v;
            if v < 210.0 {
                dark += 1;
            }
        }
    }

    let n = count as f64;
    let mean = sum / n;
    let mut sq = 0.0;
    for y in y0..y1 {
        let row = &gray[y * width + x0..y * width + x1];
        for &v in row {
            let diff = v - mean;
            sq += diff * diff;
        }
    }

    let stddev = (sq / n).sqrt();
    let dark_ratio = (dark as f64) / n;
    let is_blank = stddev < BLANK_PAGE_STDDEV_THRESHOLD || dark_ratio < 0.002;

    RegionBlankness {
        stddev,
        dark_ratio,
        is_blank,
    }
}

/// Evaluate left and right halves of a spread for near-blankness (ignoring outer 4% border
/// and inner 4% center gutter/staple margin on each side).
pub fn analyze_spread_halves_blankness(
    gray: &[f64],
    width: usize,
    height: usize,
) -> (RegionBlankness, RegionBlankness) {
    let left = analyze_region_blankness(gray, width, height, 0.04, 0.46, 0.04, 0.96);
    let right = analyze_region_blankness(gray, width, height, 0.54, 0.96, 0.04, 0.96);
    (left, right)
}

pub(crate) fn slice_stddev(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / n;
    var.sqrt()
}

fn column_stddev(gray: &[f64], width: usize, x: usize, y_start: usize, y_end: usize) -> f64 {
    let count = y_end.saturating_sub(y_start);
    if count == 0 {
        return 0.0;
    }
    let n = count as f64;
    let mut sum = 0.0;
    for y in y_start..y_end {
        sum += gray[y * width + x];
    }
    let mean = sum / n;
    let mut sq_sum = 0.0;
    for y in y_start..y_end {
        let diff = gray[y * width + x] - mean;
        sq_sum += diff * diff;
    }
    (sq_sum / n).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_page_is_kept() {
        let w = 200;
        let h = 100;
        let gray = vec![255.0; w * h];
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::KeepSingle(KeepReason::BlankPage { .. })
        ));
    }

    #[test]
    fn empty_or_short_buffer_returns_render_error() {
        assert!(matches!(
            analyze_grayscale_gutter(&[], 0, 100, 18.0),
            SplitDecision::KeepSingle(KeepReason::RenderError { .. })
        ));
        assert!(matches!(
            analyze_grayscale_gutter(&[255.0; 10], 100, 100, 18.0),
            SplitDecision::KeepSingle(KeepReason::RenderError { .. })
        ));
    }

    #[test]
    fn spread_with_dark_shadow_gutter_is_split() {
        let w = 200;
        let h = 100;
        let mut gray = vec![250.0; w * h];
        // Uniform dark shadow spanning top-to-bottom along the center gutter (8px = 4%)
        for y in 0..h {
            for x in 96..104 {
                gray[y * w + x] = 140.0;
            }
        }
        for y in 15..85 {
            for x in 10..85 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
            for x in 115..190 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
        ));
    }

    #[test]
    fn narrow_1px_gap_at_center_is_not_mistaken_for_gutter() {
        // 400px wide -> 4% band is 16px, required contiguous gutter is 4px.
        // Put dense text across x=180..220 except a 1px white slit at x=200.
        let w = 400;
        let h = 120;
        let mut gray = vec![255.0; w * h];
        for y in 20..100 {
            if (y / 4) % 2 == 0 {
                for x in 170..230 {
                    if x != 200 {
                        gray[y * w + x] = 10.0;
                    }
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
                    contiguous_cols: 1,
                    required_cols: 4,
                })
            ),
            "expected NarrowGapNotGutter, got {decision:?}"
        );
    }

    #[test]
    fn landscape_figure_crossing_center_is_kept() {
        let w = 200;
        let h = 100;
        let mut gray = vec![255.0; w * h];
        for y in 20..80 {
            if (y / 5) % 2 == 0 {
                for x in 10..190 {
                    gray[y * w + x] = 0.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter { .. })
        ));
    }

    #[test]
    fn japanese_exam_answer_sheet_grid_is_kept() {
        // Simulate a B4 landscape Japanese exam answer sheet (genkoyoshi grid)
        // with a clean white vertical gap between two columns right at x=center.
        let w = 400;
        let h = 280;
        let mut gray = vec![252.0; w * h];

        // 16 thin vertical ruled lines across the sheet (leaving center x=196..204 white)
        for col_idx in 0..18 {
            let x = 35 + col_idx * 19;
            if (194..=206).contains(&x) {
                continue;
            }
            for y in 30..250 {
                gray[y * w + x] = 120.0;
            }
        }
        // 10 thin horizontal ruled lines spanning the sheet (including across center)
        for row_idx in 0..10 {
            let y = 30 + row_idx * 24;
            for x in 35..365 {
                gray[y * w + x] = 120.0;
            }
        }

        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
            ),
            "Expected AnswerSheetGrid, got {decision:?}"
        );
    }

    #[test]
    fn spread_halves_blankness_ignores_center_staple_marks() {
        let w = 200;
        let h = 100;
        let mut gray = vec![255.0; w * h];
        // Dense printed left half
        for y in 15..85 {
            if (y / 4) % 2 == 0 {
                for x in 20..80 {
                    gray[y * w + x] = 20.0;
                }
            }
        }
        // Small staple mark inside the excluded center 4% margin (x=101..106 is outside 0.54*200=108)
        for y in 30..45 {
            for x in 101..106 {
                gray[y * w + x] = 10.0;
            }
        }
        let (left, right) = analyze_spread_halves_blankness(&gray, w, h);
        assert!(!left.is_blank);
        assert!(right.is_blank);
    }
}
