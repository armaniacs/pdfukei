//! PBI-04 integration/E2E tests: opt-in Layer 2 background whitening (auto/gray).

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{CleanMode, ColorClass};
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

#[path = "common_ocr_model.rs"]
mod common_ocr_model;

use common_ocr_model::{build_spread_scan_pdf, write_synthetic_ppocrv6_dir};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// Build a single-page PDF whose full page is one embedded RGB image (`w x h` pixels, `w_pt x h_pt` pt).
fn image_page_pdf(width_px: u32, height_px: u32, rgb: &[u8], w_pt: f32, h_pt: f32) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let compressed = zlib_compress(rgb);
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(width_px),
            "Height" => i64::from(height_px),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        compressed,
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);

    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Real(f64::from(w_pt)),
                0.into(),
                0.into(),
                Object::Real(f64::from(h_pt)),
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
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(f64::from(w_pt)), Object::Real(f64::from(h_pt))],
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

/// Vignetted color page: radial paper luminance `160..235`, red heading block,
/// flat midtone patch, and a midtone gradient patch.
fn vignette_color_pixels(w: u32, h: u32) -> Vec<u8> {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let fx = x as f64 / (w - 1).max(1) as f64 - 0.5;
            let fy = y as f64 / (h - 1).max(1) as f64 - 0.5;
            let r = ((fx * fx + fy * fy).sqrt() / std::f64::consts::FRAC_1_SQRT_2).min(1.0);
            let illum = (235.0 - 75.0 * r).round() as u8;
            let (px, py) = (x as f64 / w as f64, y as f64 / h as f64);
            let (r8, g8, b8) = if (0.12..0.30).contains(&px) && (0.08..0.22).contains(&py) {
                (205, 30, 30)
            } else if (0.42..0.62).contains(&px) && (0.08..0.22).contains(&py) {
                (150, 150, 150)
            } else if (0.12..0.70).contains(&px) && (0.55..0.68).contains(&py) {
                let t = ((px - 0.12) / 0.58).clamp(0.0, 1.0);
                let v = (60.0 + t * 140.0).round() as u8;
                (v, v, v)
            } else {
                (illum, illum, illum)
            };
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = r8;
            rgb[idx + 1] = g8;
            rgb[idx + 2] = b8;
        }
    }
    rgb
}

/// Grayscale page: vignetted paper plus dark text-like horizontal bars.
fn vignette_gray_pixels(w: u32, h: u32) -> Vec<u8> {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let fx = x as f64 / (w - 1).max(1) as f64 - 0.5;
            let fy = y as f64 / (h - 1).max(1) as f64 - 0.5;
            let r = ((fx * fx + fy * fy).sqrt() / std::f64::consts::FRAC_1_SQRT_2).min(1.0);
            let mut v = (235.0 - 75.0 * r).round() as u8;
            let (px, py) = (x as f64 / w as f64, y as f64 / h as f64);
            if (0.15..0.85).contains(&px) {
                for band in [0.15, 0.30, 0.45, 0.60, 0.75] {
                    if (band..band + 0.05).contains(&py) {
                        v = 25;
                    }
                }
            }
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = v;
            rgb[idx + 1] = v;
            rgb[idx + 2] = v;
        }
    }
    rgb
}

/// Build a 2-page PDF: page 1 is vignetted color, page 2 is vignetted grayscale.
fn two_page_color_gray_pdf() -> Vec<u8> {
    let (w, h) = (240u32, 320u32);
    let color_px = vignette_color_pixels(w, h);
    let gray_px = vignette_gray_pixels(w, h);

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for (rgb, px) in [(&color_px, (w, h)), (&gray_px, (w, h))] {
        let mut img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => i64::from(px.0),
                "Height" => i64::from(px.1),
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
                    Object::Real(240.0),
                    0.into(),
                    0.into(),
                    Object::Real(320.0),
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
            "MediaBox" => vec![0.into(), 0.into(), 240.into(), 320.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
            },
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
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn page_image_streams(doc: &Document) -> Vec<(ObjectId, &Stream)> {
    let mut out = Vec::new();
    for (id, obj) in doc.objects.iter() {
        if let Object::Stream(s) = obj
            && matches!(s.dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Image")
        {
            out.push((*id, s));
        }
    }
    out
}

fn decode_rgb(stream: &Stream) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(&stream.content).expect("decode output JPEG");
    let rgb = img.to_rgb8();
    (rgb.width(), rgb.height(), rgb.into_raw())
}

fn region_mean(rgb: &[u8], w: u32, h: u32, xr: (f64, f64), yr: (f64, f64)) -> (f64, f64, f64) {
    let x0 = ((xr.0 * f64::from(w)) as u32).min(w - 1);
    let x1 = ((xr.1 * f64::from(w)) as u32).clamp(x0 + 1, w);
    let y0 = ((yr.0 * f64::from(h)) as u32).min(h - 1);
    let y1 = ((yr.1 * f64::from(h)) as u32).clamp(y0 + 1, h);
    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * w + x) * 3) as usize;
            sum[0] += f64::from(rgb[idx]);
            sum[1] += f64::from(rgb[idx + 1]);
            sum[2] += f64::from(rgb[idx + 2]);
            n += 1.0;
        }
    }
    (sum[0] / n, sum[1] / n, sum[2] / n)
}

fn luminance(rgb: (f64, f64, f64)) -> f64 {
    0.299 * rgb.0 + 0.587 * rgb.1 + 0.114 * rgb.2
}

#[test]
fn whiten_flattens_vignette_preserves_red_and_midtone_and_cleans_old_objects() {
    let input = two_page_color_gray_pdf();
    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.dpi = 100.0;

    let (doc, report) = split_pdf_bytes(input.clone(), &opts).unwrap();
    let clean = report.clean.expect("clean report");
    assert!(!clean.summary.layer1_enabled);
    assert!(clean.summary.layer2_enabled);
    assert_eq!(clean.summary.pages.len(), 2);
    assert_eq!(
        clean.summary.pages[0].detected_color_space,
        Some(ColorClass::Color)
    );
    assert_eq!(
        clean.summary.pages[0].effective_clean_mode,
        Some(CleanMode::Auto)
    );
    assert_eq!(
        clean.summary.pages[1].detected_color_space,
        Some(ColorClass::Gray)
    );
    assert_eq!(
        clean.summary.pages[1].effective_clean_mode,
        Some(CleanMode::Gray)
    );

    let images = page_image_streams(&doc);
    assert_eq!(images.len(), 2, "old image objects must be removed");
    for (_, stream) in &images {
        assert_eq!(
            stream.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert_eq!(
            stream
                .dict
                .get(b"BitsPerComponent")
                .unwrap()
                .as_i64()
                .unwrap(),
            8
        );
    }

    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let img1 = page_first_image(&doc, pages[0]);
    let img2 = page_first_image(&doc, pages[1]);
    assert_eq!(
        img1.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceRGB"
    );
    assert_eq!(
        img2.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceGray"
    );

    let (w, h, rgb) = decode_rgb(img1);
    // Background corners must become pure white (>= 250 luminance).
    for corner in [
        ((0.0, 0.08), (0.0, 0.08)),
        ((0.92, 1.0), (0.0, 0.08)),
        ((0.0, 0.08), (0.92, 1.0)),
        ((0.92, 1.0), (0.92, 1.0)),
    ] {
        let lum = luminance(region_mean(&rgb, w, h, corner.0, corner.1));
        assert!(lum >= 250.0, "corner luminance {lum} must be >= 250");
    }
    // Red heading stays red.
    let red = region_mean(&rgb, w, h, (0.15, 0.27), (0.11, 0.19));
    assert!(
        red.0 > 150.0 && red.0 - red.1 > 70.0 && red.0 - red.2 > 70.0,
        "red heading lost saturation: {red:?}"
    );
    // Flat midtone patch is not blown out to white or crushed to black.
    let mid = luminance(region_mean(&rgb, w, h, (0.46, 0.58), (0.11, 0.19)));
    assert!(
        (130.0..235.0).contains(&mid),
        "midtone patch not preserved: {mid}"
    );
    // Gradient patch keeps a measurable ramp (left darker than right).
    let grad_left = luminance(region_mean(&rgb, w, h, (0.14, 0.24), (0.58, 0.65)));
    let grad_right = luminance(region_mean(&rgb, w, h, (0.56, 0.68), (0.58, 0.65)));
    assert!(
        grad_right > grad_left + 25.0,
        "midtone gradient crushed: left={grad_left}, right={grad_right}"
    );

    let (gw, gh, gray_rgb) = decode_rgb(img2);
    let bar = luminance(region_mean(&gray_rgb, gw, gh, (0.3, 0.7), (0.31, 0.34)));
    assert!(bar < 120.0, "text bars must remain dark, got {bar}");
    let bg = luminance(region_mean(&gray_rgb, gw, gh, (0.0, 0.1), (0.0, 0.08)));
    assert!(bg >= 250.0, "gray page background {bg} must be >= 250");

    // Old compressed image streams (from input) must not survive in the output.
    let input_doc = Document::load_mem(&input).unwrap();
    let old_streams: Vec<Vec<u8>> = page_image_streams(&input_doc)
        .into_iter()
        .map(|(_, s)| s.content.clone())
        .collect();
    assert_eq!(old_streams.len(), 2);
    for (_, stream) in page_image_streams(&doc) {
        for old in &old_streams {
            assert_ne!(&stream.content, old, "old image stream must be purged");
        }
    }
}

fn page_first_image(doc: &Document, page_id: ObjectId) -> &Stream {
    let page = doc.get_dictionary(page_id).unwrap();
    let resources = match page.get(b"Resources").unwrap() {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    let image_ref = xobjects
        .iter()
        .find_map(|(_, v)| v.as_reference().ok())
        .expect("image XObject reference");
    doc.get_object(image_ref).unwrap().as_stream().unwrap()
}

#[test]
fn whiten_full_page_photo_keeps_colors_and_tones() {
    let (w, h) = (240u32, 320u32);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            if x < w / 2 {
                let g = 80 + (y * 100 / h) as u8;
                rgb[idx] = 20;
                rgb[idx + 1] = g;
                rgb[idx + 2] = 210;
            } else {
                let b = 20 + (y * 40 / h) as u8;
                rgb[idx] = 225;
                rgb[idx + 1] = 45 + (x % 30) as u8;
                rgb[idx + 2] = b;
            }
        }
    }
    let input = image_page_pdf(w, h, &rgb, 240.0, 320.0);
    let opts = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            whiten: true,
            dpi: 100.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    let (ow, oh, out) = decode_rgb(img);
    let left = region_mean(&out, ow, oh, (0.05, 0.35), (0.20, 0.80));
    assert!(
        left.2 > left.0 + 80.0,
        "blue photo band must keep its color: {left:?}"
    );
    let right = region_mean(&out, ow, oh, (0.55, 0.95), (0.20, 0.80));
    assert!(
        right.0 > right.2 + 80.0,
        "red/orange photo band must keep its color: {right:?}"
    );
    let white = out
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|px| px[0] >= 245 && px[1] >= 245 && px[2] >= 245)
        .count() as f64
        / f64::from(ow * oh);
    assert!(
        white < 0.05,
        "full-page photo must not be bleached white: {white}"
    );
}

#[test]
fn whiten_large_color_map_keeps_map_and_whitens_paper_margin() {
    let (w, h) = (240u32, 320u32);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&[228, 228, 228]);
        }
    }
    // Colorful map covering ~71% of the page, with a thin paper margin.
    for y in 30..290u32 {
        for x in 15..225u32 {
            let px = if x < 120 && y < 160 {
                (205, 35, 35)
            } else if x >= 120 && y < 160 {
                (35, 75, 200)
            } else if x < 120 && y >= 170 {
                (150, 150, 150)
            } else if x >= 120 && y >= 170 {
                (35, 160, 60)
            } else {
                (228, 228, 228)
            };
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&[px.0, px.1, px.2]);
        }
    }
    let input = image_page_pdf(w, h, &rgb, 240.0, 320.0);
    let opts = SplitOptions {
        clean: pdfukei::clean::CleanOptions {
            whiten: true,
            dpi: 100.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    let (ow, oh, out) = decode_rgb(img);
    let paper = luminance(region_mean(&out, ow, oh, (0.01, 0.05), (0.01, 0.05)));
    assert!(paper >= 245.0, "paper margin must whiten: {paper}");
    let red = region_mean(&out, ow, oh, (0.15, 0.40), (0.20, 0.40));
    assert!(
        red.0 > red.1 + 70.0 && red.0 > red.2 + 70.0,
        "red map lost: {red:?}"
    );
    let blue = region_mean(&out, ow, oh, (0.60, 0.80), (0.20, 0.40));
    assert!(blue.2 > blue.0 + 70.0, "blue map lost: {blue:?}");
    let gray = luminance(region_mean(&out, ow, oh, (0.20, 0.40), (0.62, 0.80)));
    assert!(
        (80.0..235.0).contains(&gray),
        "gray map midtone not preserved: {gray}"
    );
}

#[test]
fn whiten_300_and_600_dpi_are_not_capped_at_288() {
    let rgb = vec![230u8; 72 * 72 * 3];
    let input = image_page_pdf(72, 72, &rgb, 72.0, 72.0);
    for (dpi, expected_px) in [(300.0f32, 300i64), (600.0f32, 600i64)] {
        let opts = SplitOptions {
            clean: pdfukei::clean::CleanOptions {
                whiten: true,
                dpi,
                ..Default::default()
            },
            ..Default::default()
        };
        let (doc, _report) = split_pdf_bytes(input.clone(), &opts).unwrap();
        let page_id = *doc.get_pages().values().next().unwrap();
        let img = page_first_image(&doc, page_id);
        let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
        let height = img.dict.get(b"Height").unwrap().as_i64().unwrap();
        assert_eq!(width, expected_px, "width at {dpi} DPI");
        assert_eq!(height, expected_px, "height at {dpi} DPI");
    }
}

#[test]
fn whiten_gray_mode_on_split_spread_renders_requested_dpi_as_device_gray() {
    // 1000x600 spread with a uniform gutter and dark bars (forced split at page 1).
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut ops = Vec::new();
    for x in [60.0, 580.0] {
        ops.push(Operation::new("g", vec![Object::Real(0.15)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(x),
                60.into(),
                Object::Real(320.0),
                Object::Real(40.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }
    // Light gray paper background so whitening has something to flatten.
    ops.insert(0, Operation::new("g", vec![Object::Real(0.84)]));
    ops.insert(
        1,
        Operation::new("re", vec![0.into(), 0.into(), 1000.into(), 600.into()]),
    );
    ops.insert(2, Operation::new("f", vec![]));
    // Uniform gutter band x=480..520.
    ops.push(Operation::new("g", vec![Object::Real(0.84)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(480.0),
            0.into(),
            Object::Real(40.0),
            Object::Real(600.0),
        ],
    ));
    ops.push(Operation::new("f", vec![]));
    let content = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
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
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let mut opts = SplitOptions::default();
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceSplit);
    opts.clean.whiten = true;
    opts.clean.mode = CleanMode::Gray;
    opts.clean.dpi = 200.0;

    let (out_doc, report) = split_pdf_bytes(bytes, &opts).unwrap();
    assert_eq!(report.output_pages, 2);
    let clean = report.clean.unwrap();
    assert!(clean.summary.layer2_enabled);
    for page in &clean.summary.pages {
        assert_eq!(page.detected_color_space, Some(ColorClass::Gray));
        assert_eq!(page.effective_clean_mode, Some(CleanMode::Gray));
    }

    let pages: Vec<ObjectId> = out_doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(page_image_streams(&out_doc).len(), 2);
    for page_id in &pages {
        let img = page_first_image(&out_doc, *page_id);
        assert_eq!(
            img.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert_eq!(
            img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
            b"DeviceGray"
        );
        let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
        // 500pt wide at 200 DPI = 1389 px (+/- rounding).
        assert!(
            (1386..=1392).contains(&width),
            "expected ~1389px width at 200 DPI, got {width}"
        );
        let (w, h, rgb) = decode_rgb(img);
        let bg = luminance(region_mean(&rgb, w, h, (0.30, 0.80), (0.10, 0.40)));
        assert!(bg >= 245.0, "page background must whiten, got {bg}");
    }

    // Output layout and page boxes are upright unified sizes.
    for layout in &report.output_layout {
        assert_eq!(layout.rotation, Rotation::Deg0);
        assert!((layout.crop_box.width() - 500.0).abs() < 0.01);
        assert!((layout.crop_box.height() - 600.0).abs() < 0.01);
    }
}

#[test]
fn redact_hidden_with_whiten_does_not_leak_hidden_side_pixels() {
    // Wide spread (1000x600): left half light paper + dark bars, right half has a bright red marker.
    let (w, h) = (1000u32, 600u32);
    let mut rgb = vec![230u8; (w * h * 3) as usize];
    for y in 120..480 {
        for x in 120..360 {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = 25;
            rgb[idx + 1] = 25;
            rgb[idx + 2] = 25;
        }
    }
    for y in 100..500 {
        for x in 600..900 {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = 220;
            rgb[idx + 1] = 20;
            rgb[idx + 2] = 20;
        }
    }
    let input = image_page_pdf(w, h, &rgb, 1000.0, 600.0);

    let mut opts = SplitOptions::default();
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceLeftOnly);
    opts.redact_hidden = true;
    opts.clean.whiten = true;
    opts.clean.dpi = 100.0;

    let (doc, report) = split_pdf_bytes(input, &opts).unwrap();
    assert_eq!(report.output_pages, 1);
    let images = page_image_streams(&doc);
    assert_eq!(images.len(), 1, "only the new whitened image may remain");
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    let (iw, ih, decoded) = decode_rgb(img);
    // Kept half is portrait 500x600; hidden red marker must not be present at all.
    assert!(iw < ih, "kept left half must be portrait, got {iw}x{ih}");
    let mut max_redness = 0i32;
    for px in decoded.as_chunks::<3>().0 {
        let redness = i32::from(px[0]) - i32::from(px[1]).max(i32::from(px[2]));
        if redness > max_redness {
            max_redness = redness;
        }
    }
    assert!(
        max_redness < 60,
        "hidden right-side red marker leaked into output (max redness {max_redness})"
    );
    let page = doc.get_dictionary(page_id).unwrap();
    let box_vals: Vec<f64> = page
        .get(b"CropBox")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_float().map(f64::from).unwrap_or(0.0))
        .collect();
    assert!((box_vals[2] - 500.0).abs() < 0.01);
    assert!((box_vals[3] - 600.0).abs() < 0.01);
    let box_rect = PdfRect::new(box_vals[0], box_vals[1], box_vals[2], box_vals[3]);
    assert!(box_rect.width() < box_rect.height());
}

#[test]
fn cli_whiten_dry_run_json_and_rejects_invalid_parameters() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = two_page_color_gray_pdf();
    let input = dir.path().join("in.pdf");
    std::fs::write(&input, &pdf).unwrap();

    let dry = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--whiten",
            "--clean-dpi",
            "100",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run dry-run");
    assert!(
        dry.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(json["clean"]["layer1_enabled"], true);
    assert_eq!(json["clean"]["layer2_enabled"], true);
    assert_eq!(json["clean"]["pages"][0]["detected_color_space"], "color");
    assert_eq!(json["clean"]["pages"][0]["effective_clean_mode"], "auto");
    assert_eq!(json["clean"]["pages"][1]["detected_color_space"], "gray");
    assert_eq!(json["clean"]["pages"][1]["effective_clean_mode"], "gray");

    // Real run with --clean --whiten produces a whitened 2-page PDF.
    let output = dir.path().join("out.pdf");
    let real = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--whiten",
            "--clean-dpi",
            "100",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run real");
    assert!(
        real.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&real.stderr)
    );
    let out_doc = Document::load(&output).unwrap();
    assert_eq!(out_doc.get_pages().len(), 2);

    // Invalid parameters must fail before creating output.
    for (idx, args) in [
        vec!["--whiten", "--whiten-strength", "1.5"],
        vec!["--whiten", "--whiten-strength", "-0.1"],
        vec!["--whiten", "--clean-dpi", "20"],
        vec!["--whiten", "--clean-dpi", "601"],
    ]
    .into_iter()
    .enumerate()
    {
        let bad_out = dir.path().join(format!("bad_{idx}.pdf"));
        let mut cmd_args = args;
        cmd_args.extend(["-o", bad_out.to_str().unwrap(), input.to_str().unwrap()]);
        let out = Command::new(pdfukei_bin()).args(cmd_args).output().unwrap();
        assert!(!out.status.success(), "case {idx} must fail");
        assert!(!bad_out.exists(), "case {idx} must not create output");
    }
}

#[test]
fn cli_whiten_gray_dpi200_single_flag_applies_to_split_pages() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spread.pdf");
    std::fs::write(&input, build_spread_scan_pdf()).unwrap();
    let output = dir.path().join("out.pdf");

    let out = Command::new(pdfukei_bin())
        .args([
            "--whiten",
            "--clean-mode",
            "gray",
            "--clean-dpi",
            "200",
            "--direction",
            "ltr",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run whiten-only");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = Document::load(&output).unwrap();
    assert_eq!(doc.get_pages().len(), 2);
    // Page 1 is a 500x600pt page; at 200 DPI the rendered width is ~1389px.
    for page_id in doc.get_pages().values() {
        let img = page_first_image(&doc, *page_id);
        assert_eq!(
            img.dict.get(b"Filter").unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert_eq!(
            img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
            b"DeviceGray"
        );
        let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
        assert!((1386..=1392).contains(&width), "width at 200 DPI: {width}");
    }
}

fn content_refs(doc: &Document, page_id: ObjectId) -> Vec<ObjectId> {
    let page = doc.get_dictionary(page_id).unwrap();
    match page.get(b"Contents").unwrap() {
        Object::Reference(id) => vec![*id],
        Object::Array(arr) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
        other => panic!("unexpected Contents: {other:?}"),
    }
}

fn operand_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Real(v) => Some(*v),
        Object::Integer(v) => Some(*v as f64),
        _ => None,
    }
}

#[test]
fn cli_clean_whiten_with_ocr_embeds_transparent_text_within_unified_page() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spread.pdf");
    std::fs::write(&input, build_spread_scan_pdf()).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);
    let output = dir.path().join("out.pdf");

    let out = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--whiten",
            "--clean-dpi",
            "150",
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run clean+whiten+ocr");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = Document::load(&output).unwrap();
    assert_eq!(doc.get_pages().len(), 2);

    // Both pages are upright and carry an image stream plus an appended text overlay.
    let mut embedded_text_count = 0usize;
    for page_id in doc.get_pages().values() {
        let page = doc.get_dictionary(*page_id).unwrap();
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 0);
        let box_vals: Vec<f64> = page
            .get(b"CropBox")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|o| operand_f64(o).unwrap())
            .collect();
        let (pw, ph) = (box_vals[2] - box_vals[0], box_vals[3] - box_vals[1]);
        assert!(pw > 0.0 && ph > 0.0);

        let refs = content_refs(&doc, *page_id);
        assert_eq!(refs.len(), 2, "expected image draw + overlay streams");
        let overlay = doc
            .get_object(refs[1])
            .unwrap()
            .as_stream()
            .unwrap()
            .decompressed_content()
            .unwrap();
        let ops = Stream::new(dictionary! {}, overlay)
            .decode_content()
            .unwrap()
            .operations;
        for op in ops {
            if op.operator == "Tm" {
                let nums: Vec<f64> = op.operands.iter().filter_map(operand_f64).collect();
                assert_eq!(nums.len(), 6);
                let (tx, ty) = (nums[4], nums[5]);
                assert!(
                    tx >= -1.0 && tx <= pw + 1.0 && ty >= -1.0 && ty <= ph + 1.0,
                    "overlay text matrix ({tx},{ty}) outside unified page {pw}x{ph}"
                );
                embedded_text_count += 1;
            }
        }
    }
    assert!(
        embedded_text_count > 0,
        "OCR must embed transparent text on whitened pages"
    );
    // Output page images are the Layer 2 encoded images, not the old layer 1 form.
    assert_eq!(page_image_streams(&doc).len(), 2);
}

fn blank_page_pdf(w_pt: f64, h_pt: f64) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(w_pt), Object::Real(h_pt)],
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
fn huge_mediabox_page_render_is_capped_at_4200px() {
    let input = blank_page_pdf(100_000.0, 100_000.0);
    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.dpi = 300.0;
    let (doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
    let height = img.dict.get(b"Height").unwrap().as_i64().unwrap();
    assert!(
        width > 0 && width <= 4200,
        "huge page width must be capped: {width}"
    );
    assert!(
        height > 0 && height <= 4200,
        "huge page height must be capped: {height}"
    );
}

#[test]
fn zero_width_mediabox_is_rejected_without_panicking() {
    let input = blank_page_pdf(0.0, 100.0);
    let err = split_pdf_bytes(input, &SplitOptions::default()).unwrap_err();
    assert!(
        matches!(err, pdfukei::PdfukeiError::PdfStructure(_)),
        "expected PdfStructure error, got {err:?}"
    );
}
