//! End-to-end CLI tests for PBI-08: on-device Japanese OCR extraction (`--ocr`).
//!
//! Uses tiny valid ONNX graphs (`det` + `rec` with Japanese dictionary entries
//! in `inference.yml`) built in-memory so the real `pure-onnx-ocr` (`tract-onnx`)
//! + `hayro` rasterization pipeline executes hermetically with zero network access.

use std::path::PathBuf;
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::common::ocr_model::{build_spread_scan_pdf, write_synthetic_ppocrv6_dir};

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

#[test]
fn e2e_cli_ocr_dry_run_json_splits_spread_and_extracts_japanese_lines() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("spread.pdf");
    let pdf_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &pdf_bytes).unwrap();

    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.5",
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");

    assert!(
        out.status.success(),
        "expected exit 0, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let json: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("valid JSON on stdout");
    assert_eq!(json["output_pages"], 2);

    let ocr = json
        .get("ocr")
        .expect("ocr field must exist when --ocr is set");
    assert_eq!(ocr["model"], "small");
    assert_eq!(ocr["model_source"], "explicit_dir");
    assert_eq!(ocr["engine"], "pp-ocrv6");

    let ocr_pages = ocr["pages"].as_array().expect("ocr.pages array");
    assert_eq!(
        ocr_pages.len(),
        2,
        "OCR must run separately on each post-split output page"
    );

    // Left output page had 2 dark text bars; right output page had 1 dark text bar (+ 1 low-score smudge filtered out!).
    let p1_lines = ocr_pages[0]["lines"].as_array().expect("page 1 lines");
    let p2_lines = ocr_pages[1]["lines"].as_array().expect("page 2 lines");
    assert_eq!(
        p1_lines.len(),
        2,
        "left page must detect 2 lines: {p1_lines:?}"
    );
    assert_eq!(
        p2_lines.len(),
        1,
        "right page must detect 1 high-confidence line (filtering out smudge): {p2_lines:?}"
    );

    for line in p1_lines.iter().chain(p2_lines.iter()) {
        let text = line["text"].as_str().unwrap();
        assert!(
            text.contains('日'),
            "expected Japanese token '日', got {text}"
        );
        let score = line["confidence"].as_f64().unwrap();
        assert!(
            score >= 0.5,
            "confidence below min_score was not filtered: {score}"
        );
        assert_eq!(line["quad"].as_array().unwrap().len(), 4);
        assert!(line["polygon"].as_array().unwrap().len() >= 4);
    }

    // Lowering `--ocr-min-score 0.2` must allow the faint smudge on page 2 through (2 lines on page 2),
    // proving the filter is actually excluding a real low-score detection rather than DBNet missing it!
    let low_thresh_out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.2",
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei low threshold");
    assert!(low_thresh_out.status.success());
    let low_json: serde_json::Value = serde_json::from_slice(&low_thresh_out.stdout).unwrap();
    assert_eq!(
        low_json["ocr"]["pages"][1]["lines"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "faint smudge must appear when min_score is lowered to 0.2"
    );

    // Also verify `--no-split` keeps the page unsplit (1 output page) and runs OCR on it.
    let no_split_out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--no-split",
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei --no-split");
    assert!(no_split_out.status.success());
    let no_split_json: serde_json::Value = serde_json::from_slice(&no_split_out.stdout).unwrap();
    assert_eq!(no_split_json["output_pages"], 1);
    assert_eq!(no_split_json["ocr"]["pages"].as_array().unwrap().len(), 1);
    assert_eq!(
        no_split_json["ocr"]["pages"][0]["lines"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn e2e_cli_ocr_rejects_invalid_model_dir_or_score_without_modifying_input() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("input.pdf");
    let original_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &original_bytes).unwrap();

    // Missing model directory
    let missing_dir = dir.path().join("does_not_exist");
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            missing_dir.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        !out.status.success(),
        "must fail on missing --ocr-model-dir"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--ocr-model-dir") && stderr.contains("does not exist"),
        "expected specific --ocr-model-dir error, got: {stderr}"
    );
    assert!(
        !dir.path().join("input_single.pdf").exists(),
        "must not write output PDF on model validation failure"
    );
    assert_eq!(
        std::fs::read(&pdf_path).unwrap(),
        original_bytes,
        "input PDF must remain untouched on error"
    );

    // Out-of-range --ocr-min-score (> 1.0 and < 0.0)
    for bad_val in ["1.5", "-0.2"] {
        let bad_score = Command::new(pdfukei_bin())
            .env_remove("PDFUKEI_OCR_ENGINE")
            .args([
                "--ocr",
                "--ocr-engine",
                "pp-ocrv6",
                "--ocr-min-score",
                bad_val,
                "--dry-run",
                pdf_path.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei");
        assert!(
            !bad_score.status.success(),
            "must fail on --ocr-min-score {bad_val}"
        );
        let score_stderr = String::from_utf8_lossy(&bad_score.stderr);
        assert!(
            score_stderr.contains("--ocr-min-score"),
            "expected --ocr-min-score validation error, got: {score_stderr}"
        );
        assert_eq!(std::fs::read(&pdf_path).unwrap(), original_bytes);
    }
}

#[test]
fn e2e_cli_ocr_report_goes_to_stderr_and_omits_text_and_paths() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("private-name.pdf");
    std::fs::write(&pdf_path, build_spread_scan_pdf()).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-report",
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    serde_json::from_slice::<serde_json::Value>(&out.stdout)
        .expect("stdout stays machine-readable JSON");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("## OCR measurement"), "{stderr}");
    assert!(stderr.contains("- engine: pp-ocrv6 / small"), "{stderr}");
    assert!(stderr.contains("- pages: 2"), "{stderr}");
    assert!(!stderr.contains("private-name"), "{stderr}");
    assert!(!stderr.contains(dir.path().to_str().unwrap()), "{stderr}");
}

#[test]
fn e2e_cli_ocr_report_requires_ocr() {
    let out = Command::new(pdfukei_bin())
        .args(["--ocr-report", "--dry-run", "missing.pdf"])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--ocr"));
}

#[test]
fn e2e_cli_ocr_sidecar_writes_markdown_html_and_preserves_pdfs() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("spread.pdf");
    let original_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &original_bytes).unwrap();
    let input_sha = sha256_hex(&original_bytes);
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);
    let sidecar_dir = dir.path().join("sidecars");

    let base_output = dir.path().join("baseline_single.pdf");
    let base = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.5",
            "--direction",
            "ltr",
            "-o",
            base_output.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei baseline");
    assert!(
        base.status.success(),
        "baseline failed: {}",
        String::from_utf8_lossy(&base.stderr)
    );
    assert!(
        !sidecar_dir.exists(),
        "sidecar dir must not be created without --ocr-sidecar"
    );

    let sidecar_output = dir.path().join("sidecar_single.pdf");
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-sidecar",
            sidecar_dir.to_str().unwrap(),
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.5",
            "--direction",
            "ltr",
            "-o",
            sidecar_output.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei with sidecar");
    assert!(
        out.status.success(),
        "sidecar run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // The PDF output is byte-identical whether or not a sidecar was requested,
    // and the original input is untouched.
    assert_eq!(
        std::fs::read(&base_output).unwrap(),
        std::fs::read(&sidecar_output).unwrap(),
        "sidecar must not change the output PDF"
    );
    assert_eq!(
        sha256_hex(&std::fs::read(&pdf_path).unwrap()),
        input_sha,
        "input PDF SHA-256 must not change"
    );

    let md_path = sidecar_dir.join("spread.md");
    let html_path = sidecar_dir.join("spread.html");
    let md = std::fs::read_to_string(&md_path).expect("markdown sidecar");
    let html = std::fs::read_to_string(&html_path).expect("html sidecar");
    assert!(md.contains("> 注記:"), "md note missing: {md}");
    assert!(md.contains("原本 PDF"), "md authority note missing: {md}");
    assert!(html.contains("<html lang=\"ja\">"), "html lang missing");
    assert!(
        html.contains("<meta charset=\"utf-8\">"),
        "utf-8 meta missing"
    );
    assert!(
        html.contains("<aside class=\"ocr-note\""),
        "html note missing"
    );
    assert!(
        html.contains("data-layout=\"horizontal\""),
        "html layout missing"
    );
    assert!(!html.contains("<script"), "script must not be emitted");
    assert!(!md.contains("<script"), "script must not be emitted in md");
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert!(!md.contains("http://") && !md.contains("https://"));
    // The synthetic recognizer emits "日" at ~0.75 confidence, below the
    // sidecar's 0.85 confidence floor, so the conservative fallback reports
    // the omission instead of printing unverified text.
    let omitted_md = md.contains("不確実な OCR 行");
    let omitted_html = html.contains("<aside class=\"ocr-uncertain\" role=\"note\">");
    assert!(
        omitted_md && omitted_html,
        "low-confidence synthetic OCR line must be reported as omitted: md={md} html={html}"
    );
    assert!(
        !md.contains("\n日"),
        "low-confidence text must not be printed"
    );
    assert!(
        std::fs::read_dir(&sidecar_dir).unwrap().count() == 2,
        "only markdown and html sidecars should remain"
    );
    assert_eq!(
        sha256_hex(&std::fs::read(&pdf_path).unwrap()),
        input_sha,
        "input PDF SHA-256 must remain unchanged after sidecar write"
    );
}

#[test]
fn e2e_cli_ocr_sidecar_dry_run_validation_and_force() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("spread.pdf");
    let original_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &original_bytes).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);
    let sidecar_dir = dir.path().join("sidecars");

    // Missing --ocr is rejected by the parser before any work.
    let missing_ocr = dir.path().join("missing_ocr_single.pdf");
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr-sidecar",
            sidecar_dir.to_str().unwrap(),
            "-o",
            missing_ocr.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--ocr-sidecar") && stderr.contains("--ocr"),
        "expected requires error, got: {stderr}"
    );
    assert!(!missing_ocr.exists());
    assert!(!sidecar_dir.exists());

    // Dry-run validates options but writes neither sidecars nor directories.
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-sidecar",
            sidecar_dir.to_str().unwrap(),
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei dry-run");
    assert!(
        out.status.success(),
        "dry-run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(
        json.get("ocr").is_some(),
        "existing dry-run OCR JSON unchanged"
    );
    assert!(
        !sidecar_dir.exists(),
        "dry-run must not create sidecar files"
    );
    assert!(!dir.path().join("spread_single.pdf").exists());
    assert_eq!(std::fs::read(&pdf_path).unwrap(), original_bytes);

    // Invalid sidecar destination (an existing regular file) must fail before
    // writing any PDF or sidecar.
    let not_a_dir = dir.path().join("not-a-dir");
    std::fs::write(&not_a_dir, b"keep").unwrap();
    let bad_out = dir.path().join("bad_single.pdf");
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-sidecar",
            not_a_dir.to_str().unwrap(),
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "-o",
            bad_out.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei invalid destination");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("not a directory"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!bad_out.exists());
    assert_eq!(std::fs::read(&not_a_dir).unwrap(), b"keep");
    assert_eq!(std::fs::read(&pdf_path).unwrap(), original_bytes);

    // Existing sidecar files are refused without --force, then replaced with it.
    std::fs::create_dir_all(&sidecar_dir).unwrap();
    let existing_md = sidecar_dir.join("spread.md");
    std::fs::write(&existing_md, b"old markdown").unwrap();
    let refused_out = dir.path().join("refused_single.pdf");
    let base_args = |out_path: &PathBuf| {
        vec![
            "--ocr".to_string(),
            "--ocr-sidecar".to_string(),
            sidecar_dir.to_string_lossy().into_owned(),
            "--ocr-engine".to_string(),
            "pp-ocrv6".to_string(),
            "--ocr-model".to_string(),
            "small".to_string(),
            "--ocr-model-dir".to_string(),
            model_dir.to_string_lossy().into_owned(),
            "--direction".to_string(),
            "ltr".to_string(),
            "-o".to_string(),
            out_path.to_string_lossy().into_owned(),
            pdf_path.to_string_lossy().into_owned(),
        ]
    };
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args(base_args(&refused_out))
        .output()
        .expect("run pdfukei refused");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("already exists") && stderr.contains("--force"),
        "{stderr}"
    );
    assert!(
        !refused_out.exists(),
        "no PDF may be written when sidecar is refused"
    );
    assert_eq!(std::fs::read(&existing_md).unwrap(), b"old markdown");

    let forced_out = dir.path().join("forced_single.pdf");
    let mut forced_args = base_args(&forced_out);
    forced_args.insert(1, "--force".to_string());
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args(forced_args)
        .output()
        .expect("run pdfukei forced");
    assert!(
        out.status.success(),
        "forced run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(forced_out.exists());
    assert_ne!(std::fs::read(&existing_md).unwrap(), b"old markdown");
    assert!(sidecar_dir.join("spread.html").exists());
    assert_eq!(std::fs::read(&pdf_path).unwrap(), original_bytes);
}
