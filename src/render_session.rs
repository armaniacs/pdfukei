//! Thin shared helpers for the recurring `hayro` render-session idiom.
//!
//! OCR rasterization, Layer 1 analysis, dewarp estimation, Layer 2 whitening,
//! and preview rendering all repeat the same session shape: parse serialized
//! PDF bytes with `hayro`, look up a page with a 1-based out-of-range mapping,
//! and render it with the crate-wide default session settings at a
//! caller-chosen scale. These helpers centralize that shape so the default
//! rendering decisions (`InterpreterSettings::default()` /
//! `RenderSettings::default()` /
//! `PixmapSettings { x_scale, y_scale, ..Default::default() }`) live in exactly
//! one place: a cross-cutting rendering change (e.g. a non-default flag for
//! deterministic output) is a single-module edit instead of 5 copies.
//!
//! Discipline: every helper is a pure move of the previously copied code —
//! same arguments, same defaults, same error variants — with per-path error
//! wordings reproduced byte-for-byte via the `context` parameter. Base-scale
//! computation stays at the call sites (DPI-based, target-width, and fixed
//! 1.0 are intentional per-path differences); the long-side pixel cap is
//! centralized in [`render_scale_for`], which every pixmap-rendering path
//! applies on top of its base scale. `RenderCache` reuse is kept
//! caller-owned via a borrowed argument.
//!
//! Deliberate variants that do NOT use the session helpers:
//! `detector/analyze.rs` (scale-modulated `VisualRenderContext` session
//! struct). `clean/orientation.rs` keeps its own session creation
//! (`Option<RenderCache>` built only when the visual direction check is
//! enabled) but renders votes through [`render_page_scaled`] with the shared
//! [`render_scale_for`] cap.
//!
//! Location rationale: a new neutral top-level module, named after the domain
//! concept (a hayro render session) rather than any consumer, so neither
//! `ocr`, `clean`, nor `preview` owns the others.

use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::page::Pages;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::Pixmap;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use crate::{PdfukeiError, Result};

/// Parse PDF bytes for a hayro render session, keeping parse failures on
/// [`PdfukeiError::VisualRender`] with the context-specific wording each render
/// path used before extraction.
///
/// `context` is the wording between `"Failed to parse "` and the trailing
/// `": {e:?}"` of the pre-extraction messages, e.g.
/// `"split PDF with hayro for OCR"`.
pub(crate) fn parse_pdf_for_render(bytes: Arc<Vec<u8>>, context: &str) -> Result<Pdf> {
    Pdf::new(bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!("Failed to parse {context}: {e:?}"))
    })
}

/// Render `page` at `scale` with the crate-wide default session settings
/// (default [`InterpreterSettings`] / [`RenderSettings`], uniform `x`/`y`
/// scale, default remaining [`PixmapSettings`] fields), reusing `cache`
/// across calls exactly like the pre-extraction call sites.
pub(crate) fn render_page_scaled<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    scale: f32,
) -> Pixmap {
    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    render(
        page,
        cache,
        &interpreter_settings,
        &render_settings,
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..Default::default()
        },
    )
}

/// Borrow page `idx` (0-based) or map out-of-range to the 1-based
/// [`PdfukeiError::PageOutOfRange`] wording shared by all render paths
/// (`page: idx + 1`, `total: pages.len()`).
pub(crate) fn page_at<'a, 'p>(pages: &'p Pages<'a>, idx: usize) -> Result<&'p Page<'a>> {
    pages.get(idx).ok_or(PdfukeiError::PageOutOfRange {
        page: idx + 1,
        total: pages.len(),
    })
}

/// Cap a caller-chosen base scale so the rendered page's long side stays
/// within `max_px` pixels: `cap = (max_px / max_side_pt).min(base_scale)`,
/// floored at "at least 1 px on the long side" (`(1.0 / max_side_pt)
/// .min(base_scale)`), which can never push the long side past `max_px`.
///
/// hayro sizes the pixmap as `(render_dimensions() × scale) as u16`
/// (saturating) and `Pixmap::new` backs it with one `vec![…; w × h]`
/// allocation whose failure aborts the process — past any `catch_unwind`
/// panic guard. Normal pages keep `base_scale` bit-identically (their long
/// side already renders under `max_px`, so `cap` selects `base_scale`),
/// while extreme MediaBoxes (long side in the tens of thousands of pt and
/// beyond) shrink to `max_px` instead of saturating at 65,535 px
/// (≈17 GB RGBA).
///
/// Generalized from `analysis_render_scale` (`clean::compose`, which applies
/// it with `crate::detector::MAX_ANALYSIS_DIM_PX`); preview, orientation, and
/// OCR rendering apply it with their own per-path caps.
pub(crate) fn render_scale_for(max_side_pt: f32, base_scale: f32, max_px: f32) -> f32 {
    let max_side_pt = f64::from(max_side_pt);
    if !max_side_pt.is_finite() || max_side_pt <= 0.0 {
        return base_scale;
    }
    let cap = (f64::from(max_px) / max_side_pt).min(f64::from(base_scale));
    let at_least_one_px = (1.0 / max_side_pt).min(f64::from(base_scale));
    cap.max(at_least_one_px) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{PageSpec, single_page_document_bytes};

    /// The 5 adopted render paths: context argument → the error wording prefix
    /// their pre-extraction code produced (byte-identical contract).
    const PATH_CONTEXTS: [(&str, &str); 5] = [
        (
            "split PDF with hayro for OCR",
            "Failed to parse split PDF with hayro for OCR: ",
        ),
        (
            "split PDF with hayro for Layer 1 analysis",
            "Failed to parse split PDF with hayro for Layer 1 analysis: ",
        ),
        (
            "split PDF with hayro for automatic dewarp estimation",
            "Failed to parse split PDF with hayro for automatic dewarp estimation: ",
        ),
        (
            "split PDF with hayro for Layer 2 whitening",
            "Failed to parse split PDF with hayro for Layer 2 whitening: ",
        ),
        (
            "PDF for preview rendering",
            "Failed to parse PDF for preview rendering: ",
        ),
    ];

    fn rejected_pdf_bytes() -> Arc<Vec<u8>> {
        Arc::new(b"this is not a pdf".to_vec())
    }

    #[test]
    fn parse_failure_wordings_reproduce_all_five_pre_extraction_paths() {
        for (context, expected_prefix) in PATH_CONTEXTS {
            let err = match parse_pdf_for_render(rejected_pdf_bytes(), context) {
                Ok(_) => panic!("expected parse failure for {context}"),
                Err(err) => err,
            };
            let message = match &err {
                PdfukeiError::VisualRender(message) => message,
                other => panic!("expected VisualRender for {context}, got {other:?}"),
            };
            // Byte-identical wording: same template and same underlying hayro
            // error as the direct `Pdf::new` call each path used before.
            let direct_err = match Pdf::new(Arc::new(b"this is not a pdf".to_vec())) {
                Ok(_) => panic!("expected direct parse failure"),
                Err(err) => err,
            };
            assert_eq!(message, &format!("Failed to parse {context}: {direct_err:?}"));
            assert!(
                message.starts_with(expected_prefix),
                "context={context}: message {message:?} does not start with {expected_prefix:?}"
            );
        }
    }

    #[test]
    fn page_at_maps_out_of_range_to_one_based_page_out_of_range() {
        let bytes = single_page_document_bytes(
            "1.5",
            PageSpec::new(200, 100).empty_resources(),
        );
        let pdf = Pdf::new(Arc::new(bytes)).unwrap();
        let pages = pdf.pages();

        assert!(page_at(pages, 0).is_ok());
        let err = match page_at(pages, 1) {
            Ok(_) => panic!("expected out-of-range failure"),
            Err(err) => err,
        };
        assert!(
            matches!(err, PdfukeiError::PageOutOfRange { page: 2, total: 1 }),
            "{err:?}"
        );
    }

    #[test]
    fn render_page_scaled_matches_direct_default_settings_render() {
        let bytes = single_page_document_bytes(
            "1.5",
            PageSpec::real_size(800.0, 600.0)
                .content(b"q 0.5 g 0 0 400 300 re f Q\n".to_vec())
                .empty_resources(),
        );
        let pdf = Pdf::new(Arc::new(bytes)).unwrap();
        let pages = pdf.pages();
        let page = page_at(pages, 0).unwrap();

        // Byte-identical to the pre-extraction inline idiom with explicit
        // default settings.
        let direct = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: 1.5,
                y_scale: 1.5,
                ..Default::default()
            },
        );
        let via_helper = render_page_scaled(page, &RenderCache::new(), 1.5);
        assert_eq!(direct.width(), via_helper.width());
        assert_eq!(direct.height(), via_helper.height());
        assert_eq!(direct.data_as_u8_slice(), via_helper.data_as_u8_slice());

        // Caller-owned cache reuse keeps repeated renders byte-identical.
        let cache = RenderCache::new();
        let first = render_page_scaled(page, &cache, 1.5);
        let second = render_page_scaled(page, &cache, 1.5);
        assert_eq!(first.data_as_u8_slice(), second.data_as_u8_slice());
        assert_eq!(
            via_helper.data_as_u8_slice(),
            first.data_as_u8_slice()
        );
    }

    #[test]
    fn render_scale_for_caps_long_side_and_keeps_normal_pages_bit_identical() {
        // Normal pages: the helper returns base_scale bit-identically whenever
        // the long side already renders under the cap (min/max select it
        // without arithmetic).
        assert_eq!(render_scale_for(842.0, 1.0, 2048.0), 1.0);
        assert_eq!(render_scale_for(842.0, 2.0, 2400.0), 2.0);
        assert_eq!(render_scale_for(595.0, 0.5, 4096.0), 0.5);
        assert_eq!(render_scale_for(1024.0, 4.0, 4096.0), 4.0);
        // Degenerate geometry falls back to base_scale (pre-extraction
        // behavior for the zero-size guard).
        assert_eq!(render_scale_for(0.0, 1.0, 2048.0), 1.0);
        assert_eq!(render_scale_for(f32::NAN, 2.0, 2400.0), 2.0);

        // Huge geometry: the long side never exceeds the cap, for every
        // (base_scale, cap) shape the pixmap-rendering paths feed it.
        for huge_pt in [16_384.0f32, 65_536.0, 262_140.0] {
            for (cap_px, base) in [
                (2048.0, 1.0), // orientation direction vote (fixed 1.0)
                (2400.0, 0.4), // preview (0.4-floored target-width scale)
                (2400.0, 2.0), // preview (2.0-ceilinged target-width scale)
                (4096.0, 0.5), // OCR (DPI floor)
                (4096.0, 4.0), // OCR (DPI ceiling)
            ] {
                let scale = render_scale_for(huge_pt, base, cap_px);
                assert!(
                    huge_pt * scale <= cap_px + 1e-3,
                    "pt={huge_pt}, base={base}, cap={cap_px}: long side {} px",
                    huge_pt * scale
                );
                assert!(scale > 0.0, "pt={huge_pt}: scale must stay positive");
            }
        }
    }
}
