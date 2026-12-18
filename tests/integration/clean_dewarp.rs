//! Integration tests for pure-Rust cylindrical page dewarping (PBI-31).

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfukei::clean::{CleanOptions, DewarpMesh, DewarpStatus, MarginMode, PageCleanOverride};
use pdfukei::error::PdfukeiError;
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::ocr::render::rgba_premul_to_rgb_on_white;
use pdfukei::splitter::{
    SplitOptions, read_page_effective_box, split_pdf_bytes, split_pdf_bytes_with_cancel,
};
use sha2::{Digest, Sha256};

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn image_page_pdf(width_px: u32, height_px: u32, rgb: &[u8], w_pt: f32, h_pt: f32) -> Vec<u8> {
    two_image_pages_pdf(&[(width_px, height_px, rgb, w_pt, h_pt)], Rotation::Deg0)
}

fn two_image_pages_pdf(pages_spec: &[(u32, u32, &[u8], f32, f32)], rotation: Rotation) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    for &(w_px, h_px, rgb, w_pt, h_pt) in pages_spec {
        let compressed = zlib_compress(rgb);
        let mut img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => i64::from(w_px),
                "Height" => i64::from(h_px),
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
                    w_pt.into(),
                    0.into(),
                    0.into(),
                    h_pt.into(),
                    0.into(),
                    0.into(),
                ],
            ),
            Operation::new("Do", vec!["Im0".into()]),
            Operation::new("Q", vec![]),
        ];
        let content_bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let mut page_dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w_pt.into(), h_pt.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {
                "XObject" => dictionary! {
                    "Im0" => img_id,
                },
            },
        };
        if rotation != Rotation::Deg0 {
            page_dict.set("Rotate", rotation.degrees());
        }
        let page_id = doc.add_object(page_dict);
        kids.push(Object::Reference(page_id));
    }

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => kids,
        "Count" => pages_spec.len() as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn render_pdf_page_rgb(pdf_bytes: &[u8], page_idx: usize, scale: f32) -> (u32, u32, Vec<u8>) {
    let pdf = Pdf::new(Arc::new(pdf_bytes.to_vec())).unwrap();
    let pages = pdf.pages();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap = render(
        pages.get(page_idx).unwrap(),
        &cache,
        &interpreter,
        &render_settings,
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..Default::default()
        },
    );
    let w = u32::from(pixmap.width());
    let h = u32::from(pixmap.height());
    let rgb = rgba_premul_to_rgb_on_white(pixmap.data_as_u8_slice(), w, h).into_raw();
    (w, h, rgb)
}

fn first_image_xobject_id(doc: &Document, page_id: ObjectId) -> ObjectId {
    let page = doc.get_dictionary(page_id).unwrap();
    let res = match page.get(b"Resources").unwrap() {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjs = match res.get(b"XObject").unwrap() {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected XObject: {other:?}"),
    };
    xobjs.iter().next().unwrap().1.as_reference().unwrap()
}

fn first_image_xobject_sha256(doc: &Document, page_id: ObjectId) -> Vec<u8> {
    let img_id = first_image_xobject_id(doc, page_id);
    let stream = doc.get_object(img_id).unwrap().as_stream().unwrap();
    Sha256::digest(&stream.content).to_vec()
}

/// Independent 3D pinhole projection of a cylindrical book page bent away into
/// the left gutter (`u -> 0`) with slight downward camera elevation.
/// Returns `(rgb_bytes, boundary_mesh, projected_tick_centers)` in normalized `[0, 1]^2` top-left display space.
fn synthesize_3d_curved_ruled_page(w: u32, h: u32) -> (Vec<u8>, DewarpMesh, Vec<(f64, f64)>) {
    let samples = 400usize;
    let mut xs = Vec::with_capacity(samples + 1);
    let mut zs = Vec::with_capacity(samples + 1);
    let mut cx = -0.52f64;
    let mut cz = 0.24f64;
    let arc_ds = 1.04 / (samples as f64);
    for i in 0..=samples {
        let u = (i as f64) / (samples as f64);
        // Steep curl toward spine near u = 0, flat toward outer edge u = 1.
        let slope_deg = 62.0 * (-u / 0.26).exp();
        let rad = slope_deg.to_radians();
        xs.push(cx);
        zs.push(cz);
        cx += rad.cos() * arc_ds;
        cz -= rad.sin() * arc_ds;
    }

    // Project (X(u), Y(v), Z(u)) through a 3D camera located at Z_cam = -2.2 looking toward +Z,
    // tilted upward above the center plane so curved Z creates vertical arch + narrower gutter.
    let project = |u: f64, v: f64| -> (f64, f64) {
        let idx_f = (u.clamp(0.0, 1.0) * (samples as f64)).min((samples - 1) as f64);
        let i0 = idx_f.floor() as usize;
        let t = idx_f - (i0 as f64);
        let x3 = xs[i0] + t * (xs[i0 + 1] - xs[i0]);
        let z3 = zs[i0] + t * (zs[i0 + 1] - zs[i0]);
        let y3 = (v - 0.5) * 0.94;
        let z_cam = 2.2 + z3 + 0.12 * y3;
        let px = 0.50 + (0.95 * x3) / z_cam * (2.2);
        let py = 0.50 + (0.85 * y3 + 0.22 * z3) / z_cam * (2.2);
        (px, py)
    };

    // Fit ground-truth 5-point top and bottom boundaries along v = 0 and v = 1.
    let knot_us = [0.0, 0.2, 0.45, 0.72, 1.0];
    let top_pts: Vec<[f64; 2]> = knot_us
        .iter()
        .map(|&u| {
            let (x, y) = project(u, 0.0);
            [x, y]
        })
        .collect();
    let bottom_pts: Vec<[f64; 2]> = knot_us
        .iter()
        .map(|&u| {
            let (x, y) = project(u, 1.0);
            [x, y]
        })
        .collect();

    // Rasterize crisp horizontal ruled lines + vertical ticks using local forward bilinear lookup.
    // Build a dense coarse grid of forward (u,v) -> (px, py) and invert per pixel for ground truth.
    let mut rgb = vec![248u8; (w * h * 3) as usize];
    let grid_n = 120usize;
    let mut gx = vec![0.0f64; (grid_n + 1) * (grid_n + 1)];
    let mut gy = vec![0.0f64; (grid_n + 1) * (grid_n + 1)];
    for j in 0..=grid_n {
        let v = (j as f64) / (grid_n as f64);
        for i in 0..=grid_n {
            let u = (i as f64) / (grid_n as f64);
            let (px, py) = project(u, v);
            gx[j * (grid_n + 1) + i] = px * f64::from(w);
            gy[j * (grid_n + 1) + i] = py * f64::from(h);
        }
    }

    // Splatter anti-aliased horizontal rules and vertical measurement ticks in normalized sheet space.
    let paint_sheet_dot = |buf: &mut [u8], u: f64, v: f64, darkness: u8| {
        let (px, py) = project(u, v);
        let cx = px * f64::from(w);
        let cy = py * f64::from(h);
        let x0 = (cx.floor() as isize - 1).clamp(0, w as isize - 1) as usize;
        let x1 = (cx.ceil() as isize + 1).clamp(0, w as isize - 1) as usize;
        let y0 = (cy.floor() as isize - 1).clamp(0, h as isize - 1) as usize;
        let y1 = (cy.ceil() as isize + 1).clamp(0, h as isize - 1) as usize;
        for yy in y0..=y1 {
            for xx in x0..=x1 {
                let d2 = (xx as f64 - cx).powi(2) + (yy as f64 - cy).powi(2);
                if d2 <= 2.2 {
                    let idx = (yy * w as usize + xx) * 3;
                    buf[idx] = buf[idx].min(darkness);
                    buf[idx + 1] = buf[idx + 1].min(darkness);
                    buf[idx + 2] = buf[idx + 2].min(darkness);
                }
            }
        }
    };

    // Draw top & bottom sheet frame lines + 5 interior horizontal rules.
    for &rule_v in &[0.02, 0.18, 0.34, 0.50, 0.66, 0.82, 0.98] {
        for step in 0..=800 {
            let u = 0.04 + 0.92 * (step as f64 / 800.0);
            paint_sheet_dot(&mut rgb, u, rule_v, 18);
        }
    }
    // Draw vertical tick columns near gutter (u=0.14, 0.24) and outer half (u=0.72, 0.82)
    // in upper clean band v in [0.22, 0.30] so we can measure horizontal spacing directly.
    let mut tick_centers = Vec::new();
    for &col_u in &[0.14, 0.24, 0.72, 0.82] {
        tick_centers.push(project(col_u, 0.26));
        for step in 0..=120 {
            let v = 0.22 + 0.08 * (step as f64 / 120.0);
            paint_sheet_dot(&mut rgb, col_u, v, 18);
        }
    }

    (
        rgb,
        DewarpMesh {
            top_pts,
            bottom_pts,
            depth_perception: 3.0,
        },
        tick_centers,
    )
}

/// Measure horizontal rule RMS (in pixels from linear fit) over middle x-columns `[0.18..0.82]`
/// within a normalized vertical band around `band_v`.
fn measure_rule_rms_px(rgb: &[u8], w: u32, h: u32, v_min: f64, v_max: f64) -> f64 {
    let w_us = w as usize;
    let h_us = h as usize;
    let x_start = (f64::from(w) * 0.18) as usize;
    let x_end = (f64::from(w) * 0.82) as usize;
    let y_start = (f64::from(h) * v_min).max(0.0) as usize;
    let y_end = (f64::from(h) * v_max).min(h_us as f64) as usize;

    let mut ys = Vec::new();
    for x in (x_start..x_end).step_by(3) {
        let mut sum_w = 0.0f64;
        let mut sum_wy = 0.0f64;
        for y in y_start..y_end {
            let i = (y * w_us + x) * 3;
            let luma = 0.299 * f64::from(rgb[i])
                + 0.587 * f64::from(rgb[i + 1])
                + 0.114 * f64::from(rgb[i + 2]);
            let weight = (200.0 - luma).max(0.0);
            if weight > 0.0 {
                sum_w += weight;
                sum_wy += weight * (y as f64);
            }
        }
        if sum_w > 10.0 {
            ys.push(sum_wy / sum_w);
        }
    }
    assert!(
        ys.len() > 20,
        "failed to detect rule samples ({})",
        ys.len()
    );
    let mean = ys.iter().sum::<f64>() / (ys.len() as f64);
    let var = ys.iter().map(|y| (y - mean).powi(2)).sum::<f64>() / (ys.len() as f64);
    var.sqrt()
}

/// Measure x-centroids of dark vertical ticks within normalized `[x_lo, x_hi] x [y_lo, y_hi]`.
fn measure_tick_centroid_x(
    rgb: &[u8],
    w: u32,
    h: u32,
    x_lo_frac: f64,
    x_hi_frac: f64,
    y_lo_frac: f64,
    y_hi_frac: f64,
) -> f64 {
    let w_us = w as usize;
    let x0 = (f64::from(w) * x_lo_frac).clamp(0.0, f64::from(w)) as usize;
    let x1 = (f64::from(w) * x_hi_frac).clamp(0.0, f64::from(w)) as usize;
    let y0 = (f64::from(h) * y_lo_frac).clamp(0.0, f64::from(h)) as usize;
    let y1 = (f64::from(h) * y_hi_frac).clamp(0.0, f64::from(h)) as usize;

    let mut sum_w = 0.0f64;
    let mut sum_wx = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w_us + x) * 3;
            let luma = 0.299 * f64::from(rgb[i])
                + 0.587 * f64::from(rgb[i + 1])
                + 0.114 * f64::from(rgb[i + 2]);
            let weight = (180.0 - luma).max(0.0);
            if weight > 0.0 {
                sum_w += weight;
                sum_wx += weight * (x as f64);
            }
        }
    }
    assert!(
        sum_w > 10.0,
        "tick centroid not found in [{x_lo_frac:.3}..{x_hi_frac:.3}]x[{y_lo_frac:.3}..{y_hi_frac:.3}]"
    );
    sum_wx / sum_w
}

#[test]
fn manual_dewarp_mesh_flattens_3d_curved_rules_and_decompresses_gutter_spacing() {
    let (w, h) = (750u32, 1050u32);
    let (rgb, mesh, tick_centers) = synthesize_3d_curved_ruled_page(w, h);
    let raw_rms = measure_rule_rms_px(&rgb, w, h, 0.30, 0.44);
    assert!(
        raw_rms > 6.0,
        "synthetic warped input must have visible curvature (got rms={raw_rms:.2}px)"
    );

    let g1 = measure_tick_centroid_x(
        &rgb,
        w,
        h,
        tick_centers[0].0 - 0.035,
        tick_centers[0].0 + 0.035,
        tick_centers[0].1 - 0.025,
        tick_centers[0].1 + 0.025,
    );
    let g2 = measure_tick_centroid_x(
        &rgb,
        w,
        h,
        tick_centers[1].0 - 0.035,
        tick_centers[1].0 + 0.035,
        tick_centers[1].1 - 0.025,
        tick_centers[1].1 + 0.025,
    );
    let o1 = measure_tick_centroid_x(
        &rgb,
        w,
        h,
        tick_centers[2].0 - 0.035,
        tick_centers[2].0 + 0.035,
        tick_centers[2].1 - 0.025,
        tick_centers[2].1 + 0.025,
    );
    let o2 = measure_tick_centroid_x(
        &rgb,
        w,
        h,
        tick_centers[3].0 - 0.035,
        tick_centers[3].0 + 0.035,
        tick_centers[3].1 - 0.025,
        tick_centers[3].1 + 0.025,
    );
    let raw_ratio = (o2 - o1) / (g2 - g1);
    assert!(
        raw_ratio > 1.25,
        "synthetic input should compress gutter spacing (outer/gutter={raw_ratio:.3})"
    );

    let pdf_bytes = image_page_pdf(w, h, &rgb, 375.0, 525.0);
    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(mesh),
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            dpi: 200.0,
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };

    let (doc, report) = split_pdf_bytes_with_cancel(pdf_bytes, &opts, None).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(
        clean.summary.pages[0].dewarp_status,
        Some(DewarpStatus::Applied)
    );
    assert_eq!(clean.summary.pages[0].skipped_reason, None);

    let mut out_bytes = Vec::new();
    let mut doc_clone = doc;
    doc_clone.save_to(&mut out_bytes).unwrap();
    let (out_w, out_h, out_rgb) = render_pdf_page_rgb(&out_bytes, 0, 2.0);
    let rms_18 = measure_rule_rms_px(&out_rgb, out_w, out_h, 0.14, 0.21);
    let rms_34 = measure_rule_rms_px(&out_rgb, out_w, out_h, 0.31, 0.38);
    let rms_50 = measure_rule_rms_px(&out_rgb, out_w, out_h, 0.46, 0.54);
    let rms_66 = measure_rule_rms_px(&out_rgb, out_w, out_h, 0.62, 0.70);
    let rms_82 = measure_rule_rms_px(&out_rgb, out_w, out_h, 0.78, 0.86);
    for (label, rms) in [
        ("0.18", rms_18),
        ("0.34", rms_34),
        ("0.50", rms_50),
        ("0.66", rms_66),
        ("0.82", rms_82),
    ] {
        assert!(
            rms < 3.0,
            "expected flattened rule {label} RMS < 3.0 px, got {rms:.2} px (raw={raw_rms:.2})"
        );
    }

    let mut tick_xs = Vec::new();
    let mut in_peak = false;
    let mut acc_w = 0.0f64;
    let mut acc_wx = 0.0f64;
    let y0 = (f64::from(out_h) * 0.23) as usize;
    let y1 = (f64::from(out_h) * 0.29) as usize;
    for x in 0..(out_w as usize) {
        let mut col_w = 0.0f64;
        for y in y0..y1 {
            let i = (y * (out_w as usize) + x) * 3;
            let luma = 0.299 * f64::from(out_rgb[i])
                + 0.587 * f64::from(out_rgb[i + 1])
                + 0.114 * f64::from(out_rgb[i + 2]);
            col_w += (180.0 - luma).max(0.0);
        }
        if col_w > 120.0 {
            in_peak = true;
            acc_w += col_w;
            acc_wx += col_w * (x as f64);
        } else if in_peak {
            tick_xs.push(acc_wx / acc_w);
            in_peak = false;
            acc_w = 0.0;
            acc_wx = 0.0;
        }
    }
    if in_peak {
        tick_xs.push(acc_wx / acc_w);
    }
    assert_eq!(
        tick_xs.len(),
        4,
        "expected 4 vertical ticks in dewarped output, got {tick_xs:?}"
    );
    let out_ratio = (tick_xs[3] - tick_xs[2]) / (tick_xs[1] - tick_xs[0]);
    assert!(
        out_ratio < 1.15 && out_ratio > 0.85,
        "expected dewarped gutter spacing ratio within [0.85, 1.15], got {out_ratio:.3} (raw was {raw_ratio:.3})"
    );
}

#[test]
fn dewarp_applies_only_to_target_page_and_preserves_other_page_sha256_losslessly() {
    let p1 = vec![235u8; 200 * 280 * 3];
    let mut p2 = vec![250u8; 200 * 280 * 3];
    for y in 40..240 {
        for x in 30..170 {
            let i = (y * 200 + x) * 3;
            p2[i] = 40;
            p2[i + 1] = 80;
            p2[i + 2] = 160;
        }
    }
    let pdf_bytes = two_image_pages_pdf(
        &[(200, 280, &p1, 200.0, 280.0), (200, 280, &p2, 200.0, 280.0)],
        Rotation::Deg0,
    );

    let plain_opts = SplitOptions {
        no_split: true,
        ..Default::default()
    };
    let (plain_doc, _) = split_pdf_bytes(pdf_bytes.clone(), &plain_opts).unwrap();
    let plain_pages: Vec<ObjectId> = plain_doc.get_pages().into_values().collect();
    let expected_p2_sha = first_image_xobject_sha256(&plain_doc, plain_pages[1]);

    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let dewarp_opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };
    let orig_doc = Document::load_mem(&pdf_bytes).unwrap();
    let orig_p1_id = *orig_doc.get_pages().values().next().unwrap();
    let orig_p1_img_id = first_image_xobject_id(&orig_doc, orig_p1_id);

    let (dewarp_doc, report) = split_pdf_bytes_with_cancel(pdf_bytes, &dewarp_opts, None).unwrap();
    let pages = &report.clean.expect("clean report").summary.pages;
    assert_eq!(pages[0].dewarp_status, Some(DewarpStatus::Applied));
    assert_eq!(pages[1].dewarp_status, None);

    let dewarp_pages: Vec<ObjectId> = dewarp_doc.get_pages().into_values().collect();
    assert!(
        !dewarp_doc.objects.contains_key(&orig_p1_img_id),
        "replaced page 1 original image object {orig_p1_img_id:?} should be removed from xref"
    );
    let actual_box = read_page_effective_box(&dewarp_doc, dewarp_pages[0]).unwrap();
    assert!(
        (report.output_layout[0].crop_box.width() - actual_box.width()).abs() < 1e-4
            && (report.output_layout[0].crop_box.height() - actual_box.height()).abs() < 1e-4,
        "OutputPageLayout crop_box must match replaced PDF page box for OCR alignment"
    );
    let actual_p2_sha = first_image_xobject_sha256(&dewarp_doc, dewarp_pages[1]);
    assert_eq!(
        actual_p2_sha, expected_p2_sha,
        "untouched page 2 must keep byte-identical image XObject SHA-256"
    );
}

#[test]
fn dewarp_skips_pages_with_annotations_or_non_default_user_unit() {
    let img = vec![240u8; 160 * 220 * 3];
    let base_bytes = image_page_pdf(160, 220, &img, 200.0, 280.0);

    // Case 1: /Annots present
    let mut annot_doc = Document::load_mem(&base_bytes).unwrap();
    let p1_id = *annot_doc.get_pages().values().next().unwrap();
    let orig_sha_annots = first_image_xobject_sha256(&annot_doc, p1_id);
    let annot_id = annot_doc.add_object(dictionary! { "Subtype" => "Text" });
    annot_doc
        .get_dictionary_mut(p1_id)
        .unwrap()
        .set("Annots", vec![Object::Reference(annot_id)]);
    let mut annot_bytes = Vec::new();
    annot_doc.save_to(&mut annot_bytes).unwrap();

    // Case 2: non-default /UserUnit 2.0 present
    let mut uu_doc = Document::load_mem(&base_bytes).unwrap();
    let uu_p1 = *uu_doc.get_pages().values().next().unwrap();
    let orig_sha_uu = first_image_xobject_sha256(&uu_doc, uu_p1);
    uu_doc
        .get_dictionary_mut(uu_p1)
        .unwrap()
        .set("UserUnit", Object::Real(2.0));
    let mut uu_bytes = Vec::new();
    uu_doc.save_to(&mut uu_bytes).unwrap();

    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };

    for (label, bytes, expected_sha) in [
        ("annots", annot_bytes, orig_sha_annots),
        ("user_unit", uu_bytes, orig_sha_uu),
    ] {
        let (out_doc, report) = split_pdf_bytes_with_cancel(bytes, &opts, None).unwrap();
        let clean = report.clean.expect("clean report");
        assert!(
            !clean.warnings.is_empty(),
            "expected warning for {label} skip"
        );
        assert_eq!(
            clean.summary.pages[0].dewarp_status,
            Some(DewarpStatus::Skipped),
            "expected Skipped status for {label}"
        );
        let out_p1 = *out_doc.get_pages().values().next().unwrap();
        assert_eq!(
            first_image_xobject_sha256(&out_doc, out_p1),
            expected_sha,
            "original image stream must remain untouched when skipping {label}"
        );
    }
}

#[test]
fn dewarp_composes_with_rotate90_clean_whiten_and_redact_hidden() {
    // 200x300 upright pages rotated 90 deg -> unsplit display is 300x200 landscape spread;
    // split creates left half (green marker only on left) and right half (red marker only on right).
    let (w, h) = (400u32, 280u32);
    let mut rgb = vec![240u8; (w * h * 3) as usize];
    for y in 40..240 {
        for x in 40..170 {
            let i = ((y * w + x) * 3) as usize;
            rgb[i] = 20;
            rgb[i + 1] = 170;
            rgb[i + 2] = 40;
        }
        for x in 230..360 {
            let i = ((y * w + x) * 3) as usize;
            rgb[i] = 190;
            rgb[i + 1] = 30;
            rgb[i + 2] = 30;
        }
    }
    // Embed with /Rotate 90 on landscape raw MediaBox (280x400 -> upright 400x280 spread).
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let compressed = zlib_compress(&rgb);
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
        compressed,
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);
    // Rotate content +90 inside MediaBox [0,0,280,400] with /Rotate 90 so upright display shows left/right spread.
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                0.into(),
                (-400).into(),
                280.into(),
                0.into(),
                0.into(),
                400.into(),
            ],
        ),
        Operation::new("Do", vec!["Im0".into()]),
        Operation::new("Q", vec![]),
    ];
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 280.into(), 400.into()],
        "Rotate" => 90,
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let cat_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat_id);
    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).unwrap();

    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        redact_hidden: true,
        clean: CleanOptions {
            deskew: true,
            crop_border: true,
            unify_margins: true,
            margin_mode: MarginMode::KeepSize,
            whiten: true,
            dpi: 150.0,
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };

    let (mut out_doc, report) = split_pdf_bytes_with_cancel(pdf_bytes, &opts, None).unwrap();
    assert_eq!(report.output_pages, 2);
    let clean = report.clean.expect("clean report");
    assert_eq!(
        clean.summary.pages[0].dewarp_status,
        Some(DewarpStatus::Applied)
    );
    assert_eq!(clean.summary.pages[1].dewarp_status, None);
    assert!(clean.summary.pages[0].content_box.is_some());
    assert_eq!(report.output_layout[0].rotation, Rotation::Deg0);

    let mut out_bytes = Vec::new();
    out_doc.save_to(&mut out_bytes).unwrap();
    let (_, _, p1_rgb) = render_pdf_page_rgb(&out_bytes, 0, 1.0);
    // Page 1 is left half -> must have green-dominant content, NOT red right-half pixels.
    let mut red_px = 0usize;
    let mut green_px = 0usize;
    for px in p1_rgb.as_chunks::<3>().0 {
        if i16::from(px[0]) - i16::from(px[1]) > 80 {
            red_px += 1;
        }
        if i16::from(px[1]) - i16::from(px[0]) > 80 {
            green_px += 1;
        }
    }
    assert!(green_px > 100, "expected left half green content");
    assert_eq!(red_px, 0, "hidden right-half red must not leak into page 1");
    let _ = PdfRect::new(0.0, 0.0, 1.0, 1.0);
}

#[test]
fn clean_options_rejects_invalid_dewarp_depth_and_mesh() {
    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        1,
        PageCleanOverride {
            dewarp_mesh: Some(DewarpMesh {
                top_pts: vec![[0.0, 0.5], [1.0, 0.5]],
                bottom_pts: vec![[0.0, 0.4], [1.0, 0.4]],
                depth_perception: 2.0,
            }),
            ..Default::default()
        },
    );
    let bad_mesh = CleanOptions {
        page_overrides,
        ..Default::default()
    };
    assert!(matches!(
        bad_mesh.validate(),
        Err(PdfukeiError::InvalidDewarpMeshSpec(_))
    ));

    let bad_depth = CleanOptions {
        dewarp_depth: 9.0,
        ..Default::default()
    };
    assert!(matches!(
        bad_depth.validate(),
        Err(PdfukeiError::InvalidDewarpDepth(_))
    ));
}
