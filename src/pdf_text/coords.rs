//! Image-px to PDF user-space coordinate conversion.
//!
//! The OCR rasterizer ([`crate::ocr::render`]) renders each post-split output
//! page upright (display orientation) clipped to its `CropBox`. Detected text
//! polygons therefore live in image px with a top-left origin, while the
//! transparent overlay must be placed in PDF user space (bottom-left origin,
//! pre-`/Rotate`). This module inverts that mapping for all four rotations,
//! including non-zero `CropBox` origins.

use crate::geometry::{PdfRect, Rotation};

/// Fraction of font em-height below the baseline (`Descent = -200` / `1000`).
const DESCENT_RATIO: f64 = 0.2;

/// Convert a display-space point (`dx`, `dy` in pt, top-left origin, `+X` right,
/// `+Y` down) inside `crop_box` viewed under `rotation` into PDF user-space pt
/// (bottom-left origin, pre-`/Rotate`).
pub fn display_pt_to_pdf_user_space(
    dx: f64,
    dy: f64,
    crop_box: PdfRect,
    rotation: Rotation,
) -> (f64, f64) {
    match rotation {
        Rotation::Deg0 => (crop_box.x0 + dx, crop_box.y1 - dy),
        Rotation::Deg90 => (crop_box.x0 + dy, crop_box.y0 + dx),
        Rotation::Deg180 => (crop_box.x1 - dx, crop_box.y0 + dy),
        Rotation::Deg270 => (crop_box.x1 - dy, crop_box.y1 - dx),
    }
}

/// Display-space points per rendered image pixel `(sx, sy)` for one page.
fn display_scale(
    crop_box: PdfRect,
    rotation: Rotation,
    image_w_px: u32,
    image_h_px: u32,
) -> (f64, f64) {
    let (disp_w, disp_h) = crop_box.display_size(rotation);
    let sx = if image_w_px > 0 {
        disp_w / f64::from(image_w_px)
    } else {
        0.0
    };
    let sy = if image_h_px > 0 {
        disp_h / f64::from(image_h_px)
    } else {
        0.0
    };
    (sx, sy)
}

/// Convert one rendered-image point (`px`, top-left origin, in `image_w_px` x
/// `image_h_px`) to PDF user-space pt (bottom-left origin) inside `crop_box`
/// viewed under `rotation`.
pub fn px_to_pdf_user_space(
    px: f64,
    py: f64,
    crop_box: PdfRect,
    rotation: Rotation,
    image_w_px: u32,
    image_h_px: u32,
) -> (f64, f64) {
    let (sx, sy) = display_scale(crop_box, rotation, image_w_px, image_h_px);
    display_pt_to_pdf_user_space(px * sx, py * sy, crop_box, rotation)
}

/// Map an ordered image-px quadrilateral to its axis-aligned display-space
/// bounding box (`(dx0, dy0, dx1, dy1)` in pt, top-left origin).
pub fn quad_to_display_bbox(
    quad: &[[f64; 2]; 4],
    crop_box: PdfRect,
    rotation: Rotation,
    image_w_px: u32,
    image_h_px: u32,
) -> (f64, f64, f64, f64) {
    let (sx, sy) = display_scale(crop_box, rotation, image_w_px, image_h_px);
    let mut dx0 = f64::INFINITY;
    let mut dy0 = f64::INFINITY;
    let mut dx1 = f64::NEG_INFINITY;
    let mut dy1 = f64::NEG_INFINITY;
    for [px, py] in quad {
        let dx = px * sx;
        let dy = py * sy;
        dx0 = dx0.min(dx);
        dy0 = dy0.min(dy);
        dx1 = dx1.max(dx);
        dy1 = dy1.max(dy);
    }
    (dx0, dy0, dx1, dy1)
}

/// Map an ordered image-px quadrilateral to its axis-aligned user-space
/// bounding box (`(min_x, min_y, max_x, max_y)` in pt).
pub fn quad_to_user_bbox(
    quad: &[[f64; 2]; 4],
    crop_box: PdfRect,
    rotation: Rotation,
    image_w_px: u32,
    image_h_px: u32,
) -> (f64, f64, f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [px, py] in quad {
        let (x, y) = px_to_pdf_user_space(*px, *py, crop_box, rotation, image_w_px, image_h_px);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    (min_x, min_y, max_x, max_y)
}

/// Compute the PDF user-space text matrix `[a, b, c, d, tx, ty]` (`Tm`) for an
/// invisible OCR line drawn with `1 Tf` and a uniform-width (`DW = 1000`,
/// `Ascent = 800`, `Descent = -200`) glyphless CIDFont.
///
/// Using `1 Tf` with `Tm` encoding both scale and `/Rotate` orientation avoids
/// the PDF `Tfs * Tm` double-scaling hazard and keeps glyphs fitted exactly to
/// the detected display-space bounding box across all four `/Rotate` values and
/// both horizontal and vertical layouts.
pub fn line_text_matrix(
    quad: &[[f64; 2]; 4],
    char_count: usize,
    vertical: bool,
    crop_box: PdfRect,
    rotation: Rotation,
    image_w_px: u32,
    image_h_px: u32,
) -> [f64; 6] {
    let (dx0, dy0, dx1, dy1) =
        quad_to_display_bbox(quad, crop_box, rotation, image_w_px, image_h_px);
    let disp_w = (dx1 - dx0).max(0.0);
    let disp_h = (dy1 - dy0).max(0.0);
    let n_chars = (char_count.max(1)) as f64;

    // Display-space basis vectors (+right, +down) in PDF user space.
    let (e_right, e_down) = match rotation {
        Rotation::Deg0 => ((1.0, 0.0), (0.0, -1.0)),
        Rotation::Deg90 => ((0.0, 1.0), (1.0, 0.0)),
        Rotation::Deg180 => ((-1.0, 0.0), (0.0, 1.0)),
        Rotation::Deg270 => ((0.0, -1.0), (-1.0, 0.0)),
    };

    if vertical {
        // Advance downward along +e_down; glyph ascender (+Y in text space) points +e_right.
        let font_size = disp_w.clamp(1.0, 144.0);
        let char_adv = (disp_h / n_chars).clamp(0.5, 144.0);
        let (tx, ty) =
            display_pt_to_pdf_user_space(dx0 + DESCENT_RATIO * font_size, dy0, crop_box, rotation);
        [
            char_adv * e_down.0,
            char_adv * e_down.1,
            font_size * e_right.0,
            font_size * e_right.1,
            tx,
            ty,
        ]
    } else {
        // Advance rightward along +e_right; glyph ascender (+Y in text space) points -e_down.
        let font_size = disp_h.clamp(1.0, 144.0);
        let char_adv = (disp_w / n_chars).clamp(0.5, 144.0);
        let (tx, ty) =
            display_pt_to_pdf_user_space(dx0, dy1 - DESCENT_RATIO * font_size, crop_box, rotation);
        [
            char_adv * e_right.0,
            char_adv * e_right.1,
            -font_size * e_down.0,
            -font_size * e_down.1,
            tx,
            ty,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 1000;
    const H: u32 = 1400;

    /// Inverse of [`display_pt_to_pdf_user_space`] for test verification.
    fn pdf_user_to_display_pt(
        ux: f64,
        uy: f64,
        crop_box: PdfRect,
        rotation: Rotation,
    ) -> (f64, f64) {
        match rotation {
            Rotation::Deg0 => (ux - crop_box.x0, crop_box.y1 - uy),
            Rotation::Deg90 => (uy - crop_box.y0, ux - crop_box.x0),
            Rotation::Deg180 => (crop_box.x1 - ux, uy - crop_box.y0),
            Rotation::Deg270 => (crop_box.y1 - uy, crop_box.x1 - ux),
        }
    }

    #[test]
    fn deg0_with_nonzero_origin() {
        let crop = PdfRect::new(500.0, 0.0, 1000.0, 700.0);
        // 500x700pt at 2px/pt.
        let (x, y) = px_to_pdf_user_space(100.0, 100.0, crop, Rotation::Deg0, W, H);
        assert_eq!((x, y), (550.0, 650.0));
        let (min_x, min_y, max_x, max_y) = quad_to_user_bbox(
            &[
                [100.0, 100.0],
                [900.0, 100.0],
                [900.0, 200.0],
                [100.0, 200.0],
            ],
            crop,
            Rotation::Deg0,
            W,
            H,
        );
        assert_eq!((min_x, min_y, max_x, max_y), (550.0, 600.0, 950.0, 650.0));
    }

    #[test]
    fn deg90_inverse_mapping() {
        // User portrait 700x1000, /Rotate 90 -> display landscape 1000x700.
        let crop = PdfRect::new(0.0, 0.0, 700.0, 1000.0);
        // Display 1000x700pt at 2px/pt.
        let (x, y) = px_to_pdf_user_space(200.0, 200.0, crop, Rotation::Deg90, 2000, 1400);
        assert_eq!((x, y), (100.0, 100.0));
        let (x2, y2) = px_to_pdf_user_space(600.0, 400.0, crop, Rotation::Deg90, 2000, 1400);
        assert_eq!((x2, y2), (200.0, 300.0));
    }

    #[test]
    fn deg180_inverse_mapping() {
        let crop = PdfRect::new(10.0, 20.0, 1010.0, 720.0);
        // Display 1000x700pt at 2px/pt: under /Rotate 180, display top-left (0,0)
        // is user bottom-right (x1, y0) and display bottom-right is user top-left (x0, y1).
        let (x, y) = px_to_pdf_user_space(0.0, 0.0, crop, Rotation::Deg180, 2000, 1400);
        assert_eq!((x, y), (1010.0, 20.0));
        let (x2, y2) = px_to_pdf_user_space(2000.0, 1400.0, crop, Rotation::Deg180, 2000, 1400);
        assert_eq!((x2, y2), (10.0, 720.0));
    }

    #[test]
    fn deg270_inverse_mapping() {
        let crop = PdfRect::new(0.0, 0.0, 700.0, 1000.0);
        // Display 1000x700pt at 2px/pt: top-left px = user top-right.
        let (x, y) = px_to_pdf_user_space(0.0, 0.0, crop, Rotation::Deg270, 2000, 1400);
        assert_eq!((x, y), (700.0, 1000.0));
        let (x2, y2) = px_to_pdf_user_space(2000.0, 1400.0, crop, Rotation::Deg270, 2000, 1400);
        assert_eq!((x2, y2), (0.0, 0.0));
    }

    #[test]
    fn display_scale_matches_expected_orientation_and_zero_guard() {
        let portrait = PdfRect::new(0.0, 0.0, 700.0, 1000.0);
        let x_scale = 700.0 / 2000.0;
        let y_scale = 1000.0 / 2000.0;
        assert_eq!(
            display_scale(portrait, Rotation::Deg0, 2000, 2000),
            (x_scale, y_scale)
        );
        // Under /Rotate 90 the display size is swapped to 1000x700 pt.
        assert_eq!(
            display_scale(portrait, Rotation::Deg90, 2000, 2000),
            (y_scale, x_scale)
        );
        assert_eq!(
            display_scale(portrait, Rotation::Deg90, 0, 2000),
            (0.0, x_scale)
        );
        assert_eq!(
            display_scale(portrait, Rotation::Deg90, 2000, 0),
            (y_scale, 0.0)
        );
    }

    #[test]
    fn px_conversion_and_display_bbox_agree_on_scale() {
        let crop = PdfRect::new(10.0, 20.0, 610.0, 820.0);
        for rotation in [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ] {
            let (sx, sy) = display_scale(crop, rotation, 1200, 1600);
            assert_eq!(
                quad_to_display_bbox(
                    &[[0.0, 0.0], [1200.0, 0.0], [1200.0, 1600.0], [0.0, 1600.0]],
                    crop,
                    rotation,
                    1200,
                    1600,
                ),
                (0.0, 0.0, 1200.0 * sx, 1600.0 * sy)
            );
            let (x, y) = px_to_pdf_user_space(300.0, 400.0, crop, rotation, 1200, 1600);
            let (expected_x, expected_y) =
                display_pt_to_pdf_user_space(300.0 * sx, 400.0 * sy, crop, rotation);
            assert_eq!((x, y), (expected_x, expected_y));
        }
    }

    #[test]
    fn zero_image_dimensions_map_to_origin_corner() {
        let crop = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let (x, y) = px_to_pdf_user_space(5.0, 5.0, crop, Rotation::Deg0, 0, 0);
        assert_eq!((x, y), (0.0, 100.0));
    }

    #[test]
    fn line_text_matrix_reconstructs_exact_display_bbox_for_all_rotations() {
        let rotations = [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ];
        for rotation in rotations {
            let crop = match rotation {
                Rotation::Deg0 | Rotation::Deg180 => PdfRect::new(10.0, 20.0, 610.0, 820.0),
                Rotation::Deg90 | Rotation::Deg270 => PdfRect::new(10.0, 20.0, 810.0, 620.0),
            };
            // Display size is always 600x800pt; image is 1200x1600px (2px/pt).
            let cases: [([[f64; 2]; 4], usize, bool); 2] = [
                // Horizontal line: display [100..300] x [120..150] (10 chars)
                (
                    [
                        [200.0, 240.0],
                        [600.0, 240.0],
                        [600.0, 300.0],
                        [200.0, 300.0],
                    ],
                    10,
                    false,
                ),
                // Vertical column: display [450..480] x [100..400] (12 chars)
                (
                    [
                        [900.0, 200.0],
                        [960.0, 200.0],
                        [960.0, 800.0],
                        [900.0, 800.0],
                    ],
                    12,
                    true,
                ),
            ];
            for (quad, n_chars, vertical) in cases {
                let expected = quad_to_display_bbox(&quad, crop, rotation, 1200, 1600);
                let tm = line_text_matrix(&quad, n_chars, vertical, crop, rotation, 1200, 1600);
                let [a, b, c, d, tx, ty] = tm;
                // Positive determinant preserves right-handed glyph orientation.
                assert!(
                    a * d - b * c > 0.0,
                    "rotation={rotation:?}, vertical={vertical}: det must be positive, tm={tm:?}"
                );
                // Map the 4 corners of the n_chars text-space glyph run [0..n] x [-0.2..0.8]
                // back into display space and assert exact fit to the OCR quad bbox.
                let mut min_dx = f64::INFINITY;
                let mut min_dy = f64::INFINITY;
                let mut max_dx = f64::NEG_INFINITY;
                let mut max_dy = f64::NEG_INFINITY;
                for u in [0.0, n_chars as f64] {
                    for v in [-DESCENT_RATIO, 1.0 - DESCENT_RATIO] {
                        let ux = tx + a * u + c * v;
                        let uy = ty + b * u + d * v;
                        let (dx, dy) = pdf_user_to_display_pt(ux, uy, crop, rotation);
                        min_dx = min_dx.min(dx);
                        min_dy = min_dy.min(dy);
                        max_dx = max_dx.max(dx);
                        max_dy = max_dy.max(dy);
                    }
                }
                for (got, want, label) in [
                    (min_dx, expected.0, "dx0"),
                    (min_dy, expected.1, "dy0"),
                    (max_dx, expected.2, "dx1"),
                    (max_dy, expected.3, "dy1"),
                ] {
                    assert!(
                        (got - want).abs() < 1e-6,
                        "rotation={rotation:?}, vertical={vertical}, {label}: got {got}, want {want}, tm={tm:?}"
                    );
                }
            }
        }
    }
}
