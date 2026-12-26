use std::sync::atomic::AtomicBool;

use crate::PdfukeiError;
use crate::clean::dewarp::{DEFAULT_DEWARP_DEPTH, DewarpEstimator, DewarpMesh, DewarpStatus};

use super::curves::CurveSamples;
use super::fit::fit_and_evaluate_curves;
use super::guard::{
    MAX_RESIDUAL_NORM, MIN_SAG_RATIO, SafetyGuardInput, compute_opposite_tilt_ratio,
    should_apply_dewarp,
};
use super::{GeometricDewarpEstimator, mesh_max_curvature};

fn draw_dot(gray: &mut [u8], w: usize, h: usize, cx: f64, cy: f64, r: f64, val: u8) {
    let x0 = (cx - r).floor().max(0.0) as usize;
    let x1 = (cx + r).ceil().min((w - 1) as f64) as usize;
    let y0 = (cy - r).floor().max(0.0) as usize;
    let y1 = (cy + r).ceil().min((h - 1) as f64) as usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d2 = (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2);
            if d2 <= r * r {
                let i = y * w + x;
                gray[i] = gray[i].min(val);
            }
        }
    }
}

#[test]
fn safety_guard_boundary_values_and_rigid_skew() {
    let base = SafetyGuardInput {
        sag_ratio: 0.0046,
        opposite_tilt_ratio: 0.0,
        fit_residual: 0.002,
        inlier_ratio: 0.90,
        curve_span_v: 0.60,
        min_top_bot_sep: 0.70,
    };
    assert!(should_apply_dewarp(&base));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        sag_ratio: 0.0044,
        ..base
    }));
    assert!(should_apply_dewarp(&SafetyGuardInput {
        sag_ratio: 0.0,
        opposite_tilt_ratio: 0.016,
        ..base
    }));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        sag_ratio: 0.0,
        opposite_tilt_ratio: 0.014,
        ..base
    }));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        fit_residual: 0.016,
        ..base
    }));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        inlier_ratio: 0.50,
        ..base
    }));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        curve_span_v: 0.19,
        ..base
    }));
    assert!(!should_apply_dewarp(&SafetyGuardInput {
        min_top_bot_sep: 0.29,
        ..base
    }));

    // Rigid 0.8 deg and 3.0 deg skew have zero opposite tilt ratio.
    let skew_mesh = DewarpMesh {
        top_pts: vec![[0.0, 0.05], [0.5, 0.075], [1.0, 0.10]],
        bottom_pts: vec![[0.0, 0.90], [0.5, 0.925], [1.0, 0.95]],
        depth_perception: 2.0,
    };
    assert!(compute_opposite_tilt_ratio(&skew_mesh) < 1e-9);
    assert!(mesh_max_curvature(&skew_mesh) < 1e-9);
}

#[test]
fn dark_surround_trapezoid_and_curl_is_detected_accurately() {
    let (w, h) = (400usize, 560usize);
    let mut gray = vec![35u8; w * h];
    for y in 0..h {
        let yn = y as f64 / h as f64;
        let xl = 0.12 - 0.04 * yn;
        let xr = 0.88 + 0.04 * yn;
        for x in 0..w {
            let xn = x as f64 / w as f64;
            if xn >= xl && xn <= xr {
                let s = (xn - xl) / (xr - xl);
                let yt = 0.09 - 0.03 * (std::f64::consts::PI * s).sin();
                let yb = 0.91 + 0.03 * (std::f64::consts::PI * s).sin();
                if yn >= yt && yn <= yb {
                    gray[y * w + x] = 240;
                }
            }
        }
    }
    let est = GeometricDewarpEstimator::default()
        .estimate(&gray, w, h, None)
        .unwrap();
    assert_eq!(est.status, DewarpStatus::Applied);
    assert!(est.max_curvature > 0.015, "sag={}", est.max_curvature);
    assert!(est.max_tilt > 0.05, "tilt={}", est.max_tilt);
    assert!((est.mesh.top_pts[0][0] - 0.12).abs() < 0.03);
    assert!((est.mesh.top_pts[4][0] - 0.88).abs() < 0.03);
}

#[test]
fn horizontal_curved_text_lines_are_detected_while_flat_is_skipped() {
    let (w, h) = (420usize, 580usize);
    let build = |curl_amp: f64| -> Vec<u8> {
        let mut g = vec![248u8; w * h];
        for line in 0..14 {
            let base_v = 0.10 + (line as f64) * 0.06;
            let y_scale = 2.0 * (base_v - 0.5);
            for x in 36..(w - 36) {
                let u = x as f64 / w as f64;
                if (x / 7) % 3 == 2 {
                    continue;
                }
                let dy = curl_amp * y_scale * (-u / 0.30).exp();
                let cy = (base_v + dy) * h as f64;
                draw_dot(&mut g, w, h, x as f64, cy, 1.6, 30);
            }
        }
        g
    };

    let est = GeometricDewarpEstimator::default();
    let curved = est.estimate(&build(0.06), w, h, None).unwrap();
    assert_eq!(curved.status, DewarpStatus::Applied);
    assert!(curved.max_curvature >= MIN_SAG_RATIO);

    let flat = est.estimate(&build(0.0), w, h, None).unwrap();
    assert_eq!(flat.status, DewarpStatus::FlatSkipped);
}

#[test]
fn vertical_japanese_columns_with_and_without_rules_are_detected() {
    let (w, h) = (420usize, 580usize);
    let build = |with_rules: bool| -> Vec<u8> {
        let mut g = vec![248u8; w * h];
        let arch = |u: f64| 0.06 * (-(1.0 - u) / 0.28).exp();
        if with_rules {
            for x in 32..(w - 32) {
                let u = x as f64 / w as f64;
                let yt = (0.09 - arch(u)) * h as f64;
                let yb = (0.91 + arch(u)) * h as f64;
                draw_dot(&mut g, w, h, x as f64, yt, 1.2, 25);
                draw_dot(&mut g, w, h, x as f64, yb, 1.2, 25);
            }
        }
        for col in 0..14 {
            let u = 0.10 + (col as f64) * 0.062;
            let x = u * w as f64;
            let y_top = (0.14 - arch(u)) * h as f64;
            let y_bot = (0.86 + arch(u)) * h as f64;
            let mut y = y_top;
            let mut k = 0usize;
            while y <= y_bot {
                if k % 3 != 2 {
                    draw_dot(&mut g, w, h, x, y, 2.0, 25);
                }
                y += 5.0;
                k += 1;
            }
        }
        g
    };

    let est = GeometricDewarpEstimator::default();
    for with_rules in [false, true] {
        let res = est.estimate(&build(with_rules), w, h, None).unwrap();
        assert_eq!(
            res.status,
            DewarpStatus::Applied,
            "expected Applied for vertical page (with_rules={with_rules}), got {res:?}"
        );
        assert!(res.max_curvature >= MIN_SAG_RATIO);
    }
}

#[test]
fn blank_gradient_and_cancel_flag_behave_safely() {
    let (w, h) = (320usize, 440usize);
    let mut grad = vec![240u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f64 / w as f64) - 0.5;
            let dy = (y as f64 / h as f64) - 0.5;
            let d = (dx * dx + dy * dy).sqrt();
            grad[y * w + x] = (245.0 - 45.0 * d).clamp(0.0, 255.0) as u8;
        }
    }
    let est = GeometricDewarpEstimator::default();
    let res = est.estimate(&grad, w, h, None).unwrap();
    assert_eq!(res.status, DewarpStatus::FlatSkipped);

    let cancel = AtomicBool::new(true);
    assert!(matches!(
        est.estimate(&grad, w, h, Some(&cancel)),
        Err(PdfukeiError::CleanCancelled)
    ));
}

#[test]
fn outlier_curve_is_rejected_by_robust_surface_fit() {
    let mut curves = Vec::new();
    for line in 0..10 {
        let base = 0.12 + (line as f64) * 0.08;
        let pts: CurveSamples = (0..32)
            .map(|i| {
                let x = 0.08 + 0.84 * (i as f64 / 31.0);
                let y = base + 0.02 * (x - 0.5).powi(2) * (base - 0.5) * 4.0;
                (x, y)
            })
            .collect();
        curves.push(pts);
    }
    // Inject one strongly contradictory curved outlier.
    let outlier: CurveSamples = (0..32)
        .map(|i| {
            let x = 0.08 + 0.84 * (i as f64 / 31.0);
            (x, 0.50 + 0.08 * (std::f64::consts::PI * x).sin())
        })
        .collect();
    curves.push(outlier);

    let res = fit_and_evaluate_curves(&curves, DEFAULT_DEWARP_DEPTH).unwrap();
    assert!(
        res.fit_residual < MAX_RESIDUAL_NORM,
        "outlier should not inflate inlier residual: {}",
        res.fit_residual
    );
}
