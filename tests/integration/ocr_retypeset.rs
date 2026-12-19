//! Integration tests for experimental OCR visible retypesetting (`--ocr-retypeset`).

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::ocr::{OcrPageResult, OcrTextLine};
use pdfukei::pdf_text::{
    TextEmbedMode, apply_ocr_retypeset, embed_transparent_text_layer, extract_document_text,
};
use pdfukei::splitter::OutputPageLayout;

const W_PX: u32 = 288;
const H_PX: u32 = 360;
const W_PT: f64 = 144.0;
const H_PT: f64 = 180.0;
const DPI: f32 = 144.0;
const PAPER: [u8; 3] = [240, 237, 232];
const OLD_INK: [u8; 3] = [120, 120, 120];

fn test_font_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("retypeset_test_font.ttf")
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn fill_rect(rgb: &mut [u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32, color: [u8; 3]) {
    for y in y0..y1.min(H_PX) {
        for x in x0..x1.min(W_PX) {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&color);
        }
    }
}

/// 288x360 RGB image (144 DPI on a 144x180pt page) with warm paper, thin old
/// ink stripes in accepted/skipped lines, and a red block for the chromatic skip.
fn build_source_rgb() -> Vec<u8> {
    let mut rgb = vec![0u8; (W_PX * H_PX * 3) as usize];
    for px in rgb.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&PAPER);
    }
    // Accepted line (bbox 40..200 x 80..110, patch 39..201 x 79..111):
    // thin old ink stripes that the paper patch must cover.
    for (y0, y1) in [(82, 85), (88, 91), (94, 97), (100, 103)] {
        fill_rect(&mut rgb, W_PX, 39, y0, 201, y1, OLD_INK);
    }
    // Low-confidence line (skipped; old stripes must stay untouched).
    for (y0, y1) in [(156, 159), (166, 169)] {
        fill_rect(&mut rgb, W_PX, 39, y0, 201, y1, OLD_INK);
    }
    // Chromatic line region (must be skipped by the chroma gate).
    fill_rect(&mut rgb, W_PX, 40, 220, 200, 250, [200, 40, 40]);
    // Missing-glyph line (skipped; old stripe must stay untouched).
    fill_rect(&mut rgb, W_PX, 39, 290, 201, 293, OLD_INK);
    // Outside the OCR line boxes: a thin "ruby" neighbor above the accepted
    // line that must not be covered by the 1px patch padding.
    fill_rect(&mut rgb, W_PX, 120, 72, 132, 74, OLD_INK);
    rgb
}

fn build_image_pdf(rgb: &[u8]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(W_PX),
            "Height" => i64::from(H_PX),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        zlib_compress(rgb),
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Real(W_PT),
                0.into(),
                0.into(),
                Object::Real(H_PT),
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
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(W_PT), Object::Real(H_PT)],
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

fn line(text: &str, confidence: f64, quad: [[f64; 2]; 4], vertical: bool) -> OcrTextLine {
    OcrTextLine {
        text: text.to_string(),
        confidence,
        quad,
        polygon: quad.to_vec(),
        vertical,
    }
}

fn bbox_quad(x0: f64, y0: f64, x1: f64, y1: f64) -> [[f64; 2]; 4] {
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn first_image_content(doc: &Document) -> Vec<u8> {
    for obj in doc.objects.values() {
        if let Object::Stream(stream) = obj
            && matches!(stream.dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Image")
        {
            return stream.content.clone();
        }
    }
    panic!("no image stream found");
}

fn page_contents_count(doc: &Document) -> usize {
    let page_id = *doc.get_pages().values().next().unwrap();
    match doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
    {
        Object::Reference(_) => 1,
        Object::Array(a) => a.len(),
        other => panic!("unexpected Contents: {other:?}"),
    }
}

fn render_rgb(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let pdf = Pdf::new(std::sync::Arc::new(bytes.to_vec())).unwrap();
    let pages = pdf.pages();
    let page = pages.first().unwrap();
    let pixmap = render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: 2.0,
            y_scale: 2.0,
            ..Default::default()
        },
    );
    let w = u32::from(pixmap.width());
    let h = u32::from(pixmap.height());
    let rgb = pdfukei::ocr::render::rgba_premul_to_rgb_on_white(pixmap.data_as_u8_slice(), w, h);
    (w, h, rgb.into_raw())
}

fn pixel(rgb: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let idx = ((y * w + x) * 3) as usize;
    [rgb[idx], rgb[idx + 1], rgb[idx + 2]]
}

fn luma(px: [u8; 3]) -> f64 {
    0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2])
}

#[test]
fn retypesets_high_confidence_line_and_preserves_skipped_regions() {
    let rgb = build_source_rgb();
    let pdf = build_image_pdf(&rgb);
    let mut doc = Document::load_mem(&pdf).unwrap();
    let image_before = first_image_content(&doc);
    let contents_before = page_contents_count(&doc);

    let layout = OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: PdfRect::new(0.0, 0.0, W_PT, H_PT),
        rotation: Rotation::Deg0,
    };
    let lines = vec![
        line(
            "日本語文字",
            0.99,
            bbox_quad(40.0, 80.0, 200.0, 110.0),
            false,
        ),
        line("低信頼", 0.50, bbox_quad(40.0, 150.0, 200.0, 180.0), false),
        line(
            "赤色図版",
            0.99,
            bbox_quad(40.0, 220.0, 200.0, 250.0),
            false,
        ),
        line("龘", 0.99, bbox_quad(40.0, 280.0, 200.0, 310.0), false),
    ];
    let pages = vec![OcrPageResult {
        output_page_number: 1,
        source_input_page: 1,
        image_width_px: W_PX,
        image_height_px: H_PX,
        crop_box: layout.crop_box,
        rotation_degrees: 0,
        vertical_layout: false,
        lines,
    }];

    let summary = apply_ocr_retypeset(
        &mut doc,
        &[layout],
        &pages,
        TextEmbedMode::KeepExisting,
        DPI,
        Some(&test_font_path()),
    )
    .unwrap();
    assert_eq!(summary.redrawn_pages, 1);
    assert_eq!(summary.redrawn_lines, 1);
    assert_eq!(summary.skipped_lines, 3);
    assert_eq!(
        first_image_content(&doc),
        image_before,
        "original image XObject must stay byte-identical"
    );
    assert_eq!(
        page_contents_count(&doc),
        contents_before + 1,
        "retypeset must only append one content stream"
    );

    let mut out_bytes = Vec::new();
    doc.save_to(&mut out_bytes).unwrap();
    let (w, h, out) = render_rgb(&out_bytes);
    assert_eq!((w, h), (W_PX, H_PX));

    // The old thin ink stripes inside the accepted line were replaced by a
    // sampled warm paper patch (padding pixel outside the glyph box).
    let patch_pixel = pixel(&out, w, 39, 95);
    for (c, expected) in [PAPER[0], PAPER[1], PAPER[2]].into_iter().enumerate() {
        assert!(
            (i32::from(patch_pixel[c]) - i32::from(expected)).abs() <= 3,
            "warm paper patch color mismatch at channel {c}: got {patch_pixel:?}, expected {PAPER:?}"
        );
    }
    // New black vector glyphs are visible in the accepted line.
    let dark_glyph_pixels = (80..110)
        .flat_map(|y| (40..200).map(move |x| (x, y)))
        .filter(|&(x, y)| luma(pixel(&out, w, x, y)) < 80.0)
        .count();
    assert!(
        dark_glyph_pixels > 20,
        "accepted line must contain drawn glyph pixels, got {dark_glyph_pixels}"
    );

    // Low-confidence line: original gray stripes untouched.
    let low_conf = pixel(&out, w, 100, 157);
    for c in 0..3 {
        assert!(
            (i32::from(low_conf[c]) - i32::from(OLD_INK[c])).abs() <= 2,
            "low-confidence line must stay original: {low_conf:?}"
        );
    }

    // Chromatic line: red block untouched.
    let red = pixel(&out, w, 100, 235);
    assert!(
        red[0] > 180 && red[1] < 70 && red[2] < 70,
        "chromatic region must stay red/untouched: {red:?}"
    );

    // Missing-glyph line: original gray stripe untouched.
    let missing = pixel(&out, w, 39, 291);
    for c in 0..3 {
        assert!(
            (i32::from(missing[c]) - i32::from(OLD_INK[c])).abs() <= 2,
            "missing-glyph line must stay original: {missing:?}"
        );
    }

    // Adjacent thin ruby-like stroke above the accepted line is outside the
    // line bbox and must survive the 1px patch tightly.
    let ruby = pixel(&out, w, 125, 72);
    for c in 0..3 {
        assert!(
            (i32::from(ruby[c]) - i32::from(OLD_INK[c])).abs() <= 2,
            "adjacent ruby stroke must stay original: {ruby:?}"
        );
    }

    // Existing transparent OCR layer can still be appended afterwards so the
    // retypeset page remains searchable/copyable.
    embed_transparent_text_layer(&mut doc, &[layout], &pages, TextEmbedMode::KeepExisting).unwrap();
    let extracted = extract_document_text(&doc).join("\n");
    assert!(extracted.contains("日本語文字"), "extracted={extracted:?}");
}

fn build_rotated_paper_pdf(rotate_deg: i64) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let ops = vec![
        Operation::new(
            "rg",
            vec![
                Object::Real(f64::from(PAPER[0]) / 255.0),
                Object::Real(f64::from(PAPER[1]) / 255.0),
                Object::Real(f64::from(PAPER[2]) / 255.0),
            ],
        ),
        Operation::new(
            "re",
            vec![0.into(), 0.into(), Object::Real(W_PT), Object::Real(H_PT)],
        ),
        Operation::new("f", vec![]),
    ];
    let content = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Rotate" => rotate_deg,
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(W_PT), Object::Real(H_PT)],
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
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn retypesets_vertical_text_on_rotated_pages_90_and_270() {
    for (deg, rotation) in [(90, Rotation::Deg90), (270, Rotation::Deg270)] {
        let mut doc = Document::load_mem(&build_rotated_paper_pdf(deg)).unwrap();
        let layout = OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, W_PT, H_PT),
            rotation,
        };
        // Display size is 180x144pt -> 360x288 px at 144 DPI.
        let pages = vec![OcrPageResult {
            output_page_number: 1,
            source_input_page: 1,
            image_width_px: 360,
            image_height_px: 288,
            crop_box: layout.crop_box,
            rotation_degrees: deg,
            vertical_layout: true,
            lines: vec![line(
                "日本語",
                0.99,
                bbox_quad(70.0, 40.0, 100.0, 250.0),
                true,
            )],
        }];
        let summary = apply_ocr_retypeset(
            &mut doc,
            &[layout],
            &pages,
            TextEmbedMode::KeepExisting,
            DPI,
            Some(&test_font_path()),
        )
        .unwrap();
        assert_eq!(summary.redrawn_pages, 1, "rotation {deg}");
        assert_eq!(summary.redrawn_lines, 1, "rotation {deg}");

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let (w, h, out) = render_rgb(&bytes);
        assert_eq!((w, h), (360, 288), "rotation {deg} display size");
        let dark = (40..250)
            .flat_map(|y| (70..100).map(move |x| (x, y)))
            .filter(|&(x, y)| luma(pixel(&out, w, x, y)) < 80.0)
            .count();
        assert!(
            dark > 20,
            "rotation {deg}: vertical glyphs must be visible, got {dark}"
        );
    }
}

#[test]
fn existing_text_pages_are_skipped_unless_replacing() {
    let mut doc = Document::load_mem(&build_rotated_paper_pdf(0)).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 12 Tf 10 10 Td (existing) Tj ET\n".to_vec(),
    ));
    let page_dict = doc.get_dictionary_mut(page_id).unwrap();
    let old_contents = match page_dict.get(b"Contents").unwrap() {
        Object::Reference(id) => *id,
        other => panic!("unexpected Contents: {other:?}"),
    };
    page_dict.set(
        "Contents",
        Object::Array(vec![
            Object::Reference(old_contents),
            Object::Reference(content_id),
        ]),
    );
    let layout = OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: PdfRect::new(0.0, 0.0, W_PT, H_PT),
        rotation: Rotation::Deg0,
    };
    let pages = vec![OcrPageResult {
        output_page_number: 1,
        source_input_page: 1,
        image_width_px: W_PX,
        image_height_px: H_PX,
        crop_box: layout.crop_box,
        rotation_degrees: 0,
        vertical_layout: false,
        lines: vec![line(
            "日本語",
            0.99,
            bbox_quad(40.0, 80.0, 200.0, 110.0),
            false,
        )],
    }];
    let mut keep_doc = doc.clone();
    let summary = apply_ocr_retypeset(
        &mut keep_doc,
        &[layout],
        &pages,
        TextEmbedMode::KeepExisting,
        DPI,
        Some(&test_font_path()),
    )
    .unwrap();
    assert_eq!(summary.redrawn_lines, 0);
    assert_eq!(summary.skipped_lines, 1);
    assert_eq!(page_contents_count(&keep_doc), 2);

    let summary = apply_ocr_retypeset(
        &mut doc,
        &[layout],
        &pages,
        TextEmbedMode::ReplaceExisting,
        DPI,
        Some(&test_font_path()),
    )
    .unwrap();
    assert_eq!(summary.redrawn_lines, 1);
    assert_eq!(page_contents_count(&doc), 3);
}
