//! Parallel page rendering, spread detection pipeline, and writing-direction analysis.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;
use rayon::prelude::*;

use crate::cancel::check_cancel;
use crate::{PdfukeiError, Result};

use super::decision::{
    DropReason, HalfKeepReason, KeepReason, PageDetection, SplitDecision, SplitReason,
};
use super::direction::{
    aggregate_direction_votes, analyze_writing_direction_vote, detect_direction_from_pdf_metadata,
};
use super::image::{
    analyze_grayscale_gutter, analyze_grayscale_gutter_adaptive, analyze_region_blankness,
    analyze_spread_halves_blankness, analyze_spread_halves_blankness_at,
    find_adaptive_gutter_split, rgba_premul_to_grayscale_on_white, transpose_grayscale,
};
use super::options::{
    DetectedDirection, DetectorConfig, DirectionMode, PageOverride, SplitAxisMode,
};

/// Geometry summary for a single PDF page used during detection.
#[derive(Debug, Clone, Copy)]
pub struct PageMetrics {
    /// 1-based page number.
    pub page_number: usize,
    /// Display width after `/Rotate`.
    pub display_width: f64,
    /// Display height after `/Rotate`.
    pub display_height: f64,
}

impl PageMetrics {
    /// Display aspect ratio (`display_width / display_height`).
    pub fn aspect_ratio(self) -> f64 {
        if self.display_height <= 0.0 {
            0.0
        } else {
            self.display_width / self.display_height
        }
    }
}

/// Minimum short/long side (pt) for a single page to qualify as a top/bottom spread
/// by size alone. Both are required: US Legal (612x1008) passes the long side only.
const LARGE_SHORT_SIDE_PT: f64 = 680.0;
const LARGE_LONG_SIDE_PT: f64 = 950.0;
/// Display height / width at or above which a page is treated as a stacked 2-up.
const TALL_2UP_RATIO: f64 = 1.85;
/// Relative tolerance when matching a half-page to another page of the same file.
const HALF_SIZE_TOLERANCE: f64 = 0.15;
/// Pages smaller than this never qualify through the same-file half-size rule
/// (keeps small memos and receipts single).
const HALF_RULE_MIN_SHORT_SIDE_PT: f64 = 400.0;
const HALF_RULE_MIN_LONG_SIDE_PT: f64 = 700.0;
/// Maximum long side for the detector's visual render pass and the clean
/// analysis path (post-dewarp Layer 1 grayscale downscaling, and the
/// `ANALYSIS_DPI` / `analysis_render_scale` cap in `clean::compose`;
/// single source of truth).
pub(crate) const MAX_ANALYSIS_DIM_PX: f64 = 2048.0;

fn within_tolerance(actual: f64, expected: f64) -> bool {
    expected > 0.0 && ((actual - expected).abs() / expected) <= HALF_SIZE_TOLERANCE
}

/// Whether page `idx` may be analysed as a top/bottom spread.
///
/// Safety gate for automatic top/bottom detection: `Auto` only admits tall pages
/// that are large, are twice the size of another page of the same file, or are
/// extremely elongated, and never without the visual check.
pub fn is_portrait_split_candidate(
    metrics: &[PageMetrics],
    idx: usize,
    config: &DetectorConfig,
) -> bool {
    let Some(m) = metrics.get(idx) else {
        return false;
    };
    match config.split_axis {
        SplitAxisMode::LeftRight => return false,
        SplitAxisMode::TopBottom => return true,
        SplitAxisMode::Auto => {}
    }
    if config.no_visual {
        return false;
    }
    let (w, h) = (m.display_width, m.display_height);
    // Wide pages (including squares at ratio 1.0 with the default threshold) stay left/right.
    if !(w.is_finite() && h.is_finite()) || w <= 0.0 || h <= w || m.aspect_ratio() >= config.ratio {
        return false;
    }
    let (short, long) = (w.min(h), w.max(h));
    if short >= LARGE_SHORT_SIDE_PT && long >= LARGE_LONG_SIDE_PT {
        return true;
    }
    if h / w >= TALL_2UP_RATIO {
        return true;
    }
    if short < HALF_RULE_MIN_SHORT_SIDE_PT || long < HALF_RULE_MIN_LONG_SIDE_PT {
        return false;
    }
    let half = h / 2.0;
    metrics.iter().enumerate().any(|(j, o)| {
        j != idx
            && ((within_tolerance(o.display_width, w) && within_tolerance(o.display_height, half))
                || (within_tolerance(o.display_width, half)
                    && within_tolerance(o.display_height, w)))
    })
}

/// Map a decision computed on the transposed image back to the top/bottom axis
/// (transposed left is the original top, transposed right the original bottom).
fn transposed_to_top_bottom(decision: SplitDecision) -> SplitDecision {
    match decision {
        SplitDecision::SplitSpread(r) => SplitDecision::SplitVerticalSpread(r),
        SplitDecision::KeepLeftOnly(r) => SplitDecision::KeepTopOnly(r),
        SplitDecision::KeepRightOnly(r) => SplitDecision::KeepBottomOnly(r),
        other => other,
    }
}

/// Combined document-level detection result (per-page decisions + writing direction).
#[derive(Debug, Clone)]
pub struct DocumentAnalysis {
    pub detections: Vec<PageDetection>,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
}

/// Per-page vertical vs horizontal text projection vote.
#[derive(Debug, Clone, Copy, Default)]
pub struct OrientationVote {
    pub vertical_score: f64,
    pub horizontal_score: f64,
    pub usable: bool,
}

/// Blankness statistics for a rectangular region of a grayscale page image.
#[derive(Debug, Clone, Copy)]
pub struct RegionBlankness {
    pub stddev: f64,
    pub dark_ratio: f64,
    pub is_blank: bool,
}

/// Number of leading pages sampled for visual writing-direction voting.
const DIRECTION_SAMPLE_LIMIT: usize = 6;

/// Run the full detection pipeline across all pages (including writing direction and exam-format heuristics).
pub fn analyze_document(
    doc: &Document,
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: &DetectorConfig,
) -> Result<DocumentAnalysis> {
    analyze_document_with_cancel(doc, pdf_bytes, metrics, config, None)
}

/// Like [`analyze_document`], checking `cancel` at page boundaries.
pub fn analyze_document_with_cancel(
    doc: &Document,
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: &DetectorConfig,
    cancel: Option<&AtomicBool>,
) -> Result<DocumentAnalysis> {
    check_cancel(cancel)?;
    let has_manual_split_override = config.adaptive_gutter
        && config.page_overrides.values().any(|o| {
            matches!(
                o,
                PageOverride::ForceSplit
                    | PageOverride::ForceLeftOnly
                    | PageOverride::ForceRightOnly
                    | PageOverride::ForceSplitTopBottom
                    | PageOverride::ForceTopOnly
                    | PageOverride::ForceBottomOnly
            )
        });
    let needs_visual_spread = !config.no_visual
        && (config.drop_blank_pages
            || has_manual_split_override
            || (!config.no_split
                && (metrics.iter().any(|m| m.aspect_ratio() >= config.ratio)
                    || (0..metrics.len())
                        .any(|i| is_portrait_split_candidate(metrics, i, config)))));
    let metadata_direction = detect_direction_from_pdf_metadata(doc);
    let needs_visual_direction = !config.no_visual
        && config.direction_mode == DirectionMode::Auto
        && metadata_direction.is_none();

    let hayro_pdf = if needs_visual_spread || needs_visual_direction {
        Some(Pdf::new(pdf_bytes).map_err(|e| {
            PdfukeiError::VisualRender(format!("Failed to parse PDF for visual analysis: {e:?}"))
        })?)
    } else {
        None
    };

    let render_ctx = VisualRenderContext {
        pdf: hayro_pdf.as_ref(),
        interpreter: InterpreterSettings::default(),
        render: RenderSettings::default(),
        pixmap: PixmapSettings {
            x_scale: 1.0,
            y_scale: 1.0,
            ..Default::default()
        },
    };

    let per_page: Vec<Result<(PageDetection, OrientationVote)>> = metrics
        .par_iter()
        .enumerate()
        .map_init(RenderCache::new, |cache, (idx, m)| {
            check_cancel(cancel)?;
            Ok(analyze_single_page(
                idx,
                metrics,
                m,
                config,
                &render_ctx,
                cache,
                needs_visual_direction,
            ))
        })
        .collect();

    let mut detections = Vec::with_capacity(per_page.len());
    let mut total_v = 0.0;
    let mut total_h = 0.0;
    let mut usable_pages = 0usize;

    for page_result in per_page {
        let (det, vote) = page_result?;
        detections.push(det);
        if vote.usable {
            total_v += vote.vertical_score;
            total_h += vote.horizontal_score;
            usable_pages += 1;
        }
    }

    let (detected_direction, auto_reason) = metadata_direction
        .unwrap_or_else(|| aggregate_direction_votes(total_v, total_h, usable_pages));

    let (effective_rtl, direction_reason) = match config.direction_mode {
        DirectionMode::Auto => (detected_direction.is_rtl(), auto_reason),
        DirectionMode::Rtl => (true, "手動指定: 右開き（右 → 左）".to_string()),
        DirectionMode::Ltr => (false, "手動指定: 左開き（左 → 右）".to_string()),
    };

    Ok(DocumentAnalysis {
        detections,
        detected_direction,
        effective_rtl,
        direction_reason,
    })
}

/// Long-side pixel cap for the detector's visual pass is shared with the
/// clean analysis path (`MAX_ANALYSIS_DIM_PX`). Normal pages render at 1px/pt;
/// only pathologically large `/MediaBox` pages are downscaled.
struct VisualRenderContext<'a> {
    pdf: Option<&'a Pdf>,
    interpreter: InterpreterSettings,
    render: RenderSettings,
    pixmap: PixmapSettings,
}

impl<'a> VisualRenderContext<'a> {
    fn render_grayscale(
        &self,
        cache: &RenderCache<'a>,
        idx: usize,
    ) -> std::result::Result<(Vec<f64>, usize, usize), String> {
        let pdf = self.pdf.ok_or_else(|| "renderer unavailable".to_string())?;
        let pages = pdf.pages();
        let page = pages
            .get(idx)
            .ok_or_else(|| format!("page index {idx} out of range"))?;
        let (w_pt, h_pt) = page.render_dimensions();
        if !w_pt.is_finite() || !h_pt.is_finite() || w_pt <= 0.0 || h_pt <= 0.0 {
            return Err(format!(
                "page render dimensions are invalid: {w_pt}x{h_pt} pt"
            ));
        }
        let max_side = w_pt.max(h_pt);
        let max_render_dim = MAX_ANALYSIS_DIM_PX as f32;
        let pixmap_settings = if max_side.is_finite() && max_side > max_render_dim {
            let scale = (max_render_dim / max_side).max(1.0 / max_side);
            PixmapSettings {
                x_scale: self.pixmap.x_scale * scale,
                y_scale: self.pixmap.y_scale * scale,
                ..self.pixmap
            }
        } else {
            self.pixmap
        };
        let pixmap = render(
            page,
            cache,
            &self.interpreter,
            &self.render,
            &pixmap_settings,
        );
        let width = pixmap.width() as usize;
        let height = pixmap.height() as usize;
        let gray = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice());
        Ok((gray, width, height))
    }
}

type RenderedGray = (Vec<f64>, usize, usize);

/// Decide whether a rendered page is blank (dropped) or kept when blank dropping is active.
fn blank_page_decision(
    rendered: Option<std::result::Result<RenderedGray, String>>,
    keep_reason: KeepReason,
) -> (SplitDecision, Option<RenderedGray>, bool) {
    match rendered {
        Some(Ok((gray, width, height))) => {
            let blank = analyze_region_blankness(&gray, width, height, 0.04, 0.96, 0.04, 0.96);
            if blank.is_blank {
                (
                    SplitDecision::DropPage(DropReason::BlankPage {
                        page_stddev: blank.stddev,
                    }),
                    Some((gray, width, height)),
                    true,
                )
            } else {
                (
                    SplitDecision::KeepSingle(keep_reason),
                    Some((gray, width, height)),
                    false,
                )
            }
        }
        _ => (SplitDecision::KeepSingle(keep_reason), None, false),
    }
}

/// Run gutter + half-blankness analysis for a spread, transposing for top-bottom pages.
fn analyze_spread_regions(
    gray: &[f64],
    width: usize,
    height: usize,
    transposed: bool,
    config: &DetectorConfig,
) -> (SplitDecision, Option<f64>, RegionBlankness, RegionBlankness) {
    let transposed_buf;
    let (buf, buf_w, buf_h) = if transposed {
        // Transposing turns a horizontal gutter into a vertical one so the
        // column-based analyzers work unchanged for top-bottom splits.
        transposed_buf = transpose_grayscale(gray, width, height);
        (&transposed_buf[..], height, width)
    } else {
        (gray, width, height)
    };
    let base_dec = if config.adaptive_gutter {
        analyze_grayscale_gutter_adaptive(buf, buf_w, buf_h, config.gutter_threshold)
    } else {
        analyze_grayscale_gutter(buf, buf_w, buf_h, config.gutter_threshold)
    };
    let split_frac = if config.adaptive_gutter && matches!(base_dec, SplitDecision::SplitSpread(_))
    {
        find_adaptive_gutter_split(buf, buf_w, buf_h, config.gutter_threshold)
    } else {
        None
    };
    let (first_blank, second_blank) = if config.adaptive_gutter {
        analyze_spread_halves_blankness_at(buf, buf_w, buf_h, split_frac.unwrap_or(0.5))
    } else {
        analyze_spread_halves_blankness(buf, buf_w, buf_h)
    };
    (base_dec, split_frac, first_blank, second_blank)
}

fn analyze_single_page<'a>(
    idx: usize,
    all_metrics: &[PageMetrics],
    metric: &PageMetrics,
    config: &DetectorConfig,
    render_ctx: &VisualRenderContext<'a>,
    cache: &RenderCache<'a>,
    needs_visual_direction: bool,
) -> (PageDetection, OrientationVote) {
    let aspect_ratio = metric.aspect_ratio();
    let override_val = config.page_overrides.get(&metric.page_number).copied();

    let mut rendered_gray: Option<(Vec<f64>, usize, usize)> = None;
    let mut whole_page_blank = false;
    let mut left_half_blank = false;
    let mut right_half_blank = false;
    let mut top_half_blank = false;
    let mut bottom_half_blank = false;
    let mut split_frac: Option<f64> = None;

    let auto_decision = if config.no_split {
        let rendered = (config.drop_blank_pages && !config.no_visual)
            .then(|| render_ctx.render_grayscale(cache, idx));
        let (decision, gray, blank) = blank_page_decision(rendered, KeepReason::SplitDisabled);
        rendered_gray = gray;
        whole_page_blank = blank;
        decision
    } else if is_portrait_split_candidate(all_metrics, idx, config) {
        if config.no_visual {
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly)
        } else {
            match render_ctx.render_grayscale(cache, idx) {
                Ok((gray, w, h)) => {
                    let (base_dec, local_split_frac, top_blank, bottom_blank) =
                        analyze_spread_regions(&gray, w, h, true, config);
                    split_frac = local_split_frac;
                    top_half_blank = top_blank.is_blank;
                    bottom_half_blank = bottom_blank.is_blank;
                    let refined = refine_wide_page_decision(
                        base_dec,
                        config.drop_blank_pages,
                        top_blank,
                        bottom_blank,
                        &mut whole_page_blank,
                    );
                    rendered_gray = Some((gray, w, h));
                    transposed_to_top_bottom(refined)
                }
                Err(message) => SplitDecision::KeepSingle(KeepReason::RenderError { message }),
            }
        }
    } else if aspect_ratio < config.ratio {
        let rendered = (config.drop_blank_pages && !config.no_visual)
            .then(|| render_ctx.render_grayscale(cache, idx));
        let (decision, gray, blank) =
            blank_page_decision(rendered, KeepReason::AspectRatioBelowThreshold);
        rendered_gray = gray;
        whole_page_blank = blank;
        decision
    } else if config.no_visual {
        SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)
    } else {
        match render_ctx.render_grayscale(cache, idx) {
            Ok((gray, w, h)) => {
                let (base_dec, local_split_frac, l_blank, r_blank) =
                    analyze_spread_regions(&gray, w, h, false, config);
                split_frac = local_split_frac;
                left_half_blank = l_blank.is_blank;
                right_half_blank = r_blank.is_blank;

                let final_dec = refine_wide_page_decision(
                    base_dec,
                    config.drop_blank_pages,
                    l_blank,
                    r_blank,
                    &mut whole_page_blank,
                );
                rendered_gray = Some((gray, w, h));
                final_dec
            }
            Err(message) => SplitDecision::KeepSingle(KeepReason::RenderError { message }),
        }
    };

    let mut vote = OrientationVote::default();
    if needs_visual_direction && idx < DIRECTION_SAMPLE_LIMIT {
        let skip_for_dir = whole_page_blank
            || matches!(
                auto_decision,
                SplitDecision::KeepSingle(
                    KeepReason::BlankPage { .. } | KeepReason::AnswerSheetGrid { .. }
                ) | SplitDecision::DropPage(_)
            );
        if !skip_for_dir {
            if rendered_gray.is_none()
                && let Ok(r) = render_ctx.render_grayscale(cache, idx)
            {
                rendered_gray = Some(r);
            }
            if let Some((ref gray, w, h)) = rendered_gray {
                let is_spread = matches!(
                    auto_decision,
                    SplitDecision::SplitSpread(_)
                        | SplitDecision::KeepLeftOnly(_)
                        | SplitDecision::KeepRightOnly(_)
                );
                vote = analyze_writing_direction_vote(gray, w, h, is_spread);
            }
        }
    }

    let decision = apply_manual_override(override_val, &auto_decision);

    if config.adaptive_gutter
        && !config.no_visual
        && split_frac.is_none()
        && matches!(
            decision,
            SplitDecision::SplitSpread(_)
                | SplitDecision::KeepLeftOnly(_)
                | SplitDecision::KeepRightOnly(_)
                | SplitDecision::SplitVerticalSpread(_)
                | SplitDecision::KeepTopOnly(_)
                | SplitDecision::KeepBottomOnly(_)
        )
    {
        if rendered_gray.is_none()
            && let Ok(r) = render_ctx.render_grayscale(cache, idx)
        {
            rendered_gray = Some(r);
        }
        if let Some((ref gray, w, h)) = rendered_gray {
            split_frac = if decision.axis() == crate::geometry::SplitAxis::TopBottom {
                // Transposing turns the horizontal gutter into a vertical one, so the
                // existing column-based search yields the fraction from the top edge.
                let transposed = transpose_grayscale(gray, w, h);
                find_adaptive_gutter_split(&transposed, h, w, config.gutter_threshold)
            } else {
                find_adaptive_gutter_split(gray, w, h, config.gutter_threshold)
            };
        }
    }

    (
        PageDetection {
            page_number: metric.page_number,
            aspect_ratio,
            decision,
            auto_decision,
            manual_override: override_val,
            whole_page_blank,
            left_half_blank,
            right_half_blank,
            top_half_blank,
            bottom_half_blank,
            split_frac,
        },
        vote,
    )
}

fn refine_wide_page_decision(
    base: SplitDecision,
    drop_blank_pages: bool,
    left_blank: RegionBlankness,
    right_blank: RegionBlankness,
    whole_page_blank: &mut bool,
) -> SplitDecision {
    match base {
        SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev }) => {
            *whole_page_blank = true;
            if drop_blank_pages {
                SplitDecision::DropPage(DropReason::BlankPage { page_stddev })
            } else {
                SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev })
            }
        }
        SplitDecision::SplitSpread(reason) if drop_blank_pages => {
            match (left_blank.is_blank, right_blank.is_blank) {
                (true, true) => {
                    *whole_page_blank = true;
                    SplitDecision::DropPage(DropReason::BlankPage {
                        page_stddev: left_blank.stddev.max(right_blank.stddev),
                    })
                }
                (false, true) => SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank {
                    blank_half_stddev: right_blank.stddev,
                }),
                (true, false) => SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank {
                    blank_half_stddev: left_blank.stddev,
                }),
                (false, false) => SplitDecision::SplitSpread(reason),
            }
        }
        other => other,
    }
}

fn apply_manual_override(
    override_val: Option<PageOverride>,
    auto_decision: &SplitDecision,
) -> SplitDecision {
    match override_val {
        Some(PageOverride::ForceSplit) => SplitDecision::SplitSpread(SplitReason::ManualOverride),
        Some(PageOverride::ForceKeep) => SplitDecision::KeepSingle(KeepReason::ManualOverride),
        Some(PageOverride::ForceLeftOnly) => {
            SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceRightOnly) => {
            SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceDrop) => SplitDecision::DropPage(DropReason::ManualOverride),
        Some(PageOverride::ForceSplitTopBottom) => {
            SplitDecision::SplitVerticalSpread(SplitReason::ManualOverride)
        }
        Some(PageOverride::ForceTopOnly) => {
            SplitDecision::KeepTopOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceBottomOnly) => {
            SplitDecision::KeepBottomOnly(HalfKeepReason::ManualOverride)
        }
        None => auto_decision.clone(),
    }
}

#[cfg(test)]
mod portrait_candidate_tests {
    use super::*;

    fn pm(n: usize, w: f64, h: f64) -> PageMetrics {
        PageMetrics {
            page_number: n,
            display_width: w,
            display_height: h,
        }
    }

    fn solo(w: f64, h: f64, config: &DetectorConfig) -> bool {
        is_portrait_split_candidate(&[pm(1, w, h)], 0, config)
    }

    #[test]
    fn size_and_ratio_boundaries_in_auto_mode() {
        let c = DetectorConfig::default();
        // Standalone pages that must stay single.
        for (w, h) in [
            (595.0, 842.0),  // A4
            (516.0, 729.0),  // B5
            (612.0, 792.0),  // Letter
            (612.0, 1008.0), // US Legal: long side passes, short side does not
            (200.0, 280.0),  // small memo
            (800.0, 800.0),  // square: left/right wins
            (300.0, 551.0),  // ratio 1.84
        ] {
            assert!(!solo(w, h, &c), "{w}x{h} must not be a candidate");
        }
        // Standalone pages that qualify.
        for (w, h) in [
            (729.0, 1032.0), // B4
            (842.0, 1191.0), // A3
            (792.0, 1224.0), // Tabloid
            (300.0, 556.0),  // ratio 1.853
        ] {
            assert!(solo(w, h, &c), "{w}x{h} must be a candidate");
        }
    }

    #[test]
    fn same_file_half_size_match_uses_fifteen_percent_tolerance() {
        let c = DetectorConfig::default();
        // Double-size page next to an A4-landscape-sized sibling (w x h/2 = 595 x 421).
        let pages = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0)];
        assert!(is_portrait_split_candidate(&pages, 0, &c));
        // Rotated sibling (h/2 x w).
        let pages = [pm(1, 595.0, 842.0), pm(2, 421.0, 595.0)];
        assert!(is_portrait_split_candidate(&pages, 0, &c));
        // Just inside / outside +-15% of the half height (421).
        let inside = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0 * 1.14)];
        assert!(is_portrait_split_candidate(&inside, 0, &c));
        let outside = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0 * 1.2)];
        assert!(!is_portrait_split_candidate(&outside, 0, &c));
        // A page never matches itself.
        assert!(!is_portrait_split_candidate(&[pm(1, 595.0, 842.0)], 0, &c));
    }

    #[test]
    fn axis_mode_and_no_visual_gate_candidates() {
        let a4 = pm(1, 595.0, 842.0);
        let lr = DetectorConfig {
            split_axis: SplitAxisMode::LeftRight,
            ..DetectorConfig::default()
        };
        assert!(!is_portrait_split_candidate(
            &[pm(1, 842.0, 1191.0)],
            0,
            &lr
        ));
        let tb = DetectorConfig {
            split_axis: SplitAxisMode::TopBottom,
            ..DetectorConfig::default()
        };
        assert!(is_portrait_split_candidate(&[a4], 0, &tb));
        let auto_no_visual = DetectorConfig {
            no_visual: true,
            ..DetectorConfig::default()
        };
        assert!(!is_portrait_split_candidate(
            &[pm(1, 842.0, 1191.0)],
            0,
            &auto_no_visual
        ));
        let tb_no_visual = DetectorConfig {
            no_visual: true,
            split_axis: SplitAxisMode::TopBottom,
            ..DetectorConfig::default()
        };
        assert!(is_portrait_split_candidate(&[a4], 0, &tb_no_visual));
    }

    #[test]
    fn transposed_decisions_map_left_to_top_and_right_to_bottom() {
        let half = HalfKeepReason::OtherHalfBlank {
            blank_half_stddev: 1.0,
        };
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::KeepLeftOnly(half.clone())),
            SplitDecision::KeepTopOnly(half.clone())
        );
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::KeepRightOnly(half.clone())),
            SplitDecision::KeepBottomOnly(half)
        );
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)),
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly)
        );
    }
}

#[cfg(test)]
mod analysis_rule_tests {
    use super::*;

    fn synthetic_spread_gray() -> (Vec<f64>, usize, usize) {
        let w = 200;
        let h = 100;
        let mut gray = vec![250.0; w * h];
        for y in 0..h {
            for x in 96..104 {
                gray[y * w + x] = 140.0;
            }
        }
        for y in 15..85 {
            for x in 10..85 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
            for x in 115..190 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
        }
        (gray, w, h)
    }

    fn assert_region_eq(a: RegionBlankness, b: RegionBlankness) {
        assert!((a.stddev - b.stddev).abs() < 1e-9, "{a:?} vs {b:?}");
        assert!(
            (a.dark_ratio - b.dark_ratio).abs() < 1e-12,
            "{a:?} vs {b:?}"
        );
        assert_eq!(a.is_blank, b.is_blank, "{a:?} vs {b:?}");
    }

    #[test]
    fn blank_page_decision_drops_blank_and_keeps_non_blank_or_error() {
        let (w, h) = (100usize, 80usize);
        let white = vec![255.0; w * h];
        let (decision, gray, blank) =
            blank_page_decision(Some(Ok((white, w, h))), KeepReason::SplitDisabled);
        assert!(matches!(
            decision,
            SplitDecision::DropPage(DropReason::BlankPage { .. })
        ));
        assert!(blank);
        assert!(gray.is_some());

        let gradient: Vec<f64> = (0..w * h).map(|i| (i % w) as f64 * 2.5).collect();
        let (decision, gray, blank) = blank_page_decision(
            Some(Ok((gradient, w, h))),
            KeepReason::AspectRatioBelowThreshold,
        );
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
        );
        assert!(!blank);
        assert!(gray.is_some());

        let (decision, gray, blank) = blank_page_decision(
            Some(Err("render failed".to_string())),
            KeepReason::AspectRatioBelowThreshold,
        );
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
        );
        assert!(!blank);
        assert!(gray.is_none());

        let (decision, gray, blank) = blank_page_decision(None, KeepReason::SplitDisabled);
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::SplitDisabled)
        );
        assert!(!blank);
        assert!(gray.is_none());
    }

    #[test]
    fn spread_regions_match_between_lr_and_transposed_tb_inputs() {
        let (wide, w, h) = synthetic_spread_gray();
        let tall = transpose_grayscale(&wide, w, h); // dimensions: h wide x w tall
        let config = DetectorConfig {
            adaptive_gutter: true,
            ..DetectorConfig::default()
        };

        let (lr_dec, lr_frac, lr_a, lr_b) = analyze_spread_regions(&wide, w, h, false, &config);
        let (tb_dec, tb_frac, tb_a, tb_b) = analyze_spread_regions(&tall, h, w, true, &config);

        assert!(
            matches!(lr_dec, SplitDecision::SplitSpread(_)),
            "{lr_dec:?}"
        );
        assert_eq!(lr_dec, tb_dec);
        assert_eq!(lr_frac, tb_frac);
        assert_region_eq(lr_a, tb_a);
        assert_region_eq(lr_b, tb_b);
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    #[test]
    fn analyze_document_with_cancel_stops_when_flag_is_set() {
        let flag = AtomicBool::new(true);
        let err = analyze_document_with_cancel(
            &Document::new(),
            Arc::new(Vec::new()),
            &[],
            &DetectorConfig::default(),
            Some(&flag),
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));
        let flag_false = AtomicBool::new(false);
        let analysis = analyze_document_with_cancel(
            &Document::new(),
            Arc::new(Vec::new()),
            &[],
            &DetectorConfig {
                no_visual: true,
                ..DetectorConfig::default()
            },
            Some(&flag_false),
        )
        .unwrap();
        assert!(analysis.detections.is_empty());
    }
}
