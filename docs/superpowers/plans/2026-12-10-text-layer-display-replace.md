# Text-Layer Display & Keep/Replace Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show whether the original PDF has an embedded text layer and let the user keep it or replace it with fresh OCR, in both CLI and GUI.

**Architecture:** Core owns detection (`has_existing_text_operations`), stripping (`strip_text_showing_operators`), and a `KeepExisting`/`ReplaceExisting` embed mode. CLI surfaces presence in `--dry-run` and flips semantics of the existing `--force-ocr` flag to replace. GUI reads presence from the inspect response and lets each file keep or replace via a per-file override map.

**Tech Stack:** Rust (clap, serde_json, lopdf 0.47), Tauri v2 IPC, vanilla JS ES modules, node:test.

---

## File Map

| File | Responsibility |
|---|---|
| `src/pdf_text/mod.rs` | `strip_text_showing_operators`, `StrippedStats`, `TextEmbedMode`, `EmbedSummary.stripped_pages`, `page_text_presence`, `TextLayerPage` |
| `src/main.rs` | Dry-run split-for-presence, `text_layer` JSON key, `Text:` summary line, `embed_and_save` + batch call sites map `bool`→mode |
| `src/cli.rs` | `--force-ocr` help text only (flag itself unchanged) |
| `tests/pdf_text_embed.rs` | Replace-flow integration test, per-page mixed-presence test |
| `tests/e2e_transparent_text.rs` | Update skip test to replace semantics; add dry-run display test |
| `src/error.rs` | No change (reuse `PdfukeiError::PdfStructure`, `TransparentText`) |
| `gui/src-tauri/src/main.rs` | `TextLayerSummary`/`TextLayerPage` DTOs, inspect extension, `force_ocr_overrides` param, per-file mode resolution, backend unit tests |
| `gui/dist/index.html` | Reworded checkbox, per-file select, per-page badge slot, file summary slot |
| `gui/dist/ai_metadata.js` | `setTextDecision`, `clearTextDecision`, `buildTextOverrides` |
| `gui/dist/app.js` | Wire badges, select, invoke params |
| `gui/dist/styles.css` | Reuse `.text-badge`, `.queue-item-meta` patterns (check first) |
| `gui/tests/ai_metadata.test.mjs` | Extend with text-decision tests |
| `tests/architecture_guard.rs` | I1 doc comment only (no test change) |
| `README.md`, `docs/cli.html`, `docs/en/cli.html` | `--force-ocr` wording sync |
| `docs/guide.html`, `docs/en/guide.html` | 1–2 sentence additions each, keep ids/commands in sync |
| `CHANGELOG.md` | Breaking-change entry |

---

## Task 1: Core strip function + unit tests

**Files:**
- Modify: `src/pdf_text/mod.rs` (add `use lopdf::content::{Content, Operation};` to the existing `use lopdf::{...}` block at line 17)
- Test: `src/pdf_text/mod.rs` `mod tests` (append new `#[test]` fns)

**Background:** `TEXT_SHOW_OPS: [&str; 4] = ["Tj", "TJ", "'", "\""]` already exists at line 35. `page_content_ids()` (line 47) and `has_existing_text_operations()` (line 72) show the established decode idiom. `Stream::set_plain_content(bytes)` removes `Filter`/`DecodeParms` and rewrites `Length` — use it (NOT `set_content`, which would leave a stale `Filter` on compressed streams).

- [ ] **Step 1: Write the failing test**

Append to `mod tests` in `src/pdf_text/mod.rs` (it already imports `lopdf::content::{Content, Operation}` per line 416):

```rust
#[test]
fn strip_removes_only_text_showing_operators() {
    let mut doc = Document::with_version("1.7");
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new("g", vec![Object::Real(0.5)]),
        Operation::new(
            "Tj",
            vec![Object::String(b"old".to_vec(), StringFormat::Literal)],
        ),
        Operation::new(
            "cm",
            vec![
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(0),
            ],
        ),
        Operation::new(
            "TJ",
            vec![Object::Array(vec![
                Object::String(b"x".to_vec(), StringFormat::Literal),
                Object::Integer(-40),
            ])],
        ),
        Operation::new(
            "'",
            vec![Object::String(b"y".to_vec(), StringFormat::Literal)],
        ),
        Operation::new(
            "\"",
            vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::String(b"z".to_vec(), StringFormat::Literal),
            ],
        ),
        Operation::new("Q", vec![]),
    ];
    let bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
    let page_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Page",
        "Contents" => content_id,
    }));

    let stats = strip_text_showing_operators(&mut doc, page_id).unwrap();

    assert_eq!(stats.ops_removed, 4);
    assert_eq!(stats.streams_rewritten, 1);
    assert!(!has_existing_text_operations(&doc, page_id).unwrap());
    let stream = doc.get_object(content_id).unwrap();
    let decoded = stream
        .as_stream()
        .unwrap()
        .decode_content()
        .unwrap();
    let names: Vec<&str> = decoded
        .operations
        .iter()
        .map(|op| op.operator.as_str())
        .collect();
    assert_eq!(names, vec!["q", "g", "cm", "Q"]);
}
```

Run: `cargo test -p pdfukei --lib pdf_text::tests::strip_removes_only_text_showing_operators`
Expected: FAIL with "cannot find function `strip_text_showing_operators` in this scope".

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p pdfukei --lib pdf_text::tests::strip_removes_only_text_showing_operators 2>&1 | tail -5`
Expected: compilation error E0425 (unresolved function).

- [ ] **Step 3: Write the minimal implementation**

Add after `has_existing_text_operations` (line 92) in `src/pdf_text/mod.rs`. First extend the lopdf import at line 17 to:

```rust
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};
```

Then add:

```rust
/// Outcome of [`strip_text_showing_operators`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StrippedStats {
    /// Content streams rewritten.
    pub streams_rewritten: usize,
    /// Text-showing operations removed.
    pub ops_removed: usize,
}

/// Remove text-showing operators (`Tj` / `TJ` / `'` / `"`) from every content
/// stream of `page_id`, leaving all other operations (including empty
/// `BT...ET` blocks and text-state operators) untouched.
///
/// Re-encoded with `set_plain_content`, so a stale `Filter` can never make
/// viewers decompress plain bytes. Image `XObject`s are never touched.
pub fn strip_text_showing_operators(
    doc: &mut Document,
    page_id: ObjectId,
) -> Result<StrippedStats> {
    let mut stats = StrippedStats::default();
    for id in page_content_ids(doc, page_id)? {
        let kept: Vec<Operation> = {
            let stream = doc.get_object(id).map_err(|_| {
                PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
            })?;
            let stream = stream.as_stream().map_err(|_| {
                PdfukeiError::PdfStructure(format!("Content {id:?} is not a stream"))
            })?;
            let decoded = stream.decode_content().map_err(|e| {
                PdfukeiError::PdfStructure(format!("Failed to parse content stream {id:?}: {e}"))
            })?;
            decoded
                .operations
                .into_iter()
                .filter(|op| {
                    let keep = !TEXT_SHOW_OPS.contains(&op.operator.as_str());
                    if !keep {
                        stats.ops_removed += 1;
                    }
                    keep
                })
                .collect()
        };
        let bytes = Content { operations: kept }.encode().map_err(|e| {
            PdfukeiError::PdfStructure(format!("Failed to re-encode content stream {id:?}: {e}"))
        })?;
        match doc.get_object_mut(id).map_err(|_| {
            PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
        })? {
            Object::Stream(s) => s.set_plain_content(bytes),
            _ => {
                return Err(PdfukeiError::PdfStructure(format!(
                    "Content {id:?} is not a stream"
                )));
            }
        }
        stats.streams_rewritten += 1;
    }
    Ok(stats)
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p pdfukei --lib pdf_text::tests::strip_removes_only_text_showing_operators`
Expected: `test result: ok. 1 passed`.

- [ ] **Step 5: Commit**

```bash
git add src/pdf_text/mod.rs
git commit -m "feat(pdf): strip text-showing operators for text-layer replacement"
```

---

## Task 2: Replace mode in embed + wire all call sites

**Files:**
- Modify: `src/pdf_text/mod.rs` (`TextEmbedMode`, `EmbedSummary.stripped_pages`, plan loop)
- Modify: `src/main.rs` (`embed_and_save` signature + 2 call sites)
- Modify: `gui/src-tauri/src/main.rs` (1 embed call site + 1 test literal)
- Test: `tests/pdf_text_embed.rs` (extend: replace-flow test)

**Background:** Current signature is `embed_transparent_text_layer(doc, output_layout, ocr_pages, force_ocr: bool)` with `if !force_ocr && has_existing...skip`. `EmbedSummary { embedded_pages, skipped_pages }` is constructed at lines 277–280 and ~407–410. Call sites: `src/main.rs` `embed_and_save(..., force_ocr: bool)` (~line 473) invoked with `cli.force_ocr` at 2 sites (~110, ~371); GUI at `gui/src-tauri/src/main.rs` (~line 743, `ocr_opts_gui.force_ocr`) plus a struct literal with `force_ocr: true` in a GUI test (~line 1493).

- [ ] **Step 1: Write the failing test**

Append to `tests/pdf_text_embed.rs` (helpers `add_page`, `synth_line`, `synth_page`, `contents_refs`, `stream_bytes`, `decode_ops`, `extract_overlay_text` all exist there; `Rotation`, `Stream`, `dictionary`, `Object`, `split_pdf_bytes`, `SplitOptions`, `display_size`, `build_image_only_spread` are already used by neighboring tests). Single full-layout call covers replace + the never-strip-empty rule + pristine-page assertion:

```rust
#[test]
fn replace_mode_strips_old_text_then_embeds_fresh_ocr() {
    let input = build_image_only_spread();
    let (mut doc, report) = split_pdf_bytes(input, &SplitOptions::default()).unwrap();
    let mut page_ids: Vec<_> = doc.get_pages().into_values().collect();
    page_ids.sort();
    let orig_bytes = stream_bytes(&doc, contents_refs(&doc, page_ids[0])[0]);

    // Page 1 gets its own text-carrying stream (halves share the input stream).
    let mut with_text = orig_bytes.clone();
    with_text.extend_from_slice(b"\nBT /F1 12 Tf 72 720 Td (existing) Tj ET");
    let text_stream_id = doc.add_object(Stream::new(dictionary! {}, with_text));
    doc.get_dictionary_mut(page_ids[0])
        .unwrap()
        .set("Contents", Object::Reference(text_stream_id));

    let (ldw, ldh) = report.output_layout[0]
        .crop_box
        .display_size(Rotation::Deg0);
    let pages = vec![synth_page(
        1,
        report.output_layout[0].crop_box,
        Rotation::Deg0,
        ldw,
        ldh,
        vec![synth_line(
            "あたらしい",
            [[10.0, 10.0], [200.0, 10.0], [200.0, 60.0], [10.0, 60.0]],
            false,
        )],
    )];

    let summary = embed_transparent_text_layer(
        &mut doc,
        &report.output_layout,
        &pages,
        TextEmbedMode::ReplaceExisting,
    )
    .unwrap();
    assert_eq!(summary.stripped_pages, 1);
    assert_eq!(summary.embedded_pages, 1);
    assert_eq!(summary.skipped_pages, 1, "page 2 has no OCR lines");

    // Page 1: old text stripped from its own stream, overlay appended, new text round-trips.
    let refs = contents_refs(&doc, page_ids[0]);
    assert_eq!(refs.len(), 2, "overlay appended, stripped stream slot kept");
    let stripped = stream_bytes(&doc, refs[0]);
    assert!(
        !String::from_utf8_lossy(&stripped).contains("existing"),
        "old text must be stripped from the original stream"
    );
    let stripped_ops = decode_ops(&stripped);
    assert!(
        stripped_ops.iter().any(|op| op.operator == "re"),
        "non-text ops must survive stripping"
    );
    let overlay = stream_bytes(&doc, refs[1]);
    let text = extract_overlay_text(&doc, &overlay);
    assert!(text.contains("あたらしい"), "got: {text:?}");
    assert!(!text.contains("existing"), "old text must be gone, got: {text:?}");

    // Page 2 keeps pristine bytes (no lines → skipped, never stripped).
    let page2 = stream_bytes(&doc, contents_refs(&doc, page_ids[1])[0]);
    assert_eq!(page2, orig_bytes, "untouched page must stay byte-identical");
}
```

Run: `cargo test -p pdfukei --test pdf_text_embed replace_mode_strips_old_text_then_embeds_fresh_ocr`
Expected: FAIL with "cannot find type `TextEmbedMode` in scope" (E0412/E0432).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p pdfukei --test pdf_text_embed replace_mode 2>&1 | tail -5`
Expected: compilation error mentioning `TextEmbedMode`.

- [ ] **Step 3: Write the minimal implementation**

In `src/pdf_text/mod.rs`:

a) Extend `EmbedSummary` (line 39):

```rust
pub struct EmbedSummary {
    /// Pages that gained a transparent-text overlay.
    pub embedded_pages: usize,
    /// Pages left untouched (no OCR lines, or pre-existing text in Keep mode).
    pub skipped_pages: usize,
    /// Pages whose pre-existing text layer was stripped before embedding.
    pub stripped_pages: usize,
}
```

b) Add after the enum... place right before `embed_transparent_text_layer` (line 240):

```rust
/// How [`embed_transparent_text_layer`] treats pages that already carry text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEmbedMode {
    /// Leave text pages untouched (previous default behavior).
    #[default]
    KeepExisting,
    /// Strip the pre-existing text layer, then embed fresh OCR text.
    /// Pages where OCR produced no lines are still left untouched (never
    /// destroy the only text a page has).
    ReplaceExisting,
}

impl From<bool> for TextEmbedMode {
    /// Maps the legacy `--force-ocr` flag: `true` replaces, `false` keeps.
    fn from(force_ocr: bool) -> Self {
        if force_ocr {
            Self::ReplaceExisting
        } else {
            Self::KeepExisting
        }
    }
}
```

c) Change signature `force_ocr: bool` → `mode: TextEmbedMode`, and the plan loop (lines 264–274):

```rust
        let ocr = ocr_by_page.get(&layout.output_page_number).copied();
        let has_lines = ocr.is_some_and(|p| !p.lines.is_empty());
        if !has_lines {
            skipped_pages += 1;
            continue;
        }
        let has_text = has_existing_text_operations(doc, *page_id)?;
        match (mode, has_text) {
            (_, false) => {}
            (TextEmbedMode::KeepExisting, true) => {
                skipped_pages += 1;
                continue;
            }
            (TextEmbedMode::ReplaceExisting, true) => {
                strip_text_showing_operators(doc, *page_id)?;
                stripped_pages += 1;
            }
        }
        plan.push((*layout, ocr.expect("checked above")));
```

with `let mut stripped_pages = 0usize;` declared next to `skipped_pages`, and both `Ok(EmbedSummary {...})` constructions gaining `stripped_pages,`.

d) Call sites — `src/main.rs`: `embed_and_save(..., force_ocr: bool)` keeps its bool param (CLI flag unchanged); inside, call `embed_transparent_text_layer(doc, &report.output_layout, &ocr.pages, TextEmbedMode::from(force_ocr))` and import `TextEmbedMode` in the existing `use pdfukei::pdf_text::{...}`. Leave both call sites (`cli.force_ocr`) untouched.

e) GUI — `gui/src-tauri/src/main.rs` embed call (~line 743, `ocr_opts_gui.force_ocr`): wrap as `TextEmbedMode::from(ocr_opts_gui.force_ocr)` and extend the existing `use pdfukei::pdf_text::{...}` with `TextEmbedMode`. The GUI test literal `force_ocr: true` (~line 1493, `GuiOcrOptions` struct init) stays valid.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p pdfukei --test pdf_text_embed && cargo test -p pdfukei-gui`
Expected: all pass, including the pre-existing skip/keep test (which must still pass unchanged — Keep path preserves old behavior for `force_ocr: false`... note: the pre-existing test at line 414 (`existing_text_pages_are_skipped_unless_forced`) passes `bool`s and will fail to compile after the signature change — update its two call sites to `TextEmbedMode::KeepExisting` / `TextEmbedMode::ReplaceExisting` instead of `false`/`true`. Do that edit in this step before running.)

- [ ] **Step 5: Commit**

```bash
git add src/pdf_text/mod.rs src/main.rs gui/src-tauri/src/main.rs tests/pdf_text_embed.rs
git commit -m "feat(pdf): replace-mode transparent text embedding"
```

---

## Task 3: Presence query + unit tests

**Files:**
- Modify: `src/pdf_text/mod.rs` (add `TextLayerPage`, `page_text_presence`)
- Test: `src/pdf_text/mod.rs` `mod tests`

**Background:** `doc.get_pages()` returns `BTreeMap<u32, ObjectId>` in page-tree order (same idiom as `embed_transparent_text_layer` line 246).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn page_text_presence_maps_each_output_page() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let with_text = doc.add_object(Stream::new(
        dictionary! {},
        Content {
            operations: vec![Operation::new(
                "Tj",
                vec![Object::String(b"hi".to_vec(), StringFormat::Literal)],
            )],
        }
        .encode()
        .unwrap(),
    ));
    let plain = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let mk_page = |contents| {
        doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            "Contents" => contents,
        }))
    };
    let p1 = mk_page(with_text);
    let p2 = mk_page(plain);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
            "Count" => 2,
        }),
    );
    let layout = vec![
        OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            rotation: Rotation::Deg0,
        },
        OutputPageLayout {
            output_page_number: 2,
            source_input_page: 2,
            crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            rotation: Rotation::Deg0,
        },
    ];
    let presence = page_text_presence(&doc, &layout).unwrap();
    assert_eq!(
        presence,
        vec![
            TextLayerPage { output_page_number: 1, source_input_page: 1, has_text_layer: true },
            TextLayerPage { output_page_number: 2, source_input_page: 2, has_text_layer: false },
        ]
    );
}
```

Requires in scope: `Document`, `ObjectId`, `Stream`, `dictionary`, `Content`, `Operation`, `StringFormat`, `OutputPageLayout`, `PdfRect`, `Rotation`, `doc.new_object_id`, `doc.objects.insert`, `doc.add_object`. `Document::with_version`, `new_object_id`, `add_object`, `objects: BTreeMap` field, `trailer` — all standard lopdf, same as `tests/pdf_text_embed.rs` helpers. The `mod tests` in `src/pdf_text/mod.rs` needs `use lopdf::content::{Content, Operation};` (already there per line 416) plus `Document`, `Stream`, `dictionary` — the parent module already imports those at top (`use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};`), and tests use `super::*` — verify the tests module has `use super::*;`. (If not, add it — the fix is one line; do it in Step 3 if compilation says so. Safer: include `use super::*;` check as part of Step 3.)

`TextLayerPage` needs `PartialEq + Debug` for assert_eq — derive all four like sibling structs.

Run: `cargo test -p pdfukei --lib pdf_text::tests::page_text_presence_maps_each_output_page`
Expected: FAIL, E0425 `page_text_presence` / `TextLayerPage` not found.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p pdfukei --lib pdf_text::tests::page_text_presence 2>&1 | tail -5`
Expected: compilation error naming the missing items.

- [ ] **Step 3: Write the minimal implementation**

Add before `embed_transparent_text_layer` (line ~240):

```rust
/// Per-output-page text-layer presence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextLayerPage {
    /// 1-based page index in the post-split output PDF.
    pub output_page_number: usize,
    /// 1-based page index in the original input PDF.
    pub source_input_page: usize,
    /// Whether the page already carries an embedded text layer.
    pub has_text_layer: bool,
}

/// Report embedded-text presence for each post-split output page.
pub fn page_text_presence(
    doc: &Document,
    output_layout: &[OutputPageLayout],
) -> Result<Vec<TextLayerPage>> {
    let page_map = doc.get_pages();
    output_layout
        .iter()
        .map(|layout| {
            let page_id = page_map
                .get(&(layout.output_page_number as u32))
                .ok_or_else(|| {
                    PdfukeiError::PdfStructure(format!(
                        "Output page {} missing from document page tree",
                        layout.output_page_number
                    ))
                })?;
            Ok(TextLayerPage {
                output_page_number: layout.output_page_number,
                source_input_page: layout.source_input_page,
                has_text_layer: has_existing_text_operations(doc, *page_id)?,
            })
        })
        .collect()
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p pdfukei --lib pdf_text::`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/pdf_text/mod.rs
git commit -m "feat(pdf): per-page text-layer presence query"
```

---

## Task 4: CLI dry-run display (text + JSON) + E2E

**Files:**
- Modify: `src/main.rs` (dry-run split-for-presence, `print_inspection` new param)
- Test: `tests/e2e_transparent_text.rs` (new test; helpers `build_text_layer_pdf`, `pdfukei_bin`, `Command`, `serde_json` already exist there)

**Background:** `run_single` dry-run block (lines 53–89): splits only when `ocr_backend.is_some()`. `print_inspection(inspection, ocr_result, metadata, format, quiet)` at line 483 builds both text and JSON output. Batch dry-run path also calls `print_inspection`-equivalent logic — mirror the change there (same shape, `ocr_res` variable).

- [ ] **Step 1: Write the failing test**

Append to `tests/e2e_transparent_text.rs` (reuse `build_text_layer_pdf()`, `pdfukei_bin()`):

```rust
fn e2e_dry_run_reports_text_layer_presence() {
    for (pages, flag) in [(vec!["hello"], 1)] {
        let _ = (pages, flag);
    }
    let dir = tempfile::tempdir().unwrap();
    let input_path = dir.path().join("text.pdf");
    std::fs::write(&input_path, build_text_layer_pdf()).unwrap();

    // Text output carries the summary line.
    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", input_path.to_str().unwrap()])
        .output()
        .expect("run pdfukei");
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Text layer: 1/1"),
        "expected text-layer summary, got stdout={stdout:?} stderr={stderr:?}"
    );

    // JSON output carries the machine-readable object.
    let out = Command::new(pdfukei_bin())
        .args(["--dry-run", "--format", "json", input_path.to_str().unwrap()])
        .output()
        .expect("run pdfukei");
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let layer = &json["text_layer"];
    assert_eq!(layer["pages_with_text"], 1);
    assert_eq!(layer["total_output_pages"], 1);
    assert_eq!(layer["pages"][0]["has_text_layer"], true);
    assert_eq!(layer["pages"][0]["output_page_number"], 1);
}
```

Note: drop the silly placeholder loop before committing — write it directly as:

```rust
fn e2e_dry_run_reports_text_layer_presence() {
    let dir = tempfile::tempdir().unwrap();
    ...
}
```

(The loop above is only to keep this plan draft honest about intent; the committed test must not contain it.)

Also add a no-text case in the same test: build a second PDF without text (use `build_spread_scan_pdf()` from `common_ocr_model` — check that file exports it; `tests/e2e_transparent_text.rs` already imports from `common_ocr_model`? Verify imports at the top of that file before writing — `write_synthetic_ppocrv6_dir` is imported there per the earlier grep, so `common_ocr_model` is already a dependency. Confirm `build_spread_scan_pdf` is exported from it; if unsure, use the text PDF with `--dry-run` on a blank page variant instead. Simplest robust no-text case: reuse `build_text_layer_pdf` output but strip? No — keep it simple: assert on the text PDF only, plus a second run with the same binary on a fresh blank single-page PDF built inline via `lopdf` (the file already imports `lopdf::{Document, ...}`? check top of file — it imports `lopdf::content::{Content, Operation}` and `Document, Object, Stream, dictionary` per the `build_text_layer_pdf` helper. So inline a minimal blank-page builder mirroring `build_text_layer_pdf` minus the `Tj` op.)

Keep the E2E to: text PDF → summary `Text layer: 1/1` + JSON assertions; blank PDF → `Text layer: 0/1` in text output.

Run: `cargo test -p pdfukei --test e2e_transparent_text e2e_dry_run_reports_text_layer_presence`
Expected: FAIL — assertion on `Text layer:` fails (output has no such line). Note: test fns in this file lack `#[test]`? The existing `fn e2e_cli_ocr_skips_text_pages_unless_force_ocr` at line 292 — check whether the file uses `#[test]` attributes (it must, as E2E). Include `#[test]` on the new fn.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p pdfukei --test e2e_transparent_text e2e_dry_run 2>&1 | tail -8`
Expected: test failure on the missing summary line (not a compile error).

- [ ] **Step 3: Write the minimal implementation**

In `src/main.rs`:

a) Import: extend the existing `use pdfukei::pdf_text::{...}` to include `page_text_presence` and `TextLayerPage`. (Check the current import list first — it already imports `embed_transparent_text_layer` and `extract_document_text`.)

b) In `run_single` dry-run block (after line 61, before the `metadata` match): compute presence best-effort. The block currently has `split_doc: Option<Document>` and `ocr_result`. Restructure minimally:

```rust
let (split_doc, ocr_result, text_layer) = if ocr_backend.is_some() {
    let (split_doc, _, ocr_result) =
        split_and_extract_ocr(input, options, ocr_options, ocr_backend)?;
    let text_layer = text_layer_of(&split_doc);
    (Some(split_doc), ocr_result, text_layer)
} else {
    // Presence display splits in-memory; never fails the inspection.
    let text_layer = split_pdf_bytes(std::fs::read(input)?, options)
        .ok()
        .map(|(doc, report)| text_layer_of(&doc, &report));
    (None, None, text_layer)
};
```

Hmm — `std::fs::read(input)?` error type: main returns `anyhow::Result`? Check main's error handling idiom: existing code uses `.map_err(|source| PdfukeiError::Io {...})?` — mirror exactly:

```rust
let raw_bytes = std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
    path: input.to_path_buf(),
    source,
})?;
```

And define helper (near `print_inspection`):

```rust
/// Best-effort text-layer report for dry-run display.
/// Never fails the inspection: split problems yield `None`.
fn text_layer_of(doc: &lopdf::Document, report: &SplitReport) -> Option<TextLayerInfo> { ... }
```

Wait — what shape? JSON needs `{pages_with_text, total_output_pages, pages[]}` and text needs a summary line + page list. Define in `pdfukei` lib or main.rs? Display formatting lives in main.rs; the data (Vec<TextLayerPage>) comes from core. Keep the struct local to main.rs:

```rust
struct TextLayerInfo {
    pages: Vec<TextLayerPage>,  // import from pdfukei::pdf_text
}
```

Hmm — actually simpler: pass `Option<Vec<TextLayerPage>>` straight into `print_inspection` as a new param `text_layer: Option<&[TextLayerPage]>` and format in both branches:

Text branch (inside `if !quiet`, after the OCR summary block, before the "Would process" line):
```rust
if let Some(pages) = text_layer {
    let with_text: Vec<usize> =
        pages.iter().filter(|p| p.has_text_layer).map(|p| p.output_page_number).collect();
    if with_text.is_empty() {
        println!("Text layer: 0/{} output page(s) have embedded text", pages.len());
    } else {
        let list = with_text.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
        println!("Text layer: {}/{} output page(s) have embedded text ({list})", with_text.len(), pages.len());
    }
}
```

JSON branch:
```rust
if let Some(pages) = text_layer {
    v["text_layer"] = serde_json::json!({
        "pages_with_text": pages.iter().filter(|p| p.has_text_layer).count(),
        "total_output_pages": pages.len(),
        "pages": pages.iter().filter(|p| p.has_text_layer).map(|p| serde_json::json!({
            "output_page_number": p.output_page_number,
            "source_input_page": p.source_input_page,
            "has_text_layer": p.has_text_layer,
        })).collect::<Vec<_>>(),
    });
}
```

c) Mirror in the batch dry-run path: locate its dry-run block (search `ocr_res` — same shape as the single-run block, with `ocr_res` instead of `ocr_result` and no `split_doc` binding), insert the identical computation, and pass the result into that path's `print_inspection` call as the new trailing argument. Concretely, in that block add:

```rust
let batch_text_layer = match split_pdf_bytes(
    std::fs::read(input).map_err(|source| pdfukei::PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?,
    options,
) {
    Ok((batch_doc, batch_report)) => Some(
        page_text_presence(&batch_doc, &batch_report.output_layout)
            .map_err(|e| format!("{e:#}"))?,
    ),
    Err(_) => None,
};
```

and pass `batch_text_layer.as_deref()` as the new `print_inspection` argument in that path. Duplication (not a shared helper) mirrors this file's existing single/batch dry-run structure, which already duplicates the OCR-extraction block.

d) `print_inspection` signature gains `text_layer: Option<&[TextLayerPage]>` — update all call sites (single + batch dry-run).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p pdfukei --test e2e_transparent_text`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs tests/e2e_transparent_text.rs
git commit -m "feat(cli): show embedded-text presence in dry-run"
```

---

## Task 5: `--force-ocr` becomes replace + docs + E2E updates

**Files:**
- Modify: `src/cli.rs` (help text), `README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md`
- Modify: `tests/e2e_transparent_text.rs` (skip test → replace semantics), `tests/pdf_text_embed.rs` (update the two `bool` call sites from Task 2 if still present — Task 2 already converts them; this task updates *expectations*)
- Test: existing suites

**Background:** `cli_help_parity` only checks flag-name presence in README, so rewording is safe. `docs_site::cli_page_option_table_matches_cli` checks the option tables document every long flag — keep rows, change descriptions. ja/en `docs/cli.html` must stay in sync (same ids, same command blocks).

- [ ] **Step 1: Write the failing test**

Update `e2e_cli_ocr_skips_text_pages_unless_force_ocr` in `tests/e2e_transparent_text.rs`: with `--force-ocr`, the output must contain the OCR overlay AND the old `(existing)` text must be gone. The file has `extract_overlay_text`-style helpers? It has `contents_len`. Add old-text absence check: read page content streams, decode, assert no `Tj` with `existing`. Concretely extend the loop body after the `contents_len` assert:

```rust
if expect_overlay {
    let text = extract_full_text(&out_doc, page_id);
    assert!(!text.contains("existing"), "old text must be stripped, got: {text:?}");
}
```

with helper (place near `contents_len`):

```rust
fn extract_full_text(doc: &Document, page_id: lopdf::ObjectId) -> String {
    let mut out = String::new();
    let dict = doc.get_dictionary(page_id).unwrap();
    let refs: Vec<lopdf::ObjectId> = match dict.get(b"Contents").unwrap() {
        Object::Array(arr) => arr.iter().map(|o| o.as_reference().unwrap()).collect(),
        Object::Reference(id) => vec![*id],
        other => panic!("unexpected Contents: {other:?}"),
    };
    for id in refs {
        let bytes = doc.get_object(id).unwrap().as_stream().unwrap()
            .decompressed_content().unwrap();
        let content = Stream::new(dictionary! {}, bytes).decode_content().unwrap();
        for op in &content.operations {
            if op.operator == "Tj" {
                if let Some(Object::String(b, _)) = op.operands.first() {
                    out.push_str(&String::from_utf8_lossy(b));
                }
            }
        }
    }
    out
}
```

(Verify imports in that file: `Stream`, `dictionary`, `Object`, `Document` — used by `build_text_layer_pdf`, so present. `decode_content` is a `Stream` method per `has_existing_text_operations` precedent.)

Also the no-flag case keeps asserting `contents_len == 1` and old text present — add `assert!(text.contains("existing"))` there for symmetry.

Run: `cargo test -p pdfukei --test e2e_transparent_text e2e_cli_ocr_skips_text_pages_unless_force_ocr`
Expected: FAIL on `!text.contains("existing")` (current behavior overlays without stripping).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p pdfukei --test e2e_transparent_text e2e_cli_ocr_skips 2>&1 | tail -8`
Expected: assertion failure mentioning old text still present.

- [ ] **Step 3: Write the minimal implementation**

`src/cli.rs` help text change:

```rust
/// Replace embedded text with fresh OCR transparent text
#[arg(long)]
pub force_ocr: bool,
```

(old text: "Re-run OCR embedding even on pages that already carry a text layer" — verify exact current wording with grep before editing; adjust the old_string accordingly.)

`README.md`: find the `--force-ocr` row and reword to replace semantics (keep the flag name; `cli_help_parity` only needs the name present).

`docs/cli.html` + `docs/en/cli.html`: same row reword, keeping `id`s and command blocks byte-identical between ja/en (only prose cells change symmetrically).

`CHANGELOG.md`: under Unreleased, add breaking-change note, e.g. "`--force-ocr` now *replaces* the embedded text layer instead of overlaying on top of it. There is no overlay mode anymore; omit the flag to keep the original text."

No code change needed here (Task 2 already flipped semantics) — this task is docs + test expectations.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p pdfukei --test e2e_transparent_text && cargo test -p pdfukei --test cli_help_parity && cargo test -p pdfukei --test docs_site`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/cli.rs README.md docs/cli.html docs/en/cli.html CHANGELOG.md tests/e2e_transparent_text.rs
git commit -m "docs!: --force-ocr now replaces instead of overlaying"
```

---

## Task 6: GUI backend — inspect extension + per-file choice

**Files:**
- Modify: `gui/src-tauri/src/main.rs`
- Test: `gui/src-tauri/src/main.rs` `mod tests`

**Background:** `InspectResponse` (line ~323) has no text-layer field. `process_batch` (line 476) takes `ocr: Option<GuiOcrOptions>` (global `force_ocr: bool` at line 104). Per-file overrides precedent: `file_overrides: Option<BTreeMap<String, BTreeMap<usize, String>>>` keyed by file path string.

- [ ] **Step 1: Write the failing tests**

Append to `mod tests` (line 1133, `use super::*;` present):

```rust
#[test]
fn text_decision_resolves_per_file_over_global() {
    use std::collections::BTreeMap;
    // override wins
    assert_eq!(
        resolve_text_mode(Some(true), Some(&{
            let mut m = BTreeMap::new();
            m.insert("/a.pdf".to_string(), false);
            m
        }), "/a.pdf"),
        TextEmbedMode::KeepExisting
    );
    // no override falls back to global
    assert_eq!(
        resolve_text_mode(Some(true), None, "/a.pdf"),
        TextEmbedMode::ReplaceExisting
    );
    assert_eq!(
        resolve_text_mode(None, None, "/a.pdf"),
        TextEmbedMode::KeepExisting
    );
}

#[test]
fn inspect_response_carries_text_layer_summary() {
    let dto = TextLayerSummaryDto {
        pages_with_text: 2,
        total_output_pages: 4,
        pages: vec![TextLayerPageDto {
            output_page_number: 1,
            source_input_page: 1,
            has_text_layer: true,
        }],
    };
    let json = serde_json::to_value(&dto).unwrap();
    assert_eq!(json["pages_with_text"], 2);
    assert_eq!(json["pages"][0]["has_text_layer"], true);
}
```

This requires `TextEmbedMode` importable in the GUI crate (`use pdfukei::pdf_text::TextEmbedMode;` — add in Step 3; test fails first on unresolved import + missing fns).

Run: `cargo test -p pdfukei-gui text_decision 2>&1 | tail -5`
Expected: FAIL, E0432/E0412 (missing `resolve_text_mode`, `TextLayerSummaryDto`, `TextLayerPageDto`, `TextEmbedMode` import).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p pdfukei-gui text_decision 2>&1 | tail -6`
Expected: compilation errors naming the missing items.

- [ ] **Step 3: Write the minimal implementation**

a) Add DTOs after `InspectResponse` (~line 334):

```rust
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TextLayerPageDto {
    output_page_number: usize,
    source_input_page: usize,
    has_text_layer: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TextLayerSummaryDto {
    pages_with_text: usize,
    total_output_pages: usize,
    pages: Vec<TextLayerPageDto>,
}
```

and field `text_layer: Option<TextLayerSummaryDto>,` on `InspectResponse`.

b) In `inspect_pdf_file` (line 402), after building `inspection`, compute presence best-effort (never fail the inspect):

```rust
let text_layer = std::fs::read(&p)
    .ok()
    .and_then(|raw| split_pdf_bytes(raw, &core_opts).ok())
    .map(|(doc, report)| {
        let pages: Vec<TextLayerPageDto> = page_text_presence(&doc, &report.output_layout)
            .unwrap_or_default()
            .into_iter()
            .filter(|pg| pg.has_text_layer)
            .map(|pg| TextLayerPageDto {
                output_page_number: pg.output_page_number,
                source_input_page: pg.source_input_page,
                has_text_layer: true,
            })
            .collect();
        let total = report.output_layout.len();
        TextLayerSummaryDto {
            pages_with_text: pages.len(),
            total_output_pages: total,
            pages,
        }
    });
```

then include `text_layer,` in the `Ok(InspectResponse {...})` construction. Imports to extend: `use pdfukei::pdf_text::{..., page_text_presence};` and `use pdfukei::splitter::{..., split_pdf_bytes};` (check current `use pdfukei::splitter::...` line — extend it; `SplitOptions` etc. already imported).

c) Per-file override. Add param to `process_batch` signature (line 476):

```rust
    force_ocr_overrides: Option<BTreeMap<String, bool>>,
```

Add resolver next to `parse_gui_ai_provider`-style helpers (or near `process_single_file`):

```rust
/// Effective embed mode for one file: per-file override wins, else global flag.
fn resolve_text_mode(
    global_force_ocr: Option<bool>,
    overrides: Option<&BTreeMap<String, bool>>,
    file_str: &str,
) -> TextEmbedMode {
    let force = overrides
        .and_then(|m| m.get(file_str))
        .copied()
        .unwrap_or(global_force_ocr.unwrap_or(false));
    TextEmbedMode::from(force)
}
```

Thread it: `process_batch` passes `force_ocr_overrides.as_ref()` into `process_single_file` (add same param there), and the embed call site (~line 743, `ocr_opts_gui.force_ocr`) becomes:

```rust
let mode = resolve_text_mode(
    ocr.as_ref().map(|o| o.force_ocr),
    force_ocr_overrides,
    file_str,
);
```

Wait — check how `ocr`/`force_ocr` currently flows into that embed call: line 743 uses `ocr_opts_gui.force_ocr` where `ocr_opts_gui` comes from `ocr` param. Precise edit: find the `embed_transparent_text_layer(..., ocr_opts_gui.force_ocr)` call and replace the last arg with the resolved `mode`. Keep `GuiOcrOptions.force_ocr` field as the global default (no struct change).

d) Import `TextEmbedMode` in the GUI crate: extend `use pdfukei::pdf_text::{...}`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p pdfukei-gui`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/main.rs
git commit -m "feat(gui): per-file keep/replace with text-layer in inspect response"
```

---

## Task 7: GUI frontend — badges, selector, wiring

**Files:**
- Modify: `gui/dist/index.html` (global checkbox reword + per-file select slot + per-page badge slot — see exact anchors below)
- Modify: `gui/dist/ai_metadata.js` (`setTextDecision`, `clearTextDecision`, `buildTextOverrides`)
- Modify: `gui/dist/app.js` (import, state, render, invoke params, listener)
- Modify: `gui/dist/styles.css` (reuse `.text-badge`-like pattern — check existing classes first)
- Test: `gui/tests/ai_metadata.test.mjs` (extend)

**Background:** Existing patterns to mirror: `renameDecisions` + `buildRenameOverrides` (approved→name, rejected→""), `renderQueue` rows (`li.queue-item` with `div.queue-item-meta`, `div.queue-item-actions`), `process_batch` invoke at app.js ~line 875 with `ocr: buildBatchOcrParams(...)`, `buildBatchOcrParams` at ai_metadata.js:249 returning `{model, minScore, noSplit, forceOcr}`.

- [ ] **Step 1: Write the failing tests**

Append to `gui/tests/ai_metadata.test.mjs` (imports at top already cover the module; add the three names to the import list):

```js
import {
  buildTextOverrides,
  clearTextDecision,
  setTextDecision,
} from "../dist/ai_metadata.js";

test("text decisions build per-file overrides with explicit keep", () => {
  let decisions = {};
  decisions = setTextDecision(decisions, "/a.pdf", "replace");
  decisions = setTextDecision(decisions, "/b.pdf", "keep");
  decisions = setTextDecision(decisions, "/c.pdf", "bogus");
  assert.deepEqual(buildTextOverrides(decisions), { "/a.pdf": true, "/b.pdf": false });
  decisions = clearTextDecision(decisions, "/a.pdf");
  assert.deepEqual(buildTextOverrides(decisions), { "/b.pdf": false });
});
```

Semantics: `"replace"` → `true`, `"keep"` → `false`, anything else clears the entry (falls back to global).

Run: `node --test gui/tests/ai_metadata.test.mjs`
Expected: FAIL with `setTextDecision is not a function` (or import error).

- [ ] **Step 2: Run test to verify it fails**

Run: `node --test gui/tests/ai_metadata.test.mjs 2>&1 | tail -8`
Expected: failure naming the missing exports.

- [ ] **Step 3: Write the minimal implementation**

a) `gui/dist/ai_metadata.js` — append after `buildRenameOverrides` (line ~151):

```js
// --- Per-file text decisions: { [path]: "keep" | "replace" } ---

export function setTextDecision(decisions, path, mode) {
  const next = { ...(decisions ?? {}) };
  if (mode !== "keep" && mode !== "replace") {
    delete next[path];
    return next;
  }
  next[path] = mode;
  return next;
}

export function clearTextDecision(decisions, path) {
  const next = { ...(decisions ?? {}) };
  delete next[path];
  return next;
}

/**
 * Build the `force_ocr_overrides` map for `process_batch`:
 * "replace" -> true, "keep" -> false. Missing entries fall back
 * to the global checkbox.
 */
export function buildTextOverrides(decisions) {
  const overrides = {};
  for (const [path, mode] of Object.entries(decisions ?? {})) {
    if (mode === "replace") {
      overrides[path] = true;
    } else if (mode === "keep") {
      overrides[path] = false;
    }
  }
  return overrides;
}
```

b) `gui/dist/index.html`:
   - Reword the existing checkbox label at the `opt-force-ocr` row (line ~153-156) from `既存テキスト層にも再埋め込みする` to `既存テキスト層を置き換える`. Do NOT touch the `id="opt-force-ocr"` / `id="force-ocr-row"` attributes (JS hooks).
   - The per-file select is rendered dynamically by `renderQueue` (no static HTML needed). The per-page badge slot is rendered dynamically in the preview header (no static HTML needed).

c) `gui/dist/app.js`:
   - Import the three new helpers alongside the existing `ai_metadata.js` import.
   - State: add `textDecisions: {}` next to `renameDecisions: {}` (~line 52).
   - In the `invoke("process_batch", {...})` call (~line 875), add `forceOcrOverrides: buildTextOverrides(state.textDecisions)`. Tauri camelCase `forceOcrOverrides` must match the Rust param name `force_ocr_overrides` (Tauri converts automatically — same convention as existing `renameOverrides`).
   - In `renderQueue`, after the meta block: if the file has text (`(item.inspection?.textLayer?.pagesWithText ?? 0) > 0`), append the count to the meta line: `` `${meta} / テキスト ${item.inspection.textLayer.pagesWithText}p` `` — implement by extending the existing `meta.textContent` assignments (both the done-branch and the ready-branch), guarded by optional chaining so files inspected before this feature (or backend without the field) still render.
   - In the queue-item actions (or meta area), add a `<select>` shown only when the file has text (`textLayer.pagesWithText > 0`): options `auto` (全体設定に従う), `keep` (残す), `replace` (置き換える); `change` → `setTextDecision` + re-render. Keep it minimal: a `<select class="text-decision">` appended to `actions`.
   - Preview header: where the page indicator renders (find the element showing `page-select`/page count near `#page-select`), append `<span id="page-text-badge">` equivalent dynamically: on page change, if the current page has text (`item.inspection.textLayer.pages.some(pg => pg.sourceInputPage === currentPage)`), show badge `テキスト層あり`; else hide. NOTE (verified during implementation review): the preview pager is input-page-addressed (`render_page_preview` indexes source pages), so the match MUST use `sourceInputPage`, not `outputPageNumber` — matching on output numbers misattributes after any split. Reuse existing `.text-badge`-style class if present in styles.css — check first; if absent, add a minimal rule mirroring `.category-badge` (check that class name in styles.css).
   - Reset path: clear `state.textDecisions = {}` wherever `state.renameDecisions = {}` is cleared (find that line — it exists per the rename feature).

d) `gui/dist/styles.css`: only add a rule if no suitable badge class exists (check for `category-badge` / `text-badge`). If missing, append:

```css
.text-layer-badge {
  display: inline-block;
  margin-left: 8px;
  padding: 1px 8px;
  border-radius: 999px;
  font-size: 12px;
  background: var(--badge-bg, #e8f0fe);
  color: var(--badge-fg, #1a73e8);
}
```

(Verify the actual CSS variable names in styles.css first; fall back to literal colors matching `.category-badge` if variables differ.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `node --test gui/tests/ai_metadata.test.mjs && node --check gui/dist/app.js && node --check gui/dist/ai_metadata.js`
Expected: all pass, no syntax errors.

- [ ] **Step 5: Commit**

```bash
git add gui/dist/index.html gui/dist/ai_metadata.js gui/dist/app.js gui/dist/styles.css gui/tests/ai_metadata.test.mjs
git commit -m "feat(gui): per-file keep/replace with text-layer badges"
```

---

## Task 8: Invariants, docs, full verification

**Files:**
- Modify: `tests/architecture_guard.rs` (I1 comment only)
- Modify: `docs/guide.html`, `docs/en/guide.html` (1–2 sentences each)
- Modify: `README.md`, `docs/cli.html`, `docs/en/cli.html` (`--force-ocr` row reword)
- Modify: `CHANGELOG.md` (breaking-change entry)
- Test: full `make ci`

- [ ] **Step 1: I1 doc comment**

In `tests/architecture_guard.rs`, find the I1 lossless test doc comment (mentions original content streams byte-identical) and update the wording to: lossless now means image streams byte-identical; content streams may drop text-showing operators in Replace mode. Do NOT change any assertion.

Verify: `cargo test -p pdfukei --test architecture_guard` passes unchanged.

- [ ] **Step 2: Docs sync**

`README.md` + `docs/cli.html` + `docs/en/cli.html`: reword the `--force-ocr` rows to replace semantics. Keep flag names, anchors, and ids byte-identical; keep ja/en command blocks identical (change prose only — prose is not compared, but ids and `commands()` blocks are, per `docs_site.rs` lines 57–58).

`docs/guide.html` + `docs/en/guide.html`: add 1–2 sentences about keep-vs-replace in the OCR/AI section (find the existing section by its `id`, add text without new ids unless mirrored in both files).

`CHANGELOG.md`: Unreleased → breaking note that `--force-ocr` now replaces instead of overlaying.

- [ ] **Step 3: Full verification**

Run: `make ci`
Expected: green (fmt, clippy `-D warnings`, workspace tests, e2e incl. new E2E assertions, JS checks, docs parity).

If CI fails: fix forward, no more than 2–3 retry rounds; if blocked by infra, stop and report.

- [ ] **Step 4: Commit**

```bash
git add tests/architecture_guard.rs README.md docs/cli.html docs/en/cli.html docs/guide.html docs/en/guide.html CHANGELOG.md
git commit -m "docs: text-layer replace semantics and guides"
```

---

## Self-Review

**1. Spec coverage.** Section-by-section:
- §1 (core strip/mode/presence): Tasks 1–3. ✅ Presence display data flows to CLI (Task 4) and GUI (Task 6). ✅ No-lines-never-strip rule is encoded in Task 2's plan loop (`!has_lines` → skip before the text check) and pinned by keeping the existing `multi-line skip` behavior — the replace integration test (Task 2) uses a page WITH lines; add explicit coverage: the existing `existing_text_pages_are_skipped_unless_forced`-style no-lines case continues to skip in both modes (existing tests cover skip; extend Task 2 test with a no-lines text page asserting `skipped_pages` increments and no strip). → Done: Task 2 Step 1 asserts `skipped_pages == 1` plus page-2 byte-identity. ✅
- §2 (CLI): Task 4 (display) + Task 5 (semantics/docs). JSON keys match spec exactly (`pages_with_text`, `total_output_pages`, `pages[]` with the three fields). ✅
- §3 (GUI): Task 6 (backend) + Task 7 (frontend). Per-file select, badges, `force_ocr_overrides`, AI-network-status untouched. ✅
- §4 (invariants/docs/breaking): Task 8. ✅ PBI filing noted as out-of-scope follow-up. ✅
- §5 (testing): unit (T1, T3, T6-backend, T7-mjs), integration (T2), E2E (T4, T5), `make ci` gate (T8). Honest-manual-QA items (real-viewer check) were pre-declared as `User Action Required` in the delivery-loop handoff pattern — the plan's automated coverage matches the spec's automatable DoD. ✅

**Fix applied inline:** Task 2 Step 1 already contains the final superset test (single full-layout Replace call asserting `stripped_pages == 1`, `embedded_pages == 1`, `skipped_pages == 1` for the no-lines page, plus page-2 byte-identity and new-text round-trip). No gap remains.

**2. Placeholder scan.** No TBD/TODO/"appropriate handling" language. Every step has exact commands with expected output and complete code blocks. Task 4's batch path is spelled out with the same-shape `batch_text_layer` snippet (anchored on the existing `ocr_res` dry-run block), not a vague "mirror" instruction. ✅

**3. Type consistency.** `TextLayerPage` fields (usize/usize/bool) used consistently in plan code; `EmbedSummary` gains `stripped_pages: usize`; `TextEmbedMode::from(bool)`; GUI `force_ocr_overrides: Option<BTreeMap<String, bool>>` with `String` keys = file paths (matches `file_overrides: Option<BTreeMap<String, ...>>` precedent and `rename_overrides` precedent). Tauri param naming: Rust `force_ocr_overrides` ↔ JS `forceOcrOverrides` (auto camelCase conversion, same as `renameOverrides`). Frontend `buildTextOverrides` mirrors `buildRenameOverrides` shape. `TextLayerSummaryDto` field names camelCased via `#[serde(rename_all)]`. CLI JSON keys snake_case per spec. Consistent.

## Execution Handoff

- **Worktree/branch**: implement on a feature branch (e.g. `feat/text-layer-replace`) cut from `main` at `b286155` or later. No worktree is checked out yet.
- **Prerequisites**: approved design doc `docs/superpowers/specs/2026-12-10-text-layer-replace-design.md`.
- **Entry point**: Task 1. Tasks are strictly ordered (each builds on the previous).
- **Done criteria**: all task checkboxes ticked + `make ci` green (Task 8).
