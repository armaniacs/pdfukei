//! PBI 05: batch input validation — symlink-safe identity + duplicate detection.
//!
//! RED-first parity: these tests fail before the fix
//! (`find_duplicate_input` does not exist; the symlink guard passes lexically
//! distinct paths to the same entity).

use std::path::PathBuf;
use std::process::Command;

use clap::Parser;
use pdfukei::cli::Cli;
use pdfukei::output_policy::ensure_writable_output;

fn pdfukei_bin() -> &'static str {
    env!("CARGO_BIN_EXE_pdfukei")
}

fn parse(args: Vec<PathBuf>) -> Cli {
    let mut full = vec![PathBuf::from("pdfukei")];
    full.extend(args);
    Cli::try_parse_from(full).expect("CLI args must parse")
}

#[test]
fn distinct_inputs_have_no_duplicates() {
    let cli = parse(vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]);
    assert_eq!(cli.find_duplicate_input(), None);
}

#[test]
fn single_input_has_no_duplicates() {
    let cli = parse(vec![PathBuf::from("only.pdf")]);
    assert_eq!(cli.find_duplicate_input(), None);
}

#[test]
fn exact_duplicate_inputs_are_detected() {
    let cli = parse(vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]);
    assert_eq!(cli.find_duplicate_input(), None);
    let cli = parse(vec![PathBuf::from("a.pdf"), PathBuf::from("a.pdf")]);
    assert_eq!(cli.find_duplicate_input(), Some(PathBuf::from("a.pdf")));
}

#[cfg(unix)]
#[test]
fn symlink_duplicate_inputs_are_detected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().join("real.pdf");
    std::fs::write(&real, b"%PDF-1.5 dummy").expect("write input");
    let link = dir.path().join("link.pdf");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let cli = parse(vec![real, link.clone()]);
    assert_eq!(cli.find_duplicate_input(), Some(link));
}

#[cfg(unix)]
#[test]
fn writable_guard_rejects_symlink_to_same_entity() {
    use pdfukei::PdfukeiError;

    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().join("in.pdf");
    std::fs::write(&real, b"%PDF-1.5 dummy").expect("write input");
    let link = dir.path().join("same.pdf");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    assert!(matches!(
        ensure_writable_output(&real, &link, false),
        Err(PdfukeiError::OutputSameAsInput { .. })
    ));
    // Even --force must not allow destroying the input.
    assert!(matches!(
        ensure_writable_output(&real, &link, true),
        Err(PdfukeiError::OutputSameAsInput { .. })
    ));
}

#[test]
fn writable_guard_passes_nonexistent_parent_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("in.pdf");
    std::fs::write(&input, b"%PDF-1.5 dummy").expect("write input");
    let output = dir.path().join("no-such-dir").join("out.pdf");
    assert!(ensure_writable_output(&input, &output, false).is_ok());
}

#[test]
fn batch_duplicate_inputs_fail_upfront_with_clear_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let output = Command::new(pdfukei_bin())
        .current_dir(dir.path())
        .args(["dup.pdf", "dup.pdf"])
        .output()
        .expect("run pdfukei binary");
    assert!(
        !output.status.success(),
        "duplicate inputs must fail, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("uplicate input"),
        "reason must name the duplicate, got stderr: {stderr}"
    );
    // The usage error is raised before any processing, so no output may exist.
    assert!(
        !dir.path().join("dup_single.pdf").exists(),
        "no output file may be created for a usage error"
    );
}
