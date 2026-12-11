//! CLI OCR engine selection (`--ocr-engine`, `--list-ocr-engines`).

use std::path::PathBuf;
use std::process::Command;

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

#[test]
fn list_ocr_engines_prints_builtin_engine_without_input() {
    let out = Command::new(pdfukei_bin())
        .arg("--list-ocr-engines")
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout,
        "pp-ocrv6: variants small, medium (default: medium)\n"
    );
}

#[test]
fn unknown_engine_is_rejected_with_available_list() {
    let out = Command::new(pdfukei_bin())
        .args(["--ocr", "--ocr-engine", "nope", "missing.pdf"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Unknown OCR engine 'nope'"), "{stderr}");
    assert!(stderr.contains("available: pp-ocrv6"), "{stderr}");
}

#[test]
fn unsupported_variant_is_rejected_with_supported_list() {
    let out = Command::new(pdfukei_bin())
        .args(["--ocr", "--ocr-model", "xl", "missing.pdf"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not support model variant 'xl'"),
        "{stderr}"
    );
    assert!(stderr.contains("supported: small, medium"), "{stderr}");
}
