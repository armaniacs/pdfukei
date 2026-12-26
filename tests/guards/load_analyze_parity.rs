//! Parity / golden pins for the load → analyze pipeline unification.
//!
//! These tests were written BEFORE the `load_and_analyze` extraction and must
//! keep passing unchanged after it (byte-identical split behaviour).

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::preview::{inspect_pdf_bytes, inspect_pdf_bytes_with_text_layer};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn push_gray_rect(ops: &mut Vec<Operation>, gray: f64, x: f64, y: f64, w: f64, h: f64) {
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

/// Stable FNV-1a 64 digest (no extra deps; `std` hashers are randomly seeded).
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

/// Two-page document: portrait single page + landscape spread with white gutter.
fn build_parity_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    let mut add_page = |w: i64, h: i64, ops: Vec<Operation>| {
        let content_bytes = Content { operations: ops }
            .encode()
            .expect("encode content");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    // Page 1: portrait single page (400x600).
    {
        let mut ops = Vec::new();
        push_gray_rect(&mut ops, 0.1, 40.0, 100.0, 320.0, 400.0);
        add_page(400, 600, ops);
    }

    // Page 2: landscape spread (1000x600) with side content and white center gutter.
    {
        let mut ops = Vec::new();
        for row in 0..10 {
            let y = 80.0 + (row as f64) * 44.0;
            push_gray_rect(&mut ops, 0.1, 50.0, y, 380.0, 20.0);
            push_gray_rect(&mut ops, 0.1, 570.0, y, 380.0, 20.0);
        }
        add_page(1000, 600, ops);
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
    doc.save_to(&mut buf).expect("save parity PDF to buffer");
    buf
}

/// Single portrait page whose `MediaBox` lives only on the `/Pages` node
/// (exercises the inheritable-attribute path of `resolve_page_info`).
fn build_inherited_mediabox_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let mut ops = Vec::new();
    push_gray_rect(&mut ops, 0.1, 40.0, 100.0, 320.0, 400.0);
    let content_bytes = Content { operations: ops }
        .encode()
        .expect("encode content");
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("save inherited PDF to buffer");
    buf
}

/// Page with neither `CropBox` nor `MediaBox` anywhere (page or ancestors).
fn build_missing_box_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let content_bytes = Content {
        operations: Vec::new(),
    }
    .encode()
    .expect("encode content");
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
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
    doc.save_to(&mut buf).expect("save broken PDF to buffer");
    buf
}

fn split_output_bytes(pdf: &[u8], options: &SplitOptions) -> Vec<u8> {
    let (mut doc, _) = split_pdf_bytes(pdf.to_vec(), options).expect("split should succeed");
    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize split output");
    buf
}

/// Scenario 1: dry-run page decisions always match real-split decisions.
#[test]
fn dry_run_and_split_decisions_agree() {
    let pdf = build_parity_pdf();
    let options = SplitOptions::default();

    let inspection = inspect_pdf_bytes(pdf.clone(), &options).expect("inspect should succeed");
    let (_, report) = split_pdf_bytes(pdf, &options).expect("split should succeed");

    assert_eq!(inspection.input_pages, report.input_pages);
    assert_eq!(inspection.split_count, report.split_count);
    assert_eq!(inspection.dropped_count, report.dropped_count);
    assert_eq!(inspection.output_pages, report.output_pages);
    assert_eq!(inspection.effective_rtl, report.effective_rtl);
    assert_eq!(inspection.pages.len(), report.detections.len());

    for (page, detection) in inspection.pages.iter().zip(report.detections.iter()) {
        assert_eq!(
            page.action,
            detection.decision.action_code(),
            "page {} action mismatch",
            page.page_number
        );
        assert_eq!(
            page.should_split,
            detection.decision.should_split(),
            "page {} should_split mismatch",
            page.page_number
        );
    }

    // The mixed document must actually exercise both paths.
    assert_eq!(inspection.pages[0].action, "keep");
    assert_eq!(inspection.pages[1].action, "split");
}

/// Golden pin: representative split output bytes must stay identical.
#[test]
fn representative_split_output_bytes_are_pinned() {
    let pdf = build_parity_pdf();
    let out = split_output_bytes(&pdf, &SplitOptions::default());
    assert!(!out.is_empty(), "split output must not be empty");
    assert_eq!(
        fnv1a64(&out),
        GOLDEN_PARITY_PDF_FNV1A64,
        "split output bytes changed; refactor must stay byte-identical"
    );
}

/// Scenario 2: inherited attributes resolve identically for split and preview,
/// and the split output materializes the inherited `MediaBox` onto the page.
#[test]
fn inherited_mediabox_resolves_identically_in_split_and_preview() {
    let pdf = build_inherited_mediabox_pdf();
    let options = SplitOptions::default();

    let inspection = inspect_pdf_bytes(pdf.clone(), &options).expect("inspect should succeed");
    let (out_doc, report) = split_pdf_bytes(pdf, &options).expect("split should succeed");

    assert_eq!(inspection.input_pages, 1);
    assert_eq!(report.input_pages, 1);
    assert_eq!(
        inspection.pages[0].action,
        report.detections[0].decision.action_code()
    );

    for (_, page_id) in out_doc.get_pages() {
        let dict = out_doc.get_dictionary(page_id).expect("output page dict");
        assert!(
            dict.has(b"MediaBox"),
            "inherited MediaBox must be materialized onto the output page"
        );
    }
}

/// Scenario 3: page-info failures share one error classification and message.
#[test]
fn page_box_failure_classification_matches_between_split_and_preview() {
    let pdf = build_missing_box_pdf();
    let options = SplitOptions::default();

    let split_err = split_pdf_bytes(pdf.clone(), &options).expect_err("split must fail");
    let preview_err = inspect_pdf_bytes(pdf, &options).expect_err("preview must fail");

    assert_eq!(
        format!("{split_err}"),
        format!("{preview_err}"),
        "split and preview must fail with the same message"
    );
    assert!(
        format!("{split_err}").contains("Failed to read page box on page 1"),
        "unexpected error message: {split_err}"
    );
}

// Recorded from the pre-refactor implementation; update only with a deliberate
// golden change, never as part of a behaviour-preserving refactor.
// The /Producer stamp embeds the crate version ("pdfukei 0.10.1"), so the pin moves on every version bump.
const GOLDEN_PARITY_PDF_FNV1A64: u64 = 18189909751667670163;

fn build_partial_image_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let rgb = vec![128u8; 4 * 4 * 3];
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 4,
            "Height" => 4,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        },
        rgb,
    );
    let _ = image.compress();
    let img_id = doc.add_object(image);
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Real(200.0),
                0.into(),
                0.into(),
                Object::Real(600.0),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let content = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
        },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn layer2_redact_preview_skips_redundant_redaction_and_matches_split() {
    let pdf = build_partial_image_pdf();
    let mut opts = SplitOptions {
        redact_hidden: true,
        clean: pdfukei::clean::CleanOptions {
            whiten: true,
            dpi: 72.0,
            ..Default::default()
        },
        ..Default::default()
    };
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceLeftOnly);
    let (doc, report) = split_pdf_bytes(pdf.clone(), &opts).expect("split succeeds");
    assert_eq!(report.output_pages, 1);
    assert_eq!(doc.get_pages().len(), report.output_pages);
    let preview = inspect_pdf_bytes_with_text_layer(pdf, &opts).expect("inspect succeeds");
    let text_layer = preview
        .text_layer
        .expect("layer2 replacement must not turn preview text-layer summary into None");
    assert_eq!(text_layer.total_output_pages, report.output_pages);
}

/// `--ink-strength` without `--darken-ink` must not alter existing Layer 2 output bytes.
#[test]
fn ink_strength_without_darken_ink_keeps_whiten_output_bytes() {
    let pdf = build_partial_image_pdf();
    let base = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            whiten: true,
            dpi: 72.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut with_ink = base.clone();
    with_ink.clean.ink_strength = 0.9;

    let output_bytes = |options: &SplitOptions| {
        let (mut doc, _) = split_pdf_bytes(pdf.clone(), options).expect("split succeeds");
        let mut out = Vec::new();
        doc.save_to(&mut out).expect("serialize output");
        out
    };
    assert_eq!(
        output_bytes(&base),
        output_bytes(&with_ink),
        "--ink-strength without --darken-ink must keep --whiten output byte-identical"
    );
}
