//! PBI-01: per-page cleanup decision parity across split, preview summary, and Step 2 redaction.

use std::collections::BTreeMap;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::clean::{CleanOptions, CleanSkipReason, PageCleanModeOverride, PageCleanOverride};
use pdfukei::detector::PageOverride;
use pdfukei::preview::inspect_pdf_bytes_with_text_layer;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

const PX_W: usize = 240;
const PX_H: usize = 160;

fn image_page_doc() -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for _ in 0..4 {
        let rgb = vec![220u8; PX_W * PX_H * 3];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        std::io::Write::write_all(&mut enc, &rgb).unwrap();
        let compressed = enc.finish().unwrap();
        let image_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => PX_W as i64,
                "Height" => PX_H as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "FlateDecode",
            },
            compressed,
        ));
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            b"q 160 0 0 220 0 0 cm /Im0 Do Q\n".to_vec(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 160.into(), 220.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => image_id },
            },
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 4,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc
}

fn to_bytes(doc: &mut Document) -> Vec<u8> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn force_left_and_redact() -> BTreeMap<usize, PageOverride> {
    (1..=4).map(|p| (p, PageOverride::ForceLeftOnly)).collect()
}

#[test]
fn merged_clean_report_preserves_skip_priority_across_layers() {
    let mut doc = image_page_doc();
    let page_ids: Vec<_> = doc.get_pages().into_values().collect();

    // Page 1: normal.
    // Page 2: /Annots present.
    let annot_id = doc.add_object(dictionary! { "Subtype" => "Text" });
    doc.get_dictionary_mut(page_ids[1])
        .unwrap()
        .set("Annots", vec![Object::Reference(annot_id)]);
    // Page 3: non-default /UserUnit.
    doc.get_dictionary_mut(page_ids[2])
        .unwrap()
        .set("UserUnit", Object::Real(2.0));
    // Page 4: --no-clean-pages plus /Annots: user override must win.
    let annot_id_2 = doc.add_object(dictionary! { "Subtype" => "Text" });
    doc.get_dictionary_mut(page_ids[3])
        .unwrap()
        .set("Annots", vec![Object::Reference(annot_id_2)]);

    let bytes = to_bytes(&mut doc);
    let mut clean = CleanOptions {
        deskew: true,
        whiten: true,
        ..Default::default()
    };
    clean.page_overrides.insert(
        4,
        PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean,
        ..Default::default()
    };

    let (_out, split_report) = split_pdf_bytes(bytes.clone(), &opts).unwrap();
    let report = split_report.clean.clone().expect("clean report");
    let reasons: Vec<_> = report
        .summary
        .pages
        .iter()
        .map(|p| p.skipped_reason)
        .collect();
    assert_eq!(
        reasons,
        vec![
            None,
            Some(CleanSkipReason::Annotations),
            Some(CleanSkipReason::UserUnit),
            Some(CleanSkipReason::UserOverride),
        ]
    );

    // Preview inspection must plan the same number of output pages.
    let inspected = inspect_pdf_bytes_with_text_layer(bytes, &opts).unwrap();
    assert_eq!(inspected.inspection.output_pages, split_report.output_pages);
    assert!(
        inspected.text_layer.is_some(),
        "best-effort text-layer summary must remain Some"
    );
}

#[test]
fn mode_off_page_skips_layer2_but_keeps_layer1_skip_reason_priority() {
    let mut doc = image_page_doc();
    let page_ids: Vec<_> = doc.get_pages().into_values().collect();
    // Page 1: clean page with only mode=Off override.
    // Page 2: /Annots plus mode=Off (Layer 1 must still report Annotations).
    // Page 3: non-default /UserUnit plus mode=Off (Layer 1 reports UserUnit).
    let annot_id = doc.add_object(dictionary! { "Subtype" => "Text" });
    doc.get_dictionary_mut(page_ids[1])
        .unwrap()
        .set("Annots", vec![Object::Reference(annot_id)]);
    doc.get_dictionary_mut(page_ids[2])
        .unwrap()
        .set("UserUnit", Object::Real(2.0));

    let bytes = to_bytes(&mut doc);
    let mut clean = CleanOptions {
        deskew: true,
        whiten: true,
        ..Default::default()
    };
    for page in 1..=4 {
        clean.page_overrides.insert(
            page,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                ..Default::default()
            },
        );
    }
    let opts = SplitOptions {
        no_split: true,
        clean,
        ..Default::default()
    };
    let (_out, report) = split_pdf_bytes(bytes, &opts).unwrap();
    let report = report.clean.expect("clean report");
    let reasons: Vec<_> = report
        .summary
        .pages
        .iter()
        .map(|p| p.skipped_reason)
        .collect();
    assert_eq!(
        reasons,
        vec![
            Some(CleanSkipReason::UserOverride),
            Some(CleanSkipReason::Annotations),
            Some(CleanSkipReason::UserUnit),
            Some(CleanSkipReason::UserOverride),
        ]
    );
}

#[test]
fn user_unit_page_skipped_by_layer2_is_still_step2_redacted() {
    let mut doc = image_page_doc();
    // Keep only two pages for a focused assertion: normal page 1 and UserUnit page 2.
    let page_ids: Vec<_> = doc.get_pages().into_values().collect();
    doc.get_dictionary_mut(page_ids[1])
        .unwrap()
        .set("UserUnit", Object::Real(2.0));
    let bytes = to_bytes(&mut doc);
    let opts = SplitOptions {
        page_overrides: force_left_and_redact(),
        redact_hidden: true,
        clean: CleanOptions {
            whiten: true,
            dpi: 72.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (out, report) = split_pdf_bytes(bytes, &opts).unwrap();
    assert_eq!(report.output_pages, 4);
    let clean = report.clean.expect("clean report");
    assert_eq!(
        clean.summary.pages[1].skipped_reason,
        Some(CleanSkipReason::UserUnit)
    );

    for (idx, page_id) in out.get_pages().into_values().enumerate() {
        let page = out.get_dictionary(page_id).unwrap();
        let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
        let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
        let image_id = xobjects.get(b"Im0").unwrap().as_reference().unwrap();
        let image = out.get_object(image_id).unwrap().as_stream().unwrap();
        let width = image.dict.get(b"Width").unwrap().as_i64().unwrap();
        assert!(
            width <= (PX_W as i64) / 2 + 8,
            "page {} hidden side must be redacted (image width={width})",
            idx + 1
        );
    }
}
