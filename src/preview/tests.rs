use super::render::{
    CleanPreviewRequest, ensure_comparison_dimensions_match, pre_layer_split_options,
    render_cleaned_pages_with_request, resolve_target_page_indices,
};
use super::*;
use crate::detector::{DetectedDirection, PageOverride};
use crate::pdf_text::TextLayerPage;
use crate::splitter::SplitOptions;
use crate::test_support::{PageSpec, single_page_document_bytes};
use crate::{PdfukeiError, Result};

fn sample_inspection() -> PdfInspection {
    PdfInspection {
        input_pages: 2,
        split_count: 1,
        dropped_count: 0,
        output_pages: 3,
        detected_direction: DetectedDirection::HorizontalLtr,
        effective_rtl: false,
        direction_reason: "test".to_string(),
        pages: vec![
            PageInspection {
                page_number: 1,
                display_width: 400.0,
                display_height: 600.0,
                aspect_ratio: 400.0 / 600.0,
                rotation_degrees: 0,
                should_split: false,
                auto_should_split: false,
                action: "keep",
                auto_action: "keep",
                whole_page_blank: false,
                left_half_blank: false,
                right_half_blank: false,
                top_half_blank: false,
                bottom_half_blank: false,
                split_axis: "lr",
                split_frac: None,
                manual_override: None,
                reason_code: "keep_ratio",
                reason_text: "単ページ維持".to_string(),
                log_line: "Page    1: KEEP".to_string(),
            },
            PageInspection {
                page_number: 2,
                display_width: 1000.0,
                display_height: 600.0,
                aspect_ratio: 1000.0 / 600.0,
                rotation_degrees: 0,
                should_split: true,
                auto_should_split: true,
                action: "split",
                auto_action: "split",
                whole_page_blank: false,
                left_half_blank: false,
                right_half_blank: false,
                top_half_blank: false,
                bottom_half_blank: false,
                split_axis: "lr",
                split_frac: None,
                manual_override: Some(PageOverride::ForceSplit),
                reason_code: "split_manual",
                reason_text: "手動指定により2分割".to_string(),
                log_line: "Page    2: SPLIT".to_string(),
            },
        ],
    }
}

#[test]
fn inspection_to_json_exposes_stable_agent_contract() {
    let v = inspection_to_json(&sample_inspection());
    assert_eq!(v["input_pages"], 2);
    assert_eq!(v["split_count"], 1);
    assert_eq!(v["dropped_count"], 0);
    assert_eq!(v["output_pages"], 3);
    assert_eq!(v["detected_direction"], "horizontal_ltr");
    assert_eq!(v["effective_rtl"], false);

    let pages = v["pages"].as_array().expect("pages must be an array");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["action"], "keep");
    assert_eq!(pages[0]["reason_code"], "keep_ratio");
    assert!(pages[0]["manual_override"].is_null());
    assert_eq!(pages[1]["action"], "split");
    assert_eq!(pages[1]["manual_override"], "split");
    assert!(pages[0].get("log_line").is_none());
}

#[test]
fn gui_inspection_dto_is_camel_case_single_mapping() {
    let dto = InspectionDto::from(&sample_inspection());
    let json = serde_json::to_value(&dto).unwrap();
    assert_eq!(json["inputPages"], 2);
    assert_eq!(json["detectedDirection"], "horizontal_ltr");
    assert_eq!(json["pages"][0]["shouldSplit"], false);
    assert_eq!(json["pages"][1]["manualOverride"], "split");
    assert_eq!(json["pages"][0]["logLine"], "Page    1: KEEP");
    let response = InspectResponseDto::new(
        "/tmp/a.pdf".to_string(),
        "a.pdf".to_string(),
        &sample_inspection(),
        None,
    );
    let response = serde_json::to_value(&response).unwrap();
    assert_eq!(response["path"], "/tmp/a.pdf");
    assert_eq!(response["fileName"], "a.pdf");
    assert_eq!(response["inputPages"], 2);
}

#[test]
fn text_layer_summary_uses_one_mapping_for_cli_and_gui() {
    let pages = vec![
        TextLayerPage {
            output_page_number: 1,
            source_input_page: 1,
            has_text_layer: true,
        },
        TextLayerPage {
            output_page_number: 2,
            source_input_page: 2,
            has_text_layer: false,
        },
    ];
    let gui = serde_json::to_value(TextLayerSummaryDto::from_pages(&pages)).unwrap();
    assert_eq!(gui["pagesWithText"], 1);
    assert_eq!(gui["totalOutputPages"], 2);
    assert_eq!(gui["pages"][0]["outputPageNumber"], 1);
    assert_eq!(gui["pages"][0]["hasTextLayer"], true);

    let cli = text_layer_summary_to_json(&pages);
    assert_eq!(cli["pages_with_text"], 1);
    assert_eq!(cli["total_output_pages"], 2);
    assert_eq!(cli["pages"][0]["output_page_number"], 1);
    assert_eq!(cli["pages"][0]["has_text_layer"], true);
    assert_eq!(cli["pages"].as_array().unwrap().len(), 1);
}

fn build_inspect_pdf(with_text: bool) -> Vec<u8> {
    use lopdf::Object;
    use lopdf::content::{Content, Operation};

    let mut ops = Vec::new();
    if with_text {
        ops.push(Operation::new("BT", vec![]));
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(
                b"hello".to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ));
        ops.push(Operation::new("ET", vec![]));
    } else {
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(40.0),
                Object::Real(100.0),
                Object::Real(320.0),
                Object::Real(400.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }
    single_page_document_bytes(
        "1.5",
        PageSpec::new(400, 600)
            .content(Content { operations: ops }.encode().unwrap())
            .empty_resources(),
    )
}

#[test]
fn combined_inspect_matches_inspect_plus_split_for_text_and_scanned_pdfs() {
    let options = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    for with_text in [true, false] {
        let pdf = build_inspect_pdf(with_text);

        let inspection = inspect_pdf_bytes(pdf.clone(), &options).unwrap();
        let (doc, report) = crate::splitter::split_pdf_bytes(pdf.clone(), &options).unwrap();
        let pages = crate::pdf_text::page_text_presence(&doc, &report.output_layout).unwrap();
        let expected_text_layer = TextLayerSummaryDto::from_pages(&pages);

        let combined = inspect_pdf_bytes_with_text_layer(pdf, &options).unwrap();
        assert_eq!(
            serde_json::to_value(InspectionDto::from(&combined.inspection)).unwrap(),
            serde_json::to_value(InspectionDto::from(&inspection)).unwrap(),
            "inspection DTO changed (with_text={with_text})"
        );
        assert_eq!(
            serde_json::to_value(&combined.text_layer).unwrap(),
            serde_json::to_value(&expected_text_layer).unwrap(),
            "text-layer summary changed (with_text={with_text})"
        );
        let summary = combined.text_layer.expect("summary is present");
        assert_eq!(summary.pages_with_text, usize::from(with_text));
        assert_eq!(summary.total_output_pages, 1);
    }
}

#[test]
fn render_preview_reports_physical_page_dimensions_in_points() {
    let preview = render_pdf_bytes_to_preview(build_inspect_pdf(false), 1, 480.0).unwrap();
    assert!(
        (preview.width_pt - 400.0).abs() < 0.01,
        "{}",
        preview.width_pt
    );
    assert!(
        (preview.height_pt - 600.0).abs() < 0.01,
        "{}",
        preview.height_pt
    );
    assert!(preview.width > 0 && preview.height > 0);
}

#[test]
fn render_previews_keep_exact_scale_for_normal_pages() {
    // 600x800 pt page at max_width 480: scale 0.8 -> 480x640 px, exactly as
    // before the long-side cap existed (byte-identical preview geometry).
    let bytes = single_page_document_bytes("1.5", PageSpec::new(600, 800));
    let preview = render_pdf_bytes_to_previews(bytes, &[1], 480.0)
        .unwrap()
        .remove(0);
    assert_eq!((preview.width, preview.height), (480, 640));
}

#[test]
fn render_previews_cap_boundary_switches_at_2400_px() {
    // PBI 2026-12-30-03 boundary: at max_width 2400 the base scale is 2.0 for
    // pages up to 1200 pt wide, so the switch happens exactly at a 1200 pt
    // long side (old rendered long side 2400 px). Exactly at the cap keeps
    // base_scale; one pixel-pt over shrinks to the cap.
    let at_cap = single_page_document_bytes("1.5", PageSpec::new(1200, 1200));
    let preview = render_pdf_bytes_to_previews(at_cap, &[1], 2400.0)
        .unwrap()
        .remove(0);
    assert_eq!((preview.width, preview.height), (2400, 2400));

    let over = single_page_document_bytes("1.5", PageSpec::new(1202, 1202));
    let preview = render_pdf_bytes_to_previews(over, &[1], 2400.0)
        .unwrap()
        .remove(0);
    assert!(
        preview.width <= 2400 && preview.height <= 2400,
        "1202 pt page rendered {}x{} px (cap 2400)",
        preview.width,
        preview.height
    );

    // A tall A3-like page (1190x1684 pt) at max_width 2400 used to render at
    // scale 2.0 (2380x3368 px); the cap now holds the long side at 2400 px.
    let a3 = single_page_document_bytes("1.5", PageSpec::new(1190, 1684));
    let preview = render_pdf_bytes_to_previews(a3, &[1], 2400.0)
        .unwrap()
        .remove(0);
    assert!(
        preview.width <= 2400 && preview.height <= 2400,
        "A3 page rendered {}x{} px (cap 2400)",
        preview.width,
        preview.height
    );
    assert_eq!(preview.height, 2400);
}

#[test]
fn render_previews_cap_long_side_px_for_huge_mediabox_pages() {
    // Huge MediaBoxes used to render unbounded (0.4-floored scale), hitting
    // the u16 saturation at 65,535 px (a ~17 GB pixmap whose `vec!` failure
    // aborts past the panic guard). The long-side cap keeps every boundary
    // from the PBI at or below MAX_PREVIEW_RENDER_DIM_PX (2400 px).
    for huge_pt in [16_384_i64, 65_536, 262_140] {
        let bytes = single_page_document_bytes("1.5", PageSpec::new(huge_pt, huge_pt));
        let previews = render_pdf_bytes_to_previews(bytes, &[1], 960.0).unwrap();
        assert_eq!(previews.len(), 1);
        let preview = &previews[0];
        assert!(
            preview.width <= 2400 && preview.height <= 2400,
            "{huge_pt} pt page rendered {}x{} px (cap 2400)",
            preview.width,
            preview.height
        );
    }
}

#[test]
fn render_pdf_bytes_to_preview_rejects_zero_page_without_panicking() {
    let err = render_pdf_bytes_to_preview(Vec::new(), 0, 480.0).unwrap_err();
    assert!(matches!(
        err,
        PdfukeiError::ZeroPageNumber {
            flag: "page_number"
        }
    ));
}

#[test]
fn estimate_cleaned_page_dewarp_returns_manual_mesh_and_rejects_bad_pages() {
    let pdf = build_inspect_pdf(false);
    let mesh = crate::clean::DewarpMesh::identity();
    let options = SplitOptions {
        no_visual: true,
        clean: crate::clean::CleanOptions {
            page_overrides: std::collections::BTreeMap::from([(
                1,
                crate::clean::PageCleanOverride {
                    dewarp_mesh: Some(mesh.clone()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
        ..SplitOptions::default()
    };
    let info = estimate_cleaned_page_dewarp_bytes(pdf.clone(), 1, &options).unwrap();
    assert_eq!(info.status, crate::clean::DewarpStatus::Applied);
    assert_eq!(info.mesh, Some(mesh));
    assert!(info.curvature.is_some());

    // No dewarp intent at all -> skipped without a mesh.
    let plain = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    let skipped = estimate_cleaned_page_dewarp_bytes(pdf.clone(), 1, &plain).unwrap();
    assert_eq!(skipped.status, crate::clean::DewarpStatus::Skipped);
    assert!(skipped.mesh.is_none());

    assert!(matches!(
        estimate_cleaned_page_dewarp_bytes(pdf.clone(), 0, &plain),
        Err(PdfukeiError::ZeroPageNumber { .. })
    ));
    assert!(matches!(
        estimate_cleaned_page_dewarp_bytes(pdf, 99, &plain),
        Err(PdfukeiError::PageOutOfRange { .. })
    ));
}

#[test]
fn render_cleaned_pages_preview_matches_single_and_preserves_caller_order() {
    use lopdf::Object;
    use lopdf::content::{Content, Operation};

    let ops = vec![
        Operation::new("g", vec![Object::Real(0.1)]),
        Operation::new(
            "re",
            vec![
                Object::Real(40.0),
                Object::Real(40.0),
                Object::Real(220.0),
                Object::Real(420.0),
            ],
        ),
        Operation::new("f", vec![]),
        Operation::new("g", vec![Object::Real(0.4)]),
        Operation::new(
            "re",
            vec![
                Object::Real(440.0),
                Object::Real(60.0),
                Object::Real(320.0),
                Object::Real(380.0),
            ],
        ),
        Operation::new("f", vec![]),
    ];
    let spread_pdf = single_page_document_bytes(
        "1.5",
        PageSpec::new(800, 500)
            .content(Content { operations: ops }.encode().unwrap())
            .empty_resources(),
    );

    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.page_overrides
        .insert(1, crate::detector::PageOverride::ForceSplit);
    opts.clean.deskew = true;
    opts.clean.crop_border = true;
    opts.clean.whiten = true;
    opts.clean.dpi = 72.0;

    assert!(
        render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[], &opts, 320.0)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 0], &opts, 320.0),
        Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));
    assert!(matches!(
        render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 99], &opts, 320.0),
        Err(PdfukeiError::PageOutOfRange { .. })
    ));

    let single_1 =
        render_cleaned_page_preview_png_bytes(spread_pdf.clone(), 1, &opts, 320.0).unwrap();
    let single_2 =
        render_cleaned_page_preview_png_bytes(spread_pdf.clone(), 2, &opts, 320.0).unwrap();

    let pair =
        render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 2], &opts, 320.0).unwrap();
    assert_eq!(pair.len(), 2);
    assert_eq!(pair[0].png_bytes, single_1.png_bytes);
    assert_eq!(pair[1].png_bytes, single_2.png_bytes);

    let rev =
        render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[2, 1], &opts, 320.0).unwrap();
    assert_eq!(rev[0].png_bytes, single_2.png_bytes);
    assert_eq!(rev[1].png_bytes, single_1.png_bytes);

    let dup = render_cleaned_pages_preview_png_bytes(spread_pdf, &[1, 1], &opts, 320.0).unwrap();
    assert_eq!(dup.len(), 2);
    assert_eq!(dup[0].png_bytes, single_1.png_bytes);
    assert_eq!(dup[1].png_bytes, single_1.png_bytes);

    assert!(
        render_pdf_bytes_to_previews(Vec::new(), &[], 320.0)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        render_pdf_bytes_to_previews(Vec::new(), &[1, 0], 320.0),
        Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number"
        })
    ));
}

#[test]
fn clean_preview_request_matches_wrappers_for_empty_zero_oob_and_order() {
    let pdf = build_tone_spread_pdf();
    let opts = tone_comparison_options();
    let missing = std::path::Path::new("/nonexistent/pdfukei-clean-preview-request.pdf");

    // Empty slices return early before reading files or validating options.
    let mut bad_opts = opts.clone();
    bad_opts.clean.whiten_strength = 2.0;
    assert!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_path(
            missing,
            &[],
            &bad_opts,
            320.0
        ))
        .unwrap()
        .is_empty()
    );
    assert!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_bytes(
            Vec::new(),
            &[],
            &bad_opts,
            320.0
        ))
        .unwrap()
        .is_empty()
    );
    assert!(
        render_cleaned_pages_preview_png(missing, &[], &bad_opts, 320.0)
            .unwrap()
            .is_empty()
    );

    // Zero page and invalid options fail before reading files.
    assert!(matches!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_path(
            missing,
            &[1, 0],
            &opts,
            320.0
        )),
        Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));
    assert!(matches!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_bytes(
            pdf.clone(),
            &[0],
            &opts,
            320.0
        )),
        Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));
    assert!(matches!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_path(
            missing,
            &[1],
            &bad_opts,
            320.0
        )),
        Err(PdfukeiError::InvalidWhitenStrength(_))
    ));

    // Out-of-range page numbers match the public wrapper contract.
    assert!(matches!(
        render_cleaned_pages_with_request(CleanPreviewRequest::from_bytes(
            pdf.clone(),
            &[1, 99],
            &opts,
            320.0
        )),
        Err(PdfukeiError::PageOutOfRange { page: 99, total: 2 })
    ));
    assert!(matches!(
        render_cleaned_pages_preview_png_bytes(pdf.clone(), &[1, 99], &opts, 320.0),
        Err(PdfukeiError::PageOutOfRange { page: 99, total: 2 })
    ));

    // Duplicate and reverse (RTL) ordering matches the public wrapper byte-for-byte.
    let order = [2, 1, 2];
    let via_request = render_cleaned_pages_with_request(CleanPreviewRequest::from_bytes(
        pdf.clone(),
        &order,
        &opts,
        320.0,
    ))
    .unwrap();
    let via_wrapper =
        render_cleaned_pages_preview_png_bytes(pdf.clone(), &order, &opts, 320.0).unwrap();
    let single_1 = render_cleaned_page_preview_png_bytes(pdf.clone(), 1, &opts, 320.0).unwrap();
    let single_2 = render_cleaned_page_preview_png_bytes(pdf, 2, &opts, 320.0).unwrap();

    assert_eq!(via_request.len(), 3);
    assert_eq!(via_wrapper.len(), 3);
    assert_eq!(via_request[0].png_bytes, single_2.png_bytes);
    assert_eq!(via_request[1].png_bytes, single_1.png_bytes);
    assert_eq!(via_request[2].png_bytes, single_2.png_bytes);
    for (req_pg, wrap_pg) in via_request.iter().zip(via_wrapper.iter()) {
        assert_eq!(req_pg.png_bytes, wrap_pg.png_bytes);
        assert_eq!(req_pg.width, wrap_pg.width);
        assert_eq!(req_pg.height, wrap_pg.height);
    }
}

struct MockSuperRes {
    calls: std::sync::atomic::AtomicUsize,
}

impl crate::clean::super_res::SuperResBackend for MockSuperRes {
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        _protect_figures: bool,
    ) -> Result<(Vec<u8>, usize, usize)> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut out = Vec::with_capacity(rgb.len() * 4);
        for _ in 0..4 {
            out.extend_from_slice(rgb);
        }
        Ok((out, width * 2, height * 2))
    }
}

#[test]
fn cleaned_preview_with_injected_super_res_backend_does_not_resolve_model() {
    let pdf = build_inspect_pdf(false);
    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.clean.super_res = true;
    opts.clean.super_res_model_dir = Some(std::path::PathBuf::from(
        "/nonexistent/pdfukei-super-res-preview-test",
    ));
    let mock = MockSuperRes {
        calls: std::sync::atomic::AtomicUsize::new(0),
    };

    let rendered =
        render_cleaned_pages_preview_png_bytes_with_backend(pdf, &[1], &opts, 320.0, Some(&mock))
            .expect("injected backend must avoid model resolution");
    assert_eq!(mock.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(rendered.len(), 1);
    assert!(rendered[0].width > 0 && rendered[0].height > 0);
}

#[test]
fn pre_layer_split_options_keep_only_pre_layer_flags() {
    let mut opts = SplitOptions {
        ratio: 1.3,
        overlap: 0.01,
        no_visual: true,
        drop_blank_pages: true,
        redact_hidden: true,
        ..SplitOptions::default()
    };
    opts.clean.auto_rotate = true;
    opts.clean.adaptive_gutter = true;
    opts.clean
        .rotate_pages
        .insert(2, crate::geometry::Rotation::from_degrees(90));
    opts.clean.deskew = true;
    opts.clean.whiten = true;
    opts.clean.super_res = true;
    opts.clean.page_overrides.insert(
        1,
        crate::clean::PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );

    let base = pre_layer_split_options(&opts);
    assert_eq!(base.ratio, opts.ratio);
    assert_eq!(base.overlap, opts.overlap);
    assert_eq!(base.no_visual, opts.no_visual);
    assert_eq!(base.drop_blank_pages, opts.drop_blank_pages);
    assert!(!base.redact_hidden);
    assert!(base.clean.auto_rotate);
    assert!(base.clean.adaptive_gutter);
    assert_eq!(base.clean.rotate_pages, opts.clean.rotate_pages);
    assert!(!base.clean.deskew);
    assert!(!base.clean.whiten);
    assert!(!base.clean.super_res);
    assert!(base.clean.page_overrides.is_empty());
}

fn build_tone_spread_pdf() -> Vec<u8> {
    use lopdf::Object;
    use lopdf::content::{Content, Operation};

    let ops = vec![
        // Light gray paper background with two darker halves for tone/geometry tests.
        Operation::new("g", vec![Object::Real(0.85)]),
        Operation::new(
            "re",
            vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(800.0),
                Object::Real(500.0),
            ],
        ),
        Operation::new("f", vec![]),
        Operation::new("g", vec![Object::Real(0.15)]),
        Operation::new(
            "re",
            vec![
                Object::Real(40.0),
                Object::Real(40.0),
                Object::Real(240.0),
                Object::Real(420.0),
            ],
        ),
        Operation::new("f", vec![]),
        Operation::new("g", vec![Object::Real(0.4)]),
        Operation::new(
            "re",
            vec![
                Object::Real(460.0),
                Object::Real(60.0),
                Object::Real(300.0),
                Object::Real(380.0),
            ],
        ),
        Operation::new("f", vec![]),
    ];
    single_page_document_bytes(
        "1.5",
        PageSpec::new(800, 500)
            .content(Content { operations: ops }.encode().unwrap())
            .empty_resources(),
    )
}

fn tone_comparison_options() -> SplitOptions {
    use crate::clean::{CleanMode, NormalizedRect, PageCleanOverride};
    use crate::detector::{PageOverride, SplitAxisMode, VerticalOrder};

    let mut opts = SplitOptions {
        no_visual: true,
        split_axis: SplitAxisMode::LeftRight,
        vertical_order: VerticalOrder::TopToBottom,
        ..SplitOptions::default()
    };
    opts.page_overrides.insert(1, PageOverride::ForceSplit);
    opts.clean.deskew = true;
    opts.clean.crop_border = true;
    opts.clean.whiten = true;
    opts.clean.darken_ink = true;
    opts.clean.despeckle = true;
    opts.clean.enhance_text = true;
    opts.clean.mode = CleanMode::Gray;
    opts.clean.dpi = 150.0;
    opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            content_box: Some(NormalizedRect {
                x0: 0.05,
                y0: 0.05,
                x1: 0.95,
                y1: 0.95,
            }),
            ..Default::default()
        },
    );
    opts
}

#[test]
fn pre_layer2_comparison_options_disable_only_layer2_tone_and_mode_overrides() {
    use crate::clean::{
        CleanMode, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
        PageCleanOverride, PageDewarpOverride,
    };
    use crate::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
    use crate::geometry::Rotation;

    let mut opts = SplitOptions {
        rtl: true,
        direction_mode: DirectionMode::Rtl,
        ratio: 1.3,
        overlap: 0.02,
        no_visual: true,
        no_split: true,
        gutter_threshold: 21.0,
        drop_blank_pages: true,
        prune_dropped_pages: true,
        redact_hidden: true,
        page_overrides: std::collections::BTreeMap::from([(2, PageOverride::ForceSplit)]),
        split_axis: SplitAxisMode::TopBottom,
        vertical_order: VerticalOrder::BottomToTop,
        ..SplitOptions::default()
    };
    opts.clean.auto_rotate = true;
    opts.clean.adaptive_gutter = true;
    opts.clean.deskew = true;
    opts.clean.crop_border = true;
    opts.clean.unify_margins = true;
    opts.clean.margin_mode = MarginMode::A4;
    opts.clean.whiten = true;
    opts.clean.whiten_strength = 0.8;
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 0.7;
    opts.clean.enhance_text = true;
    opts.clean.enhance_strength = 0.6;
    opts.clean.protect_figures = false;
    opts.clean.despeckle = true;
    opts.clean.mode = CleanMode::Mono;
    opts.clean.dpi = 400.0;
    opts.clean.dewarp = true;
    opts.clean.dewarp_depth = 3.0;
    opts.clean.super_res = true;
    opts.clean.super_res_model_dir = Some(std::path::PathBuf::from("/tmp/models"));
    opts.clean
        .rotate_pages
        .insert(2, Rotation::from_degrees(90));
    let rect = NormalizedRect {
        x0: 0.1,
        y0: 0.2,
        x1: 0.9,
        y1: 0.8,
    };
    let mesh = DewarpMesh::identity();
    opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Auto),
            ..Default::default()
        },
    );
    opts.clean.page_overrides.insert(
        2,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Gray),
            ..Default::default()
        },
    );
    opts.clean.page_overrides.insert(
        3,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Mono),
            ..Default::default()
        },
    );
    opts.clean.page_overrides.insert(
        4,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Off),
            no_clean: true,
            content_box: Some(rect),
            dewarp_mesh: Some(mesh.clone()),
            dewarp_mode: Some(PageDewarpOverride::Auto),
        },
    );
    opts.clean.page_overrides.insert(
        5,
        PageCleanOverride {
            mode: None,
            no_clean: true,
            content_box: Some(rect),
            dewarp_mesh: Some(mesh.clone()),
            dewarp_mode: Some(PageDewarpOverride::Off),
        },
    );

    let original = opts.clone();
    let before = pre_layer2_comparison_options(&opts);

    // Disabled Layer 2 tone/output switches and page mode overrides.
    assert!(!before.clean.whiten);
    assert!(!before.clean.darken_ink);
    assert!(!before.clean.despeckle);
    assert!(!before.clean.enhance_text);
    assert_eq!(before.clean.mode, CleanMode::Auto);
    assert_eq!(before.clean.page_overrides[&1].mode, None);
    assert_eq!(before.clean.page_overrides[&2].mode, None);
    assert_eq!(before.clean.page_overrides[&3].mode, None);

    // Non-tone strengths are retained (not applied for enhance_text=false).
    assert_eq!(before.clean.whiten_strength, 0.8);
    assert_eq!(before.clean.ink_strength, 0.7);
    assert_eq!(before.clean.enhance_strength, 0.6);
    assert!(!before.clean.protect_figures);

    // Split options and shared geometry/disable overrides are preserved.
    assert!(before.rtl);
    assert_eq!(before.direction_mode, DirectionMode::Rtl);
    assert_eq!(before.ratio, 1.3);
    assert_eq!(before.overlap, 0.02);
    assert!(before.no_visual && before.no_split);
    assert_eq!(before.gutter_threshold, 21.0);
    assert!(before.drop_blank_pages && before.prune_dropped_pages && before.redact_hidden);
    assert_eq!(before.page_overrides[&2], PageOverride::ForceSplit);
    assert_eq!(before.split_axis, SplitAxisMode::TopBottom);
    assert_eq!(before.vertical_order, VerticalOrder::BottomToTop);
    assert!(before.clean.auto_rotate && before.clean.adaptive_gutter);
    assert!(before.clean.deskew && before.clean.crop_border && before.clean.unify_margins);
    assert_eq!(before.clean.margin_mode, MarginMode::A4);
    assert_eq!(before.clean.dpi, 400.0);
    assert!(before.clean.dewarp);
    assert_eq!(before.clean.dewarp_depth, 3.0);
    assert!(!before.clean.super_res);
    assert!(opts.clean.super_res);
    assert_eq!(
        before.clean.super_res_model_dir,
        Some(std::path::PathBuf::from("/tmp/models"))
    );
    assert_eq!(before.clean.rotate_pages[&2], Rotation::from_degrees(90));
    assert_eq!(
        before.clean.page_overrides[&4].mode,
        Some(PageCleanModeOverride::Off)
    );
    assert!(before.clean.page_overrides[&4].no_clean);
    assert_eq!(before.clean.page_overrides[&4].content_box, Some(rect));
    assert_eq!(
        before.clean.page_overrides[&4].dewarp_mesh,
        Some(mesh.clone())
    );
    assert_eq!(
        before.clean.page_overrides[&4].dewarp_mode,
        Some(PageDewarpOverride::Auto)
    );
    assert!(before.clean.page_overrides[&5].no_clean);
    assert_eq!(before.clean.page_overrides[&5].content_box, Some(rect));
    assert_eq!(before.clean.page_overrides[&5].dewarp_mesh, Some(mesh));
    assert_eq!(
        before.clean.page_overrides[&5].dewarp_mode,
        Some(PageDewarpOverride::Off)
    );

    // The source options are never modified.
    assert!(opts.clean.whiten);
    assert!(opts.clean.darken_ink);
    assert!(opts.clean.despeckle);
    assert!(opts.clean.enhance_text);
    assert_eq!(opts.clean.mode, CleanMode::Mono);
    assert_eq!(
        opts.clean.page_overrides[&1].mode,
        Some(PageCleanModeOverride::Auto)
    );
    assert_eq!(
        opts.clean.page_overrides[&2].mode,
        Some(PageCleanModeOverride::Gray)
    );
    assert_eq!(
        opts.clean.page_overrides[&3].mode,
        Some(PageCleanModeOverride::Mono)
    );
    assert_eq!(
        original.clean.page_overrides[&4],
        opts.clean.page_overrides[&4]
    );
}

#[test]
fn comparison_preview_pair_matches_dimensions_and_differs_on_tone_pages() {
    let pdf = build_tone_spread_pdf();
    let opts = tone_comparison_options();

    let pair = render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 1, &opts, 320.0)
        .expect("comparison preview");
    assert_eq!(pair.before.width, pair.after.width);
    assert_eq!(pair.before.height, pair.after.height);
    assert_eq!(pair.before.width_pt, pair.after.width_pt);
    assert_eq!(pair.before.height_pt, pair.after.height_pt);
    assert_ne!(
        pair.before.png_bytes, pair.after.png_bytes,
        "Before (Layer2 tone off) must differ from After on a tone page"
    );

    // Output page 1 and 2 are both geometrically valid and target distinct halves.
    let pair2 = render_cleaned_comparison_page_preview_png_bytes(pdf, 2, &opts, 320.0)
        .expect("comparison preview page 2");
    assert_eq!(pair2.before.width, pair2.after.width);
    assert_eq!(pair2.before.height, pair2.after.height);
    assert_ne!(pair2.before.png_bytes, pair2.after.png_bytes);
    assert_ne!(pair.before.png_bytes, pair2.before.png_bytes);
}

#[test]
fn comparison_preview_matches_individual_before_and_after_renders() {
    let pdf = build_tone_spread_pdf();
    let opts = tone_comparison_options();
    let before_opts = pre_layer2_comparison_options(&opts);
    for output_page in [1usize, 2] {
        let pair = render_cleaned_comparison_page_preview_png_bytes(
            pdf.clone(),
            output_page,
            &opts,
            320.0,
        )
        .unwrap();
        let expected_before =
            render_cleaned_page_preview_png_bytes(pdf.clone(), output_page, &before_opts, 320.0)
                .unwrap();
        let expected_after =
            render_cleaned_page_preview_png_bytes(pdf.clone(), output_page, &opts, 320.0).unwrap();
        assert_eq!(pair.before.png_bytes, expected_before.png_bytes);
        assert_eq!(pair.after.png_bytes, expected_after.png_bytes);
    }
}

#[test]
fn comparison_preview_is_identical_when_layer2_tone_is_disabled() {
    let pdf = build_tone_spread_pdf();
    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.page_overrides
        .insert(1, crate::detector::PageOverride::ForceSplit);
    opts.clean.deskew = true;

    let pair = render_cleaned_comparison_page_preview_png_bytes(pdf, 1, &opts, 320.0).unwrap();
    assert_eq!(pair.before.png_bytes, pair.after.png_bytes);
    assert_eq!(pair.before.width, pair.after.width);
    assert_eq!(pair.before.height, pair.after.height);
}

#[test]
fn comparison_preview_rejects_zero_out_of_range_and_invalid_options() {
    let pdf = build_tone_spread_pdf();
    let opts = tone_comparison_options();
    assert!(matches!(
        render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 0, &opts, 320.0),
        Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));
    assert!(matches!(
        render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 99, &opts, 320.0),
        Err(PdfukeiError::PageOutOfRange { page: 99, total: 2 })
    ));
    let mut bad = opts;
    bad.clean.whiten_strength = 2.0;
    assert!(matches!(
        render_cleaned_comparison_page_preview_png_bytes(pdf, 1, &bad, 320.0),
        Err(PdfukeiError::InvalidWhitenStrength(_))
    ));
}

#[test]
fn comparison_dimension_mismatch_is_rejected() {
    let base = RenderedPreview {
        png_bytes: vec![1],
        width: 100,
        height: 200,
        width_pt: 400.0,
        height_pt: 600.0,
    };
    assert!(ensure_comparison_dimensions_match(&base, &base).is_ok());
    let mut bad_raster = base.clone();
    bad_raster.width = 101;
    assert!(matches!(
        ensure_comparison_dimensions_match(&base, &bad_raster),
        Err(PdfukeiError::VisualRender(_))
    ));
    let mut bad_pt = base.clone();
    bad_pt.height_pt = 601.0;
    assert!(matches!(
        ensure_comparison_dimensions_match(&base, &bad_pt),
        Err(PdfukeiError::VisualRender(_))
    ));
}

#[test]
fn pre_layer_split_options_full_clean_projection_is_pinned() {
    use crate::clean::CleanOptions;
    use crate::geometry::Rotation;
    use std::collections::BTreeMap;

    let options = SplitOptions {
        rtl: true,
        ratio: 1.4,
        no_visual: true,
        redact_hidden: true,
        page_overrides: BTreeMap::from([(1, PageOverride::ForceSplit)]),
        clean: CleanOptions {
            auto_rotate: true,
            adaptive_gutter: true,
            deskew: true,
            crop_border: true,
            unify_margins: true,
            whiten: true,
            mode: crate::clean::CleanMode::Gray,
            dpi: 150.0,
            dewarp: true,
            super_res: true,
            rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(270))]),
            page_overrides: BTreeMap::from([(
                1,
                crate::clean::PageCleanOverride {
                    no_clean: true,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
        ..Default::default()
    };
    let source_before = options.clone();
    let base = pre_layer_split_options(&options);
    assert_eq!(
        base.clean,
        CleanOptions {
            auto_rotate: true,
            adaptive_gutter: true,
            rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(270))]),
            ..Default::default()
        }
    );
    assert!(base.rtl);
    assert_eq!(base.ratio, 1.4);
    assert!(base.no_visual);
    assert_eq!(base.page_overrides, options.page_overrides);
    assert!(!base.redact_hidden);
    assert_eq!(options.clean, source_before.clean);
}

#[test]
fn pre_layer2_comparison_options_full_clean_projection_is_pinned() {
    use crate::clean::{
        CleanMode, CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
        PageCleanOverride, PageDewarpOverride,
    };
    use crate::geometry::Rotation;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    let rect = NormalizedRect {
        x0: 0.1,
        y0: 0.2,
        x1: 0.9,
        y1: 0.8,
    };
    let mesh = DewarpMesh::identity();
    let options = SplitOptions {
        redact_hidden: true,
        clean: CleanOptions {
            auto_rotate: true,
            adaptive_gutter: true,
            deskew: true,
            crop_border: true,
            unify_margins: true,
            margin_mode: MarginMode::B5,
            whiten: true,
            whiten_strength: 0.75,
            darken_ink: true,
            ink_strength: 0.35,
            enhance_text: true,
            enhance_strength: 0.65,
            protect_figures: false,
            despeckle: true,
            mode: CleanMode::Mono,
            dpi: 240.0,
            dewarp: true,
            dewarp_depth: 2.75,
            super_res: true,
            super_res_model_dir: Some(PathBuf::from("/models/x")),
            rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(90))]),
            page_overrides: BTreeMap::from([
                (
                    1,
                    PageCleanOverride {
                        mode: Some(PageCleanModeOverride::Auto),
                        ..Default::default()
                    },
                ),
                (
                    2,
                    PageCleanOverride {
                        mode: Some(PageCleanModeOverride::Gray),
                        ..Default::default()
                    },
                ),
                (
                    3,
                    PageCleanOverride {
                        mode: Some(PageCleanModeOverride::Mono),
                        ..Default::default()
                    },
                ),
                (
                    4,
                    PageCleanOverride {
                        content_box: Some(rect),
                        no_clean: false,
                        mode: Some(PageCleanModeOverride::Off),
                        dewarp_mesh: Some(mesh.clone()),
                        dewarp_mode: Some(PageDewarpOverride::Off),
                    },
                ),
                (
                    5,
                    PageCleanOverride {
                        content_box: None,
                        no_clean: true,
                        mode: None,
                        dewarp_mesh: None,
                        dewarp_mode: Some(PageDewarpOverride::Auto),
                    },
                ),
            ]),
        },
        ..SplitOptions::default()
    };
    let source_before = options.clone();
    let before = pre_layer2_comparison_options(&options);
    let expected_clean = CleanOptions {
        auto_rotate: true,
        adaptive_gutter: true,
        deskew: true,
        crop_border: true,
        unify_margins: true,
        margin_mode: MarginMode::B5,
        whiten: false,
        whiten_strength: 0.75,
        darken_ink: false,
        ink_strength: 0.35,
        enhance_text: false,
        enhance_strength: 0.65,
        protect_figures: false,
        despeckle: false,
        mode: CleanMode::Auto,
        dpi: 240.0,
        dewarp: true,
        dewarp_depth: 2.75,
        super_res: false,
        super_res_model_dir: Some(PathBuf::from("/models/x")),
        rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(90))]),
        page_overrides: BTreeMap::from([
            (
                1,
                PageCleanOverride {
                    mode: None,
                    ..Default::default()
                },
            ),
            (
                2,
                PageCleanOverride {
                    mode: None,
                    ..Default::default()
                },
            ),
            (
                3,
                PageCleanOverride {
                    mode: None,
                    ..Default::default()
                },
            ),
            (
                4,
                PageCleanOverride {
                    content_box: Some(rect),
                    no_clean: false,
                    mode: Some(PageCleanModeOverride::Off),
                    dewarp_mesh: Some(mesh.clone()),
                    dewarp_mode: Some(PageDewarpOverride::Off),
                },
            ),
            (
                5,
                PageCleanOverride {
                    content_box: None,
                    no_clean: true,
                    mode: None,
                    dewarp_mesh: None,
                    dewarp_mode: Some(PageDewarpOverride::Auto),
                },
            ),
        ]),
    };
    assert_eq!(before.clean, expected_clean);
    assert!(before.redact_hidden);
    assert_eq!(options.clean, source_before.clean);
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

#[test]
fn cleaned_preview_representative_png_bytes_are_pinned() {
    let pdf = build_tone_spread_pdf();
    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.page_overrides
        .insert(1, crate::detector::PageOverride::ForceSplit);
    opts.clean.deskew = true;
    opts.clean.crop_border = true;
    opts.clean.unify_margins = true;
    opts.clean.dpi = 72.0;

    let rendered = render_cleaned_pages_preview_png_bytes(pdf, &[1, 2], &opts, 320.0).unwrap();
    assert_eq!(rendered.len(), 2);
    assert_eq!(
        fnv1a64(&rendered[0].png_bytes),
        16409966798903327829,
        "cleaned preview page 1 PNG bytes changed"
    );
    assert_eq!(
        fnv1a64(&rendered[1].png_bytes),
        6624074972784347566,
        "cleaned preview page 2 PNG bytes changed"
    );
}

#[test]
fn preview_layer1_planner_receives_single_kept_flags_matching_layout() {
    let pdf = build_tone_spread_pdf();
    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.page_overrides
        .insert(1, crate::detector::PageOverride::ForceSplit);
    opts.clean.deskew = true;
    let base = pre_layer_split_options(&opts);
    let (mut doc, report) = crate::splitter::split_pdf_bytes(pdf, &base).unwrap();
    let flags =
        crate::splitter::single_kept_flags_for_layout(&report.output_layout, &report.detections);
    assert_eq!(flags.len(), report.output_layout.len());
    assert_eq!(report.output_layout.len(), 2);
    let mut layout = report.output_layout;
    let reasons = crate::clean::compose::apply_layer1_preview_pages(
        &mut doc,
        &mut layout,
        &[0, 1],
        &flags,
        &opts.clean,
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(reasons, vec![None, None]);
}

#[test]
fn comparison_preview_disables_super_res_in_before_and_invokes_backend_once() {
    use super::render::render_cleaned_comparison_page_preview_png_bytes_with_backend;
    use crate::clean::super_res::SuperResBackend;
    use crate::clean::{DewarpMesh, MarginMode, PageCleanOverride};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingSuperRes {
        calls: AtomicUsize,
    }

    impl CountingSuperRes {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
            }
        }

        fn count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl SuperResBackend for CountingSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let out_w = width * 2;
            let out_h = height * 2;
            let mut out = vec![0u8; out_w * out_h * 3];
            for y in 0..height {
                for x in 0..width {
                    let src = (y * width + x) * 3;
                    // Visibly whiten bright background / darken strokes so After != Before.
                    let px = [
                        if rgb[src] > 200 {
                            255
                        } else {
                            rgb[src].saturating_sub(20)
                        },
                        if rgb[src + 1] > 200 {
                            255
                        } else {
                            rgb[src + 1].saturating_sub(20)
                        },
                        if rgb[src + 2] > 200 {
                            255
                        } else {
                            rgb[src + 2].saturating_sub(20)
                        },
                    ];
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                            out[dst..dst + 3].copy_from_slice(&px);
                        }
                    }
                }
            }
            Ok((out, out_w, out_h))
        }
    }

    let pdf = build_tone_spread_pdf();

    // Case A: super_res only (other Layer 2 toggles off) -> called once (After only).
    let mut opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    opts.page_overrides.insert(1, PageOverride::ForceSplit);
    opts.clean.super_res = true;
    opts.clean.dpi = 144.0;
    let mock = CountingSuperRes::new();
    let pair = render_cleaned_comparison_page_preview_png_bytes_with_backend(
        pdf.clone(),
        1,
        &opts,
        320.0,
        Some(&mock),
    )
    .expect("comparison preview with super_res");
    assert_eq!(mock.count(), 1, "Before must not invoke super_res backend");
    assert_eq!(pair.before.width, pair.after.width);
    assert_eq!(pair.before.height, pair.after.height);
    assert!((pair.before.width_pt - pair.after.width_pt).abs() < 1e-6);
    assert!((pair.before.height_pt - pair.after.height_pt).abs() < 1e-6);
    assert_ne!(
        pair.before.png_bytes, pair.after.png_bytes,
        "Before and After must differ when super_res is enabled"
    );

    // Case B: no_clean override skips super_res in both Before and After.
    let mut skipped = opts.clone();
    skipped.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );
    let mock_skip = CountingSuperRes::new();
    let pair_skip = render_cleaned_comparison_page_preview_png_bytes_with_backend(
        pdf.clone(),
        1,
        &skipped,
        320.0,
        Some(&mock_skip),
    )
    .expect("comparison preview with no_clean");
    assert_eq!(mock_skip.count(), 0);
    assert_eq!(pair_skip.before.png_bytes, pair_skip.after.png_bytes);

    // Case C: non-identity curved dewarp + deskew + crop_border + super_res under
    // both KeepSize and Trim margin modes must match dimensions and call backend once.
    let curved = DewarpMesh {
        top_pts: vec![[0.05, 0.08], [0.5, 0.03], [0.95, 0.08]],
        bottom_pts: vec![[0.05, 0.92], [0.5, 0.97], [0.95, 0.92]],
        depth_perception: 2.0,
    };
    for margin_mode in [MarginMode::KeepSize, MarginMode::Trim] {
        let mut dewarp_opts = opts.clone();
        dewarp_opts.clean.deskew = true;
        dewarp_opts.clean.crop_border = true;
        dewarp_opts.clean.unify_margins = true;
        dewarp_opts.clean.margin_mode = margin_mode;
        dewarp_opts.clean.page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mesh: Some(curved.clone()),
                ..Default::default()
            },
        );
        let mock_dewarp = CountingSuperRes::new();
        let pair_dewarp = render_cleaned_comparison_page_preview_png_bytes_with_backend(
            pdf.clone(),
            1,
            &dewarp_opts,
            320.0,
            Some(&mock_dewarp),
        )
        .unwrap_or_else(|e| panic!("dewarp + super_res failed ({margin_mode:?}): {e}"));
        assert_eq!(mock_dewarp.count(), 1, "margin_mode={margin_mode:?}");
        assert_eq!(pair_dewarp.before.width, pair_dewarp.after.width);
        assert_eq!(pair_dewarp.before.height, pair_dewarp.after.height);
        assert!((pair_dewarp.before.width_pt - pair_dewarp.after.width_pt).abs() < 1e-6);
        assert!((pair_dewarp.before.height_pt - pair_dewarp.after.height_pt).abs() < 1e-6);
        assert_ne!(pair_dewarp.before.png_bytes, pair_dewarp.after.png_bytes);
    }
}

#[test]
fn clean_preview_request_from_path_and_from_bytes_produce_identical_previews() {
    let pdf = build_tone_spread_pdf();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spread.pdf");
    std::fs::write(&path, &pdf).unwrap();
    let opts = tone_comparison_options();
    let order = [2, 1];
    let from_path = render_cleaned_pages_with_request(CleanPreviewRequest::from_path(
        &path, &order, &opts, 320.0,
    ))
    .unwrap();
    let from_bytes = render_cleaned_pages_with_request(CleanPreviewRequest::from_bytes(
        pdf, &order, &opts, 320.0,
    ))
    .unwrap();
    assert_eq!(from_path.len(), from_bytes.len());
    for (path_preview, bytes_preview) in from_path.iter().zip(from_bytes.iter()) {
        assert_eq!(path_preview.png_bytes, bytes_preview.png_bytes);
        assert_eq!(path_preview.width, bytes_preview.width);
        assert_eq!(path_preview.height, bytes_preview.height);
        assert_eq!(path_preview.width_pt, bytes_preview.width_pt);
        assert_eq!(path_preview.height_pt, bytes_preview.height_pt);
    }
}

#[test]
fn target_page_resolution_matches_estimate_and_render_contracts() {
    assert_eq!(
        resolve_target_page_indices(3, &[2, 1, 2]).unwrap(),
        vec![0, 1]
    );
    assert_eq!(resolve_target_page_indices(2, &[1]).unwrap(), vec![0]);
    assert!(matches!(
        resolve_target_page_indices(2, &[3]),
        Err(PdfukeiError::PageOutOfRange { page: 3, total: 2 })
    ));

    let pdf = build_inspect_pdf(false);
    let opts = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    let estimate_err = estimate_cleaned_page_dewarp_bytes(pdf.clone(), 99, &opts).unwrap_err();
    let render_err = render_cleaned_pages_preview_png_bytes(pdf, &[99], &opts, 320.0).unwrap_err();
    match (estimate_err, render_err) {
        (
            PdfukeiError::PageOutOfRange {
                page: estimate_page,
                total: estimate_total,
            },
            PdfukeiError::PageOutOfRange {
                page: render_page,
                total: render_total,
            },
        ) => {
            assert_eq!(estimate_page, 99);
            assert_eq!(render_page, 99);
            assert_eq!(estimate_total, render_total);
        }
        other => panic!("expected PageOutOfRange from both APIs, got {other:?}"),
    }
}

#[test]
fn inspect_and_split_counts_agree_for_mixed_half_keep_and_drop_decisions() {
    let mut builder = crate::test_support::PdfBuilder::new("1.5");
    for _ in 0..8 {
        builder.add_page(PageSpec::new(400, 600));
    }
    let mut doc = builder.finish();
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let mut options = SplitOptions {
        no_visual: true,
        ..SplitOptions::default()
    };
    for (page, override_value) in [
        (1, PageOverride::ForceSplit),
        (2, PageOverride::ForceSplitTopBottom),
        (3, PageOverride::ForceKeep),
        (4, PageOverride::ForceLeftOnly),
        (5, PageOverride::ForceRightOnly),
        (6, PageOverride::ForceTopOnly),
        (7, PageOverride::ForceBottomOnly),
        (8, PageOverride::ForceDrop),
    ] {
        options.page_overrides.insert(page, override_value);
    }

    let inspection = inspect_pdf_bytes(pdf.clone(), &options).unwrap();
    let (_, report) = crate::splitter::split_pdf_bytes(pdf, &options).unwrap();

    assert_eq!(inspection.split_count, 2);
    assert_eq!(inspection.dropped_count, 5);
    assert_eq!(inspection.output_pages, 9);
    assert_eq!(inspection.input_pages, 8);
    assert_eq!(inspection.split_count, report.split_count);
    assert_eq!(inspection.dropped_count, report.dropped_count);
    assert_eq!(inspection.output_pages, report.output_pages);
    assert_eq!(report.output_pages, report.output_layout.len());
}
