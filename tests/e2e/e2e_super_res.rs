//! CLI end-to-end tests for `--super-res` and `--super-res-model-dir`.
//!
//! Default CI tests run completely offline with synthetic model errors. Real ONNX inference
//! runs only when `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` points to the official v0.1.0 model.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::clean::super_res_model_store::{SUPER_RES_FILE_NAME, SUPER_RES_SIZE_BYTES};
use pdfukei::splitter::read_page_effective_box;

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

fn build_single_scan_pdf() -> Vec<u8> {
    let (w, h) = (240u32, 320u32);
    let mut pixels = vec![232u8; (w * h) as usize];
    for row in 0..8u32 {
        let y0 = 32 + row * 30;
        for y in y0..(y0 + 4) {
            for x in 24..(w - 24) {
                pixels[(y * w + x) as usize] = 45;
            }
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&pixels).unwrap();
    let compressed = enc.finish().unwrap();

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut img_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => w as i64,
            "Height" => h as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        },
        compressed,
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                (w as i64).into(),
                0.into(),
                0.into(),
                (h as i64).into(),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec!["Im0".into()]),
        Operation::new("Q", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), (w as i64).into(), (h as i64).into()],
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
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
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn cli_super_res_rejects_missing_empty_wrong_size_and_tampered_model_dir_without_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in.pdf");
    let output = tmp.path().join("out.pdf");
    std::fs::write(&input, build_single_scan_pdf()).unwrap();

    let missing = tmp.path().join("does-not-exist");
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let wrong_size = tmp.path().join("wrong-size");
    std::fs::create_dir_all(&wrong_size).unwrap();
    std::fs::write(wrong_size.join(SUPER_RES_FILE_NAME), b"short").unwrap();
    let tampered = tmp.path().join("tampered");
    std::fs::create_dir_all(&tampered).unwrap();
    std::fs::write(
        tampered.join(SUPER_RES_FILE_NAME),
        vec![0x55u8; SUPER_RES_SIZE_BYTES as usize],
    )
    .unwrap();

    for bad_dir in [&missing, &empty, &wrong_size, &tampered] {
        let out = Command::new(pdfukei_bin())
            .env_remove("PDFUKEI_SUPER_RES_MODEL_DIR")
            .args([
                "--no-split",
                "--super-res",
                "--super-res-model-dir",
                bad_dir.to_str().unwrap(),
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei");
        assert!(
            !out.status.success(),
            "expected failure for {}",
            bad_dir.display()
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.to_ascii_lowercase().contains("super-resolution")
                || stderr.to_ascii_lowercase().contains("model"),
            "unexpected stderr for {}: {stderr}",
            bad_dir.display()
        );
        assert!(
            !output.exists(),
            "output PDF must not be created on failure"
        );
    }
}

#[test]
fn cli_super_res_offline_without_cache_fails_fast_without_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in.pdf");
    let output = tmp.path().join("out.pdf");
    let cache_home = tmp.path().join("cache");
    std::fs::write(&input, build_single_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .env("PDFUKEI_SUPER_RES_OFFLINE", "1")
        .env("XDG_CACHE_HOME", &cache_home)
        .env("HOME", tmp.path())
        .env("LOCALAPPDATA", &cache_home)
        .env_remove("PDFUKEI_SUPER_RES_MODEL_DIR")
        .args([
            "--no-split",
            "--super-res",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("offline mode is active"), "{stderr}");
    assert!(!output.exists());
}

#[test]
fn cli_super_res_dry_run_with_bad_model_fails_fast_and_writes_no_file() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in.pdf");
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::write(&input, build_single_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--super-res",
            "--super-res-model-dir",
            empty.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    assert!(!tmp.path().join("in_single.pdf").exists());
}

#[test]
fn cli_without_super_res_preserves_overwrite_and_same_input_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in.pdf");
    let output = tmp.path().join("out.pdf");
    std::fs::write(&input, build_single_scan_pdf()).unwrap();

    let same = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--force",
            input.to_str().unwrap(),
            "-o",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!same.status.success());

    std::fs::write(&output, b"existing").unwrap();
    let exists = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!exists.status.success());
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
}

fn first_page_image_stream(doc: &Document) -> &Stream {
    let page_id = *doc.get_pages().values().next().unwrap();
    let page_dict = doc.get_dictionary(page_id).unwrap();
    let res_obj = page_dict.get(b"Resources").unwrap();
    let res_dict = match res_obj {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let xobjs = res_dict.get(b"XObject").unwrap().as_dict().unwrap();
    let (_, first_ref) = xobjs.iter().next().unwrap();
    doc.get_object(first_ref.as_reference().unwrap())
        .unwrap()
        .as_stream()
        .unwrap()
}

#[test]
fn cli_super_res_real_model_opt_in() {
    let Some(model_dir) = std::env::var_os("PDFUKEI_REAL_SUPER_RES_MODEL_DIR").map(PathBuf::from)
    else {
        eprintln!(
            "skipped: set PDFUKEI_REAL_SUPER_RES_MODEL_DIR to run real doc-restoration 2x e2e"
        );
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in.pdf");
    std::fs::write(&input, build_single_scan_pdf()).unwrap();

    let run = |name: &str, extra: &[&str]| -> (Vec<u8>, i64, i64) {
        let output = tmp.path().join(name);
        let mut args = vec![
            "--no-split",
            "--super-res",
            "--super-res-model-dir",
            model_dir.to_str().unwrap(),
            "--clean-dpi",
            "144",
        ];
        args.extend_from_slice(extra);
        args.extend_from_slice(&[input.to_str().unwrap(), "-o", output.to_str().unwrap()]);
        let out = Command::new(pdfukei_bin())
            .args(&args)
            .output()
            .expect("run pdfukei");
        assert!(
            out.status.success(),
            "{name} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let doc = Document::load(&output).unwrap();
        let page_id = *doc.get_pages().values().next().unwrap();
        let box_pt = read_page_effective_box(&doc, page_id).unwrap();
        assert!((box_pt.width() - 240.0).abs() < 1e-6);
        assert!((box_pt.height() - 320.0).abs() < 1e-6);
        let stream = first_page_image_stream(&doc);
        let w = stream.dict.get(b"Width").unwrap().as_i64().unwrap();
        let h = stream.dict.get(b"Height").unwrap().as_i64().unwrap();
        assert_eq!((w, h), (480, 640), "{name}: expected exact 2x dimensions");
        (stream.content.clone(), w, h)
    };

    // Two consecutive default runs (threads: 0 -> row-parallel enabled in doc-restoration 0.4.x)
    // must produce byte-identical embedded image streams.
    let (run1, _, _) = run("out-default-1.pdf", &[]);
    let (run2, _, _) = run("out-default-2.pdf", &[]);
    assert_eq!(
        run1, run2,
        "default 2x super-res output must be deterministic"
    );

    // FullPage mode (--no-protect-figures) must also succeed and stay deterministic.
    let (fp1, _, _) = run("out-fullpage-1.pdf", &["--no-protect-figures"]);
    let (fp2, _, _) = run("out-fullpage-2.pdf", &["--no-protect-figures"]);
    assert_eq!(
        fp1, fp2,
        "--no-protect-figures 2x super-res output must be deterministic"
    );
}

fn build_multi_page_scan_pdf(page_count: usize) -> Vec<u8> {
    let mut doc = Document::load_mem(&build_single_scan_pdf()).expect("load scan fixture");
    let first_page_id = *doc.get_pages().values().next().expect("fixture page");
    let base_dict = doc.get_dictionary(first_page_id).unwrap().clone();
    let pages_id = doc
        .get_dictionary(first_page_id)
        .unwrap()
        .get(b"Parent")
        .unwrap()
        .as_reference()
        .unwrap();
    let mut kids = vec![Object::Reference(first_page_id)];
    for _ in 1..page_count {
        let id = doc.add_object(Object::Dictionary(base_dict.clone()));
        kids.push(Object::Reference(id));
    }
    let pages_dict = doc.get_dictionary_mut(pages_id).unwrap();
    pages_dict.set("Kids", Object::Array(kids));
    pages_dict.set("Count", Object::Integer(page_count as i64));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

fn all_page_image_streams(doc: &Document) -> Vec<(Vec<u8>, i64, i64)> {
    doc.get_pages()
        .values()
        .map(|page_id| {
            let page_dict = doc.get_dictionary(*page_id).unwrap();
            let res_obj = page_dict.get(b"Resources").unwrap();
            let res_dict = match res_obj {
                Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
                Object::Dictionary(d) => d,
                other => panic!("unexpected Resources: {other:?}"),
            };
            let xobjs = res_dict.get(b"XObject").unwrap().as_dict().unwrap();
            let (_, first_ref) = xobjs.iter().next().unwrap();
            let stream = doc
                .get_object(first_ref.as_reference().unwrap())
                .unwrap()
                .as_stream()
                .unwrap();
            let w = stream.dict.get(b"Width").unwrap().as_i64().unwrap();
            let h = stream.dict.get(b"Height").unwrap().as_i64().unwrap();
            (stream.content.clone(), w, h)
        })
        .collect()
}

#[test]
fn cli_super_res_multi_page_real_model_is_deterministic() {
    let Some(model_dir) = std::env::var_os("PDFUKEI_REAL_SUPER_RES_MODEL_DIR").map(PathBuf::from)
    else {
        eprintln!(
            "skipped: set PDFUKEI_REAL_SUPER_RES_MODEL_DIR to run real doc-restoration 4p e2e"
        );
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("in4.pdf");
    std::fs::write(&input, build_multi_page_scan_pdf(4)).unwrap();

    let run = |name: &str| -> Vec<(Vec<u8>, i64, i64)> {
        let output = tmp.path().join(name);
        let out = Command::new(pdfukei_bin())
            .args([
                "--no-split",
                "--super-res",
                "--super-res-model-dir",
                model_dir.to_str().unwrap(),
                "--clean-dpi",
                "144",
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei");
        assert!(
            out.status.success(),
            "{name} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let doc = Document::load(&output).unwrap();
        let streams = all_page_image_streams(&doc);
        assert_eq!(streams.len(), 4);
        for (idx, (_, w, h)) in streams.iter().enumerate() {
            assert_eq!((*w, *h), (480, 640), "{name} page {}: expected 2x", idx + 1);
        }
        streams
    };

    let run1 = run("out-4p-1.pdf");
    let run2 = run("out-4p-2.pdf");
    assert_eq!(
        run1, run2,
        "4-page parallel super-res must be deterministic"
    );
}
