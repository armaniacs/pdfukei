//! End-to-end CLI tests for PBI-10: AI metadata suggestions and rename support.
//!
//! The heuristic backend is fully deterministic, so assertions pin exact
//! filenames and categories. Apple Intelligence is environment-dependent: the
//! explicit-provider test only pins "no silent fallback" (either an `apple`
//! suggestion or an explicit error).

use std::path::{Path, PathBuf};
use std::process::Command;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

#[path = "common_ocr_model.rs"]
mod common_ocr_model;

use common_ocr_model::{build_spread_scan_pdf, write_synthetic_ppocrv6_dir};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

fn write_text_pdf(path: &Path, lines: &[&str]) {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut ops = vec![Operation::new("BT", vec![])];
    for (i, line) in lines.iter().enumerate() {
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(
                line.as_bytes().to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ));
        if i + 1 < lines.len() {
            ops.push(Operation::new(
                "Td",
                vec![Object::Integer(0), Object::Integer(-30)],
            ));
        }
    }
    ops.push(Operation::new("ET", vec![]));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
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
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    std::fs::write(path, buf).unwrap();
}

fn file_hash(path: &Path) -> u64 {
    let bytes = std::fs::read(path).unwrap();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[test]
fn e2e_suggest_metadata_proposes_heuristic_filename_category_summary() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan001.pdf");
    // NOTE: literal PDF strings are bytes; keep ASCII-safe content here and
    // cover Japanese extraction in the OCR-path test below.
    write_text_pdf(
        &input,
        &[
            "Seikyu-sho",
            "Kabushiki-gaisha Test Onchu",
            "2026-12-09",
            "Gokei 55000 yen",
        ],
    );

    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "heuristic",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let meta = json
        .get("metadata")
        .expect("metadata object in dry-run JSON");
    // No Japanese keyword present -> fallback category, dated filename.
    assert_eq!(meta["category"], "その他");
    assert_eq!(meta["provider_used"], "heuristic");
    assert!(
        meta["suggested_filename"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-09_"),
        "got {}",
        meta["suggested_filename"]
    );
    assert!(meta.get("fallback_reason").is_some());
}

#[test]
fn e2e_apply_rename_redirects_output_and_keeps_input() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan001.pdf");
    write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
    let before = file_hash(&input);

    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--apply-rename",
            "--ai-provider",
            "heuristic",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let output = json["output"].as_str().expect("output path");
    assert!(
        output.ends_with("2026-12-09_Seikyu-sho.pdf"),
        "renamed output: {output}"
    );
    assert!(Path::new(output).is_file(), "renamed file must exist");
    assert!(
        !dir.path().join("scan001_single.pdf").exists(),
        "default output name must not be produced"
    );
    assert_eq!(file_hash(&input), before, "input must be untouched");
    assert_eq!(
        json["metadata"]["suggested_filename"],
        "2026-12-09_Seikyu-sho"
    );
}

#[test]
fn e2e_batch_apply_rename_suffixes_collisions() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.pdf", "b.pdf"] {
        write_text_pdf(&dir.path().join(name), &["Seikyu-sho", "2026-12-09"]);
    }

    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--apply-rename",
            "--ai-provider",
            "heuristic",
            "--format",
            "json",
            dir.path().join("a.pdf").to_str().unwrap(),
            dir.path().join("b.pdf").to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut outputs: Vec<String> = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["output"].as_str().unwrap().to_string())
        .collect();
    outputs.sort();
    assert_eq!(outputs.len(), 2);
    assert_ne!(outputs[0], outputs[1], "collision must be suffixed");
    assert!(
        outputs[1].ends_with("_2.pdf"),
        "second file gets _2 suffix: {}",
        outputs[1]
    );
}

#[test]
fn e2e_ocr_text_feeds_japanese_suggestion() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spread.pdf");
    std::fs::write(&input, build_spread_scan_pdf()).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    let out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "--suggest-metadata",
            "--ai-provider",
            "heuristic",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let meta = json["metadata"].as_object().expect("metadata object");
    // Synthetic OCR text carries 日 tokens but no invoice keywords/dates.
    assert_eq!(meta["provider_used"], "heuristic");
    assert!(!meta["suggested_filename"].as_str().unwrap().is_empty());
    assert!(!meta["summary"].as_str().unwrap().is_empty());
}

#[test]
fn e2e_apply_rename_requires_suggest_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("x.pdf");
    write_text_pdf(&input, &["hello"]);
    let out = Command::new(pdfukei_bin())
        .args([
            "--apply-rename",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success(), "--apply-rename alone must fail");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--suggest-metadata"),
        "error must name the missing flag"
    );
}

#[test]
fn e2e_explicit_apple_never_silently_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("x.pdf");
    write_text_pdf(&input, &["hello 2026-12-09"]);
    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "apple",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    if out.status.success() {
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["metadata"]["provider_used"], "apple");
        assert_eq!(
            json["metadata"].get("fallback_reason"),
            Some(&serde_json::Value::Null)
        );
    } else {
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Apple Intelligence"),
            "explicit apple failure must say why"
        );
    }
}
