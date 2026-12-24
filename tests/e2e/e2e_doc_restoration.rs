//! End-to-end tests for `--restore-text` (`doc-restoration` PBI-26 integration).

use std::path::PathBuf;
use std::process::Command;

use crate::common::ocr_model::build_spread_scan_pdf;
use lopdf::{Document, Object};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

fn page_mediabox_and_image_dims(pdf_bytes: &[u8]) -> (Vec<f64>, u32, u32) {
    let doc = Document::load_mem(pdf_bytes).expect("parse output PDF");
    let page_id = *doc.get_pages().values().next().expect("at least one page");
    let pdict = doc.get_dictionary(page_id).expect("page dict");
    let mb = pdict
        .get(b"MediaBox")
        .expect("MediaBox")
        .as_array()
        .expect("MediaBox array")
        .iter()
        .map(|o| match o {
            Object::Integer(i) => *i as f64,
            Object::Real(r) => *r,
            other => panic!("unexpected MediaBox item: {other:?}"),
        })
        .collect::<Vec<_>>();
    let res = match pdict.get(b"Resources").expect("Resources") {
        Object::Reference(id) => doc.get_dictionary(*id).expect("Resources dict"),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobj = res
        .get(b"XObject")
        .expect("XObject")
        .as_dict()
        .expect("XObject dict");
    let (_k, v) = xobj.iter().next().expect("page image XObject");
    let img_id = v.as_reference().expect("image XObject ref");
    let s = doc
        .get_object(img_id)
        .expect("image obj")
        .as_stream()
        .expect("image stream");
    let w = s.dict.get(b"Width").expect("Width").as_i64().unwrap() as u32;
    let h = s.dict.get(b"Height").expect("Height").as_i64().unwrap() as u32;
    (mb, w, h)
}

#[test]
fn restore_text_off_matches_default_bytes_and_classical_1x_2x_work() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("spread.pdf");
    let input_bytes = build_spread_scan_pdf();
    std::fs::write(&input, &input_bytes).unwrap();

    let out_default = tmp.path().join("default.pdf");
    let out_off = tmp.path().join("off.pdf");
    let out_c1 = tmp.path().join("c1.pdf");
    let out_c2 = tmp.path().join("c2.pdf");

    for args in [
        vec![
            "--no-split",
            "-o",
            out_default.to_str().unwrap(),
            input.to_str().unwrap(),
        ],
        vec![
            "--no-split",
            "--restore-text",
            "off",
            "-o",
            out_off.to_str().unwrap(),
            input.to_str().unwrap(),
        ],
        vec![
            "--no-split",
            "--restore-text",
            "classical-1x",
            "--clean-dpi",
            "72",
            "-o",
            out_c1.to_str().unwrap(),
            input.to_str().unwrap(),
        ],
        vec![
            "--no-split",
            "--restore-text",
            "classical-2x",
            "--clean-dpi",
            "72",
            "-o",
            out_c2.to_str().unwrap(),
            input.to_str().unwrap(),
        ],
    ] {
        let out = Command::new(pdfukei_bin()).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    assert_eq!(
        std::fs::read(&input).unwrap(),
        input_bytes,
        "input unchanged"
    );
    assert_eq!(
        std::fs::read(&out_default).unwrap(),
        std::fs::read(&out_off).unwrap(),
        "--restore-text off must match default byte-for-byte"
    );

    let (mb1, w1, h1) = page_mediabox_and_image_dims(&std::fs::read(&out_c1).unwrap());
    let (mb2, w2, h2) = page_mediabox_and_image_dims(&std::fs::read(&out_c2).unwrap());
    assert_eq!(w2, w1 * 2, "classical-2x must double pixel width");
    assert_eq!(h2, h1 * 2, "classical-2x must double pixel height");
    for (a, b) in mb1.iter().zip(mb2.iter()) {
        assert!(
            (a - b).abs() < 0.01,
            "MediaBox must stay identical: {mb1:?} vs {mb2:?}"
        );
    }

    // Overwrite guard without --force must fail cleanly.
    let refuse = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--restore-text",
            "classical-1x",
            "-o",
            out_c1.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!refuse.status.success());

    // --dry-run must succeed without writing output.
    let dry_out = tmp.path().join("dry.pdf");
    let dry = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--restore-text",
            "classical-1x",
            "--dry-run",
            "-o",
            dry_out.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        dry.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&dry.stderr)
    );
    assert!(!dry_out.exists(), "--dry-run must not write output PDF");
}

#[test]
fn restore_text_missing_or_corrupt_model_dir_leaves_no_output() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("spread.pdf");
    std::fs::write(&input, build_spread_scan_pdf()).unwrap();
    let out_missing = tmp.path().join("missing-out.pdf");
    let missing_dir = tmp.path().join("no-such-dir");

    let res = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--restore-text",
            "1x",
            "--restore-model-dir",
            missing_dir.to_str().unwrap(),
            "-o",
            out_missing.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(
        !out_missing.exists(),
        "missing model dir must leave no output PDF"
    );

    let corrupt_dir = tmp.path().join("corrupt-models");
    std::fs::create_dir_all(&corrupt_dir).unwrap();
    std::fs::write(
        corrupt_dir.join("doc-restoration-1x-auxmask-v0.1.0.onnx"),
        b"not-a-valid-onnx-model",
    )
    .unwrap();
    let out_corrupt = tmp.path().join("corrupt-out.pdf");
    let res_corrupt = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--restore-text",
            "1x",
            "--restore-model-dir",
            corrupt_dir.to_str().unwrap(),
            "-o",
            out_corrupt.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!res_corrupt.status.success());
    assert!(
        !out_corrupt.exists(),
        "corrupt model must leave no output PDF"
    );
}

#[test]
fn restore_text_real_onnx_models_opt_in() {
    let Some(models_dir) =
        std::env::var_os("PDFUKEI_TEST_REAL_RESTORATION_MODELS_DIR").map(PathBuf::from)
    else {
        eprintln!(
            "skipped: set PDFUKEI_TEST_REAL_RESTORATION_MODELS_DIR to run real ONNX restoration e2e"
        );
        return;
    };
    assert!(models_dir.is_dir());
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("spread.pdf");
    std::fs::write(&input, build_spread_scan_pdf()).unwrap();

    let out_1x = tmp.path().join("onnx-1x.pdf");
    let out_2x = tmp.path().join("onnx-2x.pdf");
    for (mode, region, target) in [("1x", "full-page", &out_1x), ("2x", "text-first", &out_2x)] {
        let res = Command::new(pdfukei_bin())
            .args([
                "--no-split",
                "--restore-text",
                mode,
                "--restore-region",
                region,
                "--restore-model-dir",
                models_dir.to_str().unwrap(),
                "--clean-dpi",
                "72",
                "-o",
                target.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "mode={mode} stderr={}",
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let (mb1, w1, h1) = page_mediabox_and_image_dims(&std::fs::read(&out_1x).unwrap());
    let (mb2, w2, h2) = page_mediabox_and_image_dims(&std::fs::read(&out_2x).unwrap());
    assert_eq!(w2, w1 * 2);
    assert_eq!(h2, h1 * 2);
    for (a, b) in mb1.iter().zip(mb2.iter()) {
        assert!((a - b).abs() < 0.01);
    }
}
