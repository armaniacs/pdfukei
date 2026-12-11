//! Architectural guards replacing former `AGENTS.md` / `docs/architecture.md` prose.
//!
//! Each test here enforces one former `ENFORCEABLE` invariant in code.
//! If any of these tests fail, fix the code — do not re-add prose.

use std::path::PathBuf;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Build a single wide landscape page (1000x600) with a uniform center
/// gutter shadow so the detector splits it into two halves.
fn build_wide_gutter_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut ops = Vec::new();
    for row in 0..10 {
        let y = 80.0 + (row as f32) * 44.0;
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(50.0),
                Object::Real(y),
                Object::Real(380.0),
                Object::Real(20.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(570.0),
                Object::Real(y),
                Object::Real(380.0),
                Object::Real(20.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }
    // Uniform gutter shadow x=480..520.
    ops.push(Operation::new("g", vec![Object::Real(0.72)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(480.0),
            Object::Real(0.0),
            Object::Real(40.0),
            Object::Real(600.0),
        ],
    ));
    ops.push(Operation::new("f", vec![]));

    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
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
    buf
}

fn resolve_contents_bytes(doc: &Document, page_id: lopdf::ObjectId) -> Vec<u8> {
    let dict = doc.get_dictionary(page_id).expect("page dict");
    let contents = dict.get(b"Contents").expect("Contents");
    let stream = match contents {
        Object::Reference(id) => doc
            .get_object(*id)
            .expect("deref Contents")
            .as_stream()
            .expect("Contents stream")
            .clone(),
        Object::Array(arr) => {
            assert_eq!(arr.len(), 1, "expected single content stream");
            doc.get_object(arr[0].as_reference().expect("ref"))
                .expect("deref")
                .as_stream()
                .expect("stream")
                .clone()
        }
        other => panic!("unexpected Contents shape: {other:?}"),
    };
    stream
        .decompressed_content()
        .expect("decompress content stream")
}

/// I1: splitting must be lossless — only `CropBox` is rewritten. Lossless
/// means image streams stay byte-identical (no recompression); content
/// streams are shared byte-for-byte by the split itself, but OCR Replace
/// mode (`--force-ocr`) may additionally drop text-showing operators.
#[test]
fn lossless_crop_split_shares_content_streams() {
    let input = build_wide_gutter_pdf();
    let input_doc = Document::load_mem(&input).unwrap();
    let input_page_id = *input_doc.get_pages().values().next().unwrap();
    let input_content = resolve_contents_bytes(&input_doc, input_page_id);

    let (out_doc, report) = split_pdf_bytes(input, &SplitOptions::default()).unwrap();
    assert_eq!(report.output_pages, 2, "wide gutter page must split");

    let mut out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
    out_pages.sort();
    assert_eq!(out_pages.len(), 2);
    for page_id in &out_pages {
        let out_content = resolve_contents_bytes(&out_doc, *page_id);
        assert_eq!(
            out_content, input_content,
            "output page {page_id:?} content stream must be byte-identical to input (no recompression)"
        );
    }

    // The two halves must differ only in CropBox.
    let box0 = pdfukei::splitter::read_page_effective_box(&out_doc, out_pages[0]).unwrap();
    let box1 = pdfukei::splitter::read_page_effective_box(&out_doc, out_pages[1]).unwrap();
    assert!(
        (box0.x1 - box1.x0).abs() < 1e-6 || (box1.x1 - box0.x0).abs() < 1e-6,
        "halves must tile the original width: {box0:?} vs {box1:?}"
    );
    assert_ne!(box0, box1, "halves must have distinct CropBoxes");
}

/// I3: pure-Rust build — no external system PDF library may be introduced.
#[test]
fn no_external_system_pdf_library_dependency() {
    for manifest in [
        manifest_dir().join("Cargo.toml"),
        manifest_dir().join("gui/src-tauri/Cargo.toml"),
    ] {
        let text = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|_| panic!("read {}", manifest.display()));
        for forbidden in ["libpdfium", "pdfium", "mupdf", "poppler", "pdfium-render"] {
            assert!(
                !text.to_lowercase().contains(forbidden),
                "forbidden system PDF dependency `{forbidden}` found in {}",
                manifest.display()
            );
        }
    }
}

/// I4: zero-build GUI frontend — `gui/dist/` must stay bundler-free.
#[test]
fn gui_frontend_stays_bundler_free() {
    let dist = manifest_dir().join("gui/dist");
    assert!(dist.join("app.js").is_file(), "gui/dist/app.js must exist");
    assert!(
        !dist.join("package.json").exists(),
        "gui/dist/package.json must not exist (zero-build frontend)"
    );
    assert!(
        !dist.join("node_modules").exists(),
        "gui/dist/node_modules must not exist (zero-build frontend)"
    );
    assert!(
        !manifest_dir().join("gui/package.json").exists(),
        "gui/package.json must not exist (zero-build frontend)"
    );
}

/// I6: CLI-first parity — every `PageOverride` action code must be reachable
/// from a CLI `--<code>-pages` flag, so the GUI can never offer an operation
/// the CLI (and therefore agents) cannot perform.
#[test]
fn cli_flags_cover_every_page_override_action() {
    use clap::CommandFactory;
    use pdfukei::cli::Cli;

    let flags: Vec<String> = Cli::command()
        .get_arguments()
        .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
        .collect();
    for code in ["split", "keep", "left", "right", "drop"] {
        let flag = format!("--{code}-pages");
        assert!(
            flags.iter().any(|f| f == &flag),
            "PageOverride `{code}` has no CLI flag (expected {flag}); CLI-first violated"
        );
    }
}

/// I5: CLI/GUI logic sharing — Tauri backend must reuse the root crate,
/// never reimplement detector/splitter logic.
#[test]
fn tauri_backend_reuses_core_crate_without_duplicate_logic() {
    let main_rs =
        std::fs::read_to_string(manifest_dir().join("gui/src-tauri/src/main.rs")).unwrap();
    assert!(
        main_rs.contains("use pdfukei::"),
        "gui/src-tauri/src/main.rs must import the core `pdfukei` crate"
    );
    for dup in [
        "fn split_pdf_bytes",
        "fn analyze_document",
        "mod detector",
        "mod splitter",
        "mod geometry",
    ] {
        assert!(
            !main_rs.contains(dup),
            "duplicate core logic `{dup}` must not appear in gui/src-tauri/src/main.rs"
        );
    }
    let gui_cargo =
        std::fs::read_to_string(manifest_dir().join("gui/src-tauri/Cargo.toml")).unwrap();
    assert!(
        gui_cargo.contains("pdfukei = { path ="),
        "pdfukei-gui must depend on the root `pdfukei` crate via path"
    );
}

/// Returns the native inference runtime dependencies in `[dependencies]` that are not optional.
fn native_runtime_violations(manifest_text: &str) -> Vec<String> {
    let deps = manifest_text
        .split("[dependencies]")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .expect("[dependencies] section");
    deps.lines()
        .filter(|line| {
            let name = line.split('=').next().unwrap_or("").trim();
            ["ort", "ort-sys", "onnxruntime"].contains(&name) && !line.contains("optional = true")
        })
        .map(str::to_string)
        .collect()
}

/// I6: a native inference runtime (ONNX Runtime) may only enter the build behind an optional feature,
/// so the default build stays pure Rust with a zero-build GUI.
#[test]
fn default_dependencies_have_no_native_inference_runtime() {
    let text = std::fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("read Cargo.toml");
    let violations = native_runtime_violations(&text);
    assert!(
        violations.is_empty(),
        "native inference runtime must be an optional dependency: {violations:?}"
    );
}

#[test]
fn native_runtime_guard_flags_only_non_optional_dependencies() {
    let bad =
        "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1\"\nort = \"2\"\n\n[features]\n";
    assert_eq!(
        native_runtime_violations(bad),
        vec!["ort = \"2\"".to_string()]
    );
    let ok = "[dependencies]\nort = { version = \"2\", optional = true }\n\n[features]\n";
    assert!(native_runtime_violations(ok).is_empty());
}

/// Apple Intelligence linkage parity — `cargo:rustc-link-arg` from the root
/// `build.rs` does NOT propagate to downstream crates, so `gui/src-tauri`
/// `build.rs` must emit the same two flags. Losing either in the GUI binary
/// (missing `@rpath/libswift_Concurrency.dylib`) aborts the process
/// (SIGABRT) inside FoundationModels type resolution on the first non-empty
/// `suggest_metadata` call with provider `auto`/`apple`.
#[test]
fn apple_bridge_linkage_parity_between_cli_and_gui() {
    for build_rs in [
        manifest_dir().join("build.rs"),
        manifest_dir().join("gui/src-tauri/build.rs"),
    ] {
        let text = std::fs::read_to_string(&build_rs)
            .unwrap_or_else(|_| panic!("read {}", build_rs.display()));
        assert!(
            text.contains("-Wl,-weak_framework,FoundationModels"),
            "{} must weak-link FoundationModels",
            build_rs.display()
        );
        assert!(
            text.contains("-Wl,-rpath,/usr/lib/swift"),
            "{} must add /usr/lib/swift to the runtime search path",
            build_rs.display()
        );
    }
}
