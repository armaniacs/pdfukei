//! Layer 2 opt-in background whitening: public wrappers, page planning, skip /
//! pass-through DTO assembly, and facade resolution. Per-page rendering and PDF
//! replacement live in [`apply`]; pure pixel filters in [`filters`], raster
//! helpers in [`raster`], and post-dewarp Layer 1 adaptation in [`post_dewarp`].

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::AtomicBool;

use lopdf::{Document, Object, ObjectId};

use crate::cancel::check_cancel;
use crate::ocr::model_store::ModelProgressFn;
use crate::pdf_obj::deref_object;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::dewarp::ResolvedPageDewarp;
use super::encode::dict_image_dimension;
use super::plan::decide_page_for_doc;
use super::{CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, CleanSummaryDto};

mod apply;
mod filters;
mod post_dewarp;
pub(crate) mod raster;

use self::apply::{Layer2Job, apply_layer2_pages};

/// Maximum rendered long side for Layer 2 rasterization (memory bound).
const MAX_RENDER_LONG_SIDE_PX: f64 = 4200.0;
/// Maximum input long side fed to 2x super-resolution so 2x output stays within `MAX_RENDER_LONG_SIDE_PX`.
const MAX_SUPER_RES_INPUT_LONG_SIDE_PX: f64 = MAX_RENDER_LONG_SIDE_PX / 2.0;
/// Lower bound for 2x super-resolution input DPI (prevents pathological sub-36 DPI inputs).
const MIN_SUPER_RES_INPUT_DPI: f64 = 36.0;
/// Maximum long side for post-dewarp Layer 1 analysis grayscale downscaling
/// and the detector's visual render pass (single source of truth, defined in
/// `detector::analyze` next to the detector's visual render cap).
pub(crate) use crate::detector::MAX_ANALYSIS_DIM_PX;
/// Estimated native DPI below which upscaling is allowed (and above which it is capped).
const NATIVE_DPI_CAP_THRESHOLD: f64 = 150.0;
/// Maximum Layer 2 requested DPI (mirrors `CleanOptions::validate`).
const MAX_CLEAN_DPI: f64 = 600.0;
/// Fraction of chromatic pixels at or above which `Auto` selects color JPEG.
/// Kept low enough for sparse map routes and colored marks (~0.06% of a page)
/// while still ignoring isolated scan/JPEG chroma noise.
const COLOR_RATIO_THRESHOLD: f64 = 0.0005;
/// Percentile of illumination-normalized luminance used as the ink black point.
const INK_BLACK_POINT_PERCENTILE: f64 = 1.0;
/// Percentile over unprotected non-paper pixels (`norm < PAPER_CUTOFF_LUMA`) when
/// figure protection is active (`S2_20` from PBI-07).
const PROTECTED_INK_BLACK_POINT_PERCENTILE: f64 = 20.0;
/// Normalized luminance cutoff distinguishing ink/figure pixels from paper background.
const INK_PAPER_CUTOFF_LUMA: f64 = 230.0;
/// Minimum fraction of non-paper unprotected pixels required before applying ink darkening.
const MIN_UNPROTECTED_NON_PAPER_FRACTION: f64 = 0.002;
/// Upper bound for the black point: lighter values are paper noise, not ink.
const INK_BLACK_POINT_CAP: f64 = 160.0;
/// Black points at or below this are already dark; the correction fades to zero.
const INK_BLACK_POINT_FLOOR: f64 = 32.0;
/// Black point at which the correction reaches full strength.
const INK_BLACK_POINT_FULL: f64 = 128.0;
/// Paper floor above which the ink gamma curve is not applied.
const INK_PAPER_FLOOR: f64 = 236.0;
/// Start of the soft attenuation tail in normalized luminance.
const INK_SOFT_TAIL_START: f64 = 210.0;
/// Maximum power-gamma exponent used by the broad ink tone curve.
const INK_GAMMA_MAX: f64 = 5.0;
/// Radius of the dark-side 3x3 unsharp mask box mean.
const INK_USM_RADIUS: usize = 1;
/// Strength of the dark-side 3x3 unsharp mask.
const INK_USM_ALPHA: f64 = 0.9;
/// Local valley threshold below which the unsharp mask does nothing.
const INK_USM_NOISE_FLOOR: f64 = 10.0;
/// Multi-scale text enhancement box-mean radii (3x3 and 7x7).
const ENHANCE_DETAIL_RADIUS_SMALL: usize = 1;
const ENHANCE_DETAIL_RADIUS_LARGE: usize = 3;
/// Weights for the two local-mean scales (must sum to 1.0).
const ENHANCE_DETAIL_SMALL_WEIGHT: f64 = 0.7;
const ENHANCE_DETAIL_LARGE_WEIGHT: f64 = 0.3;
/// Fixed dead-zone in illumination-normalized luminance (never scaled by strength).
const ENHANCE_DETAIL_NOISE_FLOOR: f64 = 3.0;
/// Asymmetric unsharp-mask gains (dark-side core recovery / light-side skirt tightening).
const ENHANCE_DARK_GAIN: f64 = 1.4;
const ENHANCE_LIGHT_GAIN: f64 = 1.0;
/// Minimum paper-background estimate used by the enhancement normalization.
const ENHANCE_MIN_BG: f64 = 32.0;
/// Dark-side gain multiplier when integrated with PBI-11 ink darkening:
/// PBI-11's tone curve owns dark-side density, and the 3x3 USM is suppressed,
/// so the enhancement contributes light-side tightening/counter clearing only
/// (no double dark-side USM or over-darkening).
const ENHANCE_INTEGRATED_DARK_GAIN_SCALE: f64 = 0.0;
/// Effective `darken_ink` correction amount (`ink_strength * trust`) at which
/// `enhance_text`'s dark-side gain finishes ramping from `1.0` down to
/// [`ENHANCE_INTEGRATED_DARK_GAIN_SCALE`]. Keeping the transition continuous
/// prevents a sudden cliff just above `INK_BLACK_POINT_FLOOR` while preserving
/// full suppression on faded pages.
const ENHANCE_INTEGRATED_DARK_SATURATION_AMOUNT: f64 = 0.25;

/// Result of one page's ink-contrast pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InkContrastOutcome {
    pub black_point: u8,
    pub applied: bool,
}

/// Apply opt-in Layer 2 background whitening/despeckle/dewarp/super-resolution across output pages,
/// accepting a pre-resolved super-resolution backend and page progress callback.
// The 8-arg `pub(crate)` signature is the external caller contract (splitter/preview);
// the body immediately bundles it into [`Layer2Job`] so internal helpers stay small.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_layer2_whiten_with_super_res(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    on_page: Option<&dyn Fn(usize, usize)>,
) -> Result<CleanReport> {
    apply_layer2_whiten_with_super_res_mode(
        doc,
        output_layout,
        clean,
        single_kept,
        resolved_dewarp,
        cancel,
        super_res_backend,
        on_page,
        false,
    )
}

/// Same as [`apply_layer2_whiten_with_super_res`], restricting super-resolution
/// to a single worker when `speculative` is `true` so background work avoids
/// competing with foreground tasks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_layer2_whiten_with_super_res_mode(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    on_page: Option<&dyn Fn(usize, usize)>,
    speculative: bool,
) -> Result<CleanReport> {
    let indices: Vec<usize> = (0..output_layout.len()).collect();
    let job = Layer2Job {
        indices: &indices,
        clean,
        single_kept,
        resolved_dewarp,
        cancel,
        super_res_backend,
        use_super_res_render_budget: clean.super_res,
        on_page,
        speculative,
    };
    run_layer2_pages(doc, output_layout, &job, None)
}

/// Apply Layer 2 processing to selected output pages for previews without
/// encoding any other page in the document, forwarding optional
/// super-resolution model download progress to the shared resolver when the
/// preview needs to fetch a missing model on first use.
// The 8-arg `pub(crate)` signature is the external caller contract (preview/tests);
// delegates to [`apply_layer2_preview_pages_with_budget_and_progress`] with `clean.super_res`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_layer2_preview_pages_with_progress(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    single_kept: &[bool],
    clean: &CleanOptions,
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<()> {
    apply_layer2_preview_pages_with_budget_and_progress(
        doc,
        output_layout,
        indices,
        single_kept,
        clean,
        resolved_dewarp,
        super_res_backend,
        clean.super_res,
        model_progress,
    )
}

/// Same as [`apply_layer2_preview_pages_with_progress`], allowing comparison
/// Before previews with `super_res = false` to share the After pre-dewarp
/// render budget so dewarped page dimensions match identically.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_layer2_preview_pages_with_budget_and_progress(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    single_kept: &[bool],
    clean: &CleanOptions,
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    use_super_res_render_budget: bool,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<()> {
    if indices.is_empty() {
        return Ok(());
    }
    for &idx in indices {
        if idx >= output_layout.len() {
            return Err(PdfukeiError::PageOutOfRange {
                page: idx + 1,
                total: output_layout.len(),
            });
        }
    }
    let job = Layer2Job {
        indices,
        clean,
        single_kept,
        resolved_dewarp,
        cancel: None,
        super_res_backend,
        use_super_res_render_budget,
        on_page: None,
        speculative: false,
    };
    run_layer2_pages(doc, output_layout, &job, model_progress)?;
    Ok(())
}

/// Pages that actually need rasterization after skip/pass-through planning.
struct Layer2RasterPlan {
    ordered_page_ids: Vec<ObjectId>,
    skip_reasons: Vec<Option<CleanSkipReason>>,
    total_raster_pages: usize,
}

enum Layer2Preparation {
    /// Every requested page was skipped or passed through; no rasterization needed.
    Complete(CleanReport),
    Raster(Layer2RasterPlan),
}

fn prepare_layer2_pages(
    doc: &Document,
    output_layout: &[OutputPageLayout],
    job: &Layer2Job<'_>,
) -> Result<Layer2Preparation> {
    let indices = job.indices;
    let clean = job.clean;
    let single_kept = job.single_kept;
    let resolved_dewarp = job.resolved_dewarp;
    check_cancel(job.cancel)?;
    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ordered_page_ids.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 2 page count mismatch (doc={}, layout={})",
            ordered_page_ids.len(),
            output_layout.len()
        )));
    }
    if single_kept.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Layer 2 single-page flag count mismatch (flags={}, layout={})",
            single_kept.len(),
            output_layout.len()
        )));
    }

    let mut skip_reasons = Vec::with_capacity(indices.len());
    let mut any_raster = false;
    let mut total_raster_pages = 0usize;
    for &idx in indices {
        check_cancel(job.cancel)?;
        let out_num = output_layout[idx].output_page_number;
        let skip = decide_page_for_doc(doc, ordered_page_ids[idx], clean, out_num)?.layer2_skip;
        let resolved = resolved_dewarp.get(&out_num);
        let dewarp_applied = resolved.is_some_and(ResolvedPageDewarp::has_applied_mesh);
        if skip.is_none() && (dewarp_applied || clean.page_needs_layer2_without_dewarp(out_num)) {
            any_raster = true;
            total_raster_pages += 1;
        }
        skip_reasons.push(skip);
    }

    if !any_raster {
        let mut dto_pages = Vec::with_capacity(indices.len());
        let mut warnings = Vec::new();
        push_plan_layer2_dtos(
            &mut dto_pages,
            &mut warnings,
            output_layout,
            resolved_dewarp,
            indices,
            &skip_reasons,
        );
        return Ok(Layer2Preparation::Complete(layer2_clean_report(
            dto_pages, warnings,
        )));
    }

    Ok(Layer2Preparation::Raster(Layer2RasterPlan {
        ordered_page_ids,
        skip_reasons,
        total_raster_pages,
    }))
}

/// Resolve a missing super-resolution backend only after planning proved that
/// at least one page needs rasterization, then run the page loop.
fn run_layer2_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    job: &Layer2Job<'_>,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<CleanReport> {
    match prepare_layer2_pages(doc, output_layout, job)? {
        Layer2Preparation::Complete(report) => Ok(report),
        Layer2Preparation::Raster(plan) => {
            let owned_super_res = if job.clean.super_res && job.super_res_backend.is_none() {
                Some(super::super_res::resolve_cached_backend(
                    job.clean.super_res_model_dir.as_deref(),
                    model_progress,
                )?)
            } else {
                None
            };
            let active_super_res = job.super_res_backend.or_else(|| {
                owned_super_res
                    .as_deref()
                    .map(|b| b as &dyn super::super_res::SuperResBackend)
            });
            let active_job = Layer2Job {
                indices: job.indices,
                clean: job.clean,
                single_kept: job.single_kept,
                resolved_dewarp: job.resolved_dewarp,
                cancel: job.cancel,
                super_res_backend: active_super_res,
                use_super_res_render_budget: job.use_super_res_render_budget,
                on_page: job.on_page,
                speculative: job.speculative,
            };
            apply_layer2_pages(doc, output_layout, plan, &active_job)
        }
    }
}

/// Assemble the Layer 2 [`CleanReport`] shared by the no-raster path and both
/// serial/parallel execution strategies.
fn layer2_clean_report(dto_pages: Vec<CleanPageDto>, warnings: Vec<String>) -> CleanReport {
    CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: false,
            layer2_enabled: true,
            pages: dto_pages,
        },
        warnings,
    }
}

/// Build the ordered DTO list for a plan that has no raster pages by zipping
/// the requested indices with their per-page skip decisions. Shared with the
/// no-raster path so warning order (page order) and DTO field order stay in one
/// place.
fn push_plan_layer2_dtos(
    dto_pages: &mut Vec<CleanPageDto>,
    warnings: &mut Vec<String>,
    output_layout: &[OutputPageLayout],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    indices: &[usize],
    skip_reasons: &[Option<CleanSkipReason>],
) {
    for (&idx, &skip) in indices.iter().zip(skip_reasons.iter()) {
        let layout = &output_layout[idx];
        let resolved = resolved_dewarp.get(&layout.output_page_number);
        match skip {
            Some(reason) => {
                push_skipped_layer2_dto(dto_pages, warnings, layout, reason, resolved);
            }
            None => push_pass_through_layer2_dto(dto_pages, layout, resolved),
        }
    }
}

fn push_skipped_layer2_dto(
    dto_pages: &mut Vec<CleanPageDto>,
    warnings: &mut Vec<String>,
    layout: &OutputPageLayout,
    reason: CleanSkipReason,
    resolved: Option<&ResolvedPageDewarp>,
) {
    let out_num = layout.output_page_number;
    if reason == CleanSkipReason::Annotations {
        warnings.push(format!(
            "Warning: output page {out_num} (from input page {}) contains /Annots; skipped background whitening",
            layout.source_input_page
        ));
    } else if reason == CleanSkipReason::UserUnit {
        warnings.push(format!(
            "Warning: output page {out_num} (from input page {}) has non-default /UserUnit; skipped background whitening",
            layout.source_input_page
        ));
    }
    dto_pages.push(CleanPageDto {
        output_page_number: layout.output_page_number,
        source_input_page: layout.source_input_page,
        skew_deg: 0.0,
        content_box: None,
        detected_color_space: None,
        effective_clean_mode: None,
        skipped_reason: Some(reason),
        dewarp_status: resolved.map(|d| d.status),
        dewarp_curvature: None,
        dewarp_mesh: None,
        ink_black_point: None,
        ink_applied: None,
        figure_protected_ratio: None,
    });
}

fn push_pass_through_layer2_dto(
    dto_pages: &mut Vec<CleanPageDto>,
    layout: &OutputPageLayout,
    resolved: Option<&ResolvedPageDewarp>,
) {
    dto_pages.push(CleanPageDto {
        output_page_number: layout.output_page_number,
        source_input_page: layout.source_input_page,
        skew_deg: 0.0,
        content_box: None,
        detected_color_space: None,
        effective_clean_mode: None,
        skipped_reason: None,
        dewarp_status: resolved.map(|d| d.status),
        dewarp_curvature: resolved.and_then(|d| d.curvature),
        dewarp_mesh: resolved.and_then(|d| d.mesh.clone()),
        ink_black_point: None,
        ink_applied: None,
        figure_protected_ratio: None,
    });
}

/// Pure per-page Layer 2 rasterization plan (requested DPI, native DPI, page size,
/// and super-resolution mode resolved into concrete target DPI / hayro scale / pixel cap).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layer2RenderPlan {
    pub target_dpi: f64,
    pub render_scale: f32,
    pub max_in_long_side: f64,
}

impl Layer2RenderPlan {
    pub(crate) fn compute(
        requested_dpi: f64,
        native_dpi: Option<f64>,
        max_side_pt: f64,
        super_res: bool,
    ) -> Self {
        let max_in_long_side = if super_res {
            MAX_SUPER_RES_INPUT_LONG_SIDE_PX
        } else {
            MAX_RENDER_LONG_SIDE_PX
        };
        let target_dpi = if super_res {
            effective_super_res_input_dpi(requested_dpi, native_dpi, max_side_pt)
        } else {
            effective_target_dpi(requested_dpi, native_dpi, max_side_pt)
        };
        let render_scale =
            render_scale_with_max_long_side(target_dpi, max_side_pt, max_in_long_side);
        Self {
            target_dpi,
            render_scale,
            max_in_long_side,
        }
    }
}

/// Shared DPI selection skeleton: optionally cap at `native_dpi * 1.15` when
/// `native_dpi` is positive and at least `native_min_dpi`, optionally apply a
/// DPI floor, then cap the long side to `max_long_side_px` and floor at 18 DPI.
fn effective_dpi_capped(
    requested_dpi: f64,
    native_dpi: Option<f64>,
    max_side_pt: f64,
    native_min_dpi: f64,
    min_dpi: f64,
    max_long_side_px: f64,
) -> f64 {
    let mut target = match native_dpi {
        Some(native) if native > 0.0 && native >= native_min_dpi => {
            requested_dpi.min(native * 1.15)
        }
        _ => requested_dpi,
    };
    if min_dpi > 0.0 {
        target = target.max(min_dpi);
    }
    if max_side_pt > 0.0 {
        target = target.min(max_long_side_px / max_side_pt * 72.0);
    }
    target.max(18.0)
}

/// Compute the render DPI for a page, suppressing pointless upscaling and capping
/// the rendered long side to `MAX_RENDER_LONG_SIDE_PX`.
pub(crate) fn effective_target_dpi(
    requested_dpi: f64,
    native_dpi: Option<f64>,
    max_side_pt: f64,
) -> f64 {
    effective_dpi_capped(
        requested_dpi,
        native_dpi,
        max_side_pt,
        NATIVE_DPI_CAP_THRESHOLD,
        0.0,
        MAX_RENDER_LONG_SIDE_PX,
    )
}

/// Compute the input render DPI for 2x super-resolution: targets half of the
/// requested output DPI, avoids upscaling above `native_dpi * 1.15` (floored at
/// `36.0` DPI), and caps the rendered long side to `MAX_SUPER_RES_INPUT_LONG_SIDE_PX`
/// (`2100px`) so the 2x output stays within `4200px`.
pub(crate) fn effective_super_res_input_dpi(
    requested_output_dpi: f64,
    native_dpi: Option<f64>,
    max_side_pt: f64,
) -> f64 {
    effective_dpi_capped(
        requested_output_dpi / 2.0,
        native_dpi,
        max_side_pt,
        0.0,
        MIN_SUPER_RES_INPUT_DPI,
        MAX_SUPER_RES_INPUT_LONG_SIDE_PX,
    )
}

/// Uniformly scale `(w, h)` down when its long side exceeds `max_long_side_px`,
/// then return rounded, `[1, max_long_side_px]`-clamped pixel dimensions.
pub(crate) fn clamp_long_side_to_pixels(w: f64, h: f64, max_long_side_px: f64) -> (f64, f64) {
    let mut w = w;
    let mut h = h;
    let long_side = w.max(h);
    if long_side > max_long_side_px {
        let scale = max_long_side_px / long_side;
        w *= scale;
        h *= scale;
    }
    (
        w.round().clamp(1.0, max_long_side_px),
        h.round().clamp(1.0, max_long_side_px),
    )
}

/// Convert a target DPI into a hayro render scale, bounded by the `--clean-dpi`
/// contract maximum (600 DPI) and, more importantly, by `max_long_side_px`.
/// A small minimum scale (1px) is preserved for pathological MediaBox values.
fn render_scale_with_max_long_side(
    target_dpi: f64,
    max_side_pt: f64,
    max_long_side_px: f64,
) -> f32 {
    let base = (target_dpi / 72.0).clamp(0.25, MAX_CLEAN_DPI / 72.0);
    if !max_side_pt.is_finite() || max_side_pt <= 0.0 {
        return base as f32;
    }
    let cap = (max_long_side_px / max_side_pt).max(1.0 / max_side_pt);
    base.min(cap) as f32
}

#[cfg(test)]
fn render_scale(target_dpi: f64, max_side_pt: f64) -> f32 {
    render_scale_with_max_long_side(target_dpi, max_side_pt, MAX_RENDER_LONG_SIDE_PX)
}

fn estimate_native_dpi(doc: &Document, page_id: ObjectId, max_side_pt: f64) -> Option<f64> {
    if max_side_pt <= 0.0 {
        return None;
    }
    let page_dict = doc.get_dictionary(page_id).ok()?;
    let resources = page_dict.get(b"Resources").ok()?;
    let mut visited = HashSet::new();
    let mut max_px = 0u32;
    collect_max_image_pixels(doc, resources, &mut visited, 0, &mut max_px);
    if max_px == 0 {
        return None;
    }
    Some(f64::from(max_px) / max_side_pt * 72.0)
}

fn collect_max_image_pixels(
    doc: &Document,
    object: &Object,
    visited: &mut HashSet<ObjectId>,
    depth: usize,
    max_px: &mut u32,
) {
    if depth > 16 {
        return;
    }
    if let Object::Reference(id) = object
        && !visited.insert(*id)
    {
        return;
    }
    let Ok(resolved) = deref_object(doc, object) else {
        return;
    };
    let Ok(resources) = resolved.as_dict() else {
        return;
    };
    let Ok(xobjects) = resources.get(b"XObject") else {
        return;
    };
    let Ok(xobjects) = deref_object(doc, xobjects) else {
        return;
    };
    let Ok(xdict) = xobjects.as_dict() else {
        return;
    };
    for (_, value) in xdict.iter() {
        if let Object::Reference(id) = value
            && !visited.insert(*id)
        {
            continue;
        }
        let Ok(child) = deref_object(doc, value) else {
            continue;
        };
        if let Ok(stream) = child.as_stream() {
            match stream.dict.get(b"Subtype").and_then(|o| o.as_name()) {
                Ok(name) if name == b"Image" => {
                    let w = dict_image_dimension(&stream.dict, b"Width").unwrap_or(0);
                    let h = dict_image_dimension(&stream.dict, b"Height").unwrap_or(0);
                    *max_px = (*max_px).max(w.max(h));
                }
                Ok(name) if name == b"Form" => {
                    if let Ok(form_resources) = stream.dict.get(b"Resources") {
                        collect_max_image_pixels(doc, form_resources, visited, depth + 1, max_px);
                    }
                }
                _ => {}
            }
        } else if let Ok(dict) = child.as_dict()
            && let Ok(Object::Name(name)) = dict.get(b"Subtype")
            && name == b"Image"
        {
            let w = dict_image_dimension(dict, b"Width").unwrap_or(0);
            let h = dict_image_dimension(dict, b"Height").unwrap_or(0);
            *max_px = (*max_px).max(w.max(h));
        }
    }
}

#[cfg(test)]
mod split_tests;
#[cfg(test)]
mod tests;
