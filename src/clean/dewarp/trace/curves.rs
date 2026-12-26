//! Stage 3: horizontal text/rule tracing and vertical Japanese column envelopes.

use std::sync::atomic::AtomicBool;

use crate::Result;

use super::fit::fit_robust_envelope;
use super::guard::check_cancel;
use super::ink::median_f64;

// ---------------------------------------------------------------------------
// Stage 3: Horizontal text/rule tracing & vertical Japanese column envelopes
// ---------------------------------------------------------------------------

pub(super) type CurveSamples = Vec<(f64, f64)>;

pub(super) fn extract_horizontal_curves(
    ink: &[bool],
    width: usize,
    height: usize,
    is_vertical: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<CurveSamples>, Vec<bool>)> {
    let n = width * height;
    let (h_gap, min_comp_w_frac, max_comp_h_frac, max_med_thick_frac) = if is_vertical {
        (
            ((width as f64) * 0.005).round().clamp(2.0, 8.0) as usize,
            0.45,
            0.12,
            0.015,
        )
    } else {
        (
            ((width as f64) * 0.022).round().clamp(6.0, 40.0) as usize,
            0.30,
            0.14,
            0.045,
        )
    };

    let mut rlsa = ink.to_vec();
    for y in 0..height {
        let base = y * width;
        let mut last_ink: Option<usize> = None;
        for x in 0..width {
            if ink[base + x] {
                if let Some(prev) = last_ink
                    && x - prev <= h_gap + 1
                {
                    for slot in &mut rlsa[base + prev + 1..base + x] {
                        *slot = true;
                    }
                }
                last_ink = Some(x);
            }
        }
    }

    let mut rule_mask = vec![false; n];
    if is_vertical {
        mark_long_thin_horizontal_runs(ink, width, height, &mut rule_mask);
    }

    let mut visited = vec![false; n];
    let mut stack = Vec::new();
    let mut curves = Vec::new();
    let min_comp_w = ((width as f64) * min_comp_w_frac).round() as usize;
    let max_comp_h = ((height as f64) * max_comp_h_frac).round() as usize;
    let max_med_thick = ((height as f64) * max_med_thick_frac).max(3.0);

    for start in 0..n {
        if !rlsa[start] || visited[start] {
            continue;
        }
        if start.is_multiple_of(16_384) {
            check_cancel(cancel)?;
        }
        visited[start] = true;
        stack.push(start);
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut comp_ink = Vec::new();
        while let Some(idx) = stack.pop() {
            let x = idx % width;
            let y = idx / width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            if ink[idx] {
                comp_ink.push((x, y));
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let ni = row + nx;
                    if rlsa[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        let cw = max_x - min_x + 1;
        let ch = max_y - min_y + 1;
        if cw < min_comp_w || ch > max_comp_h || comp_ink.len() < 16 {
            continue;
        }

        let med_thick = median_column_ink_thickness(&comp_ink, min_x, cw);
        if med_thick > max_med_thick {
            continue;
        }

        // Mask accepted thin horizontal rules before vertical RLSA so columns never fuse.
        if is_vertical {
            for &(x, y) in &comp_ink {
                let y0 = y.saturating_sub(2);
                let y1 = (y + 2).min(height - 1);
                for my in y0..=y1 {
                    rule_mask[my * width + x] = true;
                }
            }
        }

        if let Some(trace) = trace_component_centerline(&comp_ink, min_x, cw, width, height) {
            curves.push(trace);
        }
    }

    Ok((curves, rule_mask))
}

fn mark_long_thin_horizontal_runs(
    ink: &[bool],
    width: usize,
    height: usize,
    rule_mask: &mut [bool],
) {
    let min_run = ((width as f64) * 0.12).round().max(12.0) as usize;
    let max_thick = ((height as f64) * 0.015).round().max(3.0) as usize;
    for y in 0..height {
        let base = y * width;
        let mut x = 0usize;
        while x < width {
            if !ink[base + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && ink[base + x] {
                x += 1;
            }
            if x - start >= min_run {
                let mut thin_cols = 0usize;
                for rx in start..x {
                    let mut span = 0usize;
                    let mut ty = y;
                    while ty > 0 && ink[(ty - 1) * width + rx] && span <= max_thick {
                        ty -= 1;
                        span += 1;
                    }
                    let mut by = y;
                    while by + 1 < height && ink[(by + 1) * width + rx] && span <= max_thick {
                        by += 1;
                        span += 1;
                    }
                    if span < max_thick {
                        thin_cols += 1;
                    }
                }
                if thin_cols * 4 >= (x - start) * 3 {
                    let y0 = y.saturating_sub(2);
                    let y1 = (y + 2).min(height - 1);
                    for my in y0..=y1 {
                        for slot in &mut rule_mask[my * width + start..my * width + x] {
                            *slot = true;
                        }
                    }
                }
            }
        }
    }
}

fn median_column_ink_thickness(comp_ink: &[(usize, usize)], min_x: usize, cw: usize) -> f64 {
    let mut col_min = vec![usize::MAX; cw];
    let mut col_max = vec![0usize; cw];
    let mut col_seen = vec![false; cw];
    for &(x, y) in comp_ink {
        let c = x - min_x;
        col_seen[c] = true;
        col_min[c] = col_min[c].min(y);
        col_max[c] = col_max[c].max(y);
    }
    let mut spans = Vec::with_capacity(cw);
    for c in 0..cw {
        if col_seen[c] {
            spans.push((col_max[c] - col_min[c] + 1) as f64);
        }
    }
    median_f64(&mut spans)
}

fn trace_component_centerline(
    comp_ink: &[(usize, usize)],
    min_x: usize,
    cw: usize,
    width: usize,
    height: usize,
) -> Option<CurveSamples> {
    let bins = 48usize.min(cw.max(1));
    let mut sum_x = vec![0.0f64; bins];
    let mut sum_y = vec![0.0f64; bins];
    let mut count = vec![0usize; bins];
    for &(x, y) in comp_ink {
        let b = ((x - min_x) * bins / cw).min(bins - 1);
        sum_x[b] += x as f64;
        sum_y[b] += y as f64;
        count[b] += 1;
    }
    let w_f = width as f64;
    let h_f = height as f64;
    let mut raw = Vec::with_capacity(bins);
    for b in 0..bins {
        if count[b] > 0 {
            raw.push((
                sum_x[b] / (count[b] as f64) / w_f,
                sum_y[b] / (count[b] as f64) / h_f,
            ));
        }
    }
    if raw.len() < 12 {
        return None;
    }

    // 5-point median smoothing on y to suppress ascenders/descenders and slight noise.
    let mut smoothed = Vec::with_capacity(raw.len());
    let mut win = Vec::with_capacity(5);
    for i in 0..raw.len() {
        win.clear();
        let lo = i.saturating_sub(2);
        let hi = (i + 2).min(raw.len() - 1);
        for &(_, y) in &raw[lo..=hi] {
            win.push(y);
        }
        smoothed.push((raw[i].0, median_f64(&mut win)));
    }

    // Reject jagged/stepped traces typical of merged grids or graphics.
    let mut max_step = 0.0f64;
    for pair in smoothed.windows(2) {
        max_step = max_step.max((pair[1].1 - pair[0].1).abs());
    }
    if max_step > 0.035 {
        return None;
    }
    Some(smoothed)
}

pub(super) fn extract_vertical_envelopes(
    ink: &[bool],
    rule_mask: &[bool],
    width: usize,
    height: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<CurveSamples>> {
    let n = width * height;
    let mut vert_ink = vec![false; n];
    for i in 0..n {
        vert_ink[i] = ink[i] && !rule_mask[i];
    }

    // Calibrated PBI-30 vertical RLSA gap (0.016 * h prevents fusing across margins).
    let v_gap = ((height as f64) * 0.016).round().clamp(4.0, 32.0) as usize;
    let mut rlsa = vert_ink.clone();
    for x in 0..width {
        let mut last_ink: Option<usize> = None;
        for y in 0..height {
            if vert_ink[y * width + x] {
                if let Some(prev) = last_ink
                    && y - prev <= v_gap + 1
                {
                    for my in prev + 1..y {
                        rlsa[my * width + x] = true;
                    }
                }
                last_ink = Some(y);
            }
        }
    }

    let min_ch = ((height as f64) * 0.25).round() as usize;
    let max_cw = ((width as f64) * 0.08).round().max(4.0) as usize;
    let mut visited = vec![false; n];
    let mut stack = Vec::new();
    let mut top_pts = Vec::new();
    let mut bot_pts = Vec::new();
    let w_f = width as f64;
    let h_f = height as f64;

    for start in 0..n {
        if !rlsa[start] || visited[start] {
            continue;
        }
        if start.is_multiple_of(16_384) {
            check_cancel(cancel)?;
        }
        visited[start] = true;
        stack.push(start);
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut col_ink = Vec::new();
        while let Some(idx) = stack.pop() {
            let x = idx % width;
            let y = idx / width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            if vert_ink[idx] {
                col_ink.push((x, y));
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let ni = row + nx;
                    if rlsa[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        let cw = max_x - min_x + 1;
        let ch = max_y - min_y + 1;
        if ch < min_ch || cw > max_cw || ch < cw * 3 || col_ink.is_empty() {
            continue;
        }
        let ink_min_y = col_ink.iter().map(|&(_, y)| y).min().unwrap();
        let ink_max_y = col_ink.iter().map(|&(_, y)| y).max().unwrap();
        let top_band = ink_min_y + (ch / 12).max(4);
        let bot_band = ink_max_y.saturating_sub((ch / 12).max(4));
        let mean_x = |pred: &dyn Fn(usize) -> bool| -> f64 {
            let mut sx = 0.0;
            let mut cnt = 0usize;
            for &(x, y) in &col_ink {
                if pred(y) {
                    sx += x as f64;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                sx / (cnt as f64)
            } else {
                0.5 * ((min_x + max_x) as f64)
            }
        };
        top_pts.push((mean_x(&|y| y <= top_band) / w_f, (ink_min_y as f64) / h_f));
        bot_pts.push((mean_x(&|y| y >= bot_band) / w_f, (ink_max_y as f64) / h_f));
    }

    if top_pts.len() < 5 {
        return Ok(Vec::new());
    }
    top_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    bot_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let span_x = top_pts.last().unwrap().0 - top_pts.first().unwrap().0;
    if span_x < 0.40 {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    if let Some(env) = fit_robust_envelope(&top_pts) {
        out.push(env);
    }
    if let Some(env) = fit_robust_envelope(&bot_pts) {
        out.push(env);
    }
    Ok(out)
}
