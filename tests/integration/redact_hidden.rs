//! Integration tests for `--redact-hidden` Slice 1 (core image redaction).

use std::io::Write;

use dct_io::read_coefficients;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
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

fn rgb_spread() -> Vec<u8> {
    let mut raw = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            if x < W / 2 {
                if (x / 10) % 2 == 0 {
                    raw.extend_from_slice(&[220, 20, 20]);
                } else {
                    raw.extend_from_slice(&[80, 20, 20]);
                }
            } else if (60..85).contains(&x) && (10..30).contains(&y) {
                raw.extend_from_slice(&[0, 255, 0]);
            } else {
                raw.extend_from_slice(&[0, 0, 220]);
            }
        }
    }
    raw
}

fn flate(bytes: Vec<u8>) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&bytes).unwrap();
    enc.finish().unwrap()
}

fn build_pdf_with_image_stream(image: Stream, extra_content: &str) -> (Vec<u8>, ObjectId) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(image));
    let content_bytes = format!("q 100 0 0 40 0 0 cm /Im0 Do Q\n{extra_content}");
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: Vec::<Operation>::new(),
        }
        .encode()
        .unwrap(),
    ));
    doc.objects.insert(
        content_id,
        Object::Stream(Stream::new(dictionary! {}, content_bytes.into_bytes())),
    );
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_id,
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
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    (bytes, image_id)
}

fn build_pdf(image: Stream) -> (Vec<u8>, ObjectId) {
    build_pdf_with_image_stream(image, "")
}

fn generic_image_stream(raw: Vec<u8>, width: usize, height: usize) -> Stream {
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width as i64,
        "Height" => height as i64,
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
    };
    let mut stream = Stream::new(dict, raw);
    let _ = stream.compress();
    stream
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

fn assert_rgb_has_no_hidden_left(doc: &Document) {
    let streams = image_streams(doc);
    assert_eq!(streams.len(), 1, "only the redacted image should remain");
    let (_, stream) = &streams[0];
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            !(px[0] == 0 && px[2] > 150) && !(px[1] > 200 && px[0] < 30),
            "hidden blue/green pixel survived: {px:?}"
        );
        assert!(px[0] > 50, "visible red pixel should remain: {px:?}");
    }
}

fn assert_rgb_has_no_hidden_right(doc: &Document) {
    let streams = image_streams(doc);
    assert_eq!(streams.len(), 1);
    let (_, stream) = &streams[0];
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let raw = stream.decompressed_content().unwrap();
    for px in raw.chunks(3) {
        assert!(
            !(px[0] > 150 && px[1] < 40 && px[2] < 40),
            "hidden red pixel survived: {px:?}"
        );
    }
}

#[test]
fn flate_raw_left_only_removes_hidden_half_and_old_image_object() {
    let raw = rgb_spread();
    let image = generic_image_stream(raw, W, H);
    let (pdf, old_image_id) = build_pdf(image);
    let (doc, _report) = split_pdf_bytes(pdf.clone(), &left_only(true)).unwrap();
    assert_rgb_has_no_hidden_left(&doc);
    assert!(
        !doc.objects.contains_key(&old_image_id),
        "old image object must be removed from xref"
    );

    // Without the flag the output stays unchanged and keeps the full image.
    let input_doc = Document::load_mem(&pdf).unwrap();
    let original_content = input_doc
        .get_object(old_image_id)
        .unwrap()
        .as_stream()
        .unwrap()
        .content
        .clone();
    let (no_redact, _) = split_pdf_bytes(pdf.clone(), &left_only(false)).unwrap();
    assert_eq!(image_streams(&no_redact).len(), 1);
    assert_eq!(
        image_streams(&no_redact)[0]
            .1
            .dict
            .get(b"Width")
            .and_then(Object::as_i64)
            .ok(),
        Some(W as i64)
    );
    assert_eq!(
        image_streams(&no_redact)[0].1.content,
        original_content,
        "without --redact-hidden the original compressed stream must stay byte-identical"
    );
}

#[test]
fn flate_right_only_removes_hidden_left_half() {
    let image = generic_image_stream(rgb_spread(), W, H);
    let (pdf, _) = build_pdf(image);
    let (doc, _) = split_pdf_bytes(pdf, &right_only(true)).unwrap();
    assert_rgb_has_no_hidden_right(&doc);
}

#[test]
fn flate_png_up_predictor_is_cropped_pixel_exactly() {
    let raw = rgb_spread();
    let row_len = W * 3;
    let mut predicted = Vec::new();
    let mut previous = vec![0u8; row_len];
    for y in 0..H {
        let row = &raw[y * row_len..(y + 1) * row_len];
        predicted.push(2u8); // PNG Up filter
        for x in 0..row_len {
            predicted.push(row[x].wrapping_sub(previous[x]));
        }
        previous = row.to_vec();
    }
    let compressed = flate(predicted);
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => W as i64,
        "Height" => H as i64,
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
        "Filter" => "FlateDecode",
        "DecodeParms" => dictionary! {
            "Predictor" => 15,
            "Colors" => 3,
            "BitsPerComponent" => 8,
            "Columns" => W as i64,
        },
    };
    let image = Stream::new(dict, compressed);
    let (pdf, _) = build_pdf(image);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    assert_rgb_has_no_hidden_left(&doc);
    let streams = image_streams(&doc);
    let (_, stream) = &streams[0];
    assert!(
        stream.dict.get(b"DecodeParms").is_err(),
        "predictor params must be dropped after re-encoding raw samples"
    );
}

fn build_ccitt_image(rows: &[Vec<bool>], width: usize, height: usize) -> Stream {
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
        "ColorSpace" => "DeviceGray",
        "BitsPerComponent" => 1,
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
fn ccitt_g4_left_only_crops_bitmap_pixel_exactly() {
    let mut rows = Vec::with_capacity(H);
    for y in 0..H {
        let mut row = vec![false; W];
        for (x, bit) in row.iter_mut().enumerate() {
            if x < W / 2 {
                *bit = (x / 7) % 2 == 0;
            } else {
                *bit = (60..90).contains(&x) && (5..35).contains(&y);
            }
        }
        rows.push(row);
    }
    let image = build_ccitt_image(&rows, W, H);
    let (pdf, old_image_id) = build_pdf(image);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&doc);
    assert_eq!(streams.len(), 1);
    let (_, stream) = &streams[0];
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let decoded = decode_ccitt_rows(stream, 50, H);
    for y in 0..H {
        assert_eq!(decoded[y], rows[y][..50].to_vec(), "row {y}");
    }
    assert!(!doc.objects.contains_key(&old_image_id));
}

fn build_jpeg_image(bytes: Vec<u8>, width: usize, height: usize, cs: &str) -> Stream {
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width as i64,
        "Height" => height as i64,
        "ColorSpace" => cs,
        "BitsPerComponent" => 8,
        "Filter" => "DCTDecode",
    };
    Stream::new(dict, bytes)
}

fn assert_jpeg_hidden_blocks_removed(original: &[u8], redacted: &[u8]) {
    let orig_info = dct_io::inspect(original).unwrap();
    let before = read_coefficients(original).unwrap();
    let after = read_coefficients(redacted).unwrap();
    assert_eq!(after.components.len(), before.components.len());
    let max_h = orig_info.components.iter().map(|c| c.h_samp).max().unwrap() as usize;
    let max_v = orig_info.components.iter().map(|c| c.v_samp).max().unwrap() as usize;
    let mcu_cols = (orig_info.width as usize).div_ceil(max_h * 8);
    let mcu_rows = (orig_info.height as usize).div_ceil(max_v * 8);
    let half_w = orig_info.width as f64 * 0.5;
    let height = orig_info.height as f64;
    let mut changed_boundary = false;
    for (ci, comp_info) in orig_info.components.iter().enumerate() {
        let h = comp_info.h_samp as usize;
        let v = comp_info.v_samp as usize;
        let block_cols = mcu_cols * h;
        let block_rows = mcu_rows * v;
        let block_w_full = (max_h as f64 / h as f64) * 8.0;
        let block_h_full = (max_v as f64 / v as f64) * 8.0;
        for by in 0..block_rows {
            for bx in 0..block_cols {
                let idx = ((by / v) * mcu_cols + (bx / h)) * (h * v) + (by % v) * h + (bx % h);
                let fx0 = bx as f64 * block_w_full;
                let fx1 = (bx + 1) as f64 * block_w_full;
                let fy0 = by as f64 * block_h_full;
                let fy1 = (by + 1) as f64 * block_h_full;
                let overlap =
                    fx1 > 1e-6 && fx0 < half_w - 1e-6 && fy1 > 1e-6 && fy0 < height - 1e-6;
                if !overlap {
                    assert_eq!(
                        after.components[ci].blocks[idx], [0i16; 64],
                        "hidden block ({ci},{bx},{by}) must be zeroed"
                    );
                }
                let fully_visible =
                    fx0 >= -1e-6 && fx1 <= half_w + 1e-6 && fy0 >= -1e-6 && fy1 <= height + 1e-6;
                if fully_visible {
                    assert_eq!(
                        after.components[ci].blocks[idx], before.components[ci].blocks[idx],
                        "visible block ({ci},{bx},{by}) must stay byte-exact"
                    );
                }
                if overlap
                    && !fully_visible
                    && after.components[ci].blocks[idx] != before.components[ci].blocks[idx]
                {
                    changed_boundary = true;
                }
            }
        }
    }
    assert!(changed_boundary, "boundary block should be re-encoded");
}

#[test]
fn jpeg_baseline_gray_zeros_hidden_blocks_and_reencodes_boundary() {
    let original = include_bytes!("../fixtures/redact_gray.jpg").to_vec();
    let image = build_jpeg_image(original.clone(), W, H, "DeviceGray");
    let (pdf, old_image_id) = build_pdf(image);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&doc);
    assert_eq!(streams.len(), 1);
    let (new_id, stream) = &streams[0];
    assert_ne!(*new_id, old_image_id);
    assert_eq!(
        stream.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(W as i64)
    );
    assert_jpeg_hidden_blocks_removed(&original, &stream.content);
    assert!(!doc.objects.contains_key(&old_image_id));
}

#[test]
fn jpeg_baseline_color_420_zeros_hidden_blocks_and_reencodes_boundary() {
    let original = include_bytes!("../fixtures/redact_color_420.jpg").to_vec();
    let image = build_jpeg_image(original.clone(), W, H, "DeviceRGB");
    let (pdf, _) = build_pdf(image);
    let (doc, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&doc);
    assert_eq!(streams.len(), 1);
    assert_jpeg_hidden_blocks_removed(&original, &streams[0].1.content);
}

#[test]
fn smask_is_cropped_with_the_base_image() {
    let mut raw = Vec::with_capacity(W * H * 3);
    let mut mask = Vec::with_capacity(W * H);
    for _y in 0..H {
        for x in 0..W {
            if x < W / 2 {
                raw.extend_from_slice(&[200, 30, 30]);
                mask.push(200);
            } else {
                raw.extend_from_slice(&[0, 0, 220]);
                mask.push(10);
            }
        }
    }
    let mask_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => W as i64,
            "Height" => H as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
        },
        mask,
    );
    let mut doc = Document::with_version("1.5");
    let mask_id = doc.add_object(Object::Stream(mask_stream));
    let mut image = generic_image_stream(raw, W, H);
    image.dict.set("SMask", Object::Reference(mask_id));
    let image_id = doc.add_object(Object::Stream(image));
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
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
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 2, "base image + SMask");
    assert!(!out.objects.contains_key(&mask_id));
    let base = streams
        .iter()
        .find(|(_, s)| s.dict.get(b"SMask").is_ok())
        .expect("base image with new SMask");
    let smask_ref = base
        .1
        .dict
        .get(b"SMask")
        .and_then(Object::as_reference)
        .unwrap();
    let smask = out.get_object(smask_ref).unwrap().as_stream().unwrap();
    assert_eq!(
        smask.dict.get(b"Width").and_then(Object::as_i64).ok(),
        Some(50)
    );
    let mask_raw = smask.decompressed_content().unwrap();
    assert!(
        mask_raw.iter().all(|&v| v > 150),
        "hidden mask values must be gone"
    );
    assert!(smask.dict.get(b"DecodeParms").is_err());
}

#[test]
fn shared_image_keeps_original_for_other_page() {
    // Two pages sharing one image XObject: page 1 is left-only (target),
    // page 2 is kept as a single page and still needs the full image.
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(generic_image_stream(rgb_spread(), W, H)));
    let content_a = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let content_b = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let page_a = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_a,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
    });
    let page_b = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_b,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
    });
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
            (2, PageOverride::ForceKeep),
        ],
        true,
    );
    let (out, _) = split_pdf_bytes(pdf, &options).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 2, "redacted image + shared original");
    assert!(
        streams.iter().any(|(id, _)| *id == image_id),
        "shared old image must remain for page 2"
    );
    let widths: Vec<i64> = streams
        .iter()
        .map(|(_, s)| s.dict.get(b"Width").and_then(Object::as_i64).unwrap())
        .collect();
    assert!(widths.contains(&50) && widths.contains(&100), "{widths:?}");
}

#[test]
fn unsupported_images_and_pages_fail_with_page_reason() {
    let jpx = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => W as i64,
            "Height" => H as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "JPXDecode",
        },
        b"junk".to_vec(),
    );
    let (pdf, _) = build_pdf(jpx);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(msg.contains("page 1") && msg.contains("JPXDecode"), "{msg}");
    assert_eq!(
        msg.matches("Cannot remove hidden-side image data").count(),
        1,
        "internal redaction errors must not be double-wrapped: {msg}"
    );

    let image = generic_image_stream(rgb_spread(), W, H);
    let (pdf, _) = build_pdf_with_image_stream(image.clone(), "BT (hidden text) Tj ET");
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("text"), "{err}");

    // Multiple draws of the same image are supported and redacted.
    let (pdf, _) = build_pdf_with_image_stream(image, "q 100 0 0 40 0 0 cm /Im0 Do Q");
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    assert_rgb_has_no_hidden_left(&out);
}

#[test]
fn partial_placement_succeeds_and_annotations_fail() {
    // Image covers only the left half of the page, fully inside the kept
    // CropBox: partial placement now succeeds without touching hidden data.
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(generic_image_stream(rgb_spread(), W, H)));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"q 50 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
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
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let (x0, y0, x1, y1) = draw_bbox_in_user_space(&out);
    assert!((x0 - 0.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 50.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 40.0).abs() < 1e-6, "{y1}");
}

#[test]
fn annotations_fail_and_rotated_page_crops_visually_hidden_rows() {
    // Annotations are rejected.
    let (pdf, _) = build_pdf(generic_image_stream(rgb_spread(), W, H));
    let mut doc = Document::load_mem(&pdf).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    {
        let page = doc.get_dictionary_mut(page_id).unwrap();
        page.set("Annots", Object::Array(vec![Object::Integer(1)]));
    }
    let mut annotated = Vec::new();
    doc.save_to(&mut annotated).unwrap();
    let err = split_pdf_bytes(annotated, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("annotations"), "{err}");

    // /Rotate 90: visual left corresponds to the lower user-space Y half,
    // i.e. the bottom half of the image rows. The cropped image must keep
    // only those rows and adjust its placement matrix accordingly.
    let mut raw = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for _x in 0..W {
            if y < H / 2 {
                raw.extend_from_slice(&[0, 0, 220]);
            } else {
                raw.extend_from_slice(&[220, 20, 20]);
            }
        }
    }
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(generic_image_stream(raw, W, H)));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Rotate" => 90,
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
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
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    assert_eq!(streams.len(), 1);
    let (_, stream) = &streams[0];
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
            px[0] > 150 && px[2] < 50,
            "hidden blue row survived: {px:?}"
        );
    }
    let (x0, y0, x1, y1) = draw_bbox_in_user_space(&out);
    assert!((x0 - 0.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 100.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 20.0).abs() < 1e-6, "{y1}");
}

#[test]
fn redaction_requires_matching_page_decision() {
    // A ForceKeep page has no hidden side; --redact-hidden leaves it intact.
    let (pdf, _) = build_pdf(generic_image_stream(rgb_spread(), W, H));
    let keep = opts(&[(1, PageOverride::ForceKeep)], true);
    let (mut doc, _) = split_pdf_bytes(pdf.clone(), &keep).unwrap();
    let streams = image_streams(&doc);
    assert_eq!(
        streams[0]
            .1
            .dict
            .get(b"Width")
            .and_then(Object::as_i64)
            .ok(),
        Some(W as i64)
    );
    // Sanity: no redaction side effects byte-wise when there is no target.
    let plain = opts(&[(1, PageOverride::ForceKeep)], false);
    let (mut doc2, _) = split_pdf_bytes(pdf, &plain).unwrap();
    let mut b1 = Vec::new();
    let mut b2 = Vec::new();
    doc.save_to(&mut b1).unwrap();
    doc2.save_to(&mut b2).unwrap();
    assert_eq!(b1, b2);
}

#[test]
fn e2e_cli_redact_hidden_crops_and_writes_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spread.pdf");
    let output = dir.path().join("out.pdf");
    let (pdf, _) = build_pdf(generic_image_stream(rgb_spread(), W, H));
    std::fs::write(&input, pdf).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pdfukei"))
        .args([
            "--no-visual",
            "--left-pages",
            "1",
            "--redact-hidden",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let saved = Document::load(&output).unwrap();
    assert_rgb_has_no_hidden_left(&saved);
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

fn draw_bbox_in_user_space(doc: &Document) -> (f64, f64, f64, f64) {
    let page_id = *doc.get_pages().values().next().unwrap();
    let bytes = doc.get_page_content(page_id);
    let content = Content::decode(&bytes).unwrap();
    let mut stack: Vec<[f64; 6]> = Vec::new();
    let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut bbox: Option<(f64, f64, f64, f64)> = None;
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
                bbox = Some((min_x, min_y, max_x, max_y));
            }
            _ => {}
        }
    }
    bbox.expect("page draws the image")
}

#[test]
fn cropped_images_keep_the_visible_placement_region() {
    let (pdf, _) = build_pdf(generic_image_stream(rgb_spread(), W, H));
    let (doc, _) = split_pdf_bytes(pdf.clone(), &right_only(true)).unwrap();
    let (x0, y0, x1, y1) = draw_bbox_in_user_space(&doc);
    assert!((x0 - 50.0).abs() < 1e-6, "{x0}");
    assert!((x1 - 100.0).abs() < 1e-6, "{x1}");
    assert!((y0 - 0.0).abs() < 1e-6, "{y0}");
    assert!((y1 - 40.0).abs() < 1e-6, "{y1}");
}

fn build_empty_page_pdf(resources: Dictionary) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_id,
        "Resources" => resources,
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
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    pdf
}

#[test]
fn pattern_extgstate_and_extra_xobjects_fail_closed() {
    // Pattern resources can hide raster images behind scn/colored operators.
    // Build with an inline pattern dictionary value (resolve_resource_dict
    // only checks non-empty Pattern resources before parsing).
    let pattern_pdf = build_empty_page_pdf(dictionary! {
        "Pattern" => dictionary! { "P1" => dictionary! { "PatternType" => 1 } },
    });
    let err = split_pdf_bytes(pattern_pdf, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("pattern resources"), "{err}");

    let gs_pdf = build_empty_page_pdf(dictionary! {
        "ExtGState" => dictionary! {
            "GS1" => dictionary! { "SMask" => dictionary! { "S" => "Alpha" } },
        },
    });
    let err = split_pdf_bytes(gs_pdf, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("soft mask"), "{err}");

    // An image Draw plus an unused image XObject resource must not silently
    // leave the second image accessible.
    let (pdf, _) = build_pdf(generic_image_stream(rgb_spread(), W, H));
    let mut doc = Document::load_mem(&pdf).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let extra_id = doc.add_object(Object::Stream(generic_image_stream(rgb_spread(), W, H)));
    let resources = doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    let mut xobj = resources
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    xobj.set("Im1", Object::Reference(extra_id));
    let mut new_res = resources;
    new_res.set("XObject", Object::Dictionary(xobj));
    doc.get_dictionary_mut(page_id)
        .unwrap()
        .set("Resources", Object::Dictionary(new_res));
    let mut modified = Vec::new();
    doc.save_to(&mut modified).unwrap();
    let err = split_pdf_bytes(modified, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("additional XObject"), "{err}");
}

#[test]
fn nested_old_resource_objects_are_removed_from_xref() {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Object::Stream(generic_image_stream(rgb_spread(), W, H)));
    let xobj_id = doc.add_object(Object::Dictionary(dictionary! {
        "Im0" => image_id,
    }));
    let res_id = doc.add_object(Object::Dictionary(dictionary! {
        "XObject" => Object::Reference(xobj_id),
    }));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"q 100 0 0 40 0 0 cm /Im0 Do Q".to_vec(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        "Contents" => content_id,
        "Resources" => Object::Reference(res_id),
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
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    assert!(
        !out.objects.contains_key(&res_id),
        "old resources dict remains"
    );
    assert!(
        !out.objects.contains_key(&xobj_id),
        "old XObject dict remains"
    );
    assert!(!out.objects.contains_key(&image_id), "old image remains");
    assert_rgb_has_no_hidden_left(&out);
}

#[test]
fn jpeg_dimension_mismatch_is_rejected() {
    let original = include_bytes!("../fixtures/redact_gray.jpg").to_vec();
    let image = build_jpeg_image(original, W, H, "DeviceGray");
    let mut image = image;
    image.dict.set("Width", (W + 1) as i64);
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(
        err.to_string()
            .contains("do not match PDF image dictionary"),
        "{err}"
    );
}

#[test]
fn jpeg_metadata_segments_are_stripped() {
    let original = include_bytes!("../fixtures/redact_gray.jpg").to_vec();
    let payload = b"hidden-preview";
    let mut with_meta = vec![0xFF, 0xD8, 0xFF, 0xFE];
    with_meta.extend_from_slice(&((2 + payload.len()) as u16).to_be_bytes());
    with_meta.extend_from_slice(payload);
    with_meta.extend_from_slice(&original[2..]);
    let image = build_jpeg_image(with_meta, W, H, "DeviceGray");
    let (pdf, _) = build_pdf(image);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    let (_, stream) = &streams[0];
    assert!(
        !stream.content.windows(payload.len()).any(|w| w == payload),
        "JPEG COM metadata segment must be stripped"
    );
    assert_jpeg_hidden_blocks_removed(&original, &stream.content);
}

fn raw_rgb_image_with(configure: impl FnOnce(&mut Dictionary), raw_len: usize) -> Stream {
    let mut dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
    };
    configure(&mut dict);
    Stream::new(dict, vec![0u8; raw_len])
}

#[test]
fn generic_image_rejects_huge_and_non_finite_dimensions() {
    // Huge integer Width must fail before unchecked row-size multiplication.
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", i64::MAX);
            d.set("Height", 40i64);
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("/Width") && msg.contains("exceeds maximum"),
        "{msg}"
    );

    // A huge real literal parses as a finite-but-enormous Real (and very
    // large reals round-trip from lopdf as full decimal strings).
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", Object::Real(1e308));
            d.set("Height", 40i64);
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("/Width") && msg.contains("exceeds maximum"),
        "{msg}"
    );

    // Single-side bound.
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", 100_001i64);
            d.set("Height", 40i64);
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("/Width") && msg.contains("exceeds maximum"),
        "{msg}"
    );

    // Both sides within bounds, but total pixel count exceeds the cap.
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", 100_000i64);
            d.set("Height", 2_000i64);
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("pixels") && msg.contains("exceed maximum"),
        "{msg}"
    );
}

#[test]
fn generic_image_rejects_overflowing_row_size() {
    // Width * components * bits overflows usize in debug builds if unchecked.
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", 100i64);
            d.set("Height", 40i64);
            d.set(
                "ColorSpace",
                Object::Array(vec![
                    Object::Name(b"ICCBased".to_vec()),
                    Object::Dictionary(dictionary! { "N" => i64::MAX }),
                ]),
            );
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(msg.contains("page 1") && msg.contains("overflows"), "{msg}");
}

#[test]
fn ccitt_image_rejects_huge_dimensions_before_allocation() {
    // Height exceeds the per-side cap (old code allocated Vec::with_capacity(height)).
    let mut image = build_ccitt_image(&[vec![false; W]], W, 1);
    image.dict.set("Height", 200_000i64);
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("CCITT") && msg.contains("exceeds maximum"),
        "{msg}"
    );

    // Sides within the cap, but width * height exceeds the pixel cap.
    let mut image = build_ccitt_image(&[vec![false; W]], W, 1);
    image.dict.set("Width", 100_000i64);
    image.dict.set("Height", 2_000i64);
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("CCITT") && msg.contains("pixels"),
        "{msg}"
    );
}

#[test]
fn jpeg_image_rejects_huge_pdf_dictionary_dimensions() {
    let original = include_bytes!("../fixtures/redact_gray.jpg").to_vec();
    let mut image = build_jpeg_image(original, W, H, "DeviceGray");
    image.dict.set("Width", i64::MAX);
    let (pdf, _) = build_pdf(image);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(matches!(err, PdfukeiError::Redact(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("page 1") && msg.contains("JPEG") && msg.contains("exceeds maximum"),
        "{msg}"
    );
}

#[test]
fn e2e_cli_rejects_huge_image_dimensions_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("huge.pdf");
    let output = dir.path().join("out.pdf");
    let image = raw_rgb_image_with(
        |d| {
            d.set("Width", i64::MAX);
            d.set("Height", 40i64);
        },
        12,
    );
    let (pdf, _) = build_pdf(image);
    std::fs::write(&input, pdf).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pdfukei"))
        .args([
            "--no-visual",
            "--left-pages",
            "1",
            "--redact-hidden",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success(), "huge dimensions must not succeed");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("page 1") && stderr.contains("/Width"),
        "stderr: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "must fail without panicking: {stderr}"
    );
}

#[test]
fn ccitt_decode_parms_flags_are_validated_and_preserved() {
    let mut rows = Vec::with_capacity(H);
    for _y in 0..H {
        let mut row = vec![false; W];
        for (x, bit) in row.iter_mut().enumerate() {
            *bit = if x < W / 2 {
                (x / 7) % 2 == 0
            } else {
                (60..90).contains(&x)
            };
        }
        rows.push(row);
    }
    let image = build_ccitt_image(&rows, W, H);
    let mut image = image;
    let mut parms = image
        .dict
        .get(b"DecodeParms")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    parms.set("BlackIs1", Object::Boolean(true));
    image.dict.set("DecodeParms", Object::Dictionary(parms));
    let (pdf, _) = build_pdf(image);
    let (out, _) = split_pdf_bytes(pdf, &left_only(true)).unwrap();
    let streams = image_streams(&out);
    let parms = streams[0]
        .1
        .dict
        .get(b"DecodeParms")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(parms.get(b"BlackIs1").unwrap(), &Object::Boolean(true));

    let mut bad = build_ccitt_image(&rows, W, H);
    let mut bad_parms = bad
        .dict
        .get(b"DecodeParms")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    bad_parms.set("EncodedByteAlign", Object::Boolean(true));
    bad.dict.set("DecodeParms", Object::Dictionary(bad_parms));
    let (pdf, _) = build_pdf(bad);
    let err = split_pdf_bytes(pdf, &left_only(true)).unwrap_err();
    assert!(err.to_string().contains("EncodedByteAlign"), "{err}");
}
