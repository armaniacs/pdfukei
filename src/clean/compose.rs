//! Lossless Form XObject composition, CTM straightening, border clipping, and margin unification (Layer 1).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hayro::RenderCache;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::cancel::check_cancel;
use crate::detector::MAX_ANALYSIS_DIM_PX;
use crate::geometry::{PdfRect, Rotation};
use crate::pdf_obj::{MAX_DECOMPRESSED_BYTES, decode_stream_with_limit_detailed, deref_object};
use crate::pixel::rgba_premul_to_grayscale_on_white;
use crate::render_session::{page_at, parse_pdf_for_render, render_page_scaled, render_scale_for};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::border::detect_content_box;
use super::deskew::{detect_skew_deg, rotate_gray_upright};
use super::dewarp::ResolvedPageDewarp;
use super::geometry_plan::{
    FULL_CONTENT_BOX, plan_layer1, should_apply_skew, unified_target_size_for_pages,
};
use super::plan::decide_page_for_doc;
use super::{
    CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, CleanSummaryDto, MarginMode,
    NormalizedRect,
};

/// PDF 2D row-vector affine transform `[a, b, c, d, e, f]`:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
pub(crate) type Affine2D = [f64; 6];

pub(crate) const ANALYSIS_DPI: f32 = 150.0;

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
    if !should_apply_skew(skew_deg) {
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

struct Layer1Plan {
    plans: Vec<PlannedPage>,
    warnings: Vec<String>,
    need_render_indices: Vec<usize>,
    unified_canvas: (f64, f64),
}

fn check_layer1_page_counts(
    doc_pages: usize,
    layout_pages: usize,
    single_kept_flags: usize,
) -> Result<()> {
    if doc_pages != layout_pages {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 1 page count mismatch (doc={}, layout={})",
            doc_pages, layout_pages
        )));
    }
    if single_kept_flags != layout_pages {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 1 single-page flag count mismatch (flags={}, layout={})",
            single_kept_flags, layout_pages
        )));
    }
    Ok(())
}

/// Shared Layer 1 page planner used by production and preview paths.
///
/// Validates page counts, builds one [`PlannedPage`] per output page, applies
/// `decide_page_for_doc` skip decisions and warnings, selects pages that need
/// 150 DPI analysis, and computes the unified canvas. Callers decide which
/// indices actually get analyzed/composed (production: all; preview: subset).
fn plan_layer1_pages(
    doc: &Document,
    ordered_page_ids: &[ObjectId],
    output_layout: &[OutputPageLayout],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
) -> Result<Layer1Plan> {
    check_layer1_page_counts(
        ordered_page_ids.len(),
        output_layout.len(),
        single_kept.len(),
    )?;

    let mut plans = Vec::with_capacity(output_layout.len());
    let mut warnings = Vec::new();
    let mut need_render_indices = Vec::new();

    for (idx, (layout, &page_id)) in output_layout
        .iter()
        .zip(ordered_page_ids.iter())
        .enumerate()
    {
        check_cancel(cancel)?;
        let out_num = layout.output_page_number;
        let (w_disp, h_disp) = layout.crop_box.display_size(layout.rotation);
        let ov = clean.page_overrides.get(&out_num);
        let manual_box = ov.and_then(|o| o.content_box);

        let skipped = decide_page_for_doc(doc, page_id, clean, out_num)?.skip;
        if skipped == Some(CleanSkipReason::Annotations) {
            warnings.push(format!(
                "Warning: output page {out_num} (from input page {}) contains /Annots; skipped clean composition",
                layout.source_input_page
            ));
        } else if skipped == Some(CleanSkipReason::UserUnit) {
            warnings.push(format!(
                "Warning: output page {out_num} (from input page {}) has non-default /UserUnit; skipped clean composition",
                layout.source_input_page
            ));
        }

        let dewarp_applied = resolved_dewarp
            .get(&out_num)
            .is_some_and(ResolvedPageDewarp::is_applied);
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
            content_box: manual_box.unwrap_or(FULL_CONTENT_BOX),
        });
    }

    let unified_canvas = unified_target_size(&plans, clean.margin_mode);
    Ok(Layer1Plan {
        plans,
        warnings,
        need_render_indices,
        unified_canvas,
    })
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
    check_cancel(cancel)?;
    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let Layer1Plan {
        mut plans,
        warnings,
        need_render_indices,
        unified_canvas,
    } = plan_layer1_pages(
        doc,
        &ordered_page_ids,
        output_layout,
        clean,
        single_kept,
        resolved_dewarp,
        cancel,
    )?;

    if !need_render_indices.is_empty() {
        analyze_pages_150dpi(doc, &need_render_indices, &mut plans, clean, cancel)?;
    }

    let mut dto_pages = Vec::with_capacity(plans.len());
    for (idx, plan) in plans.iter().enumerate() {
        check_cancel(cancel)?;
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
            .is_some_and(ResolvedPageDewarp::is_applied)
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
    let geom = plan_layer1(
        plan.w_disp,
        plan.h_disp,
        plan.skew_deg,
        plan.content_box,
        clean,
        plan.single_kept,
        unified_canvas,
    );

    let m_total = affine_mul(
        affine_mul(
            m_upright(plan.orig_crop, plan.orig_rot),
            m_deskew(
                plan.w_disp,
                plan.h_disp,
                if geom.apply_skew { geom.skew_deg } else { 0.0 },
            ),
        ),
        m_place(geom.scale, geom.offset_x, geom.offset_y),
    );

    rewrite_page_with_form_xobject(
        doc,
        plan.page_id,
        plan.orig_crop,
        [geom.clip_x, geom.clip_y, geom.clip_w, geom.clip_h],
        m_total,
        geom.out_w,
        geom.out_h,
    )?;

    layout.crop_box = PdfRect::new(0.0, 0.0, geom.out_w, geom.out_h);
    layout.rotation = Rotation::Deg0;
    Ok(())
}

/// Apply Layer 1 geometry composition to selected output pages in one analysis
/// pass without rewriting the other pages in the document.
///
/// Uses the same [`plan_layer1_pages`] planner as production so skip decisions,
/// validation, 150 DPI selection, and unified canvas sizing cannot drift. Only
/// the requested indices are analyzed/composed. Skip reasons are returned for
/// the caller; warnings are planned but not exposed by the preview return value
/// (previously preview produced neither warnings nor a clean DTO).
pub(crate) fn apply_layer1_preview_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    single_kept: &[bool],
    clean: &CleanOptions,
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
) -> Result<Vec<Option<CleanSkipReason>>> {
    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    check_layer1_page_counts(
        ordered_page_ids.len(),
        output_layout.len(),
        single_kept.len(),
    )?;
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

    let Layer1Plan {
        mut plans,
        warnings: _,
        need_render_indices,
        unified_canvas,
    } = plan_layer1_pages(
        doc,
        &ordered_page_ids,
        output_layout,
        clean,
        single_kept,
        resolved_dewarp,
        None,
    )?;

    let mut results = vec![None; indices.len()];
    let mut active_indices = Vec::new();
    let mut preview_render_indices = Vec::new();
    for (pos, &idx) in indices.iter().enumerate() {
        let plan = &plans[idx];
        if let Some(reason) = plan.skipped {
            results[pos] = Some(reason);
            continue;
        }
        if resolved_dewarp
            .get(&plan.output_page_number)
            .is_some_and(ResolvedPageDewarp::is_applied)
        {
            continue;
        }
        if need_render_indices.contains(&idx) {
            preview_render_indices.push(idx);
        }
        active_indices.push(idx);
    }
    if active_indices.is_empty() {
        return Ok(results);
    }
    if !preview_render_indices.is_empty() {
        analyze_pages_150dpi(doc, &preview_render_indices, &mut plans, clean, None)?;
    }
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
    let pdf = parse_pdf_for_render(
        Arc::new(pdf_bytes),
        "split PDF with hayro for Layer 1 analysis",
    )?;
    let pages = pdf.pages();
    let cache = RenderCache::new();

    for &idx in indices {
        check_cancel(cancel)?;
        let plan = &mut plans[idx];
        let page = page_at(pages, idx)?;
        analyze_rendered_page(page, plan, clean, &cache)?;
    }

    Ok(())
}

fn analyze_rendered_page<'a>(
    page: &'a hayro::hayro_syntax::page::Page<'a>,
    plan: &mut PlannedPage,
    clean: &CleanOptions,
    cache: &RenderCache<'a>,
) -> Result<()> {
    let (disp_w, disp_h) = page.render_dimensions();
    let base_scale = ANALYSIS_DPI / 72.0;
    let max_side = disp_w.max(disp_h);
    let scale = analysis_render_scale(max_side, base_scale);
    let effective_dpi = f64::from(scale) * 72.0;

    let pixmap = render_page_scaled(page, cache, scale)?;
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
        let analysis_img = if should_apply_skew(plan.skew_deg) {
            std::borrow::Cow::Owned(rotate_gray_upright(&gray, w, h, plan.skew_deg))
        } else {
            std::borrow::Cow::Borrowed(gray.as_slice())
        };
        plan.content_box = detect_content_box(&analysis_img, w, h, effective_dpi);
    }
    Ok(())
}

/// Clean-analysis long-side cap: the shared [`render_scale_for`] helper
/// applied with the crate-wide analysis pixel budget.
pub(crate) fn analysis_render_scale(max_side_pt: f32, base_scale: f32) -> f32 {
    render_scale_for(max_side_pt, base_scale, MAX_ANALYSIS_DIM_PX as f32)
}

fn unified_target_size(plans: &[PlannedPage], mode: MarginMode) -> (f64, f64) {
    unified_target_size_for_pages(
        plans
            .iter()
            .map(|p| (p.w_disp, p.h_disp, p.single_kept, p.skipped.is_some())),
        mode,
    )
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
    let mut pages = Vec::with_capacity(output_layout.len());
    for (i, l) in output_layout.iter().enumerate() {
        let out_num = l.output_page_number;
        let decision = decide_page_for_doc(doc, ordered_page_ids[i], clean, out_num)?;
        let (w, h) = l.crop_box.display_size(l.rotation);
        pages.push((
            w,
            h,
            single_kept.get(i).copied().unwrap_or(false),
            decision.skip.is_some(),
        ));
    }
    Ok(unified_target_size_for_pages(pages, clean.margin_mode))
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
    decode_page_stream_with_limit(stream, MAX_DECOMPRESSED_BYTES)
}

fn decode_page_stream_with_limit(stream: &Stream, max_bytes: usize) -> Result<Vec<u8>> {
    decode_stream_with_limit_detailed(stream, max_bytes).map_err(|e| {
        if e.is_unfiltered_over_limit() {
            PdfukeiError::PdfStructure(format!(
                "Page content stream exceeds limit ({} bytes)",
                e.limit()
            ))
        } else {
            PdfukeiError::PdfStructure(format!(
                "Failed to decode page stream (limit {} bytes): {e}",
                e.limit()
            ))
        }
    })
}

/// Explicit `/Group` handling when a page dictionary is rewritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageGroupPolicy {
    /// Layer 1 moves `/Group` to the replacement Form XObject, so remove it
    /// from the page to avoid applying transparency twice.
    RemoveFromPage,
    /// Layer 2 replaces the page content with an image and leaves `/Group`
    /// on the page dictionary untouched.
    PreserveOnPage,
}

/// Apply the shared page-dictionary reset used by both Layer 1 Form wrapping
/// and Layer 2 image replacement. Keeps insertion/removal order identical to
/// the previous per-path implementations so serialized PDF bytes stay stable.
pub(crate) fn rewrite_page_dict_for_replacement(
    page: &mut Dictionary,
    contents_id: ObjectId,
    resources: Dictionary,
    page_w: f64,
    page_h: f64,
    group_policy: PageGroupPolicy,
) {
    let out_box = vec![
        Object::Real(0.0),
        Object::Real(0.0),
        Object::Real(page_w),
        Object::Real(page_h),
    ];
    page.set("Contents", Object::Reference(contents_id));
    page.set("Resources", resources);
    page.set("MediaBox", Object::Array(out_box.clone()));
    page.set("CropBox", Object::Array(out_box));
    page.set("Rotate", Object::Integer(0));
    match group_policy {
        PageGroupPolicy::RemoveFromPage => {
            page.remove(b"Group");
        }
        PageGroupPolicy::PreserveOnPage => {}
    }
    page.remove(b"Thumb");
    page.remove(b"TrimBox");
    page.remove(b"BleedBox");
    page.remove(b"ArtBox");
}

fn compress_stream(stream: &mut Stream, label: &str) -> Result<()> {
    compress_stream_with(|| stream.compress(), label)
}

fn compress_stream_with(compress: impl FnOnce() -> lopdf::Result<()>, label: &str) -> Result<()> {
    compress().map_err(|e| PdfukeiError::PdfStructure(format!("Failed to compress {label}: {e}")))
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
    compress_stream(&mut form_stream, "Layer 1 Form XObject stream")?;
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
    compress_stream(&mut wrapper_stream, "Layer 1 wrapper stream")?;
    let wrapper_id = doc.add_object(wrapper_stream);

    let page_mut = doc.get_dictionary_mut(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    rewrite_page_dict_for_replacement(
        page_mut,
        wrapper_id,
        dictionary! {
            "XObject" => dictionary! {
                "P0" => Object::Reference(form_id),
            },
        },
        out_w,
        out_h,
        PageGroupPolicy::RemoveFromPage,
    );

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
    use crate::test_support::{PageSpec, PdfBuilder};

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
        let err = decode_page_stream_with_limit(&stream, 64).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("Failed to decode page stream (limit 64 bytes): "),
            "unexpected message: {msg}"
        );
        assert_eq!(
            decode_page_stream_with_limit(&stream, 128).unwrap().len(),
            128
        );

        let raw = Stream::new(lopdf::Dictionary::new(), vec![1u8; 32]);
        let err = decode_page_stream_with_limit(&raw, 16).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("Page content stream exceeds limit (16 bytes)"),
            "unexpected message: {msg}"
        );
        assert!(!msg.contains(": couldn't decompress stream"), "{msg}");
        assert_eq!(decode_page_stream_with_limit(&raw, 32).unwrap().len(), 32);
    }

    #[test]
    fn collect_page_content_bytes_preserves_filtered_decode_error_wording() {
        let mut doc = Document::new();
        let mut dict = Dictionary::new();
        dict.set("Filter", Object::Name(b"UnknownFilter".to_vec()));
        let stream = Stream::new(dict, vec![0, 1, 2, 3]);
        let stream_id = doc.add_object(Object::Stream(stream));
        let mut page = Dictionary::new();
        page.set("Contents", Object::Reference(stream_id));

        let err = collect_page_content_bytes(&doc, &page).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("Failed to decode page stream (limit 536870912 bytes): "),
            "unexpected message: {msg}"
        );
    }

    #[test]
    fn analysis_render_scale_enforces_long_side_cap_for_huge_pages() {
        let base = ANALYSIS_DPI / 72.0;
        let huge_pt = 100_000.0f32;
        let scale = analysis_render_scale(huge_pt, base);
        assert!(
            huge_pt * scale <= MAX_ANALYSIS_DIM_PX as f32 + 1e-3,
            "analysis long side exceeds cap: {}",
            huge_pt * scale
        );
        // Normal pages keep the 150 DPI base scale.
        assert_eq!(analysis_render_scale(842.0, base), base);
    }

    /// The three render paths that had no long-side pixel cap before the
    /// unification, with the (base_scale, cap px) shapes they feed the shared
    /// `render_scale_for` helper:
    /// - preview (`preview::render`): target-width scale clamped to
    ///   `[0.4, 2.0]`, cap `MAX_PREVIEW_RENDER_DIM_PX` (2400 px);
    /// - orientation direction vote (`clean::orientation`): fixed 1.0,
    ///   cap `MAX_ANALYSIS_DIM_PX` (2048 px);
    /// - OCR (`ocr::render`): DPI scale clamped to `[0.5, 4.0]`, cap
    ///   `MAX_OCR_RENDER_DIM_PX` (4096 px).
    #[test]
    fn render_scale_for_caps_long_side_for_preview_orientation_and_ocr_paths() {
        let paths = [
            ("preview floor 0.4", 0.4_f32, 2400.0_f32),
            ("preview ceiling 2.0", 2.0, 2400.0),
            ("orientation fixed 1.0", 1.0, 2048.0),
            ("ocr dpi floor 0.5", 0.5, 4096.0),
            ("ocr dpi ceiling 4.0", 4.0, 4096.0),
        ];
        for huge_pt in [16_384.0f32, 65_536.0, 262_140.0] {
            for (path, base, cap_px) in paths {
                let scale = render_scale_for(huge_pt, base, cap_px);
                assert!(
                    huge_pt * scale <= cap_px + 1e-3,
                    "{path}: long side at {huge_pt} pt renders {} px > cap {cap_px}",
                    huge_pt * scale
                );
                assert!(scale > 0.0, "{path}: scale must stay positive");
            }
        }
    }

    fn fnv1a64(bytes: &[u8]) -> u64 {
        const OFFSET: u64 = 0xcbf29ce484222325;
        const PRIME: u64 = 0x100000001b3;
        let mut hash = OFFSET;
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(PRIME);
        }
        hash
    }

    fn build_layer1_pin_doc() -> Document {
        let mut builder = PdfBuilder::new("1.5");
        let metadata_id = builder.add_object(Stream::new(dictionary! {}, b"meta".to_vec()));
        let section = b"q 0.85 g 0 0 300 400 re f Q\nq 0 0 0 rg 30 80 240 240 re f Q\n".to_vec();
        builder.add_page(
            PageSpec::new(300, 400)
                .content(section.clone())
                .empty_resources()
                .extra(
                    "Group",
                    dictionary! {
                        "Type" => "Group",
                        "S" => "Transparency",
                        "CS" => "DeviceRGB",
                    },
                )
                .extra("Thumb", dictionary! { "Thumb" => 1i64 })
                .extra("TrimBox", vec![0.into(), 0.into(), 300.into(), 400.into()])
                .extra("BleedBox", vec![0.into(), 0.into(), 300.into(), 400.into()])
                .extra("ArtBox", vec![0.into(), 0.into(), 300.into(), 400.into()])
                .extra("Trans", dictionary! { "D" => "1" })
                .extra("Metadata", Object::Reference(metadata_id)),
        );
        let content_id = builder.add_object(Stream::new(dictionary! {}, section.clone()));
        let annot_id = builder.add_object(dictionary! { "Subtype" => "Text" });
        builder.add_page(
            PageSpec::new(300, 400)
                .content_id(content_id)
                .empty_resources()
                .extra("Annots", vec![Object::Reference(annot_id)]),
        );
        builder.add_page(
            PageSpec::new(300, 400)
                .content(section)
                .empty_resources()
                .extra("UserUnit", Object::Real(2.0)),
        );
        builder.finish()
    }

    fn pin_layout() -> Vec<OutputPageLayout> {
        (0..3)
            .map(|index| OutputPageLayout {
                output_page_number: index + 1,
                source_input_page: index + 1,
                crop_box: PdfRect::new(0.0, 0.0, 300.0, 400.0),
                rotation: Rotation::Deg0,
            })
            .collect()
    }

    #[test]
    fn layer1_representative_production_and_preview_output_is_pinned() {
        let clean = CleanOptions {
            unify_margins: true,
            margin_mode: MarginMode::KeepSize,
            ..Default::default()
        };
        let single_kept = [true, false, false];
        let resolved_dewarp = BTreeMap::new();

        let mut prod_doc = build_layer1_pin_doc();
        let mut prod_layout = pin_layout();
        let report = apply_layer1_clean(
            &mut prod_doc,
            &mut prod_layout,
            &clean,
            &single_kept,
            &resolved_dewarp,
            None,
        )
        .unwrap();
        let mut prod_bytes = Vec::new();
        prod_doc.save_to(&mut prod_bytes).unwrap();

        let mut prev_doc = build_layer1_pin_doc();
        let mut prev_layout = pin_layout();
        let reasons = apply_layer1_preview_pages(
            &mut prev_doc,
            &mut prev_layout,
            &[0, 1, 2],
            &single_kept,
            &clean,
            &resolved_dewarp,
        )
        .unwrap();
        let mut prev_bytes = Vec::new();
        prev_doc.save_to(&mut prev_bytes).unwrap();

        assert_eq!(
            prod_bytes, prev_bytes,
            "production and preview bytes diverge"
        );
        assert_eq!(
            fnv1a64(&prod_bytes),
            3467843399005574093,
            "layer1 golden output hash"
        );
        assert_eq!(
            reasons,
            vec![
                None,
                Some(CleanSkipReason::Annotations),
                Some(CleanSkipReason::UserUnit),
            ]
        );
        assert_eq!(
            report
                .summary
                .pages
                .iter()
                .map(|p| p.skipped_reason)
                .collect::<Vec<_>>(),
            vec![
                None,
                Some(CleanSkipReason::Annotations),
                Some(CleanSkipReason::UserUnit),
            ]
        );
        assert_eq!(
            report.warnings,
            vec![
                "Warning: output page 2 (from input page 2) contains /Annots; skipped clean composition",
                "Warning: output page 3 (from input page 3) has non-default /UserUnit; skipped clean composition",
            ]
        );
        for (prod, prev) in prod_layout.iter().zip(prev_layout.iter()) {
            assert_eq!(prod.output_page_number, prev.output_page_number);
            assert_eq!(prod.source_input_page, prev.source_input_page);
            assert_eq!(prod.crop_box, prev.crop_box);
            assert_eq!(prod.rotation, prev.rotation);
        }
        let json = report.summary.to_json();
        assert_eq!(json["layer1_enabled"], true);
        assert_eq!(json["layer2_enabled"], false);
        assert_eq!(json["pages"][0]["skipped_reason"], serde_json::Value::Null);
        assert_eq!(json["pages"][1]["skipped_reason"], "annotations");
        assert_eq!(json["pages"][2]["skipped_reason"], "user_unit");

        let page_ids: Vec<_> = prod_doc.get_pages().into_values().collect();
        let page0 = prod_doc.get_dictionary(page_ids[0]).unwrap();
        assert!(!page0.has(b"Group"), "Layer 1 removes page /Group");
        assert!(!page0.has(b"Thumb"));
        assert!(!page0.has(b"TrimBox"));
        assert!(!page0.has(b"BleedBox"));
        assert!(!page0.has(b"ArtBox"));
        assert!(page0.has(b"Trans"), "/Trans must stay on the page");
        assert!(page0.has(b"Metadata"), "/Metadata must stay on the page");
        assert_eq!(page0.get(b"Rotate").unwrap().as_i64().unwrap(), 0);
        let resources = page0.get(b"Resources").unwrap().as_dict().unwrap();
        let form_id = resources
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"P0")
            .unwrap()
            .as_reference()
            .unwrap();
        let form = prod_doc.get_object(form_id).unwrap().as_stream().unwrap();
        assert!(form.dict.has(b"Group"), "/Group moves to the Form XObject");
    }

    #[test]
    fn single_kept_mismatch_returns_same_pdf_structure_error_for_production_and_preview() {
        let clean = CleanOptions {
            unify_margins: true,
            ..Default::default()
        };
        let resolved_dewarp = BTreeMap::new();
        let short_flags = [true, false];

        let mut prod_doc = build_layer1_pin_doc();
        let mut prod_layout = pin_layout();
        let prod_err = apply_layer1_clean(
            &mut prod_doc,
            &mut prod_layout,
            &clean,
            &short_flags,
            &resolved_dewarp,
            None,
        )
        .unwrap_err();

        let mut prev_doc = build_layer1_pin_doc();
        let mut prev_layout = pin_layout();
        let prev_err = apply_layer1_preview_pages(
            &mut prev_doc,
            &mut prev_layout,
            &[0],
            &short_flags,
            &clean,
            &resolved_dewarp,
        )
        .unwrap_err();

        assert!(matches!(prod_err, PdfukeiError::PdfStructure(_)));
        assert!(matches!(prev_err, PdfukeiError::PdfStructure(_)));
        assert_eq!(
            prod_err.to_string(),
            "Layer 1 single-page flag count mismatch (flags=2, layout=3)"
        );
        assert_eq!(prod_err.to_string(), prev_err.to_string());

        // Empty preview indices still validate the shared page-planning inputs.
        let empty_err = apply_layer1_preview_pages(
            &mut prev_doc,
            &mut prev_layout,
            &[],
            &short_flags,
            &clean,
            &resolved_dewarp,
        )
        .unwrap_err();
        assert_eq!(prod_err.to_string(), empty_err.to_string());
    }

    #[test]
    fn page_dictionary_reset_applies_common_fields_and_explicit_group_policy() {
        let base_page = || {
            dictionary! {
                "Type" => "Page",
                "Group" => dictionary! { "S" => "Transparency" },
                "Thumb" => 1i64,
                "TrimBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
                "BleedBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
                "ArtBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
                "Trans" => dictionary! { "D" => 1i64 },
                "Metadata" => 2i64,
            }
        };
        let resources = || dictionary! { "XObject" => dictionary! {} };

        let mut preserve = base_page();
        rewrite_page_dict_for_replacement(
            &mut preserve,
            (11, 0),
            resources(),
            100.0,
            200.0,
            PageGroupPolicy::PreserveOnPage,
        );
        assert!(preserve.has(b"Group"), "Layer 2 policy preserves /Group");
        assert_preserve_common_rewrite(&preserve);

        let mut remove = base_page();
        rewrite_page_dict_for_replacement(
            &mut remove,
            (12, 0),
            resources(),
            100.0,
            200.0,
            PageGroupPolicy::RemoveFromPage,
        );
        assert!(!remove.has(b"Group"), "Layer 1 policy removes /Group");
        assert_preserve_common_rewrite(&remove);
    }

    fn assert_preserve_common_rewrite(page: &Dictionary) {
        assert!(page.has(b"Contents"));
        assert!(page.has(b"Resources"));
        assert!(page.has(b"MediaBox"));
        assert!(page.has(b"CropBox"));
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 0);
        assert!(!page.has(b"Thumb"));
        assert!(!page.has(b"TrimBox"));
        assert!(!page.has(b"BleedBox"));
        assert!(!page.has(b"ArtBox"));
        assert!(page.has(b"Trans"));
        assert!(page.has(b"Metadata"));
    }

    #[test]
    fn clean_page_dto_populates_every_field_and_rounds_skew() {
        let layout = OutputPageLayout {
            output_page_number: 2,
            source_input_page: 5,
            crop_box: PdfRect::new(0.0, 0.0, 300.0, 400.0),
            rotation: Rotation::Deg0,
        };
        let plan = PlannedPage {
            page_id: (0, 0),
            output_page_number: 2,
            single_kept: false,
            orig_crop: layout.crop_box,
            orig_rot: Rotation::Deg0,
            w_disp: 300.0,
            h_disp: 400.0,
            skipped: None,
            skew_deg: 1.234,
            content_box: NormalizedRect {
                x0: 0.05,
                y0: 0.1,
                x1: 0.95,
                y1: 0.9,
            },
        };
        let expected = CleanPageDto {
            output_page_number: 2,
            source_input_page: 5,
            skew_deg: 1.23,
            content_box: Some([0.05, 0.1, 0.95, 0.9]),
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: None,
            dewarp_status: None,
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        };
        assert_eq!(clean_page_dto(&layout, &plan, None), expected);

        let mut skipped = expected;
        skipped.skipped_reason = Some(CleanSkipReason::UserOverride);
        assert_eq!(
            clean_page_dto(&layout, &plan, Some(CleanSkipReason::UserOverride)),
            skipped
        );
    }

    #[test]
    fn compress_stream_failure_is_propagated_not_discarded() {
        let err = compress_stream_with(
            || Err(lopdf::Error::InvalidStream("injected failure".to_string())),
            "Layer 1 Form XObject stream",
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        assert!(err.to_string().contains("Layer 1 Form XObject stream"));
        assert!(err.to_string().contains("injected failure"));
    }
}
