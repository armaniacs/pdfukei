//! Regression tests: default `keep-size` margin unification must not resize
//! single-page keeps (e.g. answer-sheet pages) to the split-half canvas.

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::splitter::{SplitOptions, read_page_effective_box, split_pdf_bytes};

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

/// Page 1: 1100x700 landscape spread with uniform center gutter (splits into 550x700 halves).
/// Page 2: single-page keep whose display size is 600x900 (portrait via `/Rotate 270`
/// on a 900x600 raw page), different from the split-half canvas.
fn build_spread_plus_single_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    // Page 1: landscape spread.
    let mut ops1 = Vec::new();
    for row in 0..10 {
        let y = 80.0 + (row as f32) * 52.0;
        push_gray_rect(&mut ops1, 0.1, 50.0, y, 430.0, 24.0);
        push_gray_rect(&mut ops1, 0.1, 620.0, y, 430.0, 24.0);
    }
    push_gray_rect(&mut ops1, 0.72, 530.0, 0.0, 40.0, 700.0);
    let c1 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops1 }.encode().unwrap(),
    ));
    let p1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1100.into(), 700.into()],
        "Contents" => c1,
        "Resources" => dictionary! {},
    });
    kids.push(Object::Reference(p1));

    // Page 2: single kept portrait page via /Rotate 270 (raw 900x600 -> display 600x900).
    let mut ops2 = Vec::new();
    push_gray_rect(&mut ops2, 0.15, 80.0, 80.0, 740.0, 440.0);
    let c2 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops2 }.encode().unwrap(),
    ));
    let p2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 900.into(), 600.into()],
        "Rotate" => 270,
        "Contents" => c2,
        "Resources" => dictionary! {},
    });
    kids.push(Object::Reference(p2));

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn assert_size(layout: &pdfukei::splitter::OutputPageLayout, w: f64, h: f64) {
    assert!(
        (layout.crop_box.width() - w).abs() < 0.05 && (layout.crop_box.height() - h).abs() < 0.05,
        "expected {w}x{h}, got {:?} (layout={:?})",
        layout.crop_box,
        layout
    );
}

#[test]
fn keep_size_unification_preserves_single_kept_page_size_but_aligns_split_halves() {
    let input = build_spread_plus_single_pdf();
    let opts = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (doc, report) = split_pdf_bytes(input.clone(), &opts).unwrap();
    assert_eq!(report.output_pages, 3);
    // Split halves align to the median split-half canvas (550x700).
    assert_eq!(report.output_layout[0].rotation, Rotation::Deg0);
    assert_eq!(report.output_layout[1].rotation, Rotation::Deg0);
    assert_size(&report.output_layout[0], 550.0, 700.0);
    assert_size(&report.output_layout[1], 550.0, 700.0);
    // Single kept page keeps its own display size (600x900), not the 550x700 canvas.
    assert_eq!(report.output_layout[2].rotation, Rotation::Deg0);
    assert_size(&report.output_layout[2], 600.0, 900.0);

    let page_ids: Vec<_> = doc.get_pages().into_values().collect();
    let last_box = read_page_effective_box(&doc, page_ids[2]).unwrap();
    assert_eq!(last_box, PdfRect::new(0.0, 0.0, 600.0, 900.0));

    // Explicit margin modes still apply to every page (existing A4 contract).
    let opts_a4 = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            unify_margins: true,
            margin_mode: pdfukei::clean::MarginMode::A4,
            ..Default::default()
        },
        ..Default::default()
    };
    let (_doc_a4, report_a4) = split_pdf_bytes(input, &opts_a4).unwrap();
    assert_size(&report_a4.output_layout[2], 595.0, 842.0);
}

#[test]
fn cleaned_preview_also_preserves_single_kept_page_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    std::fs::write(&input, build_spread_plus_single_pdf()).unwrap();
    let opts = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let preview =
        pdfukei::preview::render_cleaned_page_preview_png(&input, 3, &opts, 600.0).unwrap();
    assert!(preview.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    // Aspect ratio must be the single page's 600/900, not the unified 550/700 canvas.
    let ratio = f64::from(preview.width) / f64::from(preview.height);
    assert!(
        (ratio - 600.0 / 900.0).abs() < 0.02,
        "expected single-page aspect 0.667, got {ratio} ({}x{})",
        preview.width,
        preview.height
    );
}

fn build_mixed_skipped_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    // Page 1: 1100x700 spread with center gutter (forced split -> 550x700 halves).
    let mut ops1 = Vec::new();
    for row in 0..10 {
        let y = 80.0 + (row as f32) * 52.0;
        push_gray_rect(&mut ops1, 0.1, 50.0, y, 430.0, 24.0);
        push_gray_rect(&mut ops1, 0.1, 620.0, y, 430.0, 24.0);
    }
    push_gray_rect(&mut ops1, 0.72, 530.0, 0.0, 40.0, 700.0);
    let c1 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops1 }.encode().unwrap(),
    ));
    let p1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1100.into(), 700.into()],
        "Contents" => c1,
        "Resources" => dictionary! {},
    });
    kids.push(Object::Reference(p1));

    // Page 2: extreme portrait page with annotations (Layer 1 skipped).
    let c2 = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: vec![
                Operation::new("g", vec![Object::Real(0.8)]),
                Operation::new("re", vec![0.into(), 0.into(), 2000.into(), 3000.into()]),
                Operation::new("f", vec![]),
            ],
        }
        .encode()
        .unwrap(),
    ));
    let p2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 2000.into(), 3000.into()],
        "Contents" => c2,
        "Annots" => vec![Object::Dictionary(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Text",
            "Rect" => vec![10.into(), 10.into(), 30.into(), 30.into()],
        })],
        "Resources" => dictionary! {},
    });
    kids.push(Object::Reference(p2));

    // Page 3: extreme portrait page skipped via --no-clean-pages override.
    let c3 = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: vec![
                Operation::new("g", vec![Object::Real(0.8)]),
                Operation::new("re", vec![0.into(), 0.into(), 2000.into(), 3000.into()]),
                Operation::new("f", vec![]),
            ],
        }
        .encode()
        .unwrap(),
    ));
    let p3 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 2000.into(), 3000.into()],
        "Contents" => c3,
        "Resources" => dictionary! {},
    });
    kids.push(Object::Reference(p3));

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 3,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn margin_median_excludes_skipped_annots_and_no_clean_pages() {
    let input = build_mixed_skipped_pdf();
    let mut opts = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    };
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceSplit);
    opts.clean.page_overrides.insert(
        4,
        pdfukei::clean::PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );
    let (_doc, report) = split_pdf_bytes(input.clone(), &opts).unwrap();
    assert_eq!(report.output_pages, 4);
    assert_size(&report.output_layout[0], 550.0, 700.0);
    assert_size(&report.output_layout[1], 550.0, 700.0);
    // Skipped pages keep their original 2000x3000 size instead of being pulled
    // into the 550x700 keep-size median.
    assert_size(&report.output_layout[2], 2000.0, 3000.0);
    assert_size(&report.output_layout[3], 2000.0, 3000.0);
    let clean = report.clean.expect("clean report");
    assert_eq!(
        clean.summary.pages[2].skipped_reason,
        Some(pdfukei::clean::CleanSkipReason::Annotations)
    );
    assert_eq!(
        clean.summary.pages[3].skipped_reason,
        Some(pdfukei::clean::CleanSkipReason::UserOverride)
    );

    // The preview must compute the same unified canvas as the full run.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed-skipped.pdf");
    std::fs::write(&path, input).unwrap();
    let preview =
        pdfukei::preview::render_cleaned_page_preview_png(&path, 1, &opts, 600.0).unwrap();
    let ratio = f64::from(preview.width) / f64::from(preview.height);
    let expected = 550.0 / 700.0;
    assert!(
        (ratio - expected).abs() < 0.02,
        "preview canvas must match 550x700, got ratio {ratio} ({}x{})",
        preview.width,
        preview.height
    );
}
