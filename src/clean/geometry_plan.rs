//! Pure Layer 1 geometry planning shared by PDF Form XObject composition and
//! post-dewarp RGB rasterization.

use super::{CleanOptions, MarginMode, NormalizedRect};

/// Minimum detected skew magnitude (degrees) for which deskew is applied.
pub(crate) const SKEW_APPLY_MIN_ABS_DEG: f64 = 0.20;
const A4_PORTRAIT_PT: (f64, f64) = (595.0, 842.0);
const B5_PORTRAIT_PT: (f64, f64) = (516.0, 729.0);
pub(crate) const FULL_CONTENT_BOX: NormalizedRect = NormalizedRect {
    x0: 0.0,
    y0: 0.0,
    x1: 1.0,
    y1: 1.0,
};

/// Placement policy selected by `--margin-mode`, `--unify-margins`, and
/// `--crop-border` / `--content-box`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer1Mode {
    /// Keep original display dimensions and clip/mask to the content box.
    ClipOnly,
    /// Crop tightly to the content box (sides become the output page size).
    Trim,
    /// Fit the content box into the target canvas and center it.
    Unified,
}

/// Pure geometry plan for one Layer 1 page.
///
/// `offset_x` / `offset_y` / `scale` describe the upright placement matrix
/// `x' = offset_x + scale * x`, `y' = offset_y + scale * y` (bottom-left PDF
/// coordinates). `clip_*` is the visible rectangle in output page coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layer1Plan {
    pub skew_deg: f64,
    pub apply_skew: bool,
    pub content_box: NormalizedRect,
    pub mode: Layer1Mode,
    pub out_w: f64,
    pub out_h: f64,
    pub scale: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub clip_x: f64,
    pub clip_y: f64,
    pub clip_w: f64,
    pub clip_h: f64,
    /// Whether the raster ClipOnly adapter must mask pixels outside `content_box`.
    pub clip_content: bool,
}

/// True when `skew_deg` is finite and reaches the deskew application threshold.
pub(crate) fn should_apply_skew(skew_deg: f64) -> bool {
    skew_deg.is_finite() && skew_deg.abs() >= SKEW_APPLY_MIN_ABS_DEG
}

fn positive_dim_or_one(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

/// Build the pure Layer 1 geometry plan for one page.
///
/// Rounding/clamping for rasterization (pixel crop bounds, pixel canvas
/// dimensions, long-side memory cap, integer centering) remains the raster
/// adapter's responsibility; this function keeps all point-space placement,
/// scale, and branch decisions in one place.
pub(crate) fn plan_layer1(
    disp_w: f64,
    disp_h: f64,
    skew_deg: f64,
    content_box: NormalizedRect,
    clean: &CleanOptions,
    single_kept: bool,
    unified_canvas: (f64, f64),
) -> Layer1Plan {
    let w = positive_dim_or_one(disp_w);
    let h = positive_dim_or_one(disp_h);
    let skew_deg = if skew_deg.is_finite() { skew_deg } else { 0.0 };
    let apply_skew = should_apply_skew(skew_deg);

    let bx0 = content_box.x0 * w;
    let bx1 = content_box.x1 * w;
    let by0 = (1.0 - content_box.y1) * h;
    let by1 = (1.0 - content_box.y0) * h;
    let cw = (bx1 - bx0).max(1.0);
    let ch = (by1 - by0).max(1.0);
    let clip_content = clean.crop_border || content_box != FULL_CONTENT_BOX;

    if clean.margin_mode == MarginMode::Trim {
        return Layer1Plan {
            skew_deg,
            apply_skew,
            content_box,
            mode: Layer1Mode::Trim,
            out_w: cw,
            out_h: ch,
            scale: 1.0,
            offset_x: -bx0,
            offset_y: -by0,
            clip_x: 0.0,
            clip_y: 0.0,
            clip_w: cw,
            clip_h: ch,
            clip_content,
        };
    }

    if clean.unify_margins {
        let (tw, th) = if single_kept && clean.margin_mode == MarginMode::KeepSize {
            (w, h)
        } else {
            let (uw, uh) = unified_canvas;
            let fallback = (w, h);
            if uw.is_finite() && uh.is_finite() && uw > 0.0 && uh > 0.0 {
                (uw, uh)
            } else {
                fallback
            }
        };
        let scale = if cw > tw || ch > th {
            (tw / cw).min(th / ch)
        } else {
            1.0
        };
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let drawn_w = cw * scale;
        let drawn_h = ch * scale;
        let cx0 = (tw - drawn_w) * 0.5;
        let cy0 = (th - drawn_h) * 0.5;
        let ox = cx0 - bx0 * scale;
        let oy = cy0 - by0 * scale;
        return Layer1Plan {
            skew_deg,
            apply_skew,
            content_box,
            mode: Layer1Mode::Unified,
            out_w: tw,
            out_h: th,
            scale,
            offset_x: ox,
            offset_y: oy,
            clip_x: cx0,
            clip_y: cy0,
            clip_w: drawn_w,
            clip_h: drawn_h,
            clip_content,
        };
    }

    Layer1Plan {
        skew_deg,
        apply_skew,
        content_box,
        mode: Layer1Mode::ClipOnly,
        out_w: w,
        out_h: h,
        scale: 1.0,
        offset_x: 0.0,
        offset_y: 0.0,
        clip_x: bx0,
        clip_y: by0,
        clip_w: cw,
        clip_h: ch,
        clip_content,
    }
}

/// Compute the unified target canvas from page dimensions and exclusion flags.
///
/// In `KeepSize` mode, single-kept and skipped pages are excluded (falling back
/// to all pages when nothing remains).
pub(crate) fn unified_target_size_for_pages<I>(pages: I, mode: MarginMode) -> (f64, f64)
where
    I: IntoIterator<Item = (f64, f64, bool, bool)>,
{
    let all: Vec<(f64, f64, bool, bool)> = pages.into_iter().collect();
    let mut dims: Vec<(f64, f64)> = all
        .iter()
        .filter(|(_, _, single_kept, skipped)| {
            !(mode == MarginMode::KeepSize && (*single_kept || *skipped))
        })
        .map(|(w, h, _, _)| (*w, *h))
        .collect();
    if dims.is_empty() {
        dims = all.iter().map(|(w, h, _, _)| (*w, *h)).collect();
    }
    unified_target_size_for_dims(&dims, mode)
}

pub(crate) fn unified_target_size_for_dims(dims: &[(f64, f64)], mode: MarginMode) -> (f64, f64) {
    if dims.is_empty() {
        return (0.0, 0.0);
    }
    let mut ws: Vec<f64> = dims.iter().map(|(w, _)| *w).collect();
    let mut hs: Vec<f64> = dims.iter().map(|(_, h)| *h).collect();
    ws.sort_by(f64::total_cmp);
    hs.sort_by(f64::total_cmp);
    let med_w = ws[ws.len() / 2];
    let med_h = hs[hs.len() / 2];

    let fit_orientation =
        |(pw, ph): (f64, f64)| -> (f64, f64) { if med_w > med_h { (ph, pw) } else { (pw, ph) } };

    match mode {
        MarginMode::KeepSize | MarginMode::Trim => (med_w, med_h),
        MarginMode::A4 => fit_orientation(A4_PORTRAIT_PT),
        MarginMode::B5 => fit_orientation(B5_PORTRAIT_PT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(margin_mode: MarginMode, unify_margins: bool) -> CleanOptions {
        CleanOptions {
            margin_mode,
            unify_margins,
            ..Default::default()
        }
    }

    fn box_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> NormalizedRect {
        NormalizedRect { x0, y0, x1, y1 }
    }

    #[test]
    fn clip_only_plan_preserves_page_size_and_crop_box_coordinates() {
        let content = box_rect(0.1, 0.2, 0.9, 0.8);
        let plan = plan_layer1(
            300.0,
            400.0,
            0.0,
            content,
            &opts(MarginMode::KeepSize, false),
            false,
            (300.0, 400.0),
        );
        assert_eq!(plan.mode, Layer1Mode::ClipOnly);
        assert_eq!((plan.out_w, plan.out_h), (300.0, 400.0));
        assert_eq!(plan.scale, 1.0);
        assert_eq!((plan.offset_x, plan.offset_y), (0.0, 0.0));
        assert!((plan.clip_x - 30.0).abs() < 1e-9);
        assert!((plan.clip_y - 80.0).abs() < 1e-9);
        assert!((plan.clip_w - 240.0).abs() < 1e-9);
        assert!((plan.clip_h - 240.0).abs() < 1e-9);
        assert!(plan.clip_content);
    }

    #[test]
    fn clip_only_full_box_does_not_request_raster_masking() {
        let plan = plan_layer1(
            300.0,
            400.0,
            0.0,
            FULL_CONTENT_BOX,
            &opts(MarginMode::KeepSize, false),
            false,
            (300.0, 400.0),
        );
        assert_eq!(plan.mode, Layer1Mode::ClipOnly);
        assert!(!plan.clip_content);
        assert_eq!((plan.out_w, plan.out_h), (300.0, 400.0));
    }

    #[test]
    fn trim_plan_uses_content_box_dimensions_and_translation() {
        let content = box_rect(0.1, 0.2, 0.9, 0.8);
        let plan = plan_layer1(
            300.0,
            400.0,
            1.5,
            content,
            &opts(MarginMode::Trim, true),
            true,
            (595.0, 842.0),
        );
        assert_eq!(plan.mode, Layer1Mode::Trim);
        assert!((plan.out_w - 240.0).abs() < 1e-9);
        assert!((plan.out_h - 240.0).abs() < 1e-9);
        assert_eq!(plan.scale, 1.0);
        assert!((plan.offset_x + 30.0).abs() < 1e-9);
        assert!((plan.offset_y + 80.0).abs() < 1e-9);
        assert_eq!(
            (plan.clip_x, plan.clip_y, plan.clip_w, plan.clip_h),
            (0.0, 0.0, 240.0, 240.0)
        );
        assert!(plan.apply_skew);
        assert_eq!(plan.skew_deg, 1.5);
    }

    #[test]
    fn unified_keep_size_exception_preserves_single_kept_pages() {
        let content = box_rect(0.1, 0.1, 0.9, 0.9);
        let plan = plan_layer1(
            300.0,
            400.0,
            0.0,
            content,
            &opts(MarginMode::KeepSize, true),
            true,
            (595.0, 842.0),
        );
        assert_eq!(plan.mode, Layer1Mode::Unified);
        assert_eq!((plan.out_w, plan.out_h), (300.0, 400.0));
        assert_eq!(plan.scale, 1.0);
        // Content is centered within the original page dimensions.
        assert!((plan.clip_x - 30.0).abs() < 1e-9);
        assert!((plan.clip_y - 40.0).abs() < 1e-9);
        assert!((plan.clip_w - 240.0).abs() < 1e-9);
        assert!((plan.clip_h - 320.0).abs() < 1e-9);
    }

    #[test]
    fn unified_keep_size_split_page_uses_unified_canvas() {
        let content = box_rect(0.0, 0.0, 1.0, 1.0);
        let plan = plan_layer1(
            400.0,
            600.0,
            0.0,
            content,
            &opts(MarginMode::KeepSize, true),
            false,
            (300.0, 450.0),
        );
        assert_eq!(plan.mode, Layer1Mode::Unified);
        assert_eq!((plan.out_w, plan.out_h), (300.0, 450.0));
        assert!((plan.scale - 0.75).abs() < 1e-12);
        assert!((plan.clip_w - 300.0).abs() < 1e-9);
        assert!((plan.clip_h - 450.0).abs() < 1e-9);
        assert_eq!((plan.offset_x, plan.offset_y), (0.0, 0.0));
    }

    #[test]
    fn unified_a4_and_b5_use_orientation_fitted_canvases_and_downscale() {
        for (mode, expected) in [
            (MarginMode::A4, (595.0, 842.0)),
            (MarginMode::B5, (516.0, 729.0)),
        ] {
            let plan = plan_layer1(
                1000.0,
                1200.0,
                0.0,
                box_rect(0.1, 0.1, 0.9, 0.9),
                &opts(mode, true),
                true,
                expected,
            );
            assert_eq!(plan.mode, Layer1Mode::Unified);
            assert_eq!((plan.out_w, plan.out_h), expected);
            let expected_scale = (expected.0 / 800.0).min(expected.1 / 960.0);
            assert!(
                (plan.scale - expected_scale).abs() < 1e-12,
                "mode={mode:?} plan={} expected={} out={:?}",
                plan.scale,
                expected_scale,
                (plan.out_w, plan.out_h)
            );
            assert!((plan.clip_w - 800.0 * expected_scale).abs() < 1e-9);
            assert!((plan.clip_h - 960.0 * expected_scale).abs() < 1e-9);
            assert!(plan.clip_x >= 0.0 && plan.clip_y >= 0.0);
            assert!(plan.clip_x + plan.clip_w <= plan.out_w + 1e-9);
            assert!(plan.clip_y + plan.clip_h <= plan.out_h + 1e-9);
        }
    }

    #[test]
    fn unified_scale_stays_at_one_when_content_fits() {
        let plan = plan_layer1(
            300.0,
            400.0,
            0.0,
            FULL_CONTENT_BOX,
            &opts(MarginMode::KeepSize, true),
            false,
            (300.0, 400.0),
        );
        assert_eq!(plan.scale, 1.0);
        assert_eq!((plan.clip_w, plan.clip_h), (300.0, 400.0));
    }

    #[test]
    fn unified_target_canvas_orientation_and_exclusions() {
        let pages = vec![
            (550.0, 350.0, true, false),
            (300.0, 450.0, false, false),
            (280.0, 430.0, false, false),
            (900.0, 900.0, false, true),
        ];
        // KeepSize excludes single-kept and skipped; even-count median uses upper middle (300,450).
        assert_eq!(
            unified_target_size_for_pages(pages.clone(), MarginMode::KeepSize),
            (300.0, 450.0)
        );
        assert_eq!(
            unified_target_size_for_pages(pages.clone(), MarginMode::A4),
            (842.0, 595.0)
        );
        assert_eq!(
            unified_target_size_for_pages(pages, MarginMode::B5),
            (729.0, 516.0)
        );
        // Fallback when everything is excluded in KeepSize mode.
        assert_eq!(
            unified_target_size_for_pages([(120.0, 200.0, true, true)], MarginMode::KeepSize),
            (120.0, 200.0)
        );
    }

    #[test]
    fn skew_threshold_is_inclusive_and_ignores_non_finite_values() {
        assert!(!should_apply_skew(0.199));
        assert!(should_apply_skew(0.20));
        assert!(should_apply_skew(-0.20));
        assert!(!should_apply_skew(f64::NAN));
        assert!(!should_apply_skew(f64::INFINITY));
        assert!(!should_apply_skew(f64::NEG_INFINITY));
    }

    #[test]
    fn tiny_non_finite_and_huge_dimensions_remain_safe() {
        let zero = plan_layer1(
            0.0,
            0.0,
            0.0,
            FULL_CONTENT_BOX,
            &opts(MarginMode::KeepSize, false),
            false,
            (0.0, 0.0),
        );
        assert_eq!((zero.out_w, zero.out_h), (1.0, 1.0));
        assert!(zero.clip_w.is_finite() && zero.clip_h.is_finite());

        let nan = plan_layer1(
            f64::NAN,
            f64::INFINITY,
            f64::NAN,
            FULL_CONTENT_BOX,
            &opts(MarginMode::KeepSize, true),
            false,
            (f64::NAN, 0.0),
        );
        assert_eq!((nan.out_w, nan.out_h), (1.0, 1.0));
        assert_eq!(nan.skew_deg, 0.0);
        assert!(!nan.apply_skew);
        assert!(nan.scale.is_finite() && nan.clip_w.is_finite() && nan.clip_h.is_finite());

        let tiny = plan_layer1(
            0.5,
            0.5,
            0.0,
            box_rect(0.0, 0.0, 1.0, 1.0),
            &opts(MarginMode::Trim, false),
            false,
            (0.5, 0.5),
        );
        assert_eq!((tiny.out_w, tiny.out_h), (1.0, 1.0));

        let huge = plan_layer1(
            100_000.0,
            100_000.0,
            0.0,
            FULL_CONTENT_BOX,
            &opts(MarginMode::KeepSize, true),
            false,
            (50_000.0, 70_000.0),
        );
        assert_eq!((huge.out_w, huge.out_h), (50_000.0, 70_000.0));
        assert!((huge.scale - 0.5).abs() < 1e-12);
        assert!(huge.clip_w.is_finite() && huge.clip_h.is_finite());
    }

    #[test]
    fn plan_is_deterministic_and_does_not_mutate_inputs() {
        let clean = opts(MarginMode::Trim, true);
        let before = clean.clone();
        let content = box_rect(0.1, 0.2, 0.9, 0.8);
        let a = plan_layer1(300.0, 400.0, 1.25, content, &clean, false, (595.0, 842.0));
        let b = plan_layer1(300.0, 400.0, 1.25, content, &clean, false, (595.0, 842.0));
        assert_eq!(a, b);
        assert_eq!(clean, before);
    }
}
