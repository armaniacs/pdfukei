//! PBI-28/29: redaction format/color-space verification and residual leak handling.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdfukei::PdfukeiError;
use pdfukei::detector::PageOverride;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn left_only(redact: bool) -> SplitOptions {
    SplitOptions {
        no_visual: true,
        redact_hidden: redact,
        page_overrides: [(1, PageOverride::ForceLeftOnly)].into_iter().collect(),
        ..Default::default()
    }
}

fn compressed_stream(mut stream: Stream) -> Stream {
    let _ = stream.compress();
    stream
}

fn image_ops(width: i64, height: i64) -> Vec<Operation> {
    vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Integer(width),
                0.into(),
                0.into(),
                Object::Integer(height),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ]
}

fn build_pdf_with_ops(
    image: Stream,
    ops: Vec<Operation>,
    page_w: i64,
    page_h: i64,
    extra_page: Dictionary,
) -> (Vec<u8>, ObjectId) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(image));
    let content = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let mut page_dict = dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), page_w.into(), page_h.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => image_id },
        },
    };
    for (key, value) in extra_page.iter() {
        page_dict.set(key.clone(), value.clone());
    }
    let page_id = doc.add_object(page_dict);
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
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    (bytes, image_id)
}

fn build_pdf(image: Stream, ops: Vec<Operation>, page_w: i64, page_h: i64) -> (Vec<u8>, ObjectId) {
    build_pdf_with_ops(image, ops, page_w, page_h, Dictionary::new())
}

fn generic_stream(
    raw: Vec<u8>,
    width: usize,
    height: usize,
    color_space: Object,
    bpc: u32,
) -> Stream {
    compressed_stream(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => width as i64,
            "Height" => height as i64,
            "ColorSpace" => color_space,
            "BitsPerComponent" => i64::from(bpc),
        },
        raw,
    ))
}

fn image_streams(doc: &Document) -> Vec<(ObjectId, Stream)> {
    doc.objects
        .iter()
        .filter_map(|(id, obj)| {
            let stream = obj.as_stream().ok()?;
            if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image") {
                Some((*id, stream.clone()))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn generic_cmyk_crop_preserves_visible_components_and_drops_hidden() {
    let mut raw = Vec::new();
    let px: [[u8; 4]; 4] = [
        [10, 11, 12, 13],
        [20, 21, 22, 23],
        [30, 31, 32, 33],
        [40, 41, 42, 43],
    ];
    for _ in 0..2 {
        for p in px {
            raw.extend_from_slice(&p);
        }
    }
    let image = generic_stream(raw, 4, 2, Object::Name(b"DeviceCMYK".to_vec()), 8);
    let (pdf, old_id) = build_pdf(image, image_ops(4, 2), 4, 2);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    assert!(!doc.objects.contains_key(&old_id));
    let streams = image_streams(&doc);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(stream.dict.get(b"Width").unwrap().as_i64().unwrap(), 2);
    assert_eq!(stream.dict.get(b"Height").unwrap().as_i64().unwrap(), 2);
    assert_eq!(
        stream.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceCMYK"
    );
    let decoded = stream.decompressed_content().unwrap();
    let mut expected = Vec::new();
    for _ in 0..2 {
        expected.extend_from_slice(&px[0]);
        expected.extend_from_slice(&px[1]);
    }
    assert_eq!(decoded, expected, "hidden CMYK pixels must be removed");
}

#[test]
fn generic_16bit_gray_and_indexed_crop_are_pixel_exact() {
    // 16-bit big-endian grayscale: two 16-bit samples on the visible left half.
    let mut raw16 = Vec::new();
    for v in [0x0102u16, 0x0304, 0x0506, 0x0708] {
        raw16.extend_from_slice(&v.to_be_bytes());
    }
    let image16 = generic_stream(raw16, 4, 1, Object::Name(b"DeviceGray".to_vec()), 16);
    let (pdf, _) = build_pdf(image16, image_ops(4, 1), 4, 1);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let stream = &image_streams(&doc)[0].1;
    assert_eq!(stream.dict.get(b"Width").unwrap().as_i64().unwrap(), 2);
    let decoded = stream.decompressed_content().unwrap();
    assert_eq!(
        decoded,
        vec![0x01, 0x02, 0x03, 0x04],
        "16-bit visible samples must stay byte-identical"
    );

    // Indexed 8-bit color space: crop preserves visible palette indices only.
    let lookup = Object::String(
        vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9],
        lopdf::StringFormat::Literal,
    );
    let indexed = Object::Array(vec![
        Object::Name(b"Indexed".to_vec()),
        Object::Name(b"DeviceRGB".to_vec()),
        Object::Integer(3),
        lookup,
    ]);
    let image_idx = generic_stream(vec![1, 2, 3, 4], 4, 1, indexed, 8);
    let (pdf, _) = build_pdf(image_idx, image_ops(4, 1), 4, 1);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let stream = &image_streams(&doc)[0].1;
    assert_eq!(stream.dict.get(b"Width").unwrap().as_i64().unwrap(), 2);
    assert_eq!(stream.decompressed_content().unwrap(), vec![1, 2]);
}

#[test]
fn progressive_and_cmyk_jpeg_fail_closed_with_explicit_page_reason() {
    // Minimal progressive (SOF2) marker stream.
    let mut progressive = vec![0xFF, 0xD8, 0xFF, 0xC2, 0x00, 0x11];
    progressive.resize(21, 0);
    let jpeg = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 100,
            "Height" => 40,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        progressive,
    );
    let (pdf, _) = build_pdf(jpeg, image_ops(100, 40), 100, 40);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("progressive"),
        "{msg}"
    );

    // Minimal baseline SOF0 with 4 components (CMYK JPEG is explicitly unsupported).
    let mut cmyk = vec![0xFF, 0xD8, 0xFF, 0xC0];
    cmyk.extend_from_slice(&20u16.to_be_bytes());
    cmyk.extend_from_slice(&[8, 0, 40, 0, 100, 4]);
    for id in 1..=4u8 {
        cmyk.extend_from_slice(&[id, 0x11, 0]);
    }
    let jpeg = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 100,
            "Height" => 40,
            "ColorSpace" => "DeviceCMYK",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        cmyk,
    );
    let (pdf, _) = build_pdf(jpeg, image_ops(100, 40), 100, 40);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("page 1") && msg.contains("CMYK"), "{msg}");
}

#[test]
fn jbig2_jpx_and_ccitt_g3_fail_closed() {
    for (filter, reason) in [("JBIG2Decode", "JBIG2Decode"), ("JPXDecode", "JPXDecode")] {
        let stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 100,
                "Height" => 40,
                "ColorSpace" => "DeviceGray",
                "BitsPerComponent" => 1,
                "Filter" => filter,
            },
            b"junk".to_vec(),
        );
        let (pdf, _) = build_pdf(stream, image_ops(100, 40), 100, 40);
        let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("page 1") && msg.contains(reason), "{msg}");
    }

    let g3 = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 100,
            "Height" => 40,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 1,
            "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! { "K" => 0 },
        },
        b"junk".to_vec(),
    );
    let (pdf, _) = build_pdf(g3, image_ops(100, 40), 100, 40);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("page 1") && msg.contains("Group 4"), "{msg}");
}

#[test]
fn page_metadata_is_removed_and_cleaned_but_kept_without_redaction() {
    let image = generic_stream(
        vec![10, 20, 30, 40, 50, 60],
        2,
        1,
        Object::Name(b"DeviceRGB".to_vec()),
        8,
    );
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(image));
    let metadata_id = doc.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        b"<xmp>hidden-side metadata</xmp>".to_vec(),
    ));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: vec![
                Operation::new("q", vec![]),
                Operation::new(
                    "cm",
                    vec![2.into(), 0.into(), 0.into(), 1.into(), 0.into(), 0.into()],
                ),
                Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
                Operation::new("Q", vec![]),
            ],
        }
        .encode()
        .unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 2.into(), 1.into()],
        "Contents" => content_id,
        "Metadata" => metadata_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => image_id },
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
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    // Without --redact-hidden, the page metadata object is preserved.
    let (kept, _) = split_pdf_bytes(bytes.clone(), &left_only(false)).unwrap();
    let kept_page_id = *kept.get_pages().values().next().unwrap();
    assert!(kept.get_dictionary(kept_page_id).unwrap().has(b"Metadata"));
    assert!(kept.objects.contains_key(&metadata_id));
    assert_eq!(
        kept.objects
            .get(&metadata_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        b"<xmp>hidden-side metadata</xmp>"
    );

    // With --redact-hidden, page /Metadata reference and object are removed.
    let (redacted, _) = split_pdf_bytes(bytes, &left_only(true)).unwrap();
    let redacted_page_id = *redacted.get_pages().values().next().unwrap();
    assert!(
        !redacted
            .get_dictionary(redacted_page_id)
            .unwrap()
            .has(b"Metadata")
    );
    assert!(!redacted.objects.contains_key(&metadata_id));
    assert!(!redacted.objects.contains_key(&image_id));
}

#[test]
fn ocr_transparent_text_page_fails_closed_with_explicit_reason() {
    let image = generic_stream(
        vec![10, 20, 30, 40, 50, 60],
        2,
        1,
        Object::Name(b"DeviceRGB".to_vec()),
        8,
    );
    let mut ops = image_ops(2, 1);
    ops.extend([
        Operation::new("BT", vec![]),
        Operation::new("Tr", vec![3.into()]),
        Operation::new(
            "Tj",
            vec![Object::String(
                b"hidden OCR text".to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ),
        Operation::new("ET", vec![]),
    ]);
    let (pdf, _) = build_pdf(image, ops, 2, 1);

    // Without --redact-hidden the page is processed normally.
    assert!(split_pdf_bytes(pdf.clone(), &left_only(false)).is_ok());

    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("OCR") && msg.contains("text"),
        "transparent text must fail closed with page/reason: {msg}"
    );
}
