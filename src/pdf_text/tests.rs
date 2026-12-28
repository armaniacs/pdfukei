//! Unit tests for ToUnicode CMap parsing, bounded extraction, stripping, and overlay embedding.

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, StringFormat, dictionary};

use crate::PdfukeiError;
use crate::geometry::{PdfRect, Rotation};
use crate::ocr::{OcrPageResult, OcrTextLine};
use crate::pdf_obj::deref_dict;
use crate::splitter::OutputPageLayout;

use super::cmap::{
    CmapToken, decode_utf16be_hex, hex_val, page_to_unicode_maps_with_limit, parse_to_unicode_cmap,
    tokenize_cmap,
};
use super::embed::{
    OVERLAY_FONT_RESOURCE_NAME, TextEmbedMode, build_overlay_stream, embed_transparent_text_layer,
    rewrite_resources_with_overlay_font,
};
use super::extract::{
    TextLayerPage, extract_document_text, extract_document_text_with_limit,
    has_existing_text_operations, has_existing_text_operations_with_limit, page_text_presence,
    strip_text_showing_operators, strip_text_showing_operators_with_limit,
};
use super::font::build_glyphless_font;

fn text_layer_doc() -> Document {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new(
            "Tj",
            vec![Object::String(b"Hello ".to_vec(), StringFormat::Literal)],
        ),
        Operation::new(
            "TJ",
            vec![Object::Array(vec![
                Object::String(b"wo".to_vec(), StringFormat::Literal),
                Object::Integer(-40),
                Object::String(b"rld".to_vec(), StringFormat::Literal),
            ])],
        ),
        Operation::new("ET", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    // Second page with a BOM-marked UTF-16BE hex string.
    let mut utf16 = vec![0xFEu8, 0xFF];
    for unit in "日本語".encode_utf16() {
        utf16.extend_from_slice(&unit.to_be_bytes());
    }
    let ops2 = vec![Operation::new(
        "Tj",
        vec![Object::String(utf16, StringFormat::Hexadecimal)],
    )];
    let content2_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops2 }.encode().unwrap(),
    ));
    let page1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    let page2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content2_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page1), Object::Reference(page2)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc
}

#[test]
fn extracts_literal_tj_tj_and_utf16be_pages() {
    let doc = text_layer_doc();
    let pages = extract_document_text(&doc);
    assert_eq!(pages.len(), 2);
    assert!(pages[0].contains("Hello"), "got {:?}", pages[0]);
    assert!(
        pages[0].contains("world"),
        "TJ fragments join: {:?}",
        pages[0]
    );
    assert_eq!(pages[1], "日本語");
}

#[test]
fn extracts_japanese_text_from_embedded_to_unicode_cmap() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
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

    let layout = vec![OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
        rotation: Rotation::Deg0,
    }];
    let ocr_pages = vec![OcrPageResult {
        output_page_number: 1,
        source_input_page: 1,
        image_width_px: 600,
        image_height_px: 800,
        crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
        rotation_degrees: 0,
        vertical_layout: false,
        lines: vec![
            OcrTextLine {
                text: "2023年度 入学試験問題".to_string(),
                confidence: 0.99,
                quad: [[50.0, 50.0], [400.0, 50.0], [400.0, 90.0], [50.0, 90.0]],
                polygon: vec![[50.0, 50.0], [400.0, 50.0], [400.0, 90.0], [50.0, 90.0]],
                vertical: false,
            },
            OcrTextLine {
                text: "江戸川学園取手中学校 社会".to_string(),
                confidence: 0.99,
                quad: [[50.0, 110.0], [420.0, 110.0], [420.0, 150.0], [50.0, 150.0]],
                polygon: vec![[50.0, 110.0], [420.0, 110.0], [420.0, 150.0], [50.0, 150.0]],
                vertical: false,
            },
        ],
    }];
    embed_transparent_text_layer(&mut doc, &layout, &ocr_pages, TextEmbedMode::KeepExisting)
        .unwrap();

    let extracted = extract_document_text(&doc);
    assert_eq!(extracted.len(), 1);
    assert!(
        extracted[0].contains("2023年度 入学試験問題"),
        "got {:?}",
        extracted[0]
    );
    assert!(
        extracted[0].contains("江戸川学園取手中学校 社会"),
        "got {:?}",
        extracted[0]
    );
}

#[test]
fn parses_bfrange_scalar_and_array_to_unicode_cmaps() {
    let cmap = b"
        1 begincodespacerange
        <0000> <FFFF>
        endcodespacerange
        2 beginbfrange
        <0001> <0003> <0041>
        <0010> <0011> [<65E5> <672C>]
        endbfrange
    ";
    let parsed = parse_to_unicode_cmap(cmap);
    assert_eq!(
        parsed.decode(&[0x00, 0x01, 0x00, 0x02, 0x00, 0x03]),
        Some("ABC".to_string())
    );
    assert_eq!(
        parsed.decode(&[0x00, 0x10, 0x00, 0x11]),
        Some("日本".to_string())
    );
}

#[test]
fn strip_removes_only_text_showing_operators() {
    let mut doc = Document::with_version("1.7");
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new("g", vec![Object::Real(0.5)]),
        Operation::new(
            "Tj",
            vec![Object::String(b"old".to_vec(), StringFormat::Literal)],
        ),
        Operation::new(
            "cm",
            vec![
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(0),
            ],
        ),
        Operation::new(
            "TJ",
            vec![Object::Array(vec![
                Object::String(b"x".to_vec(), StringFormat::Literal),
                Object::Integer(-40),
            ])],
        ),
        Operation::new(
            "'",
            vec![Object::String(b"y".to_vec(), StringFormat::Literal)],
        ),
        Operation::new(
            "\"",
            vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::String(b"z".to_vec(), StringFormat::Literal),
            ],
        ),
        Operation::new("Q", vec![]),
    ];
    let bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
    let page_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Page",
        "Contents" => content_id,
    }));

    let stats = strip_text_showing_operators(&mut doc, page_id).unwrap();

    assert_eq!(stats.ops_removed, 4);
    assert_eq!(stats.streams_rewritten, 1);
    assert!(!has_existing_text_operations(&doc, page_id).unwrap());
    let stream = doc.get_object(content_id).unwrap();
    let decoded = Content::decode(&stream.as_stream().unwrap().content).unwrap();
    let names: Vec<&str> = decoded
        .operations
        .iter()
        .map(|op| op.operator.as_str())
        .collect();
    assert_eq!(names, vec!["q", "g", "cm", "Q"]);
}

#[test]
fn page_text_presence_maps_each_output_page() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let with_text = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: vec![Operation::new(
                "Tj",
                vec![Object::String(b"hi".to_vec(), StringFormat::Literal)],
            )],
        }
        .encode()
        .unwrap(),
    ));
    let plain = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let mut mk_page = |contents| {
        doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            "Contents" => contents,
        }))
    };
    let p1 = mk_page(with_text);
    let p2 = mk_page(plain);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let layout = vec![
        OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            rotation: Rotation::Deg0,
        },
        OutputPageLayout {
            output_page_number: 2,
            source_input_page: 2,
            crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            rotation: Rotation::Deg0,
        },
    ];
    let presence = page_text_presence(&doc, &layout).unwrap();
    assert_eq!(
        presence,
        vec![
            TextLayerPage {
                output_page_number: 1,
                source_input_page: 1,
                has_text_layer: true
            },
            TextLayerPage {
                output_page_number: 2,
                source_input_page: 2,
                has_text_layer: false
            },
        ]
    );
}

fn single_page_layout() -> Vec<OutputPageLayout> {
    vec![OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
        rotation: Rotation::Deg0,
    }]
}

fn single_page_ocr() -> Vec<OcrPageResult> {
    vec![OcrPageResult {
        output_page_number: 1,
        source_input_page: 1,
        image_width_px: 600,
        image_height_px: 800,
        crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
        rotation_degrees: 0,
        vertical_layout: false,
        lines: vec![OcrTextLine {
            text: "OCR".to_string(),
            confidence: 0.9,
            quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
            polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
            vertical: false,
        }],
    }]
}

fn doc_with_single_page_object(page_object: Object) -> Document {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(page_object);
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
    doc
}

#[test]
fn embed_rejects_missing_page_dictionary_without_panic() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let missing_page_id = (999u32, 0u16);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(missing_page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let err = embed_transparent_text_layer(
        &mut doc,
        &single_page_layout(),
        &single_page_ocr(),
        TextEmbedMode::KeepExisting,
    )
    .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn embed_rejects_invalid_contents_shape_without_panic() {
    let mut doc = doc_with_single_page_object(Object::Dictionary(dictionary! {
        "Type" => "Page",
        "Contents" => Object::Integer(42),
        "Resources" => dictionary! {},
    }));
    let err = embed_transparent_text_layer(
        &mut doc,
        &single_page_layout(),
        &single_page_ocr(),
        TextEmbedMode::KeepExisting,
    )
    .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn embed_rejects_unresolved_resources_without_panic() {
    let mut doc = Document::with_version("1.7");
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let missing_resources_id = (999u32, 1u16);
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Contents" => content_id,
        "Resources" => Object::Reference(missing_resources_id),
    });
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => vec![Object::Reference(page_id)],
        "Count" => 1,
    });
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let err = embed_transparent_text_layer(
        &mut doc,
        &single_page_layout(),
        &single_page_ocr(),
        TextEmbedMode::KeepExisting,
    )
    .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn embed_rejects_non_dictionary_resources_without_panic() {
    let mut doc = Document::with_version("1.7");
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Contents" => content_id,
        "Resources" => Object::Integer(7),
    });
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => vec![Object::Reference(page_id)],
        "Count" => 1,
    });
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let err = embed_transparent_text_layer(
        &mut doc,
        &single_page_layout(),
        &single_page_ocr(),
        TextEmbedMode::KeepExisting,
    )
    .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn rewrite_resources_rejects_missing_page_dictionary() {
    let mut doc = Document::with_version("1.7");
    let type0_id = doc.add_object(Object::Dictionary(dictionary! {}));
    let err = rewrite_resources_with_overlay_font(&mut doc, (999u32, 0u16), type0_id).unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn build_overlay_stream_rejects_unmapped_glyph_without_panic() {
    let page = single_page_ocr().remove(0);
    let empty_font = build_glyphless_font("");
    let err = build_overlay_stream(&page, &empty_font).unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
}

#[test]
fn build_overlay_stream_uses_glyphless_font_cid_mapping() {
    let page = single_page_ocr().remove(0);
    let text: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    let font = build_glyphless_font(&text);
    let stream = String::from_utf8(build_overlay_stream(&page, &font).unwrap()).unwrap();
    let hex = stream
        .split('<')
        .find_map(|part| {
            part.split('>').next().filter(|h| {
                h.len() % 4 == 0 && !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit())
            })
        })
        .expect("overlay stream must contain a hex text string");
    let cids: Vec<u32> = hex
        .as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap())
        .collect();
    let expected: Vec<u32> = page
        .lines
        .iter()
        .flat_map(|l| l.text.chars())
        .map(|c| font.cid_of(c).expect("char must be mapped"))
        .collect();
    assert_eq!(cids, expected);
}

/// Regression: pages with inline (direct) `/Resources` dicts pointing at
/// *different* `/XObject` images must keep their own images after
/// embedding. The old `resources_cache` keyed inline dicts by `None` and
/// reused page 1's rewrite for every later page, orphaning their images
/// (blank pages in viewers: `XObject '…' is unknown`).
#[test]
fn embed_keeps_per_page_inline_xobjects() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let img1 = doc.add_object(Stream::new(dictionary! {}, b"img1".to_vec()));
    let img2 = doc.add_object(Stream::new(dictionary! {}, b"img2".to_vec()));
    let c1 = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let c2 = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let p1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => c1,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im1" => img1 },
        },
    });
    let p2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => c2,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im2" => img2 },
        },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let layout = vec![
        OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation: Rotation::Deg0,
        },
        OutputPageLayout {
            output_page_number: 2,
            source_input_page: 2,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation: Rotation::Deg0,
        },
    ];
    let mk_page = |n: usize, text: &str| OcrPageResult {
        output_page_number: n,
        source_input_page: n,
        image_width_px: 600,
        image_height_px: 800,
        crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
        rotation_degrees: 0,
        vertical_layout: false,
        lines: vec![OcrTextLine {
            text: text.to_string(),
            confidence: 0.9,
            quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
            polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
            vertical: false,
        }],
    };
    let ocr_pages = vec![mk_page(1, "page one"), mk_page(2, "page two")];

    let summary =
        embed_transparent_text_layer(&mut doc, &layout, &ocr_pages, TextEmbedMode::KeepExisting)
            .unwrap();
    assert_eq!(summary.embedded_pages, 2);

    for (page_id, img_id, name) in [(p1, img1, "Im1"), (p2, img2, "Im2")] {
        let res_obj = doc
            .get_dictionary(page_id)
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .clone();
        let res_dict = deref_dict(&doc, &res_obj).unwrap();
        // Overlay font must be present.
        let fonts = deref_dict(&doc, res_dict.get(b"Font").unwrap()).unwrap();
        assert!(
            fonts.get(OVERLAY_FONT_RESOURCE_NAME.as_bytes()).is_ok(),
            "page {page_id:?} must reference the overlay font"
        );
        // The page's own image must survive the rewrite.
        let xobjects = deref_dict(&doc, res_dict.get(b"XObject").unwrap()).unwrap();
        let entry = xobjects.get(name.as_bytes()).unwrap().clone();
        assert_eq!(
            entry,
            Object::Reference(img_id),
            "page {page_id:?} must keep its own {name} image"
        );
    }
}

fn compressed_stream(bytes: Vec<u8>) -> Stream {
    let mut stream = Stream::new(dictionary! {}, bytes);
    stream.compress().unwrap();
    stream
}

#[test]
fn limited_decode_rejects_oversized_contents_with_limit_error() {
    let mut payload = b"BT (hi) Tj ET".to_vec();
    payload.resize(256, b' ');
    let payload_len = payload.len();

    let mut doc = Document::with_version("1.7");
    let content_id = doc.add_object(compressed_stream(payload));
    let pages_id = doc.new_object_id();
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

    assert!(has_existing_text_operations(&doc, page_id).unwrap());
    assert!(has_existing_text_operations_with_limit(&doc, page_id, payload_len).unwrap());

    let err = has_existing_text_operations_with_limit(&doc, page_id, payload_len - 1).unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
    assert!(
        err.to_string()
            .contains(&format!("limit {} bytes", payload_len - 1)),
        "error must mention limit: {err}"
    );

    let err =
        strip_text_showing_operators_with_limit(&mut doc, page_id, payload_len - 1).unwrap_err();
    assert!(
        matches!(err, PdfukeiError::PdfStructure(_)),
        "expected PdfStructure, got {err:?}"
    );
    assert!(
        err.to_string()
            .contains(&format!("limit {} bytes", payload_len - 1)),
        "error must mention limit: {err}"
    );

    assert!(
        extract_document_text_with_limit(&doc, payload_len)[0].contains("hi"),
        "at-limit stream must still extract text"
    );
    assert_eq!(
        extract_document_text_with_limit(&doc, payload_len - 1),
        vec![String::new()],
        "over-limit stream must be skipped without expanding"
    );

    let stats = strip_text_showing_operators_with_limit(&mut doc, page_id, payload_len).unwrap();
    assert_eq!(stats.ops_removed, 1);
    assert_eq!(stats.streams_rewritten, 1);
}

#[test]
fn limited_decode_skips_oversized_to_unicode_and_preserves_boundary() {
    let cmap = b"1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
                 1 beginbfchar\n<0001> <0041>\nendbfchar\n"
        .to_vec();
    let cmap_len = cmap.len();

    let mut doc = Document::with_version("1.7");
    let cmap_id = doc.add_object(compressed_stream(cmap));
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "ToUnicode" => cmap_id,
    });
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 12 Tf <0001> Tj ET".to_vec(),
    ));
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => dictionary! {
            "Font" => dictionary! { "F1" => font_id },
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
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    assert_eq!(extract_document_text(&doc), vec!["A".to_string()]);
    assert!(
        page_to_unicode_maps_with_limit(&doc, page_id, cmap_len).contains_key(b"F1".as_slice())
    );
    assert_eq!(
        extract_document_text_with_limit(&doc, cmap_len),
        vec!["A".to_string()]
    );

    assert!(page_to_unicode_maps_with_limit(&doc, page_id, cmap_len - 1).is_empty());
    let skipped = extract_document_text_with_limit(&doc, cmap_len - 1);
    assert_eq!(skipped.len(), 1);
    assert_ne!(
        skipped[0], "A",
        "over-limit /ToUnicode must not map through raw bytes"
    );
}

#[test]
fn cmap_tokenizer_and_parser_handle_malformed_and_boundary_inputs() {
    // Empty CMap decodes to None without panicking.
    assert_eq!(parse_to_unicode_cmap(b"").decode(&[0x00, 0x01]), None);

    // Comments, dictionary brackets, odd hex digits, and non-hex noise.
    let tokens = tokenize_cmap(b"% comment\n<< /Key <0A ZB C> [ <0041> ] >>");
    assert_eq!(
        tokens,
        vec![
            CmapToken::Word("/Key".to_string()),
            CmapToken::Hex(vec![0x0A, 0xBC]),
            CmapToken::LBracket,
            CmapToken::Hex(vec![0x00, 0x41]),
            CmapToken::RBracket,
        ]
    );
    assert_eq!(hex_val(b'f'), Some(15));
    assert_eq!(hex_val(b'G'), None);

    // Odd-length UTF-16BE byte sequence does not panic; empty returns None.
    assert_eq!(decode_utf16be_hex(&[]), None);
    assert_eq!(decode_utf16be_hex(&[0x41]), Some("A".to_string()));
    assert_eq!(
        decode_utf16be_hex(&[0x00, 0x41, 0x99]),
        Some("A".to_string())
    );

    // Inverted / mismatched bfrange bounds and valid 1-byte bfchar are handled safely.
    let inverted_and_mismatched = b"
        1 beginbfchar
        <01> <0058>
        endbfchar
        1 beginbfrange
        <0005> <0002> <0041>
        endbfrange
        1 beginbfrange
        <01> <0002> <0041>
        endbfrange
        1 beginbfrange
        <0010> <0011> [<0059> <005A> <0021>]
        endbfrange
    ";
    let map = parse_to_unicode_cmap(inverted_and_mismatched);
    assert_eq!(map.decode(&[0x01]), Some("X".to_string()));
    assert_eq!(map.decode(&[0x00, 0x05]), None);
    assert_eq!(
        map.decode(&[0x00, 0x10, 0x00, 0x11]),
        Some("YZ".to_string())
    );
    assert_eq!(map.decode(&[0x00, 0x12]), None);
}

#[test]
fn cmap_decode_prefers_two_byte_only_with_codespace_or_two_byte_entries() {
    // Without a 2-byte codespace range or 2-byte mapping, decoding falls back
    // to one-byte lookup and scans byte-by-byte on misses.
    let one_byte_only = b"1 beginbfchar\n<42> <0042>\nendbfchar\n";
    let map_one = parse_to_unicode_cmap(one_byte_only);
    assert_eq!(map_one.decode(&[0x41, 0x42]), Some("B".to_string()));

    // A two-byte codespace range turns on two-byte preference even when only
    // one-byte mappings exist, so a two-byte miss consumes both bytes.
    let with_codespace = b"1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
                           1 beginbfchar\n<42> <0042>\nendbfchar\n";
    let map_two = parse_to_unicode_cmap(with_codespace);
    assert_eq!(map_two.decode(&[0x41, 0x42]), None);
    // A trailing single byte still decodes through the one-byte fallback.
    assert_eq!(map_two.decode(&[0x42]), Some("B".to_string()));

    // When both widths map the same byte sequence, two-byte wins while
    // preferring two bytes, and one-byte wins otherwise.
    let both = b"2 beginbfchar\n<41> <0058>\n<0041> <0059>\nendbfchar\n";
    let map_both = parse_to_unicode_cmap(both);
    assert_eq!(map_both.decode(&[0x00, 0x41]), Some("Y".to_string()));
    assert_eq!(map_both.decode(&[0x41]), Some("X".to_string()));
}

#[test]
fn cmap_parser_handles_unclosed_blocks_like_open_blocks() {
    // Missing end markers must still parse the pairs that are present rather
    // than looping forever or dropping them.
    let unclosed = b"1 beginbfchar\n<41> <0041>";
    let map = parse_to_unicode_cmap(unclosed);
    assert_eq!(map.decode(&[0x41]), Some("A".to_string()));

    let unclosed_range = b"1 beginbfrange\n<0041> <0042> [<0058> <0059>]";
    let map = parse_to_unicode_cmap(unclosed_range);
    assert_eq!(
        map.decode(&[0x00, 0x41, 0x00, 0x42]),
        Some("XY".to_string())
    );
}
