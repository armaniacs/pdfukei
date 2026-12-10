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
use pdfukei::pdf_text::{TextEmbedMode, embed_transparent_text_layer, has_existing_text_operations};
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

    // Left page line px (100,100)-(900,200) at 2px/pt on a 500x600pt box:
    // display pt (50,50)-(450,100) -> user (50,500)-(450,550), size 50.
    let overlay0 = stream_bytes(&doc, contents_refs(&doc, page_ids[0])[1]);
    let tm = decode_ops(&overlay0)
        .into_iter()
        .find(|op| op.operator == "Tm")
        .expect("Tm op");
    assert_eq!(
        tm.operands,
        vec![
            Object::Integer(50),
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(50),
            Object::Integer(50),
            Object::Integer(500),
        ],
        "Tm must place the line baseline at user-space bottom-left with size=line height"
    );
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
    embed_transparent_text_layer(
        &mut doc,
        &[layout],
        &pages,
        TextEmbedMode::KeepExisting,
    )
    .unwrap();

    // Display pt rect: dx 100..200, dy 100..150.
    // Deg90 inverse: x = x0+dy -> 100..150, y = y0+dx -> 100..200.
    // Baseline at (100, 100), size = height 100.
    let overlay = stream_bytes(&doc, contents_refs(&doc, page_id)[1]);
    let tm = decode_ops(&overlay)
        .into_iter()
        .find(|op| op.operator == "Tm")
        .expect("Tm op");
    assert_eq!(
        tm.operands,
        vec![
            Object::Integer(100),
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(100),
            Object::Integer(100),
            Object::Integer(100),
        ]
    );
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
    assert!(!text.contains("existing"), "old text must be gone, got: {text:?}");

    // Page 2 keeps pristine bytes (no lines → skipped, never stripped).
    let page2 = stream_bytes(&doc, contents_refs(&doc, page_ids[1])[0]);
    assert_eq!(page2, orig_bytes, "untouched page must stay byte-identical");
}
