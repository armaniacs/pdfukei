//! Cylindrical + projective page surface mathematical model.
//!
//! Combines natural cubic splines for top/bottom boundaries, a 4-corner planar
//! homography for vertical perspective foreshortening, and a 256-entry arc-length
//! lookup table for horizontal curl un-compression.

use std::cmp::Ordering;

use crate::{PdfukeiError, Result};

use super::DewarpMesh;

const ARC_LUT_STEPS: usize = 256;
const CROSS_CHECK_SAMPLES: usize = 64;

/// Natural cubic spline over strictly increasing `x` knots.
#[derive(Debug, Clone)]
pub struct NaturalCubicSpline {
    xs: Vec<f64>,
    ys: Vec<f64>,
    b: Vec<f64>,
    c: Vec<f64>,
    d: Vec<f64>,
}

impl NaturalCubicSpline {
    /// Fit a natural cubic spline (`S''(x_0) = S''(x_n) = 0`) through `[x, y]` points.
    pub fn fit(pts: &[[f64; 2]]) -> Result<Self> {
        if pts.len() < 2 {
            return Err(PdfukeiError::InvalidDewarpMeshSpec(
                "spline requires at least 2 points".to_string(),
            ));
        }
        let mut xs = Vec::with_capacity(pts.len());
        let mut ys = Vec::with_capacity(pts.len());
        for &[x, y] in pts {
            if !x.is_finite() || !y.is_finite() {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(
                    "non-finite spline coordinate".to_string(),
                ));
            }
            if let Some(&prev) = xs.last()
                && x <= prev + 1e-9
            {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(format!(
                    "spline x coordinates must be strictly increasing: {prev} -> {x}"
                )));
            }
            xs.push(x);
            ys.push(y);
        }
        let n = xs.len() - 1;
        if n == 1 {
            let slope = (ys[1] - ys[0]) / (xs[1] - xs[0]);
            return Ok(Self {
                xs,
                ys,
                b: vec![slope],
                c: vec![0.0],
                d: vec![0.0],
            });
        }

        let mut h = vec![0.0; n];
        for i in 0..n {
            h[i] = xs[i + 1] - xs[i];
        }
        let mut alpha = vec![0.0; n];
        for i in 1..n {
            alpha[i] = 3.0 * ((ys[i + 1] - ys[i]) / h[i] - (ys[i] - ys[i - 1]) / h[i - 1]);
        }

        let mut l = vec![1.0; n + 1];
        let mut mu = vec![0.0; n + 1];
        let mut z = vec![0.0; n + 1];
        for i in 1..n {
            l[i] = 2.0 * (xs[i + 1] - xs[i - 1]) - h[i - 1] * mu[i - 1];
            mu[i] = h[i] / l[i];
            z[i] = (alpha[i] - h[i - 1] * z[i - 1]) / l[i];
        }

        let mut c = vec![0.0; n + 1];
        let mut b = vec![0.0; n];
        let mut d = vec![0.0; n];
        for j in (0..n).rev() {
            c[j] = z[j] - mu[j] * c[j + 1];
            b[j] = (ys[j + 1] - ys[j]) / h[j] - h[j] * (c[j + 1] + 2.0 * c[j]) / 3.0;
            d[j] = (c[j + 1] - c[j]) / (3.0 * h[j]);
        }
        c.truncate(n);
        Ok(Self { xs, ys, b, c, d })
    }

    /// Evaluate the spline (or linear tangent extrapolation outside `[x_0, x_n]`).
    pub fn eval(&self, x: f64) -> f64 {
        let last = self.xs.len() - 1;
        if x <= self.xs[0] {
            let dx = x - self.xs[0];
            return self.ys[0] + self.b[0] * dx;
        }
        if x >= self.xs[last] {
            let dx = x - self.xs[last];
            let seg = last - 1;
            let h = self.xs[last] - self.xs[seg];
            let end_slope = self.b[seg] + 2.0 * self.c[seg] * h + 3.0 * self.d[seg] * h * h;
            return self.ys[last] + end_slope * dx;
        }
        let idx = match self
            .xs
            .binary_search_by(|v| v.partial_cmp(&x).unwrap_or(Ordering::Equal))
        {
            Ok(i) => i.min(last - 1),
            Err(i) => (i - 1).min(last - 1),
        };
        let dx = x - self.xs[idx];
        self.ys[idx] + dx * (self.b[idx] + dx * (self.c[idx] + dx * self.d[idx]))
    }
}

/// 3x3 planar homography mapping `[0, 1]^2` to quadrilateral `(tl, tr, br, bl)`.
#[derive(Debug, Clone, Copy)]
pub struct Homography {
    m: [f64; 9],
}

impl Homography {
    /// Solve the 4-corner DLT system via partial-pivoted Gaussian elimination.
    pub fn unit_square_to_quad(
        tl: [f64; 2],
        tr: [f64; 2],
        br: [f64; 2],
        bl: [f64; 2],
    ) -> Result<Self> {
        let src = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let dst = [tl, tr, br, bl];
        let mut a = [[0.0f64; 9]; 8];
        for (i, (&[u, v], &[x, y])) in src.iter().zip(dst.iter()).enumerate() {
            let r0 = i * 2;
            let r1 = i * 2 + 1;
            a[r0] = [u, v, 1.0, 0.0, 0.0, 0.0, -x * u, -x * v, x];
            a[r1] = [0.0, 0.0, 0.0, u, v, 1.0, -y * u, -y * v, y];
        }
        for col in 0..8 {
            let mut piv = col;
            let mut max_val = a[col][col].abs();
            for (row, rvals) in a.iter().enumerate().skip(col + 1) {
                let val = rvals[col].abs();
                if val > max_val {
                    max_val = val;
                    piv = row;
                }
            }
            if max_val < 1e-12 {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(
                    "degenerate quad corners for perspective mapping".to_string(),
                ));
            }
            if piv != col {
                a.swap(col, piv);
            }
            let denom = a[col][col];
            for val in a[col].iter_mut().skip(col) {
                *val /= denom;
            }
            for row in 0..8 {
                if row != col {
                    let factor = a[row][col];
                    if factor.abs() > 0.0 {
                        for k in col..9 {
                            a[row][k] -= factor * a[col][k];
                        }
                    }
                }
            }
        }
        let m = [
            a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
        ];
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            if m[6] * u + m[7] * v + m[8] <= 1e-3 {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(
                    "projective singularity inside mesh quad".to_string(),
                ));
            }
        }
        Ok(Self { m })
    }

    /// Map flat `(u, v)` coordinates to projected coordinates `(x, y)`.
    pub fn apply(&self, u: f64, v: f64) -> (f64, f64) {
        let w = self.m[6] * u + self.m[7] * v + self.m[8];
        if w.abs() < 1e-12 {
            return (u, v);
        }
        let x = (self.m[0] * u + self.m[1] * v + self.m[2]) / w;
        let y = (self.m[3] * u + self.m[4] * v + self.m[5]) / w;
        (x, y)
    }
}

/// Precomputed cylindrical surface + projective dewarping map.
#[derive(Debug, Clone)]
pub struct CylindricalDewarpModel {
    top_spline: NaturalCubicSpline,
    bottom_spline: NaturalCubicSpline,
    homography: Homography,
    arc_lut: Vec<f64>,
    /// Estimated flat page width-to-height aspect ratio after unrolling.
    pub out_aspect_wh: f64,
}

impl CylindricalDewarpModel {
    /// Construct and validate a cylindrical surface dewarping model for an image of `src_w x src_h`.
    pub fn new(mesh: &DewarpMesh, src_w: u32, src_h: u32) -> Result<Self> {
        super::validate_dewarp_depth(mesh.depth_perception)?;
        let top_spline = NaturalCubicSpline::fit(&mesh.top_pts)?;
        let bottom_spline = NaturalCubicSpline::fit(&mesh.bottom_pts)?;

        let tl = *mesh.top_pts.first().ok_or_else(|| {
            PdfukeiError::InvalidDewarpMeshSpec("missing top control points".to_string())
        })?;
        let tr = *mesh.top_pts.last().ok_or_else(|| {
            PdfukeiError::InvalidDewarpMeshSpec("missing top control points".to_string())
        })?;
        let bl = *mesh.bottom_pts.first().ok_or_else(|| {
            PdfukeiError::InvalidDewarpMeshSpec("missing bottom control points".to_string())
        })?;
        let br = *mesh.bottom_pts.last().ok_or_else(|| {
            PdfukeiError::InvalidDewarpMeshSpec("missing bottom control points".to_string())
        })?;

        for k in 0..=CROSS_CHECK_SAMPLES {
            let s = (k as f64) / (CROSS_CHECK_SAMPLES as f64);
            let tx = tl[0] + s * (tr[0] - tl[0]);
            let bx = bl[0] + s * (br[0] - bl[0]);
            if bottom_spline.eval(bx) <= top_spline.eval(tx) + 0.02 {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(
                    "top and bottom curves cross or leave insufficient height".to_string(),
                ));
            }
        }

        let homography = Homography::unit_square_to_quad(tl, tr, br, bl)?;

        let mut max_span = 0.0f64;
        for k in 0..=ARC_LUT_STEPS {
            let s = (k as f64) / (ARC_LUT_STEPS as f64);
            let q_top = homography.apply(s, 0.0);
            let q_bot = homography.apply(s, 1.0);
            let span = (bottom_spline.eval(q_bot.0) - top_spline.eval(q_top.0)).abs();
            max_span = max_span.max(span);
        }

        let mut arc_lut = vec![0.0; ARC_LUT_STEPS + 1];
        let mut total_len = 0.0;
        let mut prev_x = 0.5 * (tl[0] + bl[0]);
        let mut prev_mid_y = 0.5 * (tl[1] + bl[1]);
        let mut prev_chord_y = prev_mid_y;

        let aspect = f64::from(src_w) / f64::from(src_h.max(1));
        let k_depth = mesh.depth_perception;

        for (k, slot) in arc_lut.iter_mut().enumerate().skip(1) {
            let s = (k as f64) / (ARC_LUT_STEPS as f64);
            let q_top = homography.apply(s, 0.0);
            let q_bot = homography.apply(s, 1.0);
            let ty = top_spline.eval(q_top.0);
            let by = bottom_spline.eval(q_bot.0);
            let mid_x = 0.5 * (q_top.0 + q_bot.0);
            let mid_y = 0.5 * (ty + by);
            let chord_y = 0.5 * (q_top.1 + q_bot.1);

            let dx = (mid_x - prev_x) * aspect;
            let d_sag = (mid_y - chord_y) - (prev_mid_y - prev_chord_y);
            let span = (by - ty).abs().max(0.05);
            let depth_scale = (max_span / span).clamp(0.75, 2.0);
            let ds_len = (dx * dx + (k_depth * d_sag) * (k_depth * d_sag)).sqrt() * depth_scale;
            total_len += ds_len.max(1e-6);
            *slot = total_len;

            prev_x = mid_x;
            prev_mid_y = mid_y;
            prev_chord_y = chord_y;
        }
        if total_len > 0.0 {
            for v in &mut arc_lut {
                *v /= total_len;
            }
        }

        let avg_w = ((tr[0] - tl[0]).abs() + (br[0] - bl[0]).abs()) * 0.5;
        let avg_h = ((bl[1] - tl[1]).abs() + (br[1] - tr[1]).abs()) * 0.5;
        let out_aspect_wh = ((total_len.max(avg_w * aspect)) / avg_h.max(0.1)).clamp(0.25, 4.0);

        Ok(Self {
            top_spline,
            bottom_spline,
            homography,
            arc_lut,
            out_aspect_wh,
        })
    }

    fn invert_arc(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        let n = self.arc_lut.len() - 1;
        if u <= 0.0 {
            return 0.0;
        }
        if u >= 1.0 {
            return 1.0;
        }
        let idx = match self
            .arc_lut
            .binary_search_by(|v| v.partial_cmp(&u).unwrap_or(Ordering::Equal))
        {
            Ok(i) => i.min(n - 1),
            Err(i) => i.saturating_sub(1).min(n - 1),
        };
        let a = self.arc_lut[idx];
        let b = self.arc_lut[idx + 1];
        let frac = if (b - a).abs() > 1e-12 {
            (u - a) / (b - a)
        } else {
            0.0
        };
        (idx as f64 + frac) / (n as f64)
    }

    /// Map target normalized flat coordinate `(u, v) in [0, 1]^2` to source `[0, 1]^2`.
    pub fn map_flat_to_source(&self, u: f64, v: f64) -> (f64, f64) {
        let s = self.invert_arc(u);
        let q_top = self.homography.apply(s, 0.0);
        let q_bot = self.homography.apply(s, 1.0);
        let q_pt = self.homography.apply(s, v);

        let seg_dx = q_bot.0 - q_top.0;
        let seg_dy = q_bot.1 - q_top.1;
        let seg_len2 = seg_dx * seg_dx + seg_dy * seg_dy;
        let alpha = if seg_len2 > 1e-12 {
            ((q_pt.0 - q_top.0) * seg_dx + (q_pt.1 - q_top.1) * seg_dy) / seg_len2
        } else {
            v
        }
        .clamp(0.0, 1.0);

        let tx = q_top.0;
        let ty = self.top_spline.eval(tx);
        let bx = q_bot.0;
        let by = self.bottom_spline.eval(bx);

        let sx = (1.0 - alpha) * tx + alpha * bx;
        let sy = (1.0 - alpha) * ty + alpha * by;
        (sx, sy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_mesh_maps_flat_coordinates_with_zero_error() {
        let model = CylindricalDewarpModel::new(&DewarpMesh::identity(), 1200, 1700).unwrap();
        let mut max_err = 0.0f64;
        for j in 0..=20 {
            let v = f64::from(j) / 20.0;
            for i in 0..=20 {
                let u = f64::from(i) / 20.0;
                let (sx, sy) = model.map_flat_to_source(u, v);
                let err = ((sx - u) * 1200.0).hypot((sy - v) * 1700.0);
                max_err = max_err.max(err);
            }
        }
        assert!(max_err < 1e-6, "identity round-trip error {max_err} px");
    }

    #[test]
    fn natural_cubic_spline_interpolates_two_to_five_knots_accurately() {
        for pts in [
            vec![[0.0, 0.1], [1.0, 0.2]],
            vec![
                [0.0, 0.05],
                [0.25, 0.01],
                [0.5, 0.0],
                [0.75, 0.01],
                [1.0, 0.02],
            ],
        ] {
            let spline = NaturalCubicSpline::fit(&pts).unwrap();
            for &[x, y] in &pts {
                assert!((spline.eval(x) - y).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn rejects_crossing_curves_and_degenerate_corners() {
        let crossing = DewarpMesh {
            top_pts: vec![[0.0, 0.2], [0.5, 0.7], [1.0, 0.2]],
            bottom_pts: vec![[0.0, 0.8], [0.5, 0.6], [1.0, 0.8]],
            depth_perception: 2.0,
        };
        assert!(matches!(
            CylindricalDewarpModel::new(&crossing, 1000, 1400),
            Err(PdfukeiError::InvalidDewarpMeshSpec(_))
        ));

        let collinear = DewarpMesh {
            top_pts: vec![[0.1, 0.2], [0.1, 0.2], [0.1, 0.2]],
            bottom_pts: vec![[0.1, 0.8], [0.9, 0.8]],
            depth_perception: 2.0,
        };
        assert!(collinear.validate().is_err());
    }

    #[test]
    fn homography_matches_trapezoid_corners_and_arc_lut_expands_narrower_spine() {
        let mesh = DewarpMesh {
            top_pts: vec![[0.1, 0.15], [0.5, 0.08], [0.9, 0.05]],
            bottom_pts: vec![[0.1, 0.80], [0.5, 0.90], [0.9, 0.95]],
            depth_perception: 2.0,
        };
        let model = CylindricalDewarpModel::new(&mesh, 1000, 1400).unwrap();
        let (x0, y0) = model.map_flat_to_source(0.0, 0.0);
        let (x1, y1) = model.map_flat_to_source(1.0, 1.0);
        assert!((x0 - 0.1).abs() < 1e-6 && (y0 - 0.15).abs() < 1e-6);
        assert!((x1 - 0.9).abs() < 1e-6 && (y1 - 0.95).abs() < 1e-6);

        // Left side has smaller vertical span (0.65 vs 0.90), so flat midpoint u=0.5
        // must pull source s < 0.5 to un-compress the narrower left side.
        let (sx_mid, _) = model.map_flat_to_source(0.5, 0.5);
        assert!(
            sx_mid < 0.5,
            "expected left-compressed sx_mid < 0.5, got {sx_mid}"
        );
    }
}
