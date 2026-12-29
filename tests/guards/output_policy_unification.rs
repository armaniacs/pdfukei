//! Output-policy unification parity tests (PBI 2026-12-09-01).
//!
//! CLI-crate-side pins for the shared core policy. This guard lives in the
//! `pdfukei` CLI crate and does not reference the GUI crate implementation
//! (the GUI batch route is pinned in `gui/src-tauri/src/tests.rs`); it pins:
//! - [`pdfukei::output_policy::resolve_batch_output_path`] naming (default + `--output-dir`),
//! - [`pdfukei::output_policy::file_name_of`] display names,
//! - [`pdfukei::output_policy::ensure_writable_output`] overwrite guard,
//! - [`pdfukei::output_policy::build_split_options`] option assembly.
//!
//! Layer pin: [`pdfukei::splitter::split_pdf_file`] itself overwrites an
//! existing output without complaint (by design — the guard lives in the
//! caller). That is exactly the pre-fix GUI behavior (`process_batch` called
//! the splitter with no guard); the tests below pin the guarded behavior that
//! `process_batch` now enforces, with CLI-identical refusal reasons.

use std::collections::BTreeMap;
use std::path::Path;

use clap::Parser;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::cli::Cli;
use pdfukei::detector::DirectionMode;
use pdfukei::output_policy::{
    SplitSettings, build_split_options, ensure_writable_output, file_name_of,
    resolve_batch_output_path,
};
use pdfukei::splitter::{SplitOptions, split_pdf_file};

/// Single portrait page (400x600): always kept, never split.
fn build_single_portrait_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let ops = vec![
        Operation::new("g", vec![Object::Real(0.1)]),
        Operation::new(
            "re",
            vec![
                Object::Real(40.0),
                Object::Real(100.0),
                Object::Real(320.0),
                Object::Real(400.0),
            ],
        ),
        Operation::new("f", vec![]),
    ];
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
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
    buf
}

#[test]
fn core_batch_output_resolution_matches_gui_contract() {
    // Scenario 1: CLI `resolve_batch_output_path` and the GUI path (now the
    // same core function) return identical output sets for identical inputs.
    let input = Path::new("/tmp/books/vol01.pdf");
    assert_eq!(
        resolve_batch_output_path(input, None),
        Path::new("/tmp/books/vol01_single.pdf")
    );
    let out_dir = Path::new("/tmp/out");
    assert_eq!(
        resolve_batch_output_path(input, Some(out_dir)),
        out_dir.join("vol01_single.pdf")
    );
    // Bare filename resolves beside the working directory.
    assert_eq!(
        resolve_batch_output_path(Path::new("scan.pdf"), None),
        Path::new("scan_single.pdf")
    );
    assert_eq!(
        resolve_batch_output_path(Path::new("scan.pdf"), Some(out_dir)),
        out_dir.join("scan_single.pdf")
    );
}

#[test]
fn core_file_name_is_shared_by_cli_and_gui() {
    // `file_name_of` (core) replaces the removed GUI `display_file_name`
    // duplicate: identical inputs give identical display names.
    assert_eq!(file_name_of(Path::new("/tmp/books/vol01.pdf")), "vol01.pdf");
    assert_eq!(file_name_of(Path::new("scan.pdf")), "scan.pdf");
    assert_eq!(
        file_name_of(Path::new("/tmp/books/vol01_single.pdf")),
        "vol01_single.pdf"
    );
}

#[test]
fn cli_and_gui_split_options_construction_agree() {
    // `Cli::to_split_options` and the GUI `to_core` path both delegate to
    // `build_split_options`: same logical settings => same core options.
    let cli = Cli::parse_from(["pdfukei", "--direction", "ltr", "in.pdf"]);
    let from_cli = cli.to_split_options().unwrap();
    let from_core = build_split_options(SplitSettings {
        direction_mode: DirectionMode::Ltr,
        ratio: cli.ratio,
        overlap: cli.overlap,
        no_visual: cli.no_visual,
        gutter_threshold: cli.gutter_threshold,
        drop_blank_pages: cli.drop_blank,
        prune_dropped_pages: cli.prune_dropped_pages,
        redact_hidden: cli.redact_hidden,
        page_overrides: BTreeMap::new(),
    })
    .unwrap();
    assert_eq!(from_cli.rtl, from_core.rtl);
    assert_eq!(from_cli.direction_mode, from_core.direction_mode);

    let prune_cli = Cli::parse_from(["pdfukei", "--prune-dropped-pages", "in.pdf"]);
    assert!(prune_cli.to_split_options().unwrap().prune_dropped_pages);

    let redact_cli = Cli::parse_from(["pdfukei", "--redact-hidden", "--left-pages", "1", "in.pdf"]);
    let redact_opts = redact_cli.to_split_options().unwrap();
    assert!(redact_opts.redact_hidden);
    assert_eq!(
        redact_opts.page_overrides.get(&1),
        Some(&pdfukei::detector::PageOverride::ForceLeftOnly)
    );

    // `--rtl` shorthand resolves to Rtl through the shared constructor.
    let rtl_cli = Cli::parse_from(["pdfukei", "--rtl", "in.pdf"]);
    let rtl_opts = rtl_cli.to_split_options().unwrap();
    assert_eq!(rtl_opts.direction_mode, DirectionMode::Rtl);
    assert!(rtl_opts.rtl);
    assert_eq!(rtl_opts.resolved_direction_mode(), DirectionMode::Rtl);

    // Invalid values are rejected by the single shared validation.
    assert!(
        build_split_options(SplitSettings {
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.5,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: BTreeMap::new(),
        })
        .is_err()
    );
    assert!(
        build_split_options(SplitSettings {
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: [(0, pdfukei::detector::PageOverride::ForceKeep)]
                .into_iter()
                .collect(),
        })
        .is_err()
    );
    let _ = SplitOptions::default();
}

#[test]
fn splitter_overwrites_without_caller_guard_and_guard_refuses() {
    // Layer pin (pre-fix GUI behavior): the splitter overwrites silently, so
    // the caller-side guard is what protects existing files.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("vol01.pdf");
    std::fs::write(&input, build_single_portrait_pdf()).unwrap();
    let output = resolve_batch_output_path(&input, None);
    let opts = SplitOptions::default();

    split_pdf_file(&input, &output, &opts).unwrap();
    assert!(output.exists());
    // Second split without any guard succeeds: old GUI batch behavior.
    split_pdf_file(&input, &output, &opts).unwrap();

    // Scenario 2: with the shared guard (now wired into GUI `process_batch`),
    // the existing file is refused without `force`, allowed with it.
    let err = ensure_writable_output(&input, &output, false).expect_err("must refuse");
    assert!(
        format!("{err:#}").contains("--force"),
        "refusal must mention --force: {err:#}"
    );
    assert!(ensure_writable_output(&input, &output, true).is_ok());

    // Scenario 3: input==output is always refused, even with `force`.
    assert!(ensure_writable_output(&input, &input, false).is_err());
    assert!(ensure_writable_output(&input, &input, true).is_err());
}

#[test]
fn batch_guard_refusal_reasons_match_cli() {
    // The GUI batch path resolves then guards exactly like `run_batch`:
    // refusal reasons are CLI-identical strings surfaced via `{err:#}`.
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let input = dir.path().join("a.pdf");
    std::fs::write(&input, build_single_portrait_pdf()).unwrap();
    let output = resolve_batch_output_path(&input, Some(&out_dir));
    assert_eq!(output, out_dir.join("a_single.pdf"));

    // Fresh: passes.
    assert!(ensure_writable_output(&input, &output, false).is_ok());
    split_pdf_file(&input, &output, &SplitOptions::default()).unwrap();

    // Existing without force: refused with the CLI reason.
    let err = ensure_writable_output(&input, &output, false).expect_err("must refuse");
    let msg = format!("{err:#}");
    assert!(msg.contains("already exists"), "unexpected reason: {msg}");
    assert!(msg.contains("--force"), "unexpected reason: {msg}");
}
