//! Real-model e2e for the `orono-tiny` engine.
//!
//! Needs the ~22 MB model files, so it runs only when `PDFUKEI_TEST_ORONO_MODEL_DIR` points at a
//! directory holding them; otherwise each test returns early. The synthetic PP-OCRv6 ONNX
//! fixtures cannot stand in because `orono-tiny` verifies the pinned SHA-256 digests on load.

use std::path::PathBuf;
use std::process::Command;

use crate::common::ocr_model::build_spread_scan_pdf;
use image::{DynamicImage, RgbImage};
use pdfukei::ocr::OcrBackend;
use pdfukei::ocr::model_store::OcrModelSource;

fn model_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("PDFUKEI_TEST_ORONO_MODEL_DIR").map(PathBuf::from);
    match &dir {
        Some(d) => assert!(
            d.is_dir(),
            "PDFUKEI_TEST_ORONO_MODEL_DIR '{}' is not a directory",
            d.display()
        ),
        None => eprintln!("skipped: set PDFUKEI_TEST_ORONO_MODEL_DIR to run the orono-tiny e2e"),
    }
    dir
}

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

#[test]
fn cli_runs_orono_tiny_with_explicit_model_dir() {
    let Some(model_dir) = model_dir() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let pdf = tmp.path().join("spread.pdf");
    std::fs::write(&pdf, build_spread_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "orono-tiny",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    assert_eq!(json["output_pages"], 2);
    assert_eq!(json["ocr"]["engine"], "orono-tiny");
    assert_eq!(json["ocr"]["model"], "tiny");
    assert_eq!(json["ocr"]["model_source"], "explicit_dir");
}

#[test]
fn cli_uses_orono_tiny_when_only_ocr_is_given() {
    let Some(model_dir) = model_dir() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let pdf = tmp.path().join("spread.pdf");
    std::fs::write(&pdf, build_spread_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    assert_eq!(json["ocr"]["engine"], "orono-tiny");
    assert_eq!(json["ocr"]["model"], "tiny");
}

#[test]
fn backend_warmup_is_idempotent_and_ignores_page_size() {
    let Some(model_dir) = model_dir() else { return };
    let mut backend = pdfukei::ocr::engines::orono_tiny::OronoBackend::from_dir(
        &model_dir,
        OcrModelSource::ExplicitDir,
    )
    .expect("load real models");
    backend.warmup_once(100, 100).unwrap();
    backend.warmup_once(4000, 3000).unwrap();
    let blank =
        DynamicImage::ImageRgb8(RgbImage::from_pixel(640, 480, image::Rgb([255, 255, 255])));
    let lines = backend.recognize_image(&blank).unwrap();
    assert!(
        lines.iter().all(|l| l.text.trim().is_empty()),
        "blank page must yield no text: {lines:?}"
    );
}

#[test]
fn unsupported_variant_lists_tiny() {
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "orono-tiny",
            "--ocr-model",
            "large",
            "missing.pdf",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not support model variant 'large'"),
        "{stderr}"
    );
    assert!(stderr.contains("supported: tiny"), "{stderr}");
}

fn build_four_output_page_spread_pdf() -> Vec<u8> {
    let mut doc = lopdf::Document::load_mem(&build_spread_scan_pdf()).expect("load spread fixture");
    let first_page_id = *doc.get_pages().values().next().expect("fixture page");
    let base_dict = doc.get_dictionary(first_page_id).unwrap().clone();
    let second_page_id = doc.add_object(lopdf::Object::Dictionary(base_dict));
    let pages_id = doc
        .get_dictionary(first_page_id)
        .unwrap()
        .get(b"Parent")
        .unwrap()
        .as_reference()
        .unwrap();
    let pages_dict = doc.get_dictionary_mut(pages_id).unwrap();
    pages_dict.set(
        "Kids",
        lopdf::Object::Array(vec![
            lopdf::Object::Reference(first_page_id),
            lopdf::Object::Reference(second_page_id),
        ]),
    );
    pages_dict.set("Count", lopdf::Object::Integer(2));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn cli_runs_orono_tiny_multi_page_stream_deterministically() {
    let Some(model_dir) = model_dir() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let pdf = tmp.path().join("spread4.pdf");
    std::fs::write(&pdf, build_four_output_page_spread_pdf()).unwrap();

    let run = || -> serde_json::Value {
        let out = Command::new(pdfukei_bin())
            .env_remove("PDFUKEI_OCR_ENGINE")
            .args([
                "--ocr",
                "--ocr-engine",
                "orono-tiny",
                "--ocr-model-dir",
                model_dir.to_str().unwrap(),
                "--direction",
                "ltr",
                "--dry-run",
                "--format",
                "json",
                pdf.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei");
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("JSON on stdout")
    };

    let run1 = run();
    let run2 = run();
    assert_eq!(run1["output_pages"], 4);
    assert_eq!(run1["ocr"]["engine"], "orono-tiny");
    assert_eq!(run1["ocr"]["model"], "tiny");
    let pages = run1["ocr"]["pages"].as_array().expect("ocr pages");
    assert_eq!(pages.len(), 4);
    for (idx, page) in pages.iter().enumerate() {
        assert_eq!(page["output_page_number"], idx + 1);
    }
    assert_eq!(run1["ocr"]["pages"], run2["ocr"]["pages"]);
}
