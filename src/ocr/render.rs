//! `CropBox`- and `/Rotate`-aware rasterization of post-split PDF pages via `hayro`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hayro::RenderCache;
use image::{DynamicImage, RgbImage};
use lopdf::Document;
use rayon::prelude::*;

use crate::cancel::check_cancel;
use crate::render_session::{page_at, parse_pdf_for_render, render_page_scaled, render_scale_for};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

/// Default rasterization resolution (DPI) for OCR inference.
pub const DEFAULT_OCR_DPI: f32 = 250.0;

/// Maximum pixel width or height of a rendered OCR page image to bound peak memory.
const MAX_OCR_RENDER_DIM_PX: f32 = 4096.0;

/// Render scale for one OCR page: the DPI-derived base scale capped so the
/// rendered long side stays within `MAX_OCR_RENDER_DIM_PX` px. Identical to
/// the previous inline formula for pages up to 16,384 pt long side; beyond
/// it, the old `0.25` floor broke the cap and let the long side grow
/// unbounded (saturating at 65,535 px ≈ 17 GB RGBA — a `vec!` allocation
/// failure aborts past the panic guard), while the shared helper's 1 px floor
/// keeps the cap intact.
fn ocr_render_scale(max_side_pt: f32, base_scale: f32) -> f32 {
    render_scale_for(max_side_pt, base_scale, MAX_OCR_RENDER_DIM_PX)
}

/// Rasterized upright RGB image for a single post-split output page.
#[derive(Debug, Clone)]
pub struct RenderedOcrPage {
    pub layout: OutputPageLayout,
    pub image: DynamicImage,
    pub width_px: u32,
    pub height_px: u32,
}

/// Rasterize every output page of an already-split `lopdf::Document` at `dpi`,
/// clipped to each page's `CropBox` and rotated upright according to `/Rotate`.
pub fn render_split_document_pages(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    dpi: f32,
) -> Result<Vec<RenderedOcrPage>> {
    render_split_document_pages_with_cancel(split_doc, output_layout, dpi, None)
}

/// Serialize an already-split document once into a shared byte buffer for `hayro`.
pub(crate) fn serialize_split_document_for_ocr(split_doc: &mut Document) -> Result<Arc<Vec<u8>>> {
    let mut pdf_bytes = Vec::new();
    split_doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for OCR rendering: {e}"
        ))
    })?;
    Ok(Arc::new(pdf_bytes))
}

/// Base render scale derived from requested OCR DPI, clamped to safe bounds.
pub(crate) fn ocr_base_scale(dpi: f32) -> f32 {
    (dpi / 72.0).clamp(0.5, 4.0)
}

/// Render one `hayro` page upright as RGB8 composited over opaque white.
pub(crate) fn render_hayro_ocr_page<'a>(
    page: &'a hayro::hayro_syntax::page::Page<'a>,
    cache: &RenderCache<'a>,
    base_scale: f32,
) -> Result<(DynamicImage, u32, u32)> {
    let (disp_w, disp_h) = page.render_dimensions();
    let max_side = disp_w.max(disp_h);
    let scale = ocr_render_scale(max_side, base_scale);

    let pixmap = render_page_scaled(page, cache, scale)?;
    let width_px = u32::from(pixmap.width());
    let height_px = u32::from(pixmap.height());
    let rgb = rgba_premul_to_rgb_on_white(pixmap.data_as_u8_slice(), width_px, height_px);
    Ok((DynamicImage::ImageRgb8(rgb), width_px, height_px))
}

/// [`render_split_document_pages`] with page-boundary cooperative cancellation.
pub fn render_split_document_pages_with_cancel(
    split_doc: &mut Document,
    output_layout: &[OutputPageLayout],
    dpi: f32,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<RenderedOcrPage>> {
    check_cancel(cancel)?;
    let pdf_bytes = serialize_split_document_for_ocr(split_doc)?;
    render_split_pdf_bytes_arc_with_cancel(pdf_bytes, output_layout, dpi, cancel)
}

/// Rasterize every page of serialized post-split PDF bytes using `hayro`.
pub fn render_split_pdf_bytes(
    split_pdf_bytes: Vec<u8>,
    output_layout: &[OutputPageLayout],
    dpi: f32,
) -> Result<Vec<RenderedOcrPage>> {
    render_split_pdf_bytes_with_cancel(split_pdf_bytes, output_layout, dpi, None)
}

/// [`render_split_pdf_bytes`] with page-boundary cooperative cancellation.
pub fn render_split_pdf_bytes_with_cancel(
    split_pdf_bytes: Vec<u8>,
    output_layout: &[OutputPageLayout],
    dpi: f32,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<RenderedOcrPage>> {
    render_split_pdf_bytes_arc_with_cancel(Arc::new(split_pdf_bytes), output_layout, dpi, cancel)
}

fn render_split_pdf_bytes_arc_with_cancel(
    split_pdf_bytes: Arc<Vec<u8>>,
    output_layout: &[OutputPageLayout],
    dpi: f32,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<RenderedOcrPage>> {
    check_cancel(cancel)?;
    let pdf = parse_pdf_for_render(split_pdf_bytes, "split PDF with hayro for OCR")?;
    let pages = pdf.pages();
    if pages.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Split PDF page count ({}) does not match output layout count ({})",
            pages.len(),
            output_layout.len()
        )));
    }

    let base_scale = ocr_base_scale(dpi);
    let cache = RenderCache::new();

    let mut rendered = Vec::with_capacity(output_layout.len());
    for (idx, layout) in output_layout.iter().copied().enumerate() {
        check_cancel(cancel)?;
        let page = page_at(pages, idx)?;
        let (image, width_px, height_px) = render_hayro_ocr_page(page, &cache, base_scale)?;
        rendered.push(RenderedOcrPage {
            layout,
            image,
            width_px,
            height_px,
        });
    }

    Ok(rendered)
}

/// Composite premultiplied RGBA8 pixels over opaque white `(255, 255, 255)` into an [`RgbImage`].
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::DirectionMode;
    use crate::splitter::{SplitOptions, split_pdf_bytes};
    use crate::test_support::{PageSpec, single_page_document_bytes};
    use lopdf::Object;
    use lopdf::content::{Content, Operation};

    /// The pre-helper inline formula, kept as the byte-identity oracle for
    /// pages the old `0.25` floor did not break (long side ≤ 16,384 pt).
    fn legacy_ocr_render_scale(max_side: f32, base_scale: f32) -> f32 {
        if max_side > 0.0 && max_side * base_scale > MAX_OCR_RENDER_DIM_PX {
            (MAX_OCR_RENDER_DIM_PX / max_side).max(0.25)
        } else {
            base_scale
        }
    }

    #[test]
    fn ocr_render_scale_matches_legacy_formula_below_the_old_floor_break() {
        for max_side in [
            1.0_f32, 100.0, 595.0, 842.0, 1024.0, 4096.0, 8000.0, 16_383.0, 16_384.0,
        ] {
            for base in [0.5_f32, 1.0, 2.5, 4.0] {
                let scale = ocr_render_scale(max_side, base);
                let legacy = legacy_ocr_render_scale(max_side, base);
                assert!(
                    (scale - legacy).abs() < 1e-6,
                    "max_side={max_side}, base={base}: {scale} != legacy {legacy}"
                );
            }
        }
        // Exact bit-identical passthrough when the long side already fits
        // the cap at the DPI ceiling.
        assert_eq!(ocr_render_scale(842.0, 4.0), 4.0);
        assert_eq!(ocr_render_scale(1024.0, 4.0), 4.0);
    }

    #[test]
    fn ocr_render_scale_caps_long_side_for_huge_pages() {
        for huge_pt in [16_384.0_f32, 65_536.0, 262_140.0] {
            for base in [0.5_f32, 4.0] {
                let scale = ocr_render_scale(huge_pt, base);
                assert!(
                    huge_pt * scale <= MAX_OCR_RENDER_DIM_PX + 1e-3,
                    "{huge_pt} pt at base {base} renders {} px long side (cap {MAX_OCR_RENDER_DIM_PX})",
                    huge_pt * scale
                );
                assert!(scale > 0.0, "{huge_pt} pt: scale must stay positive");
            }
        }
        // The old floor broke the cap strictly above 16,384 pt; at the break
        // point itself both formulas agree exactly.
        assert_eq!(ocr_render_scale(16_384.0, 4.0), 0.25);
    }

    #[test]
    fn ocr_render_scale_switches_at_4096_px_boundary() {
        // PBI 2026-12-30-03 boundary: at base 1.0 the switch is at 4096 pt;
        // at the DPI ceiling (base 4.0) it is at 1024 pt (4096 px). Exactly at
        // the cap keeps base_scale; one point over shrinks to the cap.
        assert_eq!(ocr_render_scale(4096.0, 1.0), 1.0);
        let over = ocr_render_scale(4097.0, 1.0);
        assert!(over < 1.0, "{over}");
        assert!(4097.0 * over <= MAX_OCR_RENDER_DIM_PX + 1e-3);

        assert_eq!(ocr_render_scale(1024.0, 4.0), 4.0);
        let over4 = ocr_render_scale(1025.0, 4.0);
        assert!(over4 < 4.0, "{over4}");
        assert!(1025.0 * over4 <= MAX_OCR_RENDER_DIM_PX + 1e-3);
    }

    /// Build a single spread PDF rotated by `rotate_deg` (`0`, `90`, `180`, `270`) where:
    /// - The visual TOP-LEFT corner of the LEFT page has a dark red marker;
    /// - The visual BOTTOM-RIGHT corner of the RIGHT page has a dark blue marker;
    /// - Center gutter is uniform light gray so `split_pdf_bytes` splits it into 2 upright pages.
    fn build_rotated_spread_with_corner_markers(rotate_deg: i64) -> Vec<u8> {
        // Choose unrotated MediaBox so display size is ALWAYS 800 (wide) x 600 (tall).
        let (raw_w, raw_h) = match rotate_deg {
            90 | 270 => (600.0f32, 800.0f32),
            _ => (800.0f32, 600.0f32),
        };

        // Helper mapping display coordinates `(dx, dy)` in `[0..800] x [0..600]`
        // (origin at visual top-left, y-down!) to raw unrotated PDF user space `(rx, ry)` (origin bottom-left, y-up).
        let disp_rect_to_raw = |dx: f32, dy: f32, dw: f32, dh: f32| -> (f32, f32, f32, f32) {
            match rotate_deg {
                0 => (dx, 600.0 - dy - dh, dw, dh),
                90 => (dy, dx, dh, dw),
                180 => (800.0 - dx - dw, dy, dw, dh),
                270 => (600.0 - dy - dh, 800.0 - dx - dw, dh, dw),
                _ => unreachable!(),
            }
        };

        let mut ops = Vec::new();
        // Left page visual top-left marker: dx=30..110, dy=30..110 -> pure RED (0.8, 0.0, 0.0)
        let (rx, ry, rw, rh) = disp_rect_to_raw(30.0, 30.0, 80.0, 80.0);
        ops.push(Operation::new(
            "rg",
            vec![Object::Real(0.85), Object::Real(0.0), Object::Real(0.0)],
        ));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(f64::from(rx)),
                Object::Real(f64::from(ry)),
                Object::Real(f64::from(rw)),
                Object::Real(f64::from(rh)),
            ],
        ));
        ops.push(Operation::new("f", vec![]));

        // Right page visual bottom-right marker: dx=690..770, dy=490..570 -> pure BLUE (0.0, 0.0, 0.85)
        let (bx, by, bw, bh) = disp_rect_to_raw(690.0, 490.0, 80.0, 80.0);
        ops.push(Operation::new(
            "rg",
            vec![Object::Real(0.0), Object::Real(0.0), Object::Real(0.85)],
        ));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(f64::from(bx)),
                Object::Real(f64::from(by)),
                Object::Real(f64::from(bw)),
                Object::Real(f64::from(bh)),
            ],
        ));
        ops.push(Operation::new("f", vec![]));

        // Center gutter dx=385..415, dy=0..600 -> uniform light gray
        let (gx, gy, gw, gh) = disp_rect_to_raw(385.0, 0.0, 30.0, 600.0);
        ops.push(Operation::new(
            "rg",
            vec![Object::Real(0.95), Object::Real(0.95), Object::Real(0.95)],
        ));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(f64::from(gx)),
                Object::Real(f64::from(gy)),
                Object::Real(f64::from(gw)),
                Object::Real(f64::from(gh)),
            ],
        ));
        ops.push(Operation::new("f", vec![]));

        single_page_document_bytes(
            "1.5",
            PageSpec::real_size(f64::from(raw_w), f64::from(raw_h))
                .content(Content { operations: ops }.encode().unwrap())
                .empty_resources()
                .extra("Rotate", Object::Integer(rotate_deg)),
        )
    }

    #[test]
    fn render_split_pages_clips_cropbox_and_orients_upright_for_all_rotations() {
        let opts = SplitOptions {
            direction_mode: DirectionMode::Ltr,
            no_visual: true, // Split deterministically into Left (page 1) and Right (page 2)
            ..SplitOptions::default()
        };

        for deg in [0, 90, 180, 270] {
            let pdf = build_rotated_spread_with_corner_markers(deg);
            let (mut split_doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
            assert_eq!(report.output_pages, 2);

            // Render at 72 DPI so 1 px == 1 display pt (each half is 400 x 600 px)
            let pages =
                render_split_document_pages(&mut split_doc, &report.output_layout, 72.0).unwrap();
            assert_eq!(pages.len(), 2);

            let p1 = pages[0].image.to_rgb8();
            let p2 = pages[1].image.to_rgb8();
            assert_eq!((p1.width(), p1.height()), (400, 600), "deg={deg}");
            assert_eq!((p2.width(), p2.height()), (400, 600), "deg={deg}");

            // Page 1 (visual left half) must have the RED marker near top-left (70, 70)
            // and WHITE near bottom-right (330, 530) — zero bleed from right page!
            let p1_tl = p1.get_pixel(70, 70);
            let p1_br = p1.get_pixel(330, 530);
            assert!(
                p1_tl[0] > 180 && p1_tl[1] < 40 && p1_tl[2] < 40,
                "deg={deg}: left page top-left expected red, got {p1_tl:?}"
            );
            assert!(
                p1_br[0] > 240 && p1_br[1] > 240 && p1_br[2] > 240,
                "deg={deg}: left page bottom-right expected white, got {p1_br:?}"
            );

            // Page 2 (visual right half, dx=400..800 -> local x=290..370, y=490..570)
            // must have the BLUE marker near bottom-right (330, 530) and WHITE near top-left (70, 70)!
            let p2_tl = p2.get_pixel(70, 70);
            let p2_br = p2.get_pixel(330, 530);
            assert!(
                p2_tl[0] > 240 && p2_tl[1] > 240 && p2_tl[2] > 240,
                "deg={deg}: right page top-left expected white, got {p2_tl:?}"
            );
            assert!(
                p2_br[2] > 180 && p2_br[0] < 40 && p2_br[1] < 40,
                "deg={deg}: right page bottom-right expected blue, got {p2_br:?}"
            );
        }
    }
}
