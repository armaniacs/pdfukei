//! PBI-08 integration tests: continuous figure/photo protection during Layer 2
//! `--whiten` and `--darken-ink` (calibrated synthetic recipes from PBI-07).

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{DewarpMesh, PageCleanModeOverride, PageCleanOverride};
use pdfukei::geometry::Rotation;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn single_image_pdf(rgb: &[u8], w: u32, h: u32, dpi: f32) -> Vec<u8> {
    let w_pt = w as f32 * 72.0 / dpi;
    let h_pt = h as f32 * 72.0 / dpi;
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        zlib_compress(rgb),
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);
    let content = Content {
        operations: vec![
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
        ],
    }
    .encode()
    .unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            0.into(),
            0.into(),
            Object::Real(f64::from(w_pt)),
            Object::Real(f64::from(h_pt)),
        ],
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

fn luma_at(rgb: &[u8], i: usize) -> f64 {
    0.299 * f64::from(rgb[i]) + 0.587 * f64::from(rgb[i + 1]) + 0.114 * f64::from(rgb[i + 2])
}

fn fill_rgb(w: usize, h: usize, color: [u8; 3]) -> Vec<u8> {
    color.into_iter().cycle().take(w * h * 3).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_rect(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    c: [u8; 3],
) {
    for y in y0.min(h)..y1.min(h) {
        for x in x0.min(w)..x1.min(w) {
            let i = (y * w + x) * 3;
            rgb[i..i + 3].copy_from_slice(&c);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_lines(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    color: [u8; 3],
    line_step: usize,
    glyph_h: usize,
    glyph_w: usize,
    stroke: usize,
) {
    let mut y = y0;
    while y + glyph_h < y1 {
        let mut x = x0;
        while x + glyph_w < x1 {
            draw_rect(rgb, w, h, x, y, x + glyph_w, y + stroke, color);
            draw_rect(
                rgb,
                w,
                h,
                x,
                y + glyph_h / 2,
                x + glyph_w,
                y + glyph_h / 2 + stroke,
                color,
            );
            draw_rect(
                rgb,
                w,
                h,
                x,
                y + glyph_h - stroke,
                x + glyph_w,
                y + glyph_h,
                color,
            );
            draw_rect(rgb, w, h, x, y, x + stroke, y + glyph_h, color);
            draw_rect(
                rgb,
                w,
                h,
                x + glyph_w - stroke,
                y,
                x + glyph_w,
                y + glyph_h,
                color,
            );
            x += glyph_w + 6;
        }
        y += line_step;
    }
}

fn mean_luma_in(rgb: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
    let mut sum = 0.0;
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += luma_at(rgb, (y * w + x) * 3);
            n += 1;
        }
    }
    sum / n.max(1) as f64
}

fn mean_rgb_in(rgb: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> [f64; 3] {
    let mut s = [0.0; 3];
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 3;
            s[0] += f64::from(rgb[i]);
            s[1] += f64::from(rgb[i + 1]);
            s[2] += f64::from(rgb[i + 2]);
            n += 1;
        }
    }
    let nf = n.max(1) as f64;
    [s[0] / nf, s[1] / nf, s[2] / nf]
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

#[allow(clippy::too_many_arguments)]
fn text_ink_percentile(
    rgb: &[u8],
    orig: &[u8],
    w: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    pct: f64,
) -> f64 {
    let mut vals = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 3;
            if luma_at(orig, i) < 180.0 {
                vals.push(luma_at(rgb, i));
            }
        }
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((pct / 100.0) * vals.len() as f64) as usize;
    vals[idx.min(vals.len() - 1)]
}

#[test]
fn protects_dark_color_and_mono_photos_and_prevents_black_point_hijack() {
    let (w, h) = (1200usize, 1600usize);
    for is_color in [true, false] {
        let mut rgb = fill_rgb(w, h, [254, 254, 254]);
        draw_text_lines(
            &mut rgb,
            w,
            h,
            100,
            120,
            1100,
            620,
            [144, 144, 144],
            48,
            16,
            14,
            2,
        );
        for y in 740..1080 {
            for x in 280..920 {
                let fx = (x - 280) as f64 / 640.0;
                let fy = (y - 740) as f64 / 340.0;
                let i = (y * w + x) * 3;
                if is_color {
                    let r = (72.0 + 60.0 * fx + 25.0 * (fy * 6.0).sin()).clamp(40.0, 190.0) as u8;
                    let g = (58.0 + 42.0 * fx + 18.0 * (fy * 8.0).cos()).clamp(30.0, 160.0) as u8;
                    let b = (48.0 + 30.0 * fx + 12.0 * (fx * 10.0).sin()).clamp(25.0, 140.0) as u8;
                    rgb[i..i + 3].copy_from_slice(&[r, g, b]);
                } else {
                    let v = (65.0 + 135.0 * fx * (0.4 + 0.6 * fy) + 18.0 * (fx * 12.0).sin())
                        .clamp(40.0, 220.0) as u8;
                    rgb[i..i + 3].copy_from_slice(&[v, v, v]);
                }
            }
        }
        let orig_photo = mean_luma_in(&rgb, w, 320, 780, 880, 1040);
        let pdf = single_image_pdf(&rgb, w as u32, h as u32, 150.0);
        let mut opts = SplitOptions::default();
        opts.clean.darken_ink = true;
        opts.clean.ink_strength = 1.0;
        opts.clean.dpi = 150.0;

        let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        let page = &report.clean.unwrap().summary.pages[0];
        assert_eq!(page.ink_applied, Some(true));
        let bp = page.ink_black_point.unwrap();
        assert!(
            bp >= 130,
            "photo hijacked black point (is_color={is_color}): {bp}"
        );
        assert!(page.figure_protected_ratio.unwrap() >= 0.05);

        let page_id = *doc.get_pages().values().next().unwrap();
        let (ow, _, out) = decode_rgb(page_first_image(&doc, page_id));
        assert_eq!(ow as usize, w);
        let after_photo = mean_luma_in(&out, ow as usize, 320, 780, 880, 1040);
        assert!(
            (after_photo - orig_photo).abs() <= 5.0,
            "photo shadows drifted (is_color={is_color}): orig={orig_photo} after={after_photo}"
        );
        let text_p5 = text_ink_percentile(&out, &rgb, ow as usize, 100, 120, 1100, 620, 5.0);
        assert!(
            text_p5 <= 65.0,
            "text must darken (is_color={is_color}): {text_p5}"
        );
    }
}

#[test]
fn protects_300dpi_halftone_photo() {
    let (w, h) = (1200usize, 1600usize);
    let mut rgb = fill_rgb(w, h, [254, 254, 254]);
    draw_text_lines(
        &mut rgb,
        w,
        h,
        100,
        120,
        1100,
        480,
        [140, 140, 140],
        48,
        16,
        14,
        2,
    );
    for y in 620..1100 {
        for x in 280..920 {
            let fx = (x - 280) as f64 / 640.0;
            let fy = (y - 620) as f64 / 480.0;
            let tone = 0.25 + 0.50 * fx * (0.5 + 0.5 * fy);
            let dist =
                (((x % 4) as f64 - 1.5).powi(2) + ((y % 4) as f64 - 1.5).powi(2)).sqrt() / 2.2;
            let v = if dist < tone { 20u8 } else { 250u8 };
            let i = (y * w + x) * 3;
            rgb[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let pdf = single_image_pdf(&rgb, w as u32, h as u32, 300.0);
    let mut opts = SplitOptions::default();
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 1.0;
    opts.clean.dpi = 300.0;
    let (_doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    let bp = page.ink_black_point.unwrap();
    assert!(bp >= 130, "halftone dots dragged black point down: {bp}");
    assert!(page.figure_protected_ratio.unwrap() >= 0.05);
}

#[test]
fn whiten_preserves_pale_gray_diagrams_and_high_luma_yellow() {
    let (w, h) = (1200usize, 1600usize);
    let mut rgb = fill_rgb(w, h, [254, 254, 254]);
    draw_text_lines(
        &mut rgb,
        w,
        h,
        100,
        120,
        1100,
        420,
        [140, 140, 140],
        48,
        16,
        14,
        2,
    );
    draw_rect(&mut rgb, w, h, 250, 560, 550, 860, [202, 202, 202]);
    draw_rect(&mut rgb, w, h, 650, 560, 950, 860, [238, 238, 238]);
    draw_rect(&mut rgb, w, h, 200, 1020, 1000, 1080, [245, 220, 40]);
    draw_rect(&mut rgb, w, h, 200, 1140, 1000, 1200, [252, 240, 110]);
    let pdf = single_image_pdf(&rgb, w as u32, h as u32, 150.0);

    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.whiten_strength = 0.8;
    opts.clean.darken_ink = true;
    opts.clean.ink_strength = 0.8;
    opts.clean.dpi = 150.0;
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    assert!(page.figure_protected_ratio.unwrap() >= 0.10);

    let page_id = *doc.get_pages().values().next().unwrap();
    let (ow, _, out) = decode_rgb(page_first_image(&doc, page_id));
    let ow = ow as usize;
    assert!(mean_luma_in(&out, ow, 300, 600, 500, 820) <= 210.0);
    assert!(mean_luma_in(&out, ow, 700, 600, 900, 820) <= 242.0);
    assert!(mean_luma_in(&out, ow, 20, 20, 100, 80) >= 250.0);

    let y1 = mean_rgb_in(&out, ow, 250, 1030, 950, 1070);
    let y2 = mean_rgb_in(&out, ow, 250, 1150, 950, 1190);
    assert!(y1[0].max(y1[1]).max(y1[2]) - y1[0].min(y1[1]).min(y1[2]) >= 180.0);
    assert!(y2[0].max(y2[1]).max(y2[2]) - y2[0].min(y2[1]).min(y2[2]) >= 110.0);
    assert!(hue_diff(hue_deg(y1[0], y1[1], y1[2]), hue_deg(245.0, 220.0, 40.0)) <= 5.0);
}

#[test]
fn does_not_overprotect_thin_lineart_red_text_bleedthrough_or_warm_paper() {
    let (w, h) = (1200usize, 1600usize);
    // Thin B&W optical line art
    let mut optical = fill_rgb(w, h, [254, 254, 254]);
    draw_text_lines(
        &mut optical,
        w,
        h,
        100,
        120,
        1100,
        500,
        [140, 140, 140],
        48,
        16,
        14,
        2,
    );
    for t in 0..300 {
        draw_rect(
            &mut optical,
            w,
            h,
            400 + t / 2,
            1000 - t,
            402 + t / 2,
            1002 - t,
            [110, 110, 110],
        );
        draw_rect(
            &mut optical,
            w,
            h,
            550 + t / 2,
            700 + t,
            552 + t / 2,
            702 + t,
            [110, 110, 110],
        );
    }
    for x in (180..1020).step_by(12) {
        draw_rect(&mut optical, w, h, x, 850, x + 6, 852, [120, 120, 120]);
    }

    // Warm off-white paper with faint bleed-through
    let mut warm = fill_rgb(w, h, [240, 237, 232]);
    draw_text_lines(
        &mut warm,
        w,
        h,
        120,
        140,
        1080,
        1460,
        [228, 228, 228],
        56,
        16,
        14,
        2,
    );
    draw_text_lines(
        &mut warm,
        w,
        h,
        100,
        120,
        1100,
        1480,
        [130, 130, 130],
        48,
        16,
        14,
        2,
    );

    // Thin 1px red text
    let mut red = fill_rgb(w, h, [254, 254, 254]);
    let mut yy = 700;
    while yy + 16 < 900 {
        let mut xx = 100;
        while xx + 14 < 1100 {
            draw_rect(&mut red, w, h, xx, yy, xx + 14, yy + 1, [205, 30, 30]);
            draw_rect(&mut red, w, h, xx, yy + 7, xx + 14, yy + 8, [205, 30, 30]);
            draw_rect(&mut red, w, h, xx + 6, yy, xx + 7, yy + 16, [205, 30, 30]);
            xx += 20;
        }
        yy += 48;
    }

    for (label, buf) in [("optical", optical), ("warm", warm), ("red", red)] {
        let pdf = single_image_pdf(&buf, w as u32, h as u32, 150.0);
        let mut opts = SplitOptions::default();
        opts.clean.darken_ink = true;
        opts.clean.dpi = 150.0;
        let (_doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        let page = &report.clean.unwrap().summary.pages[0];
        assert_eq!(
            page.figure_protected_ratio,
            Some(0.0),
            "{label} must not be over-protected"
        );
    }
}

#[test]
fn sparse_text_drift_guard_and_full_page_photo_skip() {
    let (w, h) = (1200usize, 1600usize);
    // Sparse text + large dark photo
    let mut sparse = fill_rgb(w, h, [254, 254, 254]);
    draw_text_lines(
        &mut sparse,
        w,
        h,
        100,
        120,
        1100,
        260,
        [144, 144, 144],
        48,
        16,
        14,
        2,
    );
    for y in 420..1220 {
        for x in 180..1020 {
            let fx = (x - 180) as f64 / 840.0;
            let fy = (y - 420) as f64 / 800.0;
            let r = (55.0 + 70.0 * fx + 20.0 * (fy * 5.0).sin()).clamp(35.0, 160.0) as u8;
            let g = (45.0 + 50.0 * fx).clamp(30.0, 130.0) as u8;
            let b = (40.0 + 40.0 * fy).clamp(25.0, 120.0) as u8;
            let i = (y * w + x) * 3;
            sparse[i..i + 3].copy_from_slice(&[r, g, b]);
        }
    }
    let mut opts = SplitOptions::default();
    opts.clean.darken_ink = true;
    opts.clean.dpi = 150.0;
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&sparse, w as u32, h as u32, 150.0), &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    let bp = page.ink_black_point.unwrap();
    assert!(
        (130..=155).contains(&bp),
        "sparse text black point drifted: {bp}"
    );

    // Full-page photo (no unprotected non-paper text area)
    let mut full = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let fx = x as f64 / w as f64;
            let fy = y as f64 / h as f64;
            let r = (60.0 + 120.0 * fx).clamp(0.0, 255.0) as u8;
            let g = (50.0 + 100.0 * fy).clamp(0.0, 255.0) as u8;
            let b = (70.0 + 80.0 * fx * fy).clamp(0.0, 255.0) as u8;
            let i = (y * w + x) * 3;
            full[i..i + 3].copy_from_slice(&[r, g, b]);
        }
    }
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&full, w as u32, h as u32, 150.0), &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    assert_eq!(page.ink_applied, Some(false));
    assert_eq!(page.ink_black_point, Some(0));
}

#[test]
fn mrc_type2_binary_type4_and_overrides_compose_cleanly() {
    let (w, h) = (1200usize, 1600usize);
    // Type 2 MRC-like: crisp black text + cyan map
    let mut mrc = fill_rgb(w, h, [255, 255, 255]);
    draw_text_lines(
        &mut mrc,
        w,
        h,
        100,
        120,
        1100,
        620,
        [12, 12, 12],
        48,
        16,
        14,
        2,
    );
    draw_rect(&mut mrc, w, h, 240, 760, 960, 1240, [210, 232, 245]);
    draw_rect(&mut mrc, w, h, 420, 760, 440, 1240, [40, 150, 230]);
    let mut opts = SplitOptions::default();
    opts.clean.darken_ink = true;
    opts.clean.whiten = true;
    opts.clean.dpi = 150.0;
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&mrc, w as u32, h as u32, 150.0), &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    assert!(page.figure_protected_ratio.unwrap() >= 0.10);
    assert_eq!(
        page.ink_applied,
        Some(false),
        "crisp black stencil must not be over-darkened"
    );

    // Type 4 1-bit binary equivalent
    let mut bin = fill_rgb(w, h, [255, 255, 255]);
    draw_text_lines(
        &mut bin,
        w,
        h,
        100,
        120,
        1100,
        1480,
        [0, 0, 0],
        48,
        16,
        14,
        2,
    );
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&bin, w as u32, h as u32, 150.0), &opts).unwrap();
    let page = &report.clean.unwrap().summary.pages[0];
    assert_eq!(page.figure_protected_ratio, Some(0.0));
    assert_eq!(page.ink_black_point, Some(0));

    // --no-protect-figures omits telemetry
    let mut off_opts = opts.clone();
    off_opts.clean.protect_figures = false;
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&mrc, w as u32, h as u32, 150.0), &off_opts).unwrap();
    assert_eq!(
        report.clean.unwrap().summary.pages[0].figure_protected_ratio,
        None
    );

    // P:off skip omits telemetry; rotate + identity dewarp composes
    let mut skip_opts = opts.clone();
    skip_opts.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Off),
            ..Default::default()
        },
    );
    let (_doc, report) = split_pdf_bytes(
        single_image_pdf(&mrc, w as u32, h as u32, 150.0),
        &skip_opts,
    )
    .unwrap();
    assert_eq!(
        report.clean.unwrap().summary.pages[0].figure_protected_ratio,
        None
    );

    let mut combo = opts;
    combo.clean.rotate_pages.insert(1, Rotation::Deg90);
    combo.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let (_doc, report) =
        split_pdf_bytes(single_image_pdf(&mrc, w as u32, h as u32, 150.0), &combo).unwrap();
    assert!(
        report.clean.unwrap().summary.pages[0]
            .figure_protected_ratio
            .is_some()
    );
}
