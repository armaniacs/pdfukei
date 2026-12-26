//! Robust curve/envelope fitting helpers and Stage 4 coupled surface fitting.

use crate::Result;

use super::super::{DewarpEstimate, DewarpMesh, DewarpStatus};
use super::curves::CurveSamples;
use super::guard::{
    MAX_RESIDUAL_NORM, MIN_CURVE_SPAN_V, SafetyGuardInput, compute_min_separation,
    compute_opposite_tilt_ratio, flat_estimate, mesh_max_curvature, should_apply_dewarp,
};
use super::ink::median_f64;
use super::{CONTROL_POINTS, EXPAND_SAMPLES};

/// Robustly fit a smooth head/tail envelope across vertical-column endpoints,
/// rejecting indented paragraph starts and short paragraph ends.
pub(super) fn fit_robust_envelope(pts: &[(f64, f64)]) -> Option<CurveSamples> {
    if pts.len() < 5 {
        return None;
    }
    let ridge = if pts.len() < 8 { 5e-4 } else { 1e-4 };
    // First-pass deterministic RANSAC over quadratic fits to isolate the main envelope.
    let n = pts.len();
    let x_lo = pts.first()?.0;
    let x_hi = pts.last()?.0;
    let x_span = x_hi - x_lo;
    if x_span < 0.30 {
        return None;
    }
    let to_t = |x: f64| 2.0 * (x - x_lo) / x_span - 1.0;

    let mut best_inliers: Vec<usize> = Vec::new();
    let stride = if n > 14 { 2 } else { 1 };
    let idx_list: Vec<usize> = (0..n).step_by(stride).collect();
    for a in 0..idx_list.len() {
        for b in (a + 1)..idx_list.len() {
            for c in (b + 1)..idx_list.len() {
                let p0 = pts[idx_list[a]];
                let p1 = pts[idx_list[b]];
                let p2 = pts[idx_list[c]];
                if (p1.0 - p0.0).abs() < 0.04 || (p2.0 - p1.0).abs() < 0.04 {
                    continue;
                }
                let sample = [p0, p1, p2];
                let Some(quad) = fit_quad_3pts(&sample, to_t) else {
                    continue;
                };
                let inliers: Vec<usize> = pts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &(x, y))| {
                        let t = to_t(x);
                        let y_hat = quad[0] + t * (quad[1] + t * quad[2]);
                        ((y - y_hat).abs() <= 0.016).then_some(i)
                    })
                    .collect();
                if inliers.len() > best_inliers.len() {
                    best_inliers = inliers;
                }
            }
        }
    }
    if best_inliers.len() < 5 {
        return None;
    }
    let inlier_pts: Vec<(f64, f64)> = best_inliers.iter().map(|&i| pts[i]).collect();
    let in_span = inlier_pts.last()?.0 - inlier_pts.first()?.0;
    if in_span < 0.35 {
        return None;
    }
    let poly = fit_huber_poly4(&inlier_pts, ridge, 0.012)?;
    let refined: Vec<(f64, f64)> = pts
        .iter()
        .copied()
        .filter(|&(x, y)| (y - poly.eval_clamped_x(x)).abs() <= 0.014)
        .collect();
    if refined.len() < 5 {
        return None;
    }
    Some(refined)
}

fn fit_quad_3pts(sample: &[(f64, f64); 3], to_t: impl Fn(f64) -> f64) -> Option<[f64; 3]> {
    let mut a = [[0.0f64; 3]; 3];
    let mut b = [0.0f64; 3];
    for (i, &(x, y)) in sample.iter().enumerate() {
        let t = to_t(x);
        a[i] = [1.0, t, t * t];
        b[i] = y;
    }
    solve_gauss::<3>(a, b)
}

// ---------------------------------------------------------------------------
// Stage 4: Coupled 10-parameter robust surface fitting & margin expansion
// ---------------------------------------------------------------------------

pub(super) fn fit_and_evaluate_curves(
    curves: &[CurveSamples],
    depth_perception: f64,
) -> Result<DewarpEstimate> {
    let mut x_lo = f64::INFINITY;
    let mut x_hi = f64::NEG_INFINITY;
    let mut mids = Vec::with_capacity(curves.len());
    for c in curves {
        let mut ys = Vec::with_capacity(c.len());
        for &(x, y) in c {
            x_lo = x_lo.min(x);
            x_hi = x_hi.max(x);
            ys.push(y);
        }
        mids.push(median_f64(&mut ys));
    }
    let x_span = x_hi - x_lo;
    if !x_span.is_finite() || x_span < 0.30 {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    let y_min = mids.iter().copied().fold(f64::INFINITY, f64::min);
    let y_max = mids.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let curve_span_v = y_max - y_min;
    if !curve_span_v.is_finite() || curve_span_v < MIN_CURVE_SPAN_V {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    let mut lambdas: Vec<f64> = mids.iter().map(|&y| (y - y_min) / curve_span_v).collect();
    let to_t = |x: f64| 2.0 * (x - x_lo) / x_span - 1.0;

    // 10-parameter coupled model: (1 - lam) * f_top(t) + lam * f_bot(t).
    let d2_pen = poly4_d2_penalty();
    let ridge = 1e-4;
    let mut theta = [0.0f64; 10];
    theta[0] = y_min;
    theta[5] = y_max;

    let mut total_pts = 0usize;
    for c in curves {
        total_pts += c.len();
    }
    if total_pts < 10 {
        return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
    }

    for iter in 0..6 {
        let mut ata = [[0.0f64; 10]; 10];
        let mut atb = [0.0f64; 10];
        for (ci, curve) in curves.iter().enumerate() {
            let lam = lambdas[ci];
            let w_top = 1.0 - lam;
            for &(x, y) in curve {
                let t = to_t(x);
                let phi = poly4_basis(t);
                let y_hat = dot5(&theta[0..5], &phi) * w_top + dot5(&theta[5..10], &phi) * lam;
                let weight = if iter == 0 {
                    1.0
                } else {
                    robust_weight((y - y_hat).abs(), 0.008, iter >= 2)
                };
                if weight <= 0.0 {
                    continue;
                }
                let mut row = [0.0f64; 10];
                for j in 0..5 {
                    row[j] = w_top * phi[j];
                    row[5 + j] = lam * phi[j];
                }
                for r in 0..10 {
                    let wr = weight * row[r];
                    atb[r] += wr * y;
                    for col in r..10 {
                        ata[r][col] += wr * row[col];
                    }
                }
            }
        }
        for r in 0..10 {
            for col in 0..r {
                ata[r][col] = ata[col][r];
            }
        }
        for j in 0..5 {
            ata[j][j] += 1e-6;
            ata[5 + j][5 + j] += 1e-6;
            for k in 0..5 {
                let p = ridge * d2_pen[j][k];
                ata[j][k] += p;
                ata[5 + j][5 + k] += p;
            }
        }
        let Some(next_theta) = solve_gauss::<10>(ata, atb) else {
            return Ok(flat_estimate(DewarpMesh::identity(), 0.0, 0.0, 0.0));
        };
        theta = next_theta;

        // Analytically update each curve's vertical coordinate lambda_c.
        let mut l_min = f64::INFINITY;
        let mut l_max = f64::NEG_INFINITY;
        for (ci, curve) in curves.iter().enumerate() {
            let mut num = 0.0f64;
            let mut den = 0.0f64;
            for &(x, y) in curve {
                let t = to_t(x);
                let phi = poly4_basis(t);
                let tv = dot5(&theta[0..5], &phi);
                let bv = dot5(&theta[5..10], &phi);
                let diff = bv - tv;
                let y_hat = tv + lambdas[ci] * diff;
                let w = robust_weight((y - y_hat).abs(), 0.008, iter >= 2);
                num += w * diff * (y - tv);
                den += w * diff * diff;
            }
            if den > 1e-9 {
                lambdas[ci] = (num / den).clamp(-0.5, 1.5);
            }
            l_min = l_min.min(lambdas[ci]);
            l_max = l_max.max(lambdas[ci]);
        }
        if iter < 5 && (l_max - l_min) > 0.05 {
            let span = l_max - l_min;
            for lam in &mut lambdas {
                *lam = (*lam - l_min) / span;
            }
        }
    }

    let l_min = lambdas.iter().copied().fold(f64::INFINITY, f64::min);
    let l_max = lambdas.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut top_c = [0.0f64; 5];
    let mut bot_c = [0.0f64; 5];
    for j in 0..5 {
        top_c[j] = (1.0 - l_min) * theta[j] + l_min * theta[5 + j];
        bot_c[j] = (1.0 - l_max) * theta[j] + l_max * theta[5 + j];
    }

    // Residual & inlier ratio across all traced points.
    let mut sq_sum = 0.0f64;
    let mut inliers = 0usize;
    for (ci, curve) in curves.iter().enumerate() {
        let lam = lambdas[ci];
        for &(x, y) in curve {
            let phi = poly4_basis(to_t(x));
            let y_hat = (1.0 - lam) * dot5(&theta[0..5], &phi) + lam * dot5(&theta[5..10], &phi);
            let res = (y - y_hat).abs();
            if res <= MAX_RESIDUAL_NORM {
                inliers += 1;
                sq_sum += res * res;
            }
        }
    }
    let inlier_ratio = (inliers as f64) / (total_pts as f64);
    let fit_residual = if inliers > 0 {
        (sq_sum / (inliers as f64)).sqrt()
    } else {
        1.0
    };

    let top_poly = CenteredPoly4 {
        coeffs: top_c,
        x_lo,
        x_hi,
    };
    let bot_poly = CenteredPoly4 {
        coeffs: bot_c,
        x_lo,
        x_hi,
    };

    // PBI-30 Pitfall #2: curvature-preserving margin expansion across [0, 1].
    let mut m_top = f64::INFINITY;
    let mut m_bot = f64::INFINITY;
    for k in 0..=EXPAND_SAMPLES {
        let x = (k as f64) / (EXPAND_SAMPLES as f64);
        let ty = top_poly.eval_extrapolated_damped(x);
        let by = bot_poly.eval_extrapolated_damped(x);
        let hc = by - ty;
        if !hc.is_finite() || hc <= 0.05 {
            return Ok(flat_estimate(
                DewarpMesh::identity(),
                0.0,
                0.0,
                fit_residual,
            ));
        }
        m_top = m_top.min(ty / hc);
        m_bot = m_bot.min((1.0 - by) / hc);
    }
    let m_top = m_top.max(0.0);
    let m_bot = m_bot.max(0.0);

    let mut top_pts = Vec::with_capacity(CONTROL_POINTS);
    let mut bot_pts = Vec::with_capacity(CONTROL_POINTS);
    for i in 0..CONTROL_POINTS {
        let x = (i as f64) / ((CONTROL_POINTS - 1) as f64);
        let ty = top_poly.eval_extrapolated_damped(x);
        let by = bot_poly.eval_extrapolated_damped(x);
        let hc = (by - ty).max(0.05);
        top_pts.push([x, (ty - m_top * hc).clamp(0.0, 1.0)]);
        bot_pts.push([x, (by + m_bot * hc).clamp(0.0, 1.0)]);
    }

    let mesh = DewarpMesh {
        top_pts,
        bottom_pts: bot_pts,
        depth_perception,
    };
    if mesh.validate().is_err() {
        return Ok(flat_estimate(
            DewarpMesh::identity(),
            0.0,
            0.0,
            fit_residual,
        ));
    }

    let sag_ratio = mesh_max_curvature(&mesh);
    let opposite_tilt_ratio = compute_opposite_tilt_ratio(&mesh);
    let min_top_bot_sep = compute_min_separation(&mesh);
    let guard = SafetyGuardInput {
        sag_ratio,
        opposite_tilt_ratio,
        fit_residual,
        inlier_ratio,
        curve_span_v,
        min_top_bot_sep,
    };
    let status = if should_apply_dewarp(&guard) {
        DewarpStatus::Applied
    } else {
        DewarpStatus::FlatSkipped
    };
    Ok(DewarpEstimate {
        status,
        mesh,
        max_curvature: sag_ratio,
        max_tilt: opposite_tilt_ratio,
        fit_residual,
    })
}

// ---------------------------------------------------------------------------
// Polynomial & linear algebra helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub(super) struct CenteredPoly4 {
    coeffs: [f64; 5],
    x_lo: f64,
    x_hi: f64,
}

impl CenteredPoly4 {
    fn to_t(self, x: f64) -> f64 {
        let span = (self.x_hi - self.x_lo).max(1e-6);
        2.0 * (x - self.x_lo) / span - 1.0
    }

    fn eval_t(&self, t: f64) -> f64 {
        let c = &self.coeffs;
        c[0] + t * (c[1] + t * (c[2] + t * (c[3] + t * c[4])))
    }

    fn slope_t(&self, t: f64) -> f64 {
        let c = &self.coeffs;
        c[1] + t * (2.0 * c[2] + t * (3.0 * c[3] + t * 4.0 * c[4]))
    }

    pub(super) fn eval_clamped_x(&self, x: f64) -> f64 {
        let t = self.to_t(x).clamp(-1.05, 1.05);
        self.eval_t(t)
    }

    fn eval_extrapolated_damped(&self, x: f64) -> f64 {
        let span = (self.x_hi - self.x_lo).max(1e-6);
        let t = self.to_t(x);
        if (-1.0..=1.0).contains(&t) {
            return self.eval_t(t);
        }
        let edge_t = if t < -1.0 { -1.0 } else { 1.0 };
        let dt = t - edge_t;
        let dx_per_dt = 0.5 * span;
        let slope_dx = (self.slope_t(edge_t) / dx_per_dt).clamp(-0.6, 0.6);
        let dx = dt * dx_per_dt;
        self.eval_t(edge_t) + slope_dx * dx
    }
}

fn poly4_basis(t: f64) -> [f64; 5] {
    let t2 = t * t;
    [1.0, t, t2, t2 * t, t2 * t2]
}

fn dot5(a: &[f64], b: &[f64; 5]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] + a[4] * b[4]
}

/// Exact integral over `[-1, 1]` of `p''(t) p''(t)^T` for degree-4 monomial basis.
fn poly4_d2_penalty() -> [[f64; 5]; 5] {
    let mut pen = [[0.0f64; 5]; 5];
    // p''(t) = [0, 0, 2, 6t, 12t^2]
    pen[2][2] = 8.0; // int_{-1}^1 4 dt
    pen[2][4] = 16.0; // int_{-1}^1 24 t^2 dt
    pen[4][2] = 16.0;
    pen[3][3] = 24.0; // int_{-1}^1 36 t^2 dt
    pen[4][4] = 57.6; // int_{-1}^1 144 t^4 dt
    pen
}

fn robust_weight(abs_res: f64, delta: f64, tukey_tail: bool) -> f64 {
    if tukey_tail {
        let cutoff = delta * 3.5;
        if abs_res >= cutoff {
            return 0.0;
        }
        let u = abs_res / cutoff;
        let t = 1.0 - u * u;
        t * t
    } else if abs_res <= delta {
        1.0
    } else {
        delta / abs_res
    }
}

pub(super) fn fit_huber_line(pts: &[(f64, f64)], delta: f64) -> Option<(f64, f64)> {
    if pts.len() < 4 {
        return None;
    }
    let mut m = 0.0f64;
    let mut c = pts.iter().map(|&(_, y)| y).sum::<f64>() / (pts.len() as f64);
    for iter in 0..6 {
        let mut ata = [[0.0f64; 2]; 2];
        let mut atb = [0.0f64; 2];
        for &(x, y) in pts {
            let w = if iter == 0 {
                1.0
            } else {
                robust_weight((y - (m * x + c)).abs(), delta, iter >= 3)
            };
            ata[0][0] += w * x * x;
            ata[0][1] += w * x;
            ata[1][1] += w;
            atb[0] += w * x * y;
            atb[1] += w * y;
        }
        ata[1][0] = ata[0][1];
        ata[0][0] += 1e-8;
        ata[1][1] += 1e-8;
        let sol = solve_gauss::<2>(ata, atb)?;
        m = sol[0];
        c = sol[1];
    }
    Some((m, c))
}

pub(super) fn fit_huber_poly4(pts: &[(f64, f64)], ridge: f64, delta: f64) -> Option<CenteredPoly4> {
    if pts.len() < 5 {
        return None;
    }
    let x_lo = pts.iter().map(|&(x, _)| x).fold(f64::INFINITY, f64::min);
    let x_hi = pts
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = x_hi - x_lo;
    if !span.is_finite() || span < 1e-4 {
        return None;
    }
    let d2_pen = poly4_d2_penalty();
    let mut coeffs = [0.0f64; 5];
    coeffs[0] = pts.iter().map(|&(_, y)| y).sum::<f64>() / (pts.len() as f64);

    for iter in 0..6 {
        let mut ata = [[0.0f64; 5]; 5];
        let mut atb = [0.0f64; 5];
        for &(x, y) in pts {
            let t = 2.0 * (x - x_lo) / span - 1.0;
            let phi = poly4_basis(t);
            let w = if iter == 0 {
                1.0
            } else {
                robust_weight((y - dot5(&coeffs, &phi)).abs(), delta, iter >= 3)
            };
            if w <= 0.0 {
                continue;
            }
            for r in 0..5 {
                let wr = w * phi[r];
                atb[r] += wr * y;
                for col in r..5 {
                    ata[r][col] += wr * phi[col];
                }
            }
        }
        for r in 0..5 {
            for col in 0..r {
                ata[r][col] = ata[col][r];
            }
            ata[r][r] += 1e-6;
            for col in 0..5 {
                ata[r][col] += ridge * d2_pen[r][col];
            }
        }
        coeffs = solve_gauss::<5>(ata, atb)?;
    }
    Some(CenteredPoly4 { coeffs, x_lo, x_hi })
}

pub(super) fn poly_stats(poly: &CenteredPoly4, pts: &[(f64, f64)]) -> (f64, usize) {
    let mut sq = 0.0f64;
    let mut inliers = 0usize;
    for &(x, y) in pts {
        let res = (y - poly.eval_clamped_x(x)).abs();
        if res <= MAX_RESIDUAL_NORM {
            inliers += 1;
            sq += res * res;
        }
    }
    let rms = if inliers > 0 {
        (sq / (inliers as f64)).sqrt()
    } else {
        1.0
    };
    (rms, inliers)
}

fn solve_gauss<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let mut piv = col;
        let mut max_v = a[col][col].abs();
        for (row, rvals) in a.iter().enumerate().skip(col + 1) {
            let v = rvals[col].abs();
            if v > max_v {
                max_v = v;
                piv = row;
            }
        }
        if !max_v.is_finite() || max_v < 1e-12 {
            return None;
        }
        if piv != col {
            a.swap(col, piv);
            b.swap(col, piv);
        }
        let denom = a[col][col];
        for slot in &mut a[col][col..] {
            *slot /= denom;
        }
        b[col] /= denom;
        for row in 0..N {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor.abs() > 0.0 {
                for k in col..N {
                    a[row][k] -= factor * a[col][k];
                }
                b[row] -= factor * b[col];
            }
        }
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}
