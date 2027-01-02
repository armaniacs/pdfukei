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
        let y = 80.0 + (row as f64) * 44.0;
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
    for code in [
        "split", "keep", "left", "right", "drop", "split_tb", "top", "bottom",
    ] {
        let flag = format!("--{}-pages", code.replace('_', "-"));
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

const NATIVE_RUNTIME_CRATES: [&str; 3] = ["ort", "ort-sys", "onnxruntime"];

#[derive(Default)]
struct ManifestDep {
    package: Option<String>,
    optional: bool,
    line: String,
}

impl ManifestDep {
    fn is_native_runtime(&self, key: &str) -> bool {
        NATIVE_RUNTIME_CRATES.contains(&key)
            || self
                .package
                .as_deref()
                .is_some_and(|p| NATIVE_RUNTIME_CRATES.contains(&p))
    }

    /// Fold one `key = value` fragment (whitespace-insensitive) into this dependency.
    fn absorb(&mut self, text: &str) {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains("optional=true") {
            self.optional = true;
        }
        if let Some(rest) = compact.split("package=\"").nth(1) {
            self.package = rest.split('"').next().map(str::to_string);
        }
    }
}

/// Collect `[dependencies]`-style entries (plain, `[target.*.dependencies]` and table form),
/// ignoring dev/build dependencies, plus the raw `[features]` entries.
fn parse_manifest(
    manifest_text: &str,
) -> (
    std::collections::BTreeMap<String, ManifestDep>,
    std::collections::BTreeMap<String, Vec<String>>,
) {
    use std::collections::BTreeMap;
    let mut deps: BTreeMap<String, ManifestDep> = BTreeMap::new();
    let mut feature_text: Vec<String> = Vec::new();
    let mut map_section = false;
    let mut in_features = false;
    let mut table_key: Option<String> = None;
    for raw in manifest_text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let header = line.trim_matches(|c| c == '[' || c == ']').trim();
            map_section = false;
            in_features = header == "features";
            table_key = None;
            if header == "dependencies" || header.ends_with(".dependencies") {
                map_section = true;
            } else if let Some((left, key)) = header.rsplit_once('.')
                && (left == "dependencies" || left.ends_with(".dependencies"))
            {
                let key = key.trim_matches('"').to_string();
                deps.entry(key.clone()).or_default().line = format!("[{header}]");
                table_key = Some(key);
            }
            continue;
        }
        if in_features {
            feature_text.push(line.to_string());
        } else if map_section {
            let Some((lhs, rhs)) = line.split_once('=') else {
                continue;
            };
            let lhs = lhs.trim();
            let (name, dotted) = match lhs.split_once('.') {
                Some((n, d)) => (n.trim(), Some(d.trim())),
                None => (lhs, None),
            };
            let dep = deps.entry(name.to_string()).or_default();
            if dep.line.is_empty() {
                dep.line = line.to_string();
            }
            match dotted {
                Some(d) => dep.absorb(&format!("{d}={rhs}")),
                None => dep.absorb(rhs),
            }
        } else if let Some(key) = &table_key {
            deps.entry(key.clone()).or_default().absorb(line);
        }
    }
    (deps, parse_features(&feature_text.join("\n")))
}

fn parse_features(text: &str) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out = std::collections::BTreeMap::new();
    let mut rest = text;
    while let Some((name, after)) = rest.split_once('=') {
        let Some(open) = after.find('[') else { break };
        let Some(close) = after[open..].find(']') else {
            break;
        };
        let body = &after[open + 1..open + close];
        let items = body
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect();
        out.insert(name.trim().to_string(), items);
        rest = &after[open + close + 1..];
    }
    out
}

/// Returns native inference runtime dependencies that are either non-optional or reachable
/// from the `default` feature set.
fn native_runtime_violations(manifest_text: &str) -> Vec<String> {
    let (deps, features) = parse_manifest(manifest_text);
    let mut violations = Vec::new();
    for (key, dep) in &deps {
        if dep.is_native_runtime(key) && !dep.optional {
            violations.push(dep.line.clone());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut stack = vec!["default".to_string()];
    while let Some(feature) = stack.pop() {
        if !seen.insert(feature.clone()) {
            continue;
        }
        for item in features.get(&feature).into_iter().flatten() {
            let enabled_dep = if let Some(name) = item.strip_prefix("dep:") {
                Some(name)
            } else if let Some((name, _)) = item.split_once('/') {
                // `name?/feat` only forwards when `name` is enabled elsewhere.
                (!name.ends_with('?')).then_some(name)
            } else if features.contains_key(item) {
                stack.push(item.clone());
                None
            } else {
                Some(item.as_str())
            };
            if let Some(name) = enabled_dep
                && deps.get(name).is_some_and(|d| d.is_native_runtime(name))
            {
                violations.push(format!("default feature enables `{name}` via `{item}`"));
            }
        }
    }
    violations
}

/// I6: a native inference runtime (ONNX Runtime) may only enter the build behind an optional feature
/// that the default feature set does not enable, so the default build stays pure Rust with a
/// zero-build GUI.
#[test]
fn default_dependencies_have_no_native_inference_runtime() {
    let text = std::fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("read Cargo.toml");
    let violations = native_runtime_violations(&text);
    assert!(
        violations.is_empty(),
        "native inference runtime must be optional and outside default features: {violations:?}"
    );
}

#[test]
fn native_runtime_guard_flags_non_optional_dependencies() {
    let bad =
        "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1\"\nort = \"2\"\n\n[features]\n";
    assert_eq!(
        native_runtime_violations(bad),
        vec!["ort = \"2\"".to_string()]
    );
    let table = "[dependencies.ort]\nversion = \"2\"\n";
    assert_eq!(native_runtime_violations(table).len(), 1);
    let workspace = "[dependencies]\nort.workspace = true\n";
    assert_eq!(native_runtime_violations(workspace).len(), 1);
    let renamed = "[dependencies]\nrt = { package = \"ort\", version = \"2\" }\n";
    assert_eq!(native_runtime_violations(renamed).len(), 1);
}

#[test]
fn native_runtime_guard_flags_optional_dependency_enabled_by_default() {
    let via_dep = "[dependencies]\nort = {version=\"2\",optional=true}\n\n[features]\ndefault = [\"ocr\"]\nocr = [\"dep:ort\"]\n";
    assert_eq!(native_runtime_violations(via_dep).len(), 1);
    let via_forward = "[dependencies]\nort = { version = \"2\", optional = true }\n\n[features]\ndefault = [\n  \"ocr\",\n]\nocr = [\"ort/download-binaries\"]\n";
    assert_eq!(native_runtime_violations(via_forward).len(), 1);
    let implicit =
        "[dependencies.ort]\nversion = \"2\"\noptional = true\n\n[features]\ndefault = [\"ort\"]\n";
    assert_eq!(native_runtime_violations(implicit).len(), 1);
}

#[test]
fn native_runtime_guard_allows_opt_in_and_dev_only_dependencies() {
    let opt_in = "[dependencies]\nort = { version = \"2\", optional = true }\n\n[features]\ndefault = []\nnative = [\"dep:ort\"]\n";
    assert!(native_runtime_violations(opt_in).is_empty());
    let dev = "[dev-dependencies]\nort = \"2\"\n\n[build-dependencies]\nort-sys = \"2\"\n\n[features]\ndefault = []\n";
    assert!(native_runtime_violations(dev).is_empty());
}

/// Returns lockfile problems: native runtime packages, or an `orono-tiny` entry depending on
/// `ureq` (its `download` feature).
fn lockfile_violations(lock_text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for block in lock_text.split("[[package]]").skip(1) {
        let name = block
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or("");
        if NATIVE_RUNTIME_CRATES.contains(&name) {
            violations.push(format!("native runtime package `{name}` in lockfile"));
        }
        if name == "orono-tiny"
            && block
                .lines()
                .any(|l| l.trim().trim_start_matches('"').starts_with("ureq"))
        {
            violations.push("orono-tiny depends on ureq (download feature)".to_string());
        }
    }
    violations
}

#[test]
fn lockfiles_have_no_native_runtime_or_orono_download() {
    for lock in [
        manifest_dir().join("Cargo.lock"),
        manifest_dir().join("gui/src-tauri/Cargo.lock"),
    ] {
        if !lock.exists() && lock != manifest_dir().join("Cargo.lock") {
            continue;
        }
        let text =
            std::fs::read_to_string(&lock).unwrap_or_else(|_| panic!("read {}", lock.display()));
        let violations = lockfile_violations(&text);
        assert!(violations.is_empty(), "{}: {violations:?}", lock.display());
    }
}

#[test]
fn lockfile_guard_flags_native_runtime_and_orono_download() {
    let bad = "[[package]]\nname = \"ort\"\nversion = \"2.0.0\"\n\n[[package]]\nname = \"orono-tiny\"\nversion = \"0.2.0\"\ndependencies = [\n \"image\",\n \"ureq 2.12.1\",\n]\n";
    let v = lockfile_violations(bad);
    assert_eq!(v.len(), 2, "{v:?}");
    let good = "[[package]]\nname = \"orono-tiny\"\nversion = \"0.2.0\"\ndependencies = [\n \"image\",\n]\n\n[[package]]\nname = \"ureq\"\nversion = \"2.12.1\"\n";
    assert!(lockfile_violations(good).is_empty());
}

/// Apple Intelligence linkage parity — `cargo:rustc-link-arg` from the root
/// `build.rs` does NOT propagate to downstream crates, so `gui/src-tauri`
/// `build.rs` must emit the same two flags. Losing either in the GUI binary
/// (missing `@rpath/libswift_Concurrency.dylib`) aborts the process
/// (SIGABRT) inside FoundationModels type resolution on the first non-empty
/// `suggest_metadata` call with provider `auto`/`apple`.
/// I7: the anonymous OCR measurement report never sends anything on its own.
/// Network clients may only live in the two explicit opt-in paths (model
/// download and the OpenAI-compatible provider). Adding a network call
/// anywhere else — including the measurement report — must update this guard.
#[test]
fn anonymous_measurement_report_has_no_network_sender() {
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read src dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    let root = manifest_dir();
    let src = root.join("src");
    let mut files = Vec::new();
    collect_rs_files(&src, &mut files);
    let allowed_network_files = [
        "src/net.rs",
        "src/ocr/model_store/download.rs",
        "src/ocr/orono_model_store.rs",
        "src/ai/openai_compat.rs",
    ];
    for file in &files {
        let rel = file
            .strip_prefix(&root)
            .expect("src file under repo root")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(file).expect("read src file");
        if text.contains("ureq::") || text.contains("reqwest") {
            assert!(
                allowed_network_files.contains(&rel.as_str()),
                "{rel} must not introduce a network client; allowed: {allowed_network_files:?}"
            );
        }
    }

    let measurement = std::fs::read_to_string(src.join("ocr/measurement.rs")).expect("read");
    for forbidden in [
        "ureq",
        "reqwest",
        "std::net",
        "TcpStream",
        "UdpSocket",
        "http://",
        "https://",
    ] {
        assert!(
            !measurement.contains(forbidden),
            "measurement report must not contain network reference `{forbidden}`"
        );
    }

    let gui_main =
        std::fs::read_to_string(root.join("gui/src-tauri/src/main.rs")).expect("read gui main");
    for forbidden in ["ureq::", "reqwest::"] {
        assert!(
            !gui_main.contains(forbidden),
            "GUI backend must not call a network client directly (`{forbidden}`)"
        );
    }
}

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

/// Guard: `src/ai/apple_bridge.swift` must use `GenerationOptions(sampling:)`
/// so macOS 26 SDK runners compile the bridge instead of failing on the
/// macOS 27-only `samplingMode:` wrapper label.
#[test]
fn apple_bridge_uses_macos26_sdk_compatible_generation_options() {
    let swift = std::fs::read_to_string(manifest_dir().join("src/ai/apple_bridge.swift"))
        .expect("read src/ai/apple_bridge.swift");
    let code_lines: Vec<&str> = swift
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with("//"))
        .collect();
    let code = code_lines.join("\n");
    assert!(
        code.contains("GenerationOptions(sampling: .greedy)"),
        "apple_bridge.swift must call GenerationOptions(sampling: .greedy) for macOS 26 SDK compatibility"
    );
    assert!(
        !code.contains("GenerationOptions(samplingMode:"),
        "apple_bridge.swift must not call GenerationOptions(samplingMode: (unavailable in macOS 26 SDK)"
    );
}

/// Guard: `build.rs` must honor `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` and fail
/// loudly instead of silently degrading to the stub backend.
#[test]
fn build_rs_enforces_strict_apple_intelligence_env_gate() {
    let build_rs = std::fs::read_to_string(manifest_dir().join("build.rs")).expect("read build.rs");
    assert!(
        build_rs.contains("cargo:rerun-if-env-changed=PDFUKEI_REQUIRE_APPLE_INTELLIGENCE"),
        "build.rs must rerun when PDFUKEI_REQUIRE_APPLE_INTELLIGENCE changes"
    );
    assert!(
        build_rs.contains("PDFUKEI_REQUIRE_APPLE_INTELLIGENCE"),
        "build.rs must inspect PDFUKEI_REQUIRE_APPLE_INTELLIGENCE"
    );
    assert!(
        build_rs.contains("panic!"),
        "build.rs must panic when PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 and bridge compilation fails"
    );
}

/// I1 (Layer 1): `--clean` must remain lossless — original Image XObject streams inside
/// Form XObjects must retain exact byte-identical compressed data (SHA-256 invariant).
#[test]
fn lossless_clean_preserves_image_xobject_sha256() {
    use sha2::{Digest, Sha256};

    let w = 600usize;
    let h = 800usize;
    let mut pixels = vec![255u8; w * h];
    for y in 0..8 {
        for x in 0..w {
            pixels[y * w + x] = 0;
            pixels[(h - 1 - y) * w + x] = 0;
        }
    }
    for row in 0..18 {
        let y0 = 100 + row * 32;
        for y in y0..(y0 + 10) {
            for x in 80..520 {
                pixels[y * w + x] = 20;
            }
        }
    }

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &pixels).unwrap();
    let compressed = encoder.finish().unwrap();
    let expected_sha = Sha256::digest(&compressed).to_vec();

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
        compressed.clone(),
    );
    img_stream.allows_compression = false;
    let img_id = doc.add_object(img_stream);

    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                600.into(),
                0.into(),
                0.into(),
                800.into(),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "XObject" => dictionary! {
                "Im0" => Object::Reference(img_id),
            },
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
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut input = Vec::new();
    doc.save_to(&mut input).unwrap();

    let mut opts = SplitOptions::default();
    opts.clean.deskew = true;
    opts.clean.crop_border = true;
    opts.clean.unify_margins = true;

    let (out_doc, report) = split_pdf_bytes(input, &opts).unwrap();
    assert!(report.clean.unwrap().summary.layer1_enabled);

    let out_page_id = *out_doc.get_pages().values().next().unwrap();
    let page_dict = out_doc.get_dictionary(out_page_id).unwrap();
    let res_id_or_dict = page_dict.get(b"Resources").unwrap();
    let outer_res = match res_id_or_dict {
        Object::Reference(id) => out_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources: {other:?}"),
    };
    let form_id = outer_res
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"P0")
        .unwrap()
        .as_reference()
        .unwrap();
    let form_stream = out_doc.get_object(form_id).unwrap().as_stream().unwrap();
    let form_res = match form_stream.dict.get(b"Resources").unwrap() {
        Object::Reference(id) => out_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Form Resources: {other:?}"),
    };
    let out_img_id = form_res
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Im0")
        .unwrap()
        .as_reference()
        .unwrap();
    let out_img = out_doc.get_object(out_img_id).unwrap().as_stream().unwrap();
    assert_eq!(out_img.content, compressed);
    assert_eq!(Sha256::digest(&out_img.content).to_vec(), expected_sha);
}

/// I6: CLI `--clean-mode` covers every `CleanMode` variant.
#[test]
fn cli_flags_cover_every_clean_mode_variant() {
    use clap::Parser;
    use pdfukei::clean::CleanMode;
    use pdfukei::cli::Cli;

    for (flag, expected) in [
        ("auto", CleanMode::Auto),
        ("gray", CleanMode::Gray),
        ("mono", CleanMode::Mono),
    ] {
        let cli = Cli::try_parse_from(["pdfukei", "--clean-mode", flag, "in.pdf"])
            .unwrap_or_else(|e| panic!("failed to parse --clean-mode {flag}: {e}"));
        let opts = cli.to_split_options().unwrap();
        assert_eq!(opts.clean.mode, expected);
    }
}

/// I6: CLI `--clean-mode-pages` covers every `PageCleanModeOverride` variant.
#[test]
fn cli_flags_cover_every_page_clean_mode_override_variant() {
    use clap::Parser;
    use pdfukei::clean::PageCleanModeOverride;
    use pdfukei::cli::Cli;

    for (flag, expected) in [
        ("auto", PageCleanModeOverride::Auto),
        ("gray", PageCleanModeOverride::Gray),
        ("mono", PageCleanModeOverride::Mono),
        ("off", PageCleanModeOverride::Off),
    ] {
        let spec = format!("1:{flag}");
        let cli = Cli::try_parse_from(["pdfukei", "--clean-mode-pages", &spec, "in.pdf"])
            .unwrap_or_else(|e| panic!("failed to parse --clean-mode-pages {spec}: {e}"));
        let opts = cli.to_split_options().unwrap();
        assert_eq!(
            opts.clean.page_overrides.get(&1).and_then(|o| o.mode),
            Some(expected),
            "variant {flag} not reachable"
        );
    }
}

/// I6: CLI `--margin-mode` covers every `MarginMode` variant.
#[test]
fn cli_flags_cover_every_margin_mode_variant() {
    use clap::Parser;
    use pdfukei::clean::MarginMode;
    use pdfukei::cli::Cli;

    for (flag, expected) in [
        ("keep-size", MarginMode::KeepSize),
        ("trim", MarginMode::Trim),
        ("a4", MarginMode::A4),
        ("b5", MarginMode::B5),
    ] {
        let cli = Cli::try_parse_from(["pdfukei", "--margin-mode", flag, "in.pdf"])
            .unwrap_or_else(|e| panic!("failed to parse --margin-mode {flag}: {e}"));
        let opts = cli.to_split_options().unwrap();
        assert_eq!(opts.clean.margin_mode, expected);
    }
}

/// Guard: all loopback mock TCP servers must use the non-blocking, timeout-bounded
/// RAII helpers (`src/net.rs` for unit tests, `tests/common/test_server.rs` for E2E).
#[test]
fn test_tcp_servers_use_only_shared_nonblocking_helpers() {
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    let root = manifest_dir();
    let needle = format!("{}{}", "TcpListener", "::bind");
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    collect_rs_files(&root.join("tests"), &mut files);

    for file in files {
        let rel = file
            .strip_prefix(&root)
            .expect("file under repo root")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).expect("read rs file");
        let count = text.matches(&needle).count();
        let expected = match rel.as_str() {
            "src/net.rs" | "tests/common/test_server.rs" => 1,
            _ => 0,
        };
        assert_eq!(
            count, expected,
            "{rel} must contain {expected} occurrence(s) of {needle} (found {count})"
        );
    }
}

/// I1: Selective `--dewarp-mesh` keeps non-target pages byte-identical (image XObject SHA-256).
#[test]
fn selective_dewarp_preserves_non_target_page_image_xobject_sha256() {
    use sha2::{Digest, Sha256};

    let (w, h) = (160usize, 220usize);
    let make_compressed = |fill: u8| -> Vec<u8> {
        let mut pixels = vec![fill; w * h];
        for y in 40..180 {
            for x in 20..140 {
                pixels[y * w + x] = 30;
            }
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut enc, &pixels).unwrap();
        enc.finish().unwrap()
    };

    let p1_bytes = make_compressed(245);
    let p2_bytes = make_compressed(230);
    let p2_sha = Sha256::digest(&p2_bytes).to_vec();

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for compressed in [p1_bytes, p2_bytes] {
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
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 2,
        }),
    );
    let cat_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat_id);
    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).unwrap();

    let mut page_overrides = std::collections::BTreeMap::new();
    page_overrides.insert(
        1,
        pdfukei::clean::PageCleanOverride {
            dewarp_mesh: Some(pdfukei::clean::DewarpMesh::identity()),
            ..Default::default()
        },
    );
    let opts = SplitOptions {
        no_split: true,
        clean: pdfukei::clean::CleanOptions {
            page_overrides,
            ..Default::default()
        },
        ..Default::default()
    };
    let (out_doc, report) =
        pdfukei::splitter::split_pdf_bytes_with_cancel(pdf_bytes, &opts, None).unwrap();
    let pages_dto = &report.clean.expect("clean report").summary.pages;
    assert_eq!(
        pages_dto[0].dewarp_status,
        Some(pdfukei::clean::DewarpStatus::Applied)
    );
    assert_eq!(pages_dto[1].dewarp_status, None);

    let out_p2_id = *out_doc.get_pages().values().nth(1).unwrap();
    let p2_dict = out_doc.get_dictionary(out_p2_id).unwrap();
    let res_obj = p2_dict.get(b"Resources").unwrap();
    let res_dict = match res_obj {
        Object::Reference(id) => out_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources object: {other:?}"),
    };
    let xobjs = res_dict.get(b"XObject").unwrap().as_dict().unwrap();
    let img2_id = xobjs.get(b"Im0").unwrap().as_reference().unwrap();
    let img2 = out_doc.get_object(img2_id).unwrap().as_stream().unwrap();
    assert_eq!(Sha256::digest(&img2.content).to_vec(), p2_sha);
}

/// I6: CLI `--dewarp-mesh` and `--dewarp-depth` wire cleanly into `CleanOptions`.
#[test]
fn cli_flags_cover_dewarp_mesh_and_depth_validation() {
    use clap::Parser;
    use pdfukei::cli::Cli;

    let cli = Cli::try_parse_from([
        "pdfukei",
        "--dewarp-mesh",
        "1:0,0.02,0.5,0,1,0.02|0,0.98,0.5,1,1,0.98",
        "--dewarp-depth",
        "3.0",
        "in.pdf",
    ])
    .unwrap();
    let opts = cli.to_split_options().unwrap();
    assert!((opts.clean.dewarp_depth - 3.0).abs() < 1e-9);
    let mesh = opts.clean.page_overrides[&1].dewarp_mesh.as_ref().unwrap();
    assert!((mesh.depth_perception - 3.0).abs() < 1e-9);

    let bad_depth = Cli::try_parse_from(["pdfukei", "--dewarp-depth", "0.1", "in.pdf"]).unwrap();
    assert!(bad_depth.to_split_options().is_err());

    let bad_mesh = Cli::try_parse_from([
        "pdfukei",
        "--dewarp-mesh",
        "1:0,0.8,1,0.8|0,0.2,1,0.2",
        "in.pdf",
    ])
    .unwrap();
    assert!(bad_mesh.to_split_options().is_err());
}

/// I6: CLI `--dewarp` and `--dewarp-pages` cover every `PageDewarpOverride` variant.
#[test]
fn cli_flags_cover_every_page_dewarp_override_variant() {
    use clap::Parser;
    use pdfukei::clean::PageDewarpOverride;
    use pdfukei::cli::Cli;

    let auto_cli = Cli::try_parse_from(["pdfukei", "--dewarp", "in.pdf"]).unwrap();
    assert!(auto_cli.to_split_options().unwrap().clean.dewarp);

    for (flag, expected) in [
        ("auto", PageDewarpOverride::Auto),
        ("off", PageDewarpOverride::Off),
    ] {
        let spec = format!("1:{flag}");
        let cli = Cli::try_parse_from(["pdfukei", "--dewarp-pages", &spec, "in.pdf"])
            .unwrap_or_else(|e| panic!("failed to parse --dewarp-pages {spec}: {e}"));
        let opts = cli.to_split_options().unwrap();
        assert_eq!(
            opts.clean
                .page_overrides
                .get(&1)
                .and_then(|o| o.dewarp_mode),
            Some(expected),
            "variant {flag} not reachable"
        );
    }

    for bad in ["0:off", "1:bad", "1:auto,1:off"] {
        let cli = Cli::try_parse_from(["pdfukei", "--dewarp-pages", bad, "in.pdf"]).unwrap();
        assert!(
            cli.to_split_options().is_err(),
            "expected error for --dewarp-pages {bad}"
        );
    }
}

/// I1: `--dewarp` on a flat scan classifies it as `FlatSkipped` and preserves the original image XObject SHA-256.
#[test]
fn auto_dewarp_preserves_flat_page_image_xobject_sha256() {
    use sha2::{Digest, Sha256};

    let (w, h) = (240usize, 320usize);
    let mut pixels = vec![248u8; w * h];
    // Flat horizontal dark stripes (zero curvature, zero perspective).
    for row in 0..12 {
        let y0 = 30 + row * 22;
        for y in y0..(y0 + 3) {
            for x in 24..(w - 24) {
                pixels[y * w + x] = 25;
            }
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut enc, &pixels).unwrap();
    let compressed = enc.finish().unwrap();
    let expected_sha = Sha256::digest(&compressed).to_vec();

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
    let cat_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat_id);
    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).unwrap();

    let opts = SplitOptions {
        no_split: true,
        clean: pdfukei::clean::CleanOptions {
            dewarp: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (out_doc, report) =
        pdfukei::splitter::split_pdf_bytes_with_cancel(pdf_bytes, &opts, None).unwrap();
    let p0 = &report.clean.expect("clean report").summary.pages[0];
    assert_eq!(
        p0.dewarp_status,
        Some(pdfukei::clean::DewarpStatus::FlatSkipped)
    );

    let out_p1_id = *out_doc.get_pages().values().next().unwrap();
    let p1_dict = out_doc.get_dictionary(out_p1_id).unwrap();
    let res_dict = match p1_dict.get(b"Resources").unwrap() {
        Object::Reference(id) => out_doc.get_dictionary(*id).unwrap(),
        Object::Dictionary(d) => d,
        other => panic!("unexpected Resources object: {other:?}"),
    };
    let img_out_id = res_dict
        .get(b"XObject")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Im0")
        .unwrap()
        .as_reference()
        .unwrap();
    let img_out = out_doc.get_object(img_out_id).unwrap().as_stream().unwrap();
    assert_eq!(Sha256::digest(&img_out.content).to_vec(), expected_sha);
}

/// Guard: `doc-restoration` must stay exact-pinned without `download` or native runtime deps.
#[test]
fn doc_restoration_is_exact_pinned_without_download_or_native_features() {
    let cargo_toml =
        std::fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        cargo_toml.contains("doc-restoration = \"=0.4.3\""),
        "Cargo.toml must exact-pin doc-restoration = \"=0.4.3\" with default features only"
    );
    let lock_text =
        std::fs::read_to_string(manifest_dir().join("Cargo.lock")).expect("read Cargo.lock");
    for block in lock_text.split("[[package]]").skip(1) {
        let name = block
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or("");
        if name == "doc-restoration" {
            for line in block.lines() {
                let dep = line.trim().trim_start_matches('"');
                for forbidden in ["ureq", "ort", "ort-sys", "onnxruntime"] {
                    assert!(
                        !dep.starts_with(forbidden),
                        "doc-restoration must not depend on `{forbidden}` (found `{line}`)"
                    );
                }
            }
        }
    }
}

/// Guard: `orono-tiny` must stay exact-pinned without `download` or native runtime deps.
#[test]
fn orono_tiny_is_exact_pinned_without_download_or_native_features() {
    let cargo_toml =
        std::fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        cargo_toml.contains("orono-tiny = \"=0.2.10\""),
        "Cargo.toml must exact-pin orono-tiny = \"=0.2.10\" with default features only"
    );
    let lock_text =
        std::fs::read_to_string(manifest_dir().join("Cargo.lock")).expect("read Cargo.lock");
    for block in lock_text.split("[[package]]").skip(1) {
        let name = block
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or("");
        if name == "orono-tiny" {
            for line in block.lines() {
                let dep = line.trim().trim_start_matches('"');
                for forbidden in ["ureq", "ort", "ort-sys", "onnxruntime"] {
                    assert!(
                        !dep.starts_with(forbidden),
                        "orono-tiny must not depend on `{forbidden}` (found `{line}`)"
                    );
                }
            }
        }
    }
}

/// Guard: pixel conversions live in the neutral `pixel` module. `clean` must not
/// reference them through `detector`/`ocr`, and `pixel` must not depend on any
/// pipeline layer (`clean`/`detector`/`ocr`).
#[test]
fn pixel_conversions_use_neutral_module_not_reverse_dependencies() {
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read src dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    let root = manifest_dir();
    let pixel = std::fs::read_to_string(root.join("src/pixel.rs")).expect("read src/pixel.rs");
    for forbidden in ["crate::clean", "crate::detector", "crate::ocr"] {
        assert!(
            !pixel.contains(forbidden),
            "src/pixel.rs must stay neutral (found `{forbidden}`)"
        );
    }

    let pixel_symbols = [
        "luma_rgb",
        "rgba_premul_to_grayscale_on_white",
        "rgba_premul_to_rgb_on_white",
    ];
    let mut clean_files = Vec::new();
    collect_rs_files(&root.join("src/clean"), &mut clean_files);
    for file in clean_files {
        let rel = file
            .strip_prefix(&root)
            .expect("clean file under repo root")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).expect("read clean source");
        for segment in text.split(';') {
            if !segment.contains("crate::detector") && !segment.contains("crate::ocr") {
                continue;
            }
            for symbol in pixel_symbols {
                assert!(
                    !segment.contains(symbol),
                    "{rel} must import `{symbol}` from crate::pixel, not detector/ocr"
                );
            }
        }
    }
}

/// Guard: root `[profile.release]` must keep `lto = "thin"` and `codegen-units = 1`
/// (verified in Stage 1 to shrink CLI/GUI binaries by ~20% and speed up OCR/split;
/// `lto = "thin"` alone with default `codegen-units = 16` yielded no gain).
#[test]
fn release_profile_keeps_thin_lto_and_single_codegen_unit() {
    let cargo_toml =
        std::fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("read Cargo.toml");
    let mut in_release_profile = false;
    let mut lto = None;
    let mut codegen_units = None;
    for raw_line in cargo_toml.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_release_profile = line == "[profile.release]";
            continue;
        }
        if in_release_profile && let Some((key, val)) = line.split_once('=') {
            match key.trim() {
                "lto" => lto = Some(val.trim().to_string()),
                "codegen-units" => codegen_units = Some(val.trim().to_string()),
                _ => {}
            }
        }
    }
    assert_eq!(
        lto.as_deref(),
        Some("\"thin\""),
        "Cargo.toml [profile.release] must set lto = \"thin\""
    );
    assert_eq!(
        codegen_units.as_deref(),
        Some("1"),
        "Cargo.toml [profile.release] must set codegen-units = 1"
    );
}
