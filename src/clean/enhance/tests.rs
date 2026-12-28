use super::filters::*;
use super::raster::*;
use super::*;
use crate::clean::ColorClass;
use crate::clean::protect::FigureProtectionMap;

fn naive_extreme(src: &[f32], radius: usize, take_max: bool) -> Vec<f32> {
    let n = src.len();
    let mut out = vec![0.0f32; n];
    for (i, slot) in out.iter_mut().enumerate() {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius).min(n - 1);
        let mut best = src[lo];
        for &v in &src[lo..=hi] {
            if take_max {
                if v > best {
                    best = v;
                }
            } else if v < best {
                best = v;
            }
        }
        *slot = best;
    }
    out
}

#[test]
fn monotonic_deque_matches_naive_reference_for_min_and_max() {
    let mut src = Vec::new();
    let mut x = 12345u64;
    for i in 0..137 {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let v = ((x >> 33) % 256) as f32 + ((i % 7) as f32) * 3.5;
        src.push(v);
    }
    for radius in [0usize, 1, 2, 3, 5, 11] {
        assert_eq!(
            sliding_extreme_1d(&src, radius, true),
            naive_extreme(&src, radius, true),
            "max mismatch at radius {radius}"
        );
        assert_eq!(
            sliding_extreme_1d(&src, radius, false),
            naive_extreme(&src, radius, false),
            "min mismatch at radius {radius}"
        );
    }
}

#[test]
fn soft_tone_curve_boundaries_at_strength_extremes() {
    // Background reaches pure white at any strength.
    for strength in [0.0, 0.5, 1.0] {
        assert!((soft_tone_curve(255.0, strength) - 255.0).abs() < 1e-9);
    }
    // strength 0.0: no black-point clipping, middle tones preserved.
    assert!((soft_tone_curve(100.0, 0.0) - 102.0).abs() < 1e-6);
    // strength 1.0: black point clips dark pixels and lifts bright midtones.
    assert_eq!(soft_tone_curve(10.0, 1.0), 0.0);
    let lifted = soft_tone_curve(150.0, 1.0);
    assert!(lifted > 160.0 && lifted < 175.0, "lifted={lifted}");
}

#[test]
fn classify_color_uses_chromatic_ratio_threshold() {
    let gray = vec![200u8; 100 * 3];
    assert_eq!(classify_color(&gray), ColorClass::Gray);

    // Isolated noise well below 0.05% stays gray.
    let mut sparse = vec![200u8; 4000 * 3];
    sparse[..3].copy_from_slice(&[220, 20, 20]);
    assert_eq!(classify_color(&sparse), ColorClass::Gray);

    // Clearly chromatic page (red block) is color.
    let mut colored = vec![250u8; 100 * 3];
    for px in colored.as_chunks_mut::<3>().0.iter_mut().take(30) {
        px.copy_from_slice(&[200, 30, 30]);
    }
    assert_eq!(classify_color(&colored), ColorClass::Color);
}

#[test]
fn render_scale_covers_300_and_600_dpi_contract_and_caps_long_side() {
    // 300pt page: 600 DPI is 2500px, safely inside the 4200px cap.
    let norm = 300.0f64;
    assert!((render_scale(300.0, norm) - 300.0f32 / 72.0).abs() < 1e-5);
    assert!((render_scale(600.0, norm) - 600.0f32 / 72.0).abs() < 1e-5);
    assert!((render_scale(900.0, norm) - 600.0f32 / 72.0).abs() < 1e-5);
    assert!((render_scale(72.0, norm) - 1.0).abs() < 1e-5);
    // Pathological huge MediaBox cannot bypass the 4200px long-side cap.
    let huge_pt = 100_000.0f64;
    let s = f64::from(render_scale(300.0, huge_pt));
    assert!(
        huge_pt * s <= 4200.0 + 1e-3,
        "rendered long side exceeds cap: {}",
        huge_pt * s
    );
    let s = f64::from(render_scale(18.0, 1.0e9));
    assert!(1.0e9 * s <= 4200.0 + 1e-3);
}

#[test]
fn effective_target_dpi_suppresses_upscale_and_caps_long_side() {
    // Native 300 DPI caps requested 600 to 345.
    let capped = effective_target_dpi(600.0, Some(300.0), 842.0);
    assert!((capped - 345.0).abs() < 1e-6);
    // Low native DPI (<150) uses requested DPI.
    assert_eq!(effective_target_dpi(300.0, Some(72.0), 595.0), 300.0);
    // Huge page: 4200px long side limit.
    let huge = effective_target_dpi(300.0, None, 4200.0);
    assert!((huge - 72.0).abs() < 1e-6);
}

#[test]
fn rgb_to_luma_handles_gray_and_white() {
    assert_eq!(rgb_to_luma(&[255, 255, 255, 0, 0, 0]), vec![255, 0]);
}

#[test]
fn paper_candidate_fraction_separates_saturated_photo_and_paper() {
    let photo: Vec<u8> = (0..1000)
        .flat_map(|i| {
            let v = (i % 200) as u8;
            [220, 40 + v / 4, 30]
        })
        .collect();
    assert_eq!(paper_candidate_fraction(&photo, 100, 10), 0.0);

    let mut paper = vec![0u8; 100 * 10 * 3];
    for px in paper.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&[225, 225, 225]);
    }
    assert!((paper_candidate_fraction(&paper, 100, 10) - 1.0).abs() < 1e-9);
}

#[test]
fn whiten_preserves_large_red_block_against_vignette() {
    let (w, h) = (240usize, 320usize);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let fx = x as f64 / (w - 1) as f64 - 0.5;
            let fy = y as f64 / (h - 1) as f64 - 0.5;
            let r = ((fx * fx + fy * fy).sqrt() / std::f64::consts::FRAC_1_SQRT_2).min(1.0);
            let illum = (235.0 - 75.0 * r).round() as u8;
            let (px, py) = (x as f64 / w as f64, y as f64 / h as f64);
            let (rr, gg, bb) = if (0.12..0.30).contains(&px) && (0.08..0.22).contains(&py) {
                (205, 30, 30)
            } else {
                (illum, illum, illum)
            };
            let idx = (y * w + x) * 3;
            rgb[idx] = rr;
            rgb[idx + 1] = gg;
            rgb[idx + 2] = bb;
        }
    }
    whiten_rgb_in_place(&mut rgb, w, h, 0.5);
    let idx = (45 * w + 50) * 3;
    let (red_r, red_g) = (i32::from(rgb[idx]), i32::from(rgb[idx + 1]));
    assert!(
        red_r > red_g + 80,
        "large red block must keep its hue: r={red_r}, g={red_g}"
    );
    assert_eq!(&rgb[..3], &[255, 255, 255], "vignetted corner must whiten");
    assert_eq!(classify_color(&rgb), ColorClass::Color);
}

#[test]
fn bilinear_sample_clamps_edges_and_matches_map_center() {
    let map = vec![10.0f32, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0];
    let (w8, h8) = (3, 3);
    assert!((sample_bilinear(&map, w8, h8, 12, 12) - 52.5).abs() < 1e-4);
    assert!((sample_bilinear(&map, w8, h8, 0, 0) - 10.0).abs() < 1e-6);
    assert!((sample_bilinear(&map, w8, h8, 400, 400) - 90.0).abs() < 1e-6);
}

fn set_gray(rgb: &mut [u8], w: usize, x: usize, y: usize, v: u8) {
    let base = (y * w + x) * 3;
    rgb[base] = v;
    rgb[base + 1] = v;
    rgb[base + 2] = v;
}

#[test]
fn sauvola_uniform_background_is_not_marked_dark() {
    let (w, h) = (100usize, 80usize);
    let rgb = vec![235u8; w * h * 3];
    let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
    assert!(
        dark.iter().all(|&d| !d),
        "uniform paper must never be binarized as dark ink"
    );
}

#[test]
fn sauvola_low_luminance_vignette_does_not_blacken_dark_paper() {
    let (w, h) = (160usize, 120usize);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let v = (100.0 + 140.0 * (x as f64 / (w - 1) as f64)).round() as u8;
            set_gray(&mut rgb, w, x, y, v);
        }
    }
    // Uniform dark-paper corner region (~100-120) must stay light.
    let flat = sauvola_dark_mask(&rgb, w, h, 300.0);
    for &(x, y) in &[(2, 2), (10, 10), (20, 60), (5, 110)] {
        assert!(
            !flat[y * w + x],
            "dark vignette paper must stay light at ({x},{y})"
        );
    }
    // Add a dark text bar; it must be detected while dark corners remain light.
    for y in 50..56 {
        for x in 60..100 {
            set_gray(&mut rgb, w, x, y, 25);
        }
    }
    let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
    for y in 51..55 {
        for x in 65..95 {
            assert!(dark[y * w + x], "text must be dark at ({x},{y})");
        }
    }
    for &(x, y) in &[(2, 2), (10, 10), (20, 60), (5, 110)] {
        assert!(
            !dark[y * w + x],
            "dark vignette paper must stay light with text at ({x},{y})"
        );
    }
}

#[test]
fn sauvola_preserves_dark_text_under_illumination_gradient() {
    let (w, h) = (160usize, 120usize);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let v = (140.0 + 100.0 * (x as f64 / (w - 1) as f64)).round() as u8;
            set_gray(&mut rgb, w, x, y, v);
        }
    }
    for y in 30..36 {
        for x in 40..120 {
            set_gray(&mut rgb, w, x, y, 25);
        }
    }
    // Also add a thick dark stroke to verify interiors do not hollow out.
    for y in 60..80 {
        for x in 20..60 {
            set_gray(&mut rgb, w, x, y, 25);
        }
    }
    let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
    for y in 31..35 {
        for x in 45..115 {
            assert!(dark[y * w + x], "text stroke must be dark at ({x},{y})");
        }
    }
    for y in 65..75 {
        for x in 30..50 {
            assert!(
                dark[y * w + x],
                "thick dark stroke interior must stay dark at ({x},{y})"
            );
        }
    }
    for (x, y) in [(5, 5), (155, 5), (5, 115), (155, 115), (80, 90)] {
        assert!(!dark[y * w + x], "paper must stay light at ({x},{y})");
    }
}

#[test]
fn despeckle_removes_isolated_dust_but_protects_punctuation_near_strokes() {
    let (w, h) = (120usize, 80usize);
    let mut rgb = vec![235u8; w * h * 3];
    // Isolated 2x2 dust speck.
    for y in 10..12 {
        for x in 10..12 {
            set_gray(&mut rgb, w, x, y, 20);
        }
    }
    // Text stroke at x=60..62, y=20..60.
    for y in 20..60 {
        for x in 60..62 {
            set_gray(&mut rgb, w, x, y, 20);
        }
    }
    // Punctuation / dakuten-like 2x2 dot 4px away from the stroke edge.
    for y in 30..32 {
        for x in 55..57 {
            set_gray(&mut rgb, w, x, y, 20);
        }
    }
    despeckle_rgb_in_place(&mut rgb, w, h, 300.0);

    for y in 10..12 {
        for x in 10..12 {
            let base = (y * w + x) * 3;
            assert_eq!(
                &rgb[base..base + 3],
                &[255, 255, 255],
                "isolated dust speck must be whitened"
            );
        }
    }
    for y in 30..32 {
        for x in 55..57 {
            let base = (y * w + x) * 3;
            assert!(
                rgb[base] < 100,
                "punctuation dot near stroke must be kept at ({x},{y})"
            );
        }
    }
    let stroke_base = (40 * w + 60) * 3;
    assert!(rgb[stroke_base] < 100, "text stroke must be kept");
}
#[test]
fn repair_large_foreground_skips_ordinary_paper_and_handles_boundaries() {
    // Uniform paper: zero surface-fit iterations.
    let uniform = vec![220.0f32; 20 * 15];
    let (out, iterations) = repair_large_foreground_with_iterations(&uniform, 20, 15);
    assert_eq!(iterations, 0);
    assert_eq!(out, uniform);

    // Smooth vignette (min = 160, high = 235 -> 0.68 > 0.60): zero iterations.
    let mut vignette = vec![0.0f32; 20 * 15];
    for y in 0..15 {
        for x in 0..20 {
            vignette[y * 20 + x] = 160.0 + 75.0 * (x as f32 / 19.0);
        }
    }
    let (out, iterations) = repair_large_foreground_with_iterations(&vignette, 20, 15);
    assert_eq!(iterations, 0, "smooth paper must skip surface fit");
    assert_eq!(out, vignette);

    // Large dark foreground block (8x5 cells): repair runs and lifts it.
    let mut foreground = vec![220.0f32; 20 * 15];
    for y in 5..10 {
        for x in 6..14 {
            foreground[y * 20 + x] = 60.0;
        }
    }
    assert!(needs_surface_repair(&foreground, 20, 15));
    let (out, iterations) = repair_large_foreground_with_iterations(&foreground, 20, 15);
    assert!(
        iterations > 0,
        "large foreground must trigger surface repair"
    );
    assert!(
        out[7 * 20 + 10] > 150.0,
        "foreground cell must be repaired toward paper, got {}",
        out[7 * 20 + 10]
    );

    // Empty / 1x1 / NaN boundary inputs stay finite and panic-free.
    let (out, iterations) = repair_large_foreground_with_iterations(&[], 0, 0);
    assert!(out.is_empty() && iterations == 0);
    let (out, iterations) = repair_large_foreground_with_iterations(&[123.0], 1, 1);
    assert_eq!(out, vec![123.0]);
    assert_eq!(iterations, 0);
    let (out, iterations) =
        repair_large_foreground_with_iterations(&[f32::NAN, 200.0, 200.0, 200.0], 2, 2);
    assert_eq!(iterations, 0);
    assert!(out.iter().all(|v| v.is_finite()));
}

fn pixel_luma(rgb: &[u8], idx: usize) -> f64 {
    0.299 * f64::from(rgb[idx]) + 0.587 * f64::from(rgb[idx + 1]) + 0.114 * f64::from(rgb[idx + 2])
}

fn hue_deg(r: f64, g: f64, b: f64) -> f64 {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if delta <= 1e-9 {
        return 0.0;
    }
    let h = if (max - r).abs() < 1e-9 {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() < 1e-9 {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (h + 360.0) % 360.0
}

fn hue_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

/// Background with 4px horizontal ink bars every 24 rows (thin enough for
/// the illumination closing to treat them as foreground).
fn synthetic_scan(w: usize, h: usize, bg: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 3;
            let px = if y % 24 < 4 { ink } else { bg };
            rgb[idx..idx + 3].copy_from_slice(&px);
        }
    }
    rgb
}

fn ink_region_lumas(rgb: &[u8], w: usize, h: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for y in 0..h {
        if (1..3).contains(&(y % 24)) {
            for x in 0..w {
                out.push(pixel_luma(rgb, (y * w + x) * 3));
            }
        }
    }
    out
}

fn background_region_lumas(rgb: &[u8], w: usize, h: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for y in 0..h {
        if (12..20).contains(&(y % 24)) {
            for x in 0..w {
                out.push(pixel_luma(rgb, (y * w + x) * 3));
            }
        }
    }
    out
}

fn percentile(mut values: Vec<f64>, p: f64) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((p / 100.0) * values.len() as f64) as usize;
    values[idx.min(values.len() - 1)]
}

#[test]
fn ink_black_point_is_low_percentile_and_capped() {
    let mut hist = [0u64; 256];
    hist[140] = 10;
    hist[255] = 990;
    assert_eq!(estimate_ink_black_point(&hist), 140);

    // No ink evidence at all: the cap keeps paper noise from becoming ink.
    let mut bright = [0u64; 256];
    bright[255] = 1000;
    assert_eq!(estimate_ink_black_point(&bright), INK_BLACK_POINT_CAP as u8);

    assert_eq!(estimate_ink_black_point(&[0u64; 256]), 0);
}

#[test]
fn ink_tone_curve_is_identity_at_zero_strength_monotone_and_pins_endpoints() {
    for y in [0.0, 17.0, 80.0, 140.0, 255.0] {
        for black in [0.0, 20.0, 140.0, 255.0] {
            assert_eq!(ink_tone_curve(y, black, 0.0), y);
        }
    }
    for black in [0.0, 20.0, 64.0, 100.0, 140.0, 160.0, 200.0, 255.0] {
        for strength in [0.0, 0.25, 0.5, 1.0] {
            assert!(ink_tone_curve(0.0, black, strength).abs() < 1e-9);
            assert!((ink_tone_curve(255.0, black, strength) - 255.0).abs() < 1e-9);
            let mut prev = ink_tone_curve(0.0, black, strength);
            for y in 1..=255 {
                let v = ink_tone_curve(f64::from(y), black, strength);
                assert!(
                    v >= prev - 1e-9,
                    "curve must be monotone: black={black} strength={strength} y={y}"
                );
                prev = v;
            }
        }
    }
}

#[test]
fn ink_tone_curve_leaves_already_dark_ink_untouched_and_scales_with_strength() {
    for y in 0..=255 {
        assert_eq!(ink_tone_curve(f64::from(y), 20.0, 1.0), f64::from(y));
    }
    let weak = ink_tone_curve(140.0, 140.0, 0.25);
    let strong = ink_tone_curve(140.0, 140.0, 1.0);
    assert!(strong < weak, "strong={strong} weak={weak}");
}

#[test]
fn darken_ink_lowers_thin_ink_and_normalizes_paper() {
    let (w, h) = (240usize, 320usize);
    let mut rgb = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
    let outcome = darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
    assert!(outcome.applied);
    assert!(
        (130..=160).contains(&outcome.black_point),
        "black point {}",
        outcome.black_point
    );
    let ink = percentile(ink_region_lumas(&rgb, w, h), 5.0);
    assert!(ink <= 60.0, "ink 5th percentile {ink} must be <= 60");
    let bg = percentile(background_region_lumas(&rgb, w, h), 50.0);
    assert!(bg >= 250.0, "background {bg} must be >= 250");
}

#[test]
fn darken_ink_preserves_hue_and_stays_gray_for_gray_input() {
    let (w, h) = (240usize, 320usize);
    let mut rgb = synthetic_scan(w, h, [245, 245, 245], [205, 30, 30]);
    let before_hue = {
        let idx = (97 * w + 10) * 3;
        hue_deg(
            f64::from(rgb[idx]),
            f64::from(rgb[idx + 1]),
            f64::from(rgb[idx + 2]),
        )
    };
    darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
    let idx = (97 * w + 10) * 3;
    let (r, g, b) = (
        f64::from(rgb[idx]),
        f64::from(rgb[idx + 1]),
        f64::from(rgb[idx + 2]),
    );
    assert!(
        hue_diff(hue_deg(r, g, b), before_hue) <= 5.0,
        "red hue drifted: before={before_hue} after={}",
        hue_deg(r, g, b)
    );
    assert!(r > g && r > b, "red must stay red: {r},{g},{b}");

    let mut gray = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
    darken_ink_rgb_in_place(&mut gray, w, h, 1.0);
    for px in gray.as_chunks::<3>().0 {
        assert_eq!(px[0], px[1], "gray input must stay gray");
        assert_eq!(px[1], px[2], "gray input must stay gray");
    }
}

#[test]
fn darken_ink_is_noop_for_already_dark_pages_and_zero_strength() {
    let (w, h) = (240usize, 320usize);
    let original = synthetic_scan(w, h, [255, 255, 255], [20, 20, 20]);
    let mut rgb = original.clone();
    let outcome = darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
    assert!(!outcome.applied, "dark ink must not be corrected");
    assert_eq!(rgb, original);

    let mut thin = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
    let before = thin.clone();
    let outcome = darken_ink_rgb_in_place(&mut thin, w, h, 0.0);
    assert!(!outcome.applied);
    assert_eq!(thin, before, "strength 0 must be identity");
}

#[test]
fn protected_black_point_skips_sparse_and_tracks_non_paper_pixels() {
    let mut hist = [0u64; 256];
    hist[83] = 20;
    hist[140] = 80;
    assert_eq!(
        estimate_protected_ink_black_point(&hist, 10_000, 100),
        Some(83)
    );
    assert_eq!(estimate_protected_ink_black_point(&hist, 10_000, 10), None);
    assert_eq!(estimate_protected_ink_black_point(&hist, 0, 0), None);
}

#[test]
fn whiten_with_protection_preserves_high_luma_yellow_and_endpoints() {
    let (w, h) = (100usize, 100usize);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let px = if x < 50 {
                [245, 220, 40]
            } else {
                [244, 240, 234]
            };
            rgb[i..i + 3].copy_from_slice(&px);
        }
    }
    let empty = FigureProtectionMap::empty();
    whiten_rgb_in_place_with_protection(&mut rgb, w, h, 1.0, &empty);
    let y_idx = (50 * w + 25) * 3;
    let yellow = [rgb[y_idx], rgb[y_idx + 1], rgb[y_idx + 2]];
    let yellow_chr =
        yellow[0].max(yellow[1]).max(yellow[2]) - yellow[0].min(yellow[1]).min(yellow[2]);
    assert!(yellow_chr >= 180, "yellow lost chroma: {yellow:?}");
    let p_idx = (50 * w + 75) * 3;
    assert_eq!(
        [rgb[p_idx], rgb[p_idx + 1], rgb[p_idx + 2]],
        [255, 255, 255]
    );

    // Full protection map (p = 1.0) is exact identity under W1 whiten and darken_ink.
    let orig = synthetic_scan(w, h, [228, 228, 228], [140, 140, 140]);
    let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
    let mut w_buf = orig.clone();
    whiten_rgb_in_place_with_protection(&mut w_buf, w, h, 1.0, &full);
    assert_eq!(w_buf, orig);
    let mut d_buf = orig.clone();
    let outcome = darken_ink_rgb_in_place_with_protection(&mut d_buf, w, h, 1.0, &full);
    assert!(!outcome.applied);
    assert_eq!(d_buf, orig);
}

#[test]
fn ink_tone_curve_broad_gamma_soft_tail_and_knee_comparison() {
    // Pinned constants.
    assert_eq!(INK_PAPER_FLOOR, 236.0);
    assert_eq!(INK_SOFT_TAIL_START, 210.0);
    assert_eq!(INK_GAMMA_MAX, 5.0);

    // Endpoints and identity conditions.
    assert_eq!(ink_tone_curve(0.0, 120.0, 0.8), 0.0);
    assert_eq!(ink_tone_curve(255.0, 120.0, 0.8), 255.0);
    for y in 0..=255 {
        let yf = f64::from(y);
        assert_eq!(ink_tone_curve(yf, 120.0, 0.0), yf);
        for bp in [0.0, 20.0, 32.0] {
            assert_eq!(ink_tone_curve(yf, bp, 1.0), yf);
        }
    }

    // Monotone non-decreasing over the whole range.
    let mut prev = ink_tone_curve(0.0, 120.0, 0.8);
    for y in 1..=255 {
        let v = ink_tone_curve(f64::from(y), 120.0, 0.8);
        assert!(v >= prev - 1e-9, "curve dropped at y={y}: {v} < {prev}");
        prev = v;
    }

    // Old knee model for comparison.
    let old_knee = |y: f64| -> f64 {
        let amount = (0.8 * ink_correction_trust(120.0)).clamp(0.0, 1.0);
        let target = 120.0 * (1.0 - amount);
        let knee = (120.0_f64 + 48.0).min(255.0);
        if y >= knee {
            y
        } else if y <= 120.0 {
            (y * target / 120.0).clamp(0.0, 255.0)
        } else {
            let t = (y - 120.0) / (knee - 120.0);
            (target + t * (knee - target)).clamp(0.0, 255.0)
        }
    };
    let mut new_sum = 0.0;
    let mut old_sum = 0.0;
    for y in 155..=230 {
        let yf = f64::from(y);
        new_sum += ink_tone_curve(yf, 120.0, 0.8);
        old_sum += old_knee(yf);
    }
    assert!(
        new_sum < old_sum - 20.0 * 76.0,
        "broad gamma must clearly darken the 155..230 band versus the old knee: new={new_sum} old={old_sum}"
    );

    // Soft attenuation tail [210..236]: effect fades to zero at the floor.
    assert_eq!(ink_tone_curve(INK_PAPER_FLOOR, 120.0, 0.8), INK_PAPER_FLOOR);
    for y in [236.0, 240.0, 255.0] {
        assert_eq!(ink_tone_curve(y, 120.0, 0.8), y);
    }
    let d210 = 210.0 - ink_tone_curve(210.0, 120.0, 0.8);
    let d220 = 220.0 - ink_tone_curve(220.0, 120.0, 0.8);
    let d230 = 230.0 - ink_tone_curve(230.0, 120.0, 0.8);
    assert!(
        d210 > d220 && d220 > d230 && d230 > 0.0,
        "soft tail must decay monotonically: d210={d210} d220={d220} d230={d230}"
    );
}

#[test]
fn box_mean_separable_f32_matches_naive_reference_and_handles_boundaries() {
    fn naive_box_mean(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(h - 1);
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(w - 1);
                let mut sum = 0.0f64;
                let mut count = 0usize;
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        sum += f64::from(src[yy * w + xx]);
                        count += 1;
                    }
                }
                out[y * w + x] = (sum / count as f64) as f32;
            }
        }
        out
    }

    let (w, h) = (13usize, 9usize);
    let mut src = vec![0.0f32; w * h];
    let mut x = 0x1234_5678_9abc_def0u64;
    for v in &mut src {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *v = ((x >> 33) % 1000) as f32 / 3.0;
    }
    let actual = box_mean_separable_f32(&src, w, h, 1);
    let expected = naive_box_mean(&src, w, h, 1);
    assert_eq!(actual.len(), expected.len());
    for (i, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (a - e).abs() < 1e-4,
            "box mean mismatch at {i}: actual={a} expected={e}"
        );
    }

    for (bw, bh) in [(1usize, 1usize), (1, 9), (9, 1)] {
        let small: Vec<f32> = (0..bw * bh).map(|i| i as f32 * 1.5).collect();
        let a = box_mean_separable_f32(&small, bw, bh, 1);
        let e = naive_box_mean(&small, bw, bh, 1);
        assert_eq!(a.len(), e.len());
        for i in 0..a.len() {
            assert!((a[i] - e[i]).abs() < 1e-4, "boundary mismatch at {i}");
        }
    }
    assert!(box_mean_separable_f32(&[], 0, 0, 1).is_empty());
}

#[test]
fn chroma_ink_weight_preserves_neutral_ink_and_suppresses_saturated_marks() {
    assert_eq!(chroma_ink_weight(200.0, 200.0, 200.0), 1.0);
    assert_eq!(chroma_ink_weight(200.0, 185.0, 180.0), 1.0);
    let mid = chroma_ink_weight(200.0, 170.0, 170.0);
    assert!((mid - 26.0 / 36.0).abs() < 1e-9);
    assert!((chroma_ink_weight(240.0, 150.0, 60.0) - 0.15).abs() < 1e-9);
    assert!((chroma_ink_weight(70.0, 140.0, 225.0) - 0.15).abs() < 1e-9);
}

#[test]
fn integrated_whiten_darken_is_gray_exact_and_falls_back_for_dark_pages() {
    let (w, h) = (240usize, 320usize);
    let mut gray = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
    let outcome = whiten_and_darken_ink_rgb_in_place(&mut gray, w, h, 0.5, 0.8);
    assert!(outcome.applied);
    for px in gray.as_chunks::<3>().0 {
        assert_eq!(px[0], px[1], "gray input must stay exact gray");
        assert_eq!(px[1], px[2], "gray input must stay exact gray");
    }

    let original = synthetic_scan(w, h, [255, 255, 255], [20, 20, 20]);
    let mut expected = original.clone();
    whiten_rgb_in_place(&mut expected, w, h, 0.5);
    let mut actual = original;
    let outcome = whiten_and_darken_ink_rgb_in_place(&mut actual, w, h, 0.5, 0.8);
    assert!(!outcome.applied);
    assert!(outcome.black_point <= 32);
    assert_eq!(
        actual, expected,
        "dark pages must fall back to legacy whitening when --whiten is on"
    );
}

#[test]
fn integrated_whiten_darken_skips_fully_protected_photo() {
    let (w, h) = (100usize, 80usize);
    let original = synthetic_scan(w, h, [228, 228, 228], [140, 140, 140]);
    let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
    let mut rgb = original.clone();
    let outcome =
        whiten_and_darken_ink_rgb_in_place_with_protection(&mut rgb, w, h, 0.5, 1.0, &full);
    assert!(!outcome.applied);
    assert_eq!(rgb, original, "fully protected photo must be untouched");
}

#[test]
fn integrated_whiten_darken_chroma_gate_keeps_color_and_darkens_gray() {
    let (w, h) = (160usize, 120usize);
    let mut rgb = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
    for y in 8..22 {
        for x in 40..54 {
            let idx = (y * w + x) * 3;
            rgb[idx..idx + 3].copy_from_slice(&[240, 150, 60]);
        }
    }
    let orig_luma = 0.299 * 240.0 + 0.587 * 150.0 + 0.114 * 60.0;
    let outcome = whiten_and_darken_ink_rgb_in_place(&mut rgb, w, h, 0.5, 0.8);
    assert!(outcome.applied);

    let gray_idx = (w + 10) * 3;
    let gray_luma = pixel_luma(&rgb, gray_idx);
    assert!(gray_luma <= 100.0, "gray ink must darken, got {gray_luma}");

    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for y in 10..20 {
        for x in 42..52 {
            let idx = (y * w + x) * 3;
            for c in 0..3 {
                sum[c] += f64::from(rgb[idx + c]);
            }
            n += 1.0;
        }
    }
    let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
    let after_luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let before_hue = hue_deg(240.0, 150.0, 60.0);
    let after_hue = hue_deg(r, g, b);
    assert!(
        hue_diff(before_hue, after_hue) <= 5.0,
        "mark hue drifted: before={before_hue} after={after_hue} ({r},{g},{b})"
    );
    assert!(
        after_luma >= 0.70 * orig_luma,
        "mark darkened too far: before={orig_luma} after={after_luma}"
    );
    let after_chroma = r.max(g).max(b) - r.min(g).min(b);
    assert!(
        after_chroma >= 0.65 * 180.0,
        "mark lost chroma: {after_chroma} ({r},{g},{b})"
    );
}

fn gaussian_kernel(sigma: f64) -> Vec<f64> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i32;
    let mut k: Vec<f64> = (-radius..=radius)
        .map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f64 = k.iter().sum();
    for v in &mut k {
        *v /= total;
    }
    k
}

fn blurred_horizontal_line_rgb(
    w: usize,
    h: usize,
    paper: f64,
    ink: f64,
    line_px: usize,
    sigma: f64,
) -> Vec<u8> {
    let kernel = gaussian_kernel(sigma);
    let radius = ((kernel.len() - 1) / 2) as i32;
    let cy = (h / 2) as i32;
    let start = cy - (line_px as i32 / 2);
    let end = start + line_px as i32;
    let mut line_alpha = vec![0.0f64; h];
    for (y, a) in line_alpha.iter_mut().enumerate() {
        let yi = y as i32;
        if yi >= start && yi < end {
            *a = 1.0;
        }
    }
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        let mut alpha = 0.0;
        for (ki, &kv) in kernel.iter().enumerate() {
            let sy = y as i32 + ki as i32 - radius;
            if sy >= 0 && sy < h as i32 {
                alpha += kv * line_alpha[sy as usize];
            }
        }
        let v = (paper - (paper - ink) * alpha).round().clamp(0.0, 255.0) as u8;
        for x in 0..w {
            let idx = (y * w + x) * 3;
            rgb[idx] = v;
            rgb[idx + 1] = v;
            rgb[idx + 2] = v;
        }
    }
    rgb
}

#[test]
fn enhance_text_guards_noop_and_protection_identity() {
    let mut empty = Vec::new();
    enhance_text_rgb_in_place(&mut empty, 6, 0, 0.5, None);
    assert!(empty.is_empty());
    let mut short = vec![10u8; 5];
    enhance_text_rgb_in_place(&mut short, 4, 4, 0.5, None);
    assert_eq!(short, vec![10u8; 5]);

    let (w, h) = (24usize, 16usize);
    let base = blurred_horizontal_line_rgb(w, h, 245.0, 140.0, 2, 1.2);
    let mut zero = base.clone();
    enhance_text_rgb_in_place(&mut zero, w, h, 0.0, None);
    assert_eq!(zero, base, "strength 0.0 must be exact identity");
    let mut nan = base.clone();
    enhance_text_rgb_in_place(&mut nan, w, h, f64::NAN, None);
    assert_eq!(nan, base, "non-finite strength must be a safe no-op");

    let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
    let mut protected = base.clone();
    enhance_text_rgb_in_place(&mut protected, w, h, 1.0, Some(&full));
    assert_eq!(protected, base, "p=1 protection must be exact identity");

    let mut black = vec![0u8; w * h * 3];
    enhance_text_rgb_in_place(&mut black, w, h, 1.0, None);
    assert!(black.iter().all(|&v| v == 0), "luma < 1e-6 guard");
}

#[test]
fn enhance_text_profile_is_monotonic_and_never_haloes_above_paper() {
    let (w, h) = (96usize, 40usize);
    let base = blurred_horizontal_line_rgb(w, h, 245.0, 140.0, 2, 1.2);
    let mut cores = Vec::new();
    let mut grads = Vec::new();
    let mut widths = Vec::new();
    let input_paper_max = base.iter().copied().max().unwrap();
    for strength in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let mut out = base.clone();
        enhance_text_rgb_in_place(&mut out, w, h, strength, None);
        let mut prof = Vec::with_capacity(h);
        for y in 0..h {
            let mut sum = 0.0;
            for x in 12..w - 12 {
                sum += pixel_luma(&out, (y * w + x) * 3);
            }
            prof.push(sum / (w - 24) as f64);
        }
        let cy = h / 2;
        let core = prof[cy - 2..=cy + 2]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let grad = prof
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f64::max);
        let ci = prof
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        let paper = prof[..6].iter().sum::<f64>() / 6.0;
        let contrast = paper - core;
        let width = if contrast > 1.0 && ci > 4 {
            let mut i90 = None;
            let mut i10 = None;
            for d in 0..=ci {
                let dark = (paper - prof[ci - d]) / contrast;
                if i90.is_none() && dark <= 0.9 {
                    i90 = Some(d);
                }
                if i10.is_none() && dark <= 0.1 {
                    i10 = Some(d);
                    break;
                }
            }
            match (i90, i10) {
                (Some(a), Some(b)) => (b - a) as f64,
                _ => 0.0,
            }
        } else {
            0.0
        };
        cores.push(core);
        grads.push(grad);
        widths.push(width);
        // No new white halo above the paper background (245 in this fixture).
        assert!(
            out.iter().copied().max().unwrap() <= input_paper_max,
            "enhance must not exceed paper background at strength {strength}"
        );
    }
    for pair in cores.windows(2) {
        assert!(
            pair[1] <= pair[0] + 1e-9,
            "core luma must be monotone non-increasing: {cores:?}"
        );
    }
    for pair in grads.windows(2) {
        assert!(
            pair[1] >= pair[0] - 1e-9,
            "edge gradient must be monotone non-decreasing: {grads:?}"
        );
    }
    assert!(cores[2] < cores[0] - 2.0, "2px line must darken: {cores:?}");
    assert!(
        grads[2] > grads[0] * 1.05,
        "gradient must improve: {grads:?}"
    );
    assert!(
        widths[4] <= widths[0] + 1e-9,
        "width must not grow: {widths:?}"
    );
}

#[test]
fn enhance_text_1px_faint_line_darkens_without_non_monotonic_floor() {
    for (ink, sigma) in [(100.0, 1.8), (190.0, 1.5)] {
        let (w, h) = (96usize, 40usize);
        let base = blurred_horizontal_line_rgb(w, h, 245.0, ink, 1, sigma);
        let cy = h / 2;
        let luma_of = |rgb: &[u8]| -> Vec<f64> {
            (0..h)
                .map(|y| {
                    let mut sum = 0.0;
                    for x in 12..w - 12 {
                        sum += pixel_luma(rgb, (y * w + x) * 3);
                    }
                    sum / (w - 24) as f64
                })
                .collect()
        };
        let base_prof = luma_of(&base);
        let base_core = base_prof[cy - 2..=cy + 2]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let mut prev = base_core;
        for strength in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let mut out = base.clone();
            enhance_text_rgb_in_place(&mut out, w, h, strength, None);
            let prof = luma_of(&out);
            let core = prof[cy - 2..=cy + 2]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            assert!(
                core <= prev + 1e-9,
                "strength {strength} must not brighten a 1px line core (ink={ink}, sigma={sigma}): prev={prev} core={core}"
            );
            prev = core;
        }
        let mut half = base.clone();
        enhance_text_rgb_in_place(&mut half, w, h, 0.5, None);
        let half_prof = luma_of(&half);
        let half_core = half_prof[cy - 2..=cy + 2]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        if ink <= 150.0 {
            assert!(
                half_core < base_core - 0.5,
                "1px line must darken at strength 0.5 (ink={ink}, sigma={sigma}): base={base_core} after={half_core}"
            );
        } else {
            assert!(
                half_core <= base_core + 1e-9,
                "faint 1px line must not brighten at strength 0.5 (ink={ink}): base={base_core} after={half_core}"
            );
        }
    }
}

#[test]
fn enhance_text_gray_exact_noise_bounded_and_color_hue_preserved() {
    let (w, h) = (64usize, 48usize);
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut paper_pixels = Vec::new();
    let mut noisy = vec![0u8; w * h * 3];
    for i in 0..w * h {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let noise = ((seed >> 33) % 21) as f64 - 10.0; // [-10, +10], sigma ~6
        let noise = noise * 0.2; // ~1.2 std
        let v = (245.0 + noise).round().clamp(0.0, 255.0) as u8;
        paper_pixels.push(f64::from(v));
        noisy[i * 3..i * 3 + 3].copy_from_slice(&[v, v, v]);
    }
    let mean_in = paper_pixels.iter().sum::<f64>() / paper_pixels.len() as f64;
    let var_in = paper_pixels
        .iter()
        .map(|v| (v - mean_in).powi(2))
        .sum::<f64>()
        / paper_pixels.len() as f64;
    let mut out = noisy.clone();
    enhance_text_rgb_in_place(&mut out, w, h, 1.0, None);
    for px in out.as_chunks::<3>().0 {
        assert_eq!(px[0], px[1], "gray input must stay exact gray");
        assert_eq!(px[1], px[2], "gray input must stay exact gray");
    }
    let mean_out = out.iter().map(|&v| f64::from(v)).sum::<f64>() / out.len() as f64;
    let var_out = out
        .iter()
        .map(|&v| (f64::from(v) - mean_out).powi(2))
        .sum::<f64>()
        / out.len() as f64;
    assert!(
        (mean_out - mean_in).abs() <= 2.0,
        "paper mean drifted: in={mean_in} out={mean_out}"
    );
    assert!(
        var_out.sqrt() <= var_in.sqrt() * 1.05,
        "paper noise std grew >5%: in={} out={}",
        var_in.sqrt(),
        var_out.sqrt()
    );

    // Colored patch: preserved hue and bounded change.
    let mut color = vec![245u8; w * h * 3];
    for y in 16..32 {
        for x in 20..44 {
            let idx = (y * w + x) * 3;
            color[idx..idx + 3].copy_from_slice(&[240, 150, 60]);
        }
    }
    let mut color_out = color.clone();
    enhance_text_rgb_in_place(&mut color_out, w, h, 0.5, None);
    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for y in 18..30 {
        for x in 22..42 {
            let idx = (y * w + x) * 3;
            for c in 0..3 {
                sum[c] += f64::from(color_out[idx + c]);
            }
            n += 1.0;
        }
    }
    let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
    assert!(
        hue_diff(hue_deg(240.0, 150.0, 60.0), hue_deg(r, g, b)) <= 5.0,
        "colored mark hue drifted: ({r},{g},{b})"
    );
}

#[test]
fn super_res_input_dpi_budget_halves_output_and_caps_long_side() {
    // Default 300 DPI output on A4 portrait (842 pt): targets 150 DPI input (~1754 px).
    let a4_dpi = effective_super_res_input_dpi(300.0, None, 842.0);
    assert!((a4_dpi - 150.0).abs() < 1e-9, "got {a4_dpi}");

    // Low native DPI clamps upward scaling to native * 1.15 (floored at 36 DPI).
    let native_100 = effective_super_res_input_dpi(300.0, Some(100.0), 842.0);
    assert!((native_100 - 115.0).abs() < 1e-9, "got {native_100}");
    let native_20 = effective_super_res_input_dpi(300.0, Some(20.0), 842.0);
    assert!((native_20 - 36.0).abs() < 1e-9, "got {native_20}");

    // Huge page caps input long side at 2100 px (so 2x output stays <= 4200 px).
    let huge = effective_super_res_input_dpi(600.0, None, 2000.0);
    let expected_cap = MAX_SUPER_RES_INPUT_LONG_SIDE_PX / 2000.0 * 72.0;
    assert!((huge - expected_cap).abs() < 1e-9, "got {huge}");
    let scale = render_scale_with_max_long_side(huge, 2000.0, MAX_SUPER_RES_INPUT_LONG_SIDE_PX);
    assert!((f64::from(scale) * 2000.0) <= MAX_SUPER_RES_INPUT_LONG_SIDE_PX + 1e-3);
}

// --- Layer 2 job/session behavior pin (added before refactor) ---

fn layer2_golden_doc() -> lopdf::Document {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = b"q 0.95 g 0 0 72 72 re f Q\nq 0.2 g 10 10 20 20 re f Q\n".to_vec();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 72.into(), 72.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc
}

fn layer2_golden_layout() -> crate::splitter::OutputPageLayout {
    crate::splitter::OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: crate::geometry::PdfRect::new(0.0, 0.0, 72.0, 72.0),
        rotation: crate::geometry::Rotation::Deg0,
    }
}

fn layer2_first_image_sha(doc: &lopdf::Document) -> String {
    use sha2::{Digest, Sha256};
    let page_id = *doc.get_pages().values().next().unwrap();
    let page_dict = doc.get_dictionary(page_id).unwrap();
    let resources = match page_dict.get(b"Resources").unwrap() {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        lopdf::Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    let (_, first_ref) = xobjects.iter().next().unwrap();
    let stream = doc
        .get_object(first_ref.as_reference().unwrap())
        .unwrap()
        .as_stream()
        .unwrap();
    let digest = Sha256::digest(&stream.content);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn golden_layer2_whiten_darken_output_and_report_pin() {
    let mut doc = layer2_golden_doc();
    let mut layout = vec![layer2_golden_layout()];
    let clean = CleanOptions {
        whiten: true,
        whiten_strength: 0.7,
        darken_ink: true,
        ink_strength: 0.6,
        dpi: 72.0,
        ..Default::default()
    };
    let single_kept = vec![true];
    let resolved_dewarp = std::collections::BTreeMap::new();
    let progress = std::cell::RefCell::new(Vec::new());
    let cb = |done: usize, total: usize| progress.borrow_mut().push((done, total));
    let report = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout,
        &clean,
        &single_kept,
        &resolved_dewarp,
        None,
        None,
        Some(&cb),
    )
    .unwrap();
    assert_eq!(*progress.borrow(), vec![(1, 1)]);
    assert_eq!(
        layer2_first_image_sha(&doc),
        "a9c4344e8b3380c7cb61b3159dea69e3577d82eb719bc2dea692608881507142"
    );
    assert_eq!(
        serde_json::to_string(&report.summary.to_json()).unwrap(),
        "{\"layer1_enabled\":false,\"layer2_enabled\":true,\"pages\":[{\"content_box\":null,\"detected_color_space\":\"gray\",\"effective_clean_mode\":\"gray\",\"figure_protected_ratio\":0.0741,\"ink_applied\":true,\"ink_black_point\":54,\"output_page_number\":1,\"skew_deg\":0.0,\"skipped_reason\":null,\"source_input_page\":1}]}"
    );
    assert_eq!(report.warnings, Vec::<String>::new());
    assert_eq!(
        layout[0].crop_box,
        crate::geometry::PdfRect::new(0.0, 0.0, 72.0, 72.0)
    );
    assert_eq!(layout[0].rotation, crate::geometry::Rotation::Deg0);
}

#[test]
fn golden_layer2_preview_output_matches_production_pin() {
    let mut doc = layer2_golden_doc();
    let mut layout = vec![layer2_golden_layout()];
    let clean = CleanOptions {
        whiten: true,
        whiten_strength: 0.7,
        darken_ink: true,
        ink_strength: 0.6,
        dpi: 72.0,
        ..Default::default()
    };
    let single_kept = vec![true];
    let resolved_dewarp = std::collections::BTreeMap::new();
    apply_layer2_preview_pages_with_progress(
        &mut doc,
        &mut layout,
        &[0],
        &single_kept,
        &clean,
        &resolved_dewarp,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        layer2_first_image_sha(&doc),
        "a9c4344e8b3380c7cb61b3159dea69e3577d82eb719bc2dea692608881507142"
    );
}

#[test]
fn layer2_render_plan_pins_dpi_bounds_and_super_res_branch() {
    // Non-super-res branch matches effective_target_dpi + long-side cap.
    let plain = Layer2RenderPlan::compute(300.0, Some(300.0), 842.0, false);
    assert_eq!(plain.max_in_long_side, MAX_RENDER_LONG_SIDE_PX);
    assert!((plain.target_dpi - 300.0).abs() < 1e-9);
    assert!((f64::from(plain.render_scale) - 300.0 / 72.0).abs() < 1e-5);

    // Native DPI threshold is inclusive at 150 and strict below it.
    let at_threshold = Layer2RenderPlan::compute(600.0, Some(150.0), 100.0, false);
    assert!((at_threshold.target_dpi - 172.5).abs() < 1e-9);
    assert!((f64::from(at_threshold.render_scale) - 172.5 / 72.0).abs() < 1e-5);
    let below_threshold = Layer2RenderPlan::compute(600.0, Some(149.999), 100.0, false);
    assert!((below_threshold.target_dpi - 600.0).abs() < 1e-9);
    assert!((f64::from(below_threshold.render_scale) - 600.0 / 72.0).abs() < 1e-5);

    // Lower/upper DPI bounds: floor 18 DPI (base scale 0.25), cap 600 DPI scale.
    let floor = Layer2RenderPlan::compute(1.0, None, 100.0, false);
    assert_eq!(floor.target_dpi, 18.0);
    assert_eq!(floor.render_scale, 0.25);
    let ceiling = Layer2RenderPlan::compute(1000.0, None, 100.0, false);
    assert!((ceiling.target_dpi - 1000.0).abs() < 1e-9);
    assert!((f64::from(ceiling.render_scale) - 600.0 / 72.0).abs() < 1e-5);

    // Long-side cap and zero/NaN page dimensions.
    let huge = Layer2RenderPlan::compute(300.0, None, 4200.0, false);
    assert!((huge.target_dpi - 72.0).abs() < 1e-9);
    assert!((f64::from(huge.render_scale) - 1.0).abs() < 1e-6);
    let zero = Layer2RenderPlan::compute(300.0, None, 0.0, false);
    assert!((zero.target_dpi - 300.0).abs() < 1e-9);
    assert!((f64::from(zero.render_scale) - 300.0 / 72.0).abs() < 1e-5);
    let nan = Layer2RenderPlan::compute(300.0, None, f64::NAN, false);
    assert!((nan.target_dpi - 300.0).abs() < 1e-9);
    assert!((f64::from(nan.render_scale) - 300.0 / 72.0).abs() < 1e-5);

    // Super-res branch halves requested DPI, floors at 36, and caps input to 2100px.
    let sr = Layer2RenderPlan::compute(300.0, None, 842.0, true);
    assert_eq!(sr.max_in_long_side, MAX_SUPER_RES_INPUT_LONG_SIDE_PX);
    assert!((sr.target_dpi - 150.0).abs() < 1e-9);
    assert!((f64::from(sr.render_scale) - 150.0 / 72.0).abs() < 1e-5);

    let sr_native = Layer2RenderPlan::compute(300.0, Some(100.0), 842.0, true);
    assert!((sr_native.target_dpi - 115.0).abs() < 1e-9);
    let sr_floor = Layer2RenderPlan::compute(300.0, Some(20.0), 842.0, true);
    assert!((sr_floor.target_dpi - 36.0).abs() < 1e-9);
    assert!((f64::from(sr_floor.render_scale) - 0.5).abs() < 1e-5);
    // Zero/non-positive native DPI falls through to requested half-DPI.
    let sr_zero = Layer2RenderPlan::compute(300.0, Some(0.0), 842.0, true);
    assert!((sr_zero.target_dpi - 150.0).abs() < 1e-9);

    let sr_huge = Layer2RenderPlan::compute(600.0, None, 2000.0, true);
    let expected = MAX_SUPER_RES_INPUT_LONG_SIDE_PX / 2000.0 * 72.0;
    assert!((sr_huge.target_dpi - expected).abs() < 1e-9);
    let expected_scale =
        render_scale_with_max_long_side(expected, 2000.0, MAX_SUPER_RES_INPUT_LONG_SIDE_PX);
    assert_eq!(sr_huge.render_scale, expected_scale);
    assert!((f64::from(sr_huge.render_scale) * 2000.0) <= MAX_SUPER_RES_INPUT_LONG_SIDE_PX + 1e-3);
}

#[test]
fn layer2_prevalidation_errors_pin_variants_messages_and_cancel_order() {
    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicBool;

    let mut doc = layer2_golden_doc();
    let mut layout = vec![layer2_golden_layout()];
    let clean = CleanOptions {
        whiten: true,
        ..Default::default()
    };
    let empty = BTreeMap::new();
    let single = [true];

    // Preview rejects out-of-range indices before touching the document.
    let err = apply_layer2_preview_pages_with_progress(
        &mut doc,
        &mut layout,
        &[1],
        &single,
        &clean,
        &empty,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PageOutOfRange { page: 2, total: 1 }),
        "{err:?}"
    );
    assert_eq!(err.to_string(), "Page 2 out of range (total 1)");

    // Empty preview indices short-circuit to Ok even with mismatched layout.
    let mut empty_layout: Vec<crate::splitter::OutputPageLayout> = Vec::new();
    apply_layer2_preview_pages_with_progress(
        &mut doc,
        &mut empty_layout,
        &[],
        &[],
        &clean,
        &empty,
        None,
        None,
    )
    .unwrap();

    // Page count mismatch.
    let layout_two = vec![
        layer2_golden_layout(),
        crate::splitter::OutputPageLayout {
            output_page_number: 2,
            source_input_page: 2,
            ..layer2_golden_layout()
        },
    ];
    let mut layout_two_mut = layout_two.clone();
    let err = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout_two_mut,
        &clean,
        &[true, true],
        &empty,
        None,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        matches!(&err, PdfukeiError::PdfStructure(msg) if msg == "Layer 2 page count mismatch (doc=1, layout=2)"),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "Layer 2 page count mismatch (doc=1, layout=2)"
    );

    // Single-page flag count mismatch.
    let err = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout,
        &clean,
        &[],
        &empty,
        None,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        matches!(&err, PdfukeiError::PdfStructure(msg) if msg == "Layer 2 single-page flag count mismatch (flags=0, layout=1)"),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "Layer 2 single-page flag count mismatch (flags=0, layout=1)"
    );

    // Cancellation is checked before structural page-count validation.
    let cancelled = AtomicBool::new(true);
    let mut layout_two_mut = layout_two;
    let err = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout_two_mut,
        &clean,
        &[],
        &empty,
        Some(&cancelled),
        None,
        None,
    )
    .unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");
    assert_eq!(err.to_string(), "Scan cleanup was cancelled");
}

#[test]
fn layer2_skip_fast_path_avoids_super_res_backend_resolution() {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    let mut doc = layer2_golden_doc();
    let page_id = *doc.get_pages().values().next().unwrap();
    doc.get_dictionary_mut(page_id)
        .unwrap()
        .set("Annots", lopdf::Object::Array(vec![lopdf::Object::Null]));
    let mut layout = vec![layer2_golden_layout()];
    let clean = CleanOptions {
        super_res: true,
        super_res_model_dir: Some(PathBuf::from(
            "/nonexistent/pdfukei-layer2-fast-path-model-dir",
        )),
        ..Default::default()
    };
    let report = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout,
        &clean,
        &[true],
        &BTreeMap::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(report.summary.layer2_enabled);
    assert_eq!(report.summary.pages.len(), 1);
    assert_eq!(
        report.summary.pages[0].skipped_reason,
        Some(CleanSkipReason::Annotations)
    );
    assert_eq!(
        report.warnings,
        vec![
            "Warning: output page 1 (from input page 1) contains /Annots; skipped background whitening"
                .to_string()
        ]
    );
}

#[test]
fn layer2_pass_through_fast_path_preserves_doc_and_layout() {
    use std::collections::BTreeMap;

    let mut doc = layer2_golden_doc();
    let mut layout = vec![layer2_golden_layout()];
    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        2,
        crate::clean::PageCleanOverride {
            mode: Some(crate::clean::PageCleanModeOverride::Gray),
            ..Default::default()
        },
    );
    let clean = CleanOptions {
        page_overrides,
        ..Default::default()
    };
    let mut before = Vec::new();
    doc.save_to(&mut before).unwrap();
    let report = apply_layer2_whiten_with_super_res(
        &mut doc,
        &mut layout,
        &clean,
        &[true],
        &BTreeMap::new(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(report.summary.pages.len(), 1);
    assert_eq!(report.summary.pages[0].skipped_reason, None);
    assert_eq!(report.summary.pages[0].detected_color_space, None);
    assert_eq!(report.warnings, Vec::<String>::new());
    assert_eq!(layout[0], layer2_golden_layout());
    let mut after = Vec::new();
    doc.save_to(&mut after).unwrap();
    assert_eq!(
        before, after,
        "pass-through fast path must not touch the PDF"
    );
}

#[test]
fn integrated_enhance_dark_gain_scale_recovers_on_noop_and_ramps_smoothly() {
    let bp = |black_point, applied| {
        Some(InkContrastOutcome {
            black_point,
            applied,
        })
    };
    assert_eq!(integrated_enhance_dark_gain_scale(None, 0.5), 1.0);
    assert_eq!(integrated_enhance_dark_gain_scale(bp(20, false), 0.5), 1.0);
    assert_eq!(integrated_enhance_dark_gain_scale(bp(140, false), 0.0), 1.0);
    assert_eq!(integrated_enhance_dark_gain_scale(bp(32, true), 1.0), 1.0);

    // Just above INK_BLACK_POINT_FLOOR (32), dark gain decays smoothly instead
    // of dropping abruptly to 0.
    let bp33 = integrated_enhance_dark_gain_scale(bp(33, true), 0.5);
    assert!(bp33 > 0.95 && bp33 < 1.0, "bp33={bp33}");
    let bp56 = integrated_enhance_dark_gain_scale(bp(56, true), 0.5);
    assert!((bp56 - 0.5).abs() < 1e-9, "bp56={bp56}");
    assert_eq!(integrated_enhance_dark_gain_scale(bp(80, true), 0.5), 0.0);
    assert_eq!(integrated_enhance_dark_gain_scale(bp(128, true), 0.5), 0.0);

    // Non-finite or negative strengths safely keep full dark gain.
    assert_eq!(
        integrated_enhance_dark_gain_scale(bp(128, true), f64::NAN),
        1.0
    );
    assert_eq!(integrated_enhance_dark_gain_scale(bp(128, true), -0.5), 1.0);

    // Monotonically non-increasing and bounded to [0.0, 1.0].
    let mut prev = 1.0;
    for black_point in 0..=160u8 {
        let scale = integrated_enhance_dark_gain_scale(bp(black_point, true), 0.5);
        assert!(
            (0.0..=1.0).contains(&scale),
            "out of bounds at {black_point}: {scale}"
        );
        assert!(
            scale <= prev + 1e-12,
            "not monotone at {black_point}: {scale} > {prev}"
        );
        prev = scale;
    }
}
