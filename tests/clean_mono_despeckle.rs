//! PBI-05 integration/E2E tests: mono CCITT G4, conservative despeckle,
//! and per-page mode overrides (`--clean-mode-pages`).

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{CleanMode, ColorClass, PageCleanModeOverride, PageCleanOverride};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

struct ImagePage {
    w_pt: f32,
    h_pt: f32,
    px_w: u32,
    px_h: u32,
    rgb: Vec<u8>,
}

fn build_image_pdf(pages: &[ImagePage]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for page in pages {
        let mut img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => i64::from(page.px_w),
                "Height" => i64::from(page.px_h),
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "FlateDecode",
            },
            zlib_compress(&page.rgb),
        );
        img_stream.allows_compression = false;
        let img_id = doc.add_object(img_stream);
        let ops = vec![
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![
                    Object::Real(f64::from(page.w_pt)),
                    0.into(),
                    0.into(),
                    Object::Real(f64::from(page.h_pt)),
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
            "MediaBox" => vec![
                0.into(),
                0.into(),
                Object::Real(f64::from(page.w_pt)),
                Object::Real(f64::from(page.h_pt)),
            ],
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
            "Count" => pages.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn set_px(rgb: &mut [u8], w: usize, x: usize, y: usize, v: (u8, u8, u8)) {
    let base = (y * w + x) * 3;
    rgb[base] = v.0;
    rgb[base + 1] = v.1;
    rgb[base + 2] = v.2;
}

fn gray_rgb(w: u32, h: u32, bg: u8) -> Vec<u8> {
    vec![bg; (w * h * 3) as usize]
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

/// Render one page of a serialized PDF via hayro and return `(w, h, luma)`.
fn render_page_luma(pdf_bytes: &[u8], page_index: usize, scale: f32) -> (u32, u32, Vec<u8>) {
    let pdf = Pdf::new(Arc::new(pdf_bytes.to_vec())).unwrap();
    let pages = pdf.pages();
    let page = pages.get(page_index).unwrap();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let settings = RenderSettings::default();
    let pixmap = render(
        page,
        &cache,
        &interpreter,
        &settings,
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..Default::default()
        },
    );
    let w = u32::from(pixmap.width());
    let h = u32::from(pixmap.height());
    let rgba = pixmap.data_as_u8_slice();
    let mut luma = Vec::with_capacity((w * h) as usize);
    for px in rgba.as_chunks::<4>().0.iter().take((w * h) as usize) {
        let inv = 255u16.saturating_sub(u16::from(px[3]));
        let r = (u16::from(px[0]) + inv).min(255);
        let g = (u16::from(px[1]) + inv).min(255);
        let b = (u16::from(px[2]) + inv).min(255);
        let y = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
        luma.push(y.round().clamp(0.0, 255.0) as u8);
    }
    (w, h, luma)
}

fn region_mean_luma(luma: &[u8], w: u32, h: u32, xr: (f64, f64), yr: (f64, f64)) -> f64 {
    let x0 = ((xr.0 * f64::from(w)) as u32).min(w - 1);
    let x1 = ((xr.1 * f64::from(w)) as u32).clamp(x0 + 1, w);
    let y0 = ((yr.0 * f64::from(h)) as u32).min(h - 1);
    let y1 = ((yr.1 * f64::from(h)) as u32).clamp(y0 + 1, h);
    let mut sum = 0.0f64;
    let mut n = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += f64::from(luma[(y * w + x) as usize]);
            n += 1.0;
        }
    }
    sum / n
}

/// Page 1: text problem (dark horizontal bars on light paper).
/// Page 2: map/photo-like page with red and blue colored regions plus midtones.
fn build_text_and_map_pdf() -> Vec<u8> {
    let (w, h) = (240u32, 320u32);
    let mut p1 = gray_rgb(w, h, 228);
    for (y0, y1) in [(60u32, 76u32), (120, 136), (180, 196), (240, 256)] {
        for y in y0..y1 {
            for x in 30..(w - 30) {
                set_px(&mut p1, w as usize, x as usize, y as usize, (25, 25, 25));
            }
        }
    }
    let mut p2 = gray_rgb(w, h, 228);
    // Red map block.
    for y in 40..120 {
        for x in 30..100 {
            set_px(&mut p2, w as usize, x as usize, y as usize, (205, 35, 35));
        }
    }
    // Blue map block.
    for y in 150..220 {
        for x in 120..200 {
            set_px(&mut p2, w as usize, x as usize, y as usize, (35, 70, 200));
        }
    }
    // Gray halftone patch.
    for y in 230..290 {
        for x in 40..180 {
            let v = 150u8;
            set_px(&mut p2, w as usize, x as usize, y as usize, (v, v, v));
        }
    }
    build_image_pdf(&[
        ImagePage {
            w_pt: 240.0,
            h_pt: 320.0,
            px_w: w,
            px_h: h,
            rgb: p1,
        },
        ImagePage {
            w_pt: 240.0,
            h_pt: 320.0,
            px_w: w,
            px_h: h,
            rgb: p2,
        },
    ])
}

#[test]
fn mono_mode_outputs_ccitt_g4_and_page_override_keeps_color_auto_jpeg() {
    let input = build_text_and_map_pdf();
    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.mode = CleanMode::Mono;
    opts.clean.dpi = 100.0;
    opts.clean.page_overrides.insert(
        2,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Auto),
            ..Default::default()
        },
    );

    let (mut doc, report) = split_pdf_bytes(input, &opts).unwrap();
    let clean = report.clean.unwrap();
    assert!(clean.summary.layer2_enabled);
    assert_eq!(
        clean.summary.pages[0].effective_clean_mode,
        Some(CleanMode::Mono)
    );
    assert_eq!(
        clean.summary.pages[0].detected_color_space,
        Some(ColorClass::Gray)
    );
    assert_eq!(
        clean.summary.pages[1].effective_clean_mode,
        Some(CleanMode::Auto)
    );
    assert_eq!(
        clean.summary.pages[1].detected_color_space,
        Some(ColorClass::Color)
    );

    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let p1_img = page_first_image(&doc, pages[0]);
    assert_eq!(
        p1_img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"CCITTFaxDecode"
    );
    assert_eq!(
        p1_img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceGray"
    );
    assert_eq!(
        p1_img
            .dict
            .get(b"BitsPerComponent")
            .unwrap()
            .as_i64()
            .unwrap(),
        1
    );
    let parms = p1_img.dict.get(b"DecodeParms").unwrap().as_dict().unwrap();
    assert_eq!(parms.get(b"K").unwrap().as_i64().unwrap(), -1);
    assert_eq!(
        parms.get(b"Columns").unwrap().as_i64().unwrap(),
        p1_img.dict.get(b"Width").unwrap().as_i64().unwrap()
    );
    assert_eq!(parms.get(b"BlackIs1").unwrap(), &Object::Boolean(false));

    let p2_img = page_first_image(&doc, pages[1]);
    assert_eq!(
        p2_img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"DCTDecode"
    );
    assert_eq!(
        p2_img.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceRGB"
    );
    // Render page 1 via hayro: polarity must not be inverted.
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    let (rw, rh, luma) = render_page_luma(&bytes, 0, 1.0);
    let bg = region_mean_luma(&luma, rw, rh, (0.02, 0.10), (0.02, 0.10));
    assert!(bg > 200.0, "mono background must stay bright, got {bg}");
    // First text bar at y = 60..76 of 320 -> 0.19..0.24.
    let bar = region_mean_luma(&luma, rw, rh, (0.25, 0.75), (0.20, 0.23));
    assert!(bar < 100.0, "mono text bar must render dark, got {bar}");
}

#[test]
fn despeckle_removes_isolated_dust_and_keeps_punctuation_dots() {
    let (w, h) = (160u32, 120u32);
    let mut rgb = gray_rgb(w, h, 230);
    // Isolated 2x2 dust speck at (10..12, 10..12).
    for y in 10..12 {
        for x in 10..12 {
            set_px(&mut rgb, w as usize, x, y, (20, 20, 20));
        }
    }
    // Text line y=40..46, x=30..130.
    for y in 40..46 {
        for x in 30..130 {
            set_px(&mut rgb, w as usize, x, y, (20, 20, 20));
        }
    }
    // Punctuation dot 2x2 just 3px left of the text line.
    for y in 42..44 {
        for x in 25..27 {
            set_px(&mut rgb, w as usize, x, y, (20, 20, 20));
        }
    }
    // Dakuten-like 2x2 dot 2px above the text line.
    for y in 36..38 {
        for x in 80..82 {
            set_px(&mut rgb, w as usize, x, y, (20, 20, 20));
        }
    }
    let input = build_image_pdf(&[ImagePage {
        w_pt: 160.0,
        h_pt: 120.0,
        px_w: w,
        px_h: h,
        rgb,
    }]);

    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.despeckle = true;
    opts.clean.dpi = 72.0;
    let (doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    assert_eq!(
        img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"DCTDecode"
    );
    let decoded = image::load_from_memory(&img.content).unwrap().to_luma8();
    assert_eq!((decoded.width(), decoded.height()), (w, h));

    let min_in = |x0: u32, y0: u32, x1: u32, y1: u32| -> u8 {
        let mut min = 255u8;
        for y in y0..y1 {
            for x in x0..x1 {
                min = min.min(decoded.get_pixel(x, y)[0]);
            }
        }
        min
    };
    let mean_in = |x0: u32, y0: u32, x1: u32, y1: u32| -> f64 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for y in y0..y1 {
            for x in x0..x1 {
                sum += f64::from(decoded.get_pixel(x, y)[0]);
                n += 1.0;
            }
        }
        sum / n
    };
    // Isolated 2x2 dust (with 1px margin) must be whitened.
    assert!(
        mean_in(8, 8, 14, 14) > 235.0,
        "isolated dust must be removed, mean={}",
        mean_in(8, 8, 14, 14)
    );
    assert!(
        min_in(24, 41, 28, 45) < 120,
        "punctuation dot near stroke must survive"
    );
    assert!(
        min_in(79, 35, 83, 39) < 120,
        "dakuten-like dot near stroke must survive"
    );
    assert!(min_in(60, 40, 100, 46) < 120, "text line must survive");
}

#[test]
fn mono_mode_keeps_dark_vignette_paper_light_and_text_dark() {
    let (w, h) = (160u32, 120u32);
    let mut rgb = gray_rgb(w, h, 0);
    for y in 0..h {
        for x in 0..w {
            let v = (100.0 + 140.0 * f64::from(x) / f64::from(w - 1)).round() as u8;
            set_px(&mut rgb, w as usize, x as usize, y as usize, (v, v, v));
        }
    }
    for y in 50..56 {
        for x in 60..100 {
            set_px(&mut rgb, w as usize, x as usize, y as usize, (25, 25, 25));
        }
    }
    let input = build_image_pdf(&[ImagePage {
        w_pt: 160.0,
        h_pt: 120.0,
        px_w: w,
        px_h: h,
        rgb,
    }]);
    let mut opts = SplitOptions::default();
    opts.clean.mode = CleanMode::Mono;
    opts.clean.dpi = 72.0;
    // Keep whitening off so Sauvola sees the raw dark vignette paper.
    opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Mono),
            ..Default::default()
        },
    );
    let (mut doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    assert_eq!(
        img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"CCITTFaxDecode"
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    let (rw, rh, luma) = render_page_luma(&bytes, 0, 1.0);
    let corner = region_mean_luma(&luma, rw, rh, (0.01, 0.10), (0.01, 0.10));
    assert!(
        corner > 200.0,
        "dark vignette paper must stay light, got {corner}"
    );
    let text = region_mean_luma(&luma, rw, rh, (0.42, 0.58), (0.43, 0.46));
    assert!(text < 100.0, "dark text must stay dark, got {text}");
}

#[test]
fn clean_mode_pages_off_skips_whitening_but_redacts_hidden_half() {
    let (w, h) = (1000u32, 600u32);
    let mut rgb = gray_rgb(w, h, 225);
    // Left visible marker: dark block.
    for y in 100..250 {
        for x in 80..220 {
            set_px(&mut rgb, w as usize, x, y, (20, 20, 20));
        }
    }
    // Hidden right marker: bright red blotch.
    for y in 100..500 {
        for x in 600..900 {
            set_px(&mut rgb, w as usize, x, y, (225, 20, 20));
        }
    }
    let input = build_image_pdf(&[ImagePage {
        w_pt: 1000.0,
        h_pt: 600.0,
        px_w: w,
        px_h: h,
        rgb,
    }]);

    let mut opts = SplitOptions::default();
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceLeftOnly);
    opts.redact_hidden = true;
    opts.clean.whiten = true;
    opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Off),
            ..Default::default()
        },
    );
    opts.clean.dpi = 72.0;

    let (doc, report) = split_pdf_bytes(input, &opts).unwrap();
    let clean = report.clean.unwrap();
    assert!(clean.summary.layer2_enabled);
    assert_eq!(clean.summary.pages[0].effective_clean_mode, None);
    assert_eq!(
        clean.summary.pages[0].skipped_reason,
        Some(pdfukei::clean::CleanSkipReason::UserOverride)
    );

    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    // Layer 2 was skipped, so the image was NOT re-encoded as JPEG.
    assert_eq!(
        img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"FlateDecode"
    );
    let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
    assert!(
        width <= 520,
        "Step 2 redaction must crop the hidden right half (width={width})"
    );
    let raw = img.decompressed_content().unwrap();
    let channels = 3usize;
    let px_count = raw.len() / channels;
    assert!(px_count > 0);
    // Ensure the hidden red marker is not present in the surviving pixel data.
    let mut red_pixels = 0usize;
    for px in raw.as_chunks::<3>().0 {
        if px[0] > 180 && px[1] < 80 && px[2] < 80 {
            red_pixels += 1;
        }
    }
    assert_eq!(
        red_pixels, 0,
        "hidden red pixels must not survive redaction"
    );
    // Visible left dark marker survives.
    let has_dark = raw.as_chunks::<3>().0.iter().any(|px| px[0] < 60);
    assert!(has_dark, "visible left marker must remain");
}

#[test]
fn cli_mono_override_despeckle_and_invalid_specs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("text_map.pdf");
    std::fs::write(&input, build_text_and_map_pdf()).unwrap();

    // Scenario 1 through the real CLI.
    let output = dir.path().join("mono_out.pdf");
    let out = Command::new(pdfukei_bin())
        .args([
            "--whiten",
            "--clean-mode",
            "mono",
            "--clean-mode-pages",
            "2:auto",
            "--clean-dpi",
            "100",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run mono CLI");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = Document::load(&output).unwrap();
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(
        page_first_image(&doc, pages[0])
            .dict
            .get(b"Filter")
            .unwrap()
            .as_name()
            .unwrap(),
        b"CCITTFaxDecode"
    );
    assert_eq!(
        page_first_image(&doc, pages[1])
            .dict
            .get(b"Filter")
            .unwrap()
            .as_name()
            .unwrap(),
        b"DCTDecode"
    );

    // Dry-run JSON exposes per-page effective modes.
    let dry = Command::new(pdfukei_bin())
        .args([
            "--whiten",
            "--clean-mode",
            "mono",
            "--clean-mode-pages",
            "2:auto",
            "--clean-dpi",
            "100",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(dry.status.success());
    let json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(json["clean"]["layer2_enabled"], true);
    assert_eq!(json["clean"]["pages"][0]["effective_clean_mode"], "mono");
    assert_eq!(json["clean"]["pages"][1]["effective_clean_mode"], "auto");

    // Invalid --clean-mode-pages specs must fail without creating output.
    for (idx, spec) in ["0:mono", "1:invalid", "1:mono,1:gray", "1"]
        .iter()
        .enumerate()
    {
        let bad_out = dir.path().join(format!("bad_{idx}.pdf"));
        let out = Command::new(pdfukei_bin())
            .args([
                "--whiten",
                "--clean-mode-pages",
                spec,
                "-o",
                bad_out.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "spec `{spec}` must fail");
        assert!(!bad_out.exists(), "spec `{spec}` must not create output");
    }
}
