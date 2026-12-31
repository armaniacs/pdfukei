//! Neutral pixel-conversion and bilinear-sampling primitives.
//!
//! Shared by `detector`, `clean`, and `ocr` without depending on any pipeline
//! layer: only `std`, `rayon`, and `image` are referenced here. Each numeric
//! path preserves its caller's exact arithmetic type and operation order so
//! moved implementations stay bit-identical.

use image::RgbImage;
use rayon::prelude::*;

/// Rec.601 luminance `0.299 R + 0.587 G + 0.114 B` in `f64`.
#[inline(always)]
pub(crate) fn luma_rgb(r: f64, g: f64, b: f64) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// Convert premultiplied RGBA8 pixels into grayscale luminance `[0.0, 255.0]`,
/// compositing transparent areas over a white background.
///
/// `f64` arithmetic and operation order match the original detector helper.
pub fn rgba_premul_to_grayscale_on_white(rgba: &[u8]) -> Vec<f64> {
    rgba_premul_to_grayscale_on_white_with(rgba, luma_rgb)
}

/// Shared implementation of [`rgba_premul_to_grayscale_on_white`] with an
/// explicit Rec.601 luminance function, so layer-specific compatibility
/// wrappers can delegate here without duplicating the conversion loop.
#[inline]
pub(crate) fn rgba_premul_to_grayscale_on_white_with(
    rgba: &[u8],
    luma: impl Fn(f64, f64, f64) -> f64,
) -> Vec<f64> {
    let mut gray = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3] as f64;
        // Premultiplied over opaque white: out = c_premul + (255 - a)
        let inv_a = 255.0 - a;
        let r = (px[0] as f64 + inv_a).min(255.0);
        let g = (px[1] as f64 + inv_a).min(255.0);
        let b = (px[2] as f64 + inv_a).min(255.0);
        gray.push(luma(r, g, b));
    }
    gray
}

/// Composite premultiplied RGBA8 pixels over opaque white `(255, 255, 255)` into an [`RgbImage`].
///
/// `u16` arithmetic and `rayon` parallelism match the original OCR render helper.
pub fn rgba_premul_to_rgb_on_white(rgba_premul: &[u8], width: u32, height: u32) -> RgbImage {
    let pixel_count = (width as usize) * (height as usize);
    let pixels = rgba_premul.as_chunks::<4>().0;
    let take = pixel_count.min(pixels.len());
    let mut rgb = vec![0u8; take * 3];
    if take > 0 {
        rgb.par_chunks_exact_mut(3)
            .zip(pixels[..take].par_iter())
            .for_each(|(out, px)| {
                let inv_a = 255u16.saturating_sub(u16::from(px[3]));
                out[0] = (u16::from(px[0]) + inv_a).min(255) as u8;
                out[1] = (u16::from(px[1]) + inv_a).min(255) as u8;
                out[2] = (u16::from(px[2]) + inv_a).min(255) as u8;
            });
    }
    RgbImage::from_raw(width, height, rgb).expect("RGB buffer size matches width * height * 3")
}

/// Per-axis bilinear sampling weights: for each output pixel along one axis,
/// the two neighboring grid indices `(i0, i1)` and the fractional weight `T`.
///
/// `width`/`height` are the full-resolution page dimensions the table was built for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BilinearAxisTable<T> {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) x: Vec<(usize, usize, T)>,
    pub(crate) y: Vec<(usize, usize, T)>,
}

impl<T> Default for BilinearAxisTable<T> {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            x: Vec::new(),
            y: Vec::new(),
        }
    }
}

impl BilinearAxisTable<f32> {
    /// Build `f32`-weight axes mapping a full-resolution `width x height` page
    /// onto a general `grid_w x grid_h` grid (figure protection map).
    ///
    /// Callers must pass non-zero grid dimensions; the exact legacy expression
    /// `(x as f64 + 0.5) * grid_w as f64 / width as f64 - 0.5` and the `f64 -> f32`
    /// weight cast are preserved.
    pub(crate) fn from_protection_grid(
        width: usize,
        height: usize,
        grid_w: usize,
        grid_h: usize,
    ) -> Self {
        debug_assert!(grid_w > 0 && grid_h > 0);
        let x: Vec<(usize, usize, f32)> = (0..width)
            .map(|x| {
                let fx = if width <= 1 {
                    0.0
                } else {
                    (x as f64 + 0.5) * grid_w as f64 / width as f64 - 0.5
                }
                .clamp(0.0, (grid_w - 1) as f64);
                let x0 = fx.floor() as usize;
                (x0, (x0 + 1).min(grid_w - 1), (fx - x0 as f64) as f32)
            })
            .collect();
        let y: Vec<(usize, usize, f32)> = (0..height)
            .map(|y| {
                let fy = if height <= 1 {
                    0.0
                } else {
                    (y as f64 + 0.5) * grid_h as f64 / height as f64 - 0.5
                }
                .clamp(0.0, (grid_h - 1) as f64);
                let y0 = fy.floor() as usize;
                (y0, (y0 + 1).min(grid_h - 1), (fy - y0 as f64) as f32)
            })
            .collect();
        Self {
            width,
            height,
            x,
            y,
        }
    }
}

impl BilinearAxisTable<f64> {
    /// Build `f64`-weight axes mapping a full-resolution `width x height` page
    /// onto the fixed 1/8-scale illumination map `grid_w x grid_h`.
    ///
    /// The exact legacy expression `(x as f64 + 0.5) / 8.0 - 0.5` and
    /// `saturating_sub(1)` boundary clamp are preserved.
    pub(crate) fn from_scale8_grid(
        width: usize,
        height: usize,
        grid_w: usize,
        grid_h: usize,
    ) -> Self {
        let x = (0..width)
            .map(|x| {
                let fx = ((x as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, grid_w.saturating_sub(1) as f64);
                let x0 = fx.floor() as usize;
                (x0, (x0 + 1).min(grid_w.saturating_sub(1)), fx - x0 as f64)
            })
            .collect();
        let y = (0..height)
            .map(|y| {
                let fy = ((y as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, grid_h.saturating_sub(1) as f64);
                let y0 = fy.floor() as usize;
                (y0, (y0 + 1).min(grid_h.saturating_sub(1)), fy - y0 as f64)
            })
            .collect();
        Self {
            width,
            height,
            x,
            y,
        }
    }
}

/// Sample a `grid_w x grid_h` `f32` map with `f32` bilinear interpolation using
/// precomputed protection axes.
///
/// Returns `None` for empty maps and tables that are default, built for a
/// different page size, or inconsistent with the map grid (caller falls back to `0.0`).
#[inline(always)]
pub(crate) fn sample_bilinear_protection_f32(
    values: &[f32],
    grid_w: usize,
    grid_h: usize,
    table: &BilinearAxisTable<f32>,
    x: usize,
    y: usize,
) -> Option<f32> {
    if grid_w == 0 || grid_h == 0 || values.is_empty() {
        return None;
    }
    if table.width == 0
        || table.height == 0
        || x >= table.width
        || y >= table.height
        || table.x.len() != table.width
        || table.y.len() != table.height
    {
        return None;
    }
    let &(x0, x1, tx) = table.x.get(x)?;
    let &(y0, y1, ty) = table.y.get(y)?;
    if x0 >= grid_w || x1 >= grid_w || y0 >= grid_h || y1 >= grid_h {
        return None;
    }
    let expected = grid_w.checked_mul(grid_h)?;
    if values.len() < expected {
        return None;
    }
    let top = values[y0 * grid_w + x0] * (1.0 - tx) + values[y0 * grid_w + x1] * tx;
    let bot = values[y1 * grid_w + x0] * (1.0 - tx) + values[y1 * grid_w + x1] * tx;
    Some(top * (1.0 - ty) + bot * ty)
}

/// Sample a `grid_w x grid_h` `f32` map with `f64` bilinear interpolation using
/// precomputed 1/8-scale background axes.
///
/// Returns `None` for empty maps (caller falls back to its `255.0` default).
#[inline(always)]
pub(crate) fn sample_bilinear_scale8_f64(
    values: &[f32],
    grid_w: usize,
    grid_h: usize,
    table: &BilinearAxisTable<f64>,
    x: usize,
    y: usize,
) -> Option<f64> {
    if grid_w == 0 || grid_h == 0 || values.is_empty() {
        return None;
    }
    let (x0, x1, tx) = table.x[x];
    let (y0, y1, ty) = table.y[y];
    let v00 = f64::from(values[y0 * grid_w + x0]);
    let v10 = f64::from(values[y0 * grid_w + x1]);
    let v01 = f64::from(values[y1 * grid_w + x0]);
    let v11 = f64::from(values[y1 * grid_w + x1]);
    let top = v00 * (1.0 - tx) + v10 * tx;
    let bottom = v01 * (1.0 - tx) + v11 * tx;
    Some(top * (1.0 - ty) + bottom * ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_rgb_matches_rec601_bit_for_bit() {
        for (r, g, b) in [
            (0.0, 0.0, 0.0),
            (255.0, 255.0, 255.0),
            (255.0, 0.0, 0.0),
            (0.0, 255.0, 0.0),
            (0.0, 0.0, 255.0),
            (123.0, 45.0, 200.0),
            (0.5, 127.25, 254.75),
        ] {
            let legacy = 0.299 * r + 0.587 * g + 0.114 * b;
            assert_eq!(luma_rgb(r, g, b).to_bits(), legacy.to_bits());
        }
    }

    #[test]
    fn rgba_premul_to_grayscale_matches_legacy_bit_for_bit() {
        // Empty and non-multiple-of-4 tails are ignored as before.
        assert!(rgba_premul_to_grayscale_on_white(&[]).is_empty());
        assert!(rgba_premul_to_grayscale_on_white(&[10, 20, 30]).is_empty());

        let rgba = [
            0, 0, 0, 0, // fully transparent -> white
            255, 255, 255, 0, // transparent white -> clamped white
            0, 128, 255, 128, // half transparent
            10, 20, 30, 255, // opaque
            255, 0, 0, 255, // opaque red
            0, 255, 0, 128, 77, 88, 99, 1, 12, 34, 56, 254,
        ];
        let got = rgba_premul_to_grayscale_on_white(&rgba);
        let expected: Vec<f64> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| {
                let a = px[3] as f64;
                let inv_a = 255.0 - a;
                let r = (px[0] as f64 + inv_a).min(255.0);
                let g = (px[1] as f64 + inv_a).min(255.0);
                let b = (px[2] as f64 + inv_a).min(255.0);
                0.299 * r + 0.587 * g + 0.114 * b
            })
            .collect();
        assert_eq!(got.len(), expected.len());
        for (i, (got, want)) in got.iter().zip(expected.iter()).enumerate() {
            assert_eq!(got.to_bits(), want.to_bits(), "pixel {i}");
        }
        assert_eq!(got[0].to_bits(), 255.0f64.to_bits());
        assert_eq!(got[3].to_bits(), luma_rgb(10.0, 20.0, 30.0).to_bits());
    }

    #[test]
    fn rgba_premul_to_rgb_matches_legacy_byte_for_byte() {
        let rgba = [
            0, 0, 0, 0, // transparent -> white
            255, 255, 255, 0, // saturated white
            0, 128, 255, 128, // half transparent
            10, 20, 30, 255, // opaque
            255, 0, 0, 255, // opaque red
            200, 100, 50, 1, 12, 34, 56, 254, 250, 240, 230, 128,
        ];
        let img = rgba_premul_to_rgb_on_white(&rgba, 4, 2);
        assert_eq!(img.dimensions(), (4, 2));
        let expected: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| {
                let inv_a = 255u16.saturating_sub(u16::from(px[3]));
                [
                    (u16::from(px[0]) + inv_a).min(255) as u8,
                    (u16::from(px[1]) + inv_a).min(255) as u8,
                    (u16::from(px[2]) + inv_a).min(255) as u8,
                ]
            })
            .collect();
        assert_eq!(img.into_raw(), expected);

        // Explicit pinned bytes for transparent / half / opaque / saturated.
        let pinned = rgba_premul_to_rgb_on_white(
            &[
                10, 20, 30, 0, // +255 -> clamp
                100, 100, 100, 128, // +127 -> 227
                10, 20, 30, 255, // unchanged
                250, 250, 250, 128, // 250+127 -> clamp 255
            ],
            4,
            1,
        );
        assert_eq!(
            pinned.into_raw(),
            vec![255, 255, 255, 227, 227, 227, 10, 20, 30, 255, 255, 255]
        );

        // Zero dimensions and empty input produce an empty image.
        assert_eq!(
            rgba_premul_to_rgb_on_white(&[], 0, 0).into_raw(),
            Vec::<u8>::new()
        );
        assert_eq!(
            rgba_premul_to_rgb_on_white(&[1, 2, 3, 4], 1, 0).into_raw(),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn protection_axis_tables_match_legacy_formula_bit_for_bit() {
        for (grid_w, grid_h) in [(1usize, 1usize), (2, 3), (5, 4), (17, 11)] {
            for (width, height) in [(0usize, 0usize), (1, 1), (2, 3), (40, 33), (120, 80)] {
                let table =
                    BilinearAxisTable::<f32>::from_protection_grid(width, height, grid_w, grid_h);
                assert_eq!(table.width, width);
                assert_eq!(table.height, height);
                assert_eq!(table.x.len(), width);
                assert_eq!(table.y.len(), height);
                for (x, &(x0, x1, tx)) in table.x.iter().enumerate() {
                    let fx = if width <= 1 {
                        0.0
                    } else {
                        (x as f64 + 0.5) * grid_w as f64 / width as f64 - 0.5
                    }
                    .clamp(0.0, (grid_w - 1) as f64);
                    let lx0 = fx.floor() as usize;
                    let lx1 = (lx0 + 1).min(grid_w - 1);
                    let ltx = (fx - lx0 as f64) as f32;
                    assert_eq!((x0, x1), (lx0, lx1));
                    assert_eq!(tx.to_bits(), ltx.to_bits());
                }
                for (y, &(y0, y1, ty)) in table.y.iter().enumerate() {
                    let fy = if height <= 1 {
                        0.0
                    } else {
                        (y as f64 + 0.5) * grid_h as f64 / height as f64 - 0.5
                    }
                    .clamp(0.0, (grid_h - 1) as f64);
                    let ly0 = fy.floor() as usize;
                    let ly1 = (ly0 + 1).min(grid_h - 1);
                    let lty = (fy - ly0 as f64) as f32;
                    assert_eq!((y0, y1), (ly0, ly1));
                    assert_eq!(ty.to_bits(), lty.to_bits());
                }
            }
        }
    }

    #[test]
    fn scale8_axis_tables_match_legacy_formula_bit_for_bit() {
        for (w8, h8) in [(0usize, 0usize), (1, 1), (2, 3), (7, 9)] {
            for (width, height) in [(0usize, 0usize), (1, 1), (7, 5), (9, 13), (64, 48)] {
                let table = BilinearAxisTable::<f64>::from_scale8_grid(width, height, w8, h8);
                assert_eq!(table.width, width);
                assert_eq!(table.height, height);
                for (x, &(x0, x1, tx)) in table.x.iter().enumerate() {
                    let fx = ((x as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, w8.saturating_sub(1) as f64);
                    let lx0 = fx.floor() as usize;
                    let lx1 = (lx0 + 1).min(w8.saturating_sub(1));
                    assert_eq!((x0, x1), (lx0, lx1));
                    assert_eq!(tx.to_bits(), (fx - lx0 as f64).to_bits());
                }
                for (y, &(y0, y1, ty)) in table.y.iter().enumerate() {
                    let fy = ((y as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, h8.saturating_sub(1) as f64);
                    let ly0 = fy.floor() as usize;
                    let ly1 = (ly0 + 1).min(h8.saturating_sub(1));
                    assert_eq!((y0, y1), (ly0, ly1));
                    assert_eq!(ty.to_bits(), (fy - ly0 as f64).to_bits());
                }
            }
        }
    }

    #[test]
    fn protection_and_scale8_samplers_keep_their_distinct_defaults_and_types() {
        // Protection sampler uses f32 arithmetic and rejects default/inconsistent tables.
        let values = [0.0f32, 1.0, 0.0, 1.0];
        let table = BilinearAxisTable::<f32>::from_protection_grid(2, 2, 2, 2);
        let got = sample_bilinear_protection_f32(&values, 2, 2, &table, 0, 0).unwrap();
        assert_eq!(got.to_bits(), 0.0f32.to_bits());
        let got = sample_bilinear_protection_f32(&values, 2, 2, &table, 1, 1).unwrap();
        assert_eq!(got.to_bits(), 1.0f32.to_bits());
        let default = BilinearAxisTable::<f32>::default();
        assert!(sample_bilinear_protection_f32(&values, 2, 2, &default, 0, 0).is_none());
        assert!(sample_bilinear_protection_f32(&[], 0, 0, &table, 0, 0).is_none());
        let bad = BilinearAxisTable {
            width: 1,
            height: 1,
            x: vec![(5, 5, 0.0)],
            y: vec![(0, 0, 0.0)],
        };
        assert!(sample_bilinear_protection_f32(&values, 2, 2, &bad, 0, 0).is_none());

        // Background sampler uses f64 arithmetic and returns None for empty maps.
        let map = [0.0f32, 100.0, 200.0, 50.0];
        let scale8 = BilinearAxisTable::<f64>::from_scale8_grid(2, 2, 2, 2);
        let bg = sample_bilinear_scale8_f64(&map, 2, 2, &scale8, 0, 0).unwrap();
        let legacy = {
            let fx = ((0.0f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (2 - 1) as f64);
            let fy = ((0.0f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (2 - 1) as f64);
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(1), (y0 + 1).min(1));
            let tx = fx - x0 as f64;
            let ty = fy - y0 as f64;
            let (v00, v10) = (f64::from(map[y0 * 2 + x0]), f64::from(map[y0 * 2 + x1]));
            let (v01, v11) = (f64::from(map[y1 * 2 + x0]), f64::from(map[y1 * 2 + x1]));
            let top = v00 * (1.0 - tx) + v10 * tx;
            let bottom = v01 * (1.0 - tx) + v11 * tx;
            top * (1.0 - ty) + bottom * ty
        };
        assert_eq!(bg.to_bits(), legacy.to_bits());
        assert!(sample_bilinear_scale8_f64(&[], 0, 0, &scale8, 0, 0).is_none());
    }
}
