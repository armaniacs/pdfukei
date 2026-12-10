//! Integration tests for PBI-09: lossless transparent-text PDF embedding.
//!
//! Verifies, against in-memory PDFs, that `embed_transparent_text_layer`
//! appends an invisible (`3 Tr`) overlay + `ToUnicode` CMap per output page
//! while leaving every original content/image stream byte-identical, skips
//! pages that already carry text unless forced, and places glyphs correctly
//! for all four `/Rotate` values with non-zero `CropBox` origins.

use std::collections::BTreeMap;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};

use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::ocr::{OcrPageResult, OcrTextLine};
use pdfukei::pdf_text::{
    TextEmbedMode, embed_transparent_text_layer, has_existing_text_operations,
};
use pdfukei::splitter::{OutputPageLayout, SplitOptions, split_pdf_bytes};

const DPI_PX_PER_PT: f64 = 2.0;

fn add_test_image(doc: &mut Document) -> ObjectId {
    // 4x4 gray image; bytes are compared before/after embedding.
    let data = vec![0x88u8; 4 * 4];
    doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 4,
            "Height" => 4,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
        },
        data,
    ))
}

fn add_page(
    doc: &mut Document,
    pages_id: ObjectId,
    image_id: ObjectId,
    rect: [i64; 4],
    rotate: Option<i64>,
    with_text: bool,
) -> ObjectId {
    // Vector bars on both halves plus a uniform center gutter band so the
    // detector reliably splits the spread (same pattern as architecture_guard).
    let (w, h) = (rect[2] as f32, rect[3] as f32);
    let mut ops = Vec::new();
    for row in 0..10 {
        let y = 80.0 + (row as f32) * 44.0;
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(50.0),
                Object::Real(y),
                Object::Real(380.0),
                Object::Real(20.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(w - 430.0),
                Object::Real(y),
                Object::Real(380.0),
                Object::Real(20.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }
    ops.push(Operation::new("g", vec![Object::Real(0.72)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(w / 2.0 - 20.0),
            Object::Real(0.0),
            Object::Real(40.0),
            Object::Real(h),
        ],
    ));
    ops.push(Operation::new("f", vec![]));
    // Small image stamp (its bytes are compared before/after embedding).
    ops.push(Operation::new("q", vec![]));
    ops.push(Operation::new(
        "cm",
        vec![
            Object::Integer(4),
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(4),
            Object::Integer(10),
            Object::Integer(10),
        ],
    ));
    ops.push(Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]));
    ops.push(Operation::new("Q", vec![]));
    if with_text {
        ops.push(Operation::new("BT", vec![]));
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(
                b"existing".to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ));
        ops.push(Operation::new("ET", vec![]));
    }
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let mut page_dict = dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![rect[0].into(), rect[1].into(), rect[2].into(), rect[3].into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => image_id },
        },
    };
    if let Some(deg) = rotate {
        page_dict.set("Rotate", Object::Integer(deg));
    }
    doc.add_object(Object::Dictionary(page_dict))
}

fn build_image_only_spread() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => Vec::<Object>::new(),
        "Count" => 0,
    });
    let image_id = add_test_image(&mut doc);
    // Wide page with center gutter (uniform mid band) so the splitter splits it.
    let page_id = add_page(&mut doc, pages_id, image_id, [0, 0, 1000, 600], None, false);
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

fn synth_line(text: &str, quad: [[f64; 2]; 4], vertical: bool) -> OcrTextLine {
    OcrTextLine {
        text: text.to_string(),
        confidence: 0.99,
        quad,
        polygon: quad.to_vec(),
        vertical,
    }
}

fn synth_page(
    output_page_number: usize,
    crop_box: PdfRect,
    rotation: Rotation,
    disp_w_pt: f64,
    disp_h_pt: f64,
    lines: Vec<OcrTextLine>,
) -> OcrPageResult {
    OcrPageResult {
        output_page_number,
        source_input_page: 1,
        image_width_px: (disp_w_pt * DPI_PX_PER_PT).round() as u32,
        image_height_px: (disp_h_pt * DPI_PX_PER_PT).round() as u32,
        crop_box,
        rotation_degrees: rotation.degrees(),
        vertical_layout: lines.iter().any(|l| l.vertical),
        lines,
    }
}

fn contents_refs(doc: &Document, page_id: ObjectId) -> Vec<ObjectId> {
    match doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
    {
        Object::Reference(id) => vec![*id],
        Object::Array(arr) => arr
            .iter()
            .map(|o| o.as_reference().expect("contents ref"))
            .collect(),
        other => panic!("unexpected Contents: {other:?}"),
    }
}

fn stream_bytes(doc: &Document, id: ObjectId) -> Vec<u8> {
    doc.get_object(id)
        .unwrap()
        .as_stream()
        .unwrap()
        .decompressed_content()
        .unwrap()
}

fn decode_ops(bytes: &[u8]) -> Vec<Operation> {
    Stream::new(dictionary! {}, bytes.to_vec())
        .decode_content()
        .expect("decode overlay")
        .operations
}

/// Reconstruct shown text by applying the embedded ToUnicode CMap to every
/// hex-string `Tj` operand in the decoded overlay operations.
fn extract_overlay_text(doc: &Document, overlay_bytes: &[u8]) -> String {
    // Find the ToUnicode stream: walk all objects for a CMap containing bfchar.
    let mut cmap = String::new();
    for obj in doc.objects.values() {
        if let Object::Stream(s) = obj
            && let Ok(bytes) = s.decompressed_content()
            && let Ok(text) = std::str::from_utf8(&bytes)
            && text.contains("beginbfchar")
        {
            cmap = text.to_string();
        }
    }
    assert!(!cmap.is_empty(), "expected a ToUnicode CMap stream");
    let mut cid_to_char: BTreeMap<u32, String> = BTreeMap::new();
    let mut in_block = false;
    for line in cmap.lines() {
        let line = line.trim();
        if line.ends_with("beginbfchar") {
            in_block = true;
            continue;
        }
        if line.ends_with("endbfchar") {
            in_block = false;
            continue;
        }
        if in_block && line.starts_with('<') {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 2 {
                let cid = u32::from_str_radix(parts[0].trim_matches(&['<', '>'][..]), 16).unwrap();
                let uni = parts[1].trim_matches(&['<', '>'][..]);
                let units: Vec<u16> = (0..uni.len())
                    .step_by(4)
                    .map(|i| u16::from_str_radix(&uni[i..i + 4], 16).unwrap())
                    .collect();
                cid_to_char.insert(cid, String::from_utf16(&units).unwrap());
            }
        }
    }
    let mut out = String::new();
    for op in decode_ops(overlay_bytes) {
        if op.operator == "Tj"
            && let Some(Object::String(bytes, _)) = op.operands.first()
        {
            assert_eq!(bytes.len() % 2, 0, "CID hex string must be even-length");
            for chunk in bytes.chunks(2) {
                let cid = u16::from_be_bytes([chunk[0], chunk[1]]) as u32;
                out.push_str(
                    cid_to_char
                        .get(&cid)
                        .unwrap_or_else(|| panic!("CID {cid} missing from ToUnicode")),
                );
            }
            out.push('\n');
        }
    }
    out
}

#[test]
fn embed_adds_searchable_overlay_without_touching_original_streams() {
    let input = build_image_only_spread();
    let (mut doc, report) = split_pdf_bytes(input, &SplitOptions::default()).unwrap();
    assert_eq!(report.output_pages, 2, "spread must split into two pages");

    let page_ids: Vec<ObjectId> = {
        let mut ids: Vec<_> = doc.get_pages().into_values().collect();
        ids.sort();
        ids
    };
    let orig_contents: Vec<Vec<u8>> = page_ids
        .iter()
        .map(|id| stream_bytes(&doc, contents_refs(&doc, *id)[0]))
        .collect();
    // Snapshot the image stream bytes.
    let image_before: Vec<Vec<u8>> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            Object::Stream(s)
                if s.dict.get(b"Subtype").ok().and_then(|v| v.as_name().ok())
                    == Some(b"Image".as_slice()) =>
            {
                s.decompressed_content().ok()
            }
            _ => None,
        })
        .collect();
    assert!(!image_before.is_empty());

    let left_box = report.output_layout[0].crop_box;
    let right_box = report.output_layout[1].crop_box;
    let (ldw, ldh) = left_box.display_size(Rotation::Deg0);
    let (rdw, rdh) = right_box.display_size(Rotation::Deg0);
    let pages = vec![
        synth_page(
            1,
            left_box,
            Rotation::Deg0,
            ldw,
            ldh,
            vec![synth_line(
                "日本語テスト",
                [
                    [100.0, 100.0],
                    [900.0, 100.0],
                    [900.0, 200.0],
                    [100.0, 200.0],
                ],
                false,
            )],
        ),
        synth_page(
            2,
            right_box,
            Rotation::Deg0,
            rdw,
            rdh,
            vec![synth_line(
                "右ページ",
                [
                    [50.0, 50.0],
                    [450.0, 50.0],
                    [450.0, 50.0 + 100.0],
                    [50.0, 150.0],
                ],
                false,
            )],
        ),
    ];

    let summary = embed_transparent_text_layer(
        &mut doc,
        &report.output_layout,
        &pages,
        TextEmbedMode::KeepExisting,
    )
    .expect("embed");
    assert_eq!(summary.embedded_pages, 2);
    assert_eq!(summary.skipped_pages, 0);

    for (idx, page_id) in page_ids.iter().enumerate() {
        let refs = contents_refs(&doc, *page_id);
        assert_eq!(refs.len(), 2, "overlay must be appended, not merged");
        assert_eq!(
            stream_bytes(&doc, refs[0]),
            orig_contents[idx],
            "original content stream must be byte-identical"
        );
        let overlay = stream_bytes(&doc, refs[1]);
        let ops = decode_ops(&overlay);
        assert!(
            ops.iter()
                .any(|op| op.operator == "Tr" && op.operands == vec![Object::Integer(3)]),
            "overlay must set invisible text rendering mode (3 Tr)"
        );
        let text = extract_overlay_text(&doc, &overlay);
        assert!(
            text.contains(pages[idx].lines[0].text.as_str()),
            "ToUnicode must round-trip embedded text, got: {text:?}"
        );
    }

    let image_after: Vec<Vec<u8>> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            Object::Stream(s)
                if s.dict.get(b"Subtype").ok().and_then(|v| v.as_name().ok())
                    == Some(b"Image".as_slice()) =>
            {
                s.decompressed_content().ok()
            }
            _ => None,
        })
        .collect();
    assert_eq!(image_before, image_after, "image streams must be untouched");

    // Left page line "日本語テスト" (6 chars): px (100,100)-(900,200) at 2px/pt on a 500x600pt box:
    // display pt (50,50)-(450,100): width=400 (char_adv=66.667), height=50, baseline dy=90 -> user y=510.
    // Tf must be 1 (no Tfs*Tm double scaling).
    let overlay0 = stream_bytes(&doc, contents_refs(&doc, page_ids[0])[1]);
    let ops0 = decode_ops(&overlay0);
    let tf = ops0.iter().find(|op| op.operator == "Tf").expect("Tf op");
    assert_eq!(
        tf.operands[1],
        Object::Integer(1),
        "Tf size must be 1 so Tm alone encodes scale without Tfs*Tm double scaling"
    );
    let tm = ops0.iter().find(|op| op.operator == "Tm").expect("Tm op");
    let tm_vals: Vec<f64> = tm.operands.iter().map(obj_to_f64).collect();
    assert_eq!(tm_vals.len(), 6);
    assert!(
        (tm_vals[0] - (400.0 / 6.0)).abs() < 1e-2,
        "a={}",
        tm_vals[0]
    );
    assert!((tm_vals[1] - 0.0).abs() < 1e-3, "b={}", tm_vals[1]);
    assert!((tm_vals[2] - 0.0).abs() < 1e-3, "c={}", tm_vals[2]);
    assert!((tm_vals[3] - 50.0).abs() < 1e-3, "d={}", tm_vals[3]);
    assert!((tm_vals[4] - 50.0).abs() < 1e-3, "tx={}", tm_vals[4]);
    assert!((tm_vals[5] - 510.0).abs() < 1e-3, "ty={}", tm_vals[5]);
}

#[test]
fn existing_text_pages_are_skipped_unless_forced() {
    let input = build_image_only_spread();
    let (mut doc, report) = split_pdf_bytes(input, &SplitOptions::default()).unwrap();
    let page_ids: Vec<ObjectId> = {
        let mut ids: Vec<_> = doc.get_pages().into_values().collect();
        ids.sort();
        ids
    };
    // Give the first output page its own text-carrying content stream (the two
    // halves share the original stream by design, so clone before injecting).
    let first_ref = contents_refs(&doc, page_ids[0])[0];
    let before = stream_bytes(&doc, first_ref);
    let mut with_text = before.clone();
    with_text.extend_from_slice(b"\nBT /F1 12 Tf 72 720 Td (existing) Tj ET");
    let text_stream_id = doc.add_object(Stream::new(dictionary! {}, with_text));
    doc.get_dictionary_mut(page_ids[0])
        .unwrap()
        .set("Contents", Object::Reference(text_stream_id));
    assert!(has_existing_text_operations(&doc, page_ids[0]).unwrap());
    assert!(!has_existing_text_operations(&doc, page_ids[1]).unwrap());

    let (ldw, ldh) = report.output_layout[0]
        .crop_box
        .display_size(Rotation::Deg0);
    let (rdw, rdh) = report.output_layout[1]
        .crop_box
        .display_size(Rotation::Deg0);
    let pages = vec![
        synth_page(
            1,
            report.output_layout[0].crop_box,
            Rotation::Deg0,
            ldw,
            ldh,
            vec![synth_line(
                "あいう",
                [[10.0, 10.0], [200.0, 10.0], [200.0, 60.0], [10.0, 60.0]],
                false,
            )],
        ),
        synth_page(
            2,
            report.output_layout[1].crop_box,
            Rotation::Deg0,
            rdw,
            rdh,
            vec![synth_line(
                "えお",
                [[10.0, 10.0], [200.0, 10.0], [200.0, 60.0], [10.0, 60.0]],
                false,
            )],
        ),
    ];

    let summary = embed_transparent_text_layer(
        &mut doc,
        &report.output_layout,
        &pages,
        TextEmbedMode::KeepExisting,
    )
    .unwrap();
    assert_eq!((summary.embedded_pages, summary.skipped_pages), (1, 1));
    assert_eq!(
        contents_refs(&doc, page_ids[0]).len(),
        1,
        "text page must not gain an overlay without --force-ocr"
    );
    assert_eq!(contents_refs(&doc, page_ids[1]).len(), 2);

    let summary = embed_transparent_text_layer(
        &mut doc,
        &report.output_layout,
        &pages,
        TextEmbedMode::ReplaceExisting,
    )
    .unwrap();
    // `--force-ocr` re-embeds everywhere, including the page that already
    // carries our own overlay from the previous call (real CLI runs always
    // start from a freshly split document, so this only happens here).
    assert_eq!((summary.embedded_pages, summary.skipped_pages), (2, 0));
    assert_eq!(
        contents_refs(&doc, page_ids[0]).len(),
        2,
        "--force-ocr must embed even on text pages"
    );
    assert_eq!(contents_refs(&doc, page_ids[1]).len(), 3);
}

#[test]
fn rotate_90_placement_matches_display_geometry() {
    // User-space portrait 700x1000 with /Rotate 90 -> display landscape 1000x700.
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => Vec::<Object>::new(),
        "Count" => 0,
    });
    let image_id = add_test_image(&mut doc);
    let page_id = add_page(
        &mut doc,
        pages_id,
        image_id,
        [0, 0, 700, 1000],
        Some(90),
        false,
    );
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

    let layout = OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: PdfRect::new(0.0, 0.0, 700.0, 1000.0),
        rotation: Rotation::Deg90,
    };
    // Display 1000x700pt at 2px/pt.
    let pages = vec![synth_page(
        1,
        layout.crop_box,
        Rotation::Deg90,
        1000.0,
        700.0,
        vec![synth_line(
            "縦書き",
            [
                [200.0, 200.0],
                [400.0, 200.0],
                [400.0, 300.0],
                [200.0, 300.0],
            ],
            false,
        )],
    )];
    embed_transparent_text_layer(&mut doc, &[layout], &pages, TextEmbedMode::KeepExisting).unwrap();

    // Display pt rect: dx 100..200 (width 100 across 3 chars -> 33.333pt/char),
    // dy 100..150 (height 50pt, baseline dy = 150 - 0.2*50 = 140).
    // Under /Rotate 90: e_right=(0,1), -e_down=(-1,0), origin=(140,100).
    let overlay = stream_bytes(&doc, contents_refs(&doc, page_id)[1]);
    let ops = decode_ops(&overlay);
    let tf = ops.iter().find(|op| op.operator == "Tf").expect("Tf op");
    assert_eq!(
        tf.operands[1],
        Object::Integer(1),
        "Tf size must be 1 on rotated pages too"
    );
    let tm = ops.iter().find(|op| op.operator == "Tm").expect("Tm op");
    let vals: Vec<f64> = tm
        .operands
        .iter()
        .map(|o| match o {
            Object::Integer(i) => *i as f64,
            Object::Real(r) => f64::from(*r),
            other => panic!("expected number in Tm, got {other:?}"),
        })
        .collect();
    assert_eq!(vals.len(), 6);
    assert!((vals[0] - 0.0).abs() < 1e-3, "a={}", vals[0]);
    assert!((vals[1] - (100.0 / 3.0)).abs() < 1e-2, "b={}", vals[1]);
    assert!((vals[2] - (-50.0)).abs() < 1e-3, "c={}", vals[2]);
    assert!((vals[3] - 0.0).abs() < 1e-3, "d={}", vals[3]);
    assert!((vals[4] - 140.0).abs() < 1e-3, "tx={}", vals[4]);
    assert!((vals[5] - 100.0).abs() < 1e-3, "ty={}", vals[5]);
}

#[test]
fn replace_mode_strips_old_text_then_embeds_fresh_ocr() {
    let input = build_image_only_spread();
    let (mut doc, report) = split_pdf_bytes(input, &SplitOptions::default()).unwrap();
    let mut page_ids: Vec<_> = doc.get_pages().into_values().collect();
    page_ids.sort();
    let orig_bytes = stream_bytes(&doc, contents_refs(&doc, page_ids[0])[0]);

    // Page 1 gets its own text-carrying stream (halves share the input stream).
    let mut with_text = orig_bytes.clone();
    with_text.extend_from_slice(b"\nBT /F1 12 Tf 72 720 Td (existing) Tj ET");
    let text_stream_id = doc.add_object(Stream::new(dictionary! {}, with_text));
    doc.get_dictionary_mut(page_ids[0])
        .unwrap()
        .set("Contents", Object::Reference(text_stream_id));

    let (ldw, ldh) = report.output_layout[0]
        .crop_box
        .display_size(Rotation::Deg0);
    let pages = vec![synth_page(
        1,
        report.output_layout[0].crop_box,
        Rotation::Deg0,
        ldw,
        ldh,
        vec![synth_line(
            "あたらしい",
            [[10.0, 10.0], [200.0, 10.0], [200.0, 60.0], [10.0, 60.0]],
            false,
        )],
    )];

    let summary = embed_transparent_text_layer(
        &mut doc,
        &report.output_layout,
        &pages,
        TextEmbedMode::ReplaceExisting,
    )
    .unwrap();
    assert_eq!(summary.stripped_pages, 1);
    assert_eq!(summary.embedded_pages, 1);
    assert_eq!(summary.skipped_pages, 1, "page 2 has no OCR lines");

    // Page 1: old text stripped from its own stream, overlay appended, new text round-trips.
    let refs = contents_refs(&doc, page_ids[0]);
    assert_eq!(refs.len(), 2, "overlay appended, stripped stream slot kept");
    let stripped = stream_bytes(&doc, refs[0]);
    assert!(
        !String::from_utf8_lossy(&stripped).contains("existing"),
        "old text must be stripped from the original stream"
    );
    let stripped_ops = decode_ops(&stripped);
    assert!(
        stripped_ops.iter().any(|op| op.operator == "re"),
        "non-text ops must survive stripping"
    );
    let overlay = stream_bytes(&doc, refs[1]);
    let text = extract_overlay_text(&doc, &overlay);
    assert!(text.contains("あたらしい"), "got: {text:?}");
    assert!(
        !text.contains("existing"),
        "old text must be gone, got: {text:?}"
    );

    // Page 2 keeps pristine bytes (no lines → skipped, never stripped).
    let page2 = stream_bytes(&doc, contents_refs(&doc, page_ids[1])[0]);
    assert_eq!(page2, orig_bytes, "untouched page must stay byte-identical");
}

fn obj_to_f64(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => f64::from(*r),
        other => panic!("expected PDF number, got {other:?}"),
    }
}

fn user_to_display(ux: f64, uy: f64, crop: PdfRect, rot: Rotation) -> (f64, f64) {
    match rot {
        Rotation::Deg0 => (ux - crop.x0, crop.y1 - uy),
        Rotation::Deg90 => (uy - crop.y0, ux - crop.x0),
        Rotation::Deg180 => (crop.x1 - ux, uy - crop.y0),
        Rotation::Deg270 => (crop.y1 - uy, crop.x1 - ux),
    }
}

/// Regression: an exam cover page with `/Rotate 90` must emit non-overlapping
/// display-space glyph bounding boxes (no `Tfs * Tm` double-scaling explosion,
/// proper 90-degree text rotation) so spatial PDF extractors (`pdftotext`,
/// Apple `PDFKit`) reconstruct the exact reading order from line 1 onward.
#[test]
fn exam_cover_rotate_90_preserves_display_bboxes_and_spatial_reading_order() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => Vec::<Object>::new(),
        "Count" => 0,
    });
    let image_id = add_test_image(&mut doc);
    // Raw landscape MediaBox 842x595 with /Rotate 90 -> upright A4 portrait 595x842.
    let page_id = add_page(
        &mut doc,
        pages_id,
        image_id,
        [0, 0, 842, 595],
        Some(90),
        false,
    );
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

    let crop = PdfRect::new(0.0, 0.0, 842.0, 595.0);
    let layout = OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: crop,
        rotation: Rotation::Deg90,
    };
    let expected_lines = [
        ("江戸川学園取手中学校", [300.0, 120.0, 900.0, 180.0]),
        (
            "2023年度 入学試験問題（第1回）",
            [260.0, 210.0, 940.0, 260.0],
        ),
        ("社会", [480.0, 340.0, 720.0, 460.0]),
        ("満点", [200.0, 520.0, 320.0, 560.0]),
        ("50点", [360.0, 520.0, 480.0, 560.0]),
    ];
    let ocr_lines: Vec<OcrTextLine> = expected_lines
        .iter()
        .map(|(text, [x0, y0, x1, y1])| {
            synth_line(
                text,
                [[*x0, *y0], [*x1, *y0], [*x1, *y1], [*x0, *y1]],
                false,
            )
        })
        .collect();
    // synth_page uses 2px/pt on display 595x842 -> 1190x1684px.
    let page = synth_page(1, crop, Rotation::Deg90, 595.0, 842.0, ocr_lines);

    embed_transparent_text_layer(&mut doc, &[layout], &[page], TextEmbedMode::KeepExisting)
        .expect("embed");

    let overlay = stream_bytes(&doc, contents_refs(&doc, page_id)[1]);
    let ops = decode_ops(&overlay);
    let mut reconstructed: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut cur_tfs = 0.0f64;
    let mut cur_tm = [0.0f64; 6];
    let mut line_idx = 0usize;
    for op in &ops {
        match op.operator.as_str() {
            "Tf" => {
                cur_tfs = obj_to_f64(&op.operands[1]);
                assert!(
                    (cur_tfs - 1.0).abs() < 1e-6,
                    "Tfs must stay 1.0 to avoid double scaling, got {cur_tfs}"
                );
            }
            "Tm" => {
                for (k, v) in op.operands.iter().enumerate() {
                    cur_tm[k] = obj_to_f64(v);
                }
            }
            "Tj" => {
                let n = expected_lines[line_idx].0.chars().count() as f64;
                let [a, b, c, d, tx, ty] = cur_tm;
                // Effective text rendering matrix Trm = diag(Tfs, Tfs) * Tm
                let (ea, eb, ec, ed) = (cur_tfs * a, cur_tfs * b, cur_tfs * c, cur_tfs * d);
                let mut min_dx = f64::INFINITY;
                let mut min_dy = f64::INFINITY;
                let mut max_dx = f64::NEG_INFINITY;
                let mut max_dy = f64::NEG_INFINITY;
                for u in [0.0, n] {
                    for v in [-0.2, 0.8] {
                        let ux = tx + ea * u + ec * v;
                        let uy = ty + eb * u + ed * v;
                        let (dx, dy) = user_to_display(ux, uy, crop, Rotation::Deg90);
                        min_dx = min_dx.min(dx);
                        min_dy = min_dy.min(dy);
                        max_dx = max_dx.max(dx);
                        max_dy = max_dy.max(dy);
                    }
                }
                // Expected display pt = px / 2.0
                let [ex0, ey0, ex1, ey1] = expected_lines[line_idx].1;
                assert!((min_dx - ex0 / 2.0).abs() < 0.05, "line {line_idx} dx0");
                assert!((min_dy - ey0 / 2.0).abs() < 0.05, "line {line_idx} dy0");
                assert!((max_dx - ex1 / 2.0).abs() < 0.05, "line {line_idx} dx1");
                assert!((max_dy - ey1 / 2.0).abs() < 0.05, "line {line_idx} dy1");
                reconstructed.push((min_dx, min_dy, max_dx, max_dy));
                line_idx += 1;
            }
            _ => {}
        }
    }
    assert_eq!(reconstructed.len(), expected_lines.len());
    // Distinct vertical rows must not overlap vertically (the old 225pt+ bug caused massive overlap).
    assert!(reconstructed[0].3 < reconstructed[1].1);
    assert!(reconstructed[1].3 < reconstructed[2].1);
    assert!(reconstructed[2].3 < reconstructed[3].1);
    // Row 4 ("満点" and "50点") sits side-by-side left-to-right on the same row.
    assert!((reconstructed[3].1 - reconstructed[4].1).abs() < 0.1);
    assert!(reconstructed[3].2 < reconstructed[4].0);

    // Spatial sort (top-to-bottom, left-to-right) reproduces exact cover reading order.
    let mut order: Vec<usize> = (0..reconstructed.len()).collect();
    order.sort_by(|&i, &j| {
        let yi = (reconstructed[i].1 / 10.0).round() as i64;
        let yj = (reconstructed[j].1 / 10.0).round() as i64;
        yi.cmp(&yj)
            .then_with(|| reconstructed[i].0.partial_cmp(&reconstructed[j].0).unwrap())
    });
    let ordered_texts: Vec<&str> = order.into_iter().map(|i| expected_lines[i].0).collect();
    assert_eq!(
        ordered_texts,
        vec![
            "江戸川学園取手中学校",
            "2023年度 入学試験問題（第1回）",
            "社会",
            "満点",
            "50点",
        ]
    );
}
