//! Integration tests for `doc-restoration` 2x super-resolution wired into Layer 2.
//!
//! Uses a deterministic mock `SuperResBackend` so CI stays fast and completely offline.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::PdfukeiError;
use pdfukei::clean::super_res::SuperResBackend;
use pdfukei::clean::{CleanMode, CleanOptions, PageCleanModeOverride, PageCleanOverride};
use pdfukei::splitter::{
    SplitOptions, read_page_effective_box, split_pdf_bytes,
    split_pdf_bytes_with_cancel_and_super_res,
};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct MockSuperRes {
    calls: Mutex<Vec<(usize, usize, bool)>>,
}

impl MockSuperRes {
    fn calls(&self) -> Vec<(usize, usize, bool)> {
        self.calls.lock().unwrap().clone()
    }
}

impl SuperResBackend for MockSuperRes {
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        protect_figures: bool,
    ) -> pdfukei::Result<(Vec<u8>, usize, usize)> {
        self.calls
            .lock()
            .unwrap()
            .push((width, height, protect_figures));
        let out_w = width * 2;
        let out_h = height * 2;
        let mut out = vec![0u8; out_w * out_h * 3];
        for y in 0..height {
            for x in 0..width {
                let src = (y * width + x) * 3;
                let px = &rgb[src..src + 3];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                        out[dst..dst + 3].copy_from_slice(px);
                    }
                }
            }
        }
        Ok((out, out_w, out_h))
    }
}

fn build_scan_pdf(page_count: usize, w_pt: f64, h_pt: f64, img_w: u32, img_h: u32) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::with_capacity(page_count);
    for page_idx in 0..page_count {
        let mut pixels = vec![228u8; (img_w * img_h) as usize];
        for row in 0..8u32 {
            let y0 = (img_h / 10) + row * (img_h / 12);
            for y in y0..(y0 + 3).min(img_h) {
                for x in (img_w / 10)..(img_w * 9 / 10) {
                    pixels[(y * img_w + x) as usize] = 40 + (page_idx as u8 * 10);
                }
            }
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&pixels).unwrap();
        let compressed = enc.finish().unwrap();
        let mut img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => img_w as i64,
                "Height" => img_h as i64,
                "ColorSpace" => "DeviceGray",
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
                    Object::Real(w_pt),
                    0.into(),
                    0.into(),
                    Object::Real(h_pt),
                    0.into(),
                    0.into(),
                ],
            ),
            Operation::new("Do", vec!["Im0".into()]),
            Operation::new("Q", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(w_pt), Object::Real(h_pt)],
            "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => page_count as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn first_image_stream(doc: &Document, page_index: usize) -> &Stream {
    let page_id = *doc.get_pages().values().nth(page_index).unwrap();
    let page_dict = doc.get_dictionary(page_id).unwrap();
    let res_obj = page_dict.get(b"Resources").unwrap();
    let res_dict = match res_obj {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjs = res_dict.get(b"XObject").unwrap().as_dict().unwrap();
    let (_, first_ref) = xobjs.iter().next().unwrap();
    doc.get_object(first_ref.as_reference().unwrap())
        .unwrap()
        .as_stream()
        .unwrap()
}

fn image_dims(stream: &Stream) -> (i64, i64) {
    let w = stream.dict.get(b"Width").unwrap().as_i64().unwrap();
    let h = stream.dict.get(b"Height").unwrap().as_i64().unwrap();
    (w, h)
}

#[test]
fn super_res_embeds_2x_pixels_and_preserves_physical_media_box() {
    let input = build_scan_pdf(1, 288.0, 432.0, 600, 900);
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 144.0, // input target 72 DPI => 288x432 px => 2x output 576x864 px
            ..Default::default()
        },
        ..Default::default()
    };
    let mock = MockSuperRes::default();
    let (out_doc, report) =
        split_pdf_bytes_with_cancel_and_super_res(input, &opts, None, Some(&mock), None).unwrap();
    assert_eq!(report.output_pages, 1);

    let calls = mock.calls();
    assert_eq!(calls.len(), 1);
    let (in_w, in_h, protect) = calls[0];
    assert!(protect);

    let out_page_id = *out_doc.get_pages().values().next().unwrap();
    let out_box = read_page_effective_box(&out_doc, out_page_id).unwrap();
    assert!((out_box.width() - 288.0).abs() < 1e-6);
    assert!((out_box.height() - 432.0).abs() < 1e-6);

    let (out_w, out_h) = image_dims(first_image_stream(&out_doc, 0));
    assert_eq!(out_w as usize, in_w * 2);
    assert_eq!(out_h as usize, in_h * 2);
}

#[test]
fn super_res_respects_2100px_input_cap_so_output_stays_within_4200px() {
    let input = build_scan_pdf(1, 1000.0, 2000.0, 4000, 8000);
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 600.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mock = MockSuperRes::default();
    let (out_doc, _) =
        split_pdf_bytes_with_cancel_and_super_res(input, &opts, None, Some(&mock), None).unwrap();
    let (in_w, in_h, _) = mock.calls()[0];
    assert!(
        in_w.max(in_h) <= 2100,
        "input long side too large: {in_w}x{in_h}"
    );
    let (out_w, out_h) = image_dims(first_image_stream(&out_doc, 0));
    assert!(
        out_w.max(out_h) <= 4200,
        "output long side exceeds 4200: {out_w}x{out_h}"
    );
}

#[test]
fn super_res_skips_legacy_whiten_to_prevent_double_whitening() {
    let input = build_scan_pdf(1, 216.0, 288.0, 450, 600);

    let run = |whiten: bool, darken_ink: bool| -> Vec<u8> {
        let opts = SplitOptions {
            no_split: true,
            clean: CleanOptions {
                super_res: true,
                whiten,
                whiten_strength: 0.9,
                darken_ink,
                dpi: 144.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mock = MockSuperRes::default();
        let (doc, _) = split_pdf_bytes_with_cancel_and_super_res(
            input.clone(),
            &opts,
            None,
            Some(&mock),
            None,
        )
        .unwrap();
        first_image_stream(&doc, 0).content.clone()
    };

    assert_eq!(run(false, false), run(true, false));
    assert_eq!(run(false, true), run(true, true));
}

#[test]
fn super_res_forwards_protect_figures_flag() {
    let input = build_scan_pdf(1, 144.0, 144.0, 288, 288);
    for protect in [true, false] {
        let opts = SplitOptions {
            no_split: true,
            clean: CleanOptions {
                super_res: true,
                protect_figures: protect,
                dpi: 144.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mock = MockSuperRes::default();
        split_pdf_bytes_with_cancel_and_super_res(input.clone(), &opts, None, Some(&mock), None)
            .unwrap();
        assert_eq!(mock.calls()[0].2, protect);
    }
}

#[test]
fn super_res_respects_no_clean_pages_and_clean_mode_pages_off() {
    let input = build_scan_pdf(3, 144.0, 216.0, 288, 432);
    let orig_doc = Document::load_mem(&input).unwrap();
    let p2_sha = Sha256::digest(&first_image_stream(&orig_doc, 1).content).to_vec();
    let p3_sha = Sha256::digest(&first_image_stream(&orig_doc, 2).content).to_vec();

    let mut page_overrides = BTreeMap::new();
    page_overrides.insert(
        2,
        PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );
    page_overrides.insert(
        3,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Off),
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 144.0,
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };
    let mock = MockSuperRes::default();
    let progress = std::cell::RefCell::new(Vec::new());
    let cb = |done: usize, total: usize| progress.borrow_mut().push((done, total));
    let (out_doc, _) =
        split_pdf_bytes_with_cancel_and_super_res(input, &opts, None, Some(&mock), Some(&cb))
            .unwrap();

    assert_eq!(mock.calls().len(), 1);
    assert_eq!(*progress.borrow(), vec![(1, 1)]);
    assert_eq!(
        Sha256::digest(&first_image_stream(&out_doc, 1).content).to_vec(),
        p2_sha
    );
    assert_eq!(
        Sha256::digest(&first_image_stream(&out_doc, 2).content).to_vec(),
        p3_sha
    );
}

#[test]
fn super_res_composes_with_gray_mono_enhance_despeckle_and_cancel() {
    let input = build_scan_pdf(1, 144.0, 216.0, 288, 432);
    for mode in [CleanMode::Auto, CleanMode::Gray, CleanMode::Mono] {
        let opts = SplitOptions {
            no_split: true,
            clean: CleanOptions {
                super_res: true,
                mode,
                enhance_text: true,
                enhance_strength: 0.4,
                despeckle: true,
                dpi: 144.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mock = MockSuperRes::default();
        let (out_doc, _) = split_pdf_bytes_with_cancel_and_super_res(
            input.clone(),
            &opts,
            None,
            Some(&mock),
            None,
        )
        .unwrap();
        let (in_w, in_h, _) = mock.calls()[0];
        let (out_w, out_h) = image_dims(first_image_stream(&out_doc, 0));
        assert_eq!(out_w as usize, in_w * 2);
        assert_eq!(out_h as usize, in_h * 2);
    }

    let cancel = AtomicBool::new(true);
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 144.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mock = MockSuperRes::default();
    let err =
        split_pdf_bytes_with_cancel_and_super_res(input, &opts, Some(&cancel), Some(&mock), None)
            .unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanCancelled));
    assert!(mock.calls().is_empty());
}

#[test]
fn super_res_disabled_keeps_existing_outputs_byte_identical() {
    let input = build_scan_pdf(1, 144.0, 216.0, 288, 432);
    for clean in [
        CleanOptions::default(),
        CleanOptions {
            whiten: true,
            dpi: 144.0,
            ..Default::default()
        },
        CleanOptions {
            enhance_text: true,
            enhance_strength: 0.5,
            dpi: 144.0,
            ..Default::default()
        },
    ] {
        let opts = SplitOptions {
            no_split: true,
            clean,
            ..Default::default()
        };
        let (mut doc_a, _) = split_pdf_bytes(input.clone(), &opts).unwrap();
        let (mut doc_b, _) =
            split_pdf_bytes_with_cancel_and_super_res(input.clone(), &opts, None, None, None)
                .unwrap();
        let mut a = Vec::new();
        let mut b = Vec::new();
        doc_a.save_to(&mut a).unwrap();
        doc_b.save_to(&mut b).unwrap();
        assert_eq!(a, b);
    }
}

#[test]
fn super_res_parallel_six_page_mixed_pdf_matches_serial_and_reports_monotonic_progress() {
    let input = build_scan_pdf(6, 144.0, 216.0, 288, 432);
    let mut page_overrides = BTreeMap::new();
    // Page 2 is pass-through (off); page 5 is no_clean (skipped).
    page_overrides.insert(
        2,
        PageCleanOverride {
            mode: Some(PageCleanModeOverride::Off),
            ..Default::default()
        },
    );
    page_overrides.insert(
        5,
        PageCleanOverride {
            no_clean: true,
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 144.0,
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };

    let mock_par = MockSuperRes::default();
    let progress = Mutex::new(Vec::new());
    let cb = |done: usize, total: usize| progress.lock().unwrap().push((done, total));
    let (mut par_doc, par_report) = split_pdf_bytes_with_cancel_and_super_res(
        input.clone(),
        &opts,
        None,
        Some(&mock_par),
        Some(&cb),
    )
    .unwrap();

    // Speculative stage forces 1 worker, giving a byte-identity oracle for the parallel path.
    let mock_seq = MockSuperRes::default();
    let cancel = AtomicBool::new(false);
    let mut seq = pdfukei::speculative::run_local_speculative_stage_with_backend(
        input,
        &opts,
        None,
        Some(&mock_seq),
        &cancel,
    )
    .unwrap();

    assert_eq!(mock_par.calls().len(), 4);
    assert_eq!(mock_seq.calls().len(), 4);
    assert_eq!(
        *progress.lock().unwrap(),
        vec![(1, 4), (2, 4), (3, 4), (4, 4)]
    );
    assert_eq!(par_report.output_pages, seq.report.output_pages);
    let mut par_bytes = Vec::new();
    let mut seq_bytes = Vec::new();
    par_doc.save_to(&mut par_bytes).unwrap();
    seq.document.save_to(&mut seq_bytes).unwrap();
    assert_eq!(par_bytes, seq_bytes);
}

struct FailingOrCancellingSuperRes {
    calls: std::sync::atomic::AtomicUsize,
    fail_on_call: Option<usize>,
    cancel_on_call: Option<(usize, std::sync::Arc<AtomicBool>)>,
}

impl SuperResBackend for FailingOrCancellingSuperRes {
    fn upscale_2x_rgb(
        &self,
        rgb: &[u8],
        width: usize,
        height: usize,
        _protect_figures: bool,
    ) -> pdfukei::Result<(Vec<u8>, usize, usize)> {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if let Some((target, flag)) = &self.cancel_on_call
            && call == *target
        {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if self.fail_on_call == Some(call) {
            return Err(PdfukeiError::SuperResInference(
                "injected page failure".to_string(),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
        let out_w = width * 2;
        let out_h = height * 2;
        let mut out = vec![0u8; out_w * out_h * 3];
        for y in 0..height {
            for x in 0..width {
                let src = (y * width + x) * 3;
                let px = &rgb[src..src + 3];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                        out[dst..dst + 3].copy_from_slice(px);
                    }
                }
            }
        }
        Ok((out, out_w, out_h))
    }
}

#[test]
fn super_res_parallel_cancel_and_error_finish_without_deadlock() {
    let input = build_scan_pdf(6, 144.0, 216.0, 288, 432);
    let opts = SplitOptions {
        no_split: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 144.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let cancel_mock = FailingOrCancellingSuperRes {
        calls: std::sync::atomic::AtomicUsize::new(0),
        fail_on_call: None,
        cancel_on_call: Some((1, cancel.clone())),
    };
    let err = split_pdf_bytes_with_cancel_and_super_res(
        input.clone(),
        &opts,
        Some(&cancel),
        Some(&cancel_mock),
        None,
    )
    .unwrap_err();
    assert!(matches!(err, PdfukeiError::CleanCancelled), "{err:?}");

    let fail_mock = FailingOrCancellingSuperRes {
        calls: std::sync::atomic::AtomicUsize::new(0),
        fail_on_call: Some(2),
        cancel_on_call: None,
    };
    let err = split_pdf_bytes_with_cancel_and_super_res(input, &opts, None, Some(&fail_mock), None)
        .unwrap_err();
    assert!(
        matches!(err, PdfukeiError::SuperResInference(ref msg) if msg.contains("injected page failure")),
        "{err:?}"
    );
}
