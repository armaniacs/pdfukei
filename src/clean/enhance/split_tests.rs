use crate::PdfukeiError;
use crate::clean::encode::EncodedPageImage;
use crate::clean::protect::{FigureProtectionEstimator, SignalFigureProtectionEstimator};
use crate::clean::{CleanMode, CleanOptions, ColorClass};

use super::InkContrastOutcome;
use super::apply::{
    apply_enhance_and_despeckle_filters, apply_whiten_and_ink_filters, build_protection_map,
    encode_page_image,
};
use super::filters::{
    classify_color, darken_ink_rgb_impl, estimate_darken_ink_black_point, guard_ink_rgb_chroma,
    normalize_illumination_luma, tone_map_ink_luma, usm_pre_ink_luma,
};

type PipelineResult = (
    EncodedPageImage,
    CleanMode,
    ColorClass,
    Option<InkContrastOutcome>,
    Option<f64>,
);

/// Mirror the stage order of `encode_layer2_page` using the public-to-module helpers.
fn run_pipeline(
    rgb: &mut [u8],
    width: usize,
    height: usize,
    clean: &CleanOptions,
    target_dpi: f64,
) -> crate::Result<PipelineResult> {
    let effective_dpi = if clean.super_res {
        target_dpi * 2.0
    } else {
        target_dpi
    };
    let effective_whiten = clean.whiten && !clean.super_res;
    let enhancement_active = clean.enhance_text && clean.enhance_strength > 0.0;
    let protection = build_protection_map(
        rgb,
        width,
        height,
        clean,
        effective_dpi,
        effective_whiten,
        enhancement_active,
    );
    let protect = protection.as_ref();
    let ink_outcome = apply_whiten_and_ink_filters(
        rgb,
        width,
        height,
        clean,
        effective_whiten,
        enhancement_active,
        protect,
    );
    apply_enhance_and_despeckle_filters(
        rgb,
        width,
        height,
        clean,
        effective_dpi,
        protect,
        ink_outcome,
    );
    let color_class = classify_color(rgb);
    let (encoded, mode) = encode_page_image(
        rgb,
        width as u32,
        height as u32,
        color_class,
        clean.mode,
        effective_dpi,
    )?;
    let ratio = protection
        .as_ref()
        .map(|m| (m.protected_ratio() * 10_000.0).round() / 10_000.0);
    Ok((encoded, mode, color_class, ink_outcome, ratio))
}

fn paper_scan(width: usize, height: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 3;
            let v = if (width / 3..width * 2 / 3).contains(&x)
                && (height / 3..height * 2 / 3).contains(&y)
            {
                70
            } else {
                235
            };
            rgb[idx] = v;
            rgb[idx + 1] = v;
            rgb[idx + 2] = v;
        }
    }
    rgb
}

#[test]
fn build_protection_map_requires_flag_and_active_filter() {
    let rgb = paper_scan(16, 16);
    let clean = CleanOptions {
        protect_figures: false,
        whiten: true,
        darken_ink: true,
        enhance_text: true,
        ..Default::default()
    };
    assert!(build_protection_map(&rgb, 16, 16, &clean, 300.0, true, true).is_none());

    let mut clean = CleanOptions::default();
    assert!(build_protection_map(&rgb, 16, 16, &clean, 300.0, false, false).is_none());
    assert!(build_protection_map(&rgb, 16, 16, &clean, 300.0, true, false).is_some());
    assert!(build_protection_map(&rgb, 16, 16, &clean, 300.0, false, true).is_some());
    clean.darken_ink = true;
    assert!(build_protection_map(&rgb, 16, 16, &clean, 300.0, false, false).is_some());
}

#[test]
fn apply_whiten_and_ink_filters_covers_disabled_whiten_darken_and_protection() {
    let clean_off = CleanOptions::default();
    let mut rgb = paper_scan(16, 16);
    let before = rgb.clone();
    let outcome = apply_whiten_and_ink_filters(&mut rgb, 16, 16, &clean_off, false, false, None);
    assert!(outcome.is_none());
    assert_eq!(rgb, before);

    // Whiten only: no ink outcome, paper pixels brighten.
    let clean_whiten = CleanOptions {
        whiten: true,
        whiten_strength: 1.0,
        ..Default::default()
    };
    let mut rgb = paper_scan(16, 16);
    let outcome = apply_whiten_and_ink_filters(&mut rgb, 16, 16, &clean_whiten, true, false, None);
    assert!(outcome.is_none());
    assert!(rgb.iter().any(|&v| v > 235));

    // Darken only, whiten + darken, and enhance-active suppression branches.
    let clean_ink = CleanOptions {
        darken_ink: true,
        ink_strength: 1.0,
        ..Default::default()
    };
    for (clean, whiten, enhance) in [
        (&clean_ink, false, false),
        (
            &CleanOptions {
                whiten: true,
                whiten_strength: 1.0,
                darken_ink: true,
                ink_strength: 1.0,
                ..Default::default()
            },
            true,
            false,
        ),
        (&clean_ink, false, true),
    ] {
        let mut rgb = paper_scan(16, 16);
        let outcome = apply_whiten_and_ink_filters(&mut rgb, 16, 16, clean, whiten, enhance, None);
        assert!(outcome.is_some());
    }

    // With a protection map present both whiten and darken paths take the map branch.
    let source = paper_scan(32, 32);
    let map = SignalFigureProtectionEstimator.estimate(&source, 32, 32, 300.0);
    let mut rgb = source.clone();
    apply_whiten_and_ink_filters(&mut rgb, 32, 32, &clean_whiten, true, false, Some(&map));
    let mut rgb = source;
    apply_whiten_and_ink_filters(&mut rgb, 32, 32, &clean_ink, false, false, Some(&map));
}

#[test]
fn apply_enhance_and_despeckle_filters_noop_and_isolated_dot_removal() {
    let mut rgb = vec![245u8; 40 * 40 * 3];
    let before = rgb.clone();
    let clean_off = CleanOptions::default();
    apply_enhance_and_despeckle_filters(&mut rgb, 40, 40, &clean_off, 300.0, None, None);
    assert_eq!(rgb, before);

    // A single isolated dark dot is removed by despeckle.
    let center = (20 * 40 + 20) * 3;
    rgb[center] = 0;
    rgb[center + 1] = 0;
    rgb[center + 2] = 0;
    let clean_despeckle = CleanOptions {
        despeckle: true,
        ..Default::default()
    };
    apply_enhance_and_despeckle_filters(&mut rgb, 40, 40, &clean_despeckle, 300.0, None, None);
    assert_eq!(&rgb[center..center + 3], &[255, 255, 255]);
}

#[test]
fn darken_ink_stage_helpers_cover_boundaries() {
    let y = normalize_illumination_luma(&[255, 255, 255], 1, 1);
    assert_eq!(y.len(), 1);
    assert_eq!(y[0], 255.0);

    assert_eq!(usm_pre_ink_luma(10.0, 1.0, 0.0, 1.0), 10.0);
    assert_eq!(usm_pre_ink_luma(1.0, 1.0, 10.0, 1.0), 0.0);

    // Below/at the paper floor: ink tone curve path; above: optional whitening tail.
    assert_eq!(
        tone_map_ink_luma(200.0, 236.0, 100, 1.0, 1.0, false, 250.0),
        236.0
    );
    assert_eq!(
        tone_map_ink_luma(200.0, 240.0, 100, 1.0, 1.0, false, 250.0),
        240.0
    );
    let whitened = tone_map_ink_luma(200.0, 240.0, 100, 1.0, 1.0, true, 252.0);
    let expected = 236.0 + 0.15625 * (255.0 - 236.0);
    assert!((whitened - expected).abs() < 1e-12);

    assert_eq!(
        guard_ink_rgb_chroma(10.0, 10.0, 10.0, 10.0, 0.0, 120.0),
        (120.0, 120.0, 120.0)
    );
    assert_eq!(
        guard_ink_rgb_chroma(0.0, 0.0, 0.0, 0.0, 0.0, 120.0),
        (120.0, 120.0, 120.0)
    );
    let (r, g, b) = guard_ink_rgb_chroma(200.0, 100.0, 50.0, 123.0, 150.0, 61.5);
    assert!((r - 100.0).abs() < 1e-9);
    assert!((g - 50.0).abs() < 1e-9);
    assert!((b - 25.0).abs() < 1e-9);

    // Unprotected all-paper hits the capped percentile; protected has no non-paper ink.
    let mut y_paper = vec![255.0f32; 100];
    y_paper[0] = 20.0;
    y_paper[1] = 20.0;
    assert_eq!(
        estimate_darken_ink_black_point(&y_paper, 10, 10, false, None),
        Some(20)
    );
    assert_eq!(
        estimate_darken_ink_black_point(&y_paper, 10, 10, true, None),
        Some(20)
    );

    let all_paper = vec![255.0f32; 100];
    assert_eq!(
        estimate_darken_ink_black_point(&all_paper, 10, 10, false, None),
        Some(160)
    );
    assert_eq!(
        estimate_darken_ink_black_point(&all_paper, 10, 10, true, None),
        None
    );

    // Degenerate buffers return the no-op outcome without touching pixels.
    let mut empty: Vec<u8> = Vec::new();
    let outcome = darken_ink_rgb_impl(&mut empty, 0, 0, true, 1.0, 1.0, None, false);
    assert_eq!(outcome.black_point, 0);
    assert!(!outcome.applied);
    assert!(empty.is_empty());

    let mut short = vec![128u8; 4];
    let outcome = darken_ink_rgb_impl(&mut short, 2, 2, false, 0.0, 1.0, None, false);
    assert_eq!(outcome.black_point, 0);
    assert!(!outcome.applied);
    assert_eq!(short, vec![128, 128, 128, 128]);
}

#[test]
fn encode_page_image_covers_modes_color_classes_and_failures() {
    let gray = vec![200u8; 4 * 4 * 3];
    let (encoded, mode) =
        encode_page_image(&gray, 4, 4, ColorClass::Gray, CleanMode::Auto, 300.0).unwrap();
    assert_eq!(mode, CleanMode::Gray);
    assert_eq!(encoded.color_space, "DeviceGray");

    let (encoded, mode) =
        encode_page_image(&gray, 4, 4, ColorClass::Color, CleanMode::Auto, 300.0).unwrap();
    assert_eq!(mode, CleanMode::Auto);
    assert_eq!(encoded.color_space, "DeviceRGB");

    let (encoded, mode) =
        encode_page_image(&gray, 4, 4, ColorClass::Color, CleanMode::Gray, 300.0).unwrap();
    assert_eq!(mode, CleanMode::Gray);
    assert_eq!(encoded.color_space, "DeviceGray");

    let (encoded, mode) =
        encode_page_image(&gray, 4, 4, ColorClass::Gray, CleanMode::Mono, 300.0).unwrap();
    assert_eq!(mode, CleanMode::Mono);
    assert_eq!(encoded.color_space, "DeviceGray");

    // Buffer length mismatch propagates as a CleanEncode error.
    let err =
        encode_page_image(&[0u8; 3], 2, 2, ColorClass::Gray, CleanMode::Gray, 300.0).unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanEncode(_)), "{err:?}");

    // Zero-sized Mono cannot encode; the error propagates unchanged.
    let err = encode_page_image(&[], 0, 0, ColorClass::Gray, CleanMode::Mono, 300.0).unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanEncode(_)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "Failed to encode cleaned page image: CCITT G4 image dimensions must be positive"
    );
}

#[test]
fn pipeline_combinations_cover_filters_protection_and_dimension_failures() {
    let filters = [
        CleanOptions::default(),
        CleanOptions {
            whiten: true,
            ..Default::default()
        },
        CleanOptions {
            darken_ink: true,
            ..Default::default()
        },
        CleanOptions {
            enhance_text: true,
            ..Default::default()
        },
        CleanOptions {
            despeckle: true,
            ..Default::default()
        },
        CleanOptions {
            protect_figures: false,
            whiten: true,
            darken_ink: true,
            enhance_text: true,
            despeckle: true,
            ..Default::default()
        },
        CleanOptions {
            whiten: true,
            darken_ink: true,
            enhance_text: true,
            protect_figures: true,
            ..Default::default()
        },
        CleanOptions {
            super_res: true,
            ..Default::default()
        },
    ];
    for clean in filters {
        let mut rgb = paper_scan(16, 16);
        let (encoded, _mode, color_class, ink_outcome, ratio) =
            run_pipeline(&mut rgb, 16, 16, &clean, 300.0)
                .unwrap_or_else(|e| panic!("filters failed: {clean:?}: {e}"));
        assert_eq!(encoded.width_px, 16);
        assert_eq!(encoded.height_px, 16);
        assert_eq!(color_class, ColorClass::Gray);
        if clean.darken_ink {
            assert!(ink_outcome.is_some());
        } else {
            assert!(ink_outcome.is_none());
        }
        if clean.protect_figures && (clean.whiten || clean.darken_ink || clean.enhance_text) {
            assert!(ratio.is_some());
        } else {
            assert_eq!(ratio, None);
        }
    }

    // Buffer/dimension mismatch propagates from the encoder.
    let clean = CleanOptions::default();
    let mut short = vec![0u8; 3];
    let err = run_pipeline(&mut short, 2, 2, &clean, 300.0).unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanEncode(_)), "{err:?}");
}

#[test]
fn push_plan_layer2_dtos_matches_legacy_no_raster_dto_order_and_warnings() {
    use super::{push_pass_through_layer2_dto, push_plan_layer2_dtos, push_skipped_layer2_dto};
    use crate::clean::CleanSkipReason;
    use crate::clean::dewarp::{DewarpStatus, ResolvedPageDewarp};
    use crate::geometry::{PdfRect, Rotation};
    use crate::splitter::OutputPageLayout;
    use std::collections::BTreeMap;

    let layout = |page: usize| OutputPageLayout {
        output_page_number: page,
        source_input_page: page,
        crop_box: PdfRect::new(0.0, 0.0, 72.0, 72.0),
        rotation: Rotation::Deg0,
    };
    let layouts = vec![layout(1), layout(2), layout(3)];
    let indices = vec![0usize, 1, 2];
    let skip_reasons = vec![
        Some(CleanSkipReason::Annotations),
        None,
        Some(CleanSkipReason::UserUnit),
    ];
    let mut resolved = BTreeMap::new();
    resolved.insert(2usize, ResolvedPageDewarp::skipped());

    let mut dto_pages = Vec::new();
    let mut warnings = Vec::new();
    push_plan_layer2_dtos(
        &mut dto_pages,
        &mut warnings,
        &layouts,
        &resolved,
        &indices,
        &skip_reasons,
    );

    // Equivalent to the previous inline no-raster loop (DTO order and warnings).
    let mut expected_pages = Vec::new();
    let mut expected_warnings = Vec::new();
    for (&idx, &skip) in indices.iter().zip(skip_reasons.iter()) {
        let layout = &layouts[idx];
        let dewarp = resolved.get(&layout.output_page_number);
        if let Some(reason) = skip {
            push_skipped_layer2_dto(
                &mut expected_pages,
                &mut expected_warnings,
                layout,
                reason,
                dewarp,
            );
        } else {
            push_pass_through_layer2_dto(&mut expected_pages, layout, dewarp);
        }
    }
    assert_eq!(
        serde_json::to_string(&dto_pages).unwrap(),
        serde_json::to_string(&expected_pages).unwrap()
    );
    assert_eq!(warnings, expected_warnings);
    assert_eq!(
        warnings,
        vec![
            "Warning: output page 1 (from input page 1) contains /Annots; skipped background whitening"
                .to_string(),
            "Warning: output page 3 (from input page 3) has non-default /UserUnit; skipped background whitening"
                .to_string(),
        ]
    );
    assert_eq!(
        dto_pages
            .iter()
            .map(|d| d.output_page_number)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        dto_pages[0].skipped_reason,
        Some(CleanSkipReason::Annotations)
    );
    assert_eq!(dto_pages[1].skipped_reason, None);
    assert_eq!(dto_pages[1].dewarp_status, Some(DewarpStatus::Skipped));
    assert_eq!(dto_pages[2].skipped_reason, Some(CleanSkipReason::UserUnit));
}

#[test]
fn layer2_skip_and_pass_through_dtos_populate_every_field() {
    use super::{push_pass_through_layer2_dto, push_skipped_layer2_dto};
    use crate::clean::dewarp::{DewarpMesh, DewarpStatus, ResolvedPageDewarp};
    use crate::clean::{CleanPageDto, CleanSkipReason};
    use crate::geometry::{PdfRect, Rotation};
    use crate::splitter::OutputPageLayout;
    use std::collections::BTreeMap;

    let layout = OutputPageLayout {
        output_page_number: 4,
        source_input_page: 9,
        crop_box: PdfRect::new(0.0, 0.0, 72.0, 72.0),
        rotation: Rotation::Deg0,
    };
    let mut resolved = BTreeMap::new();
    resolved.insert(
        4usize,
        ResolvedPageDewarp::applied(DewarpMesh::identity(), 0.125),
    );

    let mut dto_pages = Vec::new();
    let mut warnings = Vec::new();
    push_skipped_layer2_dto(
        &mut dto_pages,
        &mut warnings,
        &layout,
        CleanSkipReason::Annotations,
        resolved.get(&4),
    );
    assert_eq!(
        dto_pages.pop(),
        Some(CleanPageDto {
            output_page_number: 4,
            source_input_page: 9,
            skew_deg: 0.0,
            content_box: None,
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        })
    );

    push_pass_through_layer2_dto(&mut dto_pages, &layout, resolved.get(&4));
    assert_eq!(
        dto_pages.pop(),
        Some(CleanPageDto {
            output_page_number: 4,
            source_input_page: 9,
            skew_deg: 0.0,
            content_box: None,
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: None,
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: Some(0.125),
            dewarp_mesh: Some(DewarpMesh::identity()),
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        })
    );
}
