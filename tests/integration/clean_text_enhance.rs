//! PBI-15 integration tests: opt-in classical text readability enhancement
//! (`--enhance-text` / `--enhance-strength`), protection, I1 pass-through, and
//! PBI-11 coexistence. Uses only deterministic synthetic pages.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{CleanMode, DewarpMesh, PageCleanOverride};
use pdfukei::geometry::Rotation;
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};
use sha2::{Digest, Sha256};

const W: usize = 600;
const H: usize = 900;
const DPI: f32 = 150.0;

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn single_image_page(rgb: &[u8], w: u32, h: u32, dpi: f32) -> Vec<u8> {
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

fn image_filter(doc: &Document, page_id: ObjectId) -> Vec<u8> {
    page_first_image(doc, page_id)
        .dict
        .get(b"Filter")
        .unwrap()
        .as_name()
        .unwrap()
        .to_vec()
}

fn decode_rgb(stream: &Stream) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(&stream.content).expect("decode output JPEG");
    let rgb = img.to_rgb8();
    (rgb.width(), rgb.height(), rgb.into_raw())
}

fn image_stream_sha256(stream: &Stream) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(&stream.content);
    h.finalize().into()
}

fn split_rgb(pdf: Vec<u8>, opts: &SplitOptions) -> (Vec<u8>, Vec<u8>) {
    let (doc, _report) = split_pdf_bytes(pdf, opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let stream = page_first_image(&doc, page_id);
    let (w, h, rgb) = decode_rgb(stream);
    assert_eq!(w as usize, W);
    assert!(
        h as usize >= H - 2,
        "rendered output unexpectedly small: {w}x{h}"
    );
    let mut bytes = Vec::new();
    let mut doc = doc;
    doc.save_to(&mut bytes).unwrap();
    (rgb, bytes)
}

fn pixel_luma(rgb: &[u8], idx: usize) -> f64 {
    0.299 * f64::from(rgb[idx]) + 0.587 * f64::from(rgb[idx + 1]) + 0.114 * f64::from(rgb[idx + 2])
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

fn gaussian_kernel(sigma: f64) -> Vec<f64> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i32;
    let mut k: Vec<f64> = (-radius..=radius)
        .map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f64 = k.iter().sum();
    for v in &mut k {
        *v /= total;
    }
    k
}

fn blur_rgb(rgb: &[u8], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    let kernel = gaussian_kernel(sigma);
    let radius = ((kernel.len() - 1) / 2) as i32;
    let src: Vec<f64> = rgb.iter().map(|&v| f64::from(v)).collect();
    let mut tmp = vec![0.0f64; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f64; 3];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sx = x as i32 + ki as i32 - radius;
                if sx >= 0 && sx < w as i32 {
                    let idx = (y * w + sx as usize) * 3;
                    for c in 0..3 {
                        sum[c] += kv * src[idx + c];
                    }
                }
            }
            let dst = (y * w + x) * 3;
            tmp[dst..dst + 3].copy_from_slice(&sum);
        }
    }
    let mut out = vec![0.0f64; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f64; 3];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy = y as i32 + ki as i32 - radius;
                if sy >= 0 && sy < h as i32 {
                    let idx = (sy as usize * w + x) * 3;
                    for c in 0..3 {
                        sum[c] += kv * tmp[idx + c];
                    }
                }
            }
            let dst = (y * w + x) * 3;
            out[dst..dst + 3].copy_from_slice(&sum);
        }
    }
    out
}

fn deterministic_noise(seed: &mut u64) -> f64 {
    // Approximate N(0,1) from 4 centered uniform samples (deterministic, bounded).
    let mut sum = 0.0;
    for _ in 0..4 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        sum += ((*seed >> 11) as f64 / (1u64 << 53) as f64) - 0.5;
    }
    sum * (3.0_f64 / 4.0_f64).sqrt() * 2.0
}

struct Fixture {
    rgb: Vec<u8>,
    counters: [(usize, usize, usize, usize); 3],
    gray202: (usize, usize, usize, usize),
    gray238: (usize, usize, usize, usize),
    color_photo: (usize, usize, usize, usize),
    mono_photo: (usize, usize, usize, usize),
    yellow: (usize, usize, usize, usize),
    halftone: (usize, usize, usize, usize),
    legends: [([u8; 3], usize, usize); 3],
    white_bleed: (usize, usize, usize, usize),
    warm_bleed: (usize, usize, usize, usize),
}

fn make_fixture(sigma: f64, fade: f64) -> Fixture {
    let mut clean = fill_rgb(W, H, [250, 250, 250]);
    draw_text_lines(
        &mut clean,
        W,
        H,
        30,
        16,
        570,
        150,
        [105, 105, 105],
        30,
        14,
        12,
        2,
    );
    let thin = [
        (170usize, 1usize, 100u8),
        (188, 2, 140),
        (206, 1, 190),
        (224, 2, 60),
    ];
    for &(y, px, ink) in &thin {
        draw_rect(&mut clean, W, H, 30, y, 320, y + px, [ink, ink, ink]);
    }
    let stroke_box = |rgb: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]| {
        draw_rect(rgb, W, H, x0, y0, x1, y0 + 2, c);
        draw_rect(rgb, W, H, x0, y1 - 2, x1, y1, c);
        draw_rect(rgb, W, H, x0, y0, x0 + 2, y1, c);
        draw_rect(rgb, W, H, x1 - 2, y0, x1, y1, c);
    };
    let ink = [110u8, 110, 110];
    let k = (30usize, 250usize, 74usize, 296usize);
    stroke_box(&mut clean, k.0, k.1, k.2, k.3, ink);
    let t = (96, 246, 152, 302);
    stroke_box(&mut clean, t.0, t.1, t.2, t.3, ink);
    draw_rect(&mut clean, W, H, 96, 273, 152, 275, ink);
    draw_rect(&mut clean, W, H, 123, 246, 125, 302, ink);
    let n = (176, 246, 212, 302);
    stroke_box(&mut clean, n.0, n.1, n.2, n.3, ink);
    draw_rect(&mut clean, W, H, 176, 273, 212, 275, ink);
    let counters = [k, t, n];

    let gray202 = (30, 330, 160, 430);
    draw_rect(
        &mut clean,
        W,
        H,
        gray202.0,
        gray202.1,
        gray202.2,
        gray202.3,
        [202, 202, 202],
    );
    let gray238 = (180, 330, 310, 430);
    draw_rect(
        &mut clean,
        W,
        H,
        gray238.0,
        gray238.1,
        gray238.2,
        gray238.3,
        [238, 238, 238],
    );
    let yellow = (30, 450, 310, 500);
    draw_rect(
        &mut clean,
        W,
        H,
        yellow.0,
        yellow.1,
        yellow.2,
        yellow.3,
        [245, 220, 40],
    );

    let color_photo = (340, 330, 570, 470);
    for y in color_photo.1..color_photo.3 {
        let fy = (y - color_photo.1) as f64 / (color_photo.3 - color_photo.1) as f64;
        for x in color_photo.0..color_photo.2 {
            let fx = (x - color_photo.0) as f64 / (color_photo.2 - color_photo.0) as f64;
            let r = (72.0 + 60.0 * fx + 25.0 * (fy * 6.0).sin()).clamp(40.0, 190.0);
            let g = (58.0 + 42.0 * fx + 18.0 * (fy * 8.0).cos()).clamp(30.0, 160.0);
            let b = (48.0 + 30.0 * fx + 12.0 * (fx * 10.0).sin()).clamp(25.0, 140.0);
            let i = (y * W + x) * 3;
            clean[i..i + 3].copy_from_slice(&[r as u8, g as u8, b as u8]);
        }
    }
    let mono_photo = (340, 480, 570, 610);
    for y in mono_photo.1..mono_photo.3 {
        let fy = (y - mono_photo.1) as f64 / (mono_photo.3 - mono_photo.1) as f64;
        for x in mono_photo.0..mono_photo.2 {
            let fx = (x - mono_photo.0) as f64 / (mono_photo.2 - mono_photo.0) as f64;
            let v = (65.0 + 135.0 * fx * (0.4 + 0.6 * fy) + 18.0 * (fx * 12.0).sin())
                .clamp(40.0, 220.0) as u8;
            let i = (y * W + x) * 3;
            clean[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let halftone = (340, 625, 570, 730);
    for y in halftone.1..halftone.3 {
        for x in halftone.0..halftone.2 {
            let fx = (x - halftone.0) as f64 / (halftone.2 - halftone.0) as f64;
            let fy = (y - halftone.1) as f64 / (halftone.3 - halftone.1) as f64;
            let tone = 0.25 + 0.50 * fx * (0.5 + 0.5 * fy);
            let dist =
                (((x % 4) as f64 - 1.5).powi(2) + ((y % 4) as f64 - 1.5).powi(2)).sqrt() / 2.2;
            let v = if dist < tone { 20u8 } else { 250u8 };
            let i = (y * W + x) * 3;
            clean[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }

    let legends = [
        ([70u8, 140, 225], 40usize, 520usize),
        ([240u8, 150, 60], 90, 520),
        ([90u8, 190, 110], 140, 520),
    ];
    for &(c, x, y) in &legends {
        draw_rect(&mut clean, W, H, x, y, x + 14, y + 14, c);
    }
    for yy in [560usize, 578, 596] {
        for xx in (180..300).step_by(20) {
            draw_rect(&mut clean, W, H, xx, yy, xx + 14, yy + 1, [205, 30, 30]);
        }
    }
    let white_bleed = (30, 650, 310, 700);
    for i in 0..5 {
        let bx = 40 + i * 52;
        let by = 660 + (i % 2) * 16;
        draw_rect(&mut clean, W, H, bx, by, bx + 36, by + 2, [228, 228, 228]);
    }
    draw_rect(&mut clean, W, H, 0, 750, W, H, [240, 237, 232]);
    let warm_bleed = (30, 790, 300, 840);
    for i in 0..5 {
        let bx = 40 + i * 52;
        let by = 800 + (i % 2) * 14;
        draw_rect(&mut clean, W, H, bx, by, bx + 36, by + 2, [228, 228, 228]);
    }

    let mut degraded = vec![0.0f64; W * H * 3];
    for i in 0..W * H * 3 {
        degraded[i] = f64::from(clean[i]) * fade + 250.0 * (1.0 - fade);
    }
    for y in 0..H {
        for x in 0..W {
            let fx = (x as f64 / (W - 1) as f64 - 0.5) * 2.0;
            let illum = 1.0 + 0.05 * fx;
            let idx = (y * W + x) * 3;
            for c in 0..3 {
                degraded[idx + c] = (degraded[idx + c] * illum).clamp(0.0, 255.0);
            }
        }
    }
    let quantized: Vec<u8> = degraded.iter().map(|&v| v.round() as u8).collect();
    let mut blurred = blur_rgb(&quantized, W, H, sigma);
    let mut seed = 0x51a7_0000_0000_0001u64;
    for v in &mut blurred {
        *v = (*v + deterministic_noise(&mut seed) * 1.5).clamp(0.0, 255.0);
    }
    let rgb: Vec<u8> = blurred
        .into_iter()
        .map(|v| v.round().clamp(0.0, 255.0) as u8)
        .collect();

    Fixture {
        rgb,
        counters,
        gray202,
        gray238,
        color_photo,
        mono_photo,
        yellow,
        halftone,
        legends,
        white_bleed,
        warm_bleed,
    }
}

fn base_opts() -> SplitOptions {
    let mut opts = SplitOptions::default();
    opts.clean.dpi = DPI;
    opts.clean.protect_figures = true;
    opts
}

fn enhance_opts(strength: f64) -> SplitOptions {
    let mut opts = base_opts();
    opts.clean.enhance_text = true;
    opts.clean.enhance_strength = strength;
    opts
}

fn mean_luma_region(rgb: &[u8], w: usize, region: (usize, usize, usize, usize)) -> f64 {
    let (x0, y0, x1, y1) = region;
    let mut sum = 0.0;
    let mut n = 0usize;
    for y in y0..y1.min(H) {
        for x in x0..x1.min(w) {
            sum += pixel_luma(rgb, (y * w + x) * 3);
            n += 1;
        }
    }
    sum / n.max(1) as f64
}

fn mean_rgb_region(rgb: &[u8], w: usize, region: (usize, usize, usize, usize)) -> [f64; 3] {
    let (x0, y0, x1, y1) = region;
    let mut sum = [0.0f64; 3];
    let mut n = 0.0f64;
    for y in y0..y1.min(H) {
        for x in x0..x1.min(w) {
            let i = (y * w + x) * 3;
            for c in 0..3 {
                sum[c] += f64::from(rgb[i + c]);
            }
            n += 1.0;
        }
    }
    [sum[0] / n, sum[1] / n, sum[2] / n]
}

fn counter_interior_mask(f: &Fixture, w: usize, which: usize) -> Vec<bool> {
    let (x0, y0, x1, y1) = f.counters[which];
    let mut mask = vec![false; w * H];
    for y in y0 + 6..y1 - 6 {
        for x in x0 + 6..x1 - 6 {
            let idx = y * w + x;
            let excluded = match which {
                1 => (271..=277).contains(&y) || (121..=127).contains(&x),
                2 => (271..=277).contains(&y),
                _ => false,
            };
            mask[idx] = !excluded;
        }
    }
    mask
}

fn counter_stats(rgb: &[u8], _w: usize, mask: &[bool]) -> (f64, f64) {
    let mut sum: f64 = 0.0;
    let mut n: f64 = 0.0;
    let mut bright: f64 = 0.0;
    for (i, &m) in mask.iter().enumerate() {
        if !m {
            continue;
        }
        let l = pixel_luma(rgb, i * 3);
        sum += l;
        n += 1.0;
        if l > 225.0 {
            bright += 1.0;
        }
    }
    (sum / n.max(1.0), bright / n.max(1.0))
}

fn profile_luma(rgb: &[u8], w: usize, y: usize, x0: usize, x1: usize) -> f64 {
    let mut sum = 0.0;
    for x in x0..x1 {
        sum += pixel_luma(rgb, (y * w + x) * 3);
    }
    sum / (x1 - x0) as f64
}

fn line_metrics(rgb: &[u8], w: usize, y0: usize, lw: usize) -> (f64, f64, f64) {
    let ys: Vec<f64> = (y0.saturating_sub(10)..(y0 + lw + 10).min(H))
        .map(|y| profile_luma(rgb, w, y, 60, 280))
        .collect();
    let center = 10;
    let core = ys[center - 2..=(center + lw + 2).min(ys.len() - 1)]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let grad = ys
        .windows(2)
        .map(|p| (p[1] - p[0]).abs())
        .fold(0.0, f64::max);
    let ci = ys
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .map(|(i, _)| i)
        .unwrap();
    let paper = ys[..6].iter().sum::<f64>() / 6.0;
    let contrast = paper - core;
    let width = if contrast > 1.0 && ci > 4 {
        let mut i90 = None;
        let mut i10 = None;
        for d in 0..=ci {
            let dark = (paper - ys[ci - d]) / contrast;
            if i90.is_none() && dark <= 0.9 {
                i90 = Some(d);
            }
            if i10.is_none() && dark <= 0.1 {
                i10 = Some(d);
                break;
            }
        }
        match (i90, i10) {
            (Some(a), Some(b)) => (b - a) as f64,
            _ => 0.0,
        }
    } else {
        0.0
    };
    (core, grad, width)
}

fn luma_stats(rgb: &[u8], region: (usize, usize, usize, usize)) -> (f64, f64, f64) {
    let (x0, y0, x1, y1) = region;
    let mut vals = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            vals.push(pixel_luma(rgb, (y * W + x) * 3));
        }
    }
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
    let max = vals.iter().copied().fold(0.0, f64::max);
    (mean, var.sqrt(), max)
}

#[test]
fn standalone_strength_zero_is_lossless_passthrough_and_combined_is_noop() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let default = base_opts();
    let (mut doc_default, _) = split_pdf_bytes(pdf.clone(), &default).unwrap();
    let default_page = *doc_default.get_pages().values().next().unwrap();
    let default_hash = image_stream_sha256(page_first_image(&doc_default, default_page));
    let mut default_doc_bytes = Vec::new();
    doc_default.save_to(&mut default_doc_bytes).unwrap();

    let zero = enhance_opts(0.0);
    assert!(!zero.clean.is_layer2_enabled());
    assert!(!zero.clean.page_needs_layer2_without_dewarp(1));
    let (mut doc_zero, _) = split_pdf_bytes(pdf.clone(), &zero).unwrap();
    let zero_page = *doc_zero.get_pages().values().next().unwrap();
    let zero_hash = image_stream_sha256(page_first_image(&doc_zero, zero_page));
    assert_eq!(
        zero_hash, default_hash,
        "standalone --enhance-text --enhance-strength 0.0 must keep image XObject SHA-256"
    );
    let mut zero_doc_bytes = Vec::new();
    doc_zero.save_to(&mut zero_doc_bytes).unwrap();
    assert_eq!(zero_doc_bytes, default_doc_bytes);

    let mut whiten_only = base_opts();
    whiten_only.clean.whiten = true;
    let mut whiten_zero = whiten_only.clone();
    whiten_zero.clean.enhance_text = true;
    whiten_zero.clean.enhance_strength = 0.0;
    let (rgb_a, bytes_a) = split_rgb(pdf.clone(), &whiten_only);
    let (rgb_b, bytes_b) = split_rgb(pdf.clone(), &whiten_zero);
    assert_eq!(rgb_a, rgb_b, "combined strength 0 must be exact no-op");
    assert_eq!(bytes_a, bytes_b);
}

#[test]
fn standalone_enhance_improves_blurred_thin_lines_monotonically_without_white_halo() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let strengths = [0.25, 0.5, 0.75, 1.0];
    let mut cores = Vec::new();
    let mut grads = Vec::new();
    let mut widths = Vec::new();
    let mut max_halo_luma = 0.0f64;
    for &s in &strengths {
        let (out, _bytes) = split_rgb(pdf.clone(), &enhance_opts(s));
        let (core, grad, width) = line_metrics(&out, W, 188, 2);
        cores.push(core);
        grads.push(grad);
        widths.push(width);
        let max_l = out
            .as_chunks::<3>()
            .0
            .iter()
            .map(|px| {
                0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2])
            })
            .fold(0.0, f64::max);
        max_halo_luma = max_halo_luma.max(max_l);
    }
    for pair in cores.windows(2) {
        assert!(
            pair[1] <= pair[0] + 0.75,
            "core must be monotone non-increasing: {cores:?}"
        );
    }
    for pair in grads.windows(2) {
        assert!(
            pair[1] >= pair[0] - 0.75,
            "gradient must be monotone non-decreasing: {grads:?}"
        );
    }
    for pair in widths.windows(2) {
        assert!(
            pair[1] <= pair[0] + 0.01,
            "10-90 width must be non-increasing: {widths:?}"
        );
    }
    let input_max = fx
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|px| 0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]))
        .fold(0.0, f64::max);
    assert!(
        max_halo_luma <= input_max + 2.0,
        "white halo above input paper max: out_max={max_halo_luma} input_max={input_max}"
    );
    let (core0, grad0, _) = line_metrics(&fx.rgb, W, 188, 2);
    let (out_half, _) = split_rgb(pdf.clone(), &enhance_opts(0.5));
    let (core_half, grad_half, _) = line_metrics(&out_half, W, 188, 2);
    assert!(
        core_half <= core0 - 2.0,
        "2px blurred line core must darken at strength 0.5: base={core0} after={core_half}"
    );
    assert!(
        grad_half >= grad0 * 1.05,
        "2px blurred line gradient must improve at strength 0.5: base={grad0} after={grad_half}"
    );
    // Plain white paper strip between the counters and gray patches (y=306..322).
    let (white_before_mean, white_before_std, _) = luma_stats(&fx.rgb, (30, 306, 300, 322));
    let (white_after_mean, white_after_std, _) = luma_stats(&out_half, (30, 306, 300, 322));
    assert!(
        (white_after_mean - white_before_mean).abs() <= 2.0,
        "white paper mean drifted: before={white_before_mean} after={white_after_mean}"
    );
    assert!(
        white_after_std <= white_before_std * 1.05 + 0.25,
        "white paper noise std grew: before={white_before_std} after={white_after_std}"
    );
}

fn assert_protected_regions(fx: &Fixture, out: &[u8], w: usize) {
    for which in 0..3 {
        let mask = counter_interior_mask(fx, w, which);
        let (before, before_bright) = counter_stats(&fx.rgb, W, &mask);
        let (after, after_bright) = counter_stats(out, w, &mask);
        assert!(
            before - after <= 2.0,
            "counter {which} interior darkened too much: before={before} after={after}"
        );
        assert!(
            after_bright >= before_bright * 0.95 - 1e-6,
            "counter {which} white-area retention too low: before={before_bright} after={after_bright}"
        );
    }
    for (name, region) in [
        ("gray202", fx.gray202),
        ("gray238", fx.gray238),
        ("color_photo", fx.color_photo),
        ("mono_photo", fx.mono_photo),
        ("halftone", fx.halftone),
    ] {
        let before = mean_luma_region(&fx.rgb, W, region);
        let after = mean_luma_region(out, w, region);
        assert!(
            (after - before).abs() <= 5.0,
            "{name} luma drifted: before={before} after={after}"
        );
    }
    let y_before = mean_rgb_region(&fx.rgb, W, fx.yellow);
    let y_after = mean_rgb_region(out, w, fx.yellow);
    assert!(
        hue_diff(
            hue_deg(y_before[0], y_before[1], y_before[2]),
            hue_deg(y_after[0], y_after[1], y_after[2])
        ) <= 5.0
    );
    let chroma = |c: [f64; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    assert!(
        chroma(y_after) >= chroma(y_before) * 0.7,
        "yellow chroma lost: {} -> {}",
        chroma(y_before),
        chroma(y_after)
    );
    for &(color, lx, ly) in &fx.legends {
        let region = (lx + 2, ly + 1, lx + 12, ly + 13);
        let before = mean_rgb_region(&fx.rgb, W, region);
        let after = mean_rgb_region(out, w, region);
        let before_hue = hue_deg(
            f64::from(color[0]),
            f64::from(color[1]),
            f64::from(color[2]),
        );
        let after_hue = hue_deg(after[0], after[1], after[2]);
        assert!(
            hue_diff(before_hue, after_hue) <= 5.0,
            "legend hue drifted: {before_hue} -> {after_hue}"
        );
        let before_luma = 0.299 * before[0] + 0.587 * before[1] + 0.114 * before[2];
        let after_luma = 0.299 * after[0] + 0.587 * after[1] + 0.114 * after[2];
        assert!(
            after_luma >= before_luma * 0.70,
            "legend darkening: {before_luma} -> {after_luma}"
        );
        assert!(
            chroma(after) >= chroma(before) * 0.65,
            "legend chroma loss: {} -> {}",
            chroma(before),
            chroma(after)
        );
    }
    for (name, region) in [
        ("white_bleed", fx.white_bleed),
        ("warm_bleed", fx.warm_bleed),
    ] {
        let before = mean_luma_region(&fx.rgb, W, region);
        let after = mean_luma_region(out, w, region);
        assert!(
            (after - before).abs() <= 3.0,
            "{name} bleed-through changed too much: before={before} after={after}"
        );
    }
}

#[test]
fn standalone_enhance_protects_figures_colors_counters_and_bleedthrough() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let (doc, report) = split_pdf_bytes(pdf, &enhance_opts(0.5)).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let (ow, oh, out) = decode_rgb(page_first_image(&doc, page_id));
    let ow = ow as usize;
    assert_eq!(ow, W);
    assert!(oh as usize >= H - 2);
    let report = report.clean.expect("clean report");
    assert!(
        report.summary.pages[0]
            .figure_protected_ratio
            .unwrap_or(0.0)
            > 0.0,
        "standalone --enhance-text must generate and apply figure protection map"
    );
    assert_protected_regions(&fx, &out, ow);
}

#[test]
fn no_protect_figures_behavior_stays_bounded_for_enhance_text() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let mut opts = enhance_opts(1.0);
    opts.clean.protect_figures = false;
    let (doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let (ow, oh, out) = decode_rgb(page_first_image(&doc, page_id));
    assert_eq!(ow as usize, W);
    assert!(oh as usize >= H - 2);
    assert_eq!(
        report.clean.unwrap().summary.pages[0].figure_protected_ratio,
        None,
        "--no-protect-figures must omit protection telemetry"
    );
    assert_protected_regions(&fx, &out, ow as usize);
}

#[test]
fn pbi11_combined_enhance_avoids_double_usm_and_preserves_bleedthrough_and_color() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let mut b0_opts = base_opts();
    b0_opts.clean.whiten = true;
    b0_opts.clean.darken_ink = true;
    let mut combo_opts = b0_opts.clone();
    combo_opts.clean.enhance_text = true;
    combo_opts.clean.enhance_strength = 0.5;

    let (b0, b0_bytes) = split_rgb(pdf.clone(), &b0_opts);
    let (combo, combo_bytes) = split_rgb(pdf, &combo_opts);
    assert_ne!(b0_bytes, combo_bytes);

    let (b0_core, b0_grad, b0_width) = line_metrics(&b0, W, 188, 2);
    let (combo_core, combo_grad, combo_width) = line_metrics(&combo, W, 188, 2);
    // Single-pass integration suppresses PBI-11's 3x3 USM and delegates dark-side
    // density to the existing tone curve (enhancement applies light-side/counter
    // refinement only), so it must not over-darken like an unrestricted double USM.
    assert!(
        combo_core >= b0_core - 2.0,
        "combined path over-darkened: B0 core={b0_core} combo core={combo_core}"
    );
    assert!(
        combo_core <= b0_core + 2.0,
        "combined path lost PBI-11 darkening: B0 core={b0_core} combo core={combo_core}"
    );
    assert!(
        combo_grad <= b0_grad * 1.35 + 2.0,
        "combined path over-sharpened: B0 grad={b0_grad} combo grad={combo_grad}"
    );
    assert!(
        combo_width <= b0_width + 0.01,
        "combined path widened a thin line: B0 width={b0_width} combo width={combo_width}"
    );

    // Single image XObject is still produced (single rasterize/encode).
    let (combo_doc, _) = split_pdf_bytes(
        single_image_page(&fx.rgb, W as u32, H as u32, DPI),
        &combo_opts,
    )
    .unwrap();
    let page_id = *combo_doc.get_pages().values().next().unwrap();
    let page = combo_doc.get_dictionary(page_id).unwrap();
    let resources = match page.get(b"Resources").unwrap() {
        Object::Reference(id) => combo_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected resources {other:?}"),
    };
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    assert_eq!(
        xobjects
            .iter()
            .filter_map(|(_, v)| v.as_reference().ok())
            .count(),
        1,
        "combined Layer 2 must keep a single image XObject"
    );

    let (white_bleed_b0, _) = (mean_luma_region(&b0, W, fx.white_bleed), 0);
    let white_bleed_combo = mean_luma_region(&combo, W, fx.white_bleed);
    assert!(
        (white_bleed_combo - white_bleed_b0).abs() <= 2.0,
        "white-paper bleed-through worsened vs B0: B0={white_bleed_b0} combo={white_bleed_combo}"
    );
    let warm_bleed_b0 = mean_luma_region(&b0, W, fx.warm_bleed);
    let warm_bleed_combo = mean_luma_region(&combo, W, fx.warm_bleed);
    assert!(
        (warm_bleed_combo - warm_bleed_b0).abs() <= 2.0,
        "warm-paper bleed-through worsened vs B0: B0={warm_bleed_b0} combo={warm_bleed_combo}"
    );

    // Paper noise (white strip) non-worsening vs B0; allow tiny JPEG floor when B0 is near 0.
    let (_, b0_std, _) = luma_stats(&b0, (30, 230, 300, 244));
    let (_, combo_std, _) = luma_stats(&combo, (30, 230, 300, 244));
    assert!(
        combo_std <= b0_std.max(0.5) * 1.1 + 0.25,
        "combined paper noise worsened: B0 std={b0_std} combo std={combo_std}"
    );

    // Red text hue preserved and counter interiors preserved.
    for which in 0..3 {
        let mask = counter_interior_mask(&fx, W, which);
        let (b0_mean, _) = counter_stats(&b0, W, &mask);
        let (combo_mean, _) = counter_stats(&combo, W, &mask);
        assert!(
            b0_mean - combo_mean <= 2.0,
            "combined counter {which} interior darkened vs B0: B0={b0_mean} combo={combo_mean}"
        );
    }
    let red_before = mean_rgb_region(&fx.rgb, W, (180, 560, 300, 598));
    let red_after = mean_rgb_region(&combo, W, (180, 560, 300, 598));
    assert!(
        hue_diff(
            hue_deg(red_before[0], red_before[1], red_before[2]),
            hue_deg(red_after[0], red_after[1], red_after[2])
        ) <= 5.0
    );
}

#[test]
fn enhance_text_composes_with_mono_rotate_dewarp_and_layer1() {
    let fx = make_fixture(1.2, 0.86);
    let pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);

    let mut mono = enhance_opts(0.5);
    mono.clean.mode = CleanMode::Mono;
    let (doc, report) = split_pdf_bytes(pdf.clone(), &mono).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    assert_eq!(image_filter(&doc, page_id), b"CCITTFaxDecode");
    assert_eq!(
        report.clean.unwrap().summary.pages[0].effective_clean_mode,
        Some(CleanMode::Mono)
    );

    // Rotation + identity dewarp + Layer 1 margins compose with enhancement.
    let mut composed = enhance_opts(0.5);
    composed.clean.rotate_pages.insert(1, Rotation::Deg90);
    composed.clean.unify_margins = true;
    composed.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let (doc, report) = split_pdf_bytes(pdf.clone(), &composed).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    assert_eq!(image_filter(&doc, page_id), b"DCTDecode");
    let page = report.clean.unwrap().summary.pages[0].clone();
    assert_eq!(
        page.dewarp_status,
        Some(pdfukei::clean::DewarpStatus::Applied)
    );
    assert!(page.figure_protected_ratio.is_some());

    // Per-page skip still wins over --enhance-text (I1 no re-encode).
    let mut skipped = enhance_opts(0.5);
    skipped.clean.page_overrides.entry(1).or_default().no_clean = true;
    assert!(!skipped.clean.page_needs_layer2_without_dewarp(1));
    let (doc, report) = split_pdf_bytes(pdf, &skipped).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    assert_eq!(image_filter(&doc, page_id), b"FlateDecode");
    assert_eq!(
        report.clean.unwrap().summary.pages[0].skipped_reason,
        Some(pdfukei::clean::CleanSkipReason::UserOverride)
    );
}

#[test]
fn darken_ink_combined_with_enhance_text_keeps_dark_gain_on_already_dark_page() {
    // Build a deterministic page combining a bold dark heading (drives the
    // page black point below INK_BLACK_POINT_FLOOR = 32) with blurred 2px
    // lines and text lines so --darken-ink returns applied = false while
    // --enhance-text must still sharpen and darken the blurred strokes.
    let mut clean = fill_rgb(W, H, [250, 250, 250]);
    // Bold dark heading strokes (thin enough not to be flagged as a solid photo
    // by figure protection, while dense enough to drive S2_20 <= 32).
    draw_text_lines(&mut clean, W, H, 30, 20, 570, 168, [0, 0, 0], 24, 16, 14, 5);
    // Unprotected blurred 2px horizontal probe line at y=188 (faint gray stroke).
    draw_rect(&mut clean, W, H, 30, 188, 320, 190, [140, 140, 140]);
    let blurred = blur_rgb(&clean, W, H, 1.2);
    let page_rgb: Vec<u8> = blurred
        .into_iter()
        .map(|v| v.round().clamp(0.0, 255.0) as u8)
        .collect();
    let dark_pdf = single_image_page(&page_rgb, W as u32, H as u32, DPI);

    let standalone_opts = enhance_opts(1.0);
    let mut combined_opts = enhance_opts(1.0);
    combined_opts.clean.darken_ink = true;
    combined_opts.clean.ink_strength = 0.5;

    let (rgb_a, bytes_a) = split_rgb(dark_pdf.clone(), &standalone_opts);
    let (doc_b, report_b) = split_pdf_bytes(dark_pdf, &combined_opts).unwrap();
    let page_dto_b = &report_b.clean.unwrap().summary.pages[0];
    assert_eq!(
        page_dto_b.ink_applied,
        Some(false),
        "expected darken_ink no-op on already-dark page (bp={:?})",
        page_dto_b.ink_black_point
    );
    let page_id_b = *doc_b.get_pages().values().next().unwrap();
    let (bw, bh, rgb_b) = decode_rgb(page_first_image(&doc_b, page_id_b));
    assert_eq!(bw as usize, W);
    assert!(bh as usize >= H - 2);
    let mut bytes_b = Vec::new();
    let mut doc_b = doc_b;
    doc_b.save_to(&mut bytes_b).unwrap();

    assert_eq!(
        rgb_b, rgb_a,
        "darken_ink no-op must leave enhance_text identical to standalone"
    );
    assert_eq!(bytes_b, bytes_a);

    let (core_before, grad_before, _) = line_metrics(&page_rgb, W, 188, 2);
    let (core_after, grad_after, _) = line_metrics(&rgb_b, W, 188, 2);
    assert!(
        core_after <= core_before - 3.0,
        "2px blurred line must darken: before={core_before} after={core_after}"
    );
    assert!(
        grad_after >= grad_before * 1.10,
        "2px blurred line gradient must improve: before={grad_before} after={grad_after}"
    );

    // Zero ink_strength on a faded page also leaves darken_ink unapplied and
    // must match standalone --enhance-text.
    let fx = make_fixture(1.2, 0.86);
    let faded_pdf = single_image_page(&fx.rgb, W as u32, H as u32, DPI);
    let standalone_half = enhance_opts(0.5);
    let mut zero_ink = enhance_opts(0.5);
    zero_ink.clean.darken_ink = true;
    zero_ink.clean.ink_strength = 0.0;

    let (rgb_s, bytes_s) = split_rgb(faded_pdf.clone(), &standalone_half);
    let (doc_z, report_z) = split_pdf_bytes(faded_pdf, &zero_ink).unwrap();
    assert_eq!(
        report_z.clean.unwrap().summary.pages[0].ink_applied,
        Some(false)
    );
    let page_id_z = *doc_z.get_pages().values().next().unwrap();
    let (_, _, rgb_z) = decode_rgb(page_first_image(&doc_z, page_id_z));
    let mut bytes_z = Vec::new();
    let mut doc_z = doc_z;
    doc_z.save_to(&mut bytes_z).unwrap();

    assert_eq!(
        rgb_z, rgb_s,
        "ink_strength = 0.0 must leave enhance_text identical to standalone"
    );
    assert_eq!(bytes_z, bytes_s);
}
