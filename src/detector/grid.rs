//! Pure-Rust classical computer-vision analysis for exam answer-sheet grids
//! and structured-ink blank-page guards.

use std::collections::VecDeque;

/// Axis-aligned pixel bounding box (`x0..x1`, `y0..y1`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PixelRegion {
    pub x0: usize,
    pub x1: usize,
    pub y0: usize,
    pub y1: usize,
}

/// Extracted structural features for distinguishing ruled answer sheets from spread content.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GridAnalysis {
    pub empty_cells: usize,
    pub empty_area_pct: f64,
    pub empty_left_pct: f64,
    pub empty_right_pct: f64,
    pub center_span_cells: usize,
    pub crossing_lines: usize,
    pub glyph_left: usize,
    pub glyph_right: usize,
}

impl GridAnalysis {
    /// Decide whether the analyzed wide page exhibits an exam answer-sheet or
    /// center-spanning framed layout rather than a two-page book spread.
    pub(crate) fn is_answer_sheet(&self) -> bool {
        let is_center_crossing = (self.crossing_lines >= 2
            && (self.center_span_cells >= 1 || self.empty_cells >= 2))
            || self.center_span_cells >= 2;
        let is_bilateral = self.empty_cells >= 6
            && self.empty_area_pct >= 12.0
            && self.empty_left_pct >= 3.0
            && self.empty_right_pct >= 3.0
            && !(self.glyph_left >= 250 && self.glyph_right >= 250);
        let is_unilateral = self.empty_cells >= 4
            && self.empty_area_pct >= 18.0
            && self.glyph_left < 150
            && self.glyph_right < 150;
        is_center_crossing || is_bilateral || is_unilateral
    }
}

#[derive(Debug, Clone, Copy)]
struct ComponentStats {
    area: usize,
    ink: usize,
    minx: usize,
    maxx: usize,
    miny: usize,
    maxy: usize,
}

/// Build an integral image (summed-area table) of a region `(height + 1) * (width + 1)`.
fn build_region_integral_image(gray: &[f64], stride: usize, region: PixelRegion) -> Vec<f64> {
    let rw = region.x1.saturating_sub(region.x0);
    let rh = region.y1.saturating_sub(region.y0);
    let iw = rw + 1;
    let mut integ = vec![0.0f64; (rh + 1) * iw];
    for ry in 0..rh {
        let mut row_sum = 0.0;
        let row_g =
            &gray[(region.y0 + ry) * stride + region.x0..(region.y0 + ry) * stride + region.x1];
        let prev_row = ry * iw;
        let curr_row = (ry + 1) * iw;
        for (rx, &val) in row_g.iter().enumerate() {
            row_sum += val;
            integ[curr_row + rx + 1] = integ[prev_row + rx + 1] + row_sum;
        }
    }
    integ
}

/// Build a full-image integral image of size `(height + 1) * (width + 1)`.
pub(crate) fn build_integral_image(gray: &[f64], width: usize, height: usize) -> Vec<f64> {
    build_region_integral_image(
        gray,
        width,
        PixelRegion {
            x0: 0,
            x1: width,
            y0: 0,
            y1: height,
        },
    )
}

/// Compute the mean pixel intensity inside `box_rect` from an integral image with stride `iw`.
#[inline]
pub(crate) fn box_mean(integ: &[f64], iw: usize, box_rect: PixelRegion) -> f64 {
    let area = ((box_rect.x1 - box_rect.x0) * (box_rect.y1 - box_rect.y0)) as f64;
    let sum = integ[box_rect.y1 * iw + box_rect.x1]
        - integ[box_rect.y0 * iw + box_rect.x1]
        - integ[box_rect.y1 * iw + box_rect.x0]
        + integ[box_rect.y0 * iw + box_rect.x0];
    sum / area
}

/// Run a 4-connected BFS starting at `(sx, sy)` within a `(rw x rh)` grid and return bounding stats.
fn flood_fill_component<P, I>(
    vis: &mut [u8],
    queue: &mut VecDeque<(usize, usize)>,
    seed: (usize, usize),
    rw: usize,
    rh: usize,
    passable: P,
    ink_check: I,
) -> ComponentStats
where
    P: Fn(usize) -> bool,
    I: Fn(usize) -> bool,
{
    let (sx, sy) = seed;
    vis[sy * rw + sx] = 1;
    queue.clear();
    queue.push_back((sx, sy));

    let mut stats = ComponentStats {
        area: 0,
        ink: 0,
        minx: sx,
        maxx: sx,
        miny: sy,
        maxy: sy,
    };

    while let Some((cx, cy)) = queue.pop_front() {
        let idx = cy * rw + cx;
        stats.area += 1;
        if ink_check(idx) {
            stats.ink += 1;
        }
        stats.minx = stats.minx.min(cx);
        stats.maxx = stats.maxx.max(cx);
        stats.miny = stats.miny.min(cy);
        stats.maxy = stats.maxy.max(cy);

        let neighbors = [
            cx.checked_sub(1).map(|nx| (nx, cy)),
            (cx + 1 < rw).then_some((cx + 1, cy)),
            cy.checked_sub(1).map(|ny| (cx, ny)),
            (cy + 1 < rh).then_some((cx, cy + 1)),
        ];
        for (nx, ny) in neighbors.into_iter().flatten() {
            let nidx = ny * rw + nx;
            if vis[nidx] == 0 && passable(nidx) {
                vis[nidx] = 1;
                queue.push_back((nx, ny));
            }
        }
    }

    stats
}

/// Detect whether a region contains structured local-contrast ink components
/// (e.g. sparse cover titles, notice frames, or brief math prompts) rather than dust specks.
pub(crate) fn has_structured_ink_components(
    gray: &[f64],
    width: usize,
    height: usize,
    region: PixelRegion,
) -> bool {
    let rw = region.x1.saturating_sub(region.x0);
    let rh = region.y1.saturating_sub(region.y0);
    if rw < 8
        || rh < 8
        || width == 0
        || height == 0
        || region.x1 > width
        || region.y1 > height
        || gray.len() < width * height
    {
        return false;
    }

    let integ = build_region_integral_image(gray, width, region);
    let iw = rw + 1;
    let r = 15usize.min(rw / 2).min(rh / 2).max(1);
    let mut bin_strong = vec![0u8; rw * rh];

    for ry in 0..rh {
        let by0 = ry.saturating_sub(r);
        let by1 = (ry + r + 1).min(rh);
        let src_row = (region.y0 + ry) * width + region.x0;
        let dst_row = ry * rw;
        for rx in 0..rw {
            let bx0 = rx.saturating_sub(r);
            let bx1 = (rx + r + 1).min(rw);
            let local_mean = box_mean(
                &integ,
                iw,
                PixelRegion {
                    x0: bx0,
                    x1: bx1,
                    y0: by0,
                    y1: by1,
                },
            );
            let v = gray[src_row + rx];
            if v < local_mean - 24.0 && v < 230.0 {
                bin_strong[dst_row + rx] = 1;
            }
        }
    }

    let mut vis = vec![0u8; rw * rh];
    let mut queue = VecDeque::new();
    let mut structured_ccs = 0usize;
    let mut max_span = 0usize;

    for ry in 0..rh {
        for rx in 0..rw {
            let idx = ry * rw + rx;
            if bin_strong[idx] != 0 && vis[idx] == 0 {
                let stats = flood_fill_component(
                    &mut vis,
                    &mut queue,
                    (rx, ry),
                    rw,
                    rh,
                    |i| bin_strong[i] != 0,
                    |_| false,
                );
                let bw = stats.maxx - stats.minx + 1;
                let bh = stats.maxy - stats.miny + 1;
                let span = bw.max(bh);
                max_span = max_span.max(span);
                if stats.area >= 10 && span >= 4 {
                    structured_ccs += 1;
                }
            }
        }
    }

    let large_span = ((width.min(height) as f64) * 0.045).round().max(24.0) as usize;
    structured_ccs >= 6 || (structured_ccs >= 3 && max_span >= large_span)
}

/// 1D morphological closing (gaps `<= gap_close`) followed by opening (`>= min_len`).
fn close_and_keep_long_runs(
    line: &[u8],
    closed: &mut [u8],
    out: &mut [u8],
    gap_close: usize,
    min_len: usize,
) {
    let len = line.len();
    closed.copy_from_slice(line);
    out.fill(0);

    let mut i = 0;
    while i < len {
        if line[i] != 0 {
            i += 1;
        } else {
            let start = i;
            while i < len && line[i] == 0 {
                i += 1;
            }
            if start > 0 && i < len && (i - start) <= gap_close {
                closed[start..i].fill(1);
            }
        }
    }

    i = 0;
    while i < len {
        if closed[i] != 0 {
            let start = i;
            while i < len && closed[i] != 0 {
                i += 1;
            }
            if i - start >= min_len {
                out[start..i].fill(1);
            }
        } else {
            i += 1;
        }
    }
}

/// Keep only 1D foreground runs whose thickness is at most `max_thick`.
fn keep_thin_runs(line: &[u8], out: &mut [u8], max_thick: usize) {
    let len = line.len();
    out.fill(0);
    let mut i = 0;
    while i < len {
        if line[i] != 0 {
            let start = i;
            while i < len && line[i] != 0 {
                i += 1;
            }
            if i - start <= max_thick {
                out[start..i].fill(1);
            }
        } else {
            i += 1;
        }
    }
}

/// Extract thin horizontal and vertical ruled-line masks via directional 1D morphological opening.
fn extract_thin_lines(bin_adapt: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    const GAP_CLOSE: usize = 2;
    const MAX_THICK: usize = 6;

    let total = width * height;
    let h_min = ((width as f64) * 0.045).round().max(24.0) as usize;
    let v_min = ((height as f64) * 0.035).round().max(18.0) as usize;

    // Horizontal lines: close + open along rows, then filter vertical thickness along columns.
    let mut h_raw = vec![0u8; total];
    let mut h_closed = vec![0u8; width];
    for y in 0..height {
        let row = &bin_adapt[y * width..(y + 1) * width];
        let out_row = &mut h_raw[y * width..(y + 1) * width];
        close_and_keep_long_runs(row, &mut h_closed, out_row, GAP_CLOSE, h_min);
    }

    let mut h_thin = vec![0u8; total];
    let mut col_in = vec![0u8; height];
    let mut col_out = vec![0u8; height];
    for x in 0..width {
        for y in 0..height {
            col_in[y] = h_raw[y * width + x];
        }
        keep_thin_runs(&col_in, &mut col_out, MAX_THICK);
        for y in 0..height {
            h_thin[y * width + x] = col_out[y];
        }
    }

    // Vertical lines: close + open along columns, then filter horizontal thickness along rows.
    let mut v_raw = vec![0u8; total];
    let mut v_closed = vec![0u8; height];
    for x in 0..width {
        for y in 0..height {
            col_in[y] = bin_adapt[y * width + x];
        }
        close_and_keep_long_runs(&col_in, &mut v_closed, &mut col_out, GAP_CLOSE, v_min);
        for y in 0..height {
            v_raw[y * width + x] = col_out[y];
        }
    }

    let mut v_thin = vec![0u8; total];
    for y in 0..height {
        let row = &v_raw[y * width..(y + 1) * width];
        let out_row = &mut v_thin[y * width..(y + 1) * width];
        keep_thin_runs(row, out_row, MAX_THICK);
    }

    (h_thin, v_thin)
}

/// Count distinct horizontal ruled lines crossing the center band (`46%..54%` of width).
fn count_center_crossing_lines(h_thin: &[u8], width: usize, height: usize) -> usize {
    let cx0 = ((width as f64) * 0.46).round() as usize;
    let cx1 = (((width as f64) * 0.54).round() as usize).min(width);
    let center_w = cx1.saturating_sub(cx0).max(1);
    let y0 = ((height as f64) * 0.05).round() as usize;
    let y1 = (((height as f64) * 0.95).round() as usize).min(height);

    let mut crossing_lines = 0usize;
    let mut in_cross = false;
    for y in y0..y1 {
        let cnt = h_thin[y * width + cx0..y * width + cx1]
            .iter()
            .filter(|&&px| px != 0)
            .count();
        if (cnt as f64) / (center_w as f64) >= 0.65 {
            if !in_cross {
                crossing_lines += 1;
                in_cross = true;
            }
        } else {
            in_cross = false;
        }
    }
    crossing_lines
}

/// Mark all pixels outside enclosed ruled-line walls via 4-connected border flood fill.
fn mark_outside_regions(wall: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut outside = vec![0u8; width * height];
    let mut queue = VecDeque::new();

    for x in 0..width {
        if wall[x] == 0 {
            outside[x] = 1;
            queue.push_back((x, 0));
        }
        let bottom = (height - 1) * width + x;
        if wall[bottom] == 0 && outside[bottom] == 0 {
            outside[bottom] = 1;
            queue.push_back((x, height - 1));
        }
    }
    for y in 0..height {
        let left = y * width;
        if wall[left] == 0 && outside[left] == 0 {
            outside[left] = 1;
            queue.push_back((0, y));
        }
        let right = y * width + (width - 1);
        if wall[right] == 0 && outside[right] == 0 {
            outside[right] = 1;
            queue.push_back((width - 1, y));
        }
    }

    while let Some((cx, cy)) = queue.pop_front() {
        let neighbors = [
            cx.checked_sub(1).map(|nx| (nx, cy)),
            (cx + 1 < width).then_some((cx + 1, cy)),
            cy.checked_sub(1).map(|ny| (cx, ny)),
            (cy + 1 < height).then_some((cx, cy + 1)),
        ];
        for (nx, ny) in neighbors.into_iter().flatten() {
            let nidx = ny * width + nx;
            if wall[nidx] == 0 && outside[nidx] == 0 {
                outside[nidx] = 1;
                queue.push_back((nx, ny));
            }
        }
    }

    outside
}

/// Analyze ruled-line structures, enclosed empty answer cells, and non-line glyph density.
pub(crate) fn analyze_grid_structure(gray: &[f64], width: usize, height: usize) -> GridAnalysis {
    let total = width.saturating_mul(height);
    if width < 40 || height < 40 || gray.len() < total {
        return GridAnalysis::default();
    }

    let integ = build_integral_image(gray, width, height);
    let iw = width + 1;
    let r = 15usize;
    let mut bin_adapt = vec![0u8; total];
    for y in 0..height {
        let y0 = y.saturating_sub(r);
        let y1 = (y + r + 1).min(height);
        for x in 0..width {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r + 1).min(width);
            let mean = box_mean(&integ, iw, PixelRegion { x0, x1, y0, y1 });
            if gray[y * width + x] < mean - 8.0 {
                bin_adapt[y * width + x] = 1;
            }
        }
    }

    let (h_thin, v_thin) = extract_thin_lines(&bin_adapt, width, height);
    let crossing_lines = count_center_crossing_lines(&h_thin, width, height);

    // Dilate `h_thin | v_thin` by 3x3 (`radius = 1`) so faint box corners close cleanly.
    let mut wall = vec![0u8; total];
    for y in 0..height {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(height - 1);
        for x in 0..width {
            let idx = y * width + x;
            if h_thin[idx] != 0 || v_thin[idx] != 0 {
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(width - 1);
                for yy in y0..=y1 {
                    wall[yy * width + x0..=yy * width + x1].fill(1);
                }
            }
        }
    }

    let outside = mark_outside_regions(&wall, width, height);
    let min_dim = ((width.min(height) as f64) * 0.015).floor().max(8.0) as usize;
    let mut vis = vec![0u8; total];
    let mut queue = VecDeque::new();
    let mut empty_cells = 0usize;
    let mut empty_area = 0usize;
    let mut empty_left_area = 0usize;
    let mut empty_right_area = 0usize;
    let mut center_span_cells = 0usize;

    for y in 0..height {
        for x in 0..width {
            let idx = y * width + x;
            if wall[idx] == 0 && outside[idx] == 0 && vis[idx] == 0 {
                let stats = flood_fill_component(
                    &mut vis,
                    &mut queue,
                    (x, y),
                    width,
                    height,
                    |i| wall[i] == 0 && outside[i] == 0,
                    |i| bin_adapt[i] != 0,
                );
                let bw = stats.maxx - stats.minx + 1;
                let bh = stats.maxy - stats.miny + 1;
                let rect_ratio = (stats.area as f64) / ((bw * bh) as f64);
                let ink_density = (stats.ink as f64) / (stats.area as f64);
                if bw >= min_dim && bh >= min_dim && rect_ratio >= 0.75 && ink_density < 0.08 {
                    empty_cells += 1;
                    empty_area += stats.area;
                    if (stats.minx + stats.maxx) / 2 < width / 2 {
                        empty_left_area += stats.area;
                    } else {
                        empty_right_area += stats.area;
                    }
                    if stats.minx < width / 2 && stats.maxx > width / 2 {
                        center_span_cells += 1;
                    }
                }
            }
        }
    }

    // Count non-line glyph-sized connected components on each half.
    vis.fill(0);
    let mut glyph_left = 0usize;
    let mut glyph_right = 0usize;
    let gy0 = ((height as f64) * 0.08).round() as usize;
    let gy1 = (((height as f64) * 0.92).round() as usize).min(height);
    let gx0 = ((width as f64) * 0.03).round() as usize;
    let gx1 = (((width as f64) * 0.97).round() as usize).min(width);

    for y in gy0..gy1 {
        for x in gx0..gx1 {
            let idx = y * width + x;
            if bin_adapt[idx] != 0 && wall[idx] == 0 && vis[idx] == 0 {
                let stats = flood_fill_component(
                    &mut vis,
                    &mut queue,
                    (x, y),
                    width,
                    height,
                    |i| bin_adapt[i] != 0 && wall[i] == 0,
                    |_| false,
                );
                let bw = stats.maxx - stats.minx + 1;
                let bh = stats.maxy - stats.miny + 1;
                if (4..=250).contains(&stats.area)
                    && (2..=24).contains(&bw)
                    && (3..=24).contains(&bh)
                {
                    if (stats.minx + stats.maxx) / 2 < width / 2 {
                        glyph_left += 1;
                    } else {
                        glyph_right += 1;
                    }
                }
            }
        }
    }

    let page_area = total as f64;
    GridAnalysis {
        empty_cells,
        empty_area_pct: 100.0 * (empty_area as f64) / page_area,
        empty_left_pct: 100.0 * (empty_left_area as f64) / page_area,
        empty_right_pct: 100.0 * (empty_right_area as f64) / page_area,
        center_span_cells,
        crossing_lines,
        glyph_left,
        glyph_right,
    }
}
