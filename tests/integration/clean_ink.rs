//! Ink-contrast Layer 2 tests: per-page black point estimation, hue-preserving
//! luminance correction, mode coverage, and page skips.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{CleanMode, ColorClass, DewarpMesh, PageCleanModeOverride, PageCleanOverride};
use pdfukei::geometry::Rotation;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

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

fn single_image_page(rgb: Vec<u8>, w: u32, h: u32) -> Vec<u8> {
    build_image_pdf(&[ImagePage {
        w_pt: w as f32,
        h_pt: h as f32,
        px_w: w,
        px_h: h,
        rgb,
    }])
}

fn single_image_page_at_dpi(rgb: Vec<u8>, w: u32, h: u32, dpi: f32) -> Vec<u8> {
    build_image_pdf(&[ImagePage {
        w_pt: w as f32 * 72.0 / dpi,
        h_pt: h as f32 * 72.0 / dpi,
        px_w: w,
        px_h: h,
        rgb,
    }])
}

fn luma_rgb(px: [u8; 3]) -> f64 {
    0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2])
}

fn mean_luma_mask(rgb: &[u8], mask: &[bool]) -> f64 {
    let mut sum = 0.0;
    let mut count = 0usize;
    for (i, &selected) in mask.iter().enumerate() {
        if selected {
            sum += pixel_luma(rgb, i * 3);
            count += 1;
        }
    }
    sum / count.max(1) as f64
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

fn decode_rgb(stream: &Stream) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(&stream.content).expect("decode output JPEG");
    let rgb = img.to_rgb8();
    (rgb.width(), rgb.height(), rgb.into_raw())
}

fn pixel_luma(rgb: &[u8], idx: usize) -> f64 {
    0.299 * f64::from(rgb[idx]) + 0.587 * f64::from(rgb[idx + 1]) + 0.114 * f64::from(rgb[idx + 2])
}

fn percentile(mut values: Vec<f64>, p: f64) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((p / 100.0) * values.len() as f64) as usize;
    values[idx.min(values.len() - 1)]
}

fn hue_deg(r: f64, g: f64, b: f64) -> f64 {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if delta <= 1e-9 {
        return 0.0;
    }
    let h = if (max - r).abs() < 1e-9 {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() < 1e-9 {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (h + 360.0) % 360.0
}

fn hue_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

/// 4px horizontal ink bars every 24 rows on a paper background.
fn bar_scan(w: u32, h: u32, bg: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            let px = if y % 24 < 4 { ink } else { bg };
            rgb[idx..idx + 3].copy_from_slice(&px);
        }
    }
    rgb
}

fn region_pixels(rgb: &[u8], w: u32, h: u32, rows: std::ops::Range<u32>) -> Vec<f64> {
    let mut out = Vec::new();
    for y in 0..h {
        if rows.contains(&(y % 24)) {
            for x in 0..w {
                out.push(pixel_luma(rgb, ((y * w + x) * 3) as usize));
            }
        }
    }
    out
}

fn region_mean_rgb(
    rgb: &[u8],
    w: u32,
    h: u32,
    xr: (f64, f64),
    rows: std::ops::Range<u32>,
) -> (f64, f64, f64) {
    let x0 = ((xr.0 * f64::from(w)) as u32).min(w - 1);
    let x1 = ((xr.1 * f64::from(w)) as u32).clamp(x0 + 1, w);
    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for y in 0..h {
        if !rows.contains(&(y % 24)) {
            continue;
        }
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

fn thin_scan_opts() -> SplitOptions {
    let mut opts = SplitOptions::default();
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 1.0;
    opts.clean.dpi = 72.0;
    opts
}

#[test]
fn ink_darken_lowers_thin_ink_and_normalizes_background() {
    let (w, h) = (240u32, 320u32);
    let pdf = single_image_page(bar_scan(w, h, [245; 3], [140; 3]), w, h);
    let opts = thin_scan_opts();
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    let page = &clean.summary.pages[0];
    assert_eq!(page.ink_applied, Some(true));
    let black_point = page.ink_black_point.expect("black point");
    assert!(
        (100..=160).contains(&black_point),
        "black point {black_point} must track the faint ink"
    );
    assert_eq!(page.detected_color_space, Some(ColorClass::Gray));

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, ih, rgb) = decode_rgb(page_first_image(&doc, page_id));
    let ink = percentile(region_pixels(&rgb, iw, ih, 1..3), 5.0);
    assert!(ink <= 60.0, "ink 5th percentile {ink} must be <= 60");
    let bg = percentile(region_pixels(&rgb, iw, ih, 12..20), 50.0);
    assert!(bg >= 250.0, "background {bg} must be >= 250");
}

#[test]
fn ink_darken_keeps_dense_ink_within_two_steps() {
    let (w, h) = (240u32, 320u32);
    let pdf = single_image_page(bar_scan(w, h, [255; 3], [20; 3]), w, h);
    let (doc, report) = split_pdf_bytes(pdf, &thin_scan_opts()).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(clean.summary.pages[0].ink_applied, Some(false));

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, ih, rgb) = decode_rgb(page_first_image(&doc, page_id));
    let ink = percentile(region_pixels(&rgb, iw, ih, 1..3), 50.0);
    assert!(
        (ink - 20.0).abs() <= 2.0,
        "already-dark ink must change at most 2 steps, got {ink}"
    );
}

#[test]
fn ink_darken_preserves_red_hue() {
    let (w, h) = (240u32, 320u32);
    let pdf = single_image_page(bar_scan(w, h, [245; 3], [205, 30, 30]), w, h);
    let (doc, report) = split_pdf_bytes(pdf, &thin_scan_opts()).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(clean.summary.pages[0].ink_applied, Some(true));
    assert_eq!(
        clean.summary.pages[0].detected_color_space,
        Some(ColorClass::Color)
    );

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, ih, rgb) = decode_rgb(page_first_image(&doc, page_id));
    let (r, g, b) = region_mean_rgb(&rgb, iw, ih, (0.1, 0.9), 1..3);
    let before = hue_deg(205.0, 30.0, 30.0);
    let after = hue_deg(r, g, b);
    assert!(
        hue_diff(before, after) <= 5.0,
        "red hue drifted: before={before} after={after} ({r},{g},{b})"
    );
    assert!(r > g && r > b, "red must stay red: {r},{g},{b}");
}

#[test]
fn whiten_with_darken_ink_keeps_thin_strokes_and_ruby_without_whiteout() {
    let (w, h) = (320u32, 400u32);
    let bg = [250u8, 250, 250];
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for px in rgb.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&bg);
    }
    let mut thin_mask = vec![false; (w * h) as usize];
    let mut bold_mask = vec![false; (w * h) as usize];
    let band = [155u8, 165, 175, 185, 195, 205, 215, 220, 225, 230];

    // Thin 1px strokes and small 2x2 ruby-like glyphs spanning the 155..230 band.
    let mut line_idx = 0usize;
    for y in (12..286).step_by(7) {
        let v = band[line_idx % band.len()];
        line_idx += 1;
        for x in 16..304 {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&[v, v, v]);
            thin_mask[(y * w + x) as usize] = true;
        }
        let v2 = band[(line_idx + 3) % band.len()];
        line_idx += 1;
        for (rx, ry) in [
            (40u32, y + 2),
            (96, y + 3),
            (140, y + 2),
            (200, y + 3),
            (240, y + 2),
        ] {
            for dy in 0..2u32 {
                for dx in 0..2u32 {
                    let (px, py) = (rx + dx, ry + dy);
                    if px < w && py < h {
                        let idx = ((py * w + px) * 3) as usize;
                        rgb[idx..idx + 3].copy_from_slice(&[v2, v2, v2]);
                        thin_mask[(py * w + px) as usize] = true;
                    }
                }
            }
        }
    }
    // Bold 3px strokes remain sparse so the black point tracks the thin band.
    for y in [330u32, 340u32] {
        for dy in 0..3u32 {
            for x in 16..304 {
                let idx = (((y + dy) * w + x) * 3) as usize;
                rgb[idx..idx + 3].copy_from_slice(&[90, 90, 90]);
                bold_mask[((y + dy) * w + x) as usize] = true;
            }
        }
    }
    let orig_thin_mean = mean_luma_mask(&rgb, &thin_mask);
    let orig_bold_mean = mean_luma_mask(&rgb, &bold_mask);
    assert!((185.0..=210.0).contains(&orig_thin_mean));

    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.whiten_strength = 0.5;
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 0.8;
    opts.clean.dpi = 72.0;
    let pdf = single_image_page(rgb, w, h);
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(clean.summary.pages[0].ink_applied, Some(true));

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, ih, out) = decode_rgb(page_first_image(&doc, page_id));
    assert_eq!((iw, ih), (w, h));

    let mut sum = 0.0;
    let mut count = 0usize;
    let mut whiteout = 0usize;
    for (i, &selected) in thin_mask.iter().enumerate() {
        if !selected {
            continue;
        }
        let lum = pixel_luma(&out, i * 3);
        sum += lum;
        count += 1;
        if lum >= 245.0 {
            whiteout += 1;
        }
    }
    let whiteout_fraction = whiteout as f64 / count as f64;
    assert_eq!(
        whiteout_fraction, 0.0,
        "thin strokes/ruby must not blow out to white: {whiteout}/{count}"
    );
    let thin_after = sum / count as f64;
    assert!(
        thin_after < 155.0,
        "thin band must darken clearly: before={orig_thin_mean:.1} after={thin_after:.1}"
    );

    let bold_after = mean_luma_mask(&out, &bold_mask);
    assert!(
        bold_after <= orig_bold_mean - 20.0,
        "bold strokes must darken: before={orig_bold_mean:.1} after={bold_after:.1}"
    );

    let mut paper = Vec::new();
    for y in 360..395 {
        for x in 16..304 {
            paper.push(pixel_luma(&out, ((y * w + x) * 3) as usize));
        }
    }
    let paper_p5 = percentile(paper, 5.0);
    assert!(paper_p5 >= 252.0, "paper p5 {paper_p5} must be >= 252");
}

#[test]
fn whiten_with_darken_ink_preserves_small_color_legends_and_darkens_gray_text() {
    let (w, h) = (320u32, 400u32);
    let bg = [245u8, 245, 245];
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for px in rgb.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&bg);
    }
    // 14x14 px legends sit inside single analysis tiles at 150 DPI, below the
    // 4-tile figure protection component threshold.
    let legends = [
        ([70u8, 140, 225], 17u32, 17u32),
        ([240u8, 150, 60], 81u32, 17u32),
        ([90u8, 190, 110], 145u32, 17u32),
    ];
    for &(color, x0, y0) in &legends {
        for y in y0..y0 + 14 {
            for x in x0..x0 + 14 {
                let idx = ((y * w + x) * 3) as usize;
                rgb[idx..idx + 3].copy_from_slice(&color);
            }
        }
    }
    for y in 48..392 {
        if (4..8).contains(&(y % 24)) {
            for x in 8..312 {
                let idx = ((y * w + x) * 3) as usize;
                rgb[idx..idx + 3].copy_from_slice(&[140, 140, 140]);
            }
        }
    }

    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.whiten_strength = 0.5;
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 0.8;
    opts.clean.dpi = 150.0;
    let pdf = single_image_page_at_dpi(rgb, w, h, 150.0);
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    let page = &clean.summary.pages[0];
    assert_eq!(page.ink_applied, Some(true));
    assert_eq!(page.detected_color_space, Some(ColorClass::Color));

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, ih, out) = decode_rgb(page_first_image(&doc, page_id));
    assert_eq!((iw, ih), (w, h));

    for &(color, x0, y0) in &legends {
        let mut sum = [0.0f64; 3];
        let mut n = 0.0f64;
        for y in y0 + 2..y0 + 12 {
            for x in x0 + 2..x0 + 12 {
                let idx = ((y * w + x) * 3) as usize;
                for c in 0..3 {
                    sum[c] += f64::from(out[idx + c]);
                }
                n += 1.0;
            }
        }
        let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
        let before_hue = hue_deg(
            f64::from(color[0]),
            f64::from(color[1]),
            f64::from(color[2]),
        );
        let after_hue = hue_deg(r, g, b);
        assert!(
            hue_diff(before_hue, after_hue) <= 5.0,
            "legend {color:?} hue drifted: before={before_hue} after={after_hue} ({r},{g},{b})"
        );
        let before_luma = luma_rgb(color);
        let after_luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let before_chroma = f64::from(color[0].max(color[1]).max(color[2]))
            - f64::from(color[0].min(color[1]).min(color[2]));
        let after_chroma = r.max(g).max(b) - r.min(g).min(b);
        assert!(
            after_luma >= 0.70 * before_luma,
            "legend {color:?} darkened too much: before={before_luma:.1} after={after_luma:.1}"
        );
        assert!(
            after_chroma >= 0.65 * before_chroma,
            "legend {color:?} lost chroma: before={before_chroma:.1} after={after_chroma:.1}"
        );
    }

    let mut text_sum = 0.0;
    let mut text_count = 0usize;
    for y in 48..392 {
        if (5..7).contains(&(y % 24)) {
            for x in 8..312 {
                text_sum += pixel_luma(&out, ((y * w + x) * 3) as usize);
                text_count += 1;
            }
        }
    }
    let text_after = text_sum / text_count.max(1) as f64;
    assert!(
        text_after <= 90.0,
        "gray text must darken clearly, got {text_after:.1}"
    );
}

#[test]
fn whitening_and_darkening_preserves_bleedthrough_on_white_and_warm_paper() {
    let (w, h) = (240u32, 320u32);
    fn build_page(paper: [u8; 3]) -> Vec<u8> {
        let (w, h) = (240u32, 320u32);
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        for px in rgb.as_chunks_mut::<3>().0 {
            px.copy_from_slice(&paper);
        }
        // 6x6 bleed-through patches aligned inside single 8px analysis tiles so
        // they stay below the figure protection threshold.
        for (bk, bm) in [
            (2u32, 2u32),
            (6, 3),
            (10, 5),
            (14, 7),
            (18, 9),
            (4, 14),
            (8, 17),
            (12, 20),
            (16, 23),
            (20, 26),
        ] {
            let x0 = bk * 8 + 1;
            let y0 = bm * 8 + 1;
            for y in y0..y0 + 6 {
                for x in x0..x0 + 6 {
                    let idx = ((y * w + x) * 3) as usize;
                    rgb[idx..idx + 3].copy_from_slice(&[228, 228, 228]);
                }
            }
        }
        // Thin 1px characters near the bottom.
        for y in [292u32, 295, 298] {
            for x in 20..220 {
                let idx = ((y * w + x) * 3) as usize;
                rgb[idx..idx + 3].copy_from_slice(&[140, 140, 140]);
            }
        }
        rgb
    }

    let cases = [
        ("white", [255u8, 255, 255], 210.0f64, 238.0f64),
        ("warm", [240u8, 237, 232], 245.0f64, 255.0f64),
    ];
    for (label, paper, min_bleed, max_bleed) in cases {
        let rgb = build_page(paper);
        let mut opts = SplitOptions::default();
        opts.clean.whiten = true;
        opts.clean.whiten_strength = 0.5;
        opts.clean.darken_ink = true;
        opts.clean.ink_strength = 0.8;
        opts.clean.dpi = 72.0;
        let pdf = single_image_page(rgb, w, h);
        let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        let clean = report.clean.expect("clean report");
        assert_eq!(clean.summary.pages[0].ink_applied, Some(true), "{label}");
        let page_id = *doc.get_pages().values().next().unwrap();
        let (iw, ih, out) = decode_rgb(page_first_image(&doc, page_id));
        assert_eq!((iw, ih), (w, h));

        // Interior of each bleed-through patch (excludes 1px patch edges).
        let mut bleed_sum = 0.0;
        let mut bleed_count = 0usize;
        for (bk, bm) in [
            (2u32, 2u32),
            (6, 3),
            (10, 5),
            (14, 7),
            (18, 9),
            (4, 14),
            (8, 17),
            (12, 20),
            (16, 23),
            (20, 26),
        ] {
            let x0 = bk * 8 + 1;
            let y0 = bm * 8 + 1;
            for y in y0 + 1..y0 + 5 {
                for x in x0 + 1..x0 + 5 {
                    bleed_sum += pixel_luma(&out, ((y * w + x) * 3) as usize);
                    bleed_count += 1;
                }
            }
        }
        let bleed_after = bleed_sum / bleed_count as f64;
        assert!(
            bleed_after >= min_bleed && bleed_after <= max_bleed,
            "{label} bleed-through luma {bleed_after:.1} outside {min_bleed}..={max_bleed}"
        );

        let mut text_sum = 0.0;
        let mut text_count = 0usize;
        for y in [292u32, 295, 298] {
            for x in 20..220 {
                text_sum += pixel_luma(&out, ((y * w + x) * 3) as usize);
                text_count += 1;
            }
        }
        let text_after = text_sum / text_count as f64;
        assert!(
            text_after <= 110.0,
            "{label} thin 1px text must darken, got {text_after:.1}"
        );
    }
}

#[test]
fn ink_darken_preserves_sparse_colored_map_across_whole_page() {
    let (w, h) = (200u32, 300u32);
    let mut rgb = bar_scan(w, h, [245; 3], [140; 3]);
    // 6x6 red mark is ~0.06% of the page: enough for a real map route, but
    // below the old 0.1% gray-classification threshold.
    for y in 10..16 {
        for x in 100..106 {
            let idx = ((y * w + x) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&[205, 30, 30]);
        }
    }
    let mut opts = thin_scan_opts();
    opts.clean.whiten = true;
    opts.clean.whiten_strength = 0.75;
    let pdf = single_image_page(rgb, w, h);
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    let page = &clean.summary.pages[0];
    assert_eq!(
        page.detected_color_space,
        Some(ColorClass::Color),
        "small but real colored map marks must keep the page in color"
    );
    assert_eq!(page.effective_clean_mode, Some(CleanMode::Auto));

    let page_id = *doc.get_pages().values().next().unwrap();
    let (iw, _ih, out_rgb) = decode_rgb(page_first_image(&doc, page_id));
    let mut sum = [0.0f64; 3];
    let mut count = 0.0f64;
    for y in 10..16 {
        for x in 100..106 {
            let idx = ((y * iw + x) * 3) as usize;
            for c in 0..3 {
                sum[c] += f64::from(out_rgb[idx + c]);
            }
            count += 1.0;
        }
    }
    let (r, g, b) = (sum[0] / count, sum[1] / count, sum[2] / count);
    let before = hue_deg(205.0, 30.0, 30.0);
    let after = hue_deg(r, g, b);
    assert!(
        hue_diff(before, after) <= 5.0,
        "red map mark hue drifted: before={before} after={after} ({r},{g},{b})"
    );
    assert!(
        r > g + 20.0 && r > b + 20.0,
        "map mark must stay red: {r},{g},{b}"
    );
}

#[test]
fn ink_darken_runs_in_auto_gray_and_mono_modes() {
    let (w, h) = (240u32, 320u32);
    for mode in [CleanMode::Auto, CleanMode::Gray, CleanMode::Mono] {
        let pdf = single_image_page(bar_scan(w, h, [245; 3], [140; 3]), w, h);
        let mut opts = thin_scan_opts();
        opts.clean.mode = mode;
        let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        let clean = report.clean.expect("clean report");
        assert_eq!(
            clean.summary.pages[0].ink_applied,
            Some(true),
            "mode {mode:?} must apply ink darkening"
        );
        let page_id = *doc.get_pages().values().next().unwrap();
        let filter = page_first_image(&doc, page_id)
            .dict
            .get(b"Filter")
            .unwrap()
            .as_name()
            .unwrap()
            .to_vec();
        match mode {
            CleanMode::Mono => assert_eq!(filter, b"CCITTFaxDecode"),
            _ => assert_eq!(filter, b"DCTDecode"),
        }
    }
}

#[test]
fn ink_darken_respects_no_clean_and_mode_off_pages() {
    let (w, h) = (240u32, 320u32);
    for override_kind in ["no_clean", "off"] {
        let pdf = single_image_page(bar_scan(w, h, [245; 3], [140; 3]), w, h);
        let mut opts = thin_scan_opts();
        let mut ov = PageCleanOverride::default();
        match override_kind {
            "no_clean" => ov.no_clean = true,
            _ => ov.mode = Some(PageCleanModeOverride::Off),
        }
        opts.clean.page_overrides.insert(1, ov);
        let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        let clean = report.clean.expect("clean report");
        let page = &clean.summary.pages[0];
        assert_eq!(
            page.skipped_reason,
            Some(pdfukei::clean::CleanSkipReason::UserOverride)
        );
        assert_eq!(page.ink_applied, None, "skipped pages report no ink fields");
        // The original Flate image is kept untouched (no Layer 2 re-encode).
        let page_id = *doc.get_pages().values().next().unwrap();
        assert_eq!(
            page_first_image(&doc, page_id)
                .dict
                .get(b"Filter")
                .unwrap()
                .as_name()
                .unwrap(),
            b"FlateDecode"
        );
    }
}

#[test]
fn ink_darken_combines_with_rotate_pages_and_manual_dewarp() {
    let (w, h) = (240u32, 320u32);
    let pdf = single_image_page(bar_scan(w, h, [245; 3], [140; 3]), w, h);
    let mut opts = thin_scan_opts();
    opts.clean.rotate_pages.insert(1, Rotation::Deg90);
    opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    assert!(!clean.summary.pages.is_empty());
    for page in &clean.summary.pages {
        assert_eq!(page.ink_applied, Some(true));
    }
    assert!(!doc.get_pages().is_empty());
}

#[test]
fn ink_darken_combines_with_redact_hidden() {
    let (w, h) = (1000u32, 600u32);
    let mut rgb = vec![225u8; (w * h * 3) as usize];
    for y in 100..500 {
        for x in 80..900 {
            let idx = ((y * w + x) * 3) as usize;
            let px: [u8; 3] = if x < 380 && y % 24 < 4 {
                [140, 140, 140]
            } else if x >= 620 {
                [225, 20, 20]
            } else {
                [225, 225, 225]
            };
            rgb[idx..idx + 3].copy_from_slice(&px);
        }
    }
    let pdf = single_image_page(rgb, w, h);
    let mut opts = thin_scan_opts();
    opts.page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceLeftOnly);
    opts.redact_hidden = true;
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(clean.summary.pages[0].ink_applied, Some(true));

    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    assert_eq!(
        img.dict.get(b"Filter").unwrap().as_name().unwrap(),
        b"DCTDecode",
        "Layer 2 must replace the page instead of Step 2 redaction"
    );
    let (_, _, out) = decode_rgb(img);
    let hidden_red = out
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|px| px[0] > 150 && px[1] < 90 && px[2] < 90)
        .count();
    assert_eq!(hidden_red, 0, "hidden red half must not survive");
}
