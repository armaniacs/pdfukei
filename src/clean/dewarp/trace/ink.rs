//! Image statistics and Stage 2 adaptive local ink binarization.

use std::sync::atomic::AtomicBool;

use crate::Result;

use super::guard::check_cancel;

pub(super) fn u8_stddev(vals: &[u8]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut sq = 0.0f64;
    for &v in vals {
        let f = f64::from(v);
        sum += f;
        sq += f * f;
    }
    let n = vals.len() as f64;
    let mean = sum / n;
    (sq / n - mean * mean).max(0.0).sqrt()
}

pub(super) fn median_u8(mut vals: Vec<u8>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mid = vals.len() / 2;
    vals.select_nth_unstable(mid);
    f64::from(vals[mid])
}

pub(super) fn percentile_u8(mut vals: Vec<u8>, frac: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let idx = ((vals.len() - 1) as f64 * frac.clamp(0.0, 1.0)).round() as usize;
    vals.select_nth_unstable(idx);
    f64::from(vals[idx])
}

pub(super) fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mid = vals.len() / 2;
    vals.select_nth_unstable_by(mid, f64::total_cmp);
    vals[mid]
}

// ---------------------------------------------------------------------------
// Stage 2: Adaptive local ink binarization
// ---------------------------------------------------------------------------

pub(super) fn adaptive_ink_mask(
    gray: &[u8],
    width: usize,
    height: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<bool>> {
    let stride = width + 1;
    let mut integral = vec![0u64; stride * (height + 1)];
    for y in 0..height {
        let mut row_sum = 0u64;
        let src = &gray[y * width..(y + 1) * width];
        let prev = y * stride;
        let curr = (y + 1) * stride;
        for x in 0..width {
            row_sum += u64::from(src[x]);
            integral[curr + x + 1] = integral[prev + x + 1] + row_sum;
        }
    }
    let radius = ((width.min(height) as f64) * 0.025)
        .round()
        .clamp(11.0, 35.0) as usize;
    let mut ink = vec![false; width * height];
    for y in 0..height {
        if y.is_multiple_of(64) {
            check_cancel(cancel)?;
        }
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(height);
        let dy = (y1 - y0) as u64;
        let row_top = y0 * stride;
        let row_bot = y1 * stride;
        let g_row = y * width;
        for x in 0..width {
            let px = gray[g_row + x];
            if px >= 215 {
                continue;
            }
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(width);
            let sum = integral[row_bot + x1] + integral[row_top + x0]
                - integral[row_bot + x0]
                - integral[row_top + x1];
            let count = dy * ((x1 - x0) as u64);
            let local_mean = (sum as f64) / (count as f64);
            if f64::from(px) < local_mean - 18.0 {
                ink[g_row + x] = true;
            }
        }
    }
    Ok(ink)
}
