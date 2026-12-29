//! Shared resampling kernels for the deskew rotation and bilinear interpolation.
//!
//! Single source of truth for the inverse-mapped upright rotation convention
//! (sign, center, boundary condition) and the bilinear interpolation formula
//! used by both the Layer 1 analysis-gray path
//! ([`crate::clean::deskew::rotate_gray_upright`]) and the output-RGB path
//! ([`crate::clean::enhance::post_dewarp::rotate_rgb_upright`]). One edit here
//! keeps both routes aligned to the same page geometry by construction instead
//! of relying on humans keeping two inline copies in sync (the analysis gray
//! drives the crop region that the output RGB must follow, so even a 1 ulp
//! divergence between the two would shift analysis and output apart).
//!
//! This kernel lives next to `deskew` instead of inside `enhance::raster`
//! because `raster` is the helper home of the Layer 2 filters and the Layer 1
//! detector must not grow a dependency on it; both callers import this neutral
//! sibling instead, and `enhance::raster` (including its f32 samplers) stays
//! untouched.
//!
//! Out of scope by the byte-identical discipline: the f32 map samplers
//! (`crate::clean::enhance::raster::sample_bilinear` and
//! `crate::clean::protect::sample_bilinear`) weight with the ulp-different
//! form `v00 * (1.0 - tx) + v10 * tx` and map coordinates in an intrinsically
//! different way (fixed 1/8 downscale grid vs. variable resize grid / inverse
//! rotation), so they are deliberately not unified with [`bilerp4`].

/// Precomputed inverse mapping for rotating content counter-clockwise by
/// `skew_deg` around the image center in display space (`+Y` down), matching
/// the `skew_deg` returned by [`crate::clean::deskew::detect_skew_deg`].
///
/// Trigonometry and center offsets are computed once per image so the
/// per-pixel [`Self::coords`] call stays as cheap as the inline code it
/// replaced. Fill handling stays with the caller: pixels rejected by
/// [`Self::coords`] keep the caller's fill value (255).
#[derive(Debug, Clone, Copy)]
pub(crate) struct UprightRotation {
    width: usize,
    height: usize,
    cx: f64,
    cy: f64,
    cos_a: f64,
    sin_a: f64,
}

impl UprightRotation {
    /// Build the inverse mapping for an image of `width` x `height` pixels.
    ///
    /// Callers keep guarding `width == 0 || height == 0` before construction,
    /// exactly like the inline implementations this replaces. The contract is
    /// enforced in debug builds: `coords` uses `saturating_sub` on the
    /// boundary, so a zero dimension yields `None` for every pixel instead of
    /// an underflow panic or wrapped `usize::MAX`.
    pub(crate) fn new(width: usize, height: usize, skew_deg: f64) -> Self {
        debug_assert!(width > 0 && height > 0, "zero-sized UprightRotation");
        let rad = skew_deg.to_radians();
        Self {
            width,
            height,
            cx: (width as f64) * 0.5,
            cy: (height as f64) * 0.5,
            cos_a: rad.cos(),
            sin_a: rad.sin(),
        }
    }

    /// Inverse map destination pixel `(dx_i, dy_i)` back into source pixel
    /// coordinates, split into the integer origin `(ix, iy)` of the 2x2 source
    /// neighborhood and the fractional offsets `(fx, fy)`.
    ///
    /// Returns `None` when the neighborhood would leave the image
    /// (`sx/sy < 0.0` or `sx >= width - 1` / `sy >= height - 1`) or when the
    /// mapped coordinates are not finite (`skew_deg` NaN/inf); the caller
    /// keeps its fill value (255) there. Zero dimensions map to `None` via
    /// `saturating_sub` (no underflow), never to a NaN pixel.
    pub(crate) fn coords(&self, dx_i: usize, dy_i: usize) -> Option<(usize, usize, f64, f64)> {
        let dx = (dx_i as f64) - self.cx;
        let dy = (dy_i as f64) - self.cy;
        // Inverse map back into source coordinates (source content rotated CW by +skew_deg).
        let sx = dx * self.cos_a - dy * self.sin_a + self.cx;
        let sy = dx * self.sin_a + dy * self.cos_a + self.cy;
        if !sx.is_finite() || !sy.is_finite() {
            return None;
        }
        let max_x = self.width.saturating_sub(1) as f64;
        let max_y = self.height.saturating_sub(1) as f64;
        if sx < 0.0 || sy < 0.0 || sx >= max_x || sy >= max_y {
            return None;
        }
        let ix = sx.floor() as usize;
        let iy = sy.floor() as usize;
        let fx = sx - (ix as f64);
        let fy = sy - (iy as f64);
        Some((ix, iy, fx, fy))
    }
}

/// Bilinear interpolation over the 2x2 source neighborhood
/// `(p00, p10, p01, p11)` with fractional offsets `(fx, fy)`.
///
/// The expression is kept verbatim from the three inline copies it replaces
/// (per-row lerp then `top + fy * (bot - top)`) so results stay bit-identical.
pub(crate) fn bilerp4(p00: f64, p10: f64, p01: f64, p11: f64, fx: f64, fy: f64) -> f64 {
    let top = p00 + fx * (p10 - p00);
    let bot = p01 + fx * (p11 - p01);
    top + fy * (bot - top)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Legacy inline inverse-map expression as it existed in `deskew.rs` and
    /// `enhance/post_dewarp.rs` before the kernel extraction.
    fn legacy_coords(
        width: usize,
        height: usize,
        skew_deg: f64,
        dx_i: usize,
        dy_i: usize,
    ) -> Option<(usize, usize, f64, f64)> {
        let rad = skew_deg.to_radians();
        let (cos_a, sin_a) = (rad.cos(), rad.sin());
        let cx = (width as f64) * 0.5;
        let cy = (height as f64) * 0.5;
        let dx = (dx_i as f64) - cx;
        let dy = (dy_i as f64) - cy;
        let sx = dx * cos_a - dy * sin_a + cx;
        let sy = dx * sin_a + dy * cos_a + cy;
        if sx < 0.0 || sy < 0.0 || sx >= (width - 1) as f64 || sy >= (height - 1) as f64 {
            return None;
        }
        let ix = sx.floor() as usize;
        let iy = sy.floor() as usize;
        let fx = sx - (ix as f64);
        let fy = sy - (iy as f64);
        Some((ix, iy, fx, fy))
    }

    #[test]
    fn coords_matches_legacy_inline_expression_bitwise() {
        let (w, h) = (37usize, 23usize);
        for skew_deg in [-5.0f64, -2.3, -0.75, -0.2, 0.2, 0.75, 1.75, 2.3, 5.0] {
            let rot = UprightRotation::new(w, h, skew_deg);
            for dy_i in 0..h {
                for dx_i in 0..w {
                    let got = rot.coords(dx_i, dy_i);
                    let legacy = legacy_coords(w, h, skew_deg, dx_i, dy_i);
                    let pixel = format!("skew={skew_deg} pixel=({dx_i},{dy_i})");
                    match (got, legacy) {
                        (None, None) => {}
                        (
                            Some((ix, iy, fx, fy)),
                            Some((legacy_ix, legacy_iy, legacy_fx, legacy_fy)),
                        ) => {
                            assert_eq!((ix, iy), (legacy_ix, legacy_iy), "{pixel}");
                            assert_eq!(fx.to_bits(), legacy_fx.to_bits(), "{pixel}");
                            assert_eq!(fy.to_bits(), legacy_fy.to_bits(), "{pixel}");
                        }
                        _ => panic!("boundary decision diverged: {pixel} got={got:?}"),
                    }
                }
            }
        }
    }

    #[test]
    fn identity_skew_keeps_inner_pixels_and_rejects_last_row_and_col() {
        let (w, h) = (5usize, 4usize);
        let rot = UprightRotation::new(w, h, 0.0);
        for dy_i in 0..h {
            for dx_i in 0..w {
                let got = rot.coords(dx_i, dy_i);
                if dx_i + 1 == w || dy_i + 1 == h {
                    assert_eq!(got, None, "pixel=({dx_i},{dy_i}) must stay fill");
                } else {
                    assert_eq!(got, Some((dx_i, dy_i, 0.0, 0.0)), "pixel=({dx_i},{dy_i})");
                }
            }
        }
    }

    #[test]
    fn bilerp4_matches_legacy_inline_expression_bitwise() {
        let cases = [
            (10.0f64, 20.0, 30.0, 40.0, 0.0, 0.0),
            (10.0, 20.0, 30.0, 40.0, 1.0, 0.0),
            (10.0, 20.0, 30.0, 40.0, 0.0, 1.0),
            (10.0, 20.0, 30.0, 40.0, 1.0, 1.0),
            (10.0, 20.0, 30.0, 40.0, 0.25, 0.75),
            (0.0, 255.0, 255.0, 0.0, 0.5, 0.5),
            (17.0, 23.0, 41.0, 59.0, 1.0 / 3.0, 2.0 / 3.0),
            (200.5, 100.25, 50.125, 25.0625, 0.123_456_789, 0.987_654_321),
        ];
        for &(p00, p10, p01, p11, fx, fy) in &cases {
            let top = p00 + fx * (p10 - p00);
            let bot = p01 + fx * (p11 - p01);
            let legacy = top + fy * (bot - top);
            assert_eq!(
                bilerp4(p00, p10, p01, p11, fx, fy).to_bits(),
                legacy.to_bits(),
                "bilerp4({p00},{p10},{p01},{p11},{fx},{fy})"
            );
        }
        // Corner fractions reproduce the exact source samples.
        assert_eq!(bilerp4(10.0, 20.0, 30.0, 40.0, 0.0, 0.0), 10.0);
        assert_eq!(bilerp4(10.0, 20.0, 30.0, 40.0, 1.0, 0.0), 20.0);
        assert_eq!(bilerp4(10.0, 20.0, 30.0, 40.0, 0.0, 1.0), 30.0);
        assert_eq!(bilerp4(10.0, 20.0, 30.0, 40.0, 1.0, 1.0), 40.0);
    }

    #[test]
    fn degenerate_dimensions_and_non_finite_skew_map_to_none() {
        // Zero dimensions must not panic (debug) or wrap `usize::MAX`
        // (release): `saturating_sub` makes every pixel fall back to fill.
        // `new` carries a debug_assert for the documented positive-size
        // contract, so construct in release-like fashion only for checking
        // the boundary function itself via `coords`' saturating math.
        for (w, h) in [(0usize, 3usize), (3, 0), (0, 0)] {
            let skew_rad = 0.5f64.to_radians();
            let rot = UprightRotation {
                width: w,
                height: h,
                cx: (w as f64) * 0.5,
                cy: (h as f64) * 0.5,
                cos_a: skew_rad.cos(),
                sin_a: skew_rad.sin(),
            };
            for dy_i in 0..h.max(1) {
                for dx_i in 0..w.max(1) {
                    assert_eq!(rot.coords(dx_i, dy_i), None, "dims={w}x{h} ({dx_i},{dy_i})");
                }
            }
        }
        // NaN / infinite skew must yield None (fill 255), never NaN pixels
        // or `Some((0, 0, NaN, NaN))` that clamp to black.
        for skew_deg in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let rot = UprightRotation::new(7, 5, skew_deg);
            for dy_i in 0..5 {
                for dx_i in 0..7 {
                    assert_eq!(
                        rot.coords(dx_i, dy_i),
                        None,
                        "skew={skew_deg} pixel=({dx_i},{dy_i})"
                    );
                }
            }
        }
        // One-pixel dimension keeps the old all-None behavior (width - 1 == 0).
        let rot = UprightRotation::new(1, 4, 0.0);
        assert_eq!(rot.coords(0, 0), None);
    }
}
