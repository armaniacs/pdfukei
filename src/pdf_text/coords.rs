//! Image-px to PDF user-space coordinate conversion.
//!
//! The OCR rasterizer ([`crate::ocr::render`]) renders each post-split output
//! page upright (display orientation) clipped to its `CropBox`. Detected text
//! polygons therefore live in image px with a top-left origin, while the
//! transparent overlay must be placed in PDF user space (bottom-left origin,
//! pre-`/Rotate`). This module inverts that mapping for all four rotations,
//! including non-zero `CropBox` origins.

use crate::geometry::{PdfRect, Rotation};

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
    let dx = px * sx;
    let dy = py * sy;
    match rotation {
        Rotation::Deg0 => (crop_box.x0 + dx, crop_box.y1 - dy),
        Rotation::Deg90 => (crop_box.x0 + dy, crop_box.y0 + dx),
        Rotation::Deg180 => (crop_box.x1 - dx, crop_box.y1 - dy),
        Rotation::Deg270 => (crop_box.x1 - dy, crop_box.y1 - dx),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 1000;
    const H: u32 = 1400;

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
        // Display 1000x700pt at 2px/pt.
        let (x, y) = px_to_pdf_user_space(0.0, 0.0, crop, Rotation::Deg180, 2000, 1400);
        assert_eq!((x, y), (1010.0, 720.0));
        let (x2, y2) = px_to_pdf_user_space(2000.0, 1400.0, crop, Rotation::Deg180, 2000, 1400);
        assert_eq!((x2, y2), (10.0, 20.0));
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
    fn zero_image_dimensions_map_to_origin_corner() {
        let crop = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let (x, y) = px_to_pdf_user_space(5.0, 5.0, crop, Rotation::Deg0, 0, 0);
        assert_eq!((x, y), (0.0, 100.0));
    }
}
