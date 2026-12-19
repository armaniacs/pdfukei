//! Lossless Form XObject composition, CTM straightening, border clipping, and margin unification (Layer 1).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::detector::rgba_premul_to_grayscale_on_white;
use crate::geometry::{PdfRect, Rotation};
use crate::pdf_obj::deref_object;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::border::detect_content_box;
use super::deskew::{detect_skew_deg, rotate_gray_upright};
use super::dewarp::{DewarpStatus, ResolvedPageDewarp};
use super::{
    CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, CleanSummaryDto, MarginMode,
    NormalizedRect,
};

/// PDF 2D row-vector affine transform `[a, b, c, d, e, f]`:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
pub(crate) type Affine2D = [f64; 6];

pub(crate) const ANALYSIS_DPI: f32 = 150.0;
const MAX_ANALYSIS_DIM_PX: f32 = 2048.0;
pub(crate) const SKEW_APPLY_MIN_ABS_DEG: f64 = 0.20;
/// Upper bound for a single decompressed page content stream (memory/DoS guard).
const MAX_DECOMPRESSED_PAGE_BYTES: usize = 512 * 1024 * 1024;

const A4_PORTRAIT_PT: (f64, f64) = (595.0, 842.0);
const B5_PORTRAIT_PT: (f64, f64) = (516.0, 729.0);

/// Compose two PDF row-vector affine transforms: apply `m1` first, then `m2`.
pub(crate) fn affine_mul(m1: Affine2D, m2: Affine2D) -> Affine2D {
    let [a1, b1, c1, d1, e1, f1] = m1;
    let [a2, b2, c2, d2, e2, f2] = m2;
    [
        a1 * a2 + b1 * c2,
        a1 * b2 + b1 * d2,
        c1 * a2 + d1 * c2,
        c1 * b2 + d1 * d2,
        e1 * a2 + f1 * c2 + e2,
        e1 * b2 + f1 * d2 + f2,
    ]
}

/// Transform a point `(x, y)` using PDF row-vector matrix `m`.
#[cfg(test)]
pub(crate) fn affine_apply(m: Affine2D, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Matrix `M_upright` mapping Form coordinates inside `crop_box` viewed under `rot`
/// into upright bottom-left-origin PDF coordinates `[0..W_disp, 0..H_disp]`.
pub(crate) fn m_upright(crop_box: PdfRect, rot: Rotation) -> Affine2D {
    match rot {
        Rotation::Deg0 => [1.0, 0.0, 0.0, 1.0, -crop_box.x0, -crop_box.y0],
        Rotation::Deg90 => [0.0, -1.0, 1.0, 0.0, -crop_box.y0, crop_box.x1],
        Rotation::Deg180 => [-1.0, 0.0, 0.0, -1.0, crop_box.x1, crop_box.y1],
        Rotation::Deg270 => [0.0, 1.0, -1.0, 0.0, crop_box.y1, -crop_box.x0],
    }
}

/// Matrix `M_deskew` counter-clockwise rotating around upright center `(w_disp/2, h_disp/2)`
/// by `+skew_deg` to remove a clockwise screen-space content tilt of `+skew_deg`.
pub(crate) fn m_deskew(w_disp: f64, h_disp: f64, skew_deg: f64) -> Affine2D {
    if skew_deg.abs() < SKEW_APPLY_MIN_ABS_DEG {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    }
    let phi = skew_deg.to_radians();
    let (c, s) = (phi.cos(), phi.sin());
    let cx = w_disp * 0.5;
    let cy = h_disp * 0.5;
    [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy]
}

/// Uniform scale and translation placement matrix `M_place`.
pub(crate) fn m_place(scale: f64, ox: f64, oy: f64) -> Affine2D {
    [scale, 0.0, 0.0, scale, ox, oy]
}

#[derive(Debug, Clone)]
struct PlannedPage {
    page_id: ObjectId,
    output_page_number: usize,
    /// Output page comes from an input page kept as a single page (`KeepSingle`).
    single_kept: bool,
    orig_crop: PdfRect,
    orig_rot: Rotation,
    w_disp: f64,
    h_disp: f64,
    skipped: Option<CleanSkipReason>,
    skew_deg: f64,
    content_box: NormalizedRect,
}

/// Apply lossless Layer 1 geometry composition (deskew + border clip + margin unification)
/// across all output pages in `doc`, updating `output_layout` to unified upright `Rotation::Deg0`.
pub(crate) fn apply_layer1_clean(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
) -> Result<CleanReport> {
    check_compose_cancel(cancel)?;
    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ordered_page_ids.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 1 page count mismatch (doc={}, layout={})",
            ordered_page_ids.len(),
            output_layout.len()
        )));
    }
    if single_kept.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 1 single-page flag count mismatch (flags={}, layout={})",
            single_kept.len(),
            output_layout.len()
        )));
    }

    let full_box = NormalizedRect {
        x0: 0.0,
        y0: 0.0,
        x1: 1.0,
        y1: 1.0,
    };

    let mut plans = Vec::with_capacity(output_layout.len());
    let mut warnings = Vec::new();
    let mut need_render_indices = Vec::new();

    for (idx, (layout, &page_id)) in output_layout
        .iter()
        .zip(ordered_page_ids.iter())
        .enumerate()
    {
        check_compose_cancel(cancel)?;
        let out_num = layout.output_page_number;
        let (w_disp, h_disp) = layout.crop_box.display_size(layout.rotation);
        let ov = clean.page_overrides.get(&out_num);
        let manual_box = ov.and_then(|o| o.content_box);

        let skipped = if ov.is_some_and(|o| o.no_clean) {
            Some(CleanSkipReason::UserOverride)
        } else if page_has_non_empty_annots(doc, page_id)? {
            warnings.push(format!(
                "Warning: output page {out_num} (from input page {}) contains /Annots; skipped clean composition",
                layout.source_input_page
            ));
            Some(CleanSkipReason::Annotations)
        } else if page_has_non_default_user_unit(doc, page_id)? {
            warnings.push(format!(
                "Warning: output page {out_num} (from input page {}) has non-default /UserUnit; skipped clean composition",
                layout.source_input_page
            ));
            Some(CleanSkipReason::UserUnit)
        } else {
            None
        };

        let dewarp_applied = resolved_dewarp
            .get(&out_num)
            .is_some_and(|d| d.status == DewarpStatus::Applied);
        if skipped.is_none()
            && !dewarp_applied
            && (clean.deskew || (clean.crop_border && manual_box.is_none()))
        {
            need_render_indices.push(idx);
        }

        plans.push(PlannedPage {
            page_id,
            output_page_number: out_num,
            single_kept: single_kept[idx],
            orig_crop: layout.crop_box,
            orig_rot: layout.rotation,
            w_disp,
            h_disp,
            skipped,
            skew_deg: 0.0,
            content_box: manual_box.unwrap_or(full_box),
        });
    }

    if !need_render_indices.is_empty() {
        analyze_pages_150dpi(doc, &need_render_indices, &mut plans, clean, cancel)?;
    }

    let unified_canvas = unified_target_size(&plans, clean.margin_mode);

    let mut dto_pages = Vec::with_capacity(plans.len());
    for (idx, plan) in plans.iter().enumerate() {
        check_compose_cancel(cancel)?;
        let layout = &mut output_layout[idx];
        if let Some(reason) = plan.skipped {
            dto_pages.push(CleanPageDto {
                output_page_number: layout.output_page_number,
                source_input_page: layout.source_input_page,
                skew_deg: 0.0,
                content_box: None,
                detected_color_space: None,
                effective_clean_mode: None,
                skipped_reason: Some(reason),
                dewarp_status: None,
                dewarp_curvature: None,
                dewarp_mesh: None,
                ink_black_point: None,
                ink_applied: None,
                figure_protected_ratio: None,
            });
            continue;
        }
        if resolved_dewarp
            .get(&plan.output_page_number)
            .is_some_and(|d| d.status == DewarpStatus::Applied)
        {
            // Dewarped pages run Layer 1 geometry (deskew/crop/unify) after unrolling in Layer 2.
            dto_pages.push(CleanPageDto {
                output_page_number: layout.output_page_number,
                source_input_page: layout.source_input_page,
                skew_deg: 0.0,
                content_box: None,
                detected_color_space: None,
                effective_clean_mode: None,
                skipped_reason: None,
                dewarp_status: None,
                dewarp_curvature: None,
                dewarp_mesh: None,
                ink_black_point: None,
                ink_applied: None,
                figure_protected_ratio: None,
            });
            continue;
        }
        compose_planned_page(doc, layout, plan, unified_canvas, clean)?;
        dto_pages.push(clean_page_dto(layout, plan, None));
    }

    Ok(CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: true,
            layer2_enabled: false,
            pages: dto_pages,
        },
        warnings,
    })
}

fn clean_page_dto(
    layout: &OutputPageLayout,
    plan: &PlannedPage,
    skipped_reason: Option<CleanSkipReason>,
) -> CleanPageDto {
    CleanPageDto {
        output_page_number: layout.output_page_number,
        source_input_page: layout.source_input_page,
        skew_deg: (plan.skew_deg * 100.0).round() / 100.0,
        content_box: Some([
            plan.content_box.x0,
            plan.content_box.y0,
            plan.content_box.x1,
            plan.content_box.y1,
        ]),
        detected_color_space: None,
        effective_clean_mode: None,
        skipped_reason,
        dewarp_status: None,
        dewarp_curvature: None,
        dewarp_mesh: None,
        ink_black_point: None,
        ink_applied: None,
        figure_protected_ratio: None,
    }
}

fn compose_planned_page(
    doc: &mut Document,
    layout: &mut OutputPageLayout,
    plan: &PlannedPage,
    unified_canvas: (f64, f64),
    clean: &CleanOptions,
) -> Result<()> {
    let (bx0, bx1, by0, by1) = (
        plan.content_box.x0 * plan.w_disp,
        plan.content_box.x1 * plan.w_disp,
        (1.0 - plan.content_box.y1) * plan.h_disp,
        (1.0 - plan.content_box.y0) * plan.h_disp,
    );
    let cw = (bx1 - bx0).max(1.0);
    let ch = (by1 - by0).max(1.0);

    let (out_w, out_h, scale, ox, oy, clip_x, clip_y, clip_w, clip_h) =
        if clean.margin_mode == MarginMode::Trim {
            (cw, ch, 1.0, -bx0, -by0, 0.0, 0.0, cw, ch)
        } else if clean.unify_margins {
            // Default `keep-size` unification aligns split-derived pages with
            // each other, but must not resize single-page keeps (answer sheets
            // and other non-spread pages) to the spread-half canvas.
            let (tw, th) = if plan.single_kept && clean.margin_mode == MarginMode::KeepSize {
                (plan.w_disp, plan.h_disp)
            } else {
                unified_canvas
            };
            let scale = if cw > tw || ch > th {
                (tw / cw).min(th / ch)
            } else {
                1.0
            };
            let drawn_w = cw * scale;
            let drawn_h = ch * scale;
            let cx0 = (tw - drawn_w) * 0.5;
            let cy0 = (th - drawn_h) * 0.5;
            let ox = cx0 - bx0 * scale;
            let oy = cy0 - by0 * scale;
            (tw, th, scale, ox, oy, cx0, cy0, drawn_w, drawn_h)
        } else {
            // Crop-border and/or deskew only: preserve original display dimensions.
            (plan.w_disp, plan.h_disp, 1.0, 0.0, 0.0, bx0, by0, cw, ch)
        };

    let m_total = affine_mul(
        affine_mul(
            m_upright(plan.orig_crop, plan.orig_rot),
            m_deskew(plan.w_disp, plan.h_disp, plan.skew_deg),
        ),
        m_place(scale, ox, oy),
    );

    rewrite_page_with_form_xobject(
        doc,
        plan.page_id,
        plan.orig_crop,
        [clip_x, clip_y, clip_w, clip_h],
        m_total,
        out_w,
        out_h,
    )?;

    layout.crop_box = PdfRect::new(0.0, 0.0, out_w, out_h);
    layout.rotation = Rotation::Deg0;
    Ok(())
}

/// Apply Layer 1 geometry composition to selected output pages in one analysis
/// pass without rewriting the other pages in the document.
pub(crate) fn apply_layer1_preview_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    single_kept: &[bool],
    clean: &CleanOptions,
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
) -> Result<Vec<Option<CleanSkipReason>>> {
    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ordered_page_ids.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 1 page count mismatch (doc={}, layout={})",
            ordered_page_ids.len(),
            output_layout.len()
        )));
    }
    if indices.is_empty() {
        return Ok(Vec::new());
    }
    for &idx in indices {
        if idx >= output_layout.len() {
            return Err(PdfukeiError::PageOutOfRange {
                page: idx + 1,
                total: output_layout.len(),
            });
        }
    }
    let full_box = NormalizedRect {
        x0: 0.0,
        y0: 0.0,
        x1: 1.0,
        y1: 1.0,
    };
    let mut results = vec![None; indices.len()];
    let mut plans: Vec<PlannedPage> = output_layout
        .iter()
        .zip(ordered_page_ids.iter())
        .enumerate()
        .map(|(i, (layout, &page_id))| {
            let (w_disp, h_disp) = layout.crop_box.display_size(layout.rotation);
            PlannedPage {
                page_id,
                output_page_number: layout.output_page_number,
                single_kept: single_kept.get(i).copied().unwrap_or(false),
                orig_crop: layout.crop_box,
                orig_rot: layout.rotation,
                w_disp,
                h_disp,
                skipped: None,
                skew_deg: 0.0,
                content_box: full_box,
            }
        })
        .collect();
    let mut active_indices = Vec::new();
    let mut need_render_indices = Vec::new();
    for (pos, &idx) in indices.iter().enumerate() {
        let page_id = ordered_page_ids[idx];
        let out_num = output_layout[idx].output_page_number;
        let ov = clean.page_overrides.get(&out_num);
        let manual_box = ov.and_then(|o| o.content_box);
        if ov.is_some_and(|o| o.no_clean) {
            results[pos] = Some(CleanSkipReason::UserOverride);
            continue;
        }
        if page_has_non_empty_annots(doc, page_id)? {
            results[pos] = Some(CleanSkipReason::Annotations);
            continue;
        }
        if page_has_non_default_user_unit(doc, page_id)? {
            results[pos] = Some(CleanSkipReason::UserUnit);
            continue;
        }
        if resolved_dewarp
            .get(&out_num)
            .is_some_and(|d| d.status == DewarpStatus::Applied)
        {
            continue;
        }
        plans[idx].content_box = manual_box.unwrap_or(full_box);
        if clean.deskew || (clean.crop_border && manual_box.is_none()) {
            need_render_indices.push(idx);
        }
        active_indices.push(idx);
    }
    if active_indices.is_empty() {
        return Ok(results);
    }
    if !need_render_indices.is_empty() {
        analyze_pages_150dpi(doc, &need_render_indices, &mut plans, clean, None)?;
    }
    let unified_canvas =
        unified_target_size_for_layout(doc, output_layout, &ordered_page_ids, single_kept, clean)?;
    for idx in active_indices {
        compose_planned_page(
            doc,
            &mut output_layout[idx],
            &plans[idx],
            unified_canvas,
            clean,
        )?;
    }
    Ok(results)
}

fn check_compose_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

fn analyze_pages_150dpi(
    doc: &mut Document,
    indices: &[usize],
    plans: &mut [PlannedPage],
    clean: &CleanOptions,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for Layer 1 analysis: {e}"
        ))
    })?;
    let pdf = Pdf::new(Arc::new(pdf_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to parse split PDF with hayro for Layer 1 analysis: {e:?}"
        ))
    })?;
    let pages = pdf.pages();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    for &idx in indices {
        check_compose_cancel(cancel)?;
        let plan = &mut plans[idx];
        let page = pages.get(idx).ok_or(PdfukeiError::PageOutOfRange {
            page: idx + 1,
            total: pages.len(),
        })?;
        analyze_rendered_page(page, plan, clean, &cache, &interpreter, &render_settings)?;
    }

    Ok(())
}

fn analyze_rendered_page<'a>(
    page: &'a hayro::hayro_syntax::page::Page<'a>,
    plan: &mut PlannedPage,
    clean: &CleanOptions,
    cache: &RenderCache<'a>,
    interpreter: &InterpreterSettings,
    render_settings: &RenderSettings,
) -> Result<()> {
    let (disp_w, disp_h) = page.render_dimensions();
    let base_scale = ANALYSIS_DPI / 72.0;
    let max_side = disp_w.max(disp_h);
    let scale = analysis_render_scale(max_side, base_scale);
    let effective_dpi = f64::from(scale) * 72.0;

    let pixmap = render(
        page,
        cache,
        interpreter,
        render_settings,
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..Default::default()
        },
    );
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let gray = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice());

    if clean.deskew {
        plan.skew_deg = detect_skew_deg(&gray, w, h);
    }

    // Preserve manual --content-box override over automatic border detection.
    let has_manual_box = clean
        .page_overrides
        .get(&plan.output_page_number)
        .is_some_and(|o| o.content_box.is_some());
    if clean.crop_border && !has_manual_box {
        let analysis_img = if plan.skew_deg.abs() >= SKEW_APPLY_MIN_ABS_DEG {
            std::borrow::Cow::Owned(rotate_gray_upright(&gray, w, h, plan.skew_deg))
        } else {
            std::borrow::Cow::Borrowed(gray.as_slice())
        };
        plan.content_box = detect_content_box(&analysis_img, w, h, effective_dpi);
    }
    Ok(())
}

pub(crate) fn analysis_render_scale(max_side_pt: f32, base_scale: f32) -> f32 {
    let max_side_pt = f64::from(max_side_pt);
    if !max_side_pt.is_finite() || max_side_pt <= 0.0 {
        return base_scale;
    }
    let cap = (f64::from(MAX_ANALYSIS_DIM_PX) / max_side_pt).min(f64::from(base_scale));
    let at_least_one_px = (1.0 / max_side_pt).min(f64::from(base_scale));
    cap.max(at_least_one_px) as f32
}

fn unified_target_size(plans: &[PlannedPage], mode: MarginMode) -> (f64, f64) {
    let mut dims: Vec<(f64, f64)> = plans
        .iter()
        .filter(|p| !(mode == MarginMode::KeepSize && (p.single_kept || p.skipped.is_some())))
        .map(|p| (p.w_disp, p.h_disp))
        .collect();
    if dims.is_empty() {
        dims = plans.iter().map(|p| (p.w_disp, p.h_disp)).collect();
    }
    unified_target_size_for_dims(&dims, mode)
}

/// Compute the unified target canvas `(width_pt, height_pt)` across `output_layout`,
/// excluding single-kept and skipped pages in `MarginMode::KeepSize` mode.
pub(crate) fn unified_target_size_for_layout(
    doc: &Document,
    output_layout: &[OutputPageLayout],
    ordered_page_ids: &[ObjectId],
    single_kept: &[bool],
    clean: &CleanOptions,
) -> Result<(f64, f64)> {
    let mut dims: Vec<(f64, f64)> = Vec::new();
    for (i, l) in output_layout.iter().enumerate() {
        let out_num = l.output_page_number;
        let skipped = clean
            .page_overrides
            .get(&out_num)
            .is_some_and(|o| o.no_clean)
            || page_has_non_empty_annots(doc, ordered_page_ids[i])?
            || page_has_non_default_user_unit(doc, ordered_page_ids[i])?;
        if clean.margin_mode == MarginMode::KeepSize
            && (single_kept.get(i).copied().unwrap_or(false) || skipped)
        {
            continue;
        }
        dims.push(l.crop_box.display_size(l.rotation));
    }
    if dims.is_empty() {
        dims = output_layout
            .iter()
            .map(|l| l.crop_box.display_size(l.rotation))
            .collect();
    }
    Ok(unified_target_size_for_dims(&dims, clean.margin_mode))
}

fn unified_target_size_for_dims(dims: &[(f64, f64)], mode: MarginMode) -> (f64, f64) {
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

/// True when the page carries a `/UserUnit` that changes physical sizing
/// (any non-default value or malformed value). A value of exactly 1 is treated
/// as equivalent to the PDF default.
pub(crate) fn page_has_non_default_user_unit(doc: &Document, page_id: ObjectId) -> Result<bool> {
    let dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    let Ok(value) = dict.get(b"UserUnit") else {
        return Ok(false);
    };
    let resolved = deref_object(doc, value)?;
    let unit = match resolved {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r,
        _ => return Ok(true),
    };
    Ok(!(unit.is_finite() && (unit - 1.0).abs() < 1e-9))
}

pub(crate) fn page_has_non_empty_annots(doc: &Document, page_id: ObjectId) -> Result<bool> {
    let dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    let Ok(annots) = dict.get(b"Annots") else {
        return Ok(false);
    };
    match deref_object(doc, annots)? {
        Object::Array(items) => Ok(!items.is_empty()),
        Object::Null => Ok(false),
        _ => Ok(true),
    }
}

fn collect_page_content_bytes(doc: &Document, page_dict: &Dictionary) -> Result<Vec<u8>> {
    let Ok(contents) = page_dict.get(b"Contents") else {
        return Ok(Vec::new());
    };
    match deref_object(doc, contents)? {
        Object::Null => Ok(Vec::new()),
        Object::Stream(stream) => decode_stream(stream),
        Object::Array(items) => {
            let mut combined = Vec::new();
            for item in items {
                let resolved = deref_object(doc, item)?;
                let stream = resolved.as_stream().map_err(|e| {
                    PdfukeiError::PdfStructure(format!(
                        "Non-stream element in /Contents array: {e}"
                    ))
                })?;
                let bytes = decode_stream(stream)?;
                if !combined.is_empty() && !bytes.is_empty() {
                    combined.push(b'\n');
                }
                combined.extend_from_slice(&bytes);
            }
            Ok(combined)
        }
        other => Err(PdfukeiError::PdfStructure(format!(
            "Unsupported /Contents object type: {other:?}"
        ))),
    }
}

fn decode_stream(stream: &Stream) -> Result<Vec<u8>> {
    decode_stream_with_limit(stream, MAX_DECOMPRESSED_PAGE_BYTES)
}

fn decode_stream_with_limit(stream: &Stream, max_bytes: usize) -> Result<Vec<u8>> {
    if stream.dict.has(b"Filter") {
        stream
            .decompressed_content_with_limit(max_bytes)
            .map_err(|e| {
                PdfukeiError::PdfStructure(format!(
                    "Failed to decode page stream (limit {max_bytes} bytes): {e}"
                ))
            })
    } else {
        if stream.content.len() > max_bytes {
            return Err(PdfukeiError::PdfStructure(format!(
                "Page content stream exceeds limit ({max_bytes} bytes)"
            )));
        }
        Ok(stream.content.clone())
    }
}

fn rewrite_page_with_form_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    orig_crop: PdfRect,
    clip: [f64; 4],
    m_total: Affine2D,
    out_w: f64,
    out_h: f64,
) -> Result<()> {
    let page_dict = doc
        .get_dictionary(page_id)
        .map_err(|_| {
            PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
        })?
        .clone();

    let combined_content = collect_page_content_bytes(doc, &page_dict)?;
    let form_resources = page_dict
        .get(b"Resources")
        .cloned()
        .unwrap_or_else(|_| Object::Dictionary(Dictionary::new()));

    // Page-attribute policy when wrapping the original content in a Form XObject:
    // - /Group: moved to the Form dictionary so transparency compositing applies once.
    // - /UserUnit: non-default values skip Layer 1 before this rewrite (CleanSkipReason::UserUnit).
    // - /Rotate, /MediaBox, /CropBox: rewritten for the unified upright canvas.
    // - /Thumb, /TrimBox, /BleedBox, /ArtBox: removed as stale geometry.
    // - /Trans, /Metadata: left on the page dictionary unchanged (not geometry).
    let mut form_dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "FormType" => 1,
        "BBox" => vec![
            Object::Real(orig_crop.x0),
            Object::Real(orig_crop.y0),
            Object::Real(orig_crop.x1),
            Object::Real(orig_crop.y1),
        ],
        "Resources" => form_resources,
    };
    if let Ok(group) = page_dict.get(b"Group") {
        form_dict.set("Group", group.clone());
    }
    let mut form_stream = Stream::new(form_dict, combined_content);
    let _ = form_stream.compress();
    let form_id = doc.add_object(form_stream);

    let wrapper_ops = format!(
        "q {} {} {} {} re W n {} {} {} {} {} {} cm /P0 Do Q\n",
        fmt_pdf_num(clip[0]),
        fmt_pdf_num(clip[1]),
        fmt_pdf_num(clip[2]),
        fmt_pdf_num(clip[3]),
        fmt_pdf_num(m_total[0]),
        fmt_pdf_num(m_total[1]),
        fmt_pdf_num(m_total[2]),
        fmt_pdf_num(m_total[3]),
        fmt_pdf_num(m_total[4]),
        fmt_pdf_num(m_total[5]),
    );
    let mut wrapper_stream = Stream::new(Dictionary::new(), wrapper_ops.into_bytes());
    let _ = wrapper_stream.compress();
    let wrapper_id = doc.add_object(wrapper_stream);

    let out_box = vec![
        Object::Real(0.0),
        Object::Real(0.0),
        Object::Real(out_w),
        Object::Real(out_h),
    ];
    let page_mut = doc.get_dictionary_mut(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    page_mut.set("Contents", Object::Reference(wrapper_id));
    page_mut.set(
        "Resources",
        dictionary! {
            "XObject" => dictionary! {
                "P0" => Object::Reference(form_id),
            },
        },
    );
    page_mut.set("MediaBox", Object::Array(out_box.clone()));
    page_mut.set("CropBox", Object::Array(out_box));
    page_mut.set("Rotate", Object::Integer(0));
    page_mut.remove(b"Group");
    page_mut.remove(b"Thumb");
    page_mut.remove(b"TrimBox");
    page_mut.remove(b"BleedBox");
    page_mut.remove(b"ArtBox");

    Ok(())
}

pub(crate) fn fmt_pdf_num(v: f64) -> String {
    if v.abs() < 1e-6 {
        return "0".to_string();
    }
    let s = format!("{v:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf_user_to_upright(ux: f64, uy: f64, crop: PdfRect, rot: Rotation) -> (f64, f64) {
        let (_disp_w, disp_h) = crop.display_size(rot);
        let (dx, dy) = match rot {
            Rotation::Deg0 => (ux - crop.x0, crop.y1 - uy),
            Rotation::Deg90 => (uy - crop.y0, ux - crop.x0),
            Rotation::Deg180 => (crop.x1 - ux, uy - crop.y0),
            Rotation::Deg270 => (crop.y1 - uy, crop.x1 - ux),
        };
        (dx, disp_h - dy)
    }

    #[test]
    fn m_upright_matches_coords_inverse_for_all_rotations_and_nonzero_origins() {
        for rot in [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ] {
            let crop = PdfRect::new(15.0, 25.0, 615.0, 825.0);
            let mat = m_upright(crop, rot);
            for &(ux, uy) in &[(15.0, 25.0), (615.0, 825.0), (120.0, 340.0), (500.0, 700.0)] {
                let (gx, gy) = affine_apply(mat, ux, uy);
                let (wx, wy) = pdf_user_to_upright(ux, uy, crop, rot);
                assert!(
                    (gx - wx).abs() < 1e-6 && (gy - wy).abs() < 1e-6,
                    "rot={rot:?}, pt=({ux},{uy}): got ({gx},{gy}), want ({wx},{wy})"
                );
            }
        }
    }

    #[test]
    fn m_deskew_preserves_page_center_and_associativity_matches() {
        let w = 600.0;
        let h = 800.0;
        let rot = m_deskew(w, h, 2.0);
        let (cx, cy) = affine_apply(rot, w * 0.5, h * 0.5);
        assert!((cx - w * 0.5).abs() < 1e-6 && (cy - h * 0.5).abs() < 1e-6);

        // Straightening clockwise +2 deg tilt maps (cx+100, cy - 100*tan(2deg)) onto horizontal cy.
        let (_, sy) = affine_apply(
            rot,
            w * 0.5 + 100.0,
            h * 0.5 - 100.0 * 2.0f64.to_radians().tan(),
        );
        assert!((sy - h * 0.5).abs() < 1e-6, "sy={sy}");

        let crop = PdfRect::new(10.0, 20.0, 810.0, 620.0);
        let mu = m_upright(crop, Rotation::Deg90);
        let md = m_deskew(600.0, 800.0, -1.75);
        let mp = m_place(0.95, 12.0, 18.0);
        let combined = affine_mul(affine_mul(mu, md), mp);
        let p1 = affine_apply(mu, 100.0, 200.0);
        let p2 = affine_apply(md, p1.0, p1.1);
        let p3 = affine_apply(mp, p2.0, p2.1);
        let pc = affine_apply(combined, 100.0, 200.0);
        assert!((pc.0 - p3.0).abs() < 1e-6 && (pc.1 - p3.1).abs() < 1e-6);
    }

    #[test]
    fn decode_stream_with_limit_rejects_expansion_beyond_limit() {
        let mut stream = Stream::new(lopdf::Dictionary::new(), vec![0u8; 128]);
        stream.compress().unwrap();
        assert!(decode_stream_with_limit(&stream, 64).is_err());
        assert_eq!(decode_stream_with_limit(&stream, 128).unwrap().len(), 128);

        let raw = Stream::new(lopdf::Dictionary::new(), vec![1u8; 32]);
        assert!(decode_stream_with_limit(&raw, 16).is_err());
        assert_eq!(decode_stream_with_limit(&raw, 32).unwrap().len(), 32);
    }

    #[test]
    fn analysis_render_scale_enforces_long_side_cap_for_huge_pages() {
        let base = ANALYSIS_DPI / 72.0;
        let huge_pt = 100_000.0f32;
        let scale = analysis_render_scale(huge_pt, base);
        assert!(
            huge_pt * scale <= MAX_ANALYSIS_DIM_PX + 1e-3,
            "analysis long side exceeds cap: {}",
            huge_pt * scale
        );
        // Normal pages keep the 150 DPI base scale.
        assert_eq!(analysis_render_scale(842.0, base), base);
    }

    #[test]
    fn page_has_non_empty_annots_detects_direct_and_indirect_arrays() {
        let mut doc = Document::with_version("1.5");
        let empty_id = doc.add_object(Object::Array(vec![]));
        let annot_id = doc.add_object(dictionary! { "Subtype" => "Highlight" });
        let nonempty_id = doc.add_object(Object::Array(vec![Object::Reference(annot_id)]));

        let p_none = doc.add_object(dictionary! { "Type" => "Page" });
        let p_empty_dir =
            doc.add_object(dictionary! { "Type" => "Page", "Annots" => Vec::<Object>::new() });
        let p_empty_ref = doc.add_object(dictionary! { "Type" => "Page", "Annots" => empty_id });
        let p_nonempty_ref =
            doc.add_object(dictionary! { "Type" => "Page", "Annots" => nonempty_id });

        assert!(!page_has_non_empty_annots(&doc, p_none).unwrap());
        assert!(!page_has_non_empty_annots(&doc, p_empty_dir).unwrap());
        assert!(!page_has_non_empty_annots(&doc, p_empty_ref).unwrap());
        assert!(page_has_non_empty_annots(&doc, p_nonempty_ref).unwrap());
    }
}
