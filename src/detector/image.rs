use super::grid::{PixelRegion, analyze_grid_structure, has_structured_ink_components};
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
/// Includes Japanese exam answer-sheet protection and cover-safe blank checks:
/// - Evaluates left and right halves independently before classifying a page as blank, so
///   half-blank cover spreads whose combined `page_stddev < 10.0` are not dropped.
/// - Detects ruled grids, enclosed empty answer boxes, and center-crossing frames via
///   local adaptive binarization and directional morphology, keeping them as single pages.
/// - Rejects pages with content crossing the center (`min_col_stddev > gutter_threshold`).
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
        let (left, right) = analyze_spread_halves_blankness(gray, width, height);
        if left.is_blank
            && right.is_blank
            && analyze_region_blankness(gray, width, height, 0.04, 0.96, 0.04, 0.96).is_blank
        {
            return SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev });
        }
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

    // Japanese exam answer-sheet / ruled-grid / center-crossing frame check (runs before generic
    // content-across-center so answer sheets are clearly classified even when grid rules cross center).
    let grid = analyze_grid_structure(gray, width, height);
    if grid.is_answer_sheet() {
        return SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
            empty_cells: grid.empty_cells,
            empty_area_pct: grid.empty_area_pct,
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
    let raw_blank = stddev < BLANK_PAGE_STDDEV_THRESHOLD || dark_ratio < 0.002;
    let is_blank = raw_blank
        && !has_structured_ink_components(gray, width, height, PixelRegion { x0, x1, y0, y1 });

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

    #[test]
    fn faint_two_column_answer_sheet_is_kept() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Two-column faint gray grid (luma=237 > 232) with clean white center x=211..269,
        // plus sparse dark header/question labels so the sheet is not treated as blank paper.
        for x_base in [30usize, 270usize] {
            for col in 0..=5 {
                let x = x_base + col * 36;
                for y in 36..=296 {
                    gray[y * w + x] = 237.0;
                }
            }
            for row in 0..=5 {
                let y = 36 + row * 52;
                for x in x_base..=(x_base + 180) {
                    gray[y * w + x] = 237.0;
                }
            }
            for label_idx in 0..5 {
                let lx = x_base + 10 + label_idx * 34;
                for y in 18..26 {
                    for x in lx..(lx + 8) {
                        gray[y * w + x] = 40.0;
                    }
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
            ),
            "expected AnswerSheetGrid, got {decision:?}"
        );
    }

    #[test]
    fn dotted_vertical_answer_sheet_is_kept() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        for x_base in [30usize, 270usize] {
            for col in 0..=5 {
                let x = x_base + col * 36;
                for y in 30..=290 {
                    gray[y * w + x] = 140.0;
                }
            }
            for row in 0..=5 {
                let y = 30 + row * 52;
                for x in x_base..=(x_base + 180) {
                    if x % 4 < 2 {
                        gray[y * w + x] = 140.0;
                    }
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
            ),
            "expected AnswerSheetGrid, got {decision:?}"
        );
    }

    #[test]
    fn center_spanning_dotted_genkoyoshi_with_left_margin_is_kept() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Leave left 30% blank (x < 144); grid spans x=150..450 across center x=240.
        // Skip vertical line at x=240 so center column has low stddev (<18.0) on dotted H lines.
        for col in 0..=10 {
            let x = 150 + col * 30;
            if (235..=245).contains(&x) {
                continue;
            }
            for y in 30..=290 {
                gray[y * w + x] = 140.0;
            }
        }
        for row in 0..=8 {
            let y = 30 + row * 32;
            for x in 150..=450 {
                if x % 4 < 2 {
                    gray[y * w + x] = 170.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { crossing_lines, .. })
                    if crossing_lines >= 2
            ),
            "expected AnswerSheetGrid with crossing_lines >= 2, got {decision:?}"
        );
    }

    #[test]
    fn problem_spread_with_map_and_bar_chart_is_split() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Left half: dense prose segments + framed text passage
        for y in (30..105).step_by(9) {
            for x in 36..196 {
                if (x / 4) % 2 == 0 {
                    for dy in 0..4 {
                        gray[(y + dy) * w + x] = 40.0;
                    }
                }
            }
        }
        for x in 30..=202 {
            gray[24 * w + x] = 90.0;
            gray[110 * w + x] = 90.0;
        }
        for y in 24..=110 {
            gray[y * w + 30] = 90.0;
            gray[y * w + 202] = 90.0;
        }
        for y in (125..285).step_by(9) {
            for x in 30..205 {
                if (x / 5) % 2 == 0 {
                    for dy in 0..4 {
                        gray[(y + dy) * w + x] = 35.0;
                    }
                }
            }
        }
        // Right half: framed map (dense ink inside) + bar chart (8px bars, 4px gaps)
        for x in 280..=445 {
            gray[25 * w + x] = 80.0;
            gray[145 * w + x] = 80.0;
        }
        for y in 25..=145 {
            gray[y * w + 280] = 80.0;
            gray[y * w + 445] = 80.0;
        }
        for y in (40..135).step_by(8) {
            for x in 295..430 {
                if (x + y) % 5 != 0 {
                    for dy in 0..4 {
                        gray[(y + dy) * w + x] = 70.0;
                    }
                }
            }
        }
        for bar in 0..12 {
            let bx = 285 + bar * 12;
            let top = 175 + (bar % 4) * 18;
            for y in top..290 {
                for dx in 0..8 {
                    gray[y * w + (bx + dx)] = 60.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
            ),
            "expected VisualGutter split, got {decision:?}"
        );
    }

    #[test]
    fn spread_with_one_sided_scratch_pad_and_dense_prose_is_split() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Left half only: empty genkoyoshi scratch pad (area ~ 14.3% < 18%, right empty = 0%)
        for col in 0..=5 {
            let x = 60 + col * 24;
            for y in 50..=230 {
                gray[y * w + x] = 150.0;
            }
        }
        for row in 0..=6 {
            let y = 50 + row * 30;
            for x in 60..=180 {
                gray[y * w + x] = 150.0;
            }
        }
        // Right half: dense glyph-sized prose (>200 5x5 glyph blocks)
        for row in 0..22 {
            let y0 = 35 + row * 11;
            for col in 0..16 {
                let x0 = 275 + col * 11;
                for dy in 0..5 {
                    for dx in 0..5 {
                        gray[(y0 + dy) * w + (x0 + dx)] = 30.0;
                    }
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
            ),
            "expected VisualGutter split, got {decision:?}"
        );
    }

    #[test]
    fn center_spanning_errata_frame_is_kept() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Single errata box spanning center (x=150..350, y=50..250) with low-contrast border (luma=140)
        // so center col_stddev stays < 18.0 while center-crossing rules + enclosed cell catch it.
        for x in 150..=350 {
            for dy in 0..2 {
                gray[(50 + dy) * w + x] = 140.0;
                gray[(250 + dy) * w + x] = 140.0;
            }
        }
        for y in 50..=251 {
            for dx in 0..2 {
                gray[y * w + (150 + dx)] = 140.0;
                gray[y * w + (350 + dx)] = 140.0;
            }
        }
        // Sparse errata lines strictly right of center band (x=280..320)
        for y in (90..180).step_by(24) {
            for x in 280..325 {
                gray[y * w + x] = 80.0;
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
            ),
            "expected AnswerSheetGrid for center-spanning errata box, got {decision:?}"
        );
    }

    #[test]
    fn half_blank_sparse_cover_spread_is_not_dropped_as_blank() {
        let w = 480;
        let h = 320;
        let mut gray = vec![255.0; w * h];
        // Blank left half; sparse high-contrast cover on right half so whole-page stddev < 10.0.
        for idx in 0..8 {
            let x0 = 290 + idx * 16;
            for y in 65..72 {
                for x in x0..(x0 + 5) {
                    gray[y * w + x] = 90.0;
                }
            }
        }
        for x in 280..=440 {
            gray[120 * w + x] = 150.0;
            gray[170 * w + x] = 150.0;
        }
        for y in 120..=170 {
            gray[y * w + 280] = 150.0;
            gray[y * w + 440] = 150.0;
        }

        let whole_std = slice_stddev(&gray);
        assert!(
            whole_std < BLANK_PAGE_STDDEV_THRESHOLD,
            "whole_std={whole_std}"
        );

        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
            ),
            "expected VisualGutter rather than BlankPage, got {decision:?}"
        );

        let (left, right) = analyze_spread_halves_blankness(&gray, w, h);
        assert!(left.is_blank, "left half should be blank");
        assert!(!right.is_blank, "right half cover must not be blank");
    }

    #[test]
    fn sparse_portrait_question_is_not_blank_while_dusty_blank_is_blank() {
        let w = 300;
        let h = 420;
        let mut sparse = vec![255.0; w * h];
        // 10 small 4x5 character blocks in top band -> stddev < 10 and dark_ratio < 0.002.
        for idx in 0..10 {
            let x0 = 40 + idx * 14;
            for y in 40..45 {
                for x in x0..(x0 + 4) {
                    sparse[y * w + x] = 80.0;
                }
            }
        }
        let sparse_res = analyze_region_blankness(&sparse, w, h, 0.04, 0.96, 0.04, 0.96);
        assert!(sparse_res.stddev < BLANK_PAGE_STDDEV_THRESHOLD);
        assert!(sparse_res.dark_ratio < 0.002);
        assert!(!sparse_res.is_blank, "sparse question must not be blank");

        let mut dusty = vec![255.0; w * h];
        for (px, py) in [(50usize, 60usize), (210, 350)] {
            for dy in 0..2 {
                for dx in 0..2 {
                    dusty[(py + dy) * w + (px + dx)] = 100.0;
                }
            }
        }
        let dusty_res = analyze_region_blankness(&dusty, w, h, 0.04, 0.96, 0.04, 0.96);
        assert!(dusty_res.is_blank, "dusty blank paper must remain blank");
    }
}
