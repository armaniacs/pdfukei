//! Post-dewarp Layer 1 raster adaptation for Layer 2 pages.

use super::raster::clamp_u8;
use super::{MAX_ANALYSIS_DIM_PX, MAX_RENDER_LONG_SIDE_PX};
use crate::clean::geometry_plan::{Layer1Mode, plan_layer1, should_apply_skew};
use crate::clean::{CleanOptions, NormalizedRect};

/// Apply Layer 1 equivalent geometry (`--deskew`, `--crop-border`, `--unify-margins`,
/// `--content-box`, `--margin-mode`) directly to a post-dewarp RGB buffer.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_post_dewarp_layer1_rgb(
    rgb: &mut Vec<u8>,
    width: &mut u32,
    height: &mut u32,
    disp_w: &mut f64,
    disp_h: &mut f64,
    target_dpi: f64,
    clean: &CleanOptions,
    out_num: usize,
    is_single_kept: bool,
    unified_canvas: Option<(f64, f64)>,
) -> (f64, Option<[f64; 4]>) {
    let w_us = (*width as usize).max(1);
    let h_us = (*height as usize).max(1);
    let (mut ana_gray, ana_w, ana_h) = downscale_rgb_to_analysis_gray(rgb, w_us, h_us);
    let ana_eff_dpi = target_dpi * (ana_w as f64 / w_us as f64);

    let mut skew_deg = 0.0;
    if clean.deskew {
        skew_deg = crate::clean::deskew::detect_skew_deg(&ana_gray, ana_w, ana_h);
        if should_apply_skew(skew_deg) {
            *rgb = rotate_rgb_upright(rgb, w_us, h_us, skew_deg);
            ana_gray = crate::clean::deskew::rotate_gray_upright(&ana_gray, ana_w, ana_h, skew_deg);
        }
    }

    let manual_box = clean
        .page_overrides
        .get(&out_num)
        .and_then(|o| o.content_box);
    let content_box = if let Some(manual) = manual_box {
        manual
    } else if clean.crop_border {
        crate::clean::border::detect_content_box(&ana_gray, ana_w, ana_h, ana_eff_dpi)
    } else {
        crate::clean::geometry_plan::FULL_CONTENT_BOX
    };

    let original_disp_w = *disp_w;
    let original_disp_h = *disp_h;
    let geom = plan_layer1(
        original_disp_w,
        original_disp_h,
        skew_deg,
        content_box,
        clean,
        is_single_kept,
        unified_canvas.unwrap_or((original_disp_w, original_disp_h)),
    );

    // Pixel bounds/rounding are the raster adapter's responsibility; the
    // placement mode, target canvas, scale, and clip decisions come from the
    // shared point-space Layer1Plan.
    let pixel_bounds = |box_rect: NormalizedRect| -> (usize, usize, usize, usize) {
        let px0 = (box_rect.x0 * w_us as f64)
            .floor()
            .clamp(0.0, (w_us - 1) as f64) as usize;
        let px1 = (box_rect.x1 * w_us as f64)
            .ceil()
            .clamp((px0 + 1) as f64, w_us as f64) as usize;
        let py0 = (box_rect.y0 * h_us as f64)
            .floor()
            .clamp(0.0, (h_us - 1) as f64) as usize;
        let py1 = (box_rect.y1 * h_us as f64)
            .ceil()
            .clamp((py0 + 1) as f64, h_us as f64) as usize;
        (px0, py0, px1, py1)
    };

    match geom.mode {
        Layer1Mode::Trim => {
            let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
            let crop_pw = px1 - px0;
            let crop_ph = py1 - py0;
            *rgb = crop_rgb_region(rgb, w_us, px0, py0, crop_pw, crop_ph);
            *width = crop_pw as u32;
            *height = crop_ph as u32;
            *disp_w = geom.out_w;
            *disp_h = geom.out_h;
        }
        Layer1Mode::Unified => {
            let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
            let crop_pw = px1 - px0;
            let crop_ph = py1 - py0;
            let px_per_pt = (h_us as f64) / original_disp_h.max(1e-6);
            let mut cw_f = (geom.out_w * px_per_pt).max(1.0);
            let mut ch_f = (geom.out_h * px_per_pt).max(1.0);
            let long_side = cw_f.max(ch_f);
            if long_side > MAX_RENDER_LONG_SIDE_PX {
                let s = MAX_RENDER_LONG_SIDE_PX / long_side;
                cw_f *= s;
                ch_f *= s;
            }
            let canvas_w = cw_f.round().clamp(1.0, MAX_RENDER_LONG_SIDE_PX) as usize;
            let canvas_h = ch_f.round().clamp(1.0, MAX_RENDER_LONG_SIDE_PX) as usize;
            let drawn_w = ((geom.clip_w) / geom.out_w.max(1e-6) * canvas_w as f64)
                .round()
                .clamp(1.0, canvas_w as f64) as usize;
            let drawn_h = ((geom.clip_h) / geom.out_h.max(1e-6) * canvas_h as f64)
                .round()
                .clamp(1.0, canvas_h as f64) as usize;

            let cropped = crop_rgb_region(rgb, w_us, px0, py0, crop_pw, crop_ph);
            let scaled = resize_rgb_bilinear(&cropped, crop_pw, crop_ph, drawn_w, drawn_h);
            let mut canvas = vec![255u8; canvas_w * canvas_h * 3];
            let ox = (canvas_w - drawn_w) / 2;
            let oy = (canvas_h - drawn_h) / 2;
            for row in 0..drawn_h {
                let src_start = row * drawn_w * 3;
                let dst_start = ((oy + row) * canvas_w + ox) * 3;
                canvas[dst_start..dst_start + drawn_w * 3]
                    .copy_from_slice(&scaled[src_start..src_start + drawn_w * 3]);
            }
            *rgb = canvas;
            *width = canvas_w as u32;
            *height = canvas_h as u32;
            *disp_w = geom.out_w;
            *disp_h = geom.out_h;
        }
        Layer1Mode::ClipOnly => {
            if geom.clip_content {
                let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
                mask_rgb_outside_box_white(rgb, w_us, h_us, px0, py0, px1, py1);
            }
        }
    }

    (
        (geom.skew_deg * 100.0).round() / 100.0,
        Some([
            geom.content_box.x0,
            geom.content_box.y0,
            geom.content_box.x1,
            geom.content_box.y1,
        ]),
    )
}

pub(super) fn downscale_rgb_to_analysis_gray(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> (Vec<f64>, usize, usize) {
    let max_side = width.max(height) as f64;
    let scale = if max_side > MAX_ANALYSIS_DIM_PX {
        MAX_ANALYSIS_DIM_PX / max_side
    } else {
        1.0
    };
    let aw = ((width as f64 * scale).round() as usize).max(1);
    let ah = ((height as f64 * scale).round() as usize).max(1);
    let mut gray = Vec::with_capacity(aw * ah);
    for ay in 0..ah {
        let sy = ((ay as f64 + 0.5) / ah as f64 * height as f64)
            .floor()
            .clamp(0.0, (height - 1) as f64) as usize;
        for ax in 0..aw {
            let sx = ((ax as f64 + 0.5) / aw as f64 * width as f64)
                .floor()
                .clamp(0.0, (width - 1) as f64) as usize;
            let i = (sy * width + sx) * 3;
            gray.push(
                0.299 * f64::from(rgb[i])
                    + 0.587 * f64::from(rgb[i + 1])
                    + 0.114 * f64::from(rgb[i + 2]),
            );
        }
    }
    (gray, aw, ah)
}

pub(super) fn rotate_rgb_upright(
    rgb: &[u8],
    width: usize,
    height: usize,
    skew_deg: f64,
) -> Vec<u8> {
    if skew_deg.abs() < 1e-6 || width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return rgb.to_vec();
    }
    let rad = skew_deg.to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());
    let cx = (width as f64) * 0.5;
    let cy = (height as f64) * 0.5;
    let mut out = vec![255u8; width * height * 3];
    for dy_i in 0..height {
        let dy = (dy_i as f64) - cy;
        for dx_i in 0..width {
            let dx = (dx_i as f64) - cx;
            let sx = dx * cos_a - dy * sin_a + cx;
            let sy = dx * sin_a + dy * cos_a + cy;
            if sx < 0.0 || sy < 0.0 || sx >= (width - 1) as f64 || sy >= (height - 1) as f64 {
                continue;
            }
            let ix = sx.floor() as usize;
            let iy = sy.floor() as usize;
            let fx = sx - (ix as f64);
            let fy = sy - (iy as f64);
            let base = (iy * width + ix) * 3;
            let right = base + 3;
            let down = base + width * 3;
            let diag = down + 3;
            let dst = (dy_i * width + dx_i) * 3;
            for c in 0..3 {
                let p00 = f64::from(rgb[base + c]);
                let p10 = f64::from(rgb[right + c]);
                let p01 = f64::from(rgb[down + c]);
                let p11 = f64::from(rgb[diag + c]);
                let top = p00 + fx * (p10 - p00);
                let bot = p01 + fx * (p11 - p01);
                out[dst + c] = clamp_u8(top + fy * (bot - top));
            }
        }
    }
    out
}

pub(super) fn crop_rgb_region(
    rgb: &[u8],
    src_w: usize,
    px0: usize,
    py0: usize,
    crop_w: usize,
    crop_h: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(crop_w * crop_h * 3);
    for row in 0..crop_h {
        let start = ((py0 + row) * src_w + px0) * 3;
        out.extend_from_slice(&rgb[start..start + crop_w * 3]);
    }
    out
}

pub(super) fn mask_rgb_outside_box_white(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    px0: usize,
    py0: usize,
    px1: usize,
    py1: usize,
) {
    for y in 0..h {
        for x in 0..w {
            if x < px0 || x >= px1 || y < py0 || y >= py1 {
                let i = (y * w + x) * 3;
                rgb[i] = 255;
                rgb[i + 1] = 255;
                rgb[i + 2] = 255;
            }
        }
    }
}

pub(super) fn resize_rgb_bilinear(
    src: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![255u8; dw * dh * 3];
    for dy in 0..dh {
        let sy = ((dy as f64 + 0.5) / dh as f64 * sh as f64 - 0.5).clamp(0.0, (sh - 1) as f64);
        let iy = sy.floor() as usize;
        let iy1 = (iy + 1).min(sh - 1);
        let fy = sy - iy as f64;
        for dx in 0..dw {
            let sx = ((dx as f64 + 0.5) / dw as f64 * sw as f64 - 0.5).clamp(0.0, (sw - 1) as f64);
            let ix = sx.floor() as usize;
            let ix1 = (ix + 1).min(sw - 1);
            let fx = sx - ix as f64;
            let i00 = (iy * sw + ix) * 3;
            let i10 = (iy * sw + ix1) * 3;
            let i01 = (iy1 * sw + ix) * 3;
            let i11 = (iy1 * sw + ix1) * 3;
            let dst = (dy * dw + dx) * 3;
            for c in 0..3 {
                let p00 = f64::from(src[i00 + c]);
                let p10 = f64::from(src[i10 + c]);
                let p01 = f64::from(src[i01 + c]);
                let p11 = f64::from(src[i11 + c]);
                let top = p00 + fx * (p10 - p00);
                let bot = p01 + fx * (p11 - p01);
                out[dst + c] = clamp_u8(top + fy * (bot - top));
            }
        }
    }
    out
}
