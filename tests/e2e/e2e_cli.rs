use std::io::Write;
use std::process::Command;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::geometry::{PdfRect, Rotation};
use pdfukei::splitter::{read_page_effective_box, read_page_rotation};

fn pdfukei_bin() -> &'static str {
    env!("CARGO_BIN_EXE_pdfukei")
}

fn push_gray_rect(ops: &mut Vec<Operation>, gray: f32, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Operation::new("g", vec![Object::Real(f64::from(gray))]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(f64::from(x)),
            Object::Real(f64::from(y)),
            Object::Real(f64::from(w)),
            Object::Real(f64::from(h)),
        ],
    ));
    ops.push(Operation::new("f", vec![]));
}

/// Generate a 3-page mixed PDF for CLI E2E testing:
/// - Page 1: Portrait single page (400x600) -> KEEP
/// - Page 2: Landscape spread with gutter shadow (1000x600) -> SPLIT
/// - Page 3: Landscape figure crossing center (1000x600) -> KEEP (SPLIT with --no-visual)
fn build_e2e_sample_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();

    let mut add_page = |w: i64, h: i64, ops: Vec<Operation>| {
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    // Page 1: Portrait
    {
        let mut ops = Vec::new();
        push_gray_rect(&mut ops, 0.1, 40.0, 100.0, 320.0, 400.0);
        add_page(400, 600, ops);
    }

    // Page 2: Landscape spread with uniform gutter shadow
    {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = 90.0 + (row as f32) * 52.0;
            push_gray_rect(&mut ops, 0.1, 50.0, y, 380.0, 22.0);
            push_gray_rect(&mut ops, 0.1, 570.0, y, 380.0, 22.0);
        }
        push_gray_rect(&mut ops, 0.72, 480.0, 0.0, 40.0, 600.0);
        add_page(1000, 600, ops);
    }

    // Page 3: Landscape figure crossing center
    {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = 90.0 + (row as f32) * 52.0;
            push_gray_rect(&mut ops, 0.05, 80.0, y, 840.0, 22.0);
        }
        add_page(1000, 600, ops);
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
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

fn assert_rect_approx(actual: PdfRect, expected: PdfRect) {
    let eps = 1e-2;
    assert!(
        (actual.x0 - expected.x0).abs() < eps
            && (actual.y0 - expected.y0).abs() < eps
            && (actual.x1 - expected.x1).abs() < eps
            && (actual.y1 - expected.y1).abs() < eps,
        "rect mismatch: actual={actual:?}, expected={expected:?}"
    );
}

#[test]
fn e2e_cli_default_output_and_logs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let expected_output = dir.path().join("sample_single.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .arg(&input)
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(expected_output.exists(), "default output PDF should exist");

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("SPLIT"),
        "stdout should report SPLIT: {stdout}"
    );
    assert!(
        stdout.contains("KEEP"),
        "stdout should report KEEP: {stdout}"
    );
    assert!(stdout.contains("3 input page(s) -> 4 output page(s)"));

    let doc = Document::load(&expected_output).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 4);
    assert_rect_approx(
        read_page_effective_box(&doc, pages[1]).unwrap(),
        PdfRect::new(0.0, 0.0, 500.0, 600.0),
    );
    assert_rect_approx(
        read_page_effective_box(&doc, pages[2]).unwrap(),
        PdfRect::new(500.0, 0.0, 1000.0, 600.0),
    );
}

#[test]
fn e2e_cli_rtl_overlap_and_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("manga.pdf");
    let output = dir.path().join("out_rtl.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--rtl",
            "--overlap",
            "0.02",
            "-q",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(out.status.success());
    assert!(
        out.stdout.is_empty(),
        "quiet mode must suppress stdout, got: {}",
        String::from_utf8_lossy(&out.stdout)
    );

    let doc = Document::load(&output).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 4);
    // Right page first with 2% overlap (20pt), then left page
    assert_rect_approx(
        read_page_effective_box(&doc, pages[1]).unwrap(),
        PdfRect::new(480.0, 0.0, 1000.0, 600.0),
    );
    assert_rect_approx(
        read_page_effective_box(&doc, pages[2]).unwrap(),
        PdfRect::new(0.0, 0.0, 520.0, 600.0),
    );
}

#[test]
fn e2e_cli_no_visual_splits_all_landscape_pages() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("wide.pdf");
    let output = dir.path().join("wide_out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--no-visual",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(out.status.success());
    let doc = Document::load(&output).unwrap();
    // Page 1 kept, Pages 2 and 3 split -> 1 + 2 + 2 = 5 pages
    assert_eq!(doc.get_pages().len(), 5);
}

#[test]
fn e2e_cli_dry_run_text_inspects_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", input.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !dir.path().join("sample_single.pdf").exists(),
        "dry run must not create an output PDF"
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("SPLIT"), "dry run should report SPLIT");
    assert!(stdout.contains("KEEP"), "dry run should report KEEP");
}

#[test]
fn e2e_cli_dry_run_json_outputs_machine_readable_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", "--format", "json", input.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !dir.path().join("sample_single.pdf").exists(),
        "dry run must not create an output PDF"
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("dry-run output must be valid JSON");

    assert_eq!(v["input_pages"], 3);
    assert_eq!(v["output_pages"], 4);
    assert_eq!(v["split_count"], 1);
    assert_eq!(v["effective_rtl"], false);

    let pages = v["pages"].as_array().expect("pages must be an array");
    assert_eq!(pages.len(), 3);
    for page in pages {
        for key in [
            "page_number",
            "display_width",
            "display_height",
            "aspect_ratio",
            "rotation_degrees",
            "should_split",
            "auto_should_split",
            "action",
            "auto_action",
            "whole_page_blank",
            "left_half_blank",
            "right_half_blank",
            "manual_override",
            "reason_code",
            "reason_text",
        ] {
            assert!(
                page.get(key).is_some(),
                "page entry must contain `{key}`: {page}"
            );
        }
    }
    assert_eq!(pages[1]["action"], "split");
    assert_eq!(pages[1]["auto_action"], "split");
    assert_eq!(pages[1]["reason_code"], "split_gutter");
    assert!(pages[1]["manual_override"].is_null());
}

#[test]
fn e2e_cli_single_and_batch_dry_run_produce_identical_inspection() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.pdf");
    let second = dir.path().join("second.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&first, &raw).unwrap();
    std::fs::write(&second, &raw).unwrap();

    let single = Command::new(pdfukei_bin())
        .args(["--dry-run", "--format", "json", first.to_str().unwrap()])
        .output()
        .expect("run single dry-run");
    assert!(
        single.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&single.stderr)
    );
    let single_json: serde_json::Value =
        serde_json::from_slice(&single.stdout).expect("single dry-run JSON");

    let batch = Command::new(pdfukei_bin())
        .args([
            "--dry-run",
            "--format",
            "json",
            first.to_str().unwrap(),
            second.to_str().unwrap(),
        ])
        .output()
        .expect("run batch dry-run");
    assert!(
        batch.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&batch.stderr)
    );
    let batch_json: serde_json::Value =
        serde_json::from_slice(&batch.stdout).expect("batch dry-run JSON");
    assert_eq!(single_json, batch_json["results"][0]["inspection"]);
}

#[test]
fn e2e_cli_dry_run_rejects_invalid_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", "--ratio", "0", input.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");

    assert!(!out.status.success());
    assert!(
        !dir.path().join("sample_single.pdf").exists(),
        "failed dry run must not create an output PDF"
    );
}

#[test]
fn e2e_cli_left_right_pages_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("halves.pdf");
    let output = dir.path().join("halves_out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    // Page 2 normally splits -> keep left half only; Page 3 normally kept -> keep right half only.
    let out = Command::new(pdfukei_bin())
        .args([
            "--left-pages",
            "2",
            "--right-pages",
            "3",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let doc = Document::load(&output).unwrap();
    let mut widths: Vec<i64> = doc
        .get_pages()
        .into_values()
        .map(|id| {
            let b = read_page_effective_box(&doc, id).unwrap();
            (b.width().round()) as i64
        })
        .collect();
    widths.sort();
    // Page 1 portrait (400), page 2 left half (500), page 3 right half (500).
    assert_eq!(widths, vec![400, 500, 500]);
}

#[test]
fn e2e_cli_left_right_pages_reject_conflicts_and_zero() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("halves.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    for args in [
        vec!["--keep-pages", "2", "--left-pages", "2"],
        vec!["--split-pages", "3", "--right-pages", "3"],
        vec!["--left-pages", "0"],
        vec!["--right-pages", "0"],
    ] {
        let out = Command::new(pdfukei_bin())
            .args(
                args.iter().map(|s| s.to_string()).chain(
                    ["-o", dir.path().join("out.pdf").to_str().unwrap()]
                        .into_iter()
                        .map(str::to_string),
                ),
            )
            .arg(&input)
            .output()
            .expect("run pdfukei binary");
        assert!(
            !out.status.success(),
            "conflicting/zero page override must fail: {args:?}"
        );
    }
    assert!(
        !dir.path().join("out.pdf").exists(),
        "failed run must not create an output PDF"
    );
}

/// - Page 1: A3 portrait top/bottom spread (blank top, horizontal fold shadow, text bottom)
/// - Page 2: A4 portrait single page with text
/// - Page 3: A3 landscape left/right spread with a vertical gutter shadow
fn build_mixed_axis_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    let mut add_page = |w: i64, h: i64, ops: Vec<Operation>| {
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    {
        let mut ops = Vec::new();
        push_gray_rect(&mut ops, 0.72, 0.0, 575.0, 842.0, 40.0);
        for row in 0..8 {
            push_gray_rect(&mut ops, 0.1, 60.0, 60.0 + row as f32 * 62.0, 720.0, 24.0);
        }
        add_page(842, 1191, ops);
    }
    {
        let mut ops = Vec::new();
        for row in 0..10 {
            push_gray_rect(&mut ops, 0.1, 50.0, 60.0 + row as f32 * 70.0, 495.0, 26.0);
        }
        add_page(595, 842, ops);
    }
    {
        let mut ops = Vec::new();
        for row in 0..10 {
            let y = 60.0 + row as f32 * 70.0;
            push_gray_rect(&mut ops, 0.1, 60.0, y, 480.0, 26.0);
            push_gray_rect(&mut ops, 0.1, 650.0, y, 480.0, 26.0);
        }
        push_gray_rect(&mut ops, 0.72, 575.0, 0.0, 40.0, 842.0);
        add_page(1191, 842, ops);
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

fn dry_run_actions(extra: &[&str], input: &std::path::Path) -> Vec<String> {
    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", "--format", "json"])
        .args(extra)
        .arg(input)
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["action"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn e2e_cli_split_axis_auto_detects_only_the_top_bottom_spread() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    std::fs::write(&input, build_mixed_axis_pdf()).unwrap();

    assert_eq!(
        dry_run_actions(&["--drop-blank"], &input),
        ["bottom", "keep", "split"]
    );
    assert_eq!(dry_run_actions(&[], &input), ["split_tb", "keep", "split"]);
    // Left/right only: the tall page is never auto-detected.
    assert_eq!(
        dry_run_actions(&["--split-axis", "lr"], &input),
        ["keep", "keep", "split"]
    );
    // Without the visual check, auto never splits tall pages.
    assert_eq!(
        dry_run_actions(&["--no-visual"], &input),
        ["keep", "keep", "split"]
    );
}

#[test]
fn e2e_cli_split_axis_tb_detects_a4_portrait_two_up() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    std::fs::write(&input, build_mixed_axis_pdf()).unwrap();

    let actions = dry_run_actions(&["--split-axis", "tb", "--no-visual"], &input);
    assert_eq!(actions, ["split_tb", "split_tb", "split_tb"]);
}

#[test]
fn e2e_cli_auto_detected_bottom_only_keeps_bottom_crop_box() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    let output = dir.path().join("mixed_out.pdf");
    std::fs::write(&input, build_mixed_axis_pdf()).unwrap();
    let out = Command::new(pdfukei_bin())
        .args(["--drop-blank", "-o", output.to_str().unwrap()])
        .arg(&input)
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let boxes = output_boxes(&output);
    assert_eq!(boxes.len(), 4);
    assert_rect_approx(boxes[0], PdfRect::new(0.0, 0.0, 842.0, 595.5));
}

fn output_boxes(path: &std::path::Path) -> Vec<PdfRect> {
    let doc = Document::load(path).unwrap();
    doc.get_pages()
        .into_values()
        .map(|id| read_page_effective_box(&doc, id).unwrap())
        .collect()
}

#[test]
fn e2e_cli_split_tb_pages_orders_and_overlaps() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("tb.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    // Page 1 is a 400x600 portrait page; overlap 0.02 of 600pt is 12pt.
    for (order, first, second) in [
        (
            None,
            PdfRect::new(0.0, 288.0, 400.0, 600.0),
            PdfRect::new(0.0, 0.0, 400.0, 312.0),
        ),
        (
            Some("btt"),
            PdfRect::new(0.0, 0.0, 400.0, 312.0),
            PdfRect::new(0.0, 288.0, 400.0, 600.0),
        ),
    ] {
        let output = dir.path().join("tb_out.pdf");
        let mut cmd = Command::new(pdfukei_bin());
        cmd.args(["--split-tb-pages", "1", "--overlap", "0.02", "--force"]);
        if let Some(order) = order {
            cmd.args(["--vertical-order", order]);
        }
        let out = cmd
            .args(["-o", output.to_str().unwrap(), input.to_str().unwrap()])
            .output()
            .expect("run pdfukei binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let boxes = output_boxes(&output);
        // Page 1 -> 2 (forced), page 2 -> 2 (auto spread), page 3 -> 1 (figure).
        assert_eq!(boxes.len(), 5);
        assert_rect_approx(boxes[0], first);
        assert_rect_approx(boxes[1], second);
    }
}

#[test]
fn e2e_cli_top_bottom_pages_dry_run_json_reports_axis() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("tb.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--dry-run",
            "--format",
            "json",
            "--bottom-pages",
            "1",
            "--top-pages",
            "3",
            "--split-tb-pages",
            "2",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let pages = v["pages"].as_array().unwrap();
    assert_eq!(pages[0]["action"], "bottom");
    assert_eq!(pages[0]["split_axis"], "tb");
    assert_eq!(pages[1]["action"], "split_tb");
    assert_eq!(pages[1]["split_axis"], "tb");
    assert_eq!(pages[2]["action"], "top");
    assert_eq!(v["split_count"], 1);
    assert_eq!(v["output_pages"], 4);
}

#[test]
fn e2e_cli_top_bottom_pages_reject_conflicts_and_zero() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("tb.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    for args in [
        vec!["--split-pages", "2", "--split-tb-pages", "2"],
        vec!["--left-pages", "2", "--top-pages", "2"],
        vec!["--top-pages", "2", "--bottom-pages", "2"],
        vec!["--split-tb-pages", "0"],
        vec!["--top-pages", "0"],
        vec!["--bottom-pages", "0"],
    ] {
        let out = Command::new(pdfukei_bin())
            .args(args.iter().copied())
            .args(["-o", dir.path().join("out.pdf").to_str().unwrap()])
            .arg(&input)
            .output()
            .expect("run pdfukei binary");
        assert!(
            !out.status.success(),
            "conflicting/zero page override must fail: {args:?}"
        );
    }
    assert!(!dir.path().join("out.pdf").exists());
}

#[test]
fn e2e_cli_refuses_to_overwrite_existing_output_without_force() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let output = dir.path().join("out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let first = Command::new(pdfukei_bin())
        .args(["-o", output.to_str().unwrap(), input.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");
    assert!(first.status.success());
    let before = std::fs::read(&output).unwrap();

    let second = Command::new(pdfukei_bin())
        .args(["-o", output.to_str().unwrap(), input.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");
    assert!(!second.status.success());
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("--force"),
        "refusal must mention --force: {stderr}"
    );
    assert_eq!(
        std::fs::read(&output).unwrap(),
        before,
        "existing output must stay byte-identical"
    );
}

#[test]
fn e2e_cli_force_overwrites_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let output = dir.path().join("out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    for extra in [Vec::<String>::new(), vec!["--force".to_string()]] {
        let mut args: Vec<String> = vec!["-o".to_string(), output.to_str().unwrap().to_string()];
        args.extend(extra);
        args.push(input.to_str().unwrap().to_string());
        let out = Command::new(pdfukei_bin())
            .args(&args)
            .output()
            .expect("run pdfukei binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn e2e_cli_refuses_same_input_and_output_path() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    for extra in [Vec::<String>::new(), vec!["--force".to_string()]] {
        let mut args: Vec<String> = vec!["-o".to_string(), input.to_str().unwrap().to_string()];
        args.extend(extra.iter().cloned());
        args.push(input.to_str().unwrap().to_string());
        let out = Command::new(pdfukei_bin())
            .args(&args)
            .output()
            .expect("run pdfukei binary");
        assert!(
            !out.status.success(),
            "input==output must always be refused: {extra:?}"
        );
    }
}

#[test]
fn e2e_cli_batch_processes_multiple_files_to_output_dir() {
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let input_a = dir.path().join("a.pdf");
    let input_b = dir.path().join("b.pdf");
    std::fs::write(&input_a, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&input_b, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--format",
            "json",
            "--output-dir",
            out_dir.to_str().unwrap(),
            input_a.to_str().unwrap(),
            input_b.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out_dir.join("a_single.pdf").exists());
    assert!(out_dir.join("b_single.pdf").exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("batch output must be valid JSON");
    assert_eq!(v["total_files"], 2);
    assert_eq!(v["succeeded"], 2);
    assert_eq!(v["failed"], 0);
    let results = v["results"].as_array().expect("results must be an array");
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r["ok"] == true));
}

#[test]
fn e2e_cli_batch_continues_past_broken_file() {
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let good = dir.path().join("good.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--format",
            "json",
            "--output-dir",
            out_dir.to_str().unwrap(),
            good.to_str().unwrap(),
            broken.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        !out.status.success(),
        "batch with a failure must exit non-zero"
    );
    assert!(out_dir.join("good_single.pdf").exists());

    let stdout = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("batch output must be valid JSON");
    assert_eq!(v["succeeded"], 1);
    assert_eq!(v["failed"], 1);
    let results = v["results"].as_array().expect("results must be an array");
    assert_eq!(results.len(), 2);
    assert!(
        results
            .iter()
            .any(|r| r["ok"] == false && !r["error"].as_str().unwrap_or_default().is_empty())
    );
}

#[test]
fn e2e_cli_batch_dry_run_text_continues_past_broken_file_silently() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
    ]);

    assert!(
        !ok,
        "batch dry-run with a failure must exit non-zero: {}",
        String::from_utf8_lossy(&stderr)
    );
    let stdout = String::from_utf8_lossy(&stdout);
    // The good file is still inspected and the summary counts the failure.
    assert!(
        stdout.contains("good.pdf: inspect ok =="),
        "subsequent file must still be inspected: {stdout}"
    );
    assert!(
        stdout.contains("Batch: 1/2 succeeded, 1 failed"),
        "summary must count the dry-run failure: {stdout}"
    );
    // Dry-run failures print no Text output at all (report.rs:139 contract):
    // the broken file gets neither an inspect header nor a Failed: line.
    assert!(!stdout.contains("broken.pdf"), "stdout: {stdout}");
    let stderr_str = String::from_utf8_lossy(&stderr);
    assert!(!stderr_str.contains("broken.pdf"), "stderr: {stderr_str}");
    assert_eq!(
        stderr_str, "Error: batch finished with 1 failure(s) out of 2\n",
        "stderr must carry only the batch error, no per-file Failed: line"
    );
}

#[test]
fn e2e_cli_batch_dry_run_json_records_broken_file_and_continues() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        "--format",
        "json",
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
    ]);

    assert!(!ok, "batch dry-run with a failure must exit non-zero");
    let v: serde_json::Value =
        serde_json::from_slice(&stdout).expect("batch dry-run output must be valid JSON");
    assert_eq!(v["total_files"], 2);
    assert_eq!(v["succeeded"], 1);
    assert_eq!(v["failed"], 1);
    let results = v["results"].as_array().expect("results must be an array");
    assert_eq!(results.len(), 2);
    // The good file still carries its full inspection entry.
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[0]["file_name"], "good.pdf");
    assert!(results[0]["inspection"].is_object());
    // The broken file uses the shared per-file failure shape
    // (batch_error_json), same as real-run failures.
    assert_eq!(results[1]["ok"], false);
    assert_eq!(results[1]["file_name"], "broken.pdf");
    assert_eq!(results[1]["output"], serde_json::Value::Null);
    assert!(
        !results[1]["error"].as_str().unwrap_or_default().is_empty(),
        "failure entry must carry the error: {}",
        results[1]["error"]
    );
    // Panic-0 contract: a parse failure is not a contained panic, so the
    // summary omits the `panicked` key and the entry carries no
    // `panic_location` (docs/cli.html#json-output).
    assert!(
        v.get("panicked").is_none(),
        "a batch without contained panics must omit the panicked key: {v}"
    );
    assert!(
        results[1].get("panic_location").is_none(),
        "a regular failure must not carry a panic_location: {}",
        results[1]
    );
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "Error: batch finished with 1 failure(s) out of 2\n",
        "stderr must carry only the batch error"
    );
}

// ---------------------------------------------------------------------------
// Print-time panic boundary (PBI 24).
//
// The panic containment wraps only the per-file untrusted-input processing —
// never report rendering or printing. A stdout reader that exits first
// (`pdfukei … | head -1`) makes the report print fail with EPIPE (Rust ignores
// SIGPIPE, so the broken pipe surfaces as a write error and `println!`
// panics). The documented contract: that panic unwinds as a raw panic and the
// process exits with code 101, identically on the single and batch paths. It
// must NOT be converted into the contained analysis error
// "unexpected panic while processing", which would mislabel a user-initiated
// output close as a malformed-PDF failure.
//
// The reader is closed before the child is spawned (`std::io::pipe` with the
// receiving end dropped), so the first stdout write fails with a broken pipe
// deterministically — no dependence on the 64 KiB pipe buffer or on output
// size.
// ---------------------------------------------------------------------------

/// Run the CLI with a stdout whose reader is already gone: the first stdout
/// write fails with a broken pipe deterministically. Returns the exit status
/// and the captured stderr.
fn run_cli_with_closed_stdout(args: &[&str]) -> (std::process::ExitStatus, String) {
    use std::process::Stdio;

    let (_reader, writer) = std::io::pipe().expect("create stdout pipe");
    drop(_reader); // the reader exits before the child writes: EPIPE is certain

    let child = Command::new(pdfukei_bin())
        .args(args)
        .stdout(Stdio::from(writer))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pdfukei binary");
    // `child.stdout` is None (the writer was moved into Stdio), so
    // `wait_with_output` only drains the captured stderr and waits.
    let output = child.wait_with_output().expect("wait for pdfukei binary");
    (
        output.status,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn assert_print_panic_contract(code: i32, stderr: &str) {
    assert_eq!(
        code, 101,
        "a print panic must stay a raw panic (exit 101): {stderr}"
    );
    // The raw panic comes from `println!` itself; this wording is
    // platform-neutral (the OS error wording after the colon is not).
    assert!(
        stderr.contains("failed printing to stdout"),
        "the raw print panic must be visible on stderr: {stderr}"
    );
    assert!(
        !stderr.contains("unexpected panic while processing"),
        "a closed stdout must not be misreported as an analysis panic: {stderr}"
    );
}

#[test]
fn e2e_cli_single_closed_stdout_print_panic_is_raw_exit_101_without_false_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let output = dir.path().join("sample_single.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (status, stderr) = run_cli_with_closed_stdout(&[input.to_str().unwrap()]);

    let code = status
        .code()
        .expect("pdfukei must exit normally, not by signal");
    assert_print_panic_contract(code, &stderr);
    // The split itself completed; only the report print failed.
    assert!(
        output.exists(),
        "output PDF must exist despite the print panic"
    );
}

#[test]
fn e2e_cli_batch_closed_stdout_print_panic_is_raw_exit_101_without_false_report() {
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let good = dir.path().join("good.pdf");
    let second = dir.path().join("second.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&second, build_e2e_sample_pdf()).unwrap();

    let (status, stderr) = run_cli_with_closed_stdout(&[
        "--output-dir",
        out_dir.to_str().unwrap(),
        good.to_str().unwrap(),
        second.to_str().unwrap(),
    ]);

    let code = status
        .code()
        .expect("pdfukei must exit normally, not by signal");
    assert_print_panic_contract(code, &stderr);
    // File 1 was fully processed before its report print hit EPIPE; the
    // unwinding print panic aborts the batch loop, so file 2 never runs.
    assert!(
        out_dir.join("good_single.pdf").exists(),
        "file 1's output PDF must exist despite the print panic"
    );
    assert!(
        !out_dir.join("second_single.pdf").exists(),
        "the print panic must abort the batch loop before file 2 is processed"
    );
}

#[test]
fn e2e_cli_single_json_closed_stdout_print_panic_is_raw_exit_101_without_false_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (status, stderr) =
        run_cli_with_closed_stdout(&["--format", "json", input.to_str().unwrap()]);

    let code = status
        .code()
        .expect("pdfukei must exit normally, not by signal");
    // JSON goes through its own print site (`RenderedReport::Json` →
    // `println!`) and must follow the same print-panic contract.
    assert_print_panic_contract(code, &stderr);
}

#[test]
fn e2e_cli_batch_rejects_single_output_with_multiple_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let input_a = dir.path().join("a.pdf");
    let input_b = dir.path().join("b.pdf");
    std::fs::write(&input_a, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&input_b, build_e2e_sample_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "-o",
            dir.path().join("out.pdf").to_str().unwrap(),
            input_a.to_str().unwrap(),
            input_b.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(!out.status.success());
    assert!(
        !dir.path().join("out.pdf").exists(),
        "rejected batch must not create an output PDF"
    );
}

#[test]
fn e2e_cli_rejects_invalid_arguments_and_missing_input() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nonexistent.pdf");

    let out_missing = Command::new(pdfukei_bin())
        .arg(&missing)
        .output()
        .expect("run pdfukei binary");
    assert!(!out_missing.status.success());
    assert!(!out_missing.stderr.is_empty());

    let out_bad_overlap = Command::new(pdfukei_bin())
        .args(["--overlap", "0.5", missing.to_str().unwrap()])
        .output()
        .expect("run pdfukei binary");
    assert!(!out_bad_overlap.status.success());
    assert!(
        String::from_utf8_lossy(&out_bad_overlap.stderr).contains("--overlap"),
        "stderr should mention --overlap"
    );
}

#[test]
fn e2e_cli_keep_pages_and_split_pages_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("exam.pdf");
    let output = dir.path().join("exam_out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    // Page 2 is normally split -> force keep; Page 3 is normally kept -> force split
    let out = Command::new(pdfukei_bin())
        .args([
            "--keep-pages",
            "2",
            "--split-pages",
            "3",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = Document::load(&output).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 4);
    // Page 2 kept whole
    assert_rect_approx(
        read_page_effective_box(&doc, pages[1]).unwrap(),
        PdfRect::new(0.0, 0.0, 1000.0, 600.0),
    );
    // Page 3 split
    assert_rect_approx(
        read_page_effective_box(&doc, pages[2]).unwrap(),
        PdfRect::new(0.0, 0.0, 500.0, 600.0),
    );
}

#[test]
fn e2e_cli_drop_pages_removes_specified_page() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("drop_in.pdf");
    let output = dir.path().join("drop_out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    // Sample PDF: P1 keep, P2 split (2p), P3 keep -> normally 4p; dropping P1 gives 3p
    let out = Command::new(pdfukei_bin())
        .args([
            "--drop-pages",
            "1",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = Document::load(&output).unwrap();
    assert_eq!(doc.get_pages().len(), 3);
}

fn build_two_page_marker_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for marker in ["P1_DROPPED_MARKER", "P2_KEPT_MARKER"] {
        let content_id = doc.add_object(Stream::new(dictionary! {}, marker.as_bytes().to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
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
fn e2e_cli_prune_dropped_pages_removes_dropped_page_data() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("markers.pdf");
    std::fs::write(&input, build_two_page_marker_pdf()).unwrap();
    let output = dir.path().join("pruned.pdf");

    let out = Command::new(pdfukei_bin())
        .args([
            "--drop-pages",
            "1",
            "--prune-dropped-pages",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let saved = std::fs::read(&output).unwrap();
    let has = |needle: &[u8]| saved.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"P1_DROPPED_MARKER"), "dropped page data must be gone");
    assert!(has(b"P2_KEPT_MARKER"), "kept page data must remain");
    let doc = Document::load(&output).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
}

fn decompressed_page_stream(doc: &Document, page_id: lopdf::ObjectId) -> Vec<u8> {
    let cid = doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_object(cid)
        .unwrap()
        .as_stream()
        .unwrap()
        .decompressed_content()
        .unwrap()
}

fn push_spread_rows(ops: &mut Vec<Operation>, gutter_x0: f32, gutter_x1: f32) {
    // Paint horizontal row bars on left/right halves while keeping [gutter_x0..gutter_x1] white.
    for row in 0..8 {
        let y = 80.0 + (row as f32) * 56.0;
        for bx in 0..10 {
            let lx = 50.0 + (bx as f32) * 40.0;
            if lx + 24.0 <= gutter_x0 {
                push_gray_rect(ops, 0.1, lx, y, 24.0, 22.0);
            }
            let rx = gutter_x1 + 8.0 + (bx as f32) * 40.0;
            if rx + 24.0 <= 960.0 {
                push_gray_rect(ops, 0.1, rx, y, 24.0, 22.0);
            }
        }
    }
}

fn build_sideways_mixed_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for rot in [0i64, 90, 0] {
        let mut ops = Vec::new();
        push_spread_rows(&mut ops, 480.0, 520.0);
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
            "Rotate" => rot,
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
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
fn e2e_cli_auto_rotate_aligns_sideways_page_and_splits() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sideways.pdf");
    let output = dir.path().join("sideways_out.pdf");
    let input_bytes = build_sideways_mixed_pdf();
    let input_doc = Document::load_mem(&input_bytes).unwrap();
    let orig_page2_stream =
        decompressed_page_stream(&input_doc, *input_doc.get_pages().values().nth(1).unwrap());
    std::fs::write(&input, input_bytes).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--auto-rotate",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out_doc = Document::load(&output).unwrap();
    let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(out_pages.len(), 6);
    assert_eq!(
        read_page_rotation(&out_doc, out_pages[2]).unwrap(),
        Rotation::Deg0
    );
    assert_eq!(
        read_page_rotation(&out_doc, out_pages[3]).unwrap(),
        Rotation::Deg0
    );
    // Page 2 halves retain the exact original content stream (no recompression).
    assert_eq!(
        decompressed_page_stream(&out_doc, out_pages[2]),
        orig_page2_stream
    );
    assert_eq!(
        decompressed_page_stream(&out_doc, out_pages[3]),
        orig_page2_stream
    );
}

#[test]
fn e2e_cli_rotate_pages_and_adaptive_gutter() {
    // 1000x600 /Rotate 0; after +180 rotation, user-space x=[522..538] maps to
    // visual left-offset 0.47 (while fixed 0.50 = x=500 is covered by ink).
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut ops = Vec::new();
    for row in 0..8 {
        let y = 80.0 + (row as f32) * 56.0;
        // Left of shifted gutter in user space (visual right side after 180): x=60..518 (covers x=500!)
        push_gray_rect(&mut ops, 0.1, 60.0, y, 458.0, 22.0);
        // Right of shifted gutter in user space (visual left side after 180): x=542..940
        push_gray_rect(&mut ops, 0.1, 542.0, y, 398.0, 22.0);
    }
    let bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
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

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("shifted_180.pdf");
    let output = dir.path().join("shifted_180_out.pdf");
    std::fs::write(&input, buf).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--rotate-pages",
            "1:180",
            "--adaptive-gutter",
            "--direction",
            "ltr",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out_doc = Document::load(&output).unwrap();
    let pages: Vec<_> = out_doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(
        read_page_rotation(&out_doc, pages[0]).unwrap(),
        Rotation::Deg180
    );
    assert_eq!(
        read_page_rotation(&out_doc, pages[1]).unwrap(),
        Rotation::Deg180
    );

    // Visual left page under Deg180 is user-space [cut..1000] where cut is inside [522..538] (~530 -> width ~470).
    let vis_left = read_page_effective_box(&out_doc, pages[0]).unwrap();
    let vis_right = read_page_effective_box(&out_doc, pages[1]).unwrap();
    assert!(
        (522.0..=538.0).contains(&vis_left.x0) && (vis_left.width() - 470.0).abs() <= 10.0,
        "expected split inside shifted gutter [522..538], got left={vis_left:?}, right={vis_right:?}"
    );
}

#[test]
fn e2e_cli_rotate_pages_rejects_invalid_specs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.pdf");
    let orig_bytes = build_e2e_sample_pdf();
    std::fs::write(&input, &orig_bytes).unwrap();

    for (idx, bad_spec) in ["0:90", "1:45", "1:90,1:180"].iter().enumerate() {
        let output = dir.path().join(format!("rejected_{idx}.pdf"));
        let out = Command::new(pdfukei_bin())
            .args([
                "--rotate-pages",
                bad_spec,
                "-o",
                output.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei binary");
        assert!(
            !out.status.success(),
            "spec `{bad_spec}` must fail, got success"
        );
        assert!(
            !output.exists(),
            "failed spec `{bad_spec}` must not create output file"
        );
    }
    assert_eq!(
        std::fs::read(&input).unwrap(),
        orig_bytes,
        "input PDF must remain untouched"
    );
}

fn build_clean_e2e_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    // Page 1: 580x820 portrait with 8px black U-border and centered content.
    let mut ops1 = Vec::new();
    push_gray_rect(&mut ops1, 0.0, 0.0, 812.0, 580.0, 8.0);
    push_gray_rect(&mut ops1, 0.0, 0.0, 0.0, 580.0, 8.0);
    push_gray_rect(&mut ops1, 0.0, 572.0, 0.0, 8.0, 820.0);
    for row in 0..14 {
        let y = 120.0 + (row as f32) * 40.0;
        push_gray_rect(&mut ops1, 0.1, 80.0, y, 400.0, 14.0);
    }
    let c1 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops1 }.encode().unwrap(),
    ));
    let p1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 580.into(), 820.into()],
        "Contents" => c1,
        "Resources" => dictionary! {},
    });

    // Page 2: 600x842 portrait with /Annots (must be skipped safely when --clean runs).
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Highlight",
        "Rect" => vec![50.into(), 50.into(), 200.into(), 80.into()],
    });
    let mut ops2 = Vec::new();
    push_gray_rect(&mut ops2, 0.1, 80.0, 120.0, 440.0, 560.0);
    let c2 = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops2 }.encode().unwrap(),
    ));
    let p2 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 842.into()],
        "Contents" => c2,
        "Resources" => dictionary! {},
        "Annots" => vec![Object::Reference(annot_id)],
    });

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
            "Count" => 2,
        }),
    );
    let cid = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cid);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn e2e_cli_clean_dry_run_json_and_lossless_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("clean_in.pdf");
    std::fs::write(&input, build_clean_e2e_pdf()).unwrap();

    // Without --clean, JSON must NOT contain a top-level `clean` key.
    let bare = Command::new(pdfukei_bin())
        .args(["--dry-run", "--format", "json", input.to_str().unwrap()])
        .output()
        .expect("run bare dry-run");
    assert!(bare.status.success());
    let bare_json: serde_json::Value = serde_json::from_slice(&bare.stdout).unwrap();
    assert!(bare_json.get("clean").is_none());

    // With --clean, JSON exposes `clean` with per-page box and `/Annots` skip reason.
    let dry_clean = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run clean dry-run");
    assert!(
        dry_clean.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry_clean.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&dry_clean.stdout).unwrap();
    assert_eq!(json["clean"]["layer1_enabled"], true);
    assert_eq!(json["clean"]["layer2_enabled"], false);
    assert_eq!(
        json["clean"]["pages"][0]["skipped_reason"],
        serde_json::Value::Null
    );
    assert!(json["clean"]["pages"][0]["content_box"].is_array());
    assert_eq!(json["clean"]["pages"][1]["skipped_reason"], "annotations");

    // Real execution unifies Page 1 to A4 while preserving /Annots on Page 2.
    let output = dir.path().join("clean_out.pdf");
    let real = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--margin-mode",
            "a4",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run real clean");
    assert!(
        real.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&real.stderr)
    );
    let doc = Document::load(&output).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    assert_rect_approx(
        read_page_effective_box(&doc, pages[0]).unwrap(),
        PdfRect::new(0.0, 0.0, 595.0, 842.0),
    );
    assert_eq!(read_page_rotation(&doc, pages[0]).unwrap(), Rotation::Deg0);
    assert!(doc.get_dictionary(pages[1]).unwrap().has(b"Annots"));
}

#[test]
fn e2e_cli_content_box_and_no_clean_pages_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("override_in.pdf");
    std::fs::write(&input, build_clean_e2e_pdf()).unwrap();

    let dry = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--content-box",
            "1:0.1,0.15,0.9,0.85;2:0.05,0.05,0.95,0.95",
            "--no-clean-pages",
            "1",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run override dry-run");
    assert!(dry.status.success());
    let json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(json["clean"]["pages"][0]["skipped_reason"], "user_override");
    assert_eq!(json["clean"]["pages"][1]["skipped_reason"], "annotations");

    // Trim Page 1 cleanly with explicit --content-box on a 580x820 page -> 0.5*580 x 0.5*820 = 290x410.
    let output = dir.path().join("trimmed.pdf");
    let trim_out = Command::new(pdfukei_bin())
        .args([
            "--clean",
            "--content-box",
            "1:0.25,0.25,0.75,0.75",
            "--margin-mode",
            "trim",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run trim clean");
    assert!(trim_out.status.success());
    let doc = Document::load(&output).unwrap();
    let p1 = *doc.get_pages().values().next().unwrap();
    assert_rect_approx(
        read_page_effective_box(&doc, p1).unwrap(),
        PdfRect::new(0.0, 0.0, 290.0, 410.0),
    );

    // Invalid overrides must fail before writing output.
    for (idx, args) in [
        vec!["--content-box", "0:0.1,0.1,0.9,0.9"],
        vec!["--content-box", "1:0.8,0.1,0.2,0.9"],
        vec!["--content-box", "1:bad"],
        vec!["--no-clean-pages", "0"],
    ]
    .into_iter()
    .enumerate()
    {
        let bad_out = dir.path().join(format!("bad_{idx}.pdf"));
        let mut cmd_args = args;
        cmd_args.extend(["-o", bad_out.to_str().unwrap(), input.to_str().unwrap()]);
        let out = Command::new(pdfukei_bin()).args(cmd_args).output().unwrap();
        assert!(!out.status.success());
        assert!(!bad_out.exists());
    }
}

#[test]
fn cli_dewarp_mesh_dry_run_json_writes_output_and_rejects_invalid_specs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let mesh_arg = "1:0.0,0.03,0.5,0.0,1.0,0.02|0.0,0.97,0.5,1.0,1.0,0.98";
    let dry = Command::new(pdfukei_bin())
        .args([
            "--dewarp-mesh",
            mesh_arg,
            "--dewarp-depth",
            "2.5",
            "--clean-dpi",
            "100",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run dewarp dry-run json");
    assert!(
        dry.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&dry.stdout).expect("valid dry-run json");
    assert_eq!(json["clean"]["layer2_enabled"], true);
    let pages = json["clean"]["pages"].as_array().unwrap();
    assert_eq!(pages[0]["dewarp_status"], "applied");
    assert!((pages[0]["output_page_number"].as_u64().unwrap()) == 1);
    assert!(pages[1].get("dewarp_status").is_none());

    let out_pdf = dir.path().join("out_dewarp.pdf");
    let run = Command::new(pdfukei_bin())
        .args([
            "--dewarp-mesh",
            mesh_arg,
            "--dewarp-depth",
            "2.5",
            "--clean-dpi",
            "100",
            "-o",
            out_pdf.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run dewarp pdf output");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(out_pdf.exists());
    let doc = Document::load(&out_pdf).unwrap();
    assert_eq!(doc.get_pages().len(), 4);

    for (idx, bad_args) in [
        vec!["--dewarp-mesh", "0:0,0,1,0|0,1,1,1"],
        vec!["--dewarp-mesh", "1:bad"],
        vec!["--dewarp-mesh", "1:0,0.8,1,0.8|0,0.2,1,0.2"],
        vec!["--dewarp-depth", "0.1"],
        vec!["--dewarp-depth", "6.0"],
    ]
    .into_iter()
    .enumerate()
    {
        let bad_out = dir.path().join(format!("bad_dewarp_{idx}.pdf"));
        let mut cmd_args = bad_args;
        cmd_args.extend(["-o", bad_out.to_str().unwrap(), input.to_str().unwrap()]);
        let out = Command::new(pdfukei_bin()).args(cmd_args).output().unwrap();
        assert!(!out.status.success(), "expected failure for idx={idx}");
        assert!(!bad_out.exists());
    }
}

#[test]
fn cli_auto_dewarp_json_overrides_pipeline_and_invalid_specs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    // 1. --dewarp --dry-run --format json exposes dewarp telemetry fields.
    let dry = Command::new(pdfukei_bin())
        .args([
            "--dewarp",
            "--clean-dpi",
            "100",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run auto dewarp dry-run json");
    assert!(
        dry.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&dry.stdout).expect("valid dry-run json");
    assert_eq!(json["clean"]["layer2_enabled"], true);
    let pages = json["clean"]["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 4);
    for page in pages {
        assert!(
            matches!(
                page["dewarp_status"].as_str(),
                Some("applied" | "flat_skipped")
            ),
            "unexpected dewarp_status: {page}"
        );
        assert!(
            page["dewarp_curvature"].is_number(),
            "missing curvature: {page}"
        );
        let mesh = page["dewarp_mesh"]
            .as_object()
            .expect("missing dewarp_mesh");
        assert!(mesh.contains_key("top_pts"));
        assert!(mesh.contains_key("bottom_pts"));
        assert!(mesh.contains_key("depth_perception"));
    }

    // 2. --dewarp --dewarp-pages 2:off skips page 2 explicitly.
    let dry_off = Command::new(pdfukei_bin())
        .args([
            "--dewarp",
            "--dewarp-pages",
            "2:off",
            "--clean-dpi",
            "100",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run auto dewarp page-off dry-run json");
    assert!(
        dry_off.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry_off.stderr)
    );
    let json_off: serde_json::Value =
        serde_json::from_slice(&dry_off.stdout).expect("valid dry-run json");
    assert_eq!(json_off["clean"]["pages"][1]["dewarp_status"], "skipped");
    assert!(json_off["clean"]["pages"][1].get("dewarp_mesh").is_none());

    // 3. Full pipeline: --dewarp --clean --whiten --ocr with synthetic offline model.
    let model_dir = dir.path().join("ppocrv6_small");
    crate::common::ocr_model::write_synthetic_ppocrv6_dir(&model_dir);
    let out_pdf = dir.path().join("out_auto_dewarp_ocr.pdf");
    let run = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--dewarp",
            "--clean",
            "--whiten",
            "--clean-dpi",
            "100",
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "-o",
            out_pdf.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run auto dewarp + clean + whiten + ocr");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(out_pdf.exists());
    let doc = Document::load(&out_pdf).unwrap();
    assert_eq!(doc.get_pages().len(), 4);

    // 4. Invalid --dewarp-pages specs fail cleanly without creating output.
    for (idx, bad_spec) in ["0:off", "1:bad", "1:auto,1:off"].iter().enumerate() {
        let bad_out = dir.path().join(format!("bad_dewarp_page_{idx}.pdf"));
        let out = Command::new(pdfukei_bin())
            .args([
                "--dewarp",
                "--dewarp-pages",
                bad_spec,
                "-o",
                bad_out.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "expected failure for `{bad_spec}`");
        assert!(!bad_out.exists());
    }
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// Single-page 240x320pt PDF showing one Flate RGB image: paper luma 245 with
/// 4px horizontal ink bars (luma 140) every 24 rows.
fn build_thin_scan_pdf() -> Vec<u8> {
    let (w, h) = (240u32, 320u32);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            let v = if y % 24 < 4 { 140u8 } else { 245u8 };
            rgb[idx..idx + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        zlib_compress(&rgb),
    );
    img.allows_compression = false;
    let img_id = doc.add_object(img);
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Real(f64::from(w)),
                0.into(),
                0.into(),
                Object::Real(f64::from(h)),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(f64::from(w)), Object::Real(f64::from(h))],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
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
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn first_output_image_rgb(path: &std::path::Path) -> (u32, u32, Vec<u8>) {
    let doc = Document::load(path).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let page = doc.get_dictionary(page_id).unwrap();
    let resources = match page.get(b"Resources").unwrap() {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    let image_ref = xobjects
        .iter()
        .find_map(|(_, v)| v.as_reference().ok())
        .unwrap();
    let stream = doc.get_object(image_ref).unwrap().as_stream().unwrap();
    let img = image::load_from_memory(&stream.content).unwrap();
    let rgb = img.to_rgb8();
    (rgb.width(), rgb.height(), rgb.into_raw())
}

fn region_luma_percentile(rgb: &[u8], w: u32, h: u32, rows: std::ops::Range<u32>, p: f64) -> f64 {
    let mut values = Vec::new();
    for y in 0..h {
        if rows.contains(&(y % 24)) {
            for x in 0..w {
                let idx = ((y * w + x) * 3) as usize;
                values.push(
                    0.299 * f64::from(rgb[idx])
                        + 0.587 * f64::from(rgb[idx + 1])
                        + 0.114 * f64::from(rgb[idx + 2]),
                );
            }
        }
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((p / 100.0) * values.len() as f64) as usize;
    values[idx.min(values.len() - 1)]
}

#[test]
fn e2e_cli_darken_ink_improves_thin_scan() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("thin.pdf");
    std::fs::write(&input, build_thin_scan_pdf()).unwrap();
    let output = dir.path().join("thin_out.pdf");

    let out = Command::new(pdfukei_bin())
        .args([
            "--darken-ink",
            "--ink-strength",
            "1.0",
            "--clean-dpi",
            "72",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let (w, h, rgb) = first_output_image_rgb(&output);
    let ink = region_luma_percentile(&rgb, w, h, 1..3, 5.0);
    assert!(ink <= 60.0, "ink 5th percentile {ink} must be <= 60");
    let bg = region_luma_percentile(&rgb, w, h, 12..20, 50.0);
    assert!(bg >= 250.0, "background {bg} must be >= 250");
}

#[test]
fn e2e_cli_darken_ink_dry_run_json_reports_black_point() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("thin.pdf");
    std::fs::write(&input, build_thin_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--darken-ink",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let page = &v["clean"]["pages"][0];
    let black_point = page["ink_black_point"].as_u64().expect("ink_black_point");
    assert!(black_point <= 255, "black point {black_point}");
    assert!(
        page["ink_applied"].is_boolean(),
        "ink_applied must be a bool"
    );
    for key in [
        "output_page_number",
        "source_input_page",
        "skew_deg",
        "detected_color_space",
        "effective_clean_mode",
        "skipped_reason",
    ] {
        assert!(
            page.get(key).is_some(),
            "existing key `{key}` must stay: {page}"
        );
    }

    // Without --darken-ink the new keys are absent (existing JSON contract unchanged).
    let bare = Command::new(pdfukei_bin())
        .args([
            "--whiten",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei binary");
    assert!(bare.status.success());
    let v: serde_json::Value = serde_json::from_slice(&bare.stdout).unwrap();
    assert!(v["clean"]["pages"][0].get("ink_black_point").is_none());
    assert!(v["clean"]["pages"][0].get("ink_applied").is_none());
}

#[test]
fn e2e_cli_ink_strength_out_of_range_fails_without_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("thin.pdf");
    std::fs::write(&input, build_thin_scan_pdf()).unwrap();

    for (idx, bad) in ["-0.1", "1.5", "NaN"].iter().enumerate() {
        let output = dir.path().join(format!("bad_ink_{idx}.pdf"));
        let out = Command::new(pdfukei_bin())
            .args([
                "--darken-ink",
                "--ink-strength",
                bad,
                "-o",
                output.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei binary");
        assert!(!out.status.success(), "ink strength `{bad}` must fail");
        assert!(!output.exists(), "`{bad}` must not create an output file");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ink-strength"),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn e2e_cli_ink_options_without_darken_ink_leave_output_bytes_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("thin.pdf");
    std::fs::write(&input, build_thin_scan_pdf()).unwrap();
    let run = |extra: &[&str], name: &str| -> Vec<u8> {
        let output = dir.path().join(name);
        let out = Command::new(pdfukei_bin())
            .args(["--whiten", "--clean-dpi", "72"])
            .args(extra)
            .args(["-o", output.to_str().unwrap(), input.to_str().unwrap()])
            .output()
            .expect("run pdfukei binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read(&output).unwrap()
    };
    let base = run(&[], "base.pdf");
    let with_strength = run(&["--ink-strength", "0.9"], "strength.pdf");
    assert_eq!(
        base, with_strength,
        "--ink-strength without --darken-ink must not change output bytes"
    );
}

#[test]
fn e2e_cli_enhance_text_strength_zero_is_lossless_and_range_errors_leave_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("thin.pdf");
    std::fs::write(&input, build_thin_scan_pdf()).unwrap();
    let run_to = |extra: &[&str], name: &str| -> Vec<u8> {
        let output = dir.path().join(name);
        let out = Command::new(pdfukei_bin())
            .args(extra)
            .args(["-o", output.to_str().unwrap(), input.to_str().unwrap()])
            .output()
            .expect("run pdfukei binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read(&output).unwrap()
    };
    let base = run_to(&[], "base.pdf");
    let zero = run_to(&["--enhance-text", "--enhance-strength", "0.0"], "zero.pdf");
    assert_eq!(
        base, zero,
        "standalone --enhance-text --enhance-strength 0.0 must not alter output bytes"
    );
    let enhanced = run_to(
        &[
            "--enhance-text",
            "--enhance-strength",
            "0.5",
            "--clean-dpi",
            "72",
        ],
        "enhanced.pdf",
    );
    assert_ne!(
        base, enhanced,
        "--enhance-text must re-encode via Layer 2 when enabled"
    );

    for (idx, bad) in ["-0.1", "1.5", "NaN"].iter().enumerate() {
        let output = dir.path().join(format!("bad_enhance_{idx}.pdf"));
        let out = Command::new(pdfukei_bin())
            .args([
                "--enhance-text",
                "--enhance-strength",
                bad,
                "-o",
                output.to_str().unwrap(),
                input.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei binary");
        assert!(!out.status.success(), "enhance strength `{bad}` must fail");
        assert!(!output.exists(), "`{bad}` must not create an output file");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("enhance-strength"),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn build_mixed_photo_pdf() -> Vec<u8> {
    let (w, h) = (1200u32, 1600u32);
    let mut rgb = vec![254u8; (w * h * 3) as usize];
    // Faint text bars across top half (stroke 2px, spaced 48px)
    let mut y = 120u32;
    while y + 16 < 620 {
        let mut x = 100u32;
        while x + 14 < 1100 {
            for dy in 0..16u32 {
                for dx in 0..14u32 {
                    if !(2..14).contains(&dy) || (7..9).contains(&dy) || !(2..12).contains(&dx) {
                        let i = (((y + dy) * w + (x + dx)) * 3) as usize;
                        rgb[i..i + 3].copy_from_slice(&[144, 144, 144]);
                    }
                }
            }
            x += 20;
        }
        y += 48;
    }
    // Dark continuous color photo region
    for py in 740..1080u32 {
        for px in 280..920u32 {
            let fx = (px - 280) as f64 / 640.0;
            let fy = (py - 740) as f64 / 340.0;
            let r = (72.0 + 60.0 * fx + 25.0 * (fy * 6.0).sin()).clamp(40.0, 190.0) as u8;
            let g = (58.0 + 42.0 * fx + 18.0 * (fy * 8.0).cos()).clamp(30.0, 160.0) as u8;
            let b = (48.0 + 30.0 * fx + 12.0 * (fx * 10.0).sin()).clamp(25.0, 140.0) as u8;
            let i = ((py * w + px) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&[r, g, b]);
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut enc, &rgb).unwrap();
    let compressed = enc.finish().unwrap();

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        compressed,
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);
    let w_pt = w as f32 * 72.0 / 150.0;
    let h_pt = h as f32 * 72.0 / 150.0;
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                Object::Real(f64::from(w_pt)),
                0.into(),
                0.into(),
                Object::Real(f64::from(h_pt)),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(f64::from(w_pt)), Object::Real(f64::from(h_pt))],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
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
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn e2e_cli_figure_protection_preserves_photo_reports_ratio_and_toggles_off() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    std::fs::write(&input, build_mixed_photo_pdf()).unwrap();

    // dry-run JSON reports figure_protected_ratio when enabled, omits it with --no-protect-figures
    let dry_on = Command::new(pdfukei_bin())
        .args([
            "--darken-ink",
            "--clean-dpi",
            "150",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei dry-run on");
    assert!(
        dry_on.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry_on.stderr)
    );
    let v_on: serde_json::Value = serde_json::from_slice(&dry_on.stdout).unwrap();
    let ratio = v_on["clean"]["pages"][0]["figure_protected_ratio"]
        .as_f64()
        .expect("figure_protected_ratio");
    assert!((0.05..=1.0).contains(&ratio), "unexpected ratio: {ratio}");
    assert!(
        v_on["clean"]["pages"][0]["ink_black_point"]
            .as_u64()
            .unwrap()
            >= 130
    );

    let dry_off = Command::new(pdfukei_bin())
        .args([
            "--darken-ink",
            "--no-protect-figures",
            "--clean-dpi",
            "150",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei dry-run off");
    assert!(dry_off.status.success());
    let v_off: serde_json::Value = serde_json::from_slice(&dry_off.stdout).unwrap();
    assert!(
        v_off["clean"]["pages"][0]
            .get("figure_protected_ratio")
            .is_none()
    );
    assert!(
        v_off["clean"]["pages"][0]["ink_black_point"]
            .as_u64()
            .unwrap()
            < 100,
        "without protection photo should pull black point down"
    );

    // Default split without Layer 2 stays lossless (FlateDecode preserved)
    let out_lossless = dir.path().join("lossless.pdf");
    let def = Command::new(pdfukei_bin())
        .args([
            "-o",
            out_lossless.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run default split");
    assert!(def.status.success());
    let doc = Document::load(&out_lossless).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let resources = doc
        .get_dictionary(page_id)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap();
    let img_ref = resources
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Im0")
        .unwrap()
        .as_reference()
        .unwrap();
    assert_eq!(
        doc.get_object(img_ref)
            .unwrap()
            .as_stream()
            .unwrap()
            .dict
            .get(b"Filter")
            .unwrap()
            .as_name()
            .unwrap(),
        b"FlateDecode"
    );

    // Real run preserves photo darkness compared to --no-protect-figures
    let out_prot = dir.path().join("prot.pdf");
    let out_unprot = dir.path().join("unprot.pdf");
    assert!(
        Command::new(pdfukei_bin())
            .args([
                "--darken-ink",
                "--ink-strength",
                "1.0",
                "--clean-dpi",
                "150",
                "-o",
                out_prot.to_str().unwrap(),
                input.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(pdfukei_bin())
            .args([
                "--darken-ink",
                "--ink-strength",
                "1.0",
                "--no-protect-figures",
                "--clean-dpi",
                "150",
                "-o",
                out_unprot.to_str().unwrap(),
                input.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    let mean_box = |path: &std::path::Path| -> f64 {
        let (w, _h, rgb) = first_output_image_rgb(path);
        let mut s = 0.0;
        let mut n = 0usize;
        for py in 780..1040 {
            for px in 320..880 {
                let i = ((py * w + px) * 3) as usize;
                s += 0.299 * f64::from(rgb[i])
                    + 0.587 * f64::from(rgb[i + 1])
                    + 0.114 * f64::from(rgb[i + 2]);
                n += 1;
            }
        }
        s / n as f64
    };
    let prot_photo = mean_box(&out_prot);
    let unprot_photo = mean_box(&out_unprot);
    assert!(
        prot_photo > unprot_photo + 10.0,
        "protected photo ({prot_photo}) must stay significantly brighter than crushed unprotected photo ({unprot_photo})"
    );
}

// ---------------------------------------------------------------------------
// Golden pinning for the CLI Text/JSON report contract (PBI 20, hygiene PBI 34).
//
// These tests pin the byte-exact report output (Text wording, JSON key
// layout, stdout/stderr split, sequential vs batched emission timing) as of
// the report aggregation refactor. The run's temp dir prefix is normalized to
// `@@TMP@@` so the goldens carry no environment-specific absolute paths.
// stdout and stderr are compared separately, including their exact emptiness.
//
// Two pin classes live in these goldens, and reading a failure starts with
// telling them apart:
//
// - Structure pin: stream split, line order, JSON key names and their
//   sorted layout, entry shapes, summary arithmetic. Assembled by
//   `src/report.rs`; a change here means the report contract moved.
// - Detector telemetry pin: the values inside those lines that the detector
//   pipeline produces on the fixed fixture PDFs (direction_reason wording
//   with 横/縦スコア, the per-page ratio/sigma log values, JSON
//   `display_width` / `display_height` fixture pixels, and the
//   fixture-derived text-layer counts). A detector or fixture change
//   moves these bytes without touching the report contract.
//
// 9 of the 11 golden tests compare detector-derived values; only
// `e2e_cli_golden_batch_success_bytes_are_pinned` and
// `e2e_cli_golden_batch_mixed_text_bytes_are_pinned` are structure-only
// (their text goldens carry no detector-derived values). When a detector or
// fixture change drops those 9 at once, the diff tells them apart: the
// changed bytes sit inside the telemetry regions while the line and key
// structure stays intact. To confirm that independently, the auxiliary test
// `e2e_cli_golden_structure_survives_telemetry_changes` compares the same
// runs with telemetry values masked out (see `mask_telemetry`); it stays
// green when only values moved, without altering any golden constant.
//
// The CLI prints the paths it was given verbatim (`src/output_policy.rs`
// never canonicalizes display paths) - that is what lets `golden_normalize`
// replace the verbatim temp-dir prefix. The one alias absorbed there is
// macOS's `/var` vs `/private/var` spelling of the same directory.
// ---------------------------------------------------------------------------

/// Normalize process output for golden comparison: replace the run's temp dir
/// with a stable placeholder. Path separators are unified to `/` first so the
/// goldens stay OS-neutral: Windows prints native `\` separators, and JSON
/// output additionally escapes each `\` as `\\` (which would also defeat a
/// plain replace of the raw temp-dir string).
///
/// This leans on a CLI property, recorded here because the goldens depend on
/// it: pdfukei prints the paths it was given verbatim (`src/output_policy.rs`
/// never canonicalizes display paths), so the temp dir handed to the test
/// appears byte-identically in the output. If the CLI ever started
/// canonicalizing, every golden would need the canonical spelling instead.
/// The one alias absorbed here is macOS's `/var` -> `/private/var` symlink:
/// the same directory spelled two ways (some environments spell TMPDIR and
/// process output differently), both mapping to one `@@TMP@@` placeholder.
fn golden_normalize(bytes: &[u8], dir: &std::path::Path) -> String {
    let unified = String::from_utf8_lossy(bytes)
        .replace("\\\\", "/")
        .replace('\\', "/");
    let dir_prefix = dir.to_string_lossy().replace('\\', "/");
    match dir_prefix.strip_prefix("/var") {
        // Replace the longer /private/var alias first: replacing the short
        // form first would graft "/private" in front of the placeholder.
        Some(rest) => unified
            .replace(&format!("/private/var{rest}"), "@@TMP@@")
            .replace(&dir_prefix, "@@TMP@@"),
        None => unified.replace(&dir_prefix, "@@TMP@@"),
    }
}

fn run_cli_bytes(args: &[&str]) -> (Vec<u8>, Vec<u8>, bool) {
    let out = Command::new(pdfukei_bin())
        .args(args)
        .output()
        .expect("run pdfukei binary");
    (out.stdout, out.stderr, out.status.success())
}

fn assert_golden_streams(
    label: &str,
    golden_stdout: &str,
    golden_stderr: &str,
    dir: &std::path::Path,
    stdout: &[u8],
    stderr: &[u8],
) {
    assert_eq!(
        golden_normalize(stdout, dir),
        golden_stdout,
        "{label}: stdout bytes"
    );
    assert_eq!(
        golden_normalize(stderr, dir),
        golden_stderr,
        "{label}: stderr bytes"
    );
}

/// Detector-derived value regions shared by the Text and JSON goldens, as
/// the literal that starts each region. Everything from the end of the key
/// to the next value delimiter is telemetry; the keys themselves (and every
/// other byte of the output) are structure the goldens keep pinning.
const TELEMETRY_KEYS: [&str; 10] = [
    "ratio=",
    "横スコア=",
    "縦スコア=",
    "min_col_stddev=",
    "page_stddev=",
    "最小列σ=",
    "全体σ=",
    "\"aspect_ratio\":",
    "\"display_width\":",
    "\"display_height\":",
];

/// Mask detector telemetry values so the auxiliary structure assert can
/// compare a fresh run against a golden without pinning the numbers.
/// Deliberately plain (prefix scan + skip to the next delimiter): it must
/// stay trivially auditable against the golden constants it preprocesses.
fn mask_telemetry(text: &str) -> String {
    const VALUE_END: [char; 7] = [',', ')', '）', '"', '}', ']', '\n'];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(key) = TELEMETRY_KEYS.iter().find(|k| rest.starts_with(**k)) {
            out.push_str(key);
            rest = &rest[key.len()..];
            let end = rest.find(VALUE_END).unwrap_or(rest.len());
            rest = &rest[end..];
            out.push_str("<v>");
        } else {
            let ch = rest.chars().next().expect("non-empty rest");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

/// Auxiliary structure assert shared by the telemetry-dependent goldens:
/// the same byte comparison as [`assert_golden_streams`], but with detector
/// telemetry values masked on both sides. It runs next to the byte pins and
/// stays green when only detector/fixture values moved, so "report assembly
/// moved" and "detection moved" can be told apart without touching a golden.
fn assert_masked_streams(
    label: &str,
    golden_stdout: &str,
    golden_stderr: &str,
    dir: &std::path::Path,
    stdout: &[u8],
    stderr: &[u8],
) {
    assert_eq!(
        mask_telemetry(&golden_normalize(stdout, dir)),
        mask_telemetry(golden_stdout),
        "{label}: masked stdout"
    );
    assert_eq!(
        mask_telemetry(&golden_normalize(stderr, dir)),
        mask_telemetry(golden_stderr),
        "{label}: masked stderr"
    );
}

/// Single real run, Text: Direction, per-page logs, Done line (stdout).
/// Pin class: structure + detector telemetry (direction score wording,
/// per-page ratio/sigma log values).
const GOLDEN_SINGLE_RUN_TEXT: &str = r#"Direction: 横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）
Page    1: KEEP  (ratio=0.67, below threshold)
Page    2: SPLIT (ratio=1.67, gutter detected: min_col_stddev=0.00, page_stddev=94.81)
Page    3: KEEP  (ratio=1.67, content across center: min_col_stddev=116.62, page_stddev=104.28)
Done: 3 input page(s) -> 4 output page(s) (1 spread(s) split, order=LTR) -> @@TMP@@/out.pdf
"#;

/// Single real run, JSON: one sorted-key summary entry printed immediately.
/// Pin class: structure + detector telemetry (the direction_reason scores).
const GOLDEN_SINGLE_RUN_JSON: &str = r#"{"direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","effective_rtl":false,"error":null,"file_name":"sample.pdf","input":"@@TMP@@/sample.pdf","input_pages":3,"ok":true,"output":"@@TMP@@/out.pdf","output_pages":4,"split_count":1}
"#;

/// Single dry run, Text: body lines plus the Would process trailer (stdout).
/// Pin class: structure + detector telemetry (per-page ratio/sigma log
/// values, fixture-derived text-layer count).
const GOLDEN_SINGLE_DRY_RUN_TEXT: &str = r#"Direction: 横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）
Page    1: KEEP  (ratio=0.67, below threshold)
Page    2: SPLIT (ratio=1.67, gutter detected: min_col_stddev=0.00, page_stddev=94.81)
Page    3: KEEP  (ratio=1.67, content across center: min_col_stddev=116.62, page_stddev=104.28)
Text layer: 0/4 output page(s) have embedded text
Would process: 3 input page(s) -> 4 output page(s) (1 spread(s) split, order=LTR)
"#;

/// Single dry run, JSON: inspection with the text_layer summary attached.
/// Pin class: structure + detector telemetry (sigma-bearing reason_texts,
/// fixture pixels display_width/display_height, aspect_ratio).
const GOLDEN_SINGLE_DRY_RUN_JSON: &str = r#"{"detected_direction":"horizontal_ltr","direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","dropped_count":0,"effective_rtl":false,"input_pages":3,"output_pages":4,"pages":[{"action":"keep","aspect_ratio":0.6666666666666666,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":400.0,"left_half_blank":false,"manual_override":null,"page_number":1,"reason_code":"keep_ratio","reason_text":"単ページ維持（アスペクト比がしきい値未満）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"split","aspect_ratio":1.6666666666666667,"auto_action":"split","auto_should_split":true,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":2,"reason_code":"split_gutter","reason_text":"見開き分割（ノド検出: 最小列σ=0.0, 全体σ=94.8）","right_half_blank":false,"rotation_degrees":0,"should_split":true,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"keep","aspect_ratio":1.6666666666666667,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":3,"reason_code":"keep_figure","reason_text":"横長図表として維持（中央に描画あり: 最小列σ=116.6, 全体σ=104.3）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false}],"split_count":1,"text_layer":{"pages":[],"pages_with_text":0,"total_output_pages":4}}
"#;

/// Batch real run, Text: per-file Done lines emitted sequentially, then the Batch summary line.
/// Pin class: structure only (no detector-derived values).
const GOLDEN_BATCH_SUCCESS_TEXT: &str = r#"Done: @@TMP@@/sample.pdf (3p -> 4p, 1 split) -> @@TMP@@/odir/sample_single.pdf
Done: @@TMP@@/first.pdf (3p -> 4p, 1 split) -> @@TMP@@/odir/first_single.pdf
Batch: 2/2 succeeded, 0 failed
"#;

/// Batch real run, JSON: the whole document is printed once at the end.
/// Pin class: structure + detector telemetry (the direction_reason scores).
/// Panic-0 contract (docs/cli.html#json-output): with no contained panic the
/// summary carries no `panicked` key, so this golden stays byte-identical.
const GOLDEN_BATCH_SUCCESS_JSON: &str = r#"{"failed":0,"results":[{"direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","effective_rtl":false,"error":null,"file_name":"sample.pdf","input":"@@TMP@@/sample.pdf","input_pages":3,"ok":true,"output":"@@TMP@@/odir/sample_single.pdf","output_pages":4,"split_count":1},{"direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","effective_rtl":false,"error":null,"file_name":"first.pdf","input":"@@TMP@@/first.pdf","input_pages":3,"ok":true,"output":"@@TMP@@/odir/first_single.pdf","output_pages":4,"split_count":1}],"succeeded":2,"total_files":2}
"#;

/// Batch with a broken file, Text stdout: good file lines plus the summary.
/// Pin class: structure only (no detector-derived values).
const GOLDEN_BATCH_MIXED_TEXT_STDOUT: &str = r#"Done: @@TMP@@/first.pdf (3p -> 4p, 1 split) -> @@TMP@@/odir/first_single.pdf
Batch: 1/2 succeeded, 1 failed
"#;

/// Batch with a broken file, Text stderr: the Failed line, then the process error.
/// Pin class: structure only (the parse-failure chain, not detector output).
const GOLDEN_BATCH_MIXED_TEXT_STDERR: &str = r#"Failed: @@TMP@@/broken.pdf: Failed to parse input PDF with lopdf: couldn't parse input: couldn't parse input: invalid file header
Error: batch finished with 1 failure(s) out of 2
"#;

/// Batch with a broken file, JSON: success entry plus the failure entry contract.
/// Pin class: structure + detector telemetry (the success entry's
/// direction_reason scores; the failure entry is detector-free).
/// Panic-0 contract (docs/cli.html#json-output): an ordinary parse failure is
/// not a panic, so neither the summary's `panicked` key nor the failure
/// entry's `panic_location` key may appear; the golden stays byte-identical.
const GOLDEN_BATCH_MIXED_JSON: &str = r#"{"failed":1,"results":[{"direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","effective_rtl":false,"error":null,"file_name":"first.pdf","input":"@@TMP@@/first.pdf","input_pages":3,"ok":true,"output":"@@TMP@@/odir/first_single.pdf","output_pages":4,"split_count":1},{"direction_reason":"","effective_rtl":false,"error":"Failed to parse input PDF with lopdf: couldn't parse input: couldn't parse input: invalid file header","file_name":"broken.pdf","input":"@@TMP@@/broken.pdf","input_pages":0,"ok":false,"output":null,"output_pages":0,"split_count":0}],"succeeded":1,"total_files":2}
"#;

/// Batch with a broken file, JSON stderr: only the process error (JSON stays machine-readable).
/// Pin class: structure only.
const GOLDEN_BATCH_MIXED_JSON_STDERR: &str = r#"Error: batch finished with 1 failure(s) out of 2
"#;

/// Batch dry run, Text: per-file inspect-ok headers plus bodies, then the summary line.
/// Pin class: structure + detector telemetry (per-page ratio/sigma log
/// values, fixture-derived text-layer counts).
const GOLDEN_BATCH_DRY_RUN_TEXT: &str = r#"== @@TMP@@/first.pdf: inspect ok ==
Direction: 横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）
Page    1: KEEP  (ratio=0.67, below threshold)
Page    2: SPLIT (ratio=1.67, gutter detected: min_col_stddev=0.00, page_stddev=94.81)
Page    3: KEEP  (ratio=1.67, content across center: min_col_stddev=116.62, page_stddev=104.28)
Text layer: 0/4 output page(s) have embedded text
== @@TMP@@/second.pdf: inspect ok ==
Direction: 横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）
Page    1: KEEP  (ratio=0.67, below threshold)
Page    2: SPLIT (ratio=1.67, gutter detected: min_col_stddev=0.00, page_stddev=94.81)
Page    3: KEEP  (ratio=1.67, content across center: min_col_stddev=116.62, page_stddev=104.28)
Text layer: 0/4 output page(s) have embedded text
Batch: 2/2 succeeded, 0 failed
"#;

/// Batch dry run, JSON: per-file entries carrying the full inspection.
/// Pin class: structure + detector telemetry (sigma-bearing reason_texts,
/// fixture pixels display_width/display_height, aspect_ratio).
/// Panic-0 contract (docs/cli.html#json-output): with no contained panic the
/// summary carries no `panicked` key, so this golden stays byte-identical.
const GOLDEN_BATCH_DRY_RUN_JSON: &str = r#"{"failed":0,"results":[{"error":null,"file_name":"first.pdf","input":"@@TMP@@/first.pdf","inspection":{"detected_direction":"horizontal_ltr","direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","dropped_count":0,"effective_rtl":false,"input_pages":3,"output_pages":4,"pages":[{"action":"keep","aspect_ratio":0.6666666666666666,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":400.0,"left_half_blank":false,"manual_override":null,"page_number":1,"reason_code":"keep_ratio","reason_text":"単ページ維持（アスペクト比がしきい値未満）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"split","aspect_ratio":1.6666666666666667,"auto_action":"split","auto_should_split":true,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":2,"reason_code":"split_gutter","reason_text":"見開き分割（ノド検出: 最小列σ=0.0, 全体σ=94.8）","right_half_blank":false,"rotation_degrees":0,"should_split":true,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"keep","aspect_ratio":1.6666666666666667,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":3,"reason_code":"keep_figure","reason_text":"横長図表として維持（中央に描画あり: 最小列σ=116.6, 全体σ=104.3）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false}],"split_count":1,"text_layer":{"pages":[],"pages_with_text":0,"total_output_pages":4}},"ok":true},{"error":null,"file_name":"second.pdf","input":"@@TMP@@/second.pdf","inspection":{"detected_direction":"horizontal_ltr","direction_reason":"横書き検出（左開き: 左 → 右 / 横スコア=2.5, 縦スコア=0.1）","dropped_count":0,"effective_rtl":false,"input_pages":3,"output_pages":4,"pages":[{"action":"keep","aspect_ratio":0.6666666666666666,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":400.0,"left_half_blank":false,"manual_override":null,"page_number":1,"reason_code":"keep_ratio","reason_text":"単ページ維持（アスペクト比がしきい値未満）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"split","aspect_ratio":1.6666666666666667,"auto_action":"split","auto_should_split":true,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":2,"reason_code":"split_gutter","reason_text":"見開き分割（ノド検出: 最小列σ=0.0, 全体σ=94.8）","right_half_blank":false,"rotation_degrees":0,"should_split":true,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false},{"action":"keep","aspect_ratio":1.6666666666666667,"auto_action":"keep","auto_should_split":false,"bottom_half_blank":false,"display_height":600.0,"display_width":1000.0,"left_half_blank":false,"manual_override":null,"page_number":3,"reason_code":"keep_figure","reason_text":"横長図表として維持（中央に描画あり: 最小列σ=116.6, 全体σ=104.3）","right_half_blank":false,"rotation_degrees":0,"should_split":false,"split_axis":"lr","split_frac":null,"top_half_blank":false,"whole_page_blank":false}],"split_count":1,"text_layer":{"pages":[],"pages_with_text":0,"total_output_pages":4}},"ok":true}],"succeeded":2,"total_files":2}
"#;

/// stderr note printed before a dry-run report when `--apply-rename` was requested.
/// Pin class: structure only.
const GOLDEN_APPLY_RENAME_DRY_RUN_NOTE: &str = r#"note: --apply-rename applies to real runs only (ignored with --dry-run)
"#;

#[test]
fn e2e_cli_golden_single_run_text_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let output = dir.path().join("out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) =
        run_cli_bytes(&[input.to_str().unwrap(), "-o", output.to_str().unwrap()]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "single run text",
        GOLDEN_SINGLE_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_single_run_json_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let output = dir.path().join("out.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        input.to_str().unwrap(),
        "-o",
        output.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "single run json",
        GOLDEN_SINGLE_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
    let v: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert!(
        v.get("total_files").is_none(),
        "single run JSON has no batch summary keys"
    );
}

#[test]
fn e2e_cli_golden_single_dry_run_text_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&["--dry-run", input.to_str().unwrap()]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "single dry-run text",
        GOLDEN_SINGLE_DRY_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_single_dry_run_json_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) =
        run_cli_bytes(&["--dry-run", "--format", "json", input.to_str().unwrap()]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "single dry-run json",
        GOLDEN_SINGLE_DRY_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_batch_success_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input_a = dir.path().join("sample.pdf");
    let input_b = dir.path().join("first.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&input_a, &raw).unwrap();
    std::fs::write(&input_b, &raw).unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        input_a.to_str().unwrap(),
        input_b.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "batch success text",
        GOLDEN_BATCH_SUCCESS_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_batch_success_json_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input_a = dir.path().join("sample.pdf");
    let input_b = dir.path().join("first.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&input_a, &raw).unwrap();
    std::fs::write(&input_b, &raw).unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        input_a.to_str().unwrap(),
        input_b.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "batch success json",
        GOLDEN_BATCH_SUCCESS_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
    let v: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(v["total_files"], 2);
    assert_eq!(v["succeeded"], 2);
    assert_eq!(v["failed"], 0);
    assert_eq!(v["results"].as_array().unwrap().len(), 2);
    // Panic-0 contract: with no contained panic the summary omits the
    // `panicked` key entirely (docs/cli.html#json-output).
    assert!(
        v.get("panicked").is_none(),
        "panic-0 batch summary must omit the panicked key: {v}"
    );
}

#[test]
fn e2e_cli_golden_batch_mixed_text_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("first.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(!ok, "batch with a failure must exit non-zero");
    assert_golden_streams(
        "batch mixed text",
        GOLDEN_BATCH_MIXED_TEXT_STDOUT,
        GOLDEN_BATCH_MIXED_TEXT_STDERR,
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_batch_mixed_json_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("first.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(!ok, "batch with a failure must exit non-zero");
    assert_golden_streams(
        "batch mixed json",
        GOLDEN_BATCH_MIXED_JSON,
        GOLDEN_BATCH_MIXED_JSON_STDERR,
        dir.path(),
        &stdout,
        &stderr,
    );
    let v: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(v["succeeded"], 1);
    assert_eq!(v["failed"], 1);
    let failed_entry = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["ok"] == false)
        .expect("failure entry");
    assert_eq!(failed_entry["output"], serde_json::Value::Null);
    assert_eq!(failed_entry["input_pages"], 0);
    assert_eq!(failed_entry["output_pages"], 0);
    assert_eq!(failed_entry["split_count"], 0);
    assert_eq!(failed_entry["effective_rtl"], false);
    assert_eq!(failed_entry["direction_reason"], "");
    assert!(!failed_entry["error"].as_str().unwrap().is_empty());
    // Panic-0 contract: an ordinary parse failure is not a contained panic,
    // so neither the summary's `panicked` key nor the failure entry's
    // `panic_location` key may appear (docs/cli.html#json-output).
    assert!(
        v.get("panicked").is_none(),
        "a batch without contained panics must omit the panicked key: {v}"
    );
    assert!(
        failed_entry.get("panic_location").is_none(),
        "a regular failure must not carry a panic_location: {failed_entry}"
    );
}

#[test]
fn e2e_cli_golden_batch_dry_run_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.pdf");
    let second = dir.path().join("second.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&first, &raw).unwrap();
    std::fs::write(&second, &raw).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        first.to_str().unwrap(),
        second.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "batch dry-run text",
        GOLDEN_BATCH_DRY_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        "--format",
        "json",
        first.to_str().unwrap(),
        second.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_golden_streams(
        "batch dry-run json",
        GOLDEN_BATCH_DRY_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
    // Panic-0 contract: with no contained panic the summary omits the
    // `panicked` key entirely (docs/cli.html#json-output).
    let v: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert!(
        v.get("panicked").is_none(),
        "panic-0 batch dry-run summary must omit the panicked key: {v}"
    );
}

#[test]
fn e2e_cli_golden_quiet_suppresses_text_but_not_json() {
    // Text mode: quiet silences stdout and stderr for single and batch runs.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    let second = dir.path().join("first.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&input, &raw).unwrap();
    std::fs::write(&second, &raw).unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "-q",
        input.to_str().unwrap(),
        "-o",
        dir.path().join("out.pdf").to_str().unwrap(),
    ]);
    assert!(ok);
    assert!(stdout.is_empty(), "quiet single stdout: {stdout:?}");
    assert!(stderr.is_empty(), "quiet single stderr: {stderr:?}");

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "-q",
        input.to_str().unwrap(),
        second.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(ok);
    assert!(stdout.is_empty(), "quiet batch stdout: {stdout:?}");
    assert!(stderr.is_empty(), "quiet batch stderr: {stderr:?}");

    // JSON mode: quiet has no effect (machine-readable output is preserved).
    // Fresh temp dir so the JSON runs may write their default-named outputs.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, &raw).unwrap();

    let (stdout, _stderr, ok) = run_cli_bytes(&[
        "-q",
        "--format",
        "json",
        input.to_str().unwrap(),
        "-o",
        dir.path().join("out.pdf").to_str().unwrap(),
    ]);
    assert!(ok);
    assert_eq!(
        golden_normalize(&stdout, dir.path()),
        GOLDEN_SINGLE_RUN_JSON
    );

    let (stdout, _stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        "--format",
        "json",
        "-q",
        input.to_str().unwrap(),
    ]);
    assert!(ok);
    assert_eq!(
        golden_normalize(&stdout, dir.path()),
        GOLDEN_SINGLE_DRY_RUN_JSON
    );
}

#[test]
fn e2e_cli_golden_apply_rename_dry_run_note_bytes_are_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        "--suggest-metadata",
        "--apply-rename",
        input.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    // The note is a stderr-only addition; stdout matches the plain dry run.
    assert_golden_streams(
        "apply-rename dry-run note",
        GOLDEN_SINGLE_DRY_RUN_TEXT,
        GOLDEN_APPLY_RENAME_DRY_RUN_NOTE,
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn e2e_cli_golden_structure_survives_telemetry_changes() {
    // Auxiliary structure assert, running next to the byte pins without
    // altering any golden constant: the same runs, compared with detector
    // telemetry values masked out on both sides (see `mask_telemetry`). A
    // detector precision or fixture-pixel change fails the byte pins while
    // this test stays green, so a failure here means the report structure
    // itself moved. Covers every telemetry-dependent golden constant; the
    // structure-only goldens (batch success/mixed text, the apply-rename
    // note) are fully pinned by their byte tests.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        input.to_str().unwrap(),
        "-o",
        dir.path().join("out.pdf").to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "single run text",
        GOLDEN_SINGLE_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    // Fresh temp dir per scenario: the goldens pin the output file name, so
    // runs sharing a directory would collide on `out.pdf`.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.pdf");
    std::fs::write(&input, build_e2e_sample_pdf()).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        input.to_str().unwrap(),
        "-o",
        dir.path().join("out.pdf").to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "single run json",
        GOLDEN_SINGLE_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    let (stdout, stderr, ok) = run_cli_bytes(&["--dry-run", input.to_str().unwrap()]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "single dry-run text",
        GOLDEN_SINGLE_DRY_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    let (stdout, stderr, ok) =
        run_cli_bytes(&["--dry-run", "--format", "json", input.to_str().unwrap()]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "single dry-run json",
        GOLDEN_SINGLE_DRY_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    // Batch scenarios: per-file entries and the summary, success and mixed.
    // Fresh temp dir per scenario (byte tests do the same): the goldens pin
    // the default output names under odir, so runs sharing a directory
    // would collide on `first_single.pdf`.
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("first.pdf");
    let sample = dir.path().join("sample.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&good, &raw).unwrap();
    std::fs::write(&sample, &raw).unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        sample.to_str().unwrap(),
        good.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "batch success json",
        GOLDEN_BATCH_SUCCESS_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("first.pdf");
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&good, build_e2e_sample_pdf()).unwrap();
    std::fs::write(&broken, b"not a pdf").unwrap();
    let out_dir = dir.path().join("odir");
    std::fs::create_dir(&out_dir).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--format",
        "json",
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
        "--output-dir",
        out_dir.to_str().unwrap(),
    ]);
    assert!(!ok, "batch with a failure must exit non-zero");
    assert_masked_streams(
        "batch mixed json",
        GOLDEN_BATCH_MIXED_JSON,
        GOLDEN_BATCH_MIXED_JSON_STDERR,
        dir.path(),
        &stdout,
        &stderr,
    );

    // Fresh temp dir for the dry-run scenarios: their goldens pin
    // first.pdf / second.pdf as the two inputs.
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("first.pdf");
    let sample = dir.path().join("second.pdf");
    let raw = build_e2e_sample_pdf();
    std::fs::write(&good, &raw).unwrap();
    std::fs::write(&sample, &raw).unwrap();

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        good.to_str().unwrap(),
        sample.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "batch dry-run text",
        GOLDEN_BATCH_DRY_RUN_TEXT,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );

    let (stdout, stderr, ok) = run_cli_bytes(&[
        "--dry-run",
        "--format",
        "json",
        good.to_str().unwrap(),
        sample.to_str().unwrap(),
    ]);
    assert!(ok, "stderr: {}", String::from_utf8_lossy(&stderr));
    assert_masked_streams(
        "batch dry-run json",
        GOLDEN_BATCH_DRY_RUN_JSON,
        "",
        dir.path(),
        &stdout,
        &stderr,
    );
}

#[test]
fn golden_normalize_absorbs_macos_var_aliases_into_one_placeholder() {
    // macOS exposes the same temp directory as /var/... and /private/var/...
    // (the /private/var symlink). The CLI prints paths verbatim, so whichever
    // alias the environment handed us must normalize to the same @@TMP@@
    // placeholder or every golden would break on alias spelling alone.
    let dir = std::path::Path::new("/var/folders/ab/cd");
    assert_eq!(
        golden_normalize(b"/var/folders/ab/cd/in.pdf", dir),
        "@@TMP@@/in.pdf"
    );
    assert_eq!(
        golden_normalize(b"/private/var/folders/ab/cd/in.pdf", dir),
        "@@TMP@@/in.pdf"
    );
    // Both aliases inside one stream (e.g. an error quoting a canonicalized
    // path next to a verbatim one) normalize independently.
    assert_eq!(
        golden_normalize(
            b"compare /var/folders/ab/cd/in.pdf vs /private/var/folders/ab/cd/in.pdf",
            dir
        ),
        "compare @@TMP@@/in.pdf vs @@TMP@@/in.pdf"
    );
    // Non-/var prefixes keep the plain replacement behavior, including
    // Windows drive paths after separator unification.
    let win = std::path::Path::new("C:/temp/run");
    assert_eq!(
        golden_normalize(b"C:\\temp\\run\\in.pdf", win),
        "@@TMP@@/in.pdf"
    );
    let unix = std::path::Path::new("/tmp/run-xyz");
    assert_eq!(
        golden_normalize(b"/tmp/run-xyz/in.pdf", unix),
        "@@TMP@@/in.pdf"
    );
}
