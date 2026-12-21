//! PBI-04: Layer 1 geometry parity between vector composition and post-dewarp raster paths.

use std::collections::BTreeMap;

use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::clean::{CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanOverride};
use pdfukei::preview::render_cleaned_page_preview_png;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

const PAGE_W: f64 = 300.0;
const PAGE_H: f64 = 400.0;

fn two_page_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = b"q 0.85 g 0 0 300 400 re f Q\nq 0 0 0 rg 30 80 240 240 re f Q\n".to_vec();
    let mut kids = Vec::new();
    for _ in 0..2 {
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.clone()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), PAGE_W.into(), PAGE_H.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }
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
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn content_box() -> NormalizedRect {
    NormalizedRect {
        x0: 0.1,
        y0: 0.2,
        x1: 0.9,
        y1: 0.8,
    }
}

fn opts_for(margin_mode: MarginMode, unify_margins: bool) -> SplitOptions {
    let mut page_overrides = BTreeMap::new();
    // Page 1 stays on the vector Form XObject path.
    page_overrides.insert(
        1,
        PageCleanOverride {
            content_box: Some(content_box()),
            ..Default::default()
        },
    );
    // Page 2 runs Layer 1 in the post-dewarp RGB raster path with an identity mesh.
    page_overrides.insert(
        2,
        PageCleanOverride {
            content_box: Some(content_box()),
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    SplitOptions {
        no_split: true,
        clean: CleanOptions {
            margin_mode,
            unify_margins,
            dpi: 72.0,
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn layout_size(report: &pdfukei::splitter::SplitReport, idx: usize) -> (f64, f64) {
    let layout = &report.output_layout[idx];
    layout.crop_box.display_size(layout.rotation)
}

#[test]
fn vector_and_post_dewarp_raster_match_planned_dimensions_for_all_modes() {
    let cases = [
        ("trim", opts_for(MarginMode::Trim, false), (240.0, 240.0)),
        (
            "keep-size-single-kept",
            opts_for(MarginMode::KeepSize, true),
            (PAGE_W, PAGE_H),
        ),
        ("a4", opts_for(MarginMode::A4, true), (595.0, 842.0)),
        ("b5", opts_for(MarginMode::B5, true), (516.0, 729.0)),
        (
            "clip-only-keep-size",
            opts_for(MarginMode::KeepSize, false),
            (PAGE_W, PAGE_H),
        ),
    ];

    for (label, opts, expected) in cases {
        let (out, report) = split_pdf_bytes(two_page_pdf(), &opts).unwrap();
        let clean = report.clean.as_ref().expect("clean report");
        assert_eq!(
            clean.summary.pages[1].dewarp_status,
            Some(pdfukei::clean::DewarpStatus::Applied),
            "{label}: page 2 must take the post-dewarp raster path"
        );
        for (idx, page) in clean.summary.pages.iter().take(2).enumerate() {
            let (w, h) = layout_size(&report, idx);
            assert!(
                (w - expected.0).abs() < 0.05 && (h - expected.1).abs() < 0.05,
                "{label}: page {} expected {expected:?}, got ({w}, {h})",
                idx + 1
            );
            let box_rect = page.content_box.expect("content box");
            assert!(
                (box_rect[0] - content_box().x0).abs() < 1e-6
                    && (box_rect[1] - content_box().y0).abs() < 1e-6
                    && (box_rect[2] - content_box().x1).abs() < 1e-6
                    && (box_rect[3] - content_box().y1).abs() < 1e-6,
                "{label}: page {} content box changed: {box_rect:?}",
                idx + 1
            );
        }
        assert_eq!(out.get_pages().len(), 2);
    }
}

#[test]
fn vector_and_post_dewarp_raster_previews_match_layout_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("parity.pdf");
    std::fs::write(&input, two_page_pdf()).unwrap();
    let opts = opts_for(MarginMode::A4, true);
    let (_out, report) = split_pdf_bytes(std::fs::read(&input).unwrap(), &opts).unwrap();
    for page in 1..=2 {
        let preview = render_cleaned_page_preview_png(&input, page, &opts, 300.0).unwrap();
        let (w, h) = layout_size(&report, page - 1);
        let preview_ratio = f64::from(preview.width) / f64::from(preview.height);
        let layout_ratio = w / h;
        assert!(
            (preview_ratio - layout_ratio).abs() < 0.02,
            "page {page}: preview ratio {preview_ratio} vs layout ratio {layout_ratio}"
        );
    }
}
