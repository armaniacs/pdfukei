//! Integration tests for PBI-20: structured Markdown/HTML OCR sidecars.
//!
//! Uses deterministic synthetic PDF pages and fake OCR lines only; verifies
//! the sidecar content, fallback rules, HTML escaping, original PDF
//! immutability, and that `--ocr` output PDF bytes do not change when a
//! sidecar is requested.

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::ocr::model_store::OcrModelSource;
use pdfukei::ocr::sidecar::validate_sidecar_output;
use pdfukei::ocr::{OcrDocumentResult, OcrPageResult, OcrTextLine};
use pdfukei::pdf_text::TextEmbedMode;
use pdfukei::pipeline::{commit_document, commit_document_with_sidecar};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};
use sha2::{Digest, Sha256};

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn build_two_portrait_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kid_refs = Vec::new();
    for page_idx in 0..2 {
        let mut ops = Vec::new();
        for row in 0..4 {
            let y = 120.0 + row as f64 * 110.0;
            ops.push(Operation::new("g", vec![Object::Real(0.15)]));
            ops.push(Operation::new(
                "re",
                vec![
                    Object::Real(60.0),
                    Object::Real(y + page_idx as f64 * 5.0),
                    Object::Real(480.0),
                    Object::Real(24.0),
                ],
            ));
            ops.push(Operation::new("f", vec![]));
        }
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 900.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kid_refs.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kid_refs,
            "Count" => 2,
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

fn line(
    text: &str,
    confidence: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    vertical: bool,
) -> OcrTextLine {
    OcrTextLine {
        text: text.to_string(),
        confidence,
        vertical,
        quad: [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        polygon: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
    }
}

fn build_ocr_result(report: &pdfukei::splitter::SplitReport) -> OcrDocumentResult {
    assert_eq!(report.output_layout.len(), 2);
    let mut page1_lines = vec![
        line(
            "ぼやけたスキャンの見出し",
            0.99,
            60.0,
            20.0,
            620.0,
            60.0,
            false,
        ),
        line("本文のいちぎょうめ", 0.99, 60.0, 150.0, 420.0, 34.0, false),
        line("本文のにぎょうめ", 0.99, 60.0, 195.0, 420.0, 34.0, false),
        line("本文のさんぎょうめ", 0.98, 60.0, 500.0, 420.0, 34.0, false),
        line("低しんらいの行", 0.70, 60.0, 560.0, 300.0, 34.0, false),
        line("123 + 456 = 579", 0.99, 60.0, 640.0, 420.0, 34.0, false),
        line("x + y = 10", 0.99, 60.0, 700.0, 420.0, 34.0, false),
        line(
            "本文<script>alert('x')</script>&\"",
            0.99,
            60.0,
            760.0,
            620.0,
            34.0,
            false,
        ),
        line(
            "参考 https://example.com/a?b=1 と file:///Users/x です",
            0.99,
            60.0,
            820.0,
            620.0,
            34.0,
            false,
        ),
    ];
    // 3x3 short numeric cell grid -> treated as a table and omitted.
    for row in 0..3 {
        for col in 0..3 {
            page1_lines.push(line(
                &format!("{}{}", row + 1, col + 1),
                1.0,
                60.0 + col as f64 * 210.0,
                860.0 + row as f64 * 60.0,
                120.0,
                34.0,
                false,
            ));
        }
    }
    let page2_lines = vec![
        line("たてがきのいちれつめ", 0.99, 760.0, 80.0, 50.0, 360.0, true),
        line("たてがきのにれつめ", 0.99, 650.0, 80.0, 50.0, 360.0, true),
        line("あかいもじ", 0.99, 120.0, 300.0, 260.0, 34.0, false),
    ];
    let p1 = &report.output_layout[0];
    let p2 = &report.output_layout[1];
    let page1_count = page1_lines.len();
    let page2_count = page2_lines.len();
    OcrDocumentResult {
        engine: "orono-tiny".to_string(),
        model: "tiny".to_string(),
        model_source: OcrModelSource::ExplicitDir,
        min_score: 0.5,
        total_lines: page1_count + page2_count,
        pages: vec![
            OcrPageResult {
                output_page_number: p1.output_page_number,
                source_input_page: p1.source_input_page,
                image_width_px: 1000,
                image_height_px: 1500,
                crop_box: p1.crop_box,
                rotation_degrees: p1.rotation.degrees(),
                vertical_layout: false,
                lines: page1_lines,
            },
            OcrPageResult {
                output_page_number: p2.output_page_number,
                source_input_page: p2.source_input_page,
                image_width_px: 1000,
                image_height_px: 1500,
                crop_box: p2.crop_box,
                rotation_degrees: p2.rotation.degrees(),
                vertical_layout: true,
                lines: page2_lines,
            },
        ],
    }
}

fn render_sidecar_for_test() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    Vec<u8>,
    Document,
    pdfukei::splitter::SplitReport,
    OcrDocumentResult,
) {
    let dir = tempfile::tempdir().unwrap();
    let original = build_two_portrait_pdf();
    let input_path = dir.path().join("scan.pdf");
    std::fs::write(&input_path, &original).unwrap();
    let (doc, report) = split_pdf_bytes(original.clone(), &SplitOptions::default()).unwrap();
    assert_eq!(report.output_pages, 2);
    let ocr = build_ocr_result(&report);
    (dir, input_path, original, doc, report, ocr)
}

#[test]
fn sidecar_commit_preserves_input_pdf_and_base_output_bytes() {
    let (dir, input_path, original, doc, report, ocr) = render_sidecar_for_test();
    let input_sha = sha256_hex(&original);
    let plain_out = dir.path().join("plain_single.pdf");
    let side_out = dir.path().join("side_single.pdf");
    let sidecar_dir = dir.path().join("sidecars");

    let mut plain_doc = doc.clone();
    commit_document(
        &input_path,
        &plain_out,
        &mut plain_doc,
        &report,
        Some(&ocr),
        None,
        TextEmbedMode::KeepExisting,
    )
    .expect("baseline commit");

    let mut side_doc = doc.clone();
    let paths = commit_document_with_sidecar(
        &input_path,
        &side_out,
        &mut side_doc,
        &report,
        Some(&ocr),
        None,
        TextEmbedMode::KeepExisting,
        Some(&sidecar_dir),
        false,
    )
    .expect("sidecar commit")
    .expect("sidecar paths returned");
    assert_eq!(paths.markdown, sidecar_dir.join("scan.md"));
    assert_eq!(paths.html, sidecar_dir.join("scan.html"));

    assert_eq!(
        std::fs::read(&plain_out).unwrap(),
        std::fs::read(&side_out).unwrap(),
        "output PDF must be byte-identical with or without sidecar"
    );
    assert_eq!(
        sha256_hex(&std::fs::read(&input_path).unwrap()),
        input_sha,
        "input PDF must remain byte-identical"
    );

    let md = std::fs::read_to_string(&paths.markdown).unwrap();
    let html = std::fs::read_to_string(&paths.html).unwrap();
    assert!(md.contains("> 注記:"));
    assert!(md.contains("ルビ・色・図版"));
    assert!(md.contains("原本 PDF"));
    assert!(md.contains("# ぼやけたスキャンの見出し"));
    assert!(md.contains("本文のいちぎょうめ  \n本文のにぎょうめ"));
    let prose2 = md.find("本文のさんぎょうめ").unwrap();
    let numeric = md.find("123 + 456 = 579").unwrap();
    assert!(prose2 < numeric);
    assert!(md.contains("<div data-writing-mode=\"vertical-rl\">"));
    assert!(md.contains("たてがきのいちれつめ"));
    assert!(md.contains("たてがきのにれつめ"));
    let v1 = md.find("たてがきのいちれつめ").unwrap();
    let v2 = md.find("たてがきのにれつめ").unwrap();
    assert!(v1 < v2, "vertical reading order must be preserved");
    assert!(md.contains("あかいもじ"));
    // Fallback omissions: low-confidence line + math line + 9 grid cells.
    assert!(md.contains("不確実な OCR 行 11 件を省略"), "{md}");
    assert!(!md.contains("低しんらいの行"));
    assert!(!md.contains("x + y = 10"));
    // HTML escaping and link neutralisation.
    assert!(html.contains("<html lang=\"ja\">"));
    assert!(html.contains("data-layout=\"horizontal\""));
    let page2_article = html
        .split("<article ")
        .find(|part| part.contains("data-layout=\"vertical\""))
        .expect("vertical article");
    assert!(page2_article.contains("data-writing-mode=\"vertical-rl\""));
    assert!(html.contains("<aside class=\"ocr-uncertain\" role=\"note\">"));
    assert!(html.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;&amp;&quot;"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("file:///"));
    assert!(!md.contains("https://"));
    assert!(!md.contains("file:///"));
    assert!(html.contains("&#58;//"));
    assert!(md.contains("&#58;//"));

    // Existing sidecars require force when re-committing.
    let refused = commit_document_with_sidecar(
        &input_path,
        &dir.path().join("refused_single.pdf"),
        &mut doc.clone(),
        &report,
        Some(&ocr),
        None,
        TextEmbedMode::KeepExisting,
        Some(&sidecar_dir),
        false,
    );
    assert!(matches!(
        refused,
        Err(pdfukei::PdfukeiError::OutputExists { .. })
    ));
    assert!(!dir.path().join("refused_single.pdf").exists());
    assert_eq!(std::fs::read_to_string(&paths.markdown).unwrap(), md);
}

#[test]
fn sidecar_validation_failure_never_writes_pdf_or_touches_existing_output() {
    let (dir, input_path, original, doc, report, ocr) = render_sidecar_for_test();
    let sidecar_file = dir.path().join("sidecar-is-a-file");
    std::fs::write(&sidecar_file, b"keep").unwrap();
    let output = dir.path().join("should_not_exist_single.pdf");
    let err = commit_document_with_sidecar(
        &input_path,
        &output,
        &mut doc.clone(),
        &report,
        Some(&ocr),
        None,
        TextEmbedMode::KeepExisting,
        Some(&sidecar_file),
        false,
    )
    .expect_err("a regular file is not a valid sidecar directory");
    assert!(matches!(err, pdfukei::PdfukeiError::Sidecar(_)));
    assert!(!output.exists());
    assert_eq!(std::fs::read(&sidecar_file).unwrap(), b"keep");
    assert!(matches!(
        validate_sidecar_output(&input_path, &sidecar_file, true),
        Err(pdfukei::PdfukeiError::Sidecar(_))
    ));

    // Existing output is preserved when sidecar validation fails even with force.
    let existing_output = dir.path().join("existing_single.pdf");
    std::fs::write(&existing_output, b"old pdf bytes").unwrap();
    let err = commit_document_with_sidecar(
        &input_path,
        &existing_output,
        &mut doc.clone(),
        &report,
        Some(&ocr),
        None,
        TextEmbedMode::KeepExisting,
        Some(&sidecar_file),
        true,
    )
    .expect_err("invalid sidecar destination must fail before saving");
    assert!(matches!(err, pdfukei::PdfukeiError::Sidecar(_)));
    assert_eq!(std::fs::read(&existing_output).unwrap(), b"old pdf bytes");
    assert_eq!(std::fs::read(&input_path).unwrap(), original);
}

#[test]
fn sidecar_commit_without_ocr_result_fails_without_output() {
    let (dir, input_path, _original, doc, report, _ocr) = render_sidecar_for_test();
    let output = dir.path().join("no_ocr_single.pdf");
    let sidecar_dir = dir.path().join("sidecars-no-ocr");
    let err = commit_document_with_sidecar(
        &input_path,
        &output,
        &mut doc.clone(),
        &report,
        None,
        None,
        TextEmbedMode::KeepExisting,
        Some(&sidecar_dir),
        false,
    )
    .expect_err("sidecar requires OCR result");
    assert!(matches!(err, pdfukei::PdfukeiError::Sidecar(_)));
    assert!(!output.exists());
    assert!(!sidecar_dir.exists());
}
