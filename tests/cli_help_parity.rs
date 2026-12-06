//! CLI `--help` / README options parity guard.
//!
//! Replaces the former prose rule "update README.md and CHANGELOG.md when CLI
//! options change" with a deterministic test: every long CLI flag must be
//! documented in the README options table.

use std::path::PathBuf;

use clap::CommandFactory;
use pdfukei::cli::Cli;

fn readme_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md");
    std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("read {}", path.display()))
}

/// Collect every `--long-flag` from the clap command definition.
fn cli_long_flags() -> Vec<String> {
    let mut flags = Vec::new();
    for item in Cli::command().get_arguments() {
        if let Some(long) = item.get_long() {
            flags.push(format!("--{long}"));
        }
    }
    flags.sort();
    flags
}

#[test]
fn readme_documents_every_cli_flag() {
    let readme = readme_text();
    let flags = cli_long_flags();
    assert!(
        flags.len() >= 10,
        "expected at least 10 long CLI flags, got {flags:?}"
    );
    let mut missing = Vec::new();
    for flag in &flags {
        if !readme.contains(flag) {
            missing.push(flag.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "README.md options table is missing CLI flags: {missing:?}. Update the README options table when CLI flags change."
    );
}

#[test]
fn cli_flag_extraction_sanity() {
    // Negative-verification anchor: this test proves the extraction itself
    // sees the key flags, so a README regression cannot hide behind an
    // empty flag list.
    let flags = cli_long_flags();
    for expected in [
        "--ratio",
        "--overlap",
        "--gutter-threshold",
        "--no-visual",
        "--rtl",
        "--direction",
    ] {
        assert!(flags.iter().any(|f| f == expected), "missing {expected}");
    }
}
