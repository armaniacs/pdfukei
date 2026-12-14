//! End-to-end CLI tests for PBI-09: transparent-text PDF embedding.
//!
//! Drives the real binary with `--ocr` (hermetic synthetic PP-OCRv6 model, no
//! network) and verifies on the **output file**: invisible overlay presence,
//! `ToUnicode` text round-trip per page with no left/right mixing, byte-identical
//! source art, untouched input, and `--force-ocr` skip semantics.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

#[path = "common_ocr_model.rs"]
mod common_ocr_model;

use common_ocr_model::{build_spread_scan_pdf, write_synthetic_ppocrv6_dir};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

// FNV-1a file hash — only used to prove "input untouched", not security.
fn file_hash(path: &std::path::Path) -> u64 {
    let bytes = std::fs::read(path).unwrap();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Decode every overlay `Tj` hex string through the embedded `ToUnicode` CMap,
/// returning `(tjs_per_page, texts_per_page)`.
fn extract_embedded_text(doc: &Document) -> (Vec<usize>, Vec<String>) {
    let mut cmap = String::new();
    for obj in doc.objects.values() {
        if let Object::Stream(s) = obj
            && let Ok(bytes) = s.decompressed_content()
            && let Ok(text) = std::str::from_utf8(&bytes)
            && text.contains("beginbfchar")
        {
            cmap = text.to_string();
        }
    }
    assert!(!cmap.is_empty(), "output must embed a ToUnicode CMap");
    let mut cid_to_char: BTreeMap<u32, String> = BTreeMap::new();
    let mut in_block = false;
    for line in cmap.lines() {
        let line = line.trim();
        if line.ends_with("beginbfchar") {
            in_block = true;
            continue;
        }
        if line.ends_with("endbfchar") {
            in_block = false;
            continue;
        }
        if in_block && line.starts_with('<') {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let cid = u32::from_str_radix(parts[0].trim_matches(&['<', '>'][..]), 16).unwrap();
            let uni = parts[1].trim_matches(&['<', '>'][..]);
            let units: Vec<u16> = (0..uni.len())
                .step_by(4)
                .map(|i| u16::from_str_radix(&uni[i..i + 4], 16).unwrap())
                .collect();
            cid_to_char.insert(cid, String::from_utf16(&units).unwrap());
        }
    }
    let mut counts = Vec::new();
    let mut texts = Vec::new();
    for (page_num, page_id) in doc.get_pages() {
        let _ = page_num;
        let dict = doc.get_dictionary(page_id).unwrap();
        let refs: Vec<_> = match dict.get(b"Contents").unwrap() {
            Object::Array(arr) => arr.iter().map(|o| o.as_reference().unwrap()).collect(),
            Object::Reference(id) => vec![*id],
            other => panic!("unexpected Contents: {other:?}"),
        };
        // The overlay is the last stream; the first stream(s) are original art.
        let overlay_id = *refs.last().unwrap();
        let overlay = doc
            .get_object(overlay_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .decompressed_content()
            .unwrap();
        let ops = Stream::new(dictionary! {}, overlay)
            .decode_content()
            .unwrap()
            .operations;
        let mut text = String::new();
        let mut n = 0;
        for op in &ops {
            if op.operator == "Tj"
                && let Some(Object::String(bytes, _)) = op.operands.first()
            {
                n += 1;
                for chunk in bytes.chunks(2) {
                    let cid = u16::from_be_bytes([chunk[0], chunk[1]]) as u32;
                    text.push_str(&cid_to_char[&cid]);
                }
                text.push('\n');
            }
        }
        counts.push(n);
        texts.push(text);
    }
    (counts, texts)
}

#[test]
fn e2e_cli_ocr_embeds_searchable_text_without_touching_source_art() {
    let dir = tempfile::tempdir().unwrap();
    let input_path = dir.path().join("spread.pdf");
    let input_bytes = build_spread_scan_pdf();
    std::fs::write(&input_path, &input_bytes).unwrap();
    let input_hash = file_hash(&input_path);

    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);
    let out_path = dir.path().join("spread_single.pdf");

    let out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "-o",
            out_path.to_str().unwrap(),
            input_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "expected exit 0, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        file_hash(&input_path),
        input_hash,
        "input PDF must be untouched"
    );

    let out_bytes = std::fs::read(&out_path).unwrap();
    let out_doc = Document::load_mem(&out_bytes).unwrap();
    assert_eq!(out_doc.get_pages().len(), 2);

    // Original content stream bytes survive byte-identical on both pages.
    let in_doc = Document::load_mem(&input_bytes).unwrap();
    let in_page = *in_doc.get_pages().values().next().unwrap();
    let in_content = in_doc
        .get_dictionary(in_page)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .clone();
    let in_stream_id = match in_content {
        Object::Reference(id) => id,
        _ => panic!("fixture must use a single content stream"),
    };
    let in_stream_bytes = in_doc
        .get_object(in_stream_id)
        .unwrap()
        .as_stream()
        .unwrap()
        .decompressed_content()
        .unwrap();
    for page_id in out_doc.get_pages().values() {
        let refs = match out_doc
            .get_dictionary(*page_id)
            .unwrap()
            .get(b"Contents")
            .unwrap()
        {
            Object::Array(arr) => arr.clone(),
            other => panic!("embedded page must use a Contents array, got {other:?}"),
        };
        assert_eq!(refs.len(), 2, "overlay must be appended, not merged");
        let first_bytes = out_doc
            .get_object(refs[0].as_reference().unwrap())
            .unwrap()
            .as_stream()
            .unwrap()
            .decompressed_content()
            .unwrap();
        assert_eq!(
            first_bytes, in_stream_bytes,
            "original content stream must be byte-identical (no recompression)"
        );
    }

    // Per-page text round-trips with no left/right mixing.
    let (counts, texts) = extract_embedded_text(&out_doc);
    assert_eq!(counts, vec![2, 1], "left page 2 lines, right page 1 line");
    for text in &texts {
        assert!(text.contains('日'), "expected Japanese token, got {text:?}");
    }
    assert_ne!(texts[0], texts[1]);
}

/// Build a single-page PDF that already carries a text layer **and** a dark
/// bar the OCR engine detects, so `--force-ocr` has lines to embed.
fn build_text_layer_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let ops = vec![
        // Dark bar for the OCR detector.
        Operation::new("g", vec![Object::Real(0.02)]),
        Operation::new(
            "re",
            vec![
                Object::Integer(80),
                Object::Integer(300),
                Object::Integer(280),
                Object::Integer(32),
            ],
        ),
        Operation::new("f", vec![]),
        Operation::new("BT", vec![]),
        Operation::new(
            "Tf",
            vec![Object::Name(b"F1".to_vec()), Object::Integer(24)],
        ),
        Operation::new("Td", vec![Object::Integer(100), Object::Integer(500)]),
        Operation::new(
            "Tj",
            vec![Object::String(
                b"Hello".to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ),
        Operation::new("ET", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "Font" => dictionary! {
                "F1" => dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type1",
                    "BaseFont" => "Helvetica",
                },
            },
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
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

fn contents_len(doc: &Document, page_id: lopdf::ObjectId) -> usize {
    match doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
    {
        Object::Array(arr) => arr.len(),
        Object::Reference(_) => 1,
        other => panic!("unexpected Contents: {other:?}"),
    }
}

/// Concatenate every literal `Tj` string across all page content streams.
///
/// Unlike [`extract_embedded_text`] this reads raw bytes without `ToUnicode`
/// decoding, so pre-existing text (e.g. the fixture's `Hello`) shows up
/// verbatim while OCR overlay CIDs decode to garbage that never matches it.
fn extract_full_text(doc: &Document, page_id: lopdf::ObjectId) -> String {
    let mut out = String::new();
    let dict = doc.get_dictionary(page_id).unwrap();
    let refs: Vec<lopdf::ObjectId> = match dict.get(b"Contents").unwrap() {
        Object::Array(arr) => arr.iter().map(|o| o.as_reference().unwrap()).collect(),
        Object::Reference(id) => vec![*id],
        other => panic!("unexpected Contents: {other:?}"),
    };
    for id in refs {
        let bytes = doc
            .get_object(id)
            .unwrap()
            .as_stream()
            .unwrap()
            .decompressed_content()
            .unwrap();
        let content = Stream::new(dictionary! {}, bytes).decode_content().unwrap();
        for op in &content.operations {
            if op.operator == "Tj"
                && let Some(Object::String(b, _)) = op.operands.first()
            {
                out.push_str(&String::from_utf8_lossy(b));
            }
        }
    }
    out
}

#[test]
fn e2e_dry_run_reports_text_layer_presence() {
    let dir = tempfile::tempdir().unwrap();
    let input_path = dir.path().join("text.pdf");
    std::fs::write(&input_path, build_text_layer_pdf()).unwrap();

    // Text output carries the summary line.
    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", input_path.to_str().unwrap()])
        .output()
        .expect("run pdfukei");
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Text layer: 1/1"),
        "expected text-layer summary, got stdout={stdout:?} stderr={stderr:?}"
    );

    // JSON output carries the machine-readable object.
    let out = Command::new(pdfukei_bin())
        .args([
            "--dry-run",
            "--format",
            "json",
            input_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let layer = &json["text_layer"];
    assert_eq!(layer["pages_with_text"], 1);
    assert_eq!(layer["total_output_pages"], 1);
    assert_eq!(layer["pages"][0]["has_text_layer"], true);
    assert_eq!(layer["pages"][0]["output_page_number"], 1);

    // A scan PDF without embedded text reports zero pages with text.
    let blank_path = dir.path().join("blank.pdf");
    std::fs::write(&blank_path, build_spread_scan_pdf()).unwrap();
    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", "--no-split", blank_path.to_str().unwrap()])
        .output()
        .expect("run pdfukei");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Text layer: 0/1"),
        "expected zero-text summary, got stdout={stdout:?}"
    );
}

#[test]
fn e2e_batch_dry_run_reports_text_layer_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let text_path = dir.path().join("text.pdf");
    std::fs::write(&text_path, build_text_layer_pdf()).unwrap();
    let blank_path = dir.path().join("blank.pdf");
    std::fs::write(&blank_path, build_spread_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--dry-run",
            "--format",
            "json",
            "--no-split",
            text_path.to_str().unwrap(),
            blank_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "expected exit 0, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "expected two batch results");
    let layer_for = |name: &str| {
        results
            .iter()
            .find(|r| r["input"].as_str().unwrap().ends_with(name))
            .unwrap_or_else(|| panic!("missing result for {name}"))
            .pointer("/inspection/text_layer")
            .unwrap_or_else(|| panic!("missing text_layer for {name}"))
            .clone()
    };
    assert_eq!(layer_for("text.pdf")["pages_with_text"], 1);
    assert_eq!(layer_for("blank.pdf")["pages_with_text"], 0);
}

#[test]
fn e2e_cli_ocr_skips_text_pages_unless_force_ocr() {
    let dir = tempfile::tempdir().unwrap();
    let input_path = dir.path().join("text.pdf");
    std::fs::write(&input_path, build_text_layer_pdf()).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    for (extra_args, expect_overlay) in [(vec![], false), (vec!["--force-ocr"], true)] {
        let out_path = dir.path().join(format!(
            "out-{}.pdf",
            if expect_overlay { "forced" } else { "skipped" }
        ));
        let mut args = vec![
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--no-split",
            "-o",
            out_path.to_str().unwrap(),
        ];
        args.extend(extra_args);
        args.push(input_path.to_str().unwrap());
        let out = Command::new(pdfukei_bin())
            .args(&args)
            .output()
            .expect("run pdfukei");
        assert!(
            out.status.success(),
            "expected exit 0, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out_doc = Document::load_mem(&std::fs::read(&out_path).unwrap()).unwrap();
        let page_id = *out_doc.get_pages().values().next().unwrap();
        assert_eq!(
            contents_len(&out_doc, page_id),
            if expect_overlay { 2 } else { 1 },
            "text page overlay expectation (force-ocr={expect_overlay})"
        );
        // Replace semantics: --force-ocr strips the old text layer, keeping it
        // means the old text survives verbatim.
        let text = extract_full_text(&out_doc, page_id);
        if expect_overlay {
            assert!(
                !text.contains("Hello"),
                "old text must be stripped, got: {text:?}"
            );
        } else {
            assert!(
                text.contains("Hello"),
                "kept text must survive, got: {text:?}"
            );
        }
    }
}
