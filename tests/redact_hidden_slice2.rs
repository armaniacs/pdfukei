//! Integration tests for `--redact-hidden` Slice 2 (placement, shared XObjects,
//! inline images, multiple images/tiles, CCITT stencils, mirror/90-degree).

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdfukei::PdfukeiError;
use pdfukei::detector::PageOverride;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

const W: usize = 100;
const H: usize = 40;

fn opts(overrides: &[(usize, PageOverride)], redact_hidden: bool) -> SplitOptions {
    SplitOptions {
        no_visual: true,
        redact_hidden,
        page_overrides: overrides.iter().cloned().collect(),
        ..SplitOptions::default()
    }
}

fn left_only(redact: bool) -> SplitOptions {
    opts(&[(1, PageOverride::ForceLeftOnly)], redact)
}

fn right_only(redact: bool) -> SplitOptions {
    opts(&[(1, PageOverride::ForceRightOnly)], redact)
}

fn flate(bytes: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(bytes).unwrap();
    enc.finish().unwrap()
}

fn rgb_image(raw: Vec<u8>) -> Stream {
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => W as i64,
            "Height" => H as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        },
        raw,
    );
    let _ = stream.compress();
    stream
}

fn rgb_split_colors() -> Vec<u8> {
    let mut raw = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            if x < W / 2 {
                raw.extend_from_slice(&[220, 20, 20]);
            } else if (60..85).contains(&x) && (10..30).contains(&y) {
                raw.extend_from_slice(&[0, 255, 0]);
            } else {
                raw.extend_from_slice(&[0, 0, 220]);
            }
        }
    }
    raw
}

fn rgb_top_bottom() -> Vec<u8> {
    let mut raw = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for _x in 0..W {
            if y < H / 2 {
                raw.extend_from_slice(&[220, 20, 20]);
            } else {
                raw.extend_from_slice(&[0, 0, 220]);
            }
        }
    }
    raw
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

fn finish_single_page(
    mut doc: Document,
    media: [i64; 4],
    rotate: Option<i64>,
    content: Vec<u8>,
    xobjects: Dictionary,
) -> Vec<u8> {
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let mut page = dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => media.iter().map(|&v| Object::Integer(v)).collect::<Vec<_>>(),
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => Object::Dictionary(xobjects),
        },
    };
    if let Some(rot) = rotate {
        page.set("Rotate", rot);
    }
    let page_id = doc.add_object(page);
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
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn single_image_pdf(matrix: &str, image: Stream) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let image_id = doc.add_object(Object::Stream(image));
    let xobjects = dictionary! { "Im0" => image_id };
    let content = format!("q {matrix} cm /Im0 Do Q").into_bytes();
    finish_single_page(doc, [0, 0, 100, 40], None, content, xobjects)
}

fn parse_matrix(ops: &[Object]) -> [f64; 6] {
    let mut v = [0.0; 6];
    for (slot, obj) in v.iter_mut().zip(ops) {
        *slot = match obj {
            Object::Integer(i) => *i as f64,
            Object::Real(f) => *f,
            _ => panic!("matrix operand is not numeric"),
        };
    }
    v
}

fn mul_matrix(outer: [f64; 6], inner: [f64; 6]) -> [f64; 6] {
    [
        outer[0] * inner[0] + outer[2] * inner[1],
        outer[1] * inner[0] + outer[3] * inner[1],
        outer[0] * inner[2] + outer[2] * inner[3],
        outer[1] * inner[2] + outer[3] * inner[3],
        outer[0] * inner[4] + outer[2] * inner[5] + outer[4],
        outer[1] * inner[4] + outer[3] * inner[5] + outer[5],
    ]
}

/// Bounding box of every image/XObject draw in user space, in draw order.
fn draw_bboxes(doc: &Document) -> Vec<(f64, f64, f64, f64)> {
    let page_id = *doc.get_pages().values().next().unwrap();
    let bytes = doc.get_page_content(page_id);
    let content = Content::decode(&bytes).unwrap();
    let mut stack: Vec<[f64; 6]> = Vec::new();
    let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut boxes = Vec::new();
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            "cm" => ctm = mul_matrix(ctm, parse_matrix(&op.operands)),
            "Do" => {
                let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
                let mut min_x = f64::INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                for (x, y) in corners {
                    let px = ctm[0] * x + ctm[2] * y + ctm[4];
                    let py = ctm[1] * x + ctm[3] * y + ctm[5];
                    min_x = min_x.min(px);
                    min_y = min_y.min(py);
                    max_x = max_x.max(px);
                    max_y = max_y.max(py);
                }
                boxes.push((min_x, min_y, max_x, max_y));
            }
            _ => {}
        }
    }
    boxes
}

#[test]
fn partial_placement_crops_to_kept_intersection_and_adjusts_placement() {
    // Image spans x=25..75; keep left half x=0..50. Only columns 0..50
    // (the left half of the source image) are visible.
    let pdf = single_image_pdf("50 0 0 40 25 0", rgb_image(rgb_split_colors()));
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            px[0] > 150 && px[2] < 50,
            "hidden right-half pixel survived: {px:?}"
        );
    }
    let boxes = draw_bboxes(&out);
    assert_eq!(boxes.len(), 1);
    let (x0, y0, x1, y1) = boxes[0];
    assert!((x0 - 25.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 50.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 40.0).abs() < 1e-6, "{y1}");
}

#[test]
fn off_page_placement_removes_off_page_pixels_and_empty_overlap_draw() {
    // Image spans x=-50..50; page left 0..50 shows source columns 50..100.
    let pdf = single_image_pdf("100 0 0 40 -50 0", rgb_image(rgb_split_colors()));
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            !(px[0] > 150 && px[1] < 50 && px[2] < 50),
            "off-page/hidden red pixel survived: {px:?}"
        );
    }
    let (x0, _, x1, _) = draw_bboxes(&out)[0];
    assert!((x0 - 0.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 50.0).abs() < 1e-6, "{x1}");

    // Keeping the right half (x=50..100) has no overlap with the image at
    // all: the draw and image must be removed.
    let pdf = single_image_pdf("100 0 0 40 -50 0", rgb_image(rgb_split_colors()));
    let (out, _) = split_pdf_bytes(pdf, &right_only(true)).unwrap();
    assert!(image_streams(&out).is_empty());
    assert!(draw_bboxes(&out).is_empty());
}

#[test]
fn multiple_images_on_page_are_all_redacted() {
    let make_tail_image = |visible_cols: usize, hidden: [u8; 3]| {
        let mut raw = Vec::with_capacity(W * H * 3);
        for _ in 0..H {
            for x in 0..W {
                if x < visible_cols {
                    raw.extend_from_slice(&[220, 20, 20]);
                } else {
                    raw.extend_from_slice(&hidden);
                }
            }
        }
        raw
    };
    let mut doc = Document::with_version("1.5");
    // A covers x=0..60 (visible fraction 50/60 -> 83 columns).
    let a_id = doc.add_object(Object::Stream(rgb_image(make_tail_image(83, [0, 0, 220]))));
    // B covers x=40..100 (visible fraction 10/60 -> 16 columns).
    let b_id = doc.add_object(Object::Stream(rgb_image(make_tail_image(16, [0, 220, 0]))));
    let xobjects = dictionary! {
        "A" => a_id,
        "B" => b_id,
    };
    let content = b"q 60 0 0 40 0 0 cm /A Do Q q 60 0 0 40 40 0 cm /B Do Q".to_vec();
    let pdf = finish_single_page(doc, [0, 0, 100, 40], None, content, xobjects);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 2, "both partially visible images remain");
    let mut widths: Vec<i64> = streams
        .iter()
        .map(|(_, stream)| stream.dict.get(b"Width").and_then(Object::as_i64).unwrap())
        .collect();
    widths.sort();
    assert_eq!(widths, vec![16, 83]);
    for (_, stream) in &streams {
        let raw = stream.decompressed_content().unwrap();
        for px in raw.chunks(3) {
            assert!(
                px[0] > 150 && px[1] < 50 && px[2] < 50,
                "hidden-side pixel survived in multi-image redaction: {px:?}"
            );
        }
    }
    let boxes = draw_bboxes(&out);
    assert_eq!(boxes.len(), 2);
    for (x0, _, x1, _) in boxes {
        assert!(x0 >= -1e-6 && x1 <= 50.0 + 1e-6, "draw {x0}..{x1}");
    }
}

fn build_ccitt_mask(rows: &[Vec<bool>], width: usize, height: usize) -> Stream {
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in rows {
        let pels = row.iter().map(|&black| {
            if black {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        encoder.encode_line(pels, width as u32).unwrap();
    }
    let bytes = encoder.finish().unwrap().finish();
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width as i64,
        "Height" => height as i64,
        "ImageMask" => true,
        "Filter" => "CCITTFaxDecode",
        "DecodeParms" => dictionary! {
            "K" => -1,
            "Columns" => width as i64,
            "Rows" => height as i64,
        },
    };
    Stream::new(dict, bytes)
}

fn decode_ccitt_rows(stream: &Stream, width: usize, height: usize) -> Vec<Vec<bool>> {
    let mut rows = Vec::new();
    let ok = fax::decoder::decode_g4(
        stream.content.iter().copied(),
        width as u32,
        Some(height as u32),
        |transitions| {
            rows.push(
                fax::decoder::pels(transitions, width as u32)
                    .map(|c| matches!(c, fax::Color::Black))
                    .collect(),
            );
        },
    );
    assert!(ok.is_some());
    assert_eq!(rows.len(), height);
    rows
}

#[test]
fn multiple_ccitt_stencils_and_rotated_page_remove_hidden_masks() {
    let make_mask = |seed: usize| {
        let mut rows = Vec::with_capacity(H);
        for y in 0..H {
            let mut row = vec![false; W];
            for (x, bit) in row.iter_mut().enumerate() {
                if y < H / 2 {
                    // Hidden top half (cropped away for /Rotate 90 left-only).
                    *bit = false;
                } else {
                    *bit = ((x + seed + y) / 5).is_multiple_of(2);
                }
            }
            rows.push(row);
        }
        rows
    };
    let mask_a = make_mask(0);
    let mask_b = make_mask(1);
    let mut doc = Document::with_version("1.5");
    let a_id = doc.add_object(Object::Stream(build_ccitt_mask(&mask_a, W, H)));
    let b_id = doc.add_object(Object::Stream(build_ccitt_mask(&mask_b, W, H)));
    let xobjects = dictionary! { "M0" => a_id, "M1" => b_id };
    // Two stencils drawn over the full page on a /Rotate 90 page.
    let content = b"q 100 0 0 40 0 0 cm /M0 Do Q q 100 0 0 40 0 0 cm /M1 Do Q".to_vec();
    let pdf = finish_single_page(doc, [0, 0, 100, 40], Some(90), content, xobjects);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 2, "both stencils remain");
    let mut decoded_sets = Vec::new();
    for (_, stream) in &streams {
        assert_eq!(
            stream.dict.get(b"ImageMask").unwrap(),
            &Object::Boolean(true)
        );
        let width = stream.dict.get(b"Width").and_then(Object::as_i64).unwrap() as usize;
        let height = stream.dict.get(b"Height").and_then(Object::as_i64).unwrap() as usize;
        assert_eq!(width, W);
        assert_eq!(height, H / 2, "hidden rotated rows must be cropped");
        decoded_sets.push(decode_ccitt_rows(stream, width, height));
    }
    // The kept bottom half rows (H/2+1..H) must match the original pattern
    // for each stencil; the hidden all-white/all-black rows are gone.
    assert!(decoded_sets.contains(&mask_a[H / 2..].to_vec()));
    assert!(decoded_sets.contains(&mask_b[H / 2..].to_vec()));
}

#[test]
fn mirrored_placement_crops_hidden_image_half() {
    // Horizontal mirror: page x=0..50 shows source columns 50..100.
    let pdf = single_image_pdf("-100 0 0 40 100 0", rgb_image(rgb_split_colors()));
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            !(px[0] > 150 && px[1] < 50 && px[2] < 50),
            "hidden red pixel survived mirrored placement: {px:?}"
        );
    }
    let (x0, y0, x1, y1) = draw_bboxes(&out)[0];
    assert!((x0 - 0.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 50.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 40.0).abs() < 1e-6, "{y1}");
}

#[test]
fn ninety_degree_placement_crops_hidden_rows() {
    // Rotate the 100x40 image 90 degrees onto a 40x100 page; left half of the
    // page (x=0..20) shows the top half rows of the source image.
    let mut doc = Document::with_version("1.5");
    let image_id = doc.add_object(Object::Stream(rgb_image(rgb_top_bottom())));
    let xobjects = dictionary! { "Im0" => image_id };
    let content = b"q 0 100 -40 0 40 0 cm /Im0 Do Q".to_vec();
    let pdf = finish_single_page(doc, [0, 0, 40, 100], None, content, xobjects);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(W as i64)
    );
    assert_eq!(
        stream.dict.get(b"Height").and_then(Object::as_i64).ok(),
        Some((H / 2) as i64)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            !(px[2] > 150 && px[0] < 50),
            "hidden blue row survived 90-degree placement: {px:?}"
        );
    }
    let (x0, y0, x1, y1) = draw_bboxes(&out)[0];
    assert!((x0 - 0.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 20.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 100.0).abs() < 1e-6, "{y1}");
}

#[test]
fn sheared_placement_is_rejected_with_reason() {
    let pdf = single_image_pdf("100 10 0 40 0 0", rgb_image(rgb_split_colors()));
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("sheared"),
        "unexpected message: {msg}"
    );
}

#[test]
fn inline_flate_image_is_converted_to_redacted_xobject() {
    let raw = rgb_split_colors();
    let compressed = flate(&raw);
    let mut content =
        b"q 100 0 0 40 0 0 cm BI /W 100 /H 40 /CS /RGB /BPC 8 /F /FlateDecode ID ".to_vec();
    content.extend_from_slice(&compressed);
    content.extend_from_slice(b" EI Q");
    let doc = Document::with_version("1.5");
    let pdf = finish_single_page(doc, [0, 0, 100, 40], None, content, Dictionary::new());
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1, "inline image must become one XObject");
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let pixels = stream.decompressed_content().unwrap();
    for px in pixels.chunks(3) {
        assert!(
            px[0] > 150 && px[2] < 50,
            "hidden inline pixel survived: {px:?}"
        );
    }
    // The content stream must now draw the replacement XObject with no BI.
    let page_id = *out.get_pages().values().next().unwrap();
    let page_content = out.get_page_content(page_id);
    assert!(!page_content.windows(2).any(|w| w == b"BI"));
    let decoded = Content::decode(&page_content).unwrap();
    assert!(decoded.operations.iter().any(|op| op.operator == "Do"));
}

#[test]
fn unextractable_inline_image_fails_with_page_reason() {
    // CCITT inline images cannot be length-delimited by the content parser;
    // the page must fail closed instead of silently keeping the image bytes.
    let mut content = b"q 100 0 0 40 0 0 cm BI /W 100 /H 40 /IM true /F /CCF ID ".to_vec();
    content.extend_from_slice(&[0u8; 16]);
    content.extend_from_slice(b" EI Q");
    let doc = Document::with_version("1.5");
    let pdf = finish_single_page(doc, [0, 0, 100, 40], None, content, Dictionary::new());
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("inline image"),
        "unexpected message: {msg}"
    );
}

#[test]
fn shared_image_pages_get_independent_redactions() {
    let mut doc = Document::with_version("1.5");
    let image_id = doc.add_object(Object::Stream(rgb_image(rgb_split_colors())));
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let make_page = |parent: ObjectId| {
        dictionary! {
            "Type" => "Page",
            "Parent" => parent,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
            "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
        }
    };
    let page_a = doc.add_object(make_page(pages_id));
    let page_b = doc.add_object(make_page(pages_id));
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_a), Object::Reference(page_b)],
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let options = opts(
        &[
            (1, PageOverride::ForceLeftOnly),
            (2, PageOverride::ForceRightOnly),
        ],
        true,
    );
    let (out, _) = split_pdf_bytes(pdf, &options).unwrap();
    assert!(!out.objects.contains_key(&image_id));
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 2, "one independent redacted image per page");
    let mut saw_left = false;
    let mut saw_right = false;
    for (id, stream) in &streams {
        assert_ne!(*id, image_id);
        assert_eq!(
            stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
            Some(50)
        );
        let raw = stream.decompressed_content().unwrap();
        let has_left_color = raw.chunks(3).any(|px| px[0] > 150 && px[2] < 50);
        let has_right_color = raw.chunks(3).any(|px| px[2] > 150 || px[1] > 200);
        if has_left_color {
            saw_left = true;
            assert!(!has_right_color, "left-only page kept hidden right pixels");
        }
        if has_right_color {
            saw_right = true;
            assert!(!has_left_color, "right-only page kept hidden left pixels");
        }
    }
    assert!(
        saw_left && saw_right,
        "each page must keep its visible half"
    );
}

#[test]
fn ccitt_right_only_crops_right_half_pixel_exactly() {
    let mut rows = Vec::with_capacity(H);
    for y in 0..H {
        let mut row = vec![false; W];
        for (x, bit) in row.iter_mut().enumerate() {
            *bit = if x < W / 2 {
                (x / 3) % 2 == 0
            } else {
                ((x + y) / 5) % 2 == 0
            };
        }
        rows.push(row);
    }
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in &rows {
        let pels = row.iter().map(|&black| {
            if black {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        encoder.encode_line(pels, W as u32).unwrap();
    }
    let bytes = encoder.finish().unwrap().finish();
    let stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => W as i64,
            "Height" => H as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 1,
            "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! { "K" => -1, "Columns" => W as i64, "Rows" => H as i64 },
        },
        bytes,
    );
    let pdf = single_image_pdf("100 0 0 40 0 0", stream);
    let (out, _) = split_pdf_bytes(pdf, &right_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let decoded = decode_ccitt_rows(stream, 50, H);
    for y in 0..H {
        assert_eq!(decoded[y], rows[y][50..].to_vec(), "row {y}");
    }
}

#[test]
fn same_image_drawn_twice_with_different_visible_regions_blanks_hidden_pixels() {
    // One shared XObject is drawn twice over the page left half with different
    // placement offsets: draw A sees image u=0..0.5, draw B sees u=0..0.4.
    // Image columns 50..100 are hidden in both draws and must be blanked while
    // columns 0..50 stay intact for both visible draws.
    let mut raw = Vec::with_capacity(W * H * 3);
    for _y in 0..H {
        for x in 0..W {
            if x < W / 2 {
                raw.extend_from_slice(&[210, 30, 30]);
            } else {
                raw.extend_from_slice(&[20, 20, 210]);
            }
        }
    }
    let mut doc = Document::with_version("1.5");
    let image_id = doc.add_object(Object::Stream(rgb_image(raw)));
    let xobjects = dictionary! { "Im0" => image_id };
    let content = b"q 100 0 0 40 0 0 cm /Im0 Do Q q 100 0 0 40 10 0 cm /Im0 Do Q".to_vec();
    let pdf = finish_single_page(doc, [0, 0, 100, 40], None, content, xobjects);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let stream = &streams[0].1;
    // Different visible rects => dimensions stay unchanged and hidden-in-all
    // pixels are blanked, visible pixels stay.
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(W as i64)
    );
    let raw = stream.decompressed_content().unwrap();
    for (i, px) in raw.chunks(3).enumerate() {
        let x = i % W;
        if x < W / 2 {
            assert_eq!(px, [210, 30, 30], "visible pixel changed at x={x}");
        } else {
            assert_eq!(px, [0, 0, 0], "hidden-in-all pixel survived at x={x}");
        }
    }
    // Multiple draw ops remain; dimensions were not cropped, so no scale
    // wrapper is needed for either draw.
    assert_eq!(draw_bboxes(&out).len(), 2);
}
