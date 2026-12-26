//! Layer 2 opt-in background whitening: page orchestration, preview wrappers,
//! and DPI planning. Pure pixel filters live in [`filters`], raster helpers in
//! [`raster`], and post-dewarp Layer 1 adaptation in [`post_dewarp`].

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, Object, ObjectId};

use crate::geometry::{PdfRect, Rotation};
use crate::ocr::model_store::ModelProgressFn;
use crate::ocr::render::rgba_premul_to_rgb_on_white;
use crate::pdf_obj::deref_object;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::compose::unified_target_size_for_layout;
use super::dewarp::{
    CylindricalDewarpModel, DewarpStatus, ResolvedPageDewarp, dewarp_rgb_catmull_rom,
};
use super::encode::{
    EncodedPageImage, dict_image_dimension, encode_ccitt_g4, encode_jpeg_gray, encode_jpeg_rgb,
    replace_page_with_image,
};
use super::plan::decide_page_for_doc;
use super::protect::{
    FigureProtectionEstimator, FigureProtectionMap, SignalFigureProtectionEstimator,
};
use super::{
    CleanMode, CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, CleanSummaryDto,
    ColorClass, PageCleanModeOverride,
};

mod filters;
mod post_dewarp;
mod raster;

use self::filters::{
    classify_color, darken_ink_rgb_impl, darken_ink_rgb_in_place,
    darken_ink_rgb_in_place_with_protection, despeckle_rgb_in_place, enhance_text_rgb_impl,
    enhance_text_rgb_in_place, rgb_to_luma, sauvola_dark_mask, whiten_and_darken_ink_rgb_in_place,
    whiten_and_darken_ink_rgb_in_place_with_protection, whiten_rgb_in_place,
    whiten_rgb_in_place_with_protection,
};
use self::post_dewarp::apply_post_dewarp_layer1_rgb;

/// Maximum rendered long side for Layer 2 rasterization (memory bound).
const MAX_RENDER_LONG_SIDE_PX: f64 = 4200.0;
/// Maximum input long side fed to 2x super-resolution so 2x output stays within `MAX_RENDER_LONG_SIDE_PX`.
const MAX_SUPER_RES_INPUT_LONG_SIDE_PX: f64 = MAX_RENDER_LONG_SIDE_PX / 2.0;
/// Lower bound for 2x super-resolution input DPI (prevents pathological sub-36 DPI inputs).
const MIN_SUPER_RES_INPUT_DPI: f64 = 36.0;
/// Maximum long side for post-dewarp Layer 1 analysis grayscale downscaling.
const MAX_ANALYSIS_DIM_PX: f64 = 2048.0;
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

/// Result of one page's ink-contrast pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InkContrastOutcome {
    pub black_point: u8,
    pub applied: bool,
}

/// Apply opt-in Layer 2 background whitening/despeckle/dewarp/super-resolution across output pages,
/// accepting a pre-resolved super-resolution backend and page progress callback.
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
    let indices: Vec<usize> = (0..output_layout.len()).collect();
    run_layer2_pages(
        doc,
        output_layout,
        &indices,
        clean,
        single_kept,
        resolved_dewarp,
        cancel,
        super_res_backend,
        on_page,
        None,
    )
}

/// Apply Layer 2 processing to selected output pages for previews without
/// encoding any other page in the document, forwarding optional
/// super-resolution model download progress to the shared resolver when the
/// preview needs to fetch a missing model on first use.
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
    run_layer2_pages(
        doc,
        output_layout,
        indices,
        clean,
        single_kept,
        resolved_dewarp,
        None,
        super_res_backend,
        None,
        model_progress,
    )?;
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
    indices: &[usize],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
) -> Result<Layer2Preparation> {
    check_layer2_cancel(cancel)?;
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
        check_layer2_cancel(cancel)?;
        let out_num = output_layout[idx].output_page_number;
        let skip = decide_page_for_doc(doc, ordered_page_ids[idx], clean, out_num)?.layer2_skip;
        let resolved = resolved_dewarp.get(&out_num);
        let dewarp_applied =
            resolved.is_some_and(|d| d.status == DewarpStatus::Applied && d.mesh.is_some());
        if skip.is_none() && (dewarp_applied || clean.page_needs_layer2_without_dewarp(out_num)) {
            any_raster = true;
            total_raster_pages += 1;
        }
        skip_reasons.push(skip);
    }

    if !any_raster {
        let mut dto_pages = Vec::with_capacity(indices.len());
        let mut warnings = Vec::new();
        for (&idx, &skip) in indices.iter().zip(skip_reasons.iter()) {
            let layout = &output_layout[idx];
            let out_num = layout.output_page_number;
            let resolved = resolved_dewarp.get(&out_num);
            if let Some(reason) = skip {
                push_skipped_layer2_dto(&mut dto_pages, &mut warnings, layout, reason, resolved);
            } else {
                push_pass_through_layer2_dto(&mut dto_pages, layout, resolved);
            }
        }
        return Ok(Layer2Preparation::Complete(CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: false,
                layer2_enabled: true,
                pages: dto_pages,
            },
            warnings,
        }));
    }

    Ok(Layer2Preparation::Raster(Layer2RasterPlan {
        ordered_page_ids,
        skip_reasons,
        total_raster_pages,
    }))
}

/// Resolve a missing super-resolution backend only after planning proved that
/// at least one page needs rasterization, then run the page loop.
#[allow(clippy::too_many_arguments)]
fn run_layer2_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    on_page: Option<&dyn Fn(usize, usize)>,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<CleanReport> {
    match prepare_layer2_pages(
        doc,
        output_layout,
        indices,
        clean,
        single_kept,
        resolved_dewarp,
        cancel,
    )? {
        Layer2Preparation::Complete(report) => Ok(report),
        Layer2Preparation::Raster(plan) => {
            let owned_super_res = if clean.super_res && super_res_backend.is_none() {
                Some(super::super_res::resolve_cached_backend(
                    clean.super_res_model_dir.as_deref(),
                    model_progress,
                )?)
            } else {
                None
            };
            let active_super_res = super_res_backend.or_else(|| {
                owned_super_res
                    .as_deref()
                    .map(|b| b as &dyn super::super_res::SuperResBackend)
            });
            apply_layer2_pages(
                doc,
                output_layout,
                indices,
                plan,
                clean,
                single_kept,
                resolved_dewarp,
                cancel,
                active_super_res,
                on_page,
            )
        }
    }
}

fn check_layer2_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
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
        output_page_number: out_num,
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

struct EncodedLayer2Page {
    encoded: EncodedPageImage,
    effective_mode: CleanMode,
    color_class: ColorClass,
    ink_black_point: Option<u8>,
    ink_applied: Option<bool>,
    figure_protected_ratio: Option<f64>,
}

#[allow(clippy::too_many_arguments)]
fn apply_dewarp_to_rgb(
    rgb: &mut Vec<u8>,
    width: &mut u32,
    height: &mut u32,
    disp_w: &mut f64,
    disp_h: &mut f64,
    resolved: Option<&ResolvedPageDewarp>,
    dewarp_applied: bool,
    max_in_long_side: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Option<DewarpStatus>> {
    let mut status = resolved.map(|d| d.status);
    if dewarp_applied && let Some(mesh) = resolved.and_then(|d| d.mesh.as_ref()) {
        let model = CylindricalDewarpModel::new(mesh, *width, *height)?;
        let mut dw_f = (f64::from(*height) * model.out_aspect_wh).max(1.0);
        let mut dh_f = f64::from(*height).max(1.0);
        let long_side = dw_f.max(dh_f);
        if long_side > max_in_long_side {
            let cap_scale = max_in_long_side / long_side;
            dw_f *= cap_scale;
            dh_f *= cap_scale;
        }
        let dw = dw_f.round().clamp(1.0, max_in_long_side) as u32;
        let dh = dh_f.round().clamp(1.0, max_in_long_side) as u32;
        let warped = dewarp_rgb_catmull_rom(
            rgb,
            *width as usize,
            *height as usize,
            dw as usize,
            dh as usize,
            &model,
            cancel,
        )?;
        *rgb = warped;
        *width = dw;
        *height = dh;
        *disp_w = *disp_h * (f64::from(*width) / f64::from(*height).max(1.0));
        status = Some(DewarpStatus::Applied);
    }
    Ok(status)
}

fn apply_super_res_to_page(
    rgb: Vec<u8>,
    width: &mut u32,
    height: &mut u32,
    clean: &CleanOptions,
    backend: &dyn super::super_res::SuperResBackend,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>> {
    check_layer2_cancel(cancel)?;
    let in_w = *width as usize;
    let in_h = *height as usize;
    let (out_rgb, out_w, out_h) =
        backend.upscale_2x_rgb(&rgb, in_w, in_h, clean.protect_figures)?;
    super::super_res::validate_upscaled_dimensions(in_w, in_h, out_w, out_h)?;
    let expected_bytes = out_w
        .checked_mul(out_h)
        .and_then(|px| px.checked_mul(3))
        .ok_or_else(|| {
            PdfukeiError::SuperResInference(format!(
                "Super-resolution output dimensions overflow: {out_w}x{out_h}"
            ))
        })?;
    if out_rgb.len() != expected_bytes {
        return Err(PdfukeiError::SuperResInference(format!(
            "Super-resolution RGB buffer mismatch for {out_w}x{out_h} (got {} bytes, expected {expected_bytes})",
            out_rgb.len()
        )));
    }
    *width = u32::try_from(out_w).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Output width exceeds u32: {out_w}"))
    })?;
    *height = u32::try_from(out_h).map_err(|_| {
        PdfukeiError::SuperResInference(format!("Output height exceeds u32: {out_h}"))
    })?;
    Ok(out_rgb)
}

fn encode_layer2_page(
    rgb: &mut [u8],
    width: u32,
    height: u32,
    clean: &CleanOptions,
    out_num: usize,
    target_dpi: f64,
) -> Result<EncodedLayer2Page> {
    let effective_dpi = if clean.super_res {
        target_dpi * 2.0
    } else {
        target_dpi
    };
    // `doc-restoration 0.2.0` defaults to `BackgroundPolicy::WhitenPaper`; skip `whiten_rgb_*`
    // when super-resolution is active to prevent double whitening.
    let effective_whiten = clean.whiten && !clean.super_res;
    let enhancement_active = clean.enhance_text && clean.enhance_strength > 0.0;
    let protection: Option<FigureProtectionMap> =
        if clean.protect_figures && (effective_whiten || clean.darken_ink || enhancement_active) {
            Some(SignalFigureProtectionEstimator.estimate(
                rgb,
                width as usize,
                height as usize,
                effective_dpi,
            ))
        } else {
            None
        };
    let protect = protection.as_ref();
    let ink_outcome = if clean.darken_ink {
        if enhancement_active {
            // Suppress PBI-11's dark-side 3x3 USM when --enhance-text is active:
            // the multi-scale enhancement below replaces it in the same Layer 2
            // RGB pass (no double unsharp mask, single rasterize/encode).
            Some(darken_ink_rgb_impl(
                rgb,
                width as usize,
                height as usize,
                effective_whiten,
                clean.whiten_strength,
                clean.ink_strength,
                protect,
                true,
            ))
        } else if effective_whiten {
            Some(if let Some(map) = protect {
                whiten_and_darken_ink_rgb_in_place_with_protection(
                    rgb,
                    width as usize,
                    height as usize,
                    clean.whiten_strength,
                    clean.ink_strength,
                    map,
                )
            } else {
                whiten_and_darken_ink_rgb_in_place(
                    rgb,
                    width as usize,
                    height as usize,
                    clean.whiten_strength,
                    clean.ink_strength,
                )
            })
        } else if let Some(map) = protect {
            Some(darken_ink_rgb_in_place_with_protection(
                rgb,
                width as usize,
                height as usize,
                clean.ink_strength,
                map,
            ))
        } else {
            Some(darken_ink_rgb_in_place(
                rgb,
                width as usize,
                height as usize,
                clean.ink_strength,
            ))
        }
    } else {
        if effective_whiten {
            if let Some(map) = protect {
                whiten_rgb_in_place_with_protection(
                    rgb,
                    width as usize,
                    height as usize,
                    clean.whiten_strength,
                    map,
                );
            } else {
                whiten_rgb_in_place(rgb, width as usize, height as usize, clean.whiten_strength);
            }
        }
        None
    };
    if enhancement_active {
        if clean.darken_ink {
            enhance_text_rgb_impl(
                rgb,
                width as usize,
                height as usize,
                clean.enhance_strength,
                ENHANCE_INTEGRATED_DARK_GAIN_SCALE,
                protect,
            );
        } else {
            enhance_text_rgb_in_place(
                rgb,
                width as usize,
                height as usize,
                clean.enhance_strength,
                protect,
            );
        }
    }
    if clean.despeckle {
        despeckle_rgb_in_place(rgb, width as usize, height as usize, effective_dpi);
    }

    let color_class = classify_color(rgb);
    let mode = effective_mode_for_page(clean, out_num);
    let (encoded, effective_mode): (EncodedPageImage, CleanMode) = match mode {
        CleanMode::Auto => match color_class {
            ColorClass::Gray => (
                encode_jpeg_gray(&rgb_to_luma(rgb), width, height)?,
                CleanMode::Gray,
            ),
            ColorClass::Color => (encode_jpeg_rgb(rgb, width, height)?, CleanMode::Auto),
        },
        CleanMode::Gray => (
            encode_jpeg_gray(&rgb_to_luma(rgb), width, height)?,
            CleanMode::Gray,
        ),
        CleanMode::Mono => {
            let dark = sauvola_dark_mask(rgb, width as usize, height as usize, effective_dpi);
            (encode_ccitt_g4(&dark, width, height)?, CleanMode::Mono)
        }
    };
    Ok(EncodedLayer2Page {
        encoded,
        effective_mode,
        color_class,
        ink_black_point: ink_outcome.map(|o| o.black_point),
        ink_applied: ink_outcome.map(|o| o.applied),
        figure_protected_ratio: protection
            .as_ref()
            .map(|m| (m.protected_ratio() * 10_000.0).round() / 10_000.0),
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_layer2_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    plan: Layer2RasterPlan,
    clean: &CleanOptions,
    single_kept: &[bool],
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    cancel: Option<&AtomicBool>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
    on_page: Option<&dyn Fn(usize, usize)>,
) -> Result<CleanReport> {
    let Layer2RasterPlan {
        ordered_page_ids,
        skip_reasons,
        total_raster_pages,
    } = plan;
    let mut dto_pages = Vec::with_capacity(indices.len());
    let mut warnings = Vec::new();
    let unified_canvas = if clean.is_layer1_enabled() && clean.unify_margins {
        Some(unified_target_size_for_layout(
            doc,
            output_layout,
            &ordered_page_ids,
            single_kept,
            clean,
        )?)
    } else {
        None
    };

    let reachable_before = crate::redact::reachable_objects(doc);

    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for Layer 2 whitening: {e}"
        ))
    })?;
    let pdf = Pdf::new(Arc::new(pdf_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to parse split PDF with hayro for Layer 2 whitening: {e:?}"
        ))
    })?;

    let pages = pdf.pages();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let mut any_replaced = false;
    let mut processed_raster_pages = 0usize;

    for (&idx, &skip) in indices.iter().zip(skip_reasons.iter()) {
        check_layer2_cancel(cancel)?;
        let layout = &mut output_layout[idx];
        let out_num = layout.output_page_number;
        let page_id = ordered_page_ids[idx];
        let resolved = resolved_dewarp.get(&out_num);
        let dewarp_applied =
            resolved.is_some_and(|d| d.status == DewarpStatus::Applied && d.mesh.is_some());

        if let Some(reason) = skip {
            push_skipped_layer2_dto(&mut dto_pages, &mut warnings, layout, reason, resolved);
            continue;
        }
        if !dewarp_applied && !clean.page_needs_layer2_without_dewarp(out_num) {
            push_pass_through_layer2_dto(&mut dto_pages, layout, resolved);
            continue;
        }

        let (mut disp_w, mut disp_h) = layout.crop_box.display_size(layout.rotation);
        let max_side_pt = disp_w.max(disp_h);
        let native_dpi = estimate_native_dpi(doc, page_id, max_side_pt);
        let max_in_long_side = if clean.super_res {
            MAX_SUPER_RES_INPUT_LONG_SIDE_PX
        } else {
            MAX_RENDER_LONG_SIDE_PX
        };
        let target_dpi = if clean.super_res {
            effective_super_res_input_dpi(f64::from(clean.dpi), native_dpi, max_side_pt)
        } else {
            effective_target_dpi(f64::from(clean.dpi), native_dpi, max_side_pt)
        };
        let scale = render_scale_with_max_long_side(target_dpi, max_side_pt, max_in_long_side);

        let page = pages.get(idx).ok_or(PdfukeiError::PageOutOfRange {
            page: idx + 1,
            total: pages.len(),
        })?;
        let pixmap = render(
            page,
            &cache,
            &interpreter,
            &render_settings,
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                ..Default::default()
            },
        );
        let mut width = u32::from(pixmap.width());
        let mut height = u32::from(pixmap.height());
        if width == 0 || height == 0 {
            return Err(PdfukeiError::CleanEncode(format!(
                "output page {out_num} rendered to an empty image"
            )));
        }
        let mut rgb =
            rgba_premul_to_rgb_on_white(pixmap.data_as_u8_slice(), width, height).into_raw();
        drop(pixmap);

        let dewarp_status = apply_dewarp_to_rgb(
            &mut rgb,
            &mut width,
            &mut height,
            &mut disp_w,
            &mut disp_h,
            resolved,
            dewarp_applied,
            max_in_long_side,
            cancel,
        )?;

        let (skew_deg, content_box) =
            if dewarp_status == Some(DewarpStatus::Applied) && clean.is_layer1_enabled() {
                apply_post_dewarp_layer1_rgb(
                    &mut rgb,
                    &mut width,
                    &mut height,
                    &mut disp_w,
                    &mut disp_h,
                    target_dpi,
                    clean,
                    out_num,
                    single_kept[idx],
                    unified_canvas,
                )
            } else {
                (0.0, None)
            };

        if clean.super_res
            && let Some(backend) = super_res_backend
        {
            rgb = apply_super_res_to_page(rgb, &mut width, &mut height, clean, backend, cancel)?;
        }
        let encoded = encode_layer2_page(&mut rgb, width, height, clean, out_num, target_dpi)?;

        check_layer2_cancel(cancel)?;
        replace_page_with_image(doc, page_id, disp_w, disp_h, &encoded.encoded)?;
        layout.crop_box = PdfRect::new(0.0, 0.0, disp_w, disp_h);
        layout.rotation = Rotation::Deg0;
        any_replaced = true;
        processed_raster_pages += 1;
        if let Some(cb) = on_page {
            cb(processed_raster_pages, total_raster_pages);
        }

        dto_pages.push(CleanPageDto {
            output_page_number: out_num,
            source_input_page: layout.source_input_page,
            skew_deg,
            content_box,
            detected_color_space: Some(encoded.color_class),
            effective_clean_mode: Some(encoded.effective_mode),
            skipped_reason: None,
            dewarp_status,
            dewarp_curvature: resolved.and_then(|d| d.curvature),
            dewarp_mesh: resolved.and_then(|d| d.mesh.clone()),
            ink_black_point: encoded.ink_black_point,
            ink_applied: encoded.ink_applied,
            figure_protected_ratio: encoded.figure_protected_ratio,
        });
    }

    drop(cache);
    drop(pdf);

    if any_replaced {
        let reachable_after = crate::redact::reachable_objects(doc);
        for id in reachable_before.difference(&reachable_after) {
            doc.objects.remove(id);
        }
    }

    Ok(CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: false,
            layer2_enabled: true,
            pages: dto_pages,
        },
        warnings,
    })
}

fn effective_mode_for_page(clean: &CleanOptions, out_num: usize) -> CleanMode {
    match clean.page_overrides.get(&out_num).and_then(|o| o.mode) {
        Some(PageCleanModeOverride::Auto) => CleanMode::Auto,
        Some(PageCleanModeOverride::Gray) => CleanMode::Gray,
        Some(PageCleanModeOverride::Mono) => CleanMode::Mono,
        Some(PageCleanModeOverride::Off) | None => clean.mode,
    }
}

/// Compute the render DPI for a page, suppressing pointless upscaling and capping
/// the rendered long side to `MAX_RENDER_LONG_SIDE_PX`.
pub(crate) fn effective_target_dpi(
    requested_dpi: f64,
    native_dpi: Option<f64>,
    max_side_pt: f64,
) -> f64 {
    let mut target = match native_dpi {
        Some(native) if native >= NATIVE_DPI_CAP_THRESHOLD => requested_dpi.min(native * 1.15),
        _ => requested_dpi,
    };
    if max_side_pt > 0.0 {
        target = target.min(MAX_RENDER_LONG_SIDE_PX / max_side_pt * 72.0);
    }
    target.max(18.0)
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
    let requested_in = requested_output_dpi / 2.0;
    let mut target = match native_dpi {
        Some(native) if native > 0.0 => requested_in.min(native * 1.15),
        _ => requested_in,
    };
    target = target.max(MIN_SUPER_RES_INPUT_DPI);
    if max_side_pt > 0.0 {
        target = target.min(MAX_SUPER_RES_INPUT_LONG_SIDE_PX / max_side_pt * 72.0);
    }
    target.max(18.0)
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
mod tests;
