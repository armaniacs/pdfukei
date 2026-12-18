use std::collections::BTreeMap;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::PdfukeiError;
use pdfukei::detector::{
    DetectedDirection, DropReason, HalfKeepReason, KeepReason, PageOverride, SplitDecision,
    SplitReason,
};
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::splitter::{
    SplitOptions, read_page_effective_box, read_page_rotation, split_pdf_bytes, split_pdf_file,
};

/// Helper to push a filled grayscale rectangle (`gray g x y w h re f`) into PDF operations.
fn push_gray_rect(ops: &mut Vec<Operation>, gray: f32, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Operation::new("g", vec![Object::Real(f64::from(gray))]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(f64::from(x)),
            Object::Real(f64::from(y)),
            Object::Real(f64::from(w)),
            Object::Real(f64::from(h)),
        ],
    ));
    ops.push(Operation::new("f", vec![]));
}

/// Build a 5-page mixed dummy PDF in memory:
/// 1. Portrait single page (400x600)
/// 2. Landscape two-page spread with dark text blocks + uniform center gutter shadow (1000x600)
/// 3. Landscape single-page figure with horizontal dark bars crossing the center (1000x600)
/// 4. 90-degree rotated two-page spread (MediaBox 600x1000, /Rotate 90 -> visually 1000x600)
/// 5. Blank landscape page (1000x600)
fn build_mixed_dummy_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kid_refs = Vec::new();

    // Helper closure to add a page with given MediaBox, optional Rotate, and content operations.
    let mut add_page = |w: i64, h: i64, rotate: Option<i64>, ops: Vec<Operation>| {
        let content_bytes = Content { operations: ops }
            .encode()
            .expect("encode content");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let mut page_dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        };
        if let Some(rot) = rotate {
            page_dict.set("Rotate", rot);
        }
        let page_id = doc.add_object(page_dict);
        kid_refs.push(Object::Reference(page_id));
    };

    // Page 1: Portrait single page (400 x 600)
    {
        let mut ops = Vec::new();
        push_gray_rect(&mut ops, 0.1, 40.0, 100.0, 320.0, 400.0);
        add_page(400, 600, None, ops);
    }

    // Page 2: Landscape spread (1000 x 600) with content on left/right and uniform shadow in center
    {
        let mut ops = Vec::new();
        // Simulated text lines on left page (x: 50..430) and right page (x: 570..950)
        for row in 0..10 {
            let y = 80.0 + (row as f32) * 44.0;
            push_gray_rect(&mut ops, 0.1, 50.0, y, 380.0, 20.0);
            push_gray_rect(&mut ops, 0.1, 570.0, y, 380.0, 20.0);
        }
        // Uniform vertical gutter shadow along x = 480..520 (constant gray vertically -> std-dev ~ 0)
        push_gray_rect(&mut ops, 0.72, 480.0, 0.0, 40.0, 600.0);
        add_page(1000, 600, None, ops);
    }

    // Page 3: Landscape single-page figure (1000 x 600) with dark bars spanning across center
    {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = 90.0 + (row as f32) * 55.0;
            push_gray_rect(&mut ops, 0.05, 80.0, y, 840.0, 22.0);
        }
        add_page(1000, 600, None, ops);
    }

    // Page 4: 90-deg CW rotated spread (MediaBox 600x1000, /Rotate 90 -> display 1000x600)
    // With /Rotate 90, user-space +Y is visual right, so y in 0..500 is visual left
    // and y in 500..1000 is visual right; center gutter is around y = 480..520.
    {
        let mut ops = Vec::new();
        for col in 0..10 {
            let x = 60.0 + (col as f32) * 48.0;
            // Visual left half (y: 50..430)
            push_gray_rect(&mut ops, 0.1, x, 50.0, 22.0, 380.0);
            // Visual right half (y: 570..950)
            push_gray_rect(&mut ops, 0.1, x, 570.0, 22.0, 380.0);
        }
        // Leave y = 480..520 as white gutter
        add_page(600, 1000, Some(90), ops);
    }

    // Page 5: Blank landscape page (1000 x 600)
    {
        add_page(1000, 600, None, Vec::new());
    }

    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Kids" => kid_refs.clone(),
        "Count" => kid_refs.len() as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("save dummy PDF to buffer");
    buf
}

fn assert_rect_approx(actual: PdfRect, expected: PdfRect) {
    let eps = 1e-2;
    assert!(
        (actual.x0 - expected.x0).abs() < eps
            && (actual.y0 - expected.y0).abs() < eps
            && (actual.x1 - expected.x1).abs() < eps
            && (actual.y1 - expected.y1).abs() < eps,
        "rect mismatch: actual={actual:?}, expected={expected:?}"
    );
}

#[test]
fn mixed_pdf_ltr_visual_detection() {
    let pdf_bytes = build_mixed_dummy_pdf();
    let (out_doc, report) = split_pdf_bytes(pdf_bytes, &SplitOptions::default())
        .expect("split_pdf_bytes should succeed");

    assert_eq!(report.input_pages, 5);
    assert_eq!(report.split_count, 2);
    assert_eq!(report.output_pages, 7);

    // Verify per-page classifications
    assert!(matches!(
        report.detections[0].decision,
        SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
    ));
    assert!(matches!(
        report.detections[1].decision,
        SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
    ));
    assert!(matches!(
        report.detections[2].decision,
        SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter { .. })
    ));
    assert!(matches!(
        report.detections[3].decision,
        SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
    ));
    assert!(matches!(
        report.detections[4].decision,
        SplitDecision::KeepSingle(KeepReason::BlankPage { .. })
    ));

    // Verify output page boxes and rotations
    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(out_pages.len(), 7);

    // Out 1: original portrait page 1
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[0]).unwrap(),
        PdfRect::new(0.0, 0.0, 400.0, 600.0),
    );
    // Out 2 & 3: page 2 split LTR (left -> right)
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[1]).unwrap(),
        PdfRect::new(0.0, 0.0, 500.0, 600.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[2]).unwrap(),
        PdfRect::new(500.0, 0.0, 1000.0, 600.0),
    );
    // Out 4: original landscape figure page 3 (kept intact)
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[3]).unwrap(),
        PdfRect::new(0.0, 0.0, 1000.0, 600.0),
    );
    // Out 5 & 6: rotated page 4 split LTR (visual left = y:[0,500] -> visual right = y:[500,1000])
    assert_eq!(
        read_page_rotation(&out_doc, out_pages[4]).unwrap(),
        Rotation::Deg90
    );
    assert_eq!(
        read_page_rotation(&out_doc, out_pages[5]).unwrap(),
        Rotation::Deg90
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[4]).unwrap(),
        PdfRect::new(0.0, 0.0, 600.0, 500.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[5]).unwrap(),
        PdfRect::new(0.0, 500.0, 600.0, 1000.0),
    );
    // Out 7: blank landscape page 5 (kept intact)
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[6]).unwrap(),
        PdfRect::new(0.0, 0.0, 1000.0, 600.0),
    );
}

#[test]
fn mixed_pdf_rtl_and_overlap() {
    let pdf_bytes = build_mixed_dummy_pdf();
    let options = SplitOptions {
        rtl: true,
        overlap: 0.02,
        ..Default::default()
    };
    let (out_doc, report) =
        split_pdf_bytes(pdf_bytes, &options).expect("split_pdf_bytes should succeed");

    assert_eq!(report.output_pages, 7);
    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();

    // Out 2 & 3: page 2 split RTL with 2% overlap (20pt on 1000pt width)
    // Right page first: [480, 0, 1000, 600], then Left page: [0, 0, 520, 600]
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[1]).unwrap(),
        PdfRect::new(480.0, 0.0, 1000.0, 600.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[2]).unwrap(),
        PdfRect::new(0.0, 0.0, 520.0, 600.0),
    );

    // Out 5 & 6: rotated page 4 split RTL with 2% overlap (20pt on 1000pt height)
    // Visual right first: [0, 480, 600, 1000], then visual left: [0, 0, 600, 520]
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[4]).unwrap(),
        PdfRect::new(0.0, 480.0, 600.0, 1000.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[5]).unwrap(),
        PdfRect::new(0.0, 0.0, 600.0, 520.0),
    );
}

#[test]
fn mixed_pdf_no_visual_splits_all_wide_pages() {
    let pdf_bytes = build_mixed_dummy_pdf();
    let options = SplitOptions {
        no_visual: true,
        ..Default::default()
    };
    let (out_doc, report) =
        split_pdf_bytes(pdf_bytes, &options).expect("split_pdf_bytes should succeed");

    // Pages 2, 3, 4, 5 are all wider than ratio 1.2 -> 1 + 2*4 = 9 pages
    assert_eq!(report.input_pages, 5);
    assert_eq!(report.split_count, 4);
    assert_eq!(report.output_pages, 9);
    assert_eq!(out_doc.get_pages().len(), 9);
    assert!(matches!(
        report.detections[2].decision,
        SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)
    ));
}

#[test]
fn file_roundtrip_produces_valid_pdf() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let input_path = dir.path().join("input.pdf");
    let output_path = dir.path().join("output.pdf");

    std::fs::write(&input_path, build_mixed_dummy_pdf()).expect("write input PDF");

    let report =
        split_pdf_file(&input_path, &output_path, &SplitOptions::default()).expect("split file");
    assert_eq!(report.output_pages, 7);

    // Reload saved PDF with both lopdf and hayro to confirm structural validity.
    let saved_bytes = std::fs::read(&output_path).expect("read output PDF");
    let reloaded = Document::load_mem(&saved_bytes).expect("lopdf reload");
    assert_eq!(reloaded.get_pages().len(), 7);

    let hayro_pdf =
        hayro::hayro_syntax::Pdf::new(std::sync::Arc::new(saved_bytes)).expect("hayro reload");
    assert_eq!(hayro_pdf.pages().len(), 7);
}

#[test]
fn rotated_90_figure_crossing_center_is_kept() {
    // Verify hayro renders /Rotate 90 in display orientation (1000x600):
    // bars spanning across user-space Y = 80..920 (visual horizontal center) must prevent splitting.
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let mut ops = Vec::new();
    for col in 0..8 {
        let x = 80.0 + (col as f32) * 55.0;
        push_gray_rect(&mut ops, 0.05, x, 80.0, 22.0, 840.0);
    }
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 1000.into()],
        "Rotate" => 90,
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();

    let (_out_doc, report) = split_pdf_bytes(buf, &SplitOptions::default()).unwrap();
    assert_eq!(report.output_pages, 1);
    assert_eq!(report.split_count, 0);
    assert!(matches!(
        report.detections[0].decision,
        SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter { .. })
    ));
}

#[test]
fn preview_inspection_and_png_rendering_work() {
    let pdf_bytes = build_mixed_dummy_pdf();
    let inspection =
        pdfukei::preview::inspect_pdf_bytes(pdf_bytes.clone(), &SplitOptions::default())
            .expect("inspect_pdf_bytes should succeed");
    assert_eq!(inspection.input_pages, 5);
    assert_eq!(inspection.split_count, 2);
    assert_eq!(inspection.output_pages, 7);
    assert!(!inspection.pages[0].should_split);
    assert!(inspection.pages[1].should_split);

    let preview = pdfukei::preview::render_page_preview_png_bytes(pdf_bytes, 2, 600.0)
        .expect("render_page_preview_png_bytes should succeed");
    assert!(preview.width > 0 && preview.height > 0);
    // Verify PNG signature
    assert_eq!(&preview.png_bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn japanese_vertical_exam_pdf_auto_detects_rtl_and_keeps_answer_sheet() {
    // Build a 3-page Japanese vertical exam PDF (B4 landscape 1031x728):
    // - Pages 1 & 2: vertical-text spreads (tall narrow columns on left/right, wide white center gutter)
    // - Page 3: landscape answer sheet with genkoyoshi grid lines
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    let mut add_page = |ops: Vec<Operation>| {
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 1031.into(), 728.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    // Pages 1 & 2: Vertical Japanese text spreads
    for _ in 0..2 {
        let mut ops = Vec::new();
        // Left page vertical columns (x: 60..440) and right page vertical columns (x: 590..970)
        for col in 0..10 {
            let xl = 70.0 + (col as f32) * 36.0;
            let xr = 600.0 + (col as f32) * 36.0;
            let y_jitter = ((col * 5) % 19) as f32;
            for seg in 0..14 {
                let y = 90.0 + (seg as f32) * 38.0 + y_jitter;
                push_gray_rect(&mut ops, 0.1, xl, y, 12.0, 22.0);
                push_gray_rect(&mut ops, 0.1, xr, y, 12.0, 22.0);
            }
        }
        add_page(ops);
    }

    // Page 3: Answer sheet with genkoyoshi ruled grid (even with a clean center gap)
    {
        let mut ops = Vec::new();
        // 18 thin vertical grid lines across the page (leaving x=505..525 white)
        for i in 0..20 {
            let x = 80.0 + (i as f32) * 45.0;
            if (495.0..=535.0).contains(&x) {
                continue;
            }
            push_gray_rect(&mut ops, 0.45, x, 90.0, 2.0, 540.0);
        }
        // 12 thin horizontal grid lines across the page
        for j in 0..12 {
            let y = 90.0 + (j as f32) * 48.0;
            push_gray_rect(&mut ops, 0.45, 80.0, y, 870.0, 2.0);
        }
        add_page(ops);
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();

    // Default options use DirectionMode::Auto
    let (out_doc, report) = split_pdf_bytes(buf, &SplitOptions::default()).expect("split exam PDF");

    assert_eq!(report.detected_direction, DetectedDirection::VerticalRtl);
    assert!(
        report.effective_rtl,
        "vertical exam PDF must auto-select RTL"
    );
    assert_eq!(report.input_pages, 3);
    assert_eq!(report.split_count, 2);
    assert_eq!(report.output_pages, 5);
    assert!(matches!(
        report.detections[2].decision,
        SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
    ));

    // Verify RTL output order on Page 1: right half [515.5..1031] comes before left half [0..515.5]
    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(out_pages.len(), 5);
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[0]).unwrap(),
        PdfRect::new(515.5, 0.0, 1031.0, 728.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[1]).unwrap(),
        PdfRect::new(0.0, 0.0, 515.5, 728.0),
    );
    // Page 3 (answer sheet) kept intact as final page
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[4]).unwrap(),
        PdfRect::new(0.0, 0.0, 1031.0, 728.0),
    );
}

#[test]
fn per_page_manual_overrides_override_auto_decisions() {
    let pdf_bytes = build_mixed_dummy_pdf();
    let mut overrides = BTreeMap::new();
    // Page 2 is normally split -> force keep
    overrides.insert(2, PageOverride::ForceKeep);
    // Page 3 is normally kept -> force split
    overrides.insert(3, PageOverride::ForceSplit);

    let options = SplitOptions {
        page_overrides: overrides,
        ..Default::default()
    };
    let (out_doc, report) = split_pdf_bytes(pdf_bytes, &options).unwrap();

    assert_eq!(report.input_pages, 5);
    assert_eq!(report.split_count, 2); // Page 3 (manual) + Page 4 (auto)
    assert_eq!(report.output_pages, 7);
    assert!(matches!(
        report.detections[1].decision,
        SplitDecision::KeepSingle(KeepReason::ManualOverride)
    ));
    assert!(matches!(
        report.detections[2].decision,
        SplitDecision::SplitSpread(SplitReason::ManualOverride)
    ));

    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    // Out 2 is Page 2 kept whole [0, 0, 1000, 600]
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[1]).unwrap(),
        PdfRect::new(0.0, 0.0, 1000.0, 600.0),
    );
    // Out 3 & 4 are Page 3 manually split into [0, 0, 500, 600] and [500, 0, 1000, 600]
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[2]).unwrap(),
        PdfRect::new(0.0, 0.0, 500.0, 600.0),
    );
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[3]).unwrap(),
        PdfRect::new(500.0, 0.0, 1000.0, 600.0),
    );
}

#[test]
fn producer_metadata_stamps_pdfukei_version_and_preserves_existing_info() {
    let expected_tag = pdfukei::splitter::pdfukei_producer_tag();

    // Case 1: Input PDF without /Info gets a fresh /Info with /Producer = "pdfukei <version>"
    let (out_doc, _report) =
        split_pdf_bytes(build_mixed_dummy_pdf(), &SplitOptions::default()).unwrap();
    let info_id = out_doc
        .trailer
        .get(b"Info")
        .unwrap()
        .as_reference()
        .unwrap();
    let info_dict = out_doc.get_dictionary(info_id).unwrap();
    let producer = info_dict.get(b"Producer").unwrap().as_str().unwrap();
    assert_eq!(std::str::from_utf8(producer).unwrap(), expected_tag);

    // Case 2: Input PDF with existing /Info preserves Title and appends pdfukei tag to Producer
    let mut base_doc = Document::load_mem(&build_mixed_dummy_pdf()).unwrap();
    let existing_info_id = base_doc.add_object(dictionary! {
        "Title" => Object::string_literal("Exam 2026"),
        "Producer" => Object::string_literal("macOS Quartz PDFContext"),
    });
    base_doc
        .trailer
        .set("Info", Object::Reference(existing_info_id));
    let mut with_info_bytes = Vec::new();
    base_doc.save_to(&mut with_info_bytes).unwrap();

    let (out_doc2, _) = split_pdf_bytes(with_info_bytes, &SplitOptions::default()).unwrap();
    let info_id2 = out_doc2
        .trailer
        .get(b"Info")
        .unwrap()
        .as_reference()
        .unwrap();
    let info_dict2 = out_doc2.get_dictionary(info_id2).unwrap();
    assert_eq!(
        std::str::from_utf8(info_dict2.get(b"Title").unwrap().as_str().unwrap()).unwrap(),
        "Exam 2026"
    );
    assert_eq!(
        std::str::from_utf8(info_dict2.get(b"Producer").unwrap().as_str().unwrap()).unwrap(),
        format!("macOS Quartz PDFContext; {expected_tag}")
    );
}

#[test]
fn drop_blank_pages_drops_blank_half_cover_and_blank_whole_page() {
    // Page 1: Cover spread (1000x600) — left half has cover text, right half is nearly blank
    //         (with small staple marks right along the center spine at x=505..515).
    // Page 2: Completely blank landscape page (1000x600).
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    let mut add_page = |ops: Vec<Operation>| {
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    // Page 1: Left cover + staple marks near center + blank right half
    {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = 100.0 + (row as f32) * 50.0;
            push_gray_rect(&mut ops, 0.1, 80.0, y, 320.0, 22.0);
        }
        // Small staple marks just right of center (inside the 4% center exclusion zone)
        push_gray_rect(&mut ops, 0.1, 508.0, 440.0, 12.0, 26.0);
        push_gray_rect(&mut ops, 0.1, 508.0, 380.0, 12.0, 26.0);
        add_page(ops);
    }

    // Page 2: Blank page
    {
        add_page(Vec::new());
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();

    let options = SplitOptions {
        drop_blank_pages: true,
        ..Default::default()
    };
    let (out_doc, report) = split_pdf_bytes(buf, &options).unwrap();

    assert_eq!(report.input_pages, 2);
    assert_eq!(report.output_pages, 1);
    assert_eq!(report.dropped_count, 2);
    assert!(report.detections[0].right_half_blank);
    assert!(!report.detections[0].left_half_blank);
    assert!(matches!(
        report.detections[0].decision,
        SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { .. })
    ));
    assert!(matches!(
        report.detections[1].decision,
        SplitDecision::DropPage(DropReason::BlankPage { .. })
    ));

    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(out_pages.len(), 1);
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[0]).unwrap(),
        PdfRect::new(0.0, 0.0, 500.0, 600.0),
    );
}

#[test]
fn split_and_inspect_reject_invalid_options_and_all_pages_dropped() {
    let pdf_bytes = build_mixed_dummy_pdf();

    let bad_ratio = SplitOptions {
        ratio: f64::NAN,
        ..Default::default()
    };
    assert!(matches!(
        split_pdf_bytes(pdf_bytes.clone(), &bad_ratio),
        Err(PdfukeiError::InvalidRatio(_))
    ));
    assert!(matches!(
        pdfukei::preview::inspect_pdf_bytes(pdf_bytes.clone(), &bad_ratio),
        Err(PdfukeiError::InvalidRatio(_))
    ));

    let bad_overlap = SplitOptions {
        overlap: 0.5,
        ..Default::default()
    };
    assert!(matches!(
        split_pdf_bytes(pdf_bytes.clone(), &bad_overlap),
        Err(PdfukeiError::InvalidOverlap(_))
    ));

    let bad_gutter = SplitOptions {
        gutter_threshold: -1.0,
        ..Default::default()
    };
    assert!(matches!(
        pdfukei::preview::inspect_pdf_bytes(pdf_bytes.clone(), &bad_gutter),
        Err(PdfukeiError::InvalidGutterThreshold(_))
    ));

    let mut zero_override = SplitOptions::default();
    zero_override
        .page_overrides
        .insert(0, PageOverride::ForceKeep);
    assert!(matches!(
        split_pdf_bytes(pdf_bytes.clone(), &zero_override),
        Err(PdfukeiError::ZeroPageNumber { .. })
    ));

    let mut drop_all = SplitOptions::default();
    for p in 1..=5 {
        drop_all.page_overrides.insert(p, PageOverride::ForceDrop);
    }
    assert!(matches!(
        split_pdf_bytes(pdf_bytes, &drop_all),
        Err(PdfukeiError::AllPagesDropped)
    ));
}

fn doc_contains_stream_bytes(doc: &Document, needle: &[u8]) -> bool {
    doc.objects.values().any(|obj| {
        obj.as_stream().ok().is_some_and(|stream| {
            stream.content.len() >= needle.len()
                && stream
                    .content
                    .windows(needle.len())
                    .any(|window| window == needle)
        })
    })
}

fn build_drop_prune_sample_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let shared_id = doc.add_object(Stream::new(
        dictionary! {},
        b"SHARED_RESOURCE_MARKER".to_vec(),
    ));
    let unique_id = doc.add_object(Stream::new(
        dictionary! {},
        b"UNIQUE_PAGE1_RESOURCE_MARKER".to_vec(),
    ));
    let content1_id = doc.add_object(Stream::new(
        dictionary! {},
        b"P1_UNIQUE_STREAM_MARKER".to_vec(),
    ));
    let content2_id = doc.add_object(Stream::new(
        dictionary! {},
        b"P2_KEEP_STREAM_MARKER".to_vec(),
    ));

    let page1_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
        "Contents" => content1_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "Shared" => shared_id,
                "Unique" => unique_id,
            },
        },
    });
    let page2_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
        "Contents" => content2_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "Shared" => shared_id,
            },
        },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page1_id), Object::Reference(page2_id)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    // An outline entry referencing the dropped page must not keep it alive after pruning.
    let outline_item_id = doc.add_object(dictionary! {
        "Title" => Object::string_literal("Page 1 bookmark"),
        "Parent" => pages_id,
        "Dest" => vec![Object::Reference(page1_id), Object::Name(b"Fit".to_vec())],
    });
    let outlines_id = doc.add_object(dictionary! {
        "Type" => "Outlines",
        "First" => outline_item_id,
        "Last" => outline_item_id,
        "Count" => 1,
    });
    doc.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
            "Outlines" => outlines_id,
        }),
    );

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn prune_dropped_pages_removes_page_and_unreferenced_objects() {
    let pdf_bytes = build_drop_prune_sample_pdf();

    let mut prune_options = SplitOptions {
        prune_dropped_pages: true,
        ..Default::default()
    };
    prune_options
        .page_overrides
        .insert(1, PageOverride::ForceDrop);
    let (mut out_doc, report) = split_pdf_bytes(pdf_bytes.clone(), &prune_options).unwrap();

    assert_eq!(report.output_pages, 1);
    assert_eq!(out_doc.get_pages().len(), 1);
    assert!(
        doc_contains_stream_bytes(&out_doc, b"P2_KEEP_STREAM_MARKER"),
        "kept page content must remain"
    );
    assert!(
        doc_contains_stream_bytes(&out_doc, b"SHARED_RESOURCE_MARKER"),
        "resource shared with a kept page must remain"
    );
    assert!(
        !doc_contains_stream_bytes(&out_doc, b"P1_UNIQUE_STREAM_MARKER"),
        "dropped page content must be removed"
    );
    assert!(
        !doc_contains_stream_bytes(&out_doc, b"UNIQUE_PAGE1_RESOURCE_MARKER"),
        "dropped page-only resource must be removed"
    );
    // Serialized bytes must not contain the dropped page data either.
    let mut saved = Vec::new();
    out_doc.save_to(&mut saved).unwrap();
    assert!(
        !saved
            .windows(b"P1_UNIQUE_STREAM_MARKER".len())
            .any(|w| w == b"P1_UNIQUE_STREAM_MARKER")
    );

    // Without the option, the default output still keeps dropped page objects (backward compatible).
    let mut default_options = SplitOptions::default();
    default_options
        .page_overrides
        .insert(1, PageOverride::ForceDrop);
    let (default_doc, _) = split_pdf_bytes(pdf_bytes, &default_options).unwrap();
    assert!(doc_contains_stream_bytes(
        &default_doc,
        b"P1_UNIQUE_STREAM_MARKER"
    ));
}

#[test]
fn drop_blank_pages_keeps_sparse_cover_half_when_whole_page_stddev_is_low() {
    // Wide 1000x600 page whose left half is blank and right half holds a sparse cover
    // (title blocks + thin notice box so combined page_stddev < 10.0).
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut ops = Vec::new();
    for i in 0..12 {
        let x = 600.0 + (i as f32) * 24.0;
        push_gray_rect(&mut ops, 0.35, x, 430.0, 8.0, 12.0);
    }
    // Thin hollow notice box on right half (x=580..920, y=260..340)
    push_gray_rect(&mut ops, 0.5, 580.0, 260.0, 340.0, 1.5);
    push_gray_rect(&mut ops, 0.5, 580.0, 340.0, 340.0, 1.5);
    push_gray_rect(&mut ops, 0.5, 580.0, 260.0, 1.5, 81.5);
    push_gray_rect(&mut ops, 0.5, 918.5, 260.0, 1.5, 81.5);

    let bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();

    let options = SplitOptions {
        drop_blank_pages: true,
        ..Default::default()
    };
    let (out_doc, report) = split_pdf_bytes(buf, &options).unwrap();
    assert_eq!(report.input_pages, 1);
    assert_eq!(report.output_pages, 1);
    assert!(report.detections[0].left_half_blank);
    assert!(!report.detections[0].right_half_blank);
    assert!(matches!(
        report.detections[0].decision,
        SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank { .. })
    ));

    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(out_pages.len(), 1);
    assert_rect_approx(
        read_page_effective_box(&out_doc, out_pages[0]).unwrap(),
        PdfRect::new(500.0, 0.0, 1000.0, 600.0),
    );
}

fn decompressed_content_stream(doc: &Document, page_id: lopdf::ObjectId) -> Vec<u8> {
    let cid = doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_object(cid)
        .unwrap()
        .as_stream()
        .unwrap()
        .decompressed_content()
        .unwrap()
}

fn build_shifted_gutter_rotated_pdf(rotation: Rotation) -> Vec<u8> {
    // Visual spread is 1000x600 with clean white gutter centered at visual X=470 (462..478)
    // and ink crossing visual X=500 so fixed-center splitting would fail without adaptive gutter.
    let (w, h) = match rotation {
        Rotation::Deg0 | Rotation::Deg180 => (1000i64, 600i64),
        Rotation::Deg90 | Rotation::Deg270 => (600i64, 1000i64),
    };
    let mut ops = Vec::new();
    let visual_rect_to_user = |vx0: f32, vy0: f32, vx1: f32, vy1: f32| -> (f32, f32, f32, f32) {
        match rotation {
            Rotation::Deg0 => (vx0, 600.0 - vy1, vx1 - vx0, vy1 - vy0),
            Rotation::Deg180 => (1000.0 - vx1, vy0, vx1 - vx0, vy1 - vy0),
            Rotation::Deg90 => (600.0 - vy1, vx0, vy1 - vy0, vx1 - vx0),
            Rotation::Deg270 => (vy0, 1000.0 - vx1, vy1 - vy0, vx1 - vx0),
        }
    };
    for row in 0..8 {
        let vy0 = 80.0 + (row as f32) * 56.0;
        let vy1 = vy0 + 22.0;
        for (vx0, vx1) in [(60.0f32, 458.0f32), (482.0f32, 940.0f32)] {
            let (ux, uy, uw, uh) = visual_rect_to_user(vx0, vy0, vx1, vy1);
            push_gray_rect(&mut ops, 0.1, ux, uy, uw, uh);
        }
    }

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
        "Rotate" => rotation.degrees(),
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn adaptive_gutter_handles_all_four_rotations_losslessly() {
    for rot in [
        Rotation::Deg0,
        Rotation::Deg90,
        Rotation::Deg180,
        Rotation::Deg270,
    ] {
        let pdf_bytes = build_shifted_gutter_rotated_pdf(rot);
        let in_doc = Document::load_mem(&pdf_bytes).unwrap();
        let in_stream =
            decompressed_content_stream(&in_doc, *in_doc.get_pages().values().next().unwrap());

        let opts = SplitOptions {
            direction_mode: pdfukei::detector::DirectionMode::Ltr,
            clean: pdfukei::clean::CleanOptions {
                adaptive_gutter: true,
                ..Default::default()
            },
            ..Default::default()
        };

        let (out_doc, report) = split_pdf_bytes(pdf_bytes, &opts).unwrap();
        assert_eq!(report.split_count, 1, "rot={rot:?} must split");
        assert_eq!(report.output_pages, 2, "rot={rot:?}");

        let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
        let left_box = read_page_effective_box(&out_doc, out_pages[0]).unwrap();
        let right_box = read_page_effective_box(&out_doc, out_pages[1]).unwrap();
        let (lw, _) = left_box.display_size(rot);
        let (rw, _) = right_box.display_size(rot);
        assert!(
            (462.0..=478.0).contains(&lw) && (522.0..=538.0).contains(&rw),
            "rot={rot:?}: expected visual left ~470, right ~530; got lw={lw}, rw={rw}"
        );
        assert_eq!(
            decompressed_content_stream(&out_doc, out_pages[0]),
            in_stream
        );
        assert_eq!(
            decompressed_content_stream(&out_doc, out_pages[1]),
            in_stream
        );
    }
}

#[test]
fn default_split_options_remains_deterministic_and_manual_rotate_overrides_auto() {
    let mixed = build_mixed_dummy_pdf();
    let (mut doc1, rep1) = split_pdf_bytes(mixed.clone(), &SplitOptions::default()).unwrap();
    let (mut doc2, rep2) = split_pdf_bytes(mixed, &SplitOptions::default()).unwrap();
    assert_eq!(rep1.output_layout, rep2.output_layout);
    let mut b1 = Vec::new();
    let mut b2 = Vec::new();
    doc1.save_to(&mut b1).unwrap();
    doc2.save_to(&mut b2).unwrap();
    assert_eq!(b1, b2);

    // Build 3-page PDF: all 1000x600 /Rotate 0.
    // With --auto-rotate AND --rotate-pages 2:90, page 2 becomes 0+90=90 sideways
    // and --auto-rotate must NOT undo the manual override back to 0.
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for rot in [0i64, 0, 0] {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = 90.0 + (row as f32) * 52.0;
            push_gray_rect(&mut ops, 0.1, 50.0, y, 380.0, 22.0);
            push_gray_rect(&mut ops, 0.1, 570.0, y, 380.0, 22.0);
        }
        let cid = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let pid = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
            "Rotate" => rot,
            "Contents" => cid,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(pid));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
        }),
    );
    let cid = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cid);
    let mut raw = Vec::new();
    doc.save_to(&mut raw).unwrap();

    let mut opts = SplitOptions::default();
    opts.clean.auto_rotate = true;
    opts.clean.rotate_pages.insert(2, Rotation::Deg90);
    let (out_doc, report) = split_pdf_bytes(raw, &opts).unwrap();
    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(report.output_pages, 5);
    assert_eq!(report.output_layout[2].source_input_page, 2);
    assert_eq!(
        read_page_rotation(&out_doc, out_pages[2]).unwrap(),
        Rotation::Deg90
    );
}

fn push_gray_rect_affine(
    ops: &mut Vec<Operation>,
    gray: f32,
    mat: [f64; 6],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    ops.push(Operation::new("q", vec![]));
    ops.push(Operation::new(
        "cm",
        mat.into_iter().map(Object::Real).collect(),
    ));
    push_gray_rect(ops, gray, x, y, w, h);
    ops.push(Operation::new("Q", vec![]));
}

fn build_layer1_rotated_tilted_page_pdf(rot: Rotation, skew_deg: f64) -> (Vec<u8>, Vec<u8>) {
    use sha2::{Digest, Sha256};

    // Visual page is 600x800 inside a non-zero CropBox shifted by (+10, +20).
    let crop = match rot {
        Rotation::Deg0 | Rotation::Deg180 => PdfRect::new(10.0, 20.0, 610.0, 820.0),
        Rotation::Deg90 | Rotation::Deg270 => PdfRect::new(10.0, 20.0, 810.0, 620.0),
    };
    let (w_disp, h_disp) = (600.0f64, 800.0f64);

    // Map upright display bottom-left (ux, uy) -> PDF user space before /Rotate.
    let upright_to_pdf_user = match rot {
        Rotation::Deg0 => [1.0, 0.0, 0.0, 1.0, crop.x0, crop.y0],
        Rotation::Deg90 => [0.0, 1.0, -1.0, 0.0, crop.x1, crop.y0],
        Rotation::Deg180 => [-1.0, 0.0, 0.0, -1.0, crop.x1, crop.y1],
        Rotation::Deg270 => [0.0, -1.0, 1.0, 0.0, crop.x0, crop.y1],
    };

    // Clockwise tilt of +skew_deg on screen corresponds to -skew_deg CCW in +Y-up space.
    let phi = (-skew_deg).to_radians();
    let (c, s) = (phi.cos(), phi.sin());
    let (cx, cy) = (w_disp * 0.5, h_disp * 0.5);
    let tilt_upright = [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy];

    // Row-vector mul: apply upright tilt first, then map into PDF user space.
    let mul = |m1: [f64; 6], m2: [f64; 6]| -> [f64; 6] {
        [
            m1[0] * m2[0] + m1[1] * m2[2],
            m1[0] * m2[1] + m1[1] * m2[3],
            m1[2] * m2[0] + m1[3] * m2[2],
            m1[2] * m2[1] + m1[3] * m2[3],
            m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
            m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
        ]
    };
    let text_cm = mul(tilt_upright, upright_to_pdf_user);

    // Small compressed Image XObject drawn in middle of page so we verify SHA-256 preservation.
    let img_pixels = vec![60u8; 40 * 40];
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut enc, &img_pixels).unwrap();
    let img_compressed = enc.finish().unwrap();
    let img_sha = Sha256::digest(&img_compressed).to_vec();

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 40,
            "Height" => 40,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        img_compressed,
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);

    let mut ops = Vec::new();
    // 1. Connected 8px U-shaped black scanner border on top/right/bottom in upright space.
    push_gray_rect_affine(&mut ops, 0.0, upright_to_pdf_user, 0.0, 792.0, 600.0, 8.0);
    push_gray_rect_affine(&mut ops, 0.0, upright_to_pdf_user, 0.0, 0.0, 600.0, 8.0);
    push_gray_rect_affine(&mut ops, 0.0, upright_to_pdf_user, 592.0, 0.0, 8.0, 800.0);

    // 2. Tilted horizontal prose bars inside [90..510, 120..680].
    for row in 0..16 {
        let y = 120.0 + (row as f32) * 34.0;
        for col in 0..6 {
            let x = 90.0 + (col as f32) * 68.0;
            push_gray_rect_affine(&mut ops, 0.08, text_cm, x, y, 52.0, 12.0);
        }
    }

    // 3. Draw Image XObject /Im0 in lower body.
    let img_cm = mul([40.0, 0.0, 0.0, 40.0, 120.0, 140.0], text_cm);
    ops.push(Operation::new("q", vec![]));
    ops.push(Operation::new(
        "cm",
        img_cm.into_iter().map(Object::Real).collect(),
    ));
    ops.push(Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]));
    ops.push(Operation::new("Q", vec![]));

    let bytes = Content { operations: ops }.encode().unwrap();
    let cid = doc.add_object(Stream::new(dictionary! {}, bytes));
    let pid = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), (crop.x1 + 20.0).into(), (crop.y1 + 20.0).into()],
        "CropBox" => vec![crop.x0.into(), crop.y0.into(), crop.x1.into(), crop.y1.into()],
        "Rotate" => rot.degrees(),
        "Contents" => cid,
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "Im0" => Object::Reference(img_id),
            },
        },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(pid)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut raw = Vec::new();
    doc.save_to(&mut raw).unwrap();
    (raw, img_sha)
}

#[test]
fn layer1_clean_preserves_image_sha256_straightens_skew_clips_border_and_aligns_ocr_text() {
    use sha2::{Digest, Sha256};

    for (rot, skew) in [
        (Rotation::Deg0, 1.75),
        (Rotation::Deg90, -2.30),
        (Rotation::Deg180, 1.75),
        (Rotation::Deg270, -2.30),
    ] {
        let (raw, expected_sha) = build_layer1_rotated_tilted_page_pdf(rot, skew);
        let opts = SplitOptions {
            no_split: true,
            clean: pdfukei::clean::CleanOptions {
                deskew: true,
                crop_border: true,
                unify_margins: true,
                ..Default::default()
            },
            ..Default::default()
        };

        let (mut out_doc, report) = split_pdf_bytes(raw, &opts).unwrap();
        let clean_rep = report.clean.as_ref().unwrap();
        assert!(clean_rep.summary.layer1_enabled);
        assert!(
            (clean_rep.summary.pages[0].skew_deg - skew).abs() <= 0.20,
            "rot={rot:?}: expected ~{skew}, got {}",
            clean_rep.summary.pages[0].skew_deg
        );
        assert_eq!(report.output_layout[0].rotation, Rotation::Deg0);

        // Verify Im0 Image XObject inside Form XObject retains exact SHA-256.
        let out_pid = *out_doc.get_pages().values().next().unwrap();
        let p_dict = out_doc.get_dictionary(out_pid).unwrap();
        let p0_id = p_dict
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"P0")
            .unwrap()
            .as_reference()
            .unwrap();
        let p0_stream = out_doc.get_object(p0_id).unwrap().as_stream().unwrap();
        let im0_id = match p0_stream.dict.get(b"Resources").unwrap() {
            Object::Reference(id) => out_doc.get_dictionary(*id).unwrap(),
            Object::Dictionary(d) => d,
            other => panic!("unexpected form resources: {other:?}"),
        }
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Im0")
        .unwrap()
        .as_reference()
        .unwrap();
        let im0 = out_doc.get_object(im0_id).unwrap().as_stream().unwrap();
        assert_eq!(Sha256::digest(&im0.content).to_vec(), expected_sha);

        // Verify transparent OCR text layer embeds cleanly onto cleaned page & extracts back.
        let rendered = pdfukei::ocr::render::render_split_document_pages(
            &mut out_doc,
            &report.output_layout,
            150.0,
        )
        .unwrap();
        assert_eq!(rendered.len(), 1);
        let rgb = rendered[0].image.to_rgb8();
        // Outer edge rows/cols must be clean white after border clipping (no black U-border left).
        let (rw, rh) = (rgb.width() as usize, rgb.height() as usize);
        let top_min_luma = (0..rw)
            .map(|x| rgb.get_pixel(x as u32, 1).0[0])
            .min()
            .unwrap();
        let right_min_luma = (0..rh)
            .map(|y| rgb.get_pixel((rw - 2) as u32, y as u32).0[0])
            .min()
            .unwrap();
        assert!(
            top_min_luma >= 245 && right_min_luma >= 245,
            "rot={rot:?}: expected white outer border after crop, top={top_min_luma}, right={right_min_luma}"
        );

        let gray: Vec<f64> = rgb
            .pixels()
            .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
            .collect();
        let residual = pdfukei::clean::detect_skew_deg(&gray, rw, rh);
        assert!(
            residual.abs() < 0.20,
            "rot={rot:?}: residual skew after clean = {residual}"
        );

        let quad = [
            [100.0, 100.0],
            [300.0, 100.0],
            [300.0, 130.0],
            [100.0, 130.0],
        ];
        let fake_ocr = vec![pdfukei::ocr::OcrPageResult {
            output_page_number: 1,
            source_input_page: 1,
            image_width_px: rendered[0].width_px,
            image_height_px: rendered[0].height_px,
            crop_box: report.output_layout[0].crop_box,
            rotation_degrees: 0,
            vertical_layout: false,
            lines: vec![pdfukei::ocr::OcrTextLine {
                text: "令和6年".to_string(),
                confidence: 0.99,
                quad,
                polygon: quad.to_vec(),
                vertical: false,
            }],
        }];
        pdfukei::pdf_text::embed_transparent_text_layer(
            &mut out_doc,
            &report.output_layout,
            &fake_ocr,
            pdfukei::pdf_text::TextEmbedMode::KeepExisting,
        )
        .unwrap();
        let extracted = pdfukei::pdf_text::extract_document_text(&out_doc);
        assert!(extracted[0].contains("令和"), "extracted={extracted:?}");
    }
}

#[test]
fn layer1_clean_skips_annots_and_protects_answer_sheet_and_runs_after_redact_hidden() {
    // 1. Page 1 with /Annots + Page 2 edge-touching answer sheet grid.
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![50.into(), 50.into(), 80.into(), 80.into()],
    });
    let mut ops1 = Vec::new();
    push_gray_rect(&mut ops1, 0.1, 80.0, 100.0, 400.0, 500.0);
    let cid1 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops1 }.encode().unwrap(),
    ));
    let p1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => cid1,
        "Resources" => dictionary! {},
        "Annots" => vec![Object::Reference(annot_id)],
    });

    // Page 2: answer sheet outer frame touching page borders + full interior grid.
    let mut ops2 = Vec::new();
    push_gray_rect(&mut ops2, 0.1, 0.0, 0.0, 600.0, 4.0);
    push_gray_rect(&mut ops2, 0.1, 0.0, 796.0, 600.0, 4.0);
    push_gray_rect(&mut ops2, 0.1, 0.0, 0.0, 4.0, 800.0);
    push_gray_rect(&mut ops2, 0.1, 596.0, 0.0, 4.0, 800.0);
    for col in 1..6 {
        let x = (col as f32) * 100.0;
        push_gray_rect(&mut ops2, 0.1, x, 0.0, 3.0, 800.0);
    }
    for row in 1..8 {
        let y = (row as f32) * 100.0;
        push_gray_rect(&mut ops2, 0.1, 0.0, y, 600.0, 3.0);
    }
    let cid2 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops2 }.encode().unwrap(),
    ));
    let p2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => cid2,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut raw = Vec::new();
    doc.save_to(&mut raw).unwrap();

    let opts = SplitOptions {
        no_split: true,
        clean: pdfukei::clean::CleanOptions {
            deskew: true,
            crop_border: true,
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (out_doc, rep) = split_pdf_bytes(raw, &opts).unwrap();
    let clean = rep.clean.unwrap();
    assert!(!clean.warnings.is_empty());
    assert_eq!(
        clean.summary.pages[0].skipped_reason,
        Some(pdfukei::clean::CleanSkipReason::Annotations)
    );
    // Page 1 retains /Annots untouched.
    let out_p1 = *out_doc.get_pages().values().next().unwrap();
    assert!(out_doc.get_dictionary(out_p1).unwrap().has(b"Annots"));
    // Page 2 answer sheet outer frame preserved (content box spans >= 95% width & height).
    let cb2 = clean.summary.pages[1].content_box.unwrap();
    assert!(
        cb2[2] - cb2[0] >= 0.95 && cb2[3] - cb2[1] >= 0.95,
        "cb2={cb2:?}"
    );

    // 2. --redact-hidden + --clean runs redaction BEFORE Form XObject composition.
    let rw = 200usize;
    let rh = 100usize;
    let mut spread_px = vec![255u8; rw * rh];
    for y in 15..85 {
        for x in 20..80 {
            spread_px[y * rw + x] = 20;
        }
        for x in 120..180 {
            spread_px[y * rw + x] = 20;
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut enc, &spread_px).unwrap();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => rw as i64,
            "Height" => rh as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        enc.finish().unwrap(),
    );
    img_stream.allows_compression = false;

    let mut rdoc = Document::with_version("1.5");
    let rpages_id = rdoc.new_object_id();
    let rimg_id = rdoc.add_object(img_stream);
    let rops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                1000.into(),
                0.into(),
                0.into(),
                600.into(),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let rcid = rdoc.add_object(Stream::new(
        dictionary! {},
        Content { operations: rops }.encode().unwrap(),
    ));
    let rpid = rdoc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => rpages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
        "Contents" => rcid,
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "Im0" => Object::Reference(rimg_id),
            },
        },
    });
    rdoc.objects.insert(
        rpages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(rpid)],
            "Count" => 1,
        }),
    );
    let rcat = rdoc.add_object(dictionary! { "Type" => "Catalog", "Pages" => rpages_id });
    rdoc.trailer.set("Root", rcat);
    let mut rbuf = Vec::new();
    rdoc.save_to(&mut rbuf).unwrap();

    let mut overrides = BTreeMap::new();
    overrides.insert(1, PageOverride::ForceLeftOnly);
    let ropts = SplitOptions {
        no_visual: true,
        redact_hidden: true,
        page_overrides: overrides,
        clean: pdfukei::clean::CleanOptions {
            deskew: true,
            crop_border: true,
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (redacted_clean_doc, _rep) = split_pdf_bytes(rbuf, &ropts).unwrap();
    let out_page = *redacted_clean_doc.get_pages().values().next().unwrap();
    let p0_id = redacted_clean_doc
        .get_dictionary(out_page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"P0")
        .unwrap()
        .as_reference()
        .unwrap();
    let p0_stream = redacted_clean_doc
        .get_object(p0_id)
        .unwrap()
        .as_stream()
        .unwrap();
    let im0_id = match p0_stream.dict.get(b"Resources").unwrap() {
        Object::Reference(id) => redacted_clean_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected form resources: {other:?}"),
    }
    .get(b"XObject")
    .unwrap()
    .as_dict()
    .unwrap()
    .get(b"Im0")
    .unwrap()
    .as_reference()
    .unwrap();
    let im0_stream = redacted_clean_doc
        .get_object(im0_id)
        .unwrap()
        .as_stream()
        .unwrap();
    let im0_w = im0_stream.dict.get(b"Width").unwrap().as_i64().unwrap();
    let decompressed = im0_stream.decompressed_content().unwrap();
    // Redact physically crops lossless Flate images to the kept half (200px -> 100px wide)
    // BEFORE Step 3 Form XObject wrapping, and prunes the original 200px image object.
    assert_eq!(im0_w, 100);
    assert_eq!(decompressed.len(), 100 * rh);
    let has_uncropped_200px_img = redacted_clean_doc.objects.values().any(|obj| {
        obj.as_stream().is_ok_and(|s| {
            s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
                && s.dict.get(b"Width").and_then(Object::as_i64).ok() == Some(200)
        })
    });
    assert!(
        !has_uncropped_200px_img,
        "original unredacted 200px image must not survive in output document"
    );
}
