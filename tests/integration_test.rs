use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::detector::{KeepReason, SplitDecision, SplitReason};
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::splitter::{
    SplitOptions, read_page_effective_box, read_page_rotation, split_pdf_bytes, split_pdf_file,
};

/// Helper to push a filled grayscale rectangle (`gray g x y w h re f`) into PDF operations.
fn push_gray_rect(ops: &mut Vec<Operation>, gray: f32, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Operation::new("g", vec![Object::Real(gray)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(x),
            Object::Real(y),
            Object::Real(w),
            Object::Real(h),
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
    let (out_doc, report) = split_pdf_bytes(pdf_bytes, SplitOptions::default())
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
        split_pdf_bytes(pdf_bytes, options).expect("split_pdf_bytes should succeed");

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
        split_pdf_bytes(pdf_bytes, options).expect("split_pdf_bytes should succeed");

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
        split_pdf_file(&input_path, &output_path, SplitOptions::default()).expect("split file");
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

    let (_out_doc, report) = split_pdf_bytes(buf, SplitOptions::default()).unwrap();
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
        pdfukei::preview::inspect_pdf_bytes(pdf_bytes.clone(), SplitOptions::default())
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
