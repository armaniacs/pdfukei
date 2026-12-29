//! Post-dewarp Layer 1 raster adaptation for Layer 2 pages.

use super::raster::{clamp_u8, luma_rgb};
use super::{MAX_ANALYSIS_DIM_PX, MAX_RENDER_LONG_SIDE_PX, clamp_long_side_to_pixels};
use crate::clean::geometry_plan::{Layer1Mode, plan_layer1, should_apply_skew};
use crate::clean::resample::{UprightRotation, bilerp4};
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
            let (canvas_w, canvas_h) = clamp_long_side_to_pixels(
                (geom.out_w * px_per_pt).max(1.0),
                (geom.out_h * px_per_pt).max(1.0),
                MAX_RENDER_LONG_SIDE_PX,
            );
            let canvas_w = canvas_w as usize;
            let canvas_h = canvas_h as usize;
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
            gray.push(luma_rgb(
                f64::from(rgb[i]),
                f64::from(rgb[i + 1]),
                f64::from(rgb[i + 2]),
            ));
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
    let rot = UprightRotation::new(width, height, skew_deg);
    let mut out = vec![255u8; width * height * 3];
    for dy_i in 0..height {
        for dx_i in 0..width {
            let Some((ix, iy, fx, fy)) = rot.coords(dx_i, dy_i) else {
                continue;
            };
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
                out[dst + c] = clamp_u8(bilerp4(p00, p10, p01, p11, fx, fy));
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
                out[dst + c] = clamp_u8(bilerp4(p00, p10, p01, p11, fx, fy));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::deskew::rotate_gray_upright;

    /// Deterministic pseudo-random pattern stored as r = g = b, so the output
    /// RGB rotation path and the analysis-gray path sample identical f64
    /// values from the shared kernel.
    fn uniform_channel_pattern(w: usize, h: usize, seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        let mut rgb = Vec::with_capacity(w * h * 3);
        for _ in 0..w * h {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let v = (state >> 33) as u8;
            rgb.extend_from_slice(&[v, v, v]);
        }
        rgb
    }

    #[test]
    fn gray_and_rgb_rotations_pin_shared_kernel_geometry_and_fill() {
        let (w, h) = (53usize, 31usize);
        let rgb = uniform_channel_pattern(w, h, 0x5EED_1234);
        let gray: Vec<f64> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| f64::from(p[0]))
            .collect();

        for skew_deg in [-4.7f64, -2.3, -0.9, 0.9, 1.75, 2.3, 4.7] {
            let rotated_gray = rotate_gray_upright(&gray, w, h, skew_deg);
            let rotated_rgb = rotate_rgb_upright(&rgb, w, h, skew_deg);
            let rot = UprightRotation::new(w, h, skew_deg);
            for dy_i in 0..h {
                for dx_i in 0..w {
                    let i = dy_i * w + dx_i;
                    let pixel = format!("skew={skew_deg} pixel=({dx_i},{dy_i})");
                    match rot.coords(dx_i, dy_i) {
                        None => {
                            assert_eq!(rotated_gray[i], 255.0, "gray fill: {pixel}");
                            assert_eq!(
                                rotated_rgb[i * 3..i * 3 + 3],
                                [255, 255, 255],
                                "rgb fill: {pixel}"
                            );
                        }
                        Some((ix, iy, fx, fy)) => {
                            let idx = iy * w + ix;
                            let expected = bilerp4(
                                gray[idx],
                                gray[idx + 1],
                                gray[idx + w],
                                gray[idx + w + 1],
                                fx,
                                fy,
                            );
                            assert_eq!(
                                rotated_gray[i].to_bits(),
                                expected.to_bits(),
                                "gray bits: {pixel}"
                            );
                            let expected_u8 = clamp_u8(expected);
                            assert_eq!(
                                rotated_rgb[i * 3..i * 3 + 3],
                                [expected_u8, expected_u8, expected_u8],
                                "rgb bytes: {pixel}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rgb_rotation_bytes_equal_clamped_gray_rotation_for_equal_channels() {
        let (w, h) = (53usize, 31usize);
        let rgb = uniform_channel_pattern(w, h, 0xA11CE);
        let gray: Vec<f64> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| f64::from(p[0]))
            .collect();

        for skew_deg in [-4.7f64, -2.3, 0.9, 1.75, 2.3, 4.7] {
            let rotated_gray = rotate_gray_upright(&gray, w, h, skew_deg);
            let rotated_rgb = rotate_rgb_upright(&rgb, w, h, skew_deg);
            for (i, value) in rotated_gray.iter().enumerate() {
                let expected = clamp_u8(*value);
                assert_eq!(
                    rotated_rgb[i * 3..i * 3 + 3],
                    [expected, expected, expected],
                    "skew={skew_deg} pixel={i}"
                );
            }
        }
    }

    #[test]
    fn near_zero_skew_zero_dim_and_undersized_buffers_short_circuit_to_copy() {
        let rgb = vec![7u8; 5 * 4 * 3];
        assert_eq!(rotate_rgb_upright(&rgb, 5, 4, 0.0), rgb);
        assert_eq!(rotate_rgb_upright(&rgb, 5, 4, 1e-7), rgb);
        let gray = vec![7.0f64; 5 * 4];
        assert_eq!(rotate_gray_upright(&gray, 5, 4, 0.0), gray);
        // Zero dimensions keep the legacy empty-copy guard.
        assert_eq!(rotate_gray_upright(&[], 0, 0, 1.0), Vec::<f64>::new());
        assert_eq!(rotate_rgb_upright(&[], 0, 0, 1.0), Vec::<u8>::new());
        // Undersized buffers keep the legacy truncated-copy guard.
        let short_gray = vec![1.0f64; 3];
        assert_eq!(rotate_gray_upright(&short_gray, 5, 4, 1.0), short_gray);
        let short_rgb = vec![2u8; 10];
        assert_eq!(rotate_rgb_upright(&short_rgb, 5, 4, 1.0), short_rgb);
    }

    #[test]
    fn resize_rgb_bilinear_matches_legacy_inline_expression_byte_identically() {
        let (sw, sh) = (11usize, 7usize);
        let src = uniform_channel_pattern(sw, sh, 0xBEEF);
        for (dw, dh) in [(23usize, 13usize), (8usize, 5usize), (1usize, 1usize)] {
            let got = resize_rgb_bilinear(&src, sw, sh, dw, dh);
            assert_eq!(got.len(), dw * dh * 3);
            for dy in 0..dh {
                let sy =
                    ((dy as f64 + 0.5) / dh as f64 * sh as f64 - 0.5).clamp(0.0, (sh - 1) as f64);
                let iy = sy.floor() as usize;
                let iy1 = (iy + 1).min(sh - 1);
                let fy = sy - iy as f64;
                for dx in 0..dw {
                    let sx = ((dx as f64 + 0.5) / dw as f64 * sw as f64 - 0.5)
                        .clamp(0.0, (sw - 1) as f64);
                    let ix = sx.floor() as usize;
                    let ix1 = (ix + 1).min(sw - 1);
                    let fx = sx - ix as f64;
                    for c in 0..3 {
                        let p00 = f64::from(src[(iy * sw + ix) * 3 + c]);
                        let p10 = f64::from(src[(iy * sw + ix1) * 3 + c]);
                        let p01 = f64::from(src[(iy1 * sw + ix) * 3 + c]);
                        let p11 = f64::from(src[(iy1 * sw + ix1) * 3 + c]);
                        let top = p00 + fx * (p10 - p00);
                        let bot = p01 + fx * (p11 - p01);
                        let expected = clamp_u8(top + fy * (bot - top));
                        assert_eq!(
                            got[(dy * dw + dx) * 3 + c],
                            expected,
                            "resize {sw}x{sh}->{dw}x{dh} pixel=({dx},{dy}) ch={c}"
                        );
                    }
                }
            }
        }
        // Same-size request keeps the legacy copy short-circuit.
        assert_eq!(resize_rgb_bilinear(&src, sw, sh, sw, sh), src);
    }
}
