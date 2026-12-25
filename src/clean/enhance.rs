//! Layer 2 opt-in background whitening, illumination estimation, color classification,
//! and pure-Rust JPEG page re-encoding.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, Object, ObjectId};

use crate::geometry::{PdfRect, Rotation};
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
use super::geometry_plan::{Layer1Mode, plan_layer1, should_apply_skew};
use super::plan::decide_page_for_doc;
use super::protect::{
    FigureProtectionEstimator, FigureProtectionMap, SignalFigureProtectionEstimator,
};
use super::{
    CleanMode, CleanOptions, CleanPageDto, CleanReport, CleanSkipReason, CleanSummaryDto,
    ColorClass, PageCleanModeOverride,
};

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
    )
}

/// Apply Layer 2 processing to selected output pages for previews without
/// encoding any other page in the document.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_layer2_preview_pages(
    doc: &mut Document,
    output_layout: &mut [OutputPageLayout],
    indices: &[usize],
    single_kept: &[bool],
    clean: &CleanOptions,
    resolved_dewarp: &BTreeMap<usize, ResolvedPageDewarp>,
    super_res_backend: Option<&dyn super::super_res::SuperResBackend>,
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
                    None,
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

        let mut dewarp_status = resolved.map(|d| d.status);
        if dewarp_applied && let Some(mesh) = resolved.and_then(|d| d.mesh.as_ref()) {
            let model = CylindricalDewarpModel::new(mesh, width, height)?;
            let mut dw_f = (f64::from(height) * model.out_aspect_wh).max(1.0);
            let mut dh_f = f64::from(height).max(1.0);
            let long_side = dw_f.max(dh_f);
            if long_side > max_in_long_side {
                let cap_scale = max_in_long_side / long_side;
                dw_f *= cap_scale;
                dh_f *= cap_scale;
            }
            let dw = dw_f.round().clamp(1.0, max_in_long_side) as u32;
            let dh = dh_f.round().clamp(1.0, max_in_long_side) as u32;
            rgb = dewarp_rgb_catmull_rom(
                &rgb,
                width as usize,
                height as usize,
                dw as usize,
                dh as usize,
                &model,
                cancel,
            )?;
            width = dw;
            height = dh;
            disp_w = disp_h * (f64::from(width) / f64::from(height).max(1.0));
            dewarp_status = Some(DewarpStatus::Applied);
        }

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
            check_layer2_cancel(cancel)?;
            let in_w = width as usize;
            let in_h = height as usize;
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
            width = u32::try_from(out_w).map_err(|_| {
                PdfukeiError::SuperResInference(format!("Output width exceeds u32: {out_w}"))
            })?;
            height = u32::try_from(out_h).map_err(|_| {
                PdfukeiError::SuperResInference(format!("Output height exceeds u32: {out_h}"))
            })?;
            rgb = out_rgb;
        }
        let effective_dpi = if clean.super_res {
            target_dpi * 2.0
        } else {
            target_dpi
        };
        // `doc-restoration 0.2.0` defaults to `BackgroundPolicy::WhitenPaper`; skip `whiten_rgb_*`
        // when super-resolution is active to prevent double whitening.
        let effective_whiten = clean.whiten && !clean.super_res;
        let enhancement_active = clean.enhance_text && clean.enhance_strength > 0.0;
        let protection: Option<FigureProtectionMap> = if clean.protect_figures
            && (effective_whiten || clean.darken_ink || enhancement_active)
        {
            Some(SignalFigureProtectionEstimator.estimate(
                &rgb,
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
                    &mut rgb,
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
                        &mut rgb,
                        width as usize,
                        height as usize,
                        clean.whiten_strength,
                        clean.ink_strength,
                        map,
                    )
                } else {
                    whiten_and_darken_ink_rgb_in_place(
                        &mut rgb,
                        width as usize,
                        height as usize,
                        clean.whiten_strength,
                        clean.ink_strength,
                    )
                })
            } else if let Some(map) = protect {
                Some(darken_ink_rgb_in_place_with_protection(
                    &mut rgb,
                    width as usize,
                    height as usize,
                    clean.ink_strength,
                    map,
                ))
            } else {
                Some(darken_ink_rgb_in_place(
                    &mut rgb,
                    width as usize,
                    height as usize,
                    clean.ink_strength,
                ))
            }
        } else {
            if effective_whiten {
                if let Some(map) = protect {
                    whiten_rgb_in_place_with_protection(
                        &mut rgb,
                        width as usize,
                        height as usize,
                        clean.whiten_strength,
                        map,
                    );
                } else {
                    whiten_rgb_in_place(
                        &mut rgb,
                        width as usize,
                        height as usize,
                        clean.whiten_strength,
                    );
                }
            }
            None
        };
        if enhancement_active {
            if clean.darken_ink {
                enhance_text_rgb_impl(
                    &mut rgb,
                    width as usize,
                    height as usize,
                    clean.enhance_strength,
                    ENHANCE_INTEGRATED_DARK_GAIN_SCALE,
                    protect,
                );
            } else {
                enhance_text_rgb_in_place(
                    &mut rgb,
                    width as usize,
                    height as usize,
                    clean.enhance_strength,
                    protect,
                );
            }
        }
        if clean.despeckle {
            despeckle_rgb_in_place(&mut rgb, width as usize, height as usize, effective_dpi);
        }

        let color_class = classify_color(&rgb);
        let mode = effective_mode_for_page(clean, out_num);
        let (encoded, effective_mode): (EncodedPageImage, CleanMode) = match mode {
            CleanMode::Auto => match color_class {
                ColorClass::Gray => (
                    encode_jpeg_gray(&rgb_to_luma(&rgb), width, height)?,
                    CleanMode::Gray,
                ),
                ColorClass::Color => (encode_jpeg_rgb(&rgb, width, height)?, CleanMode::Auto),
            },
            CleanMode::Gray => (
                encode_jpeg_gray(&rgb_to_luma(&rgb), width, height)?,
                CleanMode::Gray,
            ),
            CleanMode::Mono => {
                let dark = sauvola_dark_mask(&rgb, width as usize, height as usize, effective_dpi);
                (encode_ccitt_g4(&dark, width, height)?, CleanMode::Mono)
            }
        };

        check_layer2_cancel(cancel)?;
        replace_page_with_image(doc, page_id, disp_w, disp_h, &encoded)?;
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
            detected_color_space: Some(color_class),
            effective_clean_mode: Some(effective_mode),
            skipped_reason: None,
            dewarp_status,
            dewarp_curvature: resolved.and_then(|d| d.curvature),
            dewarp_mesh: resolved.and_then(|d| d.mesh.clone()),
            ink_black_point: ink_outcome.map(|o| o.black_point),
            ink_applied: ink_outcome.map(|o| o.applied),
            figure_protected_ratio: protection
                .as_ref()
                .map(|m| (m.protected_ratio() * 10_000.0).round() / 10_000.0),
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

/// Classify an RGB buffer as `Color` when enough chromatic pixels are present.
pub(crate) fn classify_color(rgb: &[u8]) -> ColorClass {
    let total = rgb.len() / 3;
    if total == 0 {
        return ColorClass::Gray;
    }
    let mut chromatic = 0usize;
    for px in rgb.as_chunks::<3>().0 {
        let max = px[0].max(px[1]).max(px[2]);
        let min = px[0].min(px[1]).min(px[2]);
        if max - min > 24 && min < 220 {
            chromatic += 1;
        }
    }
    if chromatic as f64 / total as f64 >= COLOR_RATIO_THRESHOLD {
        ColorClass::Color
    } else {
        ColorClass::Gray
    }
}

/// Sauvola local adaptive binarization returning `true` for dark pixels.
///
/// Uses sliding-window sums equivalent to integral images in `O(W x H)` time
/// and `O(W)` memory: window radius `(15 * target_dpi / 300).max(5)`, `k = 0.25`,
/// `R = 128`: `T = mean * (1 + k * (stddev / R - 1))`; pixel is dark when `luma < T`.
pub(crate) fn sauvola_dark_mask(
    rgb: &[u8],
    width: usize,
    height: usize,
    target_dpi: f64,
) -> Vec<bool> {
    let mut dark = vec![false; width * height];
    if width == 0 || height == 0 {
        return dark;
    }
    let luma = rgb_to_luma(rgb);
    let win_r = (15.0 * target_dpi / 300.0).round().max(5.0) as usize;
    let mut col_sum = vec![0u64; width];
    let mut col_sq = vec![0u64; width];

    let add_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
        let base = row * width;
        for x in 0..width {
            let v = u64::from(luma[base + x]);
            col_sum[x] += v;
            col_sq[x] += v * v;
        }
    };
    let sub_row = |row: usize, col_sum: &mut [u64], col_sq: &mut [u64]| {
        let base = row * width;
        for x in 0..width {
            let v = u64::from(luma[base + x]);
            col_sum[x] -= v;
            col_sq[x] -= v * v;
        }
    };

    for row in 0..=win_r.min(height - 1) {
        add_row(row, &mut col_sum, &mut col_sq);
    }
    let mut pref_sum = vec![0u64; width + 1];
    let mut pref_sq = vec![0u64; width + 1];
    for y in 0..height {
        if y > 0 {
            let add_y = y + win_r;
            if add_y < height {
                add_row(add_y, &mut col_sum, &mut col_sq);
            }
            if y > win_r {
                sub_row(y - win_r - 1, &mut col_sum, &mut col_sq);
            }
        }
        pref_sum[0] = 0;
        pref_sq[0] = 0;
        for x in 0..width {
            pref_sum[x + 1] = pref_sum[x] + col_sum[x];
            pref_sq[x + 1] = pref_sq[x] + col_sq[x];
        }
        let y0 = y.saturating_sub(win_r);
        let y1 = (y + win_r).min(height - 1);
        let rows = (y1 - y0 + 1) as f64;
        for x in 0..width {
            let x0 = x.saturating_sub(win_r);
            let x1 = (x + win_r).min(width - 1);
            let count = rows * ((x1 - x0 + 1) as f64);
            let sum = (pref_sum[x1 + 1] - pref_sum[x0]) as f64;
            let sq = (pref_sq[x1 + 1] - pref_sq[x0]) as f64;
            let mean = sum / count;
            let variance = (sq / count - mean * mean).max(0.0);
            let stddev = variance.sqrt();
            let threshold = mean * (1.0 + 0.25 * (stddev / 128.0 - 1.0));
            let lum = f64::from(luma[y * width + x]);
            // Sauvola's local threshold falls below the mean in flat regions;
            // keep thick dark stroke interiors (uniform dark, low variance) black,
            // but never classify genuinely bright paper (e.g. a dark vignette
            // corner around luminance 115) as ink just because its mean is low.
            let flat_dark_region = stddev < 12.0 && mean < 80.0 && lum < 96.0;
            dark[y * width + x] = lum < threshold || flat_dark_region;
        }
    }
    dark
}

/// Remove only completely isolated small dark components (bounding box at most
/// `3 x 3 px` at 300 DPI scaled) with no other dark pixel in a surrounding ring
/// of radius `max(round(8 * scale), 4)`. Punctuation, dakuten, and ruby dots near
/// strokes fall inside that ring and are preserved.
pub(crate) fn despeckle_rgb_in_place(rgb: &mut [u8], width: usize, height: usize, target_dpi: f64) {
    if width == 0 || height == 0 {
        return;
    }
    let mut dark = sauvola_dark_mask(rgb, width, height, target_dpi);
    let scale = (target_dpi / 300.0).max(0.5);
    let max_dim = (3.0 * scale).round() as usize;
    let ring = ((8.0 * scale).round() as usize).max(4);

    let mut visited = vec![false; width * height];
    let mut to_remove: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..width * height {
        if !dark[start] || visited[start] {
            continue;
        }
        let mut component = Vec::new();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (width, height, 0, 0);
        visited[start] = true;
        stack.push(start);
        while let Some(idx) = stack.pop() {
            component.push(idx);
            let (x, y) = (idx % width, idx / width);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            if x > 0 {
                let n = idx - 1;
                if dark[n] && !visited[n] {
                    visited[n] = true;
                    stack.push(n);
                }
            }
            if x + 1 < width {
                let n = idx + 1;
                if dark[n] && !visited[n] {
                    visited[n] = true;
                    stack.push(n);
                }
            }
            if y > 0 {
                let n = idx - width;
                if dark[n] && !visited[n] {
                    visited[n] = true;
                    stack.push(n);
                }
            }
            if y + 1 < height {
                let n = idx + width;
                if dark[n] && !visited[n] {
                    visited[n] = true;
                    stack.push(n);
                }
            }
        }
        let bw = max_x - min_x + 1;
        let bh = max_y - min_y + 1;
        if bw > max_dim || bh > max_dim {
            continue;
        }
        let rx0 = min_x.saturating_sub(ring);
        let rx1 = (max_x + ring).min(width - 1);
        let ry0 = min_y.saturating_sub(ring);
        let ry1 = (max_y + ring).min(height - 1);
        let mut isolated = true;
        'ring: for ry in ry0..=ry1 {
            for rx in rx0..=rx1 {
                if rx >= min_x && rx <= max_x && ry >= min_y && ry <= max_y {
                    continue;
                }
                if dark[ry * width + rx] {
                    isolated = false;
                    break 'ring;
                }
            }
        }
        if isolated {
            to_remove.extend(component);
        }
    }
    for idx in to_remove {
        dark[idx] = false;
        let base = idx * 3;
        rgb[base] = 255;
        rgb[base + 1] = 255;
        rgb[base + 2] = 255;
    }
}

/// Convert RGB8 to luminance (`0.299 R + 0.587 G + 0.114 B`).
pub(crate) fn rgb_to_luma(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() / 3);
    for px in rgb.as_chunks::<3>().0 {
        let y = 0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]);
        out.push(y.round().clamp(0.0, 255.0) as u8);
    }
    out
}

/// Soft whitening tone curve: maps normalized luminance `y_norm` to `[0, 255]`.
pub(crate) fn soft_tone_curve(y_norm: f64, strength: f64) -> f64 {
    let white_point = 250.0 - 30.0 * strength;
    let black_point = 15.0 * strength;
    let denom = (white_point - black_point).max(1e-6);
    ((y_norm - black_point) / denom).clamp(0.0, 1.0) * 255.0
}

/// Estimate the ink black point as a low percentile of the normalized luma
/// histogram, clamped to `INK_BLACK_POINT_CAP` so a nearly blank page cannot be
/// crushed by treating paper noise as ink.
pub(crate) fn estimate_ink_black_point(hist: &[u64; 256]) -> u8 {
    estimate_hist_percentile_capped(hist, INK_BLACK_POINT_PERCENTILE)
}

/// Estimate the ink black point from unprotected non-paper pixels (`S2_20`).
///
/// Returns `None` when the page lacks enough non-paper unprotected pixels
/// (nearly blank or full-page photo) so paper noise is never treated as ink.
pub(crate) fn estimate_protected_ink_black_point(
    hist_unprot_np: &[u64; 256],
    unprot_total: u64,
    unprot_non_paper: u64,
) -> Option<u8> {
    if unprot_total == 0
        || (unprot_non_paper as f64 / unprot_total as f64) < MIN_UNPROTECTED_NON_PAPER_FRACTION
    {
        return None;
    }
    Some(estimate_hist_percentile_capped(
        hist_unprot_np,
        PROTECTED_INK_BLACK_POINT_PERCENTILE,
    ))
}

fn estimate_hist_percentile_capped(hist: &[u64; 256], percentile: f64) -> u8 {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return 0;
    }
    let target = (((total as f64) * percentile / 100.0).ceil()).max(1.0) as u64;
    let mut acc = 0u64;
    for (value, &count) in hist.iter().enumerate() {
        acc += count;
        if acc >= target {
            return (value as f64).min(INK_BLACK_POINT_CAP) as u8;
        }
    }
    INK_BLACK_POINT_CAP as u8
}

/// Fade the correction out for pages whose ink is already dark so strokes are
/// not thickened or crushed.
fn ink_correction_trust(black_point: f64) -> f64 {
    ((black_point - INK_BLACK_POINT_FLOOR) / (INK_BLACK_POINT_FULL - INK_BLACK_POINT_FLOOR))
        .clamp(0.0, 1.0)
}

/// Ink contrast tone curve in illumination-normalized luminance space.
///
/// Broad power gamma built from the estimated `black_point` and `strength`,
/// with a smooth attenuation tail in `[INK_SOFT_TAIL_START, INK_PAPER_FLOOR]`
/// so midtones darken uniformly while the paper floor stays untouched. Pins
/// `0` and `255`, is identity at zero strength or `black_point <= 32`, and is
/// monotone non-decreasing for every input.
pub(crate) fn ink_tone_curve(y: f64, black_point: f64, strength: f64) -> f64 {
    let y = y.clamp(0.0, 255.0);
    let black_point = black_point.clamp(0.0, 255.0);
    let amount = (strength.clamp(0.0, 1.0) * ink_correction_trust(black_point)).clamp(0.0, 1.0);
    if amount <= 0.0 || black_point <= 0.0 || black_point >= INK_PAPER_FLOOR {
        return y;
    }
    let target_black = (black_point * (1.0 - amount)).max(1.0);
    let gamma = ((target_black / INK_PAPER_FLOOR).ln() / (black_point / INK_PAPER_FLOOR).ln())
        .clamp(1.0, INK_GAMMA_MAX);
    if gamma <= 1.0 || y >= INK_PAPER_FLOOR {
        return y;
    }
    let yg = INK_PAPER_FLOOR * (y / INK_PAPER_FLOOR).powf(gamma);
    let t = ((y - INK_SOFT_TAIL_START) / (INK_PAPER_FLOOR - INK_SOFT_TAIL_START)).clamp(0.0, 1.0);
    let w = 1.0 - t * t * (3.0 - 2.0 * t);
    (y + (yg - y) * w).clamp(0.0, 255.0)
}

/// Chroma-dependent ink weight: neutral ink gets full effect, saturated marks
/// (small legends, color glyphs) are attenuated to 15% so hue and lightness
/// stay close to the original.
fn chroma_ink_weight(r: f64, g: f64, b: f64) -> f64 {
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    ((56.0 - chroma) / 36.0).clamp(0.15, 1.0)
}

/// Separable box mean over a `width x height` f32 buffer with clamped edges.
/// Uses per-row prefix sums plus a vertical sliding window so total work is
/// `O(W * H)` and only one output buffer is allocated.
fn box_mean_separable_f32(src: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    if width == 0 || height == 0 || src.len() < width.saturating_mul(height) {
        return Vec::new();
    }
    let n = width * height;
    let mut out = vec![0.0f32; n];
    let mut prefix = vec![0.0f64; width + 1];
    for y in 0..height {
        let row = &src[y * width..(y + 1) * width];
        prefix[0] = 0.0;
        for x in 0..width {
            prefix[x + 1] = prefix[x] + f64::from(row[x]);
        }
        for x in 0..width {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(width - 1);
            let sum = prefix[x1 + 1] - prefix[x0];
            out[y * width + x] = (sum / (x1 - x0 + 1) as f64) as f32;
        }
    }
    let mut column = vec![0.0f32; height];
    for x in 0..width {
        for y in 0..height {
            column[y] = out[y * width + x];
        }
        let mut window = 0.0f64;
        for &v in &column[..=radius.min(height - 1)] {
            window += f64::from(v);
        }
        for y in 0..height {
            if y > 0 {
                if y > radius {
                    window -= f64::from(column[y - radius - 1]);
                }
                let add = y + radius;
                if add < height {
                    window += f64::from(column[add]);
                }
            }
            let y0 = y.saturating_sub(radius);
            let y1 = (y + radius).min(height - 1);
            out[y * width + x] = (window / (y1 - y0 + 1) as f64) as f32;
        }
    }
    out
}

/// Minimum fraction of bright, low-chroma pixels required to trust the page
/// as paper-backed. Full-bleed photos and large colorful maps fall below this
/// threshold and are left un-whitened instead of being bleached white.
const MIN_PAPER_CANDIDATE_FRACTION: f64 = 0.10;

/// Fraction of pixels that look like paper (bright and near-achromatic).
fn paper_candidate_fraction(rgb: &[u8], width: usize, height: usize) -> f64 {
    let total = (width * height).min(rgb.len() / 3);
    if total == 0 {
        return 0.0;
    }
    let mut paper = 0usize;
    for px in rgb.as_chunks::<3>().0.iter().take(total) {
        let max = px[0].max(px[1]).max(px[2]);
        let min = px[0].min(px[1]).min(px[2]);
        if max - min <= 24 {
            let luma =
                0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]);
            if luma >= 100.0 {
                paper += 1;
            }
        }
    }
    paper as f64 / total as f64
}

/// Whiten paper background in place (legacy path without figure protection).
pub(crate) fn whiten_rgb_in_place(rgb: &mut [u8], width: usize, height: usize, strength: f64) {
    whiten_rgb_impl(rgb, width, height, strength, None);
}

/// Whiten paper background in place with continuous figure protection (`W1` blend)
/// and high-luminance chromatic preservation (`chroma_gate`).
pub(crate) fn whiten_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: &FigureProtectionMap,
) {
    whiten_rgb_impl(rgb, width, height, strength, Some(protection));
}

fn whiten_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: Option<&FigureProtectionMap>,
) {
    if width == 0 || height == 0 {
        return;
    }
    if paper_candidate_fraction(rgb, width, height) < MIN_PAPER_CANDIDATE_FRACTION {
        return;
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let strength = strength.clamp(0.0, 1.0);
    let use_chroma_guard = protection.is_some();
    let active_map = protection.filter(|m| !m.is_empty());
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 3;
            let r = f64::from(rgb[idx]);
            let g = f64::from(rgb[idx + 1]);
            let b = f64::from(rgb[idx + 2]);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let bg = sample_bilinear(&background, w8, h8, x, y).max(32.0);
            let y_norm = (luma * 255.0 / bg).min(255.0);
            let y_out = soft_tone_curve(y_norm, strength);
            let gain = y_out / y_norm.max(1.0);
            let scale = 255.0 / bg * gain;
            let rn = r * scale;
            let gn = g * scale;
            let bn = b * scale;
            let gate = if use_chroma_guard {
                let chroma = r.max(g).max(b) - r.min(g).min(b);
                ((40.0 - chroma) / 24.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let t = ((y_out - 238.0) / 17.0).clamp(0.0, 1.0) * gate;
            let wr = rn * (1.0 - t) + y_out * t;
            let wg = gn * (1.0 - t) + y_out * t;
            let wb = bn * (1.0 - t) + y_out * t;
            let (out_r, out_g, out_b) = if let Some(map) = active_map {
                let p = f64::from(map.sample_bilinear(x, y, width, height));
                (
                    r * p + wr * (1.0 - p),
                    g * p + wg * (1.0 - p),
                    b * p + wb * (1.0 - p),
                )
            } else {
                (wr, wg, wb)
            };
            rgb[idx] = clamp_u8(out_r);
            rgb[idx + 1] = clamp_u8(out_g);
            rgb[idx + 2] = clamp_u8(out_b);
        }
    }
}

/// Apply the opt-in ink contrast curve in place (legacy whole-page black point).
pub(crate) fn darken_ink_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(rgb, width, height, false, 0.0, strength, None, false)
}

/// Apply the opt-in ink contrast curve in place with continuous figure protection:
/// estimates black point over unprotected non-paper pixels (`S2_20`) and attenuates
/// luminance shifts by `(1.0 - p)`.
pub(crate) fn darken_ink_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: &FigureProtectionMap,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        false,
        0.0,
        strength,
        Some(protection),
        false,
    )
}

/// Unified single-pass whiten + darken-ink correction (no figure protection).
pub(crate) fn whiten_and_darken_ink_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_strength: f64,
    ink_strength: f64,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        true,
        whiten_strength,
        ink_strength,
        None,
        false,
    )
}

/// Unified single-pass whiten + darken-ink correction with continuous figure
/// protection (`W1` blend) and the small-color chroma attenuation gate.
pub(crate) fn whiten_and_darken_ink_rgb_in_place_with_protection(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_strength: f64,
    ink_strength: f64,
    protection: &FigureProtectionMap,
) -> InkContrastOutcome {
    darken_ink_rgb_impl(
        rgb,
        width,
        height,
        true,
        whiten_strength,
        ink_strength,
        Some(protection),
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn darken_ink_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    whiten_requested: bool,
    whiten_strength: f64,
    ink_strength: f64,
    protection: Option<&FigureProtectionMap>,
    suppress_usm: bool,
) -> InkContrastOutcome {
    let no_op = InkContrastOutcome {
        black_point: 0,
        applied: false,
    };
    if width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return no_op;
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let active_map = protection.filter(|m| !m.is_empty());

    // Single illumination-normalized luminance pass shared by black-point
    // estimation, the dark-side 3x3 USM, gamma, and paper-tail whitening.
    let mut y_norm = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let idx = i * 3;
            let luma = 0.299 * f64::from(rgb[idx])
                + 0.587 * f64::from(rgb[idx + 1])
                + 0.114 * f64::from(rgb[idx + 2]);
            let bg = sample_bilinear(&background, w8, h8, x, y).max(32.0);
            y_norm[i] = (luma * 255.0 / bg).min(255.0) as f32;
        }
    }

    let black_point = if protection.is_some() {
        let mut hist_unprot_np = [0u64; 256];
        let mut unprot_total = 0u64;
        let mut unprot_np = 0u64;
        for y in 0..height {
            for x in 0..width {
                let p = active_map.map_or(0.0, |m| m.sample_bilinear(x, y, width, height));
                if p >= 0.5 {
                    continue;
                }
                let normalized = f64::from(y_norm[y * width + x]);
                unprot_total += 1;
                if normalized < INK_PAPER_CUTOFF_LUMA {
                    hist_unprot_np[normalized.round().clamp(0.0, 255.0) as usize] += 1;
                    unprot_np += 1;
                }
            }
        }
        estimate_protected_ink_black_point(&hist_unprot_np, unprot_total, unprot_np)
    } else {
        let mut hist = [0u64; 256];
        for &normalized in &y_norm {
            hist[f64::from(normalized).round().clamp(0.0, 255.0) as usize] += 1;
        }
        Some(estimate_ink_black_point(&hist))
    };
    let Some(black_point) = black_point else {
        if whiten_requested {
            whiten_rgb_impl(rgb, width, height, whiten_strength, protection);
        }
        return no_op;
    };

    let amount = ink_strength.clamp(0.0, 1.0) * ink_correction_trust(f64::from(black_point));
    if amount <= 0.0 {
        if whiten_requested {
            whiten_rgb_impl(rgb, width, height, whiten_strength, protection);
        }
        return InkContrastOutcome {
            black_point,
            applied: false,
        };
    }

    let do_whiten = whiten_requested
        && paper_candidate_fraction(rgb, width, height) >= MIN_PAPER_CANDIDATE_FRACTION;
    let white_point = 252.0 - 10.0 * whiten_strength.clamp(0.0, 1.0);
    let local_mean = if suppress_usm {
        None
    } else {
        Some(box_mean_separable_f32(
            &y_norm,
            width,
            height,
            INK_USM_RADIUS,
        ))
    };

    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let idx = i * 3;
            let r = f64::from(rgb[idx]);
            let g = f64::from(rgb[idx + 1]);
            let b = f64::from(rgb[idx + 2]);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let chroma = r.max(g).max(b) - r.min(g).min(b);
            let ink_weight = chroma_ink_weight(r, g, b);
            let yn = f64::from(y_norm[i]);
            let valley = local_mean.as_ref().map_or(0.0, |mean| {
                (f64::from(mean[i]) - yn - INK_USM_NOISE_FLOOR).max(0.0)
            });
            let y_pre = (yn - INK_USM_ALPHA * amount * ink_weight * valley).max(0.0);
            let y_out = if y_pre <= INK_PAPER_FLOOR {
                let y_ink = ink_tone_curve(y_pre, f64::from(black_point), ink_strength);
                yn + (y_ink - yn) * ink_weight
            } else if do_whiten {
                let t_w = ((y_pre - INK_PAPER_FLOOR) / (white_point - INK_PAPER_FLOOR).max(1e-6))
                    .clamp(0.0, 1.0);
                let s_w = t_w * t_w * (3.0 - 2.0 * t_w);
                INK_PAPER_FLOOR + s_w * (255.0 - INK_PAPER_FLOOR)
            } else {
                y_pre
            };

            // High-luma chromatic guard: neutral paper is pushed to pure white
            // while bright colored graphics (e.g. high-luma yellow) keep chroma.
            let gate = ((40.0 - chroma) / 24.0).clamp(0.0, 1.0);
            let t = ((y_out - 238.0) / 17.0).clamp(0.0, 1.0) * gate;
            let (tr, tg, tb) = if luma < 1e-6 || (r == g && g == b) {
                (y_out, y_out, y_out)
            } else {
                let scale = y_out / luma;
                let rn = r * scale;
                let gn = g * scale;
                let bn = b * scale;
                (
                    rn * (1.0 - t) + y_out * t,
                    gn * (1.0 - t) + y_out * t,
                    bn * (1.0 - t) + y_out * t,
                )
            };

            let (out_r, out_g, out_b) = if let Some(map) = active_map {
                let p = f64::from(map.sample_bilinear(x, y, width, height));
                (
                    r * p + tr * (1.0 - p),
                    g * p + tg * (1.0 - p),
                    b * p + tb * (1.0 - p),
                )
            } else {
                (tr, tg, tb)
            };
            rgb[idx] = clamp_u8(out_r);
            rgb[idx + 1] = clamp_u8(out_g);
            rgb[idx + 2] = clamp_u8(out_b);
        }
    }
    InkContrastOutcome {
        black_point,
        applied: true,
    }
}

/// Apply PBI-18 C2 text readability enhancement in place (single-pass multi-scale
/// asymmetric USM with a fixed dead-zone and a paper-background output ceiling).
///
/// Peak memory: at most 3 full-resolution `f32` buffers (`y_norm` plus the two
/// box-mean outputs); the illumination map is 1/8-scale. Deterministic, O(W*H).
pub(crate) fn enhance_text_rgb_in_place(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    protection: Option<&FigureProtectionMap>,
) {
    enhance_text_rgb_impl(rgb, width, height, strength, 1.0, protection);
}

fn enhance_text_rgb_impl(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    strength: f64,
    dark_gain_scale: f64,
    protection: Option<&FigureProtectionMap>,
) {
    if width == 0
        || height == 0
        || rgb.len() < width.saturating_mul(height).saturating_mul(3)
        || !strength.is_finite()
        || strength <= 0.0
    {
        return;
    }
    let (background, w8, h8) = estimate_illumination_map(rgb, width, height);
    let active_map = protection.filter(|m| !m.is_empty());
    let n = width * height;

    // Full-res f32 buffer 1/3: illumination-normalized luminance.
    let mut y_norm = vec![0.0f32; n];
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let idx = i * 3;
            let luma = 0.299 * f64::from(rgb[idx])
                + 0.587 * f64::from(rgb[idx + 1])
                + 0.114 * f64::from(rgb[idx + 2]);
            let bg = sample_bilinear(&background, w8, h8, x, y).max(ENHANCE_MIN_BG);
            y_norm[i] = (luma * 255.0 / bg) as f32;
        }
    }

    // Full-res f32 buffers 2/3 and 3/3: 3x3 and 7x7 local means.
    let mean_small = box_mean_separable_f32(&y_norm, width, height, ENHANCE_DETAIL_RADIUS_SMALL);
    let mean_large = box_mean_separable_f32(&y_norm, width, height, ENHANCE_DETAIL_RADIUS_LARGE);

    let s = strength.clamp(0.0, 1.0);
    let dark_gain = ENHANCE_DARK_GAIN * s * dark_gain_scale.clamp(0.0, 1.0);
    let light_gain = ENHANCE_LIGHT_GAIN * s;
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let idx = i * 3;
            let r = f64::from(rgb[idx]);
            let g = f64::from(rgb[idx + 1]);
            let b = f64::from(rgb[idx + 2]);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            // Preserve a pure-black pixel and avoid division by zero.
            if luma < 1e-6 {
                continue;
            }
            let bg = sample_bilinear(&background, w8, h8, x, y).max(ENHANCE_MIN_BG);
            let z = luma * 255.0 / bg;
            let detail = ENHANCE_DETAIL_SMALL_WEIGHT * (z - f64::from(mean_small[i]))
                + ENHANCE_DETAIL_LARGE_WEIGHT * (z - f64::from(mean_large[i]));
            let ink_weight = chroma_ink_weight(r, g, b);
            let delta_z = if detail < 0.0 {
                -dark_gain * ink_weight * (-detail - ENHANCE_DETAIL_NOISE_FLOOR).max(0.0)
            } else {
                light_gain * ink_weight * (detail - ENHANCE_DETAIL_NOISE_FLOOR).max(0.0)
            };
            let delta = delta_z * bg / 255.0;
            // Never exceed the estimated local paper background (or an already
            // brighter input pixel, which is left unchanged rather than haloed).
            let ceiling = 255.0_f64.min(luma.max(bg));
            let out_y = (luma + delta).min(ceiling).clamp(0.0, 255.0);
            let gray = r == g && g == b;
            let (tr, tg, tb) = if gray {
                (out_y, out_y, out_y)
            } else {
                let scale = out_y / luma;
                (r * scale, g * scale, b * scale)
            };
            let (out_r, out_g, out_b) = if let Some(map) = active_map {
                let p = f64::from(map.sample_bilinear(x, y, width, height));
                (
                    r * p + tr * (1.0 - p),
                    g * p + tg * (1.0 - p),
                    b * p + tb * (1.0 - p),
                )
            } else {
                (tr, tg, tb)
            };
            if gray {
                let v = clamp_u8(out_r);
                rgb[idx] = v;
                rgb[idx + 1] = v;
                rgb[idx + 2] = v;
            } else {
                rgb[idx] = clamp_u8(out_r);
                rgb[idx + 1] = clamp_u8(out_g);
                rgb[idx + 2] = clamp_u8(out_b);
            }
        }
    }
}

/// Apply Layer 1 equivalent geometry (`--deskew`, `--crop-border`, `--unify-margins`,
/// `--content-box`, `--margin-mode`) directly to a post-dewarp RGB buffer.
#[allow(clippy::too_many_arguments)]
fn apply_post_dewarp_layer1_rgb(
    rgb: &mut Vec<u8>,
    width: &mut u32,
    height: &mut u32,
    disp_w: &mut f64,
    disp_h: &mut f64,
    target_dpi: f64,
    clean: &CleanOptions,
    out_num: usize,
    is_single_kept: bool,
    unified_canvas: Option<(f64, f64)>,
) -> (f64, Option<[f64; 4]>) {
    let w_us = (*width as usize).max(1);
    let h_us = (*height as usize).max(1);
    let (mut ana_gray, ana_w, ana_h) = downscale_rgb_to_analysis_gray(rgb, w_us, h_us);
    let ana_eff_dpi = target_dpi * (ana_w as f64 / w_us as f64);

    let mut skew_deg = 0.0;
    if clean.deskew {
        skew_deg = super::deskew::detect_skew_deg(&ana_gray, ana_w, ana_h);
        if should_apply_skew(skew_deg) {
            *rgb = rotate_rgb_upright(rgb, w_us, h_us, skew_deg);
            ana_gray = super::deskew::rotate_gray_upright(&ana_gray, ana_w, ana_h, skew_deg);
        }
    }

    let manual_box = clean
        .page_overrides
        .get(&out_num)
        .and_then(|o| o.content_box);
    let content_box = if let Some(manual) = manual_box {
        manual
    } else if clean.crop_border {
        super::border::detect_content_box(&ana_gray, ana_w, ana_h, ana_eff_dpi)
    } else {
        super::geometry_plan::FULL_CONTENT_BOX
    };

    let original_disp_w = *disp_w;
    let original_disp_h = *disp_h;
    let geom = plan_layer1(
        original_disp_w,
        original_disp_h,
        skew_deg,
        content_box,
        clean,
        is_single_kept,
        unified_canvas.unwrap_or((original_disp_w, original_disp_h)),
    );

    // Pixel bounds/rounding are the raster adapter's responsibility; the
    // placement mode, target canvas, scale, and clip decisions come from the
    // shared point-space Layer1Plan.
    let pixel_bounds = |box_rect: super::NormalizedRect| -> (usize, usize, usize, usize) {
        let px0 = (box_rect.x0 * w_us as f64)
            .floor()
            .clamp(0.0, (w_us - 1) as f64) as usize;
        let px1 = (box_rect.x1 * w_us as f64)
            .ceil()
            .clamp((px0 + 1) as f64, w_us as f64) as usize;
        let py0 = (box_rect.y0 * h_us as f64)
            .floor()
            .clamp(0.0, (h_us - 1) as f64) as usize;
        let py1 = (box_rect.y1 * h_us as f64)
            .ceil()
            .clamp((py0 + 1) as f64, h_us as f64) as usize;
        (px0, py0, px1, py1)
    };

    match geom.mode {
        Layer1Mode::Trim => {
            let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
            let crop_pw = px1 - px0;
            let crop_ph = py1 - py0;
            *rgb = crop_rgb_region(rgb, w_us, px0, py0, crop_pw, crop_ph);
            *width = crop_pw as u32;
            *height = crop_ph as u32;
            *disp_w = geom.out_w;
            *disp_h = geom.out_h;
        }
        Layer1Mode::Unified => {
            let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
            let crop_pw = px1 - px0;
            let crop_ph = py1 - py0;
            let px_per_pt = (h_us as f64) / original_disp_h.max(1e-6);
            let mut cw_f = (geom.out_w * px_per_pt).max(1.0);
            let mut ch_f = (geom.out_h * px_per_pt).max(1.0);
            let long_side = cw_f.max(ch_f);
            if long_side > MAX_RENDER_LONG_SIDE_PX {
                let s = MAX_RENDER_LONG_SIDE_PX / long_side;
                cw_f *= s;
                ch_f *= s;
            }
            let canvas_w = cw_f.round().clamp(1.0, MAX_RENDER_LONG_SIDE_PX) as usize;
            let canvas_h = ch_f.round().clamp(1.0, MAX_RENDER_LONG_SIDE_PX) as usize;
            let drawn_w = ((geom.clip_w) / geom.out_w.max(1e-6) * canvas_w as f64)
                .round()
                .clamp(1.0, canvas_w as f64) as usize;
            let drawn_h = ((geom.clip_h) / geom.out_h.max(1e-6) * canvas_h as f64)
                .round()
                .clamp(1.0, canvas_h as f64) as usize;

            let cropped = crop_rgb_region(rgb, w_us, px0, py0, crop_pw, crop_ph);
            let scaled = resize_rgb_bilinear(&cropped, crop_pw, crop_ph, drawn_w, drawn_h);
            let mut canvas = vec![255u8; canvas_w * canvas_h * 3];
            let ox = (canvas_w - drawn_w) / 2;
            let oy = (canvas_h - drawn_h) / 2;
            for row in 0..drawn_h {
                let src_start = row * drawn_w * 3;
                let dst_start = ((oy + row) * canvas_w + ox) * 3;
                canvas[dst_start..dst_start + drawn_w * 3]
                    .copy_from_slice(&scaled[src_start..src_start + drawn_w * 3]);
            }
            *rgb = canvas;
            *width = canvas_w as u32;
            *height = canvas_h as u32;
            *disp_w = geom.out_w;
            *disp_h = geom.out_h;
        }
        Layer1Mode::ClipOnly => {
            if geom.clip_content {
                let (px0, py0, px1, py1) = pixel_bounds(geom.content_box);
                mask_rgb_outside_box_white(rgb, w_us, h_us, px0, py0, px1, py1);
            }
        }
    }

    (
        (geom.skew_deg * 100.0).round() / 100.0,
        Some([
            geom.content_box.x0,
            geom.content_box.y0,
            geom.content_box.x1,
            geom.content_box.y1,
        ]),
    )
}

fn downscale_rgb_to_analysis_gray(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> (Vec<f64>, usize, usize) {
    let max_side = width.max(height) as f64;
    let scale = if max_side > MAX_ANALYSIS_DIM_PX {
        MAX_ANALYSIS_DIM_PX / max_side
    } else {
        1.0
    };
    let aw = ((width as f64 * scale).round() as usize).max(1);
    let ah = ((height as f64 * scale).round() as usize).max(1);
    let mut gray = Vec::with_capacity(aw * ah);
    for ay in 0..ah {
        let sy = ((ay as f64 + 0.5) / ah as f64 * height as f64)
            .floor()
            .clamp(0.0, (height - 1) as f64) as usize;
        for ax in 0..aw {
            let sx = ((ax as f64 + 0.5) / aw as f64 * width as f64)
                .floor()
                .clamp(0.0, (width - 1) as f64) as usize;
            let i = (sy * width + sx) * 3;
            gray.push(
                0.299 * f64::from(rgb[i])
                    + 0.587 * f64::from(rgb[i + 1])
                    + 0.114 * f64::from(rgb[i + 2]),
            );
        }
    }
    (gray, aw, ah)
}

fn rotate_rgb_upright(rgb: &[u8], width: usize, height: usize, skew_deg: f64) -> Vec<u8> {
    if skew_deg.abs() < 1e-6 || width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return rgb.to_vec();
    }
    let rad = skew_deg.to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());
    let cx = (width as f64) * 0.5;
    let cy = (height as f64) * 0.5;
    let mut out = vec![255u8; width * height * 3];
    for dy_i in 0..height {
        let dy = (dy_i as f64) - cy;
        for dx_i in 0..width {
            let dx = (dx_i as f64) - cx;
            let sx = dx * cos_a - dy * sin_a + cx;
            let sy = dx * sin_a + dy * cos_a + cy;
            if sx < 0.0 || sy < 0.0 || sx >= (width - 1) as f64 || sy >= (height - 1) as f64 {
                continue;
            }
            let ix = sx.floor() as usize;
            let iy = sy.floor() as usize;
            let fx = sx - (ix as f64);
            let fy = sy - (iy as f64);
            let base = (iy * width + ix) * 3;
            let right = base + 3;
            let down = base + width * 3;
            let diag = down + 3;
            let dst = (dy_i * width + dx_i) * 3;
            for c in 0..3 {
                let p00 = f64::from(rgb[base + c]);
                let p10 = f64::from(rgb[right + c]);
                let p01 = f64::from(rgb[down + c]);
                let p11 = f64::from(rgb[diag + c]);
                let top = p00 + fx * (p10 - p00);
                let bot = p01 + fx * (p11 - p01);
                out[dst + c] = clamp_u8(top + fy * (bot - top));
            }
        }
    }
    out
}

fn crop_rgb_region(
    rgb: &[u8],
    src_w: usize,
    px0: usize,
    py0: usize,
    crop_w: usize,
    crop_h: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(crop_w * crop_h * 3);
    for row in 0..crop_h {
        let start = ((py0 + row) * src_w + px0) * 3;
        out.extend_from_slice(&rgb[start..start + crop_w * 3]);
    }
    out
}

fn mask_rgb_outside_box_white(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    px0: usize,
    py0: usize,
    px1: usize,
    py1: usize,
) {
    for y in 0..h {
        for x in 0..w {
            if x < px0 || x >= px1 || y < py0 || y >= py1 {
                let i = (y * w + x) * 3;
                rgb[i] = 255;
                rgb[i + 1] = 255;
                rgb[i + 2] = 255;
            }
        }
    }
}

fn resize_rgb_bilinear(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![255u8; dw * dh * 3];
    for dy in 0..dh {
        let sy = ((dy as f64 + 0.5) / dh as f64 * sh as f64 - 0.5).clamp(0.0, (sh - 1) as f64);
        let iy = sy.floor() as usize;
        let iy1 = (iy + 1).min(sh - 1);
        let fy = sy - iy as f64;
        for dx in 0..dw {
            let sx = ((dx as f64 + 0.5) / dw as f64 * sw as f64 - 0.5).clamp(0.0, (sw - 1) as f64);
            let ix = sx.floor() as usize;
            let ix1 = (ix + 1).min(sw - 1);
            let fx = sx - ix as f64;
            let i00 = (iy * sw + ix) * 3;
            let i10 = (iy * sw + ix1) * 3;
            let i01 = (iy1 * sw + ix) * 3;
            let i11 = (iy1 * sw + ix1) * 3;
            let dst = (dy * dw + dx) * 3;
            for c in 0..3 {
                let p00 = f64::from(src[i00 + c]);
                let p10 = f64::from(src[i10 + c]);
                let p01 = f64::from(src[i01 + c]);
                let p11 = f64::from(src[i11 + c]);
                let top = p00 + fx * (p10 - p00);
                let bot = p01 + fx * (p11 - p01);
                out[dst + c] = clamp_u8(top + fy * (bot - top));
            }
        }
    }
    out
}

fn clamp_u8(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Build the 1/8-scale illumination map `B(x, y)` using a separable monotonic-deque
/// morphological closing (dilation then erosion) of the downscaled luminance.
pub(crate) fn estimate_illumination_map(
    rgb: &[u8],
    width: usize,
    height: usize,
) -> (Vec<f32>, usize, usize) {
    let w8 = width.div_ceil(8).max(1);
    let h8 = height.div_ceil(8).max(1);
    let mut sums = vec![0.0f64; w8 * h8];
    let mut counts = vec![0u32; w8 * h8];
    for y in 0..height {
        let by = y / 8;
        for x in 0..width {
            let bx = x / 8;
            let idx = (y * width + x) * 3;
            let luma = 0.299 * f64::from(rgb[idx])
                + 0.587 * f64::from(rgb[idx + 1])
                + 0.114 * f64::from(rgb[idx + 2]);
            sums[by * w8 + bx] += luma;
            counts[by * w8 + bx] += 1;
        }
    }
    let luma8: Vec<f32> = sums
        .iter()
        .zip(counts.iter())
        .map(|(s, c)| {
            if *c > 0 {
                (*s / f64::from(*c)) as f32
            } else {
                255.0
            }
        })
        .collect();
    let radius = ((w8 as f64) * 0.025).round().max(2.0) as usize;

    // Closing = dilation (max) then erosion (min), separable horizontal then vertical.
    let horiz_max = sliding_rows(&luma8, w8, h8, radius, true);
    let vert_max = sliding_cols(&horiz_max, w8, h8, radius, true);
    let horiz_min = sliding_rows(&vert_max, w8, h8, radius, false);
    let closed = sliding_cols(&horiz_min, w8, h8, radius, false);
    let repaired = repair_large_foreground(&closed, w8, h8);
    (repaired, w8, h8)
}

/// Number of terms in the 2D cubic paper-surface polynomial.
const SURFACE_TERMS: usize = 10;

fn surface_basis(u: f64, v: f64) -> [f64; SURFACE_TERMS] {
    [
        1.0,
        u,
        v,
        u * u,
        u * v,
        v * v,
        u * u * u,
        u * u * v,
        u * v * v,
        v * v * v,
    ]
}

fn surface_eval(coef: &[f64; SURFACE_TERMS], u: f64, v: f64) -> f64 {
    let phi = surface_basis(u, v);
    let mut sum = 0.0;
    for (c, p) in coef.iter().zip(phi.iter()) {
        sum += c * p;
    }
    sum
}

fn norm_coord(index: usize, len: usize) -> f64 {
    if len <= 1 {
        0.0
    } else {
        2.0 * index as f64 / (len - 1) as f64 - 1.0
    }
}

fn solve_surface_system(
    mut a: [[f64; SURFACE_TERMS]; SURFACE_TERMS],
    mut b: [f64; SURFACE_TERMS],
) -> Option<[f64; SURFACE_TERMS]> {
    for col in 0..SURFACE_TERMS {
        let mut pivot = col;
        for row in (col + 1)..SURFACE_TERMS {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        let diag = a[col][col];
        for cell in &mut a[col][col..] {
            *cell /= diag;
        }
        b[col] /= diag;
        for row in 0..SURFACE_TERMS {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor == 0.0 {
                continue;
            }
            for c in col..SURFACE_TERMS {
                a[row][c] -= factor * a[col][c];
            }
            b[row] -= factor * b[col];
        }
    }
    Some(b)
}

/// Repair large dark/colored foreground regions (thicker than the closing kernel)
/// so the illumination estimate does not collapse onto the foreground itself.
///
/// A robust cubic paper-surface is fitted to non-foreground cells and substituted
/// only where the closing result is significantly below the surface; paper cells
/// (including vignetted corners) keep their local closing value.
fn repair_large_foreground(closed: &[f32], w8: usize, h8: usize) -> Vec<f32> {
    repair_large_foreground_with_iterations(closed, w8, h8).0
}

/// Cheap O(N) pre-check: ordinary paper pages (smooth vignette or uniform)
/// have no closed-map cells far below the brightest paper value, so the
/// expensive 4-iteration cubic surface fit can be skipped. Non-finite input
/// takes the safe fallback path without running the fit.
fn needs_surface_repair(closed: &[f32], w8: usize, h8: usize) -> bool {
    if w8 < 2 || h8 < 2 || closed.len() < w8 * h8 {
        return false;
    }
    let mut high = 0.0f32;
    for &v in closed.iter().take(w8 * h8) {
        if !v.is_finite() {
            return false;
        }
        if v > high {
            high = v;
        }
    }
    if high <= 1.0 {
        return false;
    }
    let threshold = high * 0.60;
    closed.iter().take(w8 * h8).any(|&v| v < threshold)
}

fn repair_large_foreground_with_iterations(
    closed: &[f32],
    w8: usize,
    h8: usize,
) -> (Vec<f32>, usize) {
    let n = closed.len();
    if w8 < 2 || h8 < 2 || n == 0 {
        return (closed.to_vec(), 0);
    }
    if closed.iter().any(|v| !v.is_finite()) {
        return (
            closed
                .iter()
                .map(|&v| if v.is_finite() { v } else { 255.0 })
                .collect(),
            0,
        );
    }
    if !needs_surface_repair(closed, w8, h8) {
        return (closed.to_vec(), 0);
    }
    let mut active = vec![true; n];
    let mut surface: Option<Vec<f64>> = None;
    let mut iterations = 0usize;
    for _ in 0..4 {
        iterations += 1;
        let mut ata = [[0.0f64; SURFACE_TERMS]; SURFACE_TERMS];
        let mut atb = [0.0f64; SURFACE_TERMS];
        let mut count = 0usize;
        for y in 0..h8 {
            let v = norm_coord(y, h8);
            for x in 0..w8 {
                let i = y * w8 + x;
                if !active[i] {
                    continue;
                }
                let u = norm_coord(x, w8);
                let phi = surface_basis(u, v);
                let value = f64::from(closed[i]);
                for r in 0..SURFACE_TERMS {
                    atb[r] += phi[r] * value;
                    for c in 0..SURFACE_TERMS {
                        ata[r][c] += phi[r] * phi[c];
                    }
                }
                count += 1;
            }
        }
        if count < SURFACE_TERMS {
            break;
        }
        let Some(coef) = solve_surface_system(ata, atb) else {
            break;
        };
        let mut preds = Vec::with_capacity(n);
        for y in 0..h8 {
            let v = norm_coord(y, h8);
            for x in 0..w8 {
                let u = norm_coord(x, w8);
                preds.push(surface_eval(&coef, u, v));
            }
        }
        for i in 0..n {
            active[i] = f64::from(closed[i]) >= preds[i] - 8.0;
        }
        surface = Some(preds);
    }
    let Some(preds) = surface else {
        return (closed.to_vec(), 0);
    };
    let mut out = closed.to_vec();
    for i in 0..n {
        let pred = preds[i].clamp(1.0, 255.0);
        let c = f64::from(closed[i]);
        if c < pred * 0.92 {
            out[i] = pred as f32;
        }
    }
    (out, iterations)
}

fn sliding_rows(src: &[f32], w: usize, h: usize, radius: usize, take_max: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let res = sliding_extreme_1d(row, radius, take_max);
        out[y * w..(y + 1) * w].copy_from_slice(&res);
    }
    out
}

fn sliding_cols(src: &[f32], w: usize, h: usize, radius: usize, take_max: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    let mut col = vec![0.0f32; h];
    for x in 0..w {
        for (y, slot) in col.iter_mut().enumerate() {
            *slot = src[y * w + x];
        }
        let res = sliding_extreme_1d(&col, radius, take_max);
        for (y, value) in res.into_iter().enumerate() {
            out[y * w + x] = value;
        }
    }
    out
}

/// Sliding window max/min with edge clamping using a monotonic deque (`O(N)`).
pub(crate) fn sliding_extreme_1d(src: &[f32], radius: usize, take_max: bool) -> Vec<f32> {
    let n = src.len();
    let mut out = vec![0.0f32; n];
    if n == 0 {
        return out;
    }
    let mut deque: VecDeque<usize> = VecDeque::new();
    let mut added: isize = -1;
    for (i, slot) in out.iter_mut().enumerate() {
        let want_right = (i + radius).min(n - 1) as isize;
        while added < want_right {
            added += 1;
            let idx = added as usize;
            while let Some(&back) = deque.back() {
                let dominated = if take_max {
                    src[back] <= src[idx]
                } else {
                    src[back] >= src[idx]
                };
                if dominated {
                    deque.pop_back();
                } else {
                    break;
                }
            }
            deque.push_back(idx);
        }
        let left_bound = i.saturating_sub(radius);
        while let Some(&front) = deque.front() {
            if front < left_bound {
                deque.pop_front();
            } else {
                break;
            }
        }
        if let Some(&best) = deque.front() {
            *slot = src[best];
        }
    }
    out
}

/// Bilinear interpolation of the 1/8-scale map at full-resolution pixel `(x, y)`.
pub(crate) fn sample_bilinear(map: &[f32], w8: usize, h8: usize, x: usize, y: usize) -> f64 {
    if w8 == 0 || h8 == 0 || map.is_empty() {
        return 255.0;
    }
    let fx = ((x as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (w8 - 1) as f64);
    let fy = ((y as f64 + 0.5) / 8.0 - 0.5).clamp(0.0, (h8 - 1) as f64);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w8 - 1);
    let y1 = (y0 + 1).min(h8 - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    let v00 = f64::from(map[y0 * w8 + x0]);
    let v10 = f64::from(map[y0 * w8 + x1]);
    let v01 = f64::from(map[y1 * w8 + x0]);
    let v11 = f64::from(map[y1 * w8 + x1]);
    let top = v00 * (1.0 - tx) + v10 * tx;
    let bottom = v01 * (1.0 - tx) + v11 * tx;
    top * (1.0 - ty) + bottom * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_extreme(src: &[f32], radius: usize, take_max: bool) -> Vec<f32> {
        let n = src.len();
        let mut out = vec![0.0f32; n];
        for (i, slot) in out.iter_mut().enumerate() {
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(n - 1);
            let mut best = src[lo];
            for &v in &src[lo..=hi] {
                if take_max {
                    if v > best {
                        best = v;
                    }
                } else if v < best {
                    best = v;
                }
            }
            *slot = best;
        }
        out
    }

    #[test]
    fn monotonic_deque_matches_naive_reference_for_min_and_max() {
        let mut src = Vec::new();
        let mut x = 12345u64;
        for i in 0..137 {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let v = ((x >> 33) % 256) as f32 + ((i % 7) as f32) * 3.5;
            src.push(v);
        }
        for radius in [0usize, 1, 2, 3, 5, 11] {
            assert_eq!(
                sliding_extreme_1d(&src, radius, true),
                naive_extreme(&src, radius, true),
                "max mismatch at radius {radius}"
            );
            assert_eq!(
                sliding_extreme_1d(&src, radius, false),
                naive_extreme(&src, radius, false),
                "min mismatch at radius {radius}"
            );
        }
    }

    #[test]
    fn soft_tone_curve_boundaries_at_strength_extremes() {
        // Background reaches pure white at any strength.
        for strength in [0.0, 0.5, 1.0] {
            assert!((soft_tone_curve(255.0, strength) - 255.0).abs() < 1e-9);
        }
        // strength 0.0: no black-point clipping, middle tones preserved.
        assert!((soft_tone_curve(100.0, 0.0) - 102.0).abs() < 1e-6);
        // strength 1.0: black point clips dark pixels and lifts bright midtones.
        assert_eq!(soft_tone_curve(10.0, 1.0), 0.0);
        let lifted = soft_tone_curve(150.0, 1.0);
        assert!(lifted > 160.0 && lifted < 175.0, "lifted={lifted}");
    }

    #[test]
    fn classify_color_uses_chromatic_ratio_threshold() {
        let gray = vec![200u8; 100 * 3];
        assert_eq!(classify_color(&gray), ColorClass::Gray);

        // Isolated noise well below 0.05% stays gray.
        let mut sparse = vec![200u8; 4000 * 3];
        sparse[..3].copy_from_slice(&[220, 20, 20]);
        assert_eq!(classify_color(&sparse), ColorClass::Gray);

        // Clearly chromatic page (red block) is color.
        let mut colored = vec![250u8; 100 * 3];
        for px in colored.as_chunks_mut::<3>().0.iter_mut().take(30) {
            px.copy_from_slice(&[200, 30, 30]);
        }
        assert_eq!(classify_color(&colored), ColorClass::Color);
    }

    #[test]
    fn render_scale_covers_300_and_600_dpi_contract_and_caps_long_side() {
        // 300pt page: 600 DPI is 2500px, safely inside the 4200px cap.
        let norm = 300.0f64;
        assert!((render_scale(300.0, norm) - 300.0f32 / 72.0).abs() < 1e-5);
        assert!((render_scale(600.0, norm) - 600.0f32 / 72.0).abs() < 1e-5);
        assert!((render_scale(900.0, norm) - 600.0f32 / 72.0).abs() < 1e-5);
        assert!((render_scale(72.0, norm) - 1.0).abs() < 1e-5);
        // Pathological huge MediaBox cannot bypass the 4200px long-side cap.
        let huge_pt = 100_000.0f64;
        let s = f64::from(render_scale(300.0, huge_pt));
        assert!(
            huge_pt * s <= 4200.0 + 1e-3,
            "rendered long side exceeds cap: {}",
            huge_pt * s
        );
        let s = f64::from(render_scale(18.0, 1.0e9));
        assert!(1.0e9 * s <= 4200.0 + 1e-3);
    }

    #[test]
    fn effective_target_dpi_suppresses_upscale_and_caps_long_side() {
        // Native 300 DPI caps requested 600 to 345.
        let capped = effective_target_dpi(600.0, Some(300.0), 842.0);
        assert!((capped - 345.0).abs() < 1e-6);
        // Low native DPI (<150) uses requested DPI.
        assert_eq!(effective_target_dpi(300.0, Some(72.0), 595.0), 300.0);
        // Huge page: 4200px long side limit.
        let huge = effective_target_dpi(300.0, None, 4200.0);
        assert!((huge - 72.0).abs() < 1e-6);
    }

    #[test]
    fn rgb_to_luma_handles_gray_and_white() {
        assert_eq!(rgb_to_luma(&[255, 255, 255, 0, 0, 0]), vec![255, 0]);
    }

    #[test]
    fn paper_candidate_fraction_separates_saturated_photo_and_paper() {
        let photo: Vec<u8> = (0..1000)
            .flat_map(|i| {
                let v = (i % 200) as u8;
                [220, 40 + v / 4, 30]
            })
            .collect();
        assert_eq!(paper_candidate_fraction(&photo, 100, 10), 0.0);

        let mut paper = vec![0u8; 100 * 10 * 3];
        for px in paper.as_chunks_mut::<3>().0 {
            px.copy_from_slice(&[225, 225, 225]);
        }
        assert!((paper_candidate_fraction(&paper, 100, 10) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn whiten_preserves_large_red_block_against_vignette() {
        let (w, h) = (240usize, 320usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let fx = x as f64 / (w - 1) as f64 - 0.5;
                let fy = y as f64 / (h - 1) as f64 - 0.5;
                let r = ((fx * fx + fy * fy).sqrt() / std::f64::consts::FRAC_1_SQRT_2).min(1.0);
                let illum = (235.0 - 75.0 * r).round() as u8;
                let (px, py) = (x as f64 / w as f64, y as f64 / h as f64);
                let (rr, gg, bb) = if (0.12..0.30).contains(&px) && (0.08..0.22).contains(&py) {
                    (205, 30, 30)
                } else {
                    (illum, illum, illum)
                };
                let idx = (y * w + x) * 3;
                rgb[idx] = rr;
                rgb[idx + 1] = gg;
                rgb[idx + 2] = bb;
            }
        }
        whiten_rgb_in_place(&mut rgb, w, h, 0.5);
        let idx = (45 * w + 50) * 3;
        let (red_r, red_g) = (i32::from(rgb[idx]), i32::from(rgb[idx + 1]));
        assert!(
            red_r > red_g + 80,
            "large red block must keep its hue: r={red_r}, g={red_g}"
        );
        assert_eq!(&rgb[..3], &[255, 255, 255], "vignetted corner must whiten");
        assert_eq!(classify_color(&rgb), ColorClass::Color);
    }

    #[test]
    fn bilinear_sample_clamps_edges_and_matches_map_center() {
        let map = vec![10.0f32, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0];
        let (w8, h8) = (3, 3);
        assert!((sample_bilinear(&map, w8, h8, 12, 12) - 52.5).abs() < 1e-4);
        assert!((sample_bilinear(&map, w8, h8, 0, 0) - 10.0).abs() < 1e-6);
        assert!((sample_bilinear(&map, w8, h8, 400, 400) - 90.0).abs() < 1e-6);
    }

    fn set_gray(rgb: &mut [u8], w: usize, x: usize, y: usize, v: u8) {
        let base = (y * w + x) * 3;
        rgb[base] = v;
        rgb[base + 1] = v;
        rgb[base + 2] = v;
    }

    #[test]
    fn sauvola_uniform_background_is_not_marked_dark() {
        let (w, h) = (100usize, 80usize);
        let rgb = vec![235u8; w * h * 3];
        let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
        assert!(
            dark.iter().all(|&d| !d),
            "uniform paper must never be binarized as dark ink"
        );
    }

    #[test]
    fn sauvola_low_luminance_vignette_does_not_blacken_dark_paper() {
        let (w, h) = (160usize, 120usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = (100.0 + 140.0 * (x as f64 / (w - 1) as f64)).round() as u8;
                set_gray(&mut rgb, w, x, y, v);
            }
        }
        // Uniform dark-paper corner region (~100-120) must stay light.
        let flat = sauvola_dark_mask(&rgb, w, h, 300.0);
        for &(x, y) in &[(2, 2), (10, 10), (20, 60), (5, 110)] {
            assert!(
                !flat[y * w + x],
                "dark vignette paper must stay light at ({x},{y})"
            );
        }
        // Add a dark text bar; it must be detected while dark corners remain light.
        for y in 50..56 {
            for x in 60..100 {
                set_gray(&mut rgb, w, x, y, 25);
            }
        }
        let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
        for y in 51..55 {
            for x in 65..95 {
                assert!(dark[y * w + x], "text must be dark at ({x},{y})");
            }
        }
        for &(x, y) in &[(2, 2), (10, 10), (20, 60), (5, 110)] {
            assert!(
                !dark[y * w + x],
                "dark vignette paper must stay light with text at ({x},{y})"
            );
        }
    }

    #[test]
    fn sauvola_preserves_dark_text_under_illumination_gradient() {
        let (w, h) = (160usize, 120usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = (140.0 + 100.0 * (x as f64 / (w - 1) as f64)).round() as u8;
                set_gray(&mut rgb, w, x, y, v);
            }
        }
        for y in 30..36 {
            for x in 40..120 {
                set_gray(&mut rgb, w, x, y, 25);
            }
        }
        // Also add a thick dark stroke to verify interiors do not hollow out.
        for y in 60..80 {
            for x in 20..60 {
                set_gray(&mut rgb, w, x, y, 25);
            }
        }
        let dark = sauvola_dark_mask(&rgb, w, h, 300.0);
        for y in 31..35 {
            for x in 45..115 {
                assert!(dark[y * w + x], "text stroke must be dark at ({x},{y})");
            }
        }
        for y in 65..75 {
            for x in 30..50 {
                assert!(
                    dark[y * w + x],
                    "thick dark stroke interior must stay dark at ({x},{y})"
                );
            }
        }
        for (x, y) in [(5, 5), (155, 5), (5, 115), (155, 115), (80, 90)] {
            assert!(!dark[y * w + x], "paper must stay light at ({x},{y})");
        }
    }

    #[test]
    fn despeckle_removes_isolated_dust_but_protects_punctuation_near_strokes() {
        let (w, h) = (120usize, 80usize);
        let mut rgb = vec![235u8; w * h * 3];
        // Isolated 2x2 dust speck.
        for y in 10..12 {
            for x in 10..12 {
                set_gray(&mut rgb, w, x, y, 20);
            }
        }
        // Text stroke at x=60..62, y=20..60.
        for y in 20..60 {
            for x in 60..62 {
                set_gray(&mut rgb, w, x, y, 20);
            }
        }
        // Punctuation / dakuten-like 2x2 dot 4px away from the stroke edge.
        for y in 30..32 {
            for x in 55..57 {
                set_gray(&mut rgb, w, x, y, 20);
            }
        }
        despeckle_rgb_in_place(&mut rgb, w, h, 300.0);

        for y in 10..12 {
            for x in 10..12 {
                let base = (y * w + x) * 3;
                assert_eq!(
                    &rgb[base..base + 3],
                    &[255, 255, 255],
                    "isolated dust speck must be whitened"
                );
            }
        }
        for y in 30..32 {
            for x in 55..57 {
                let base = (y * w + x) * 3;
                assert!(
                    rgb[base] < 100,
                    "punctuation dot near stroke must be kept at ({x},{y})"
                );
            }
        }
        let stroke_base = (40 * w + 60) * 3;
        assert!(rgb[stroke_base] < 100, "text stroke must be kept");
    }
    #[test]
    fn repair_large_foreground_skips_ordinary_paper_and_handles_boundaries() {
        // Uniform paper: zero surface-fit iterations.
        let uniform = vec![220.0f32; 20 * 15];
        let (out, iterations) = repair_large_foreground_with_iterations(&uniform, 20, 15);
        assert_eq!(iterations, 0);
        assert_eq!(out, uniform);

        // Smooth vignette (min = 160, high = 235 -> 0.68 > 0.60): zero iterations.
        let mut vignette = vec![0.0f32; 20 * 15];
        for y in 0..15 {
            for x in 0..20 {
                vignette[y * 20 + x] = 160.0 + 75.0 * (x as f32 / 19.0);
            }
        }
        let (out, iterations) = repair_large_foreground_with_iterations(&vignette, 20, 15);
        assert_eq!(iterations, 0, "smooth paper must skip surface fit");
        assert_eq!(out, vignette);

        // Large dark foreground block (8x5 cells): repair runs and lifts it.
        let mut foreground = vec![220.0f32; 20 * 15];
        for y in 5..10 {
            for x in 6..14 {
                foreground[y * 20 + x] = 60.0;
            }
        }
        assert!(needs_surface_repair(&foreground, 20, 15));
        let (out, iterations) = repair_large_foreground_with_iterations(&foreground, 20, 15);
        assert!(
            iterations > 0,
            "large foreground must trigger surface repair"
        );
        assert!(
            out[7 * 20 + 10] > 150.0,
            "foreground cell must be repaired toward paper, got {}",
            out[7 * 20 + 10]
        );

        // Empty / 1x1 / NaN boundary inputs stay finite and panic-free.
        let (out, iterations) = repair_large_foreground_with_iterations(&[], 0, 0);
        assert!(out.is_empty() && iterations == 0);
        let (out, iterations) = repair_large_foreground_with_iterations(&[123.0], 1, 1);
        assert_eq!(out, vec![123.0]);
        assert_eq!(iterations, 0);
        let (out, iterations) =
            repair_large_foreground_with_iterations(&[f32::NAN, 200.0, 200.0, 200.0], 2, 2);
        assert_eq!(iterations, 0);
        assert!(out.iter().all(|v| v.is_finite()));
    }

    fn pixel_luma(rgb: &[u8], idx: usize) -> f64 {
        0.299 * f64::from(rgb[idx])
            + 0.587 * f64::from(rgb[idx + 1])
            + 0.114 * f64::from(rgb[idx + 2])
    }

    fn hue_deg(r: f64, g: f64, b: f64) -> f64 {
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        if delta <= 1e-9 {
            return 0.0;
        }
        let h = if (max - r).abs() < 1e-9 {
            60.0 * (((g - b) / delta) % 6.0)
        } else if (max - g).abs() < 1e-9 {
            60.0 * ((b - r) / delta + 2.0)
        } else {
            60.0 * ((r - g) / delta + 4.0)
        };
        (h + 360.0) % 360.0
    }

    fn hue_diff(a: f64, b: f64) -> f64 {
        let d = (a - b).abs() % 360.0;
        d.min(360.0 - d)
    }

    /// Background with 4px horizontal ink bars every 24 rows (thin enough for
    /// the illumination closing to treat them as foreground).
    fn synthetic_scan(w: usize, h: usize, bg: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) * 3;
                let px = if y % 24 < 4 { ink } else { bg };
                rgb[idx..idx + 3].copy_from_slice(&px);
            }
        }
        rgb
    }

    fn ink_region_lumas(rgb: &[u8], w: usize, h: usize) -> Vec<f64> {
        let mut out = Vec::new();
        for y in 0..h {
            if (1..3).contains(&(y % 24)) {
                for x in 0..w {
                    out.push(pixel_luma(rgb, (y * w + x) * 3));
                }
            }
        }
        out
    }

    fn background_region_lumas(rgb: &[u8], w: usize, h: usize) -> Vec<f64> {
        let mut out = Vec::new();
        for y in 0..h {
            if (12..20).contains(&(y % 24)) {
                for x in 0..w {
                    out.push(pixel_luma(rgb, (y * w + x) * 3));
                }
            }
        }
        out
    }

    fn percentile(mut values: Vec<f64>, p: f64) -> f64 {
        values.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let idx = ((p / 100.0) * values.len() as f64) as usize;
        values[idx.min(values.len() - 1)]
    }

    #[test]
    fn ink_black_point_is_low_percentile_and_capped() {
        let mut hist = [0u64; 256];
        hist[140] = 10;
        hist[255] = 990;
        assert_eq!(estimate_ink_black_point(&hist), 140);

        // No ink evidence at all: the cap keeps paper noise from becoming ink.
        let mut bright = [0u64; 256];
        bright[255] = 1000;
        assert_eq!(estimate_ink_black_point(&bright), INK_BLACK_POINT_CAP as u8);

        assert_eq!(estimate_ink_black_point(&[0u64; 256]), 0);
    }

    #[test]
    fn ink_tone_curve_is_identity_at_zero_strength_monotone_and_pins_endpoints() {
        for y in [0.0, 17.0, 80.0, 140.0, 255.0] {
            for black in [0.0, 20.0, 140.0, 255.0] {
                assert_eq!(ink_tone_curve(y, black, 0.0), y);
            }
        }
        for black in [0.0, 20.0, 64.0, 100.0, 140.0, 160.0, 200.0, 255.0] {
            for strength in [0.0, 0.25, 0.5, 1.0] {
                assert!(ink_tone_curve(0.0, black, strength).abs() < 1e-9);
                assert!((ink_tone_curve(255.0, black, strength) - 255.0).abs() < 1e-9);
                let mut prev = ink_tone_curve(0.0, black, strength);
                for y in 1..=255 {
                    let v = ink_tone_curve(f64::from(y), black, strength);
                    assert!(
                        v >= prev - 1e-9,
                        "curve must be monotone: black={black} strength={strength} y={y}"
                    );
                    prev = v;
                }
            }
        }
    }

    #[test]
    fn ink_tone_curve_leaves_already_dark_ink_untouched_and_scales_with_strength() {
        for y in 0..=255 {
            assert_eq!(ink_tone_curve(f64::from(y), 20.0, 1.0), f64::from(y));
        }
        let weak = ink_tone_curve(140.0, 140.0, 0.25);
        let strong = ink_tone_curve(140.0, 140.0, 1.0);
        assert!(strong < weak, "strong={strong} weak={weak}");
    }

    #[test]
    fn darken_ink_lowers_thin_ink_and_normalizes_paper() {
        let (w, h) = (240usize, 320usize);
        let mut rgb = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
        let outcome = darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
        assert!(outcome.applied);
        assert!(
            (130..=160).contains(&outcome.black_point),
            "black point {}",
            outcome.black_point
        );
        let ink = percentile(ink_region_lumas(&rgb, w, h), 5.0);
        assert!(ink <= 60.0, "ink 5th percentile {ink} must be <= 60");
        let bg = percentile(background_region_lumas(&rgb, w, h), 50.0);
        assert!(bg >= 250.0, "background {bg} must be >= 250");
    }

    #[test]
    fn darken_ink_preserves_hue_and_stays_gray_for_gray_input() {
        let (w, h) = (240usize, 320usize);
        let mut rgb = synthetic_scan(w, h, [245, 245, 245], [205, 30, 30]);
        let before_hue = {
            let idx = (97 * w + 10) * 3;
            hue_deg(
                f64::from(rgb[idx]),
                f64::from(rgb[idx + 1]),
                f64::from(rgb[idx + 2]),
            )
        };
        darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
        let idx = (97 * w + 10) * 3;
        let (r, g, b) = (
            f64::from(rgb[idx]),
            f64::from(rgb[idx + 1]),
            f64::from(rgb[idx + 2]),
        );
        assert!(
            hue_diff(hue_deg(r, g, b), before_hue) <= 5.0,
            "red hue drifted: before={before_hue} after={}",
            hue_deg(r, g, b)
        );
        assert!(r > g && r > b, "red must stay red: {r},{g},{b}");

        let mut gray = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
        darken_ink_rgb_in_place(&mut gray, w, h, 1.0);
        for px in gray.as_chunks::<3>().0 {
            assert_eq!(px[0], px[1], "gray input must stay gray");
            assert_eq!(px[1], px[2], "gray input must stay gray");
        }
    }

    #[test]
    fn darken_ink_is_noop_for_already_dark_pages_and_zero_strength() {
        let (w, h) = (240usize, 320usize);
        let original = synthetic_scan(w, h, [255, 255, 255], [20, 20, 20]);
        let mut rgb = original.clone();
        let outcome = darken_ink_rgb_in_place(&mut rgb, w, h, 1.0);
        assert!(!outcome.applied, "dark ink must not be corrected");
        assert_eq!(rgb, original);

        let mut thin = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
        let before = thin.clone();
        let outcome = darken_ink_rgb_in_place(&mut thin, w, h, 0.0);
        assert!(!outcome.applied);
        assert_eq!(thin, before, "strength 0 must be identity");
    }

    #[test]
    fn protected_black_point_skips_sparse_and_tracks_non_paper_pixels() {
        let mut hist = [0u64; 256];
        hist[83] = 20;
        hist[140] = 80;
        assert_eq!(
            estimate_protected_ink_black_point(&hist, 10_000, 100),
            Some(83)
        );
        assert_eq!(estimate_protected_ink_black_point(&hist, 10_000, 10), None);
        assert_eq!(estimate_protected_ink_black_point(&hist, 0, 0), None);
    }

    #[test]
    fn whiten_with_protection_preserves_high_luma_yellow_and_endpoints() {
        let (w, h) = (100usize, 100usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let px = if x < 50 {
                    [245, 220, 40]
                } else {
                    [244, 240, 234]
                };
                rgb[i..i + 3].copy_from_slice(&px);
            }
        }
        let empty = FigureProtectionMap::empty();
        whiten_rgb_in_place_with_protection(&mut rgb, w, h, 1.0, &empty);
        let y_idx = (50 * w + 25) * 3;
        let yellow = [rgb[y_idx], rgb[y_idx + 1], rgb[y_idx + 2]];
        let yellow_chr =
            yellow[0].max(yellow[1]).max(yellow[2]) - yellow[0].min(yellow[1]).min(yellow[2]);
        assert!(yellow_chr >= 180, "yellow lost chroma: {yellow:?}");
        let p_idx = (50 * w + 75) * 3;
        assert_eq!(
            [rgb[p_idx], rgb[p_idx + 1], rgb[p_idx + 2]],
            [255, 255, 255]
        );

        // Full protection map (p = 1.0) is exact identity under W1 whiten and darken_ink.
        let orig = synthetic_scan(w, h, [228, 228, 228], [140, 140, 140]);
        let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
        let mut w_buf = orig.clone();
        whiten_rgb_in_place_with_protection(&mut w_buf, w, h, 1.0, &full);
        assert_eq!(w_buf, orig);
        let mut d_buf = orig.clone();
        let outcome = darken_ink_rgb_in_place_with_protection(&mut d_buf, w, h, 1.0, &full);
        assert!(!outcome.applied);
        assert_eq!(d_buf, orig);
    }

    #[test]
    fn ink_tone_curve_broad_gamma_soft_tail_and_knee_comparison() {
        // Pinned constants.
        assert_eq!(INK_PAPER_FLOOR, 236.0);
        assert_eq!(INK_SOFT_TAIL_START, 210.0);
        assert_eq!(INK_GAMMA_MAX, 5.0);

        // Endpoints and identity conditions.
        assert_eq!(ink_tone_curve(0.0, 120.0, 0.8), 0.0);
        assert_eq!(ink_tone_curve(255.0, 120.0, 0.8), 255.0);
        for y in 0..=255 {
            let yf = f64::from(y);
            assert_eq!(ink_tone_curve(yf, 120.0, 0.0), yf);
            for bp in [0.0, 20.0, 32.0] {
                assert_eq!(ink_tone_curve(yf, bp, 1.0), yf);
            }
        }

        // Monotone non-decreasing over the whole range.
        let mut prev = ink_tone_curve(0.0, 120.0, 0.8);
        for y in 1..=255 {
            let v = ink_tone_curve(f64::from(y), 120.0, 0.8);
            assert!(v >= prev - 1e-9, "curve dropped at y={y}: {v} < {prev}");
            prev = v;
        }

        // Old knee model for comparison.
        let old_knee = |y: f64| -> f64 {
            let amount = (0.8 * ink_correction_trust(120.0)).clamp(0.0, 1.0);
            let target = 120.0 * (1.0 - amount);
            let knee = (120.0_f64 + 48.0).min(255.0);
            if y >= knee {
                y
            } else if y <= 120.0 {
                (y * target / 120.0).clamp(0.0, 255.0)
            } else {
                let t = (y - 120.0) / (knee - 120.0);
                (target + t * (knee - target)).clamp(0.0, 255.0)
            }
        };
        let mut new_sum = 0.0;
        let mut old_sum = 0.0;
        for y in 155..=230 {
            let yf = f64::from(y);
            new_sum += ink_tone_curve(yf, 120.0, 0.8);
            old_sum += old_knee(yf);
        }
        assert!(
            new_sum < old_sum - 20.0 * 76.0,
            "broad gamma must clearly darken the 155..230 band versus the old knee: new={new_sum} old={old_sum}"
        );

        // Soft attenuation tail [210..236]: effect fades to zero at the floor.
        assert_eq!(ink_tone_curve(INK_PAPER_FLOOR, 120.0, 0.8), INK_PAPER_FLOOR);
        for y in [236.0, 240.0, 255.0] {
            assert_eq!(ink_tone_curve(y, 120.0, 0.8), y);
        }
        let d210 = 210.0 - ink_tone_curve(210.0, 120.0, 0.8);
        let d220 = 220.0 - ink_tone_curve(220.0, 120.0, 0.8);
        let d230 = 230.0 - ink_tone_curve(230.0, 120.0, 0.8);
        assert!(
            d210 > d220 && d220 > d230 && d230 > 0.0,
            "soft tail must decay monotonically: d210={d210} d220={d220} d230={d230}"
        );
    }

    #[test]
    fn box_mean_separable_f32_matches_naive_reference_and_handles_boundaries() {
        fn naive_box_mean(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
            let mut out = vec![0.0f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let y0 = y.saturating_sub(radius);
                    let y1 = (y + radius).min(h - 1);
                    let x0 = x.saturating_sub(radius);
                    let x1 = (x + radius).min(w - 1);
                    let mut sum = 0.0f64;
                    let mut count = 0usize;
                    for yy in y0..=y1 {
                        for xx in x0..=x1 {
                            sum += f64::from(src[yy * w + xx]);
                            count += 1;
                        }
                    }
                    out[y * w + x] = (sum / count as f64) as f32;
                }
            }
            out
        }

        let (w, h) = (13usize, 9usize);
        let mut src = vec![0.0f32; w * h];
        let mut x = 0x1234_5678_9abc_def0u64;
        for v in &mut src {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            *v = ((x >> 33) % 1000) as f32 / 3.0;
        }
        let actual = box_mean_separable_f32(&src, w, h, 1);
        let expected = naive_box_mean(&src, w, h, 1);
        assert_eq!(actual.len(), expected.len());
        for (i, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
            assert!(
                (a - e).abs() < 1e-4,
                "box mean mismatch at {i}: actual={a} expected={e}"
            );
        }

        for (bw, bh) in [(1usize, 1usize), (1, 9), (9, 1)] {
            let small: Vec<f32> = (0..bw * bh).map(|i| i as f32 * 1.5).collect();
            let a = box_mean_separable_f32(&small, bw, bh, 1);
            let e = naive_box_mean(&small, bw, bh, 1);
            assert_eq!(a.len(), e.len());
            for i in 0..a.len() {
                assert!((a[i] - e[i]).abs() < 1e-4, "boundary mismatch at {i}");
            }
        }
        assert!(box_mean_separable_f32(&[], 0, 0, 1).is_empty());
    }

    #[test]
    fn chroma_ink_weight_preserves_neutral_ink_and_suppresses_saturated_marks() {
        assert_eq!(chroma_ink_weight(200.0, 200.0, 200.0), 1.0);
        assert_eq!(chroma_ink_weight(200.0, 185.0, 180.0), 1.0);
        let mid = chroma_ink_weight(200.0, 170.0, 170.0);
        assert!((mid - 26.0 / 36.0).abs() < 1e-9);
        assert!((chroma_ink_weight(240.0, 150.0, 60.0) - 0.15).abs() < 1e-9);
        assert!((chroma_ink_weight(70.0, 140.0, 225.0) - 0.15).abs() < 1e-9);
    }

    #[test]
    fn integrated_whiten_darken_is_gray_exact_and_falls_back_for_dark_pages() {
        let (w, h) = (240usize, 320usize);
        let mut gray = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
        let outcome = whiten_and_darken_ink_rgb_in_place(&mut gray, w, h, 0.5, 0.8);
        assert!(outcome.applied);
        for px in gray.as_chunks::<3>().0 {
            assert_eq!(px[0], px[1], "gray input must stay exact gray");
            assert_eq!(px[1], px[2], "gray input must stay exact gray");
        }

        let original = synthetic_scan(w, h, [255, 255, 255], [20, 20, 20]);
        let mut expected = original.clone();
        whiten_rgb_in_place(&mut expected, w, h, 0.5);
        let mut actual = original;
        let outcome = whiten_and_darken_ink_rgb_in_place(&mut actual, w, h, 0.5, 0.8);
        assert!(!outcome.applied);
        assert!(outcome.black_point <= 32);
        assert_eq!(
            actual, expected,
            "dark pages must fall back to legacy whitening when --whiten is on"
        );
    }

    #[test]
    fn integrated_whiten_darken_skips_fully_protected_photo() {
        let (w, h) = (100usize, 80usize);
        let original = synthetic_scan(w, h, [228, 228, 228], [140, 140, 140]);
        let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
        let mut rgb = original.clone();
        let outcome =
            whiten_and_darken_ink_rgb_in_place_with_protection(&mut rgb, w, h, 0.5, 1.0, &full);
        assert!(!outcome.applied);
        assert_eq!(rgb, original, "fully protected photo must be untouched");
    }

    #[test]
    fn integrated_whiten_darken_chroma_gate_keeps_color_and_darkens_gray() {
        let (w, h) = (160usize, 120usize);
        let mut rgb = synthetic_scan(w, h, [245, 245, 245], [140, 140, 140]);
        for y in 8..22 {
            for x in 40..54 {
                let idx = (y * w + x) * 3;
                rgb[idx..idx + 3].copy_from_slice(&[240, 150, 60]);
            }
        }
        let orig_luma = 0.299 * 240.0 + 0.587 * 150.0 + 0.114 * 60.0;
        let outcome = whiten_and_darken_ink_rgb_in_place(&mut rgb, w, h, 0.5, 0.8);
        assert!(outcome.applied);

        let gray_idx = (w + 10) * 3;
        let gray_luma = pixel_luma(&rgb, gray_idx);
        assert!(gray_luma <= 100.0, "gray ink must darken, got {gray_luma}");

        let mut sum = [0.0f64; 3];
        let mut n = 0.0f64;
        for y in 10..20 {
            for x in 42..52 {
                let idx = (y * w + x) * 3;
                for c in 0..3 {
                    sum[c] += f64::from(rgb[idx + c]);
                }
                n += 1.0;
            }
        }
        let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
        let after_luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let before_hue = hue_deg(240.0, 150.0, 60.0);
        let after_hue = hue_deg(r, g, b);
        assert!(
            hue_diff(before_hue, after_hue) <= 5.0,
            "mark hue drifted: before={before_hue} after={after_hue} ({r},{g},{b})"
        );
        assert!(
            after_luma >= 0.70 * orig_luma,
            "mark darkened too far: before={orig_luma} after={after_luma}"
        );
        let after_chroma = r.max(g).max(b) - r.min(g).min(b);
        assert!(
            after_chroma >= 0.65 * 180.0,
            "mark lost chroma: {after_chroma} ({r},{g},{b})"
        );
    }

    fn gaussian_kernel(sigma: f64) -> Vec<f64> {
        let radius = (sigma * 3.0).ceil().max(1.0) as i32;
        let mut k: Vec<f64> = (-radius..=radius)
            .map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp())
            .collect();
        let total: f64 = k.iter().sum();
        for v in &mut k {
            *v /= total;
        }
        k
    }

    fn blurred_horizontal_line_rgb(
        w: usize,
        h: usize,
        paper: f64,
        ink: f64,
        line_px: usize,
        sigma: f64,
    ) -> Vec<u8> {
        let kernel = gaussian_kernel(sigma);
        let radius = ((kernel.len() - 1) / 2) as i32;
        let cy = (h / 2) as i32;
        let start = cy - (line_px as i32 / 2);
        let end = start + line_px as i32;
        let mut line_alpha = vec![0.0f64; h];
        for (y, a) in line_alpha.iter_mut().enumerate() {
            let yi = y as i32;
            if yi >= start && yi < end {
                *a = 1.0;
            }
        }
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            let mut alpha = 0.0;
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy = y as i32 + ki as i32 - radius;
                if sy >= 0 && sy < h as i32 {
                    alpha += kv * line_alpha[sy as usize];
                }
            }
            let v = (paper - (paper - ink) * alpha).round().clamp(0.0, 255.0) as u8;
            for x in 0..w {
                let idx = (y * w + x) * 3;
                rgb[idx] = v;
                rgb[idx + 1] = v;
                rgb[idx + 2] = v;
            }
        }
        rgb
    }

    #[test]
    fn enhance_text_guards_noop_and_protection_identity() {
        let mut empty = Vec::new();
        enhance_text_rgb_in_place(&mut empty, 6, 0, 0.5, None);
        assert!(empty.is_empty());
        let mut short = vec![10u8; 5];
        enhance_text_rgb_in_place(&mut short, 4, 4, 0.5, None);
        assert_eq!(short, vec![10u8; 5]);

        let (w, h) = (24usize, 16usize);
        let base = blurred_horizontal_line_rgb(w, h, 245.0, 140.0, 2, 1.2);
        let mut zero = base.clone();
        enhance_text_rgb_in_place(&mut zero, w, h, 0.0, None);
        assert_eq!(zero, base, "strength 0.0 must be exact identity");
        let mut nan = base.clone();
        enhance_text_rgb_in_place(&mut nan, w, h, f64::NAN, None);
        assert_eq!(nan, base, "non-finite strength must be a safe no-op");

        let full = FigureProtectionMap::from_grid(1, 1, vec![1.0]);
        let mut protected = base.clone();
        enhance_text_rgb_in_place(&mut protected, w, h, 1.0, Some(&full));
        assert_eq!(protected, base, "p=1 protection must be exact identity");

        let mut black = vec![0u8; w * h * 3];
        enhance_text_rgb_in_place(&mut black, w, h, 1.0, None);
        assert!(black.iter().all(|&v| v == 0), "luma < 1e-6 guard");
    }

    #[test]
    fn enhance_text_profile_is_monotonic_and_never_haloes_above_paper() {
        let (w, h) = (96usize, 40usize);
        let base = blurred_horizontal_line_rgb(w, h, 245.0, 140.0, 2, 1.2);
        let mut cores = Vec::new();
        let mut grads = Vec::new();
        let mut widths = Vec::new();
        let input_paper_max = base.iter().copied().max().unwrap();
        for strength in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let mut out = base.clone();
            enhance_text_rgb_in_place(&mut out, w, h, strength, None);
            let mut prof = Vec::with_capacity(h);
            for y in 0..h {
                let mut sum = 0.0;
                for x in 12..w - 12 {
                    sum += pixel_luma(&out, (y * w + x) * 3);
                }
                prof.push(sum / (w - 24) as f64);
            }
            let cy = h / 2;
            let core = prof[cy - 2..=cy + 2]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let grad = prof
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .fold(0.0, f64::max);
            let ci = prof
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .map(|(i, _)| i)
                .unwrap();
            let paper = prof[..6].iter().sum::<f64>() / 6.0;
            let contrast = paper - core;
            let width = if contrast > 1.0 && ci > 4 {
                let mut i90 = None;
                let mut i10 = None;
                for d in 0..=ci {
                    let dark = (paper - prof[ci - d]) / contrast;
                    if i90.is_none() && dark <= 0.9 {
                        i90 = Some(d);
                    }
                    if i10.is_none() && dark <= 0.1 {
                        i10 = Some(d);
                        break;
                    }
                }
                match (i90, i10) {
                    (Some(a), Some(b)) => (b - a) as f64,
                    _ => 0.0,
                }
            } else {
                0.0
            };
            cores.push(core);
            grads.push(grad);
            widths.push(width);
            // No new white halo above the paper background (245 in this fixture).
            assert!(
                out.iter().copied().max().unwrap() <= input_paper_max,
                "enhance must not exceed paper background at strength {strength}"
            );
        }
        for pair in cores.windows(2) {
            assert!(
                pair[1] <= pair[0] + 1e-9,
                "core luma must be monotone non-increasing: {cores:?}"
            );
        }
        for pair in grads.windows(2) {
            assert!(
                pair[1] >= pair[0] - 1e-9,
                "edge gradient must be monotone non-decreasing: {grads:?}"
            );
        }
        assert!(cores[2] < cores[0] - 2.0, "2px line must darken: {cores:?}");
        assert!(
            grads[2] > grads[0] * 1.05,
            "gradient must improve: {grads:?}"
        );
        assert!(
            widths[4] <= widths[0] + 1e-9,
            "width must not grow: {widths:?}"
        );
    }

    #[test]
    fn enhance_text_1px_faint_line_darkens_without_non_monotonic_floor() {
        for (ink, sigma) in [(100.0, 1.8), (190.0, 1.5)] {
            let (w, h) = (96usize, 40usize);
            let base = blurred_horizontal_line_rgb(w, h, 245.0, ink, 1, sigma);
            let cy = h / 2;
            let luma_of = |rgb: &[u8]| -> Vec<f64> {
                (0..h)
                    .map(|y| {
                        let mut sum = 0.0;
                        for x in 12..w - 12 {
                            sum += pixel_luma(rgb, (y * w + x) * 3);
                        }
                        sum / (w - 24) as f64
                    })
                    .collect()
            };
            let base_prof = luma_of(&base);
            let base_core = base_prof[cy - 2..=cy + 2]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let mut prev = base_core;
            for strength in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let mut out = base.clone();
                enhance_text_rgb_in_place(&mut out, w, h, strength, None);
                let prof = luma_of(&out);
                let core = prof[cy - 2..=cy + 2]
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    core <= prev + 1e-9,
                    "strength {strength} must not brighten a 1px line core (ink={ink}, sigma={sigma}): prev={prev} core={core}"
                );
                prev = core;
            }
            let mut half = base.clone();
            enhance_text_rgb_in_place(&mut half, w, h, 0.5, None);
            let half_prof = luma_of(&half);
            let half_core = half_prof[cy - 2..=cy + 2]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            if ink <= 150.0 {
                assert!(
                    half_core < base_core - 0.5,
                    "1px line must darken at strength 0.5 (ink={ink}, sigma={sigma}): base={base_core} after={half_core}"
                );
            } else {
                assert!(
                    half_core <= base_core + 1e-9,
                    "faint 1px line must not brighten at strength 0.5 (ink={ink}): base={base_core} after={half_core}"
                );
            }
        }
    }

    #[test]
    fn enhance_text_gray_exact_noise_bounded_and_color_hue_preserved() {
        let (w, h) = (64usize, 48usize);
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut paper_pixels = Vec::new();
        let mut noisy = vec![0u8; w * h * 3];
        for i in 0..w * h {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let noise = ((seed >> 33) % 21) as f64 - 10.0; // [-10, +10], sigma ~6
            let noise = noise * 0.2; // ~1.2 std
            let v = (245.0 + noise).round().clamp(0.0, 255.0) as u8;
            paper_pixels.push(f64::from(v));
            noisy[i * 3..i * 3 + 3].copy_from_slice(&[v, v, v]);
        }
        let mean_in = paper_pixels.iter().sum::<f64>() / paper_pixels.len() as f64;
        let var_in = paper_pixels
            .iter()
            .map(|v| (v - mean_in).powi(2))
            .sum::<f64>()
            / paper_pixels.len() as f64;
        let mut out = noisy.clone();
        enhance_text_rgb_in_place(&mut out, w, h, 1.0, None);
        for px in out.as_chunks::<3>().0 {
            assert_eq!(px[0], px[1], "gray input must stay exact gray");
            assert_eq!(px[1], px[2], "gray input must stay exact gray");
        }
        let mean_out = out.iter().map(|&v| f64::from(v)).sum::<f64>() / out.len() as f64;
        let var_out = out
            .iter()
            .map(|&v| (f64::from(v) - mean_out).powi(2))
            .sum::<f64>()
            / out.len() as f64;
        assert!(
            (mean_out - mean_in).abs() <= 2.0,
            "paper mean drifted: in={mean_in} out={mean_out}"
        );
        assert!(
            var_out.sqrt() <= var_in.sqrt() * 1.05,
            "paper noise std grew >5%: in={} out={}",
            var_in.sqrt(),
            var_out.sqrt()
        );

        // Colored patch: preserved hue and bounded change.
        let mut color = vec![245u8; w * h * 3];
        for y in 16..32 {
            for x in 20..44 {
                let idx = (y * w + x) * 3;
                color[idx..idx + 3].copy_from_slice(&[240, 150, 60]);
            }
        }
        let mut color_out = color.clone();
        enhance_text_rgb_in_place(&mut color_out, w, h, 0.5, None);
        let mut sum = [0.0f64; 3];
        let mut n = 0.0f64;
        for y in 18..30 {
            for x in 22..42 {
                let idx = (y * w + x) * 3;
                for c in 0..3 {
                    sum[c] += f64::from(color_out[idx + c]);
                }
                n += 1.0;
            }
        }
        let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
        assert!(
            hue_diff(hue_deg(240.0, 150.0, 60.0), hue_deg(r, g, b)) <= 5.0,
            "colored mark hue drifted: ({r},{g},{b})"
        );
    }

    #[test]
    fn super_res_input_dpi_budget_halves_output_and_caps_long_side() {
        // Default 300 DPI output on A4 portrait (842 pt): targets 150 DPI input (~1754 px).
        let a4_dpi = effective_super_res_input_dpi(300.0, None, 842.0);
        assert!((a4_dpi - 150.0).abs() < 1e-9, "got {a4_dpi}");

        // Low native DPI clamps upward scaling to native * 1.15 (floored at 36 DPI).
        let native_100 = effective_super_res_input_dpi(300.0, Some(100.0), 842.0);
        assert!((native_100 - 115.0).abs() < 1e-9, "got {native_100}");
        let native_20 = effective_super_res_input_dpi(300.0, Some(20.0), 842.0);
        assert!((native_20 - 36.0).abs() < 1e-9, "got {native_20}");

        // Huge page caps input long side at 2100 px (so 2x output stays <= 4200 px).
        let huge = effective_super_res_input_dpi(600.0, None, 2000.0);
        let expected_cap = MAX_SUPER_RES_INPUT_LONG_SIDE_PX / 2000.0 * 72.0;
        assert!((huge - expected_cap).abs() < 1e-9, "got {huge}");
        let scale = render_scale_with_max_long_side(huge, 2000.0, MAX_SUPER_RES_INPUT_LONG_SIDE_PX);
        assert!((f64::from(scale) * 2000.0) <= MAX_SUPER_RES_INPUT_LONG_SIDE_PX + 1e-3);
    }
}
