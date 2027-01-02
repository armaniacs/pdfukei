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
use pdfukei::metadata::{read_info_metadata_string, read_xmp_metadata};

use crate::common::ocr_model::{build_spread_scan_pdf, write_synthetic_ppocrv6_dir};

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
    assert_eq!(meta["category"], "その他・一時保管");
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
fn e2e_suggest_metadata_embeds_xmp_dc_subject_and_info_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan_with_xmp.pdf");
    let output = dir.path().join("out_xmp.pdf");

    // Build an input PDF that already has an XMP packet with an existing tag
    // and unrelated properties so we verify merge + preservation end-to-end.
    write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
    let mut seeded = Document::load(&input).unwrap();
    let existing_xmp = "\
<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">
  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">
    <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">
      <xmp:CreatorTool>ExistingScanner</xmp:CreatorTool>
    </rdf:Description>
    <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">
      <dc:subject>
        <rdf:Bag>
          <rdf:li>既存タグ</rdf:li>
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end=\"w\"?>";
    let meta_id = seeded.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        existing_xmp.as_bytes().to_vec(),
    ));
    let root_id = seeded.trailer.get(b"Root").unwrap().as_reference().unwrap();
    seeded
        .get_dictionary_mut(root_id)
        .unwrap()
        .set("Metadata", Object::Reference(meta_id));
    seeded.save(&input).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "heuristic",
            "--format",
            "json",
            "-o",
            output.to_str().unwrap(),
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
    let category = json["metadata"]["category"].as_str().unwrap();
    let summary = json["metadata"]["summary"].as_str().unwrap();
    assert_eq!(category, "その他・一時保管");
    assert!(!summary.is_empty());

    let out_doc = Document::load(&output).expect("load output PDF");
    let xmp = read_xmp_metadata(&out_doc).expect("output PDF must have XMP /Metadata");
    assert!(
        xmp.contains("<xmp:CreatorTool>ExistingScanner</xmp:CreatorTool>"),
        "existing unrelated XMP properties must be preserved"
    );
    let cat_pos = xmp
        .find("<rdf:li>その他・一時保管</rdf:li>")
        .expect("master category must be in dc:subject");
    let existing_pos = xmp
        .find("<rdf:li>既存タグ</rdf:li>")
        .expect("existing dc:subject tag must be preserved");
    assert!(
        cat_pos < existing_pos,
        "master category must be the first dc:subject entry"
    );
    assert!(
        xmp.contains("<pdf:Keywords>その他・一時保管, 既存タグ</pdf:Keywords>"),
        "pdf:Keywords must stay synced with dc:subject"
    );
    assert!(
        xmp.contains("<dc:description>"),
        "dc:description must be written when summary is non-empty"
    );

    assert_eq!(
        read_info_metadata_string(&out_doc, b"Keywords").as_deref(),
        Some("その他・一時保管, 既存タグ")
    );
    assert_eq!(
        read_info_metadata_string(&out_doc, b"Subject").as_deref(),
        Some(summary)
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
fn e2e_batch_apply_rename_failed_file_releases_its_suggested_name() {
    // PBI 25: a file that reserves the suggested name and then fails at the
    // sidecar write must not haunt later files with a needless `_2` suffix.
    //
    // The failure is injected after the rename reservation and before any PDF
    // byte is written. The blocker must survive the CLI pre-flight
    // (`validate_ocr_sidecar_outputs` stats every input's sidecar targets
    // before the batch starts), so a directory at a sidecar path cannot be
    // used here; instead file a's stem is long enough that its sidecar *temp*
    // sibling (`.<name>.tmp-sidecar-<token>`, ~45 bytes longer) exceeds the
    // per-component 255-byte name limit while the target itself stats fine.
    // Staging the sidecar for a therefore fails at temp-file creation, after
    // the reservation and before the PDF save. Both inputs carry the same
    // content, so the heuristic suggests the same name for both and the
    // collision-avoidance path is exercised end to end.
    let dir = tempfile::tempdir().unwrap();
    let long_stem = "a".repeat(240);
    write_text_pdf(
        &dir.path().join(format!("{long_stem}.pdf")),
        &["Seikyu-sho", "2026-12-09"],
    );
    write_text_pdf(&dir.path().join("b.pdf"), &["Seikyu-sho", "2026-12-09"]);
    let out_dir = dir.path().join("out");
    let sidecar_dir = dir.path().join("sidecars");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::create_dir_all(&sidecar_dir).unwrap();
    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    let out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--suggest-metadata",
            "--apply-rename",
            "--ai-provider",
            "heuristic",
            "--output-dir",
            out_dir.to_str().unwrap(),
            "--ocr-sidecar",
            sidecar_dir.to_str().unwrap(),
            "--format",
            "json",
            dir.path()
                .join(format!("{long_stem}.pdf"))
                .to_str()
                .unwrap(),
            dir.path().join("b.pdf").to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        !out.status.success(),
        "file a's write failure must fail the batch: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid JSON summary ({err}): stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    let failed = results
        .iter()
        .find(|r| r["file_name"] != "b.pdf")
        .expect("file a entry");
    assert_eq!(failed["ok"], false, "file a must be the failed one");
    assert_eq!(
        failed["output"],
        serde_json::Value::Null,
        "file a must not have written an output"
    );
    let succeeded = results
        .iter()
        .find(|r| r["file_name"] == "b.pdf")
        .expect("file b entry");
    assert_eq!(succeeded["ok"], true, "file b must succeed");
    let b_output = succeeded["output"].as_str().unwrap();
    assert!(
        !b_output.contains("_2"),
        "the failed file must not force a _2 suffix onto b: {b_output}"
    );
    let pdfs: Vec<String> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(pdfs.len(), 1, "only file b's PDF may exist: {pdfs:?}");
    assert!(!pdfs[0].contains("_2"));
    assert!(
        !sidecar_dir.join(format!("{long_stem}.md")).exists(),
        "file a must not have written a sidecar"
    );
    assert!(sidecar_dir.join("b.md").is_file());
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
            "--ocr-engine",
            "pp-ocrv6",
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

fn encode_utf16be_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFE, 0xFF]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes
}

fn write_multipage_utf16_pdf(path: &Path, pages: &[&[&str]]) {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::with_capacity(pages.len());

    for lines in pages {
        let mut ops = vec![Operation::new("BT", vec![])];
        for (i, line) in lines.iter().enumerate() {
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(
                    encode_utf16be_with_bom(line),
                    lopdf::StringFormat::Hexadecimal,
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
        kids.push(Object::Reference(page_id));
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => pages.len() as i64,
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

#[test]
fn e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow() {
    if std::env::var("PDFUKEI_TEST_REAL_APPLE").as_deref() != Ok("1") {
        eprintln!("skipping real Apple Intelligence E2E; set PDFUKEI_TEST_REAL_APPLE=1");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("shakai-mondai.pdf");
    let body_paragraph = "次の文章を読み、地形図と歴史年表および統計資料を参考にしながら、江戸時代から明治時代にかけての農業生産・交通網・都市人口の変化について説明しなさい。また、令和3年10月1日現在の都道府県別人口データと比較し、地域ごとの産業構造の違いが生活様式や環境保全に与えた影響を具体例を挙げて論じなさい。";
    let body_block: Vec<String> = (1..=4)
        .map(|i| format!("問{i} {body_paragraph}"))
        .collect();
    let body_refs: Vec<&str> = body_block.iter().map(String::as_str).collect();
    let page1: &[&str] = &["16"];
    let page2: &[&str] = &[
        "江戸川学園取手中学校",
        "2026年度 入学試験問題（第1回）",
        "社会",
        "氏名",
        "受験番号",
        "1．試験開始の指示があるまで問題用紙を開けてはいけません。",
        "2．答えはすべて解答用紙に記入しなさい。",
    ];
    let page7: &[&str] = &[
        "下書き用（使っても使わなくてもかまいません）",
        "氏名",
        "受験番号",
        "評点",
        "問1",
    ];
    let page8: &[&str] = &[
        "江戸川学園取手中学校 2026年度 入学試験（第1回）",
        "社会 解答用紙",
        "氏名",
        "受験番号",
        "評点",
        "問1",
        "問2",
        "問3",
    ];
    let pages: Vec<&[&str]> = vec![
        page1,
        page2,
        body_refs.as_slice(),
        body_refs.as_slice(),
        body_refs.as_slice(),
        body_refs.as_slice(),
        page7,
        page8,
    ];
    let total_chars: usize = pages
        .iter()
        .flat_map(|p| p.iter())
        .map(|s| s.chars().count())
        .sum();
    assert!(
        total_chars >= 2500,
        "regression fixture must be >= 2500 chars, got {total_chars}"
    );
    write_multipage_utf16_pdf(&input, &pages);

    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "auto",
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
    assert_eq!(
        meta["provider_used"], "apple",
        "expected Apple Intelligence to succeed, got meta={meta:?}"
    );
    assert_eq!(
        meta.get("fallback_reason"),
        Some(&serde_json::Value::Null),
        "fallback_reason must be null, got meta={meta:?}"
    );
    assert_eq!(
        meta["category"], "試験・評価",
        "unexpected category in meta={meta:?}"
    );
    let filename = meta["suggested_filename"].as_str().unwrap_or("");
    let summary = meta["summary"].as_str().unwrap_or("");
    assert!(!filename.is_empty() && filename != "untitled", "{meta:?}");
    assert!(!summary.is_empty(), "{meta:?}");
}

#[test]
fn e2e_explicit_apple_never_silently_falls_back() {
    if std::env::var("PDFUKEI_TEST_REAL_APPLE").as_deref() != Ok("1") {
        eprintln!("skipping real Apple Intelligence E2E; set PDFUKEI_TEST_REAL_APPLE=1");
        return;
    }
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
