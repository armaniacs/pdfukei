use super::*;

use crate::dto::{
    GuiCleanOptions, GuiCleanPageOverride, GuiDewarpMesh, default_split_axis,
    default_vertical_order, parse_page_overrides,
};
use pdfukei::PdfukeiError;
use pdfukei::ai::AiProvider;
use pdfukei::clean::{
    CleanMode, CleanOptions, MarginMode, NormalizedRect, PageCleanModeOverride, PageDewarpOverride,
};
use pdfukei::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use pdfukei::geometry::Rotation;
use pdfukei::ocr::ModelDownloadProgress;
use pdfukei::output_policy::{
    SplitSettings, build_split_options, ensure_writable_output, resolve_batch_output_path,
};
use pdfukei::pdf_text::TextEmbedMode;
use pdfukei::pipeline::RenameAction;

/// Serializes tests around the process-wide latest-batch OCR measurement
/// slot: `process_batch_impl` stores (or clears) that slot at the end of
/// every run, so concurrent batch tests would race the preview test's
/// "the slot must not change" assertion and the direct slot pokes below.
static MEASUREMENT_SLOT_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Concatenate the `use pdfukei::output_policy::{ ... };` blocks found in
/// `source`. Callers pass a single file (the import-locality guard checks
/// `batch.rs` alone) so a re-export in another GUI file cannot satisfy it.
fn output_policy_import_block(source: &str) -> String {
    let mut blocks = String::new();
    let mut cursor = 0;
    while let Some(offset) = source[cursor..].find("use pdfukei::output_policy::{") {
        let start = cursor + offset;
        let end = start
            + source[start..]
                .find("};")
                .expect("multi-name use block must terminate");
        blocks.push_str(&source[start..end]);
        cursor = end;
    }
    blocks
}

fn production_source() -> String {
    [
        include_str!("main.rs"),
        include_str!("dto.rs"),
        include_str!("error_format.rs"),
        include_str!("batch.rs"),
    ]
    .into_iter()
    .map(|source| {
        let normalized = source.replace("\r\n", "\n");
        normalized
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default()
            .to_string()
    })
    .collect::<Vec<_>>()
    .join("\n")
}

fn noop_suggest_progress(
    _active: bool,
    _stage: &'static str,
    _message: String,
    _page_done: Option<usize>,
    _page_total: Option<usize>,
) {
}

#[test]
fn gui_options_validation_accepts_defaults_and_rejects_out_of_range() {
    let valid = GuiSplitOptions {
        direction_mode: "auto".to_string(),
        ratio: 1.2,
        overlap: 0.02,
        no_visual: false,
        gutter_threshold: 18.0,
        drop_blank_pages: true,
        prune_dropped_pages: false,
        redact_hidden: false,
        split_axis: default_split_axis(),
        vertical_order: default_vertical_order(),
        clean: GuiCleanOptions::default(),
    };
    let core = valid
        .to_core(BTreeMap::new())
        .expect("valid options should convert");
    assert_eq!(core.direction_mode, DirectionMode::Auto);
    assert!((core.overlap - 0.02).abs() < 1e-9);
    assert!(!core.prune_dropped_pages);

    let bad_dir = GuiSplitOptions {
        direction_mode: "invalid".to_string(),
        ..valid.clone()
    };
    assert!(bad_dir.to_core(BTreeMap::new()).is_err());

    let bad_ratio = GuiSplitOptions {
        ratio: 0.0,
        ..valid.clone()
    };
    assert!(bad_ratio.to_core(BTreeMap::new()).is_err());

    let bad_overlap = GuiSplitOptions {
        overlap: 0.5,
        ..valid.clone()
    };
    assert!(bad_overlap.to_core(BTreeMap::new()).is_err());

    let bad_gutter = GuiSplitOptions {
        gutter_threshold: -1.0,
        ..valid
    };
    assert!(bad_gutter.to_core(BTreeMap::new()).is_err());
}

#[test]
fn resolve_batch_output_path_uses_shared_core_policy() {
    // Parity pin: the GUI must resolve through the shared core policy
    // `pdfukei::output_policy::resolve_batch_output_path` (no local
    // duplicate), so CLI and GUI agree on default and `--output-dir` naming.
    // The behavioral asserts pin the shared function itself; the source
    // scan below pins that `batch.rs` really routes through it.
    let input = Path::new("/tmp/books/vol01.pdf");
    assert_eq!(
        resolve_batch_output_path(input, None),
        PathBuf::from("/tmp/books/vol01_single.pdf")
    );
    assert_eq!(
        resolve_batch_output_path(input, Some(Path::new("/tmp/out"))),
        PathBuf::from("/tmp/out/vol01_single.pdf")
    );
    assert_eq!(file_name_of(input), "vol01.pdf");

    // Effective route scan of the production batch path (`batch.rs` is part
    // of `production_source()`): the shared policy functions must be
    // imported from the canonical module, actually called in batch code,
    // and never duplicated locally. A detour through the (removed)
    // `pdfukei::cli` compat re-exports or a local copy fails here. The policy
    // import check is local to `batch.rs` (PBI 2026-12-30-08): dto.rs carries
    // its own `SplitSettings` import subset, but a re-export placed in dto.rs
    // plus `use crate::dto::...` in batch.rs must not pass.
    let source = production_source();
    assert!(
        !source.contains("pdfukei::cli"),
        "GUI batch must not route output policy through pdfukei::cli"
    );
    let batch_source = include_str!("batch.rs").replace("\r\n", "\n");
    let batch_source = batch_source
        .split("#[cfg(test)]")
        .next()
        .unwrap_or_default();
    let batch_imports = output_policy_import_block(batch_source);
    assert!(
        !batch_imports.is_empty(),
        "GUI batch must import the shared core policy directly from pdfukei::output_policy"
    );
    for policy_fn in [
        "ensure_writable_output",
        "file_name_of",
        "find_duplicate_input",
        "resolve_batch_output_path",
    ] {
        assert!(
            batch_imports.contains(policy_fn),
            "GUI batch must import {policy_fn} directly from pdfukei::output_policy"
        );
        assert!(
            !source.contains(&format!("fn {policy_fn}")),
            "GUI batch must not define a local duplicate of {policy_fn}"
        );
    }
    assert!(
        source.contains("find_duplicate_input(&paths)"),
        "GUI batch must call the shared find_duplicate_input"
    );
    assert!(
        source.contains("resolve_batch_output_path(self.input_path, self.out_dir)"),
        "GUI batch must call the shared resolve_batch_output_path"
    );
    assert!(
        source.contains("ensure_writable_output(input_path, default_output, force)")
            && source.contains("ensure_writable_output(ctx.input_path, &final_output, ctx.force)"),
        "GUI batch must guard default and final outputs via the shared ensure_writable_output"
    );
    assert!(
        source.contains("file_name_of(&input_path)"),
        "GUI batch must render display names via the shared file_name_of"
    );
}

#[test]
fn gui_split_options_match_shared_core_construction() {
    // `GuiSplitOptions::to_core` must delegate to the shared
    // `build_split_options`, so GUI/CLI option assembly cannot drift.
    let gui = GuiSplitOptions {
        direction_mode: "rtl".to_string(),
        ratio: 1.2,
        overlap: 0.02,
        no_visual: false,
        gutter_threshold: 18.0,
        drop_blank_pages: true,
        prune_dropped_pages: true,
        redact_hidden: true,
        split_axis: default_split_axis(),
        vertical_order: default_vertical_order(),
        clean: GuiCleanOptions::default(),
    };
    let via_gui = gui.to_core(BTreeMap::new()).expect("valid options");
    let via_core = build_split_options(SplitSettings {
        direction_mode: DirectionMode::Rtl,
        ratio: 1.2,
        overlap: 0.02,
        no_visual: false,
        gutter_threshold: 18.0,
        drop_blank_pages: true,
        prune_dropped_pages: true,
        redact_hidden: true,
        page_overrides: BTreeMap::new(),
    })
    .expect("valid options");
    assert_eq!(via_gui.rtl, via_core.rtl);
    assert_eq!(via_gui.direction_mode, via_core.direction_mode);
    assert!((via_gui.ratio - via_core.ratio).abs() < 1e-12);
    assert!((via_gui.overlap - via_core.overlap).abs() < 1e-12);
    assert_eq!(via_gui.no_visual, via_core.no_visual);
    assert!((via_gui.gutter_threshold - via_core.gutter_threshold).abs() < 1e-12);
    assert_eq!(via_gui.drop_blank_pages, via_core.drop_blank_pages);
    assert_eq!(via_gui.prune_dropped_pages, via_core.prune_dropped_pages);
    assert_eq!(via_gui.redact_hidden, via_core.redact_hidden);
}

#[test]
fn pre_cache_guard_preserves_speculative_cache_for_retry() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("vol01.pdf");
    write_inspect_parity_pdf(&input, false);
    let options = default_gui_options();
    let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let raw = std::fs::read(&input).unwrap();
    let result =
        run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let manager = SpeculativeManager::new();
    manager.insert_cached(key.clone(), result);

    let output = resolve_batch_output_path(&input, None);
    std::fs::write(&output, b"existing").unwrap();
    let err = batch::pre_cache_ensure_writable(&input, &output, false, false)
        .expect_err("existing output must be refused");
    assert!(format!("{err:#}").contains("--force"));
    assert_eq!(manager.status(&key), SpeculativeStatus::Ready);

    // Retry with force still reuses the cached result exactly once.
    assert!(batch::pre_cache_ensure_writable(&input, &output, true, false).is_ok());
    assert!(manager.take_or_join(&key).unwrap().is_ok());
    assert_eq!(manager.status(&key), SpeculativeStatus::Missing);
    assert!(manager.take_or_join(&key).is_none());
}

#[test]
fn restored_speculative_result_is_reusable_after_ai_failure() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("ai.pdf");
    write_inspect_parity_pdf(&input, false);
    let options = default_gui_options();
    let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let raw = std::fs::read(&input).unwrap();
    let result =
        run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let manager = SpeculativeManager::new();
    manager.insert_cached(key.clone(), result);

    // Simulate consuming the cache and failing in AI suggestion.
    let consumed = manager.take_or_join(&key).unwrap().unwrap();
    assert_eq!(manager.status(&key), SpeculativeStatus::Missing);
    manager.restore_cached(key.clone(), consumed);
    assert_eq!(manager.status(&key), SpeculativeStatus::Ready);
    assert!(manager.take_or_join(&key).unwrap().is_ok());
}

#[test]
fn batch_output_guard_rejects_existing_and_same_path() {
    // `process_batch` applies `ensure_writable_output` before writing:
    // existing outputs require `force`, and same-path outputs are always
    // refused — identical to the CLI batch policy.
    let base = std::env::temp_dir().join(format!("pdfukei-gui-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("create temp test dir");
    let input = base.join("vol01.pdf");
    std::fs::write(&input, b"dummy").expect("write input");
    let output = resolve_batch_output_path(&input, None);

    // Fresh output passes.
    assert!(ensure_writable_output(&input, &output, false).is_ok());

    // Existing output is refused without `force`, allowed with it.
    std::fs::write(&output, b"existing").expect("write existing output");
    let err = ensure_writable_output(&input, &output, false).expect_err("must refuse");
    assert!(
        format!("{err:#}").contains("--force"),
        "unexpected: {err:#}"
    );
    assert!(ensure_writable_output(&input, &output, true).is_ok());

    // Same absolute path is always refused, even with `force`.
    assert!(ensure_writable_output(&input, &input, false).is_err());
    assert!(ensure_writable_output(&input, &input, true).is_err());

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn gui_error_maps_overwrite_guard_to_japanese_without_cli_terms() {
    // RED-first: `format_gui_error` must cover the two guard errors with
    // user-facing Japanese that never mentions CLI-only flags.
    for err in [
        PdfukeiError::OutputExists {
            path: PathBuf::from("/tmp/out_single.pdf"),
        },
        PdfukeiError::OutputSameAsInput {
            path: PathBuf::from("/tmp/in.pdf"),
        },
    ] {
        let msg = format_gui_error(err);
        assert!(
            !msg.contains("--force") && !msg.contains("-o "),
            "GUI message must not leak CLI terms: {msg}"
        );
        assert!(
            msg.chars().any(|c| ('\u{3040}'..='\u{309F}').contains(&c)),
            "GUI message must be Japanese: {msg}"
        );
    }
}

#[test]
fn parse_page_overrides_handles_split_keep_auto() {
    let mut raw = BTreeMap::new();
    raw.insert(9, "keep".to_string());
    raw.insert(3, "split".to_string());
    raw.insert(2, "auto".to_string());
    let parsed = parse_page_overrides(Some(raw)).expect("valid overrides should parse");
    assert_eq!(parsed.get(&9), Some(&PageOverride::ForceKeep));
    assert_eq!(parsed.get(&3), Some(&PageOverride::ForceSplit));
    assert!(!parsed.contains_key(&2));
}

#[test]
fn parse_page_overrides_accepts_top_bottom_codes_and_rejects_garbage() {
    let raw = BTreeMap::from([
        (1, "split_tb".to_string()),
        (2, "top".to_string()),
        (3, "bottom".to_string()),
    ]);
    let parsed = parse_page_overrides(Some(raw)).expect("top/bottom codes parse");
    assert_eq!(parsed.get(&1), Some(&PageOverride::ForceSplitTopBottom));
    assert_eq!(parsed.get(&2), Some(&PageOverride::ForceTopOnly));
    assert_eq!(parsed.get(&3), Some(&PageOverride::ForceBottomOnly));
    assert!(parse_page_overrides(Some(BTreeMap::from([(1, "middle".to_string())]))).is_err());
    assert!(parse_page_overrides(Some(BTreeMap::from([(0, "top".to_string())]))).is_err());
}

#[test]
fn gui_split_axis_and_vertical_order_reach_core_and_reject_invalid() {
    let mut gui = default_gui_options();
    gui.split_axis = "tb".to_string();
    gui.vertical_order = "btt".to_string();
    let core = gui.to_core(BTreeMap::new()).expect("valid options");
    assert_eq!(core.split_axis, SplitAxisMode::TopBottom);
    assert_eq!(core.vertical_order, VerticalOrder::BottomToTop);

    let mut bad_axis = default_gui_options();
    bad_axis.split_axis = "diagonal".to_string();
    assert!(bad_axis.to_core(BTreeMap::new()).is_err());
    let mut bad_order = default_gui_options();
    bad_order.vertical_order = "up".to_string();
    assert!(bad_order.to_core(BTreeMap::new()).is_err());

    // Settings saved before these fields existed must still deserialize.
    let legacy: GuiSplitOptions = serde_json::from_str(
        r#"{"ratio":1.2,"overlap":0.0,"noVisual":false,"gutterThreshold":18.0}"#,
    )
    .expect("legacy JSON deserializes");
    assert_eq!(legacy.split_axis, "auto");
    assert_eq!(legacy.vertical_order, "ttb");
}

#[test]
fn directory_exists_checks_directory_file_and_missing_paths() {
    let base = std::env::temp_dir().join(format!("pdfukei-gui-dir-test-{}", std::process::id()));
    let sub_dir = base.join("out");
    let file_path = base.join("sample.txt");
    let missing = base.join("missing");

    std::fs::create_dir_all(&sub_dir).expect("create temp test dir");
    std::fs::write(&file_path, b"x").expect("create temp test file");

    assert!(is_existing_directory(sub_dir.to_str().unwrap()));
    assert!(!is_existing_directory(file_path.to_str().unwrap()));
    assert!(!is_existing_directory(missing.to_str().unwrap()));
    assert!(!is_existing_directory("   "));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn system_arch_is_non_empty() {
    assert!(!get_system_arch().is_empty());
}

#[test]
fn issue_url_pins_destination_and_encodes_reserved_and_multibyte() {
    let body = "改行\nあり & # シャープ 日本語";
    let url = build_issue_url(body);
    assert!(
        url.starts_with("https://github.com/armaniacs/pdfukei/issues/new?body="),
        "destination must be pinned: {url}"
    );
    let encoded = url.split("?body=").nth(1).expect("body param");
    assert!(!encoded.contains('\n'), "newline must be encoded");
    assert!(!encoded.contains("&"), "raw & must be encoded");
    assert!(!encoded.contains("#"), "raw # must be encoded");
    // Unreserved marks stay readable (encodeURIComponent-compatible).
    assert!(percent_encode_issue_body("abc-_.!~*'()").contains("abc-_.!~*'()"));
    // Short bodies stay inline; huge encoded bodies fall back to clipboard.
    assert!(!issue_body_too_long("あ".repeat(10).as_str()));
    assert!(issue_body_too_long(
        "あ".repeat(MAX_ENCODED_BODY_LEN).as_str()
    ));
}

fn write_text_pdf(path: &std::path::Path, lines: &[&str]) {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut ops = vec![Operation::new("BT", vec![])];
    for line in lines {
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(
                line.as_bytes().to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ));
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

fn default_gui_options() -> GuiSplitOptions {
    GuiSplitOptions {
        direction_mode: "auto".to_string(),
        ratio: 1.2,
        overlap: 0.0,
        no_visual: true,
        gutter_threshold: 18.0,
        drop_blank_pages: true,
        prune_dropped_pages: false,
        redact_hidden: false,
        split_axis: default_split_axis(),
        vertical_order: default_vertical_order(),
        clean: GuiCleanOptions::default(),
    }
}

#[test]
fn process_batch_impl_emits_progress_and_commits_without_app_handle() {
    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    write_inspect_parity_pdf(&input, false);
    let out_dir = dir.path().join("out");
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let events = std::cell::RefCell::new(Vec::new());
    let emit = |event: batch::ProgressEvent| events.borrow_mut().push(event);
    let progress = batch::ProgressEmitter::new(&emit);
    batch::store_last_batch_measurement(Some(pdfukei::ocr::measurement::OcrMeasurement::default()));
    let response = batch::process_batch_impl(
        &progress,
        None,
        &manager,
        &cancel,
        vec![input.to_string_lossy().to_string()],
        Some(out_dir.to_string_lossy().to_string()),
        default_gui_options(),
        None,
        None,
        Some(false),
        None,
        None,
        None,
    )
    .expect("batch service works without AppHandle");
    assert_eq!(response.total_files, 1);
    assert_eq!(response.succeeded, 1);
    assert_eq!(response.failed, 0);
    let output = response.results[0]
        .output_path
        .as_ref()
        .expect("output path");
    assert!(Path::new(output).is_file(), "output PDF must be saved");
    let events = events.into_inner();
    assert!(events.iter().any(|e| e.stage == "processing"));
    let done = events
        .iter()
        .find(|e| e.stage == "done")
        .expect("done event");
    assert_eq!(done.percent, 100);
    assert!(done.message.starts_with("完了: scan.pdf"));
    // Structured page actions back the GUI log coloring (added-only field;
    // `logs` keeps the human-readable wording untouched).
    let result = &response.results[0];
    assert_eq!(result.page_actions.len(), 2);
    assert_eq!(result.page_actions[0].page_number, 1);
    assert_eq!(result.page_actions[0].action, "keep");
    assert_eq!(result.page_actions[1].page_number, 2);
    assert_eq!(result.page_actions[1].action, "split");
    // Each record points at its human-readable page line in `logs`.
    assert!(result.logs[result.page_actions[0].log_index].starts_with("Page "));
    assert!(result.logs[result.page_actions[1].log_index].starts_with("Page "));
    // Wire shape stays camelCase like every other GUI DTO.
    let json = serde_json::to_value(result).unwrap();
    assert_eq!(json["pageActions"][0]["pageNumber"], 1);
    assert_eq!(json["pageActions"][0]["action"], "keep");
    assert_eq!(json["pageActions"][0]["logIndex"], 1);
    assert_eq!(json["pageActions"][1]["pageNumber"], 2);
    assert_eq!(json["pageActions"][1]["action"], "split");
    // A batch without OCR clears the previous latest-batch measurement.
    assert!(get_ocr_measurement_report().is_none());
}

#[test]
fn batch_stop_flag_set_upfront_records_every_file_as_cancelled() {
    use std::sync::atomic::AtomicBool;

    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    let first = dir.path().join("first.pdf");
    let second = dir.path().join("second.pdf");
    write_inspect_parity_pdf(&first, false);
    write_inspect_parity_pdf(&second, false);
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = AtomicBool::new(true);
    let events = std::cell::RefCell::new(Vec::new());
    let emit = |event: batch::ProgressEvent| events.borrow_mut().push(event);
    let progress = batch::ProgressEmitter::new(&emit);
    let response = batch::process_batch_impl(
        &progress,
        None,
        &manager,
        &cancel,
        vec![
            first.to_string_lossy().to_string(),
            second.to_string_lossy().to_string(),
        ],
        Some(out_dir.to_string_lossy().to_string()),
        default_gui_options(),
        None,
        None,
        Some(false),
        None,
        None,
        None,
    )
    .expect("a stopped batch still returns the full result shape");
    assert_eq!(response.total_files, 2);
    assert_eq!(response.succeeded, 0);
    assert_eq!(response.failed, 2);
    for result in &response.results {
        assert!(!result.ok);
        assert_eq!(
            result.error.as_deref(),
            Some(batch::cancelled_message().as_str()),
            "stopped files fail with the pinned CleanCancelled wording"
        );
    }
    // Nothing was processed: no output written, only terminal error events.
    assert!(!out_dir.exists(), "a stopped batch must not write outputs");
    let events = events.into_inner();
    assert_eq!(events.len(), 2);
    assert!(
        events.iter().all(|e| e.stage == "error"),
        "unstarted files get only the terminal error event: {events:?}"
    );
}

#[test]
fn batch_stop_during_first_file_records_cancelled_and_skips_the_rest() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    let first = dir.path().join("first.pdf");
    let second = dir.path().join("second.pdf");
    write_inspect_parity_pdf(&first, false);
    write_inspect_parity_pdf(&second, false);
    let first_str = first.to_string_lossy().to_string();
    let second_str = second.to_string_lossy().to_string();

    let manager = Arc::new(SpeculativeManager::new());
    let options = default_gui_options();
    let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
    let key = SpeculativeKey::new(&first, &core_opts, None).unwrap();
    // A speculative job for the first file that only ends when cancelled
    // (bounded by a deadline so a broken cancel path fails the test instead
    // of hanging): the batch must join it and escape through the stop flag.
    manager.schedule(key.clone(), |cancel| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(PdfukeiError::CleanCancelled)
    });
    assert_eq!(manager.status(&key), SpeculativeStatus::Running);

    let events = Arc::new(std::sync::Mutex::new(Vec::<batch::ProgressEvent>::new()));
    let cancel = Arc::new(AtomicBool::new(false));
    // Watchdog thread: stop the batch once the first file starts processing,
    // i.e. in practice while it waits on the speculative join above.
    let events_for_watch = Arc::clone(&events);
    let cancel_for_watch = Arc::clone(&cancel);
    let watchdog = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let seen = events_for_watch
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|e| e.stage == "processing");
            if seen || Instant::now() >= deadline {
                cancel_for_watch.store(true, Ordering::Relaxed);
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });

    let events_for_emit = Arc::clone(&events);
    let emit = move |event: batch::ProgressEvent| {
        events_for_emit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event);
    };
    let progress = batch::ProgressEmitter::new(&emit);
    let response = batch::process_batch_impl(
        &progress,
        None,
        &manager,
        &cancel,
        vec![first_str.clone(), second_str.clone()],
        Some(out_dir.to_string_lossy().to_string()),
        default_gui_options(),
        None,
        None,
        Some(false),
        None,
        None,
        None,
    )
    .expect("a stopped batch still returns the full result shape");
    watchdog.join().unwrap();

    assert_eq!(response.total_files, 2);
    assert_eq!(response.succeeded, 0, "the stop must prevent any output");
    assert_eq!(response.failed, 2);
    assert_eq!(response.results[0].input_path, first_str);
    assert_eq!(response.results[1].input_path, second_str);
    for result in &response.results {
        assert!(!result.ok);
        assert_eq!(
            result.error.as_deref(),
            Some(batch::cancelled_message().as_str()),
            "in-progress and unstarted files both fail with the pinned CleanCancelled wording"
        );
    }
    assert!(
        !out_dir.exists(),
        "a stopped batch must not write any output PDF"
    );
    let events = events.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        !events
            .iter()
            .any(|e| e.stage == "processing" && e.file_path == second_str),
        "unstarted files must not be processed: {events:?}"
    );
    // The joined speculative job winds down and leaves the running map.
    let mut missing = false;
    for _ in 0..200 {
        if manager.status(&key) == SpeculativeStatus::Missing {
            missing = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(missing, "the joined job must be cancelled with the batch");
}

#[test]
fn cancellable_join_channel_distinguishes_stop_result_and_disconnect() {
    // PBI 2026-12-30-12: HelperDisconnected is not a stop request; stop wins
    // before reading the channel; a delivered result is Joined.
    let (tx, rx) = std::sync::mpsc::channel::<
        Option<Result<pdfukei::speculative::SpeculativeResult, PdfukeiError>>,
    >();
    drop(tx);
    let cancel = AtomicBool::new(false);
    assert!(
        matches!(
            batch::wait_join_channel(&rx, &cancel),
            batch::WaitJoinOutcome::HelperDisconnected
        ),
        "dropped sender without a stop must report HelperDisconnected"
    );

    let (tx_stop, rx_stop) = std::sync::mpsc::channel::<
        Option<Result<pdfukei::speculative::SpeculativeResult, PdfukeiError>>,
    >();
    let stopped = AtomicBool::new(true);
    assert!(
        matches!(
            batch::wait_join_channel(&rx_stop, &stopped),
            batch::WaitJoinOutcome::Stopped
        ),
        "a set stop flag must win before reading the channel"
    );
    drop(tx_stop);

    let (tx_ok, rx_ok) = std::sync::mpsc::channel::<
        Option<Result<pdfukei::speculative::SpeculativeResult, PdfukeiError>>,
    >();
    tx_ok.send(None).unwrap();
    assert!(
        matches!(
            batch::wait_join_channel(&rx_ok, &AtomicBool::new(false)),
            batch::WaitJoinOutcome::Joined(None)
        ),
        "a delivered result must surface as Joined"
    );
}

#[test]
fn batch_join_wait_escapes_through_cancel_flag() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("join.pdf");
    write_inspect_parity_pdf(&input, false);
    let options = default_gui_options();
    let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();

    // Normal path parity: a cache hit comes back through the wrapper untouched.
    let raw = std::fs::read(&input).unwrap();
    let result =
        run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let manager = Arc::new(SpeculativeManager::new());
    manager.insert_cached(key.clone(), result);
    let not_cancelled = AtomicBool::new(false);
    let cached = batch::take_or_join_cancellable(&manager, &key, &not_cancelled)
        .expect("cache hit joins through the wrapper");
    assert!(cached.is_ok(), "cache hit must stay a success: {cached:?}");
    assert_eq!(manager.status(&key), SpeculativeStatus::Missing);

    // Wait-escape: a job that never finishes on its own (deadline-bounded so
    // a broken escape fails instead of hanging) can only be left through the
    // cancel flag, which must also cancel the underlying job.
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let saw_cancel_for_job = Arc::clone(&saw_cancel);
    let outcome = manager.schedule(key.clone(), move |cancel| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        if cancel.load(Ordering::Relaxed) {
            saw_cancel_for_job.store(true, Ordering::Relaxed);
        }
        Err(PdfukeiError::CleanCancelled)
    });
    assert_eq!(outcome, ScheduleOutcome::Started);
    assert_eq!(manager.status(&key), SpeculativeStatus::Running);

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_for_wait = Arc::clone(&cancel);
    let manager_for_wait = Arc::clone(&manager);
    let key_for_wait = key.clone();
    let waiter = std::thread::spawn(move || {
        batch::take_or_join_cancellable(&manager_for_wait, &key_for_wait, &cancel_for_wait)
    });
    // The join cannot complete on its own (the job spins until cancelled), so
    // the only way the waiter can return after this point is the cancel path.
    std::thread::sleep(Duration::from_millis(100));
    cancel.store(true, Ordering::Relaxed);

    let joined = waiter.join().unwrap();
    assert!(
        joined.is_none(),
        "a cancelled join returns None so the direct split fails fast on the same flag: {joined:?}"
    );
    let mut job_stopped = false;
    for _ in 0..200 {
        if saw_cancel.load(Ordering::Relaxed) && manager.status(&key) == SpeculativeStatus::Missing
        {
            job_stopped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        job_stopped,
        "the joined job must observe the flag and leave the running map"
    );
}

#[test]
fn batch_cancel_state_rejects_concurrent_runs_and_releases_slot() {
    // PBI 2026-12-30-05: the backend holds at most one batch run; the slot
    // maps 1:1 to the active run and is released on guard drop.
    assert_eq!(BATCH_ALREADY_RUNNING_ERROR, "別のバッチ処理が実行中です");
    let state = BatchCancelState::default();
    let first = Arc::new(AtomicBool::new(false));
    let guard = state
        .try_acquire(Arc::clone(&first))
        .expect("first run admitted");

    // cancel_batch targets the active run's flag.
    assert!(state.request_stop());
    assert!(first.load(Ordering::Relaxed), "first run flag must be set");

    // A concurrent request is rejected and must not steal the slot.
    let second = Arc::new(AtomicBool::new(false));
    assert!(
        state.try_acquire(Arc::clone(&second)).is_none(),
        "a second concurrent batch must be rejected"
    );
    assert!(state.request_stop());
    assert!(
        !second.load(Ordering::Relaxed),
        "the rejected run's flag must stay untouched"
    );

    // After the run settles, the slot is empty and cancel_batch answers false.
    drop(guard);
    assert!(
        !state.request_stop(),
        "no active batch after the guard drops"
    );

    // A later run is admitted again.
    assert!(
        state
            .try_acquire(Arc::new(AtomicBool::new(false)))
            .is_some()
    );
}

#[test]
fn batch_stop_wiring_pins_split_ocr_and_join_propagation() {
    // Wiring pins at the source level; the behaviour is covered by the
    // batch_stop_* and batch_join_* tests above.
    let source = production_source();
    assert!(
        source.matches("Some(self.cancel)").count() >= 3,
        "the super-res split, the plain split, and the OCR extraction must all receive the batch flag"
    );
    assert!(
        source.contains("take_or_join_cancellable(self.speculative, &key, self.cancel)"),
        "load_split must join speculative jobs through the cancellable wrapper"
    );
    assert!(
        !source.contains("split_pdf_bytes(raw, core_opts)"),
        "the cancel-less split helper must not remain on the batch path"
    );
    let ocr_source = include_str!("ocr.rs");
    assert!(
        ocr_source.contains("extract_ocr_on_split_document_with_progress_and_cancel"),
        "the cancel-aware OCR extraction must flow into the core page-boundary checks"
    );
    assert!(
        ocr_source.contains("OcrMeasurement::accumulate"),
        "the cancel-aware wrapper must keep the OCR measurement accumulation"
    );
}

#[test]
fn ocr_measurement_window_starts_after_backend_build() {
    // PBI 2026-12-30-04: the elapsed window must match
    // pipeline::extract_ocr_after_split (timer starts after the backend is
    // built, so model download / initialization is not OCR time).
    let ocr_source = include_str!("ocr.rs");
    let fn_start = ocr_source
        .find("pub(crate) fn extract_with_progress_and_cancel")
        .expect("extract_with_progress_and_cancel present");
    let body = &ocr_source[fn_start..];
    let backend_at = body
        .find("build_backend_with_progress(")
        .expect("backend build present");
    let started_at = body
        .find("let started = Instant::now();")
        .expect("timer start present");
    let accumulate_at = body
        .find("OcrMeasurement::accumulate(")
        .expect("accumulate present");
    assert!(
        backend_at < started_at && started_at < accumulate_at,
        "OCR elapsed must start after the backend build and before accumulate \
         (backend={backend_at}, started={started_at}, accumulate={accumulate_at})"
    );
}

#[test]
fn suggest_metadata_preview_does_not_touch_latest_batch_measurement() {
    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    write_text_pdf(&input, &["Seikyu-sho"]);
    batch::store_last_batch_measurement(Some(pdfukei::ocr::measurement::OcrMeasurement::default()));
    let before = batch::latest_batch_measurement_markdown();
    let dto = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        None,
        &GuiSuggestOptions {
            ocr: None,
            ai: GuiAiRequestOptions {
                provider: "heuristic".to_string(),
                heuristic_refine: true,
                ai_base_url: None,
                ai_model: None,
                ai_api_key_env: None,
                ai_key_session: None,
                ai_timeout_secs: None,
                ai_comm_log: None,
            },
        },
    )
    .expect("heuristic suggestion");
    assert_eq!(dto.provider_used, "heuristic");
    assert_eq!(batch::latest_batch_measurement_markdown(), before);
    batch::store_last_batch_measurement(None);
}

#[test]
fn suggest_metadata_impl_returns_heuristic_proposal_without_app() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
    let dto = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        None,
        &GuiSuggestOptions {
            ocr: None,
            ai: GuiAiRequestOptions {
                provider: "heuristic".to_string(),
                heuristic_refine: true,
                ai_base_url: None,
                ai_model: None,
                ai_api_key_env: None,
                ai_key_session: None,
                ai_timeout_secs: None,
                ai_comm_log: None,
            },
        },
    )
    .expect("heuristic suggestion works without Tauri runtime");
    assert_eq!(dto.category, "その他・一時保管");
    assert_eq!(dto.suggested_filename, "2026-12-09_Seikyu-sho");
    assert_eq!(dto.provider_used, "heuristic");
}

#[test]
fn suggest_metadata_impl_rejects_unknown_provider() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    write_text_pdf(&input, &["hello"]);
    let err = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        None,
        &GuiSuggestOptions {
            ocr: None,
            ai: GuiAiRequestOptions {
                provider: "gpt".to_string(),
                heuristic_refine: true,
                ai_base_url: None,
                ai_model: None,
                ai_api_key_env: None,
                ai_key_session: None,
                ai_timeout_secs: None,
                ai_comm_log: None,
            },
        },
    )
    .expect_err("unknown provider must fail");
    assert!(err.contains("AIプロバイダ名が不正"), "unexpected: {err}");
}

#[test]
fn gui_ai_option_dtos_keep_flat_camel_case_json_contract() {
    let suggest: GuiSuggestOptions = serde_json::from_value(serde_json::json!({
        "ocr": null,
        "provider": "openai-compat",
        "heuristicRefine": false,
        "aiBaseUrl": "https://x/v1",
        "aiModel": "m",
        "aiApiKeyEnv": "K",
        "aiKeySession": "sk",
        "aiTimeoutSecs": 45,
        "aiCommLog": "/tmp/log"
    }))
    .expect("legacy flat suggest payload");
    assert_eq!(suggest.ai.provider, "openai-compat");
    assert!(!suggest.ai.heuristic_refine);
    assert_eq!(suggest.ai.ai_base_url.as_deref(), Some("https://x/v1"));
    assert_eq!(suggest.ai.ai_model.as_deref(), Some("m"));
    assert_eq!(suggest.ai.ai_api_key_env.as_deref(), Some("K"));
    assert_eq!(suggest.ai.ai_key_session.as_deref(), Some("sk"));
    assert_eq!(suggest.ai.ai_timeout_secs, Some(45));
    assert_eq!(suggest.ai.ai_comm_log.as_deref(), Some("/tmp/log"));

    let batch: GuiAiOptions = serde_json::from_value(serde_json::json!({
        "provider": "heuristic",
        "applyRename": true,
        "renameOverrides": { "/a.pdf": "x" },
        "aiModel": "m2"
    }))
    .expect("legacy flat batch payload");
    assert_eq!(batch.ai.provider, "heuristic");
    assert!(batch.ai.heuristic_refine);
    assert!(batch.apply_rename);
    assert_eq!(batch.rename_overrides.as_ref().unwrap()["/a.pdf"], "x");
    assert_eq!(batch.ai.ai_model.as_deref(), Some("m2"));

    let defaults: GuiSuggestOptions =
        serde_json::from_value(serde_json::json!({})).expect("defaults for empty payload");
    assert_eq!(defaults.ai.provider, "auto");
    assert!(defaults.ai.heuristic_refine);
    assert!(defaults.ocr.is_none());
}

#[test]
fn gui_suggestion_request_builder_is_shared_by_single_and_batch_inputs() {
    let openai = GuiAiRequestOptions {
        provider: "openai-compat".to_string(),
        heuristic_refine: false,
        ai_base_url: Some("https://example.test/v1".to_string()),
        ai_model: Some("m".to_string()),
        ai_api_key_env: Some("MY_KEY".to_string()),
        ai_key_session: Some("sk".to_string()),
        ai_timeout_secs: Some(42),
        ai_comm_log: Some("/tmp/ai.log".to_string()),
    };
    let sink: ai::NetworkSink = Arc::new(|_| {});
    let request = ai::build_suggestion_request(&openai, Some(&sink), "a.pdf").unwrap();
    assert_eq!(request.provider, AiProvider::OpenAiCompat);
    assert!(!request.heuristic_refine);
    let built = request.openai.as_ref().expect("openai request");
    assert_eq!(built.base_url.as_deref(), Some("https://example.test/v1"));
    assert_eq!(built.model.as_deref(), Some("m"));
    assert_eq!(built.api_key_env, "MY_KEY");
    assert_eq!(built.api_key_session.as_deref(), Some("sk"));
    assert_eq!(built.timeout_secs, 42);
    assert_eq!(built.comm_log.as_deref(), Some(Path::new("/tmp/ai.log")));
    assert_eq!(built.file_name.as_deref(), Some("a.pdf"));

    let heuristic = GuiAiRequestOptions {
        provider: "heuristic".to_string(),
        heuristic_refine: true,
        ai_base_url: None,
        ai_model: None,
        ai_api_key_env: None,
        ai_key_session: None,
        ai_timeout_secs: None,
        ai_comm_log: None,
    };
    let request = ai::build_suggestion_request(&heuristic, None, "b.pdf").unwrap();
    assert_eq!(request.provider, AiProvider::Heuristic);
    assert!(request.heuristic_refine);
    assert!(request.openai.is_none());

    let missing_sink = ai::build_suggestion_request(&openai, None, "a.pdf")
        .err()
        .expect("missing network sink must fail");
    assert!(missing_sink.contains("アプリ本体が必要"), "{missing_sink}");
    let bad = GuiAiRequestOptions {
        provider: "gpt".to_string(),
        ..openai
    };
    let err = ai::build_suggestion_request(&bad, Some(&sink), "a.pdf")
        .err()
        .expect("unknown provider must fail");
    assert!(err.contains("AIプロバイダ名が不正"), "{err}");
}

#[test]
fn suggest_metadata_impl_applies_clean_overrides_and_keeps_legacy_default() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    write_text_pdf(&input, &["Seikyu-sho"]);
    let suggest: GuiSuggestOptions =
        serde_json::from_value(serde_json::json!({ "provider": "heuristic" })).unwrap();
    let bad_clean: GuiCleanFileOverrides =
        serde_json::from_value(serde_json::json!({ "rotatePages": { "1": 30 } })).unwrap();
    let err = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        Some(bad_clean),
        &suggest,
    )
    .expect_err("invalid clean overrides must flow into split option resolution");
    assert!(err.contains("回転"), "{err}");

    let good_clean: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
        "rotatePages": { "1": 90 },
        "pageOverrides": { "1": { "noClean": true } }
    }))
    .unwrap();
    let with_clean = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        Some(good_clean),
        &suggest,
    )
    .expect("valid clean overrides still produce a suggestion");
    assert_eq!(with_clean.provider_used, "heuristic");
    let baseline = ai::suggest_metadata_impl(
        &noop_suggest_progress,
        None,
        input.to_str().unwrap(),
        default_gui_options(),
        None,
        None,
        &suggest,
    )
    .expect("legacy payload without cleanOverrides still works");
    assert_eq!(with_clean.suggested_filename, baseline.suggested_filename);
}

#[test]
fn comm_log_dir_resolves_and_purges_under_temp_home() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: only this test in the binary touches these variables, and
    // it restores them. Windows resolves via LOCALAPPDATA/APPDATA, Unix
    // via HOME, so all three must point at the temp dir for hermeticity.
    let old_home = std::env::var_os("HOME");
    let old_localappdata = std::env::var_os("LOCALAPPDATA");
    let old_appdata = std::env::var_os("APPDATA");
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("LOCALAPPDATA", &home);
        std::env::set_var("APPDATA", &home);
    }
    let result = get_ai_comm_log_dir();
    match old_home {
        Some(v) => unsafe { std::env::set_var("HOME", v) },
        None => unsafe { std::env::remove_var("HOME") },
    }
    match old_localappdata {
        Some(v) => unsafe { std::env::set_var("LOCALAPPDATA", v) },
        None => unsafe { std::env::remove_var("LOCALAPPDATA") },
    }
    match old_appdata {
        Some(v) => unsafe { std::env::set_var("APPDATA", v) },
        None => unsafe { std::env::remove_var("APPDATA") },
    }
    let path = result.expect("log dir resolves under temp HOME");
    assert!(
        PathBuf::from(&path).starts_with(&home),
        "must live under the OS data dir: {path}"
    );
    assert!(PathBuf::from(&path).is_dir());
}

#[test]
fn gui_ocr_options_convert_and_validate() {
    let opts = GuiOcrOptions {
        engine: "pp-ocrv6".to_string(),
        model: Some("medium".to_string()),
        min_score: 0.7,
        no_split: true,
        force_ocr: true,
        sidecar: true,
    };
    let core = opts.to_core().expect("valid OCR options");
    assert_eq!(core.engine, "pp-ocrv6");
    assert_eq!(core.model.as_deref(), Some("medium"));
    assert!((core.min_score - 0.7).abs() < 1e-12);
    assert!((core.dpi - pdfukei::ocr::DEFAULT_OCR_DPI).abs() < f32::EPSILON);
    assert!(
        core.model_dir.is_none(),
        "GUI always uses bundled/cache models"
    );

    let bad_model = GuiOcrOptions {
        model: Some("xl".to_string()),
        ..opts.clone()
    };
    assert!(bad_model.to_core().is_err());

    let bad_engine = GuiOcrOptions {
        engine: "nope".to_string(),
        ..opts.clone()
    };
    assert!(bad_engine.to_core().is_err());

    let bad_score = GuiOcrOptions {
        min_score: 1.5,
        ..opts.clone()
    };
    assert!(bad_score.to_core().is_err());
}

#[test]
fn gui_ocr_options_default_engine_when_ipc_omits_it() {
    let parsed: GuiOcrOptions = serde_json::from_str(r#"{"model":"tiny","minScore":0.5}"#).unwrap();
    assert_eq!(parsed.engine, "orono-tiny");
    assert_eq!(parsed.model.as_deref(), Some("tiny"));

    let minimal: GuiOcrOptions = serde_json::from_str("{}").unwrap();
    assert_eq!(minimal.model, None);
    assert!(
        !minimal.sidecar,
        "sidecar must default off for old settings"
    );
    assert!(minimal.to_core().is_ok());

    let with_sidecar: GuiOcrOptions =
        serde_json::from_str(r#"{"enabled":true,"sidecar":true}"#).unwrap();
    assert!(with_sidecar.sidecar);
}

#[test]
fn gui_sidecar_output_dir_uses_output_dir_or_input_parent() {
    let ocr_on = GuiOcrOptions {
        engine: "orono-tiny".to_string(),
        model: None,
        min_score: 0.5,
        no_split: false,
        force_ocr: false,
        sidecar: true,
    };
    let ocr_off = GuiOcrOptions {
        sidecar: false,
        ..ocr_on.clone()
    };
    let input = Path::new("/tmp/books/scan.pdf");
    assert_eq!(
        batch::gui_sidecar_output_dir(input, Some(Path::new("/tmp/out")), Some(&ocr_on)),
        Some(PathBuf::from("/tmp/out"))
    );
    assert_eq!(
        batch::gui_sidecar_output_dir(input, None, Some(&ocr_on)),
        Some(PathBuf::from("/tmp/books"))
    );
    assert_eq!(
        batch::gui_sidecar_output_dir(Path::new("scan.pdf"), None, Some(&ocr_on)),
        Some(PathBuf::from("."))
    );
    assert_eq!(
        batch::gui_sidecar_output_dir(input, None, Some(&ocr_off)),
        None
    );
    assert_eq!(batch::gui_sidecar_output_dir(input, None, None), None);
}

#[test]
fn list_ocr_engines_exposes_builtin_engine() {
    let engines = list_ocr_engines();
    let pp = engines
        .iter()
        .find(|e| e.id == "pp-ocrv6")
        .expect("pp-ocrv6");
    assert_eq!(pp.variants, vec!["small", "medium"]);
    assert_eq!(pp.default_variant, "medium");
}

#[test]
fn unsupported_variant_message_lists_the_engines_own_variants() {
    let msg = format_gui_error(PdfukeiError::UnsupportedOcrModel {
        engine: "orono-tiny".to_string(),
        variant: "large".to_string(),
        supported: "tiny".to_string(),
    });
    assert!(msg.contains("orono-tiny"), "{msg}");
    assert!(msg.contains("対応モデル: tiny"), "{msg}");
    assert!(!msg.contains("small / medium"), "{msg}");
}

#[test]
fn gui_lists_orono_tiny_first_then_pp_ocrv6() {
    let ids: Vec<String> = list_ocr_engines().into_iter().map(|e| e.id).collect();
    assert_eq!(ids, ["orono-tiny", "pp-ocrv6"]);
}

#[test]
fn gui_ai_provider_parses_four_backends() {
    assert_eq!(parse_gui_ai_provider("auto").unwrap(), AiProvider::Auto);
    assert_eq!(parse_gui_ai_provider("apple").unwrap(), AiProvider::Apple);
    assert_eq!(
        parse_gui_ai_provider("openai-compat").unwrap(),
        AiProvider::OpenAiCompat
    );
    assert_eq!(
        parse_gui_ai_provider("heuristic").unwrap(),
        AiProvider::Heuristic
    );
    assert_eq!(
        parse_gui_ai_provider("openai").unwrap(),
        AiProvider::OpenAiCompat
    );
    assert!(parse_gui_ai_provider("").is_err());
    assert!(parse_gui_ai_provider("gpt").is_err());
}

#[test]
fn rename_action_covers_approve_reject_and_fallback() {
    use RenameAction::*;
    assert_eq!(
        batch::resolve_batch_name(Some("  見積_2026  "), Some("請求書"), true),
        Rename("見積_2026".to_string())
    );
    // Explicit empty override keeps the default even with apply_rename.
    assert_eq!(
        batch::resolve_batch_name(Some("   "), Some("請求書"), true),
        KeepDefault
    );
    assert_eq!(
        batch::resolve_batch_name(None, Some("請求書"), true),
        Rename("請求書".to_string())
    );
    assert_eq!(
        batch::resolve_batch_name(None, Some("請求書"), false),
        KeepDefault
    );
    assert_eq!(batch::resolve_batch_name(None, None, true), KeepDefault);
    // Path traversal in a custom name is neutralized.
    assert_eq!(
        batch::resolve_batch_name(Some("../etc"), Some("請求書"), true),
        Rename("___etc".to_string())
    );
}

#[test]
fn text_decision_resolves_per_file_over_global() {
    use std::collections::BTreeMap;
    // override wins
    assert_eq!(
        batch::resolve_text_mode(
            Some(true),
            Some(&{
                let mut m = BTreeMap::new();
                m.insert("/a.pdf".to_string(), false);
                m
            }),
            "/a.pdf"
        ),
        TextEmbedMode::KeepExisting
    );
    // no override falls back to global
    assert_eq!(
        batch::resolve_text_mode(Some(true), None, "/a.pdf"),
        TextEmbedMode::ReplaceExisting
    );
    assert_eq!(
        batch::resolve_text_mode(None, None, "/a.pdf"),
        TextEmbedMode::KeepExisting
    );
    // override map without this file falls back to global
    assert_eq!(
        batch::resolve_text_mode(
            Some(true),
            Some(&{
                let mut m = BTreeMap::new();
                m.insert("/other.pdf".to_string(), false);
                m
            }),
            "/a.pdf"
        ),
        TextEmbedMode::ReplaceExisting
    );
    // override for this file wins over global
    assert_eq!(
        batch::resolve_text_mode(
            Some(false),
            Some(&{
                let mut m = BTreeMap::new();
                m.insert("/a.pdf".to_string(), true);
                m
            }),
            "/a.pdf"
        ),
        TextEmbedMode::ReplaceExisting
    );
}

fn write_inspect_parity_pdf(path: &std::path::Path, with_text: bool) {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    let mut add_page = |w: i64, h: i64, mut ops: Vec<Operation>| {
        if with_text {
            ops.insert(0, Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(
                    b"sample".to_vec(),
                    lopdf::StringFormat::Literal,
                )],
            ));
            ops.push(Operation::new("ET", vec![]));
        }
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    };

    // Page 1: portrait single page.
    add_page(
        400,
        600,
        vec![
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
        ],
    );
    // Page 2: landscape spread split into two output pages.
    add_page(
        1000,
        600,
        vec![
            Operation::new("g", vec![Object::Real(0.1)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(50.0),
                    Object::Real(100.0),
                    Object::Real(900.0),
                    Object::Real(400.0),
                ],
            ),
            Operation::new("f", vec![]),
        ],
    );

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
    std::fs::write(path, buf).unwrap();
}

fn legacy_inspect_response(path: &std::path::Path, core_opts: &SplitOptions) -> InspectResponseDto {
    let p = PathBuf::from(path);
    let inspection = pdfukei::preview::inspect_pdf_file(&p, core_opts).unwrap();
    let text_layer = std::fs::read(&p)
        .ok()
        .and_then(|raw| pdfukei::splitter::split_pdf_bytes(raw, core_opts).ok())
        .map(|(doc, report)| {
            let pages = pdfukei::pdf_text::page_text_presence(&doc, &report.output_layout)
                .unwrap_or_default();
            pdfukei::preview::TextLayerSummaryDto::from_pages(&pages)
        });
    InspectResponseDto::new(
        path.to_string_lossy().to_string(),
        file_name_of(&p),
        &inspection,
        text_layer,
    )
}

#[test]
fn inspect_single_parse_matches_legacy_for_text_and_scanned_pdfs() {
    let dir = tempfile::tempdir().unwrap();
    let opts = default_gui_options()
        .to_core(BTreeMap::new())
        .expect("valid GUI defaults");

    for (name, with_text) in [("text.pdf", true), ("scan.pdf", false)] {
        let input = dir.path().join(name);
        write_inspect_parity_pdf(&input, with_text);

        let expected = legacy_inspect_response(&input, &opts);
        let actual = inspect_pdf_impl(input.to_string_lossy().to_string(), &opts)
            .expect("combined inspection must succeed");

        assert_eq!(
            serde_json::to_value(&actual).unwrap(),
            serde_json::to_value(&expected).unwrap(),
            "combined path must match legacy inspect + split parity for {name}"
        );

        let json = serde_json::to_value(&actual).unwrap();
        assert_eq!(json["inputPages"], 2);
        assert_eq!(json["outputPages"], 3);
        assert_eq!(json["splitCount"], 1);
        if with_text {
            assert_eq!(json["textLayer"]["pagesWithText"], 3);
            assert_eq!(json["textLayer"]["totalOutputPages"], 3);
        } else {
            assert_eq!(json["textLayer"]["pagesWithText"], 0);
            assert_eq!(json["textLayer"]["totalOutputPages"], 3);
            assert!(json["textLayer"]["pages"].as_array().unwrap().is_empty());
        }
    }
}

#[test]
fn inspect_single_parse_uses_shared_gui_error_formatting() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.pdf");
    let opts = default_gui_options()
        .to_core(BTreeMap::new())
        .expect("valid GUI defaults");
    let expected = pdfukei::preview::inspect_pdf_file(&missing, &opts)
        .map_err(|e| format!("{:#}", format_gui_error(e)))
        .unwrap_err();
    let actual = inspect_pdf_impl(missing.to_string_lossy().to_string(), &opts).unwrap_err();
    assert_eq!(actual, expected);
    assert!(
        actual.contains("PDF '") && actual.contains("を読み込めませんでした"),
        "GUI boundary must return the shared Japanese error: {actual}"
    );
    assert!(actual.contains("missing.pdf"), "{actual}");
}

#[test]
fn inspect_command_does_not_repeat_file_read_or_split_parse() {
    // Normalize CRLF so the region markers also match Windows checkouts.
    let source = production_source();
    let start = source
        .find("fn inspect_pdf_impl(")
        .expect("inspect_pdf_impl must exist");
    let end = source[start..]
        .find("#[tauri::command]\nasync fn render_page_preview")
        .expect("render_page_preview must follow inspect_pdf_file")
        + start;
    let region = &source[start..end];
    assert!(
        region.contains("inspect_pdf_file_with_text_layer"),
        "inspect command must use the single-parse core API"
    );
    assert!(
        !region.contains("std::fs::read"),
        "inspect command must not re-read the PDF file"
    );
    assert!(
        !region.contains("split_pdf_bytes"),
        "inspect command must not re-parse via split_pdf_bytes"
    );
}

#[test]
fn inspect_response_carries_text_layer_summary() {
    let dto = pdfukei::preview::TextLayerSummaryDto {
        pages_with_text: 2,
        total_output_pages: 4,
        pages: vec![pdfukei::preview::TextLayerPageDto {
            output_page_number: 1,
            source_input_page: 1,
            has_text_layer: true,
        }],
    };
    let json = serde_json::to_value(&dto).unwrap();
    // DTOs are camelCase (like every other GUI DTO): pagesWithText, hasTextLayer.
    assert_eq!(json["pagesWithText"], 2);
    assert_eq!(json["totalOutputPages"], 4);
    assert_eq!(json["pages"][0]["hasTextLayer"], true);
    assert_eq!(json["pages"][0]["outputPageNumber"], 1);
}

#[test]
fn progress_percent_tracks_pages_and_never_hits_100_while_in_flight() {
    // Single-file job: 0% at start, tracks OCR pages, caps at 99% until done.
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Processing, None, None),
        0
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Ocr, Some(1), Some(16)),
        6
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Ocr, Some(8), Some(16)),
        50
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Ocr, Some(15), Some(16)),
        94
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Ocr, Some(16), Some(16)),
        99
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Ai, None, None),
        99
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Save, None, None),
        99
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Done, None, None),
        100
    );

    // Two-file batch: file 1 spans 0..50%, file 2 spans 50..100%.
    assert_eq!(
        batch::compute_progress_percent(0, 2, batch::BatchStage::Processing, None, None),
        0
    );
    assert_eq!(
        batch::compute_progress_percent(0, 2, batch::BatchStage::Ocr, Some(8), Some(16)),
        25
    );
    assert_eq!(
        batch::compute_progress_percent(0, 2, batch::BatchStage::Done, None, None),
        50
    );
    assert_eq!(
        batch::compute_progress_percent(1, 2, batch::BatchStage::Processing, None, None),
        50
    );
    assert_eq!(
        batch::compute_progress_percent(1, 2, batch::BatchStage::Ocr, Some(15), Some(16)),
        97
    );
    assert_eq!(
        batch::compute_progress_percent(1, 2, batch::BatchStage::Ocr, Some(16), Some(16)),
        99
    );
    assert_eq!(
        batch::compute_progress_percent(1, 2, batch::BatchStage::Done, None, None),
        100
    );
}

#[test]
fn batch_stage_as_str_pins_the_ipc_stage_vocabulary() {
    // The wire values are the JS contract (gui/dist/batch_controller.js
    // branches on them) and must stay byte-identical to the historical
    // `&'static str` literals.
    assert_eq!(batch::BatchStage::Processing.as_str(), "processing");
    assert_eq!(batch::BatchStage::Ocr.as_str(), "ocr");
    assert_eq!(batch::BatchStage::Model.as_str(), "model");
    assert_eq!(batch::BatchStage::Ai.as_str(), "ai");
    assert_eq!(batch::BatchStage::Save.as_str(), "save");
    assert_eq!(batch::BatchStage::Done.as_str(), "done");
    assert_eq!(batch::BatchStage::Error.as_str(), "error");
}

#[test]
fn progress_event_serialization_keeps_camel_case_and_stage_from_enum() {
    let event = batch::ProgressEvent {
        file_index: 1,
        total_files: 2,
        page_done: Some(3),
        page_total: Some(4),
        percent: 42,
        file_path: "/tmp/scan.pdf".to_string(),
        file_name: "scan.pdf".to_string(),
        stage: batch::BatchStage::Ocr.as_str(),
        message: "OCR処理中".to_string(),
    };
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["fileIndex"], 1);
    assert_eq!(json["totalFiles"], 2);
    assert_eq!(json["pageDone"], 3);
    assert_eq!(json["pageTotal"], 4);
    assert_eq!(json["filePath"], "/tmp/scan.pdf");
    assert_eq!(json["fileName"], "scan.pdf");
    assert_eq!(json["stage"], batch::BatchStage::Ocr.as_str());
    assert_eq!(json["stage"], "ocr");
    assert_eq!(json["message"], "OCR処理中");
}

fn sample_download(index: usize, done: u64, total: Option<u64>) -> ModelDownloadProgress {
    ModelDownloadProgress {
        file_name: "koume_int8_light.onnx".to_string(),
        file_index: index,
        file_count: 4,
        bytes_done: done,
        bytes_total: total,
    }
}

#[test]
fn model_stage_progress_is_monotonic_and_capped_at_99() {
    let mb = 1024 * 1024;
    let mut last = 0u8;
    for index in 0..4 {
        for step in 0..=4u64 {
            let p = sample_download(index, step * mb, Some(4 * mb));
            let units = ocr::model_download_units(&p);
            let pct = batch::compute_progress_percent(
                0,
                1,
                batch::BatchStage::Model,
                Some(units),
                Some(1000),
            );
            assert!(pct >= last, "{index}/{step}: {pct} < {last}");
            assert!(pct <= 99);
            last = pct;
        }
    }
    assert_eq!(last, 99);
    assert_eq!(
        ocr::model_download_units(&sample_download(0, 0, Some(10))),
        0
    );
    assert_eq!(
        ocr::model_download_units(&sample_download(1, 5, Some(10))),
        375
    );
    assert_eq!(
        ocr::model_download_units(&sample_download(3, 10, Some(10))),
        1000
    );
    assert_eq!(ocr::model_download_units(&sample_download(2, 7, None)), 500);
    assert_eq!(
        ocr::model_download_units(&sample_download(0, 99, Some(10))),
        250
    );
}

#[test]
fn model_download_message_shows_file_position_and_megabytes() {
    let mb = 1024 * 1024;
    let p = sample_download(1, 12 * mb + mb / 4, Some(22 * mb));
    assert_eq!(
        ocr::format_model_download_message(0, 1, &p),
        "OCRモデルを取得中 (2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
    );
    assert_eq!(
        ocr::format_model_download_message(1, 3, &p),
        "OCRモデルを取得中 (2/3件・2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
    );
    assert_eq!(
        ocr::format_model_download_message(0, 1, &sample_download(0, 5, None)),
        "OCRモデルを取得中 (1/4ファイル): koume_int8_light.onnx"
    );
}

#[test]
fn suggest_infer_stage_message_covers_all_providers() {
    for provider in [
        AiProvider::Auto,
        AiProvider::Apple,
        AiProvider::OpenAiCompat,
        AiProvider::Heuristic,
    ] {
        let msg = ai::suggest_infer_stage_message(provider);
        assert!(
            msg.contains("提案を生成"),
            "unexpected message for {provider:?}: {msg}"
        );
    }
}

#[test]
fn validate_batch_inputs_rejects_exact_and_symlink_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.pdf");
    let b = dir.path().join("b.pdf");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();
    let a_str = a.to_string_lossy().to_string();
    let b_str = b.to_string_lossy().to_string();
    assert!(batch::validate_batch_inputs(&[a_str.clone(), a_str.clone()]).is_err());
    assert!(batch::validate_batch_inputs(&[a_str.clone(), b_str.clone()]).is_ok());

    #[cfg(unix)]
    {
        let link = dir.path().join("link.pdf");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        let err = batch::validate_batch_inputs(&[a_str, link.to_string_lossy().to_string()])
            .expect_err("symlink duplicate must be rejected");
        assert!(err.contains("複数指定"), "{err}");
    }
}

#[test]
fn latest_batch_measurement_report_is_scoped_to_stored_batch() {
    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    batch::store_last_batch_measurement(None);
    assert!(get_ocr_measurement_report().is_none());

    batch::store_last_batch_measurement(Some(pdfukei::ocr::measurement::OcrMeasurement::default()));
    let report = get_ocr_measurement_report().expect("stored batch report");
    assert!(report.contains("## OCR measurement"), "{report}");
    assert!(report.contains("- pages: 0"), "{report}");

    batch::store_last_batch_measurement(None);
    assert!(get_ocr_measurement_report().is_none());
}

#[test]
fn preview_response_serializes_page_dimensions_in_camel_case() {
    let response = preview::PreviewResponse {
        page_number: 1,
        width: 960,
        height: 1280,
        page_width_pt: 612.0,
        page_height_pt: 792.0,
        data_url: "data:image/png;base64,".to_string(),
    };
    let value = serde_json::to_value(response).unwrap();
    assert_eq!(value["pageNumber"], 1);
    assert_eq!(value["width"], 960);
    assert_eq!(value["height"], 1280);
    assert_eq!(value["pageWidthPt"], 612.0);
    assert_eq!(value["pageHeightPt"], 792.0);
    assert_eq!(value["dataUrl"], "data:image/png;base64,");
}

#[test]
fn homepage_url_pins_github_pages_destination() {
    assert_eq!(HOMEPAGE_URL, "https://armaniacs.github.io/pdfukei/");
}

#[test]
fn gui_clean_options_convert_to_core_clean_options_parity() {
    let gui: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "autoRotate": true,
        "adaptiveGutter": true,
        "marginMode": "a4",
        "whiten": true,
        "whitenStrength": 0.7,
        "darkenInk": true,
        "inkStrength": 0.8,
        "enhanceText": true,
        "enhanceStrength": 0.6,
        "despeckle": true,
        "cleanMode": "mono",
        "cleanDpi": 200,
        "dewarp": true,
        "dewarpDepth": 3.0,
        "rotatePages": { "1": 90, "3": -90 },
        "pageOverrides": {
            "2": {
                "contentBox": [0.1, 0.2, 0.9, 0.8],
                "noClean": false,
                "mode": "off",
                "dewarpMode": "auto",
                "dewarpMesh": {
                    "topPts": [[0.0, 0.01], [1.0, 0.0]],
                    "bottomPts": [[0.0, 0.99], [1.0, 1.0]],
                    "depthPerception": 2.5
                }
            }
        }
    }))
    .expect("valid camelCase GuiCleanOptions");
    let core = gui.to_core().expect("valid GUI clean options");
    assert!(core.deskew && core.crop_border && core.unify_margins);
    assert!(core.auto_rotate && core.adaptive_gutter);
    assert_eq!(core.margin_mode, MarginMode::A4);
    assert!(core.whiten && core.despeckle);
    assert!((core.whiten_strength - 0.7).abs() < 1e-12);
    assert!(core.darken_ink);
    assert!((core.ink_strength - 0.8).abs() < 1e-12);
    assert!(core.enhance_text);
    assert!((core.enhance_strength - 0.6).abs() < 1e-12);
    assert_eq!(core.mode, CleanMode::Mono);
    assert_eq!(core.dpi, 200.0);
    assert!(core.dewarp);
    assert!((core.dewarp_depth - 3.0).abs() < 1e-12);
    assert_eq!(core.rotate_pages.get(&1), Some(&Rotation::Deg90));
    assert_eq!(core.rotate_pages.get(&3), Some(&Rotation::Deg270));
    let ov = core.page_overrides.get(&2).expect("page 2 override");
    assert_eq!(
        ov.content_box,
        Some(NormalizedRect {
            x0: 0.1,
            y0: 0.2,
            x1: 0.9,
            y1: 0.8
        })
    );
    assert!(!ov.no_clean);
    assert_eq!(ov.mode, Some(PageCleanModeOverride::Off));
    assert_eq!(ov.dewarp_mode, Some(PageDewarpOverride::Auto));
    let mesh = ov.dewarp_mesh.as_ref().expect("manual mesh");
    assert_eq!(mesh.top_pts.len(), 2);
    assert!((mesh.depth_perception - 2.5).abs() < 1e-12);
}

#[test]
fn gui_clean_options_default_matches_core_and_empty_json() {
    let defaults = GuiCleanOptions::default();
    assert_eq!(
        defaults.to_core().expect("default GUI options are valid"),
        CleanOptions::default()
    );
    let empty: GuiCleanOptions =
        serde_json::from_value(serde_json::json!({})).expect("empty JSON uses GUI defaults");
    assert_eq!(empty.to_core().unwrap(), CleanOptions::default());
    assert_eq!(empty.margin_mode, MarginMode::default().as_str());
    assert_eq!(empty.clean_mode, CleanMode::default().as_str());
    assert!(empty.protect_figures);
}

#[test]
fn gui_clean_options_reject_invalid_parameters() {
    let base = GuiCleanOptions::default();
    for bad in [
        GuiCleanOptions {
            whiten_strength: 1.5,
            ..base.clone()
        },
        GuiCleanOptions {
            whiten_strength: f64::NAN,
            ..base.clone()
        },
        GuiCleanOptions {
            ink_strength: -0.1,
            ..base.clone()
        },
        GuiCleanOptions {
            ink_strength: 1.5,
            ..base.clone()
        },
        GuiCleanOptions {
            ink_strength: f64::NAN,
            ..base.clone()
        },
        GuiCleanOptions {
            enhance_strength: -0.1,
            ..base.clone()
        },
        GuiCleanOptions {
            enhance_strength: 1.5,
            ..base.clone()
        },
        GuiCleanOptions {
            enhance_strength: f64::NAN,
            ..base.clone()
        },
        GuiCleanOptions {
            clean_dpi: 20.0,
            ..base.clone()
        },
        GuiCleanOptions {
            clean_dpi: 700.0,
            ..base.clone()
        },
        GuiCleanOptions {
            margin_mode: "letter".to_string(),
            ..base.clone()
        },
        GuiCleanOptions {
            clean_mode: "color".to_string(),
            ..base.clone()
        },
    ] {
        assert!(bad.to_core().is_err());
    }

    let mut bad_rot = base.clone();
    bad_rot.rotate_pages.insert(1, 45);
    assert!(bad_rot.to_core().is_err());

    let mut zero_rot = base.clone();
    zero_rot.rotate_pages.insert(0, 90);
    assert!(zero_rot.to_core().is_err());

    let mut bad_box = base.clone();
    bad_box.page_overrides.insert(
        1,
        GuiCleanPageOverride {
            content_box: Some([0.8, 0.1, 0.2, 0.9]),
            no_clean: false,
            mode: None,
            ..Default::default()
        },
    );
    assert!(bad_box.to_core().is_err());

    // Dewarp-specific validation: depth range, mode enum, and mesh bounds.
    for bad in [
        GuiCleanOptions {
            dewarp_depth: 0.1,
            ..base.clone()
        },
        GuiCleanOptions {
            dewarp_depth: 6.0,
            ..base.clone()
        },
        GuiCleanOptions {
            dewarp_depth: f64::NAN,
            ..base.clone()
        },
    ] {
        assert!(bad.to_core().is_err());
    }
    let mut bad_dewarp_mode = base.clone();
    bad_dewarp_mode.page_overrides.insert(
        1,
        GuiCleanPageOverride {
            dewarp_mode: Some("manual".to_string()),
            ..Default::default()
        },
    );
    assert!(bad_dewarp_mode.to_core().is_err());
    let mut zero_page = base.clone();
    zero_page
        .page_overrides
        .insert(0, GuiCleanPageOverride::default());
    assert!(zero_page.to_core().is_err());
    let mut bad_mesh = base;
    bad_mesh.page_overrides.insert(
        1,
        GuiCleanPageOverride {
            dewarp_mesh: Some(GuiDewarpMesh {
                top_pts: vec![[0.0, 0.9], [1.0, 0.9]],
                bottom_pts: vec![[0.0, 0.1], [1.0, 0.1]],
                depth_perception: 2.0,
            }),
            ..Default::default()
        },
    );
    assert!(bad_mesh.to_core().is_err());
}

#[test]
fn gui_clean_options_ink_contrast_deserializes_defaults_and_overrides() {
    let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "whiten": true,
        "whitenStrength": 0.6
    }))
    .expect("legacy JSON without ink contrast fields");
    assert!(!legacy.darken_ink);
    assert!((legacy.ink_strength - pdfukei::clean::DEFAULT_INK_STRENGTH).abs() < 1e-12);
    assert!(legacy.whiten);
    assert!((legacy.whiten_strength - 0.6).abs() < 1e-12);

    let configured: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "darkenInk": true,
        "inkStrength": 0.25
    }))
    .expect("configured ink contrast fields");
    let core = configured.to_core().expect("valid ink contrast options");
    assert!(core.darken_ink);
    assert!((core.ink_strength - 0.25).abs() < 1e-12);
}

#[test]
fn gui_clean_options_protect_figures_deserializes_default_true_and_overrides() {
    let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "darkenInk": true,
        "inkStrength": 0.8
    }))
    .expect("legacy JSON without protectFigures");
    assert!(legacy.protect_figures);
    assert!(legacy.to_core().unwrap().protect_figures);

    let enabled: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "darkenInk": true,
        "protectFigures": true
    }))
    .expect("protectFigures true");
    assert!(enabled.to_core().unwrap().protect_figures);

    let disabled: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "darkenInk": true,
        "protectFigures": false
    }))
    .expect("protectFigures false");
    assert!(!disabled.protect_figures);
    assert!(!disabled.to_core().unwrap().protect_figures);
}

#[test]
fn gui_clean_options_enhance_text_deserializes_defaults_and_overrides() {
    let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "whiten": true,
        "whitenStrength": 0.6
    }))
    .expect("legacy JSON without enhance text fields");
    assert!(!legacy.enhance_text);
    assert!((legacy.enhance_strength - pdfukei::clean::DEFAULT_ENHANCE_STRENGTH).abs() < 1e-12);
    let core = legacy.to_core().expect("legacy defaults valid");
    assert!(!core.enhance_text);
    assert!((core.enhance_strength - 0.5).abs() < 1e-12);
    assert!(!core.is_layer2_enabled() || core.whiten);

    let configured: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enhanceText": true,
        "enhanceStrength": 0.25
    }))
    .expect("configured enhance text fields");
    let core = configured.to_core().expect("valid enhance text options");
    assert!(core.enhance_text);
    assert!((core.enhance_strength - 0.25).abs() < 1e-12);
    assert!(core.is_layer2_enabled());

    let zero: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enhanceText": true,
        "enhanceStrength": 0.0
    }))
    .expect("zero enhance strength");
    let core = zero.to_core().unwrap();
    assert!(core.enhance_text);
    assert!(
        !core.is_layer2_enabled(),
        "standalone strength 0 must not enable Layer 2"
    );

    let invalid: GuiCleanOptions = serde_json::from_value(serde_json::json!({
        "enhanceText": true,
        "enhanceStrength": 1.5
    }))
    .expect("serde accepts range; validation rejects");
    let err = invalid.to_core().unwrap_err();
    assert!(err.contains("文字の明瞭化の強さ"), "err={err}");
    assert!(
        !err.contains("--enhance-strength"),
        "GUI error must be Japanese"
    );
}

#[test]
fn gui_clean_file_overrides_apply_rotations_and_page_overrides() {
    let mut core = GuiCleanOptions::default().to_core().unwrap();
    let file_ov: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
        "rotatePages": { "2": 90 },
        "pageOverrides": {
            "1": { "noClean": true, "mode": "mono" },
            "3": { "contentBox": [0.05, 0.05, 0.95, 0.95] },
            "4": {
                "dewarpMode": "off",
                "dewarpMesh": {
                    "topPts": [[0.0, 0.02], [1.0, 0.01]],
                    "bottomPts": [[0.0, 0.98], [1.0, 0.99]],
                    "depthPerception": 3.0
                }
            }
        }
    }))
    .unwrap();
    file_ov.apply_to(&mut core).unwrap();
    assert_eq!(core.rotate_pages.get(&2), Some(&Rotation::Deg90));
    let p1 = core.page_overrides.get(&1).unwrap();
    assert!(p1.no_clean);
    assert_eq!(p1.mode, Some(PageCleanModeOverride::Mono));
    let p3 = core.page_overrides.get(&3).unwrap();
    assert!(p3.content_box.is_some());
    let p4 = core.page_overrides.get(&4).unwrap();
    assert_eq!(p4.dewarp_mode, Some(PageDewarpOverride::Off));
    assert!((p4.dewarp_mesh.as_ref().unwrap().depth_perception - 3.0).abs() < 1e-12);

    let invalid: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
        "rotatePages": { "1": 30 }
    }))
    .unwrap();
    assert!(invalid.apply_to(&mut core).is_err());
}

#[test]
fn resolve_gui_split_options_applies_overrides_clean_and_ocr_no_split() {
    let mut options = default_gui_options();
    options.clean.whiten = true;
    options.clean.clean_mode = "gray".to_string();
    let page_overrides =
        BTreeMap::from([(1usize, "split".to_string()), (2usize, "auto".to_string())]);
    let clean_override: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
        "rotatePages": { "2": 90 },
        "pageOverrides": { "3": { "noClean": true } }
    }))
    .unwrap();

    let split = resolve_gui_split_options(
        &options,
        Some(page_overrides),
        Some(&clean_override),
        Some(true),
    )
    .unwrap();
    assert!(split.no_split);
    assert_eq!(
        split.page_overrides.get(&1),
        Some(&PageOverride::ForceSplit)
    );
    assert!(!split.page_overrides.contains_key(&2));
    assert_eq!(split.clean.rotate_pages.get(&2), Some(&Rotation::Deg90));
    assert!(
        split
            .clean
            .page_overrides
            .get(&3)
            .is_some_and(|ov| ov.no_clean)
    );
    assert!(split.clean.whiten);
    assert_eq!(split.clean.mode, CleanMode::Gray);

    // Validation order is page overrides -> split options -> clean overrides.
    let bad_page_overrides = BTreeMap::from([(1usize, "garbage".to_string())]);
    let bad_clean_override: GuiCleanFileOverrides =
        serde_json::from_value(serde_json::json!({ "rotatePages": { "1": 30 } })).unwrap();
    let err = resolve_gui_split_options(
        &options,
        Some(bad_page_overrides),
        Some(&bad_clean_override),
        None,
    )
    .unwrap_err();
    assert!(err.contains("不正なページ上書き指定"), "{err}");
}

#[test]
fn render_cleaned_page_preview_returns_after_png_for_synthetic_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("synthetic.pdf");
    write_inspect_parity_pdf(&input, false);

    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            enabled: true,
            whiten: false,
            despeckle: false,
            clean_dpi: 72.0,
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };
    let mut core = options.to_core(BTreeMap::new()).unwrap();
    let before = pdfukei::preview::render_page_preview_png(&input, 1, 480.0).unwrap();
    assert!((before.width_pt - 400.0).abs() < 0.01);
    assert!((before.height_pt - 600.0).abs() < 0.01);
    let after = pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 480.0).unwrap();
    assert!(after.width_pt > 0.0 && after.height_pt > 0.0);
    assert!(after.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(after.width > 0 && after.height > 0);
    assert!(after.width <= 480);
    assert_ne!(
        before.png_bytes, after.png_bytes,
        "After preview must reflect Layer 1 cleanup"
    );

    // Output page 2 (from split spread) is renderable too; out-of-range errors.
    let out2 = pdfukei::preview::render_cleaned_page_preview_png(&input, 2, &core, 480.0).unwrap();
    assert!(out2.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(matches!(
        pdfukei::preview::render_cleaned_page_preview_png(&input, 0, &core, 480.0),
        Err(PdfukeiError::ZeroPageNumber { .. })
    ));
    assert!(matches!(
        pdfukei::preview::render_cleaned_page_preview_png(&input, 99, &core, 480.0),
        Err(PdfukeiError::PageOutOfRange { .. })
    ));

    // Layer 2 whitening + per-file page override also flows through.
    core.clean.whiten = true;
    core.clean.mode = CleanMode::Gray;
    let file_ov = GuiCleanFileOverrides {
        rotate_pages: BTreeMap::new(),
        page_overrides: BTreeMap::from([(
            2,
            GuiCleanPageOverride {
                mode: Some("off".to_string()),
                ..Default::default()
            },
        )]),
    };
    file_ov.apply_to(&mut core.clean).unwrap();
    let preview2 =
        pdfukei::preview::render_cleaned_page_preview_png(&input, 2, &core, 320.0).unwrap();
    assert!(preview2.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
}

#[test]
fn estimate_dewarp_mesh_ipc_returns_auto_and_manual_meshes_and_preview_dewarps() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("dewarp.pdf");
    write_inspect_parity_pdf(&input, false);
    let path = input.to_string_lossy().to_string();
    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            dewarp: true,
            clean_dpi: 72.0,
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };

    // Auto estimate always returns a mesh (flat pages keep the identity-ish curve).
    let estimate = estimate_dewarp_mesh_impl(path.clone(), 1, options.clone(), None, None).unwrap();
    let auto_mesh = estimate.mesh.expect("auto estimate returns a mesh");
    assert!((0.5..=5.0).contains(&auto_mesh.depth_perception));

    // Manual mesh override is returned verbatim (and wins over auto).
    let manual = GuiDewarpMesh {
        top_pts: vec![[0.0, 0.02], [0.5, 0.0], [1.0, 0.01]],
        bottom_pts: vec![[0.0, 0.98], [0.5, 1.0], [1.0, 0.99]],
        depth_perception: 2.5,
    };
    let clean_overrides = GuiCleanFileOverrides {
        page_overrides: BTreeMap::from([(
            1,
            GuiCleanPageOverride {
                dewarp_mesh: Some(manual.clone()),
                ..Default::default()
            },
        )]),
        ..Default::default()
    };
    let manual_estimate = estimate_dewarp_mesh_impl(
        path.clone(),
        1,
        options.clone(),
        None,
        Some(clean_overrides.clone()),
    )
    .unwrap();
    let manual_mesh = manual_estimate.mesh.expect("manual mesh");
    assert!((manual_mesh.depth_perception - 2.5).abs() < 1e-12);

    // After preview applies the dewarp and differs from the plain cleaned preview.
    let mut core = options.to_core(BTreeMap::new()).unwrap();
    let plain = pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 320.0).unwrap();
    clean_overrides.apply_to(&mut core.clean).unwrap();
    let dearped =
        pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 320.0).unwrap();
    assert!(dearped.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert_ne!(plain.png_bytes, dearped.png_bytes);

    // Out-of-range output pages surface as GUI Japanese errors.
    let err = estimate_dewarp_mesh_impl(path, 99, options, None, None).unwrap_err();
    assert!(!err.contains("--"), "no CLI terms in GUI errors: {err}");
}

#[test]
fn speculative_schedule_runs_locally_and_reuses_cache_for_preview() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spec.pdf");
    write_inspect_parity_pdf(&input, false);
    let manager = SpeculativeManager::new();
    let path_str = input.to_string_lossy().to_string();
    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            whiten: true,
            clean_dpi: 72.0,
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };
    let status = schedule_speculative_impl(
        &manager,
        path_str.clone(),
        options.clone(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert!(status == "started" || status == "ready", "status={status}");

    let mut ready = false;
    for _ in 0..400 {
        let st = speculative_status_impl(
            &manager,
            path_str.clone(),
            options.clone(),
            None,
            None,
            None,
        )
        .unwrap();
        if st == "ready" {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(ready, "speculative job must become ready");

    // Cache hit returns ready immediately on re-schedule.
    let again = schedule_speculative_impl(
        &manager,
        path_str.clone(),
        options.clone(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(again, "ready");

    // Cleaned preview path uses the cached speculative result.
    let (core_opts, _) = build_speculative_inputs(options.clone(), None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let preview = manager
        .render_cached_preview(&key, 1, 400.0)
        .expect("cached preview available")
        .expect("png rendered");
    assert!(preview.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    let zero = manager
        .render_cached_preview(&key, 0, 400.0)
        .expect("zero page returns error result");
    assert!(matches!(
        zero,
        Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));

    // Queue deletion / window close releases cached entries.
    manager.cancel_and_remove_file(&input);
    let st = speculative_status_impl(&manager, path_str, options, None, None, None).unwrap();
    assert_eq!(st, "missing");
}

#[test]
fn render_cleaned_pages_preview_impl_batches_misses_and_preserves_order() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("spread.pdf");
    write_inspect_parity_pdf(&input, false);
    let manager = SpeculativeManager::new();
    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            whiten: true,
            clean_dpi: 72.0,
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };

    assert!(
        preview::render_cleaned_pages_preview_impl(
            &manager,
            &input,
            &[],
            options.clone(),
            None,
            None,
            320.0
        )
        .unwrap()
        .is_empty()
    );

    let forward = preview::render_cleaned_pages_preview_impl(
        &manager,
        &input,
        &[1, 2],
        options.clone(),
        None,
        None,
        320.0,
    )
    .unwrap();
    assert_eq!(forward.len(), 2);
    assert_eq!(forward[0].page_number, 1);
    assert_eq!(forward[1].page_number, 2);
    assert!(forward[0].data_url.starts_with("data:image/png;base64,"));
    assert!(forward[1].data_url.starts_with("data:image/png;base64,"));

    let reverse = preview::render_cleaned_pages_preview_impl(
        &manager,
        &input,
        &[2, 1],
        options.clone(),
        None,
        None,
        320.0,
    )
    .unwrap();
    assert_eq!(reverse[0].page_number, 2);
    assert_eq!(reverse[1].page_number, 1);
    assert_eq!(reverse[0].data_url, forward[1].data_url);
    assert_eq!(reverse[1].data_url, forward[0].data_url);

    // Populate speculative cache and confirm batch path returns cached entries identically.
    let path_str = input.to_string_lossy().to_string();
    schedule_speculative_impl(&manager, path_str, options.clone(), None, None, None, None).unwrap();
    let (core_opts, _) = build_speculative_inputs(options.clone(), None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let mut ready = false;
    for _ in 0..400 {
        if manager.status(&key) == pdfukei::speculative::SpeculativeStatus::Ready {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(ready, "speculative cache must become ready");
    let cached_rev = preview::render_cleaned_pages_preview_impl(
        &manager,
        &input,
        &[2, 1],
        options,
        None,
        None,
        320.0,
    )
    .unwrap();
    assert_eq!(cached_rev[0].page_number, 2);
    assert_eq!(cached_rev[1].page_number, 1);
    assert!(cached_rev[0].data_url.starts_with("data:image/png;base64,"));
    assert!(cached_rev[1].data_url.starts_with("data:image/png;base64,"));
}

#[test]
fn preview_services_validate_pages_and_propagate_errors_without_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("synthetic.pdf");
    write_inspect_parity_pdf(&input, false);
    let before = preview::render_page_preview_impl(&input, 1, 480.0).unwrap();
    assert!(before.data_url.starts_with("data:image/png;base64,"));
    assert!(before.page_width_pt > 0.0 && before.page_height_pt > 0.0);
    let expected_zero = pdfukei::preview::render_page_preview_png(&input, 0, 480.0)
        .map_err(|e| format!("{:#}", format_gui_error(e)))
        .unwrap_err();
    let actual_zero = preview::render_page_preview_impl(&input, 0, 480.0).unwrap_err();
    assert_eq!(actual_zero, expected_zero);
    assert!(
        actual_zero.contains("ページ番号は 1 以上で指定してください"),
        "preview must surface the shared Japanese error: {actual_zero}"
    );

    let manager = SpeculativeManager::new();
    let options = default_gui_options();
    assert!(
        preview::render_cleaned_pages_preview_impl(
            &manager,
            &input,
            &[],
            options.clone(),
            None,
            None,
            320.0
        )
        .unwrap()
        .is_empty()
    );
    let core_opts = options.to_core(BTreeMap::new()).unwrap();
    let expected_single_zero = format!(
        "{:#}",
        format_gui_error(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    );
    assert_eq!(
        preview::render_cleaned_page_preview_impl(
            &manager,
            &input,
            0,
            options.clone(),
            None,
            None,
            320.0
        )
        .unwrap_err(),
        expected_single_zero
    );
    let expected_clean_99 =
        pdfukei::preview::render_cleaned_pages_preview_png(&input, &[99], &core_opts, 320.0)
            .map_err(|e| format!("{:#}", format_gui_error(e)))
            .unwrap_err();
    assert_eq!(
        preview::render_cleaned_page_preview_impl(&manager, &input, 99, options, None, None, 320.0)
            .unwrap_err(),
        expected_clean_99
    );
}

#[test]
fn comparison_preview_service_serializes_camel_case_and_validates_pages() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("comparison.pdf");
    write_inspect_parity_pdf(&input, false);
    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            whiten: true,
            clean_dpi: 72.0,
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };
    let page_overrides = Some(BTreeMap::from([(1usize, "split".to_string())]));
    let res = preview::render_cleaned_comparison_preview_impl(
        &input,
        1,
        options.clone(),
        page_overrides.clone(),
        None,
        320.0,
    )
    .unwrap();
    let json = serde_json::to_value(&res).unwrap();
    assert_eq!(json["pageNumber"], 1);
    assert_eq!(json["before"]["pageNumber"], 1);
    assert_eq!(json["after"]["pageNumber"], 1);
    assert!(
        json["before"]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert!(
        json["after"]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(json["before"]["width"], json["after"]["width"]);
    assert_eq!(json["before"]["height"], json["after"]["height"]);
    assert_eq!(json["before"]["pageWidthPt"], json["after"]["pageWidthPt"]);
    assert_eq!(
        json["before"]["pageHeightPt"],
        json["after"]["pageHeightPt"]
    );
    assert_ne!(json["before"]["dataUrl"], json["after"]["dataUrl"]);

    let core_opts =
        resolve_gui_split_options(&options, page_overrides.clone(), None, None).unwrap();
    let expected_zero =
        pdfukei::preview::render_cleaned_comparison_page_preview_png(&input, 0, &core_opts, 320.0)
            .map_err(|e| format!("{:#}", format_gui_error(e)))
            .unwrap_err();
    assert_eq!(
        preview::render_cleaned_comparison_preview_impl(
            &input,
            0,
            options.clone(),
            page_overrides.clone(),
            None,
            320.0
        )
        .unwrap_err(),
        expected_zero
    );
    let expected_out =
        pdfukei::preview::render_cleaned_comparison_page_preview_png(&input, 99, &core_opts, 320.0)
            .map_err(|e| format!("{:#}", format_gui_error(e)))
            .unwrap_err();
    assert_eq!(
        preview::render_cleaned_comparison_preview_impl(
            &input,
            99,
            options.clone(),
            page_overrides,
            None,
            320.0
        )
        .unwrap_err(),
        expected_out
    );
    let mut bad = options;
    bad.clean.whiten_strength = 2.0;
    let err = preview::render_cleaned_comparison_preview_impl(&input, 1, bad, None, None, 320.0)
        .unwrap_err();
    assert!(err.contains("0.0〜1.0"), "{err}");
}

#[test]
fn speculative_schedule_never_connects_with_openai_compat_or_missing_ocr_model() {
    use std::io::ErrorKind;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("local.pdf");
    write_inspect_parity_pdf(&input, false);
    let manager = SpeculativeManager::new();
    let options = default_gui_options();
    let ocr = GuiOcrOptions {
        engine: "orono-tiny".to_string(),
        model: None,
        min_score: 0.5,
        no_split: false,
        force_ocr: false,
        sidecar: false,
    };
    // Point the model directory at a missing path so a download attempt
    // would be required if the speculative job tried to fetch models.
    let missing_dir = dir.path().join("missing-ocr-models");
    let mut ocr_with_missing = ocr;
    // `GuiOcrOptions` intentionally has no model_dir field (CLI-only), so
    // verify the local readiness helper also returns false for an absent dir.
    assert!(!pdfukei::speculative::ocr_model_ready_locally(
        &OcrOptions {
            engine: "orono-tiny".to_string(),
            model_dir: Some(missing_dir),
            ..Default::default()
        }
    ));

    let ai = GuiAiOptions {
        ai: GuiAiRequestOptions {
            provider: "openai-compat".to_string(),
            heuristic_refine: true,
            ai_base_url: Some(format!("http://{addr}/v1/")),
            ai_model: Some("mock".to_string()),
            ai_api_key_env: None,
            ai_key_session: Some("dummy".to_string()),
            ai_timeout_secs: Some(2),
            ai_comm_log: None,
        },
        apply_rename: false,
        rename_overrides: None,
    };
    ocr_with_missing.no_split = false;
    let path_str = input.to_string_lossy().to_string();
    let status = schedule_speculative_impl(
        &manager,
        path_str.clone(),
        options.clone(),
        None,
        None,
        Some(ocr_with_missing),
        Some(ai),
    )
    .unwrap();
    assert!(status == "started" || status == "ready", "status={status}");
    for _ in 0..400 {
        if speculative_status_impl(
            &manager,
            path_str.clone(),
            options.clone(),
            None,
            None,
            None,
        )
        .unwrap()
            == "ready"
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    match listener.accept() {
        Err(err) if err.kind() == ErrorKind::WouldBlock => {}
        Ok((_stream, peer)) => panic!("unexpected connection from speculative job: {peer}"),
        Err(other) => panic!("unexpected listener error: {other}"),
    }
}

#[test]
fn gui_clean_options_super_res_deserializes_defaults_and_overrides() {
    let legacy: GuiCleanOptions = serde_json::from_str("{}").expect("legacy JSON");
    assert!(!legacy.super_res);
    assert!(!legacy.to_core().unwrap().super_res);

    let enabled: GuiCleanOptions =
        serde_json::from_str(r#"{"superRes": true}"#).expect("superRes JSON");
    assert!(enabled.super_res);
    assert!(enabled.to_core().unwrap().super_res);
}

#[test]
fn schedule_speculative_skips_when_super_res_model_is_not_local() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sr.pdf");
    write_inspect_parity_pdf(&input, false);
    let manager = SpeculativeManager::new();
    let path_str = input.to_string_lossy().to_string();
    let options = GuiSplitOptions {
        clean: GuiCleanOptions {
            super_res: true,
            super_res_model_dir: Some(dir.path().join("missing-super-res-model")),
            ..GuiCleanOptions::default()
        },
        ..default_gui_options()
    };
    let status = schedule_speculative_impl(
        &manager,
        path_str.clone(),
        options.clone(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(status, "skipped");
    assert_eq!(
        speculative_status_impl(&manager, path_str, options, None, None, None).unwrap(),
        "missing"
    );
}

#[test]
fn batch_progress_and_super_res_download_message() {
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Processing, None, None),
        0
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Processing, Some(1), Some(2)),
        50
    );
    assert_eq!(
        batch::compute_progress_percent(0, 1, batch::BatchStage::Processing, Some(2), Some(2)),
        99
    );
    let msg = ocr::format_download_message(
        ocr::SUPER_RES_MODEL_DOWNLOAD_LABEL,
        0,
        1,
        &pdfukei::ocr::ModelDownloadProgress {
            file_name: "doc-restoration-2x-textfirst-t128-v0.1.0.onnx".to_string(),
            file_index: 0,
            file_count: 1,
            bytes_done: 567_351,
            bytes_total: Some(567_351),
        },
    );
    assert!(msg.starts_with("超解像モデルを取得中"), "{msg}");
    assert!(
        msg.contains("doc-restoration-2x-textfirst-t128-v0.1.0.onnx"),
        "{msg}"
    );
}

#[test]
fn batch_super_res_missing_model_returns_japanese_error_and_leaves_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sr.pdf");
    let out_dir = dir.path().join("out");
    let missing_model = dir.path().join("missing-sr-model");
    std::fs::create_dir_all(&out_dir).unwrap();
    write_inspect_parity_pdf(&input, false);
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let emitter = batch::ProgressEmitter::new(&emit);
    let mut core_opts = default_gui_options().to_core(BTreeMap::new()).unwrap();
    core_opts.clean.super_res = true;
    core_opts.clean.super_res_model_dir = Some(missing_model);
    let mut used_names = std::collections::HashSet::new();
    let mut measurement = None;
    let mut ocr_session = ocr::GuiBatchOcrSession::new();
    let input_str = input.to_string_lossy().to_string();
    let err = batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input,
        file_str: &input_str,
        file_name: "sr.pdf",
        core_opts,
        out_dir: Some(&out_dir),
        idx: 0,
        total_files: 1,
        ocr: None,
        ai: None,
        force: false,
        force_ocr_overrides: None,
        used_names: &mut used_names,
        ocr_measurement: &mut measurement,
        ocr_session: &mut ocr_session,
    })
    .err()
    .expect("missing model dir must fail");
    assert!(err.contains("超解像モデル"), "{err}");
    assert!(std::fs::read_dir(&out_dir).unwrap().next().is_none());
}

#[test]
fn super_res_model_progress_event_formats_message_and_percent() {
    let p = ModelDownloadProgress {
        file_name: "doc-restoration-2x-textfirst-t128-v0.1.0.onnx".to_string(),
        file_index: 0,
        file_count: 1,
        bytes_done: 512 * 1024,
        bytes_total: Some(1024 * 1024),
    };
    let event = preview::super_res_model_progress_event(&p);
    assert_eq!(event.percent, 50);
    assert!(
        event.message.contains("超解像モデルを取得中"),
        "{}",
        event.message
    );
    assert!(event.message.contains("0.5/1.0 MB"), "{}", event.message);
    assert!(
        event.message.contains(p.file_name.as_str()),
        "{}",
        event.message
    );

    let no_total = ModelDownloadProgress {
        bytes_total: None,
        bytes_done: 0,
        ..p.clone()
    };
    let event = preview::super_res_model_progress_event(&no_total);
    assert_eq!(event.percent, 0);
    assert!(event.message.contains("超解像モデルを取得中"));
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["percent"], 0);
    assert!(json["message"].as_str().unwrap().contains("超解像モデル"));
}

#[test]
fn preview_width_default_and_super_res_progress_handler_are_single_sourced() {
    assert_eq!(preview_target_width(None), 960.0);
    assert_eq!(preview_target_width(Some(480.0)), 480.0);
    assert_eq!(
        SUPER_RES_MODEL_PROGRESS_EVENT,
        "pdfukei://super-res-model-progress"
    );

    let source = production_source();
    assert_eq!(
        source
            .matches("let on_model = super_res_progress_handler(&app);")
            .count(),
        4,
        "preview/provision commands must share super_res_progress_handler"
    );
    assert!(
        source.contains("fn run_preview_blocking"),
        "shared preview blocking scaffold must exist"
    );
    assert_eq!(
        source.matches("run_speculative_preview_blocking(").count(),
        2,
        "both speculative preview commands must share the scaffold"
    );
    assert_eq!(
        source
            .matches("tauri::async_runtime::spawn_blocking")
            .count(),
        1,
        "blocking spawn must stay centralized in run_blocking"
    );
    assert_eq!(
        source.matches("Task join error").count(),
        1,
        "join-error formatting must stay centralized in run_blocking"
    );
    assert!(
        !source.contains("let on_model = |p: &pdfukei::ocr::ModelDownloadProgress|"),
        "inline super-res progress closures must stay deduplicated"
    );
    assert!(
        !source.contains("max_width.unwrap_or(960.0)"),
        "preview width defaults must use preview_target_width"
    );
}

#[test]
fn provision_super_res_model_reports_japanese_error_for_missing_explicit_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing-super-res");
    let err = preview::provision_super_res_model_impl(Some(&missing), None).unwrap_err();
    assert!(err.contains("超解像モデルの準備に失敗しました"), "{err}");
    assert!(err.contains("モデルフォルダーの指定"), "{err}");
    assert!(err.contains("does not exist"), "{err}");
}

#[test]
fn gui_clean_dtos_reject_unknown_and_gui_only_fields() {
    let err = serde_json::from_value::<GuiCleanOptions>(serde_json::json!({
        "whiten": true,
        "speculativeBackground": false
    }))
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("unknown field") && err.contains("speculativeBackground"),
        "{err}"
    );
    let err = serde_json::from_value::<GuiCleanPageOverride>(serde_json::json!({
        "noClean": true,
        "speculativeBackground": true
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("unknown field"), "{err}");
    let err = serde_json::from_value::<GuiCleanFileOverrides>(serde_json::json!({
        "rotatePages": {},
        "pageOverrides": {},
        "guiPreferences": {}
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("unknown field"), "{err}");
    let err = serde_json::from_value::<GuiSplitOptions>(serde_json::json!({
        "ratio": 1.2,
        "overlap": 0.0,
        "noVisual": false,
        "gutterThreshold": 18.0,
        "clean": { "whiten": true, "speculativeBackground": false }
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("unknown field"), "{err}");

    // Exact frontend clean payload still deserializes after removing GUI-only keys.
    let opts: GuiSplitOptions = serde_json::from_value(serde_json::json!({
        "directionMode": "auto",
        "ratio": 1.2,
        "overlap": 0.0,
        "noVisual": false,
        "gutterThreshold": 18.0,
        "dropBlankPages": true,
        "pruneDroppedPages": false,
        "redactHidden": false,
        "splitAxis": "auto",
        "verticalOrder": "ttb",
        "clean": {
            "enabled": false,
            "autoRotate": false,
            "adaptiveGutter": false,
            "marginMode": "keep-size",
            "whiten": true,
            "whitenStrength": 0.5,
            "darkenInk": false,
            "inkStrength": 0.5,
            "enhanceText": false,
            "enhanceStrength": 0.5,
            "superRes": true,
            "protectFigures": true,
            "despeckle": false,
            "cleanMode": "auto",
            "cleanDpi": 300.0,
            "dewarp": false,
            "dewarpDepth": 2.0,
            "rotatePages": {},
            "pageOverrides": {}
        }
    }))
    .unwrap();
    assert!(opts.clean.whiten);
    assert!(opts.clean.super_res);
}

#[test]
fn record_failure_matches_batch_validation_and_processing_failures() {
    let _slot_guard = MEASUREMENT_SLOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let progress = batch::ProgressEmitter::new(&emit);
    let mut results = Vec::new();
    let mut failed = 0usize;
    batch::record_failure(
        &progress,
        &mut results,
        &mut failed,
        0,
        2,
        "a.pdf".to_string(),
        "boom".to_string(),
    );
    assert_eq!(failed, 1);
    assert_eq!(results.len(), 1);
    assert!(!results[0].ok);
    assert_eq!(results[0].input_path, "a.pdf");
    assert_eq!(results[0].error.as_deref(), Some("boom"));
    assert!(
        results[0].page_actions.is_empty(),
        "failed results carry no page actions, like logs"
    );
    let events = events.into_inner();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].stage, "error");
    assert_eq!(events[0].message, "失敗: a.pdf: boom");
    assert_eq!(events[0].file_index, 1);
    assert_eq!(events[0].total_files, 2);
    assert_eq!(events[0].percent, 50);

    // End-to-end: validation-stage and processing-stage failures go through
    // the same record_failure helper with identical event/result ordering.
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.pdf");
    let missing = dir.path().join("missing.pdf");
    write_inspect_parity_pdf(&bad, false);
    let bad_str = bad.to_string_lossy().to_string();
    let missing_str = missing.to_string_lossy().to_string();
    let all_overrides = BTreeMap::from([(
        bad_str.clone(),
        BTreeMap::from([(1usize, "garbage".to_string())]),
    )]);
    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let progress = batch::ProgressEmitter::new(&emit);
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let response = batch::process_batch_impl(
        &progress,
        None,
        &manager,
        &cancel,
        vec![bad_str.clone(), missing_str.clone()],
        Some(dir.path().join("out").to_string_lossy().to_string()),
        default_gui_options(),
        Some(all_overrides),
        None,
        Some(false),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(response.total_files, 2);
    assert_eq!(response.succeeded, 0);
    assert_eq!(response.failed, 2);
    assert_eq!(response.results.len(), 2);
    assert_eq!(response.results[0].input_path, bad_str);
    assert_eq!(response.results[1].input_path, missing_str);
    assert!(
        response.results[0]
            .error
            .as_ref()
            .unwrap()
            .contains("不正なページ上書き指定")
    );
    assert!(
        response.results[1]
            .error
            .as_ref()
            .unwrap()
            .starts_with("入力ファイルを読み込めませんでした")
    );
    let events = events.into_inner();
    let error_events: Vec<_> = events.iter().filter(|e| e.stage == "error").collect();
    assert_eq!(error_events.len(), 2);
    assert_eq!(error_events[0].file_index, 1);
    assert!(error_events[0].message.starts_with("失敗: bad.pdf: "));
    assert_eq!(error_events[0].percent, 50);
    assert_eq!(error_events[1].file_index, 2);
    assert!(error_events[1].message.starts_with("失敗: missing.pdf: "));
    assert_eq!(error_events[1].percent, 100);
}

#[test]
fn process_single_file_panic_is_recorded_as_japanese_per_file_failure() {
    // Limitation: this test does not drive process_batch_impl with a panicking
    // input. process_batch_impl is callable without an AppHandle and its real
    // route is exercised with ordinary per-file failures (see the end-to-end
    // section of process_batch_impl_emits_progress_and_commits_without_app_handle),
    // but no PDF fixture can panic deterministically inside process_single_file:
    // a panic needs third-party internals (hayro/lopdf), and malformed bytes
    // reach them only as ordinary errors. So this test pins the exact
    // composition of the call site (catch_panic -> format_gui_error) plus
    // record_failure instead.
    //
    // The exact composition used at the process_single_file call site: a panic
    // from third-party crates is converted by panic_guard, formatted for the
    // GUI, and recorded per-file without aborting the batch.
    let outcome: Result<batch::FileSuccess, String> =
        match pdfukei::panic_guard::catch_panic(|| -> Result<batch::FileSuccess, String> {
            panic!("simulated third-party panic: bad pdf");
        }) {
            Ok(inner) => inner,
            Err(err) => Err(format_gui_error(err)),
        };
    let err_msg = match outcome {
        Ok(_) => panic!("panic must convert to a per-file error"),
        Err(msg) => msg,
    };
    assert!(
        err_msg.contains("予期しない問題") && err_msg.contains("simulated third-party panic"),
        "panic message must be Japanese and carry the payload: {err_msg}"
    );

    // record_failure then keeps prior successes and appends the failed file.
    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let progress = batch::ProgressEmitter::new(&emit);
    let mut results = vec![batch::FileProcessResult {
        input_path: "good.pdf".to_string(),
        output_path: Some("out/good.pdf".to_string()),
        file_name: "good.pdf".to_string(),
        ok: true,
        error: None,
        input_pages: 2,
        output_pages: 2,
        split_count: 0,
        effective_rtl: false,
        direction_reason: "horizontal text".to_string(),
        logs: Vec::new(),
        page_actions: Vec::new(),
        metadata: None,
    }];
    let mut failed = 0usize;
    batch::record_failure(
        &progress,
        &mut results,
        &mut failed,
        1,
        2,
        "bad.pdf".to_string(),
        err_msg,
    );
    assert_eq!(failed, 1);
    assert_eq!(results.len(), 2);
    assert!(results[0].ok, "prior success must be retained");
    assert!(!results[1].ok);
    assert!(
        results[1]
            .error
            .as_deref()
            .unwrap()
            .contains("予期しない問題")
    );
    let events = events.into_inner();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].stage, "error");
}

fn sample_ocr_document(tag: &str) -> pdfukei::ocr::OcrDocumentResult {
    pdfukei::ocr::OcrDocumentResult {
        engine: "orono-tiny".to_string(),
        model: tag.to_string(),
        model_source: pdfukei::ocr::OcrModelSource::Bundled,
        min_score: 0.5,
        total_lines: 0,
        pages: Vec::new(),
    }
}

#[test]
fn restore_consumed_cache_preserves_doc_report_ocr_and_approx_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("cache.pdf");
    write_inspect_parity_pdf(&input, false);
    let (core_opts, _) = build_speculative_inputs(default_gui_options(), None, None, None).unwrap();
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let raw = std::fs::read(&input).unwrap();
    let approx_bytes = 12_345usize;
    let manager = SpeculativeManager::new();

    struct RestoreCase {
        name: &'static str,
        ocr_result: Option<pdfukei::ocr::OcrDocumentResult>,
        precomputed_ocr: Option<pdfukei::ocr::OcrDocumentResult>,
        expected_model: Option<&'static str>,
    }
    let cases = vec![
        RestoreCase {
            name: "ocr-failure",
            ocr_result: None,
            precomputed_ocr: None,
            expected_model: None,
        },
        RestoreCase {
            name: "ai-failure",
            ocr_result: Some(sample_ocr_document("preferred")),
            precomputed_ocr: None,
            expected_model: Some("preferred"),
        },
        RestoreCase {
            name: "save-guard",
            ocr_result: None,
            precomputed_ocr: Some(sample_ocr_document("fallback")),
            expected_model: Some("fallback"),
        },
    ];

    for case in cases {
        let (mut doc, report) =
            pdfukei::splitter::split_pdf_bytes(raw.clone(), &core_opts).unwrap();
        let mut expected_bytes = Vec::new();
        doc.save_to(&mut expected_bytes).unwrap();
        let expected_pages = report.output_pages;
        let expected_reason = report.direction_reason.clone();

        let mut consumed = Some((key.clone(), approx_bytes));
        let mut ocr_result = case.ocr_result;
        let mut precomputed_ocr = case.precomputed_ocr;
        batch::restore_consumed_cache(
            &manager,
            &mut consumed,
            doc,
            report,
            &mut ocr_result,
            &mut precomputed_ocr,
        );
        let name = case.name;
        assert!(consumed.is_none(), "{name}");
        assert_eq!(manager.status(&key), SpeculativeStatus::Ready, "{name}");

        let mut restored = manager.take_or_join(&key).unwrap().unwrap();
        assert_eq!(restored.approx_bytes, approx_bytes, "{name}");
        assert_eq!(restored.report.output_pages, expected_pages, "{name}");
        assert_eq!(restored.report.direction_reason, expected_reason, "{name}");
        assert_eq!(
            restored.ocr.as_ref().map(|o| o.model.as_str()),
            case.expected_model,
            "{name}"
        );
        let mut restored_bytes = Vec::new();
        restored.document.save_to(&mut restored_bytes).unwrap();
        assert_eq!(restored_bytes, expected_bytes, "{name}");
    }
}

#[test]
fn single_file_failure_paths_restore_speculative_cache() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let (core_opts, _) = build_speculative_inputs(default_gui_options(), None, None, None).unwrap();
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = AtomicBool::new(false);

    // AI stage failure (missing network sink) restores the consumed cache.
    let input = dir.path().join("ai-fail.pdf");
    write_inspect_parity_pdf(&input, false);
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let raw = std::fs::read(&input).unwrap();
    let original =
        run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let expected_approx = original.approx_bytes;
    let expected_pages = original.report.output_pages;
    manager.insert_cached(key.clone(), original);

    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let emitter = batch::ProgressEmitter::new(&emit);
    let input_str = input.to_string_lossy().to_string();
    let ai_network = GuiAiOptions {
        ai: GuiAiRequestOptions {
            provider: "openai-compat".to_string(),
            heuristic_refine: true,
            ai_base_url: Some("https://example.test/v1".to_string()),
            ai_model: Some("m".to_string()),
            ai_api_key_env: None,
            ai_key_session: Some("dummy".to_string()),
            ai_timeout_secs: Some(2),
            ai_comm_log: None,
        },
        apply_rename: false,
        rename_overrides: None,
    };
    let mut used_names = std::collections::HashSet::new();
    let mut measurement = None;
    let mut ocr_session = ocr::GuiBatchOcrSession::new();
    let err = batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input,
        file_str: &input_str,
        file_name: "ai-fail.pdf",
        core_opts: core_opts.clone(),
        out_dir: None,
        idx: 0,
        total_files: 1,
        ocr: None,
        ai: Some(&ai_network),
        force: false,
        force_ocr_overrides: None,
        used_names: &mut used_names,
        ocr_measurement: &mut measurement,
        ocr_session: &mut ocr_session,
    })
    .err()
    .expect("AI request without app network sink must fail");
    assert!(err.contains("アプリ本体が必要"), "{err}");
    assert_eq!(manager.status(&key), SpeculativeStatus::Ready);
    let restored = manager.take_or_join(&key).unwrap().unwrap();
    assert_eq!(restored.approx_bytes, expected_approx);
    assert_eq!(restored.report.output_pages, expected_pages);

    // Final overwrite guard failure restores the consumed cache.
    let input2 = dir.path().join("overwrite.pdf");
    write_inspect_parity_pdf(&input2, false);
    let key2 = SpeculativeKey::new(&input2, &core_opts, None).unwrap();
    let raw2 = std::fs::read(&input2).unwrap();
    let original2 =
        run_local_speculative_stage(raw2, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let expected_approx2 = original2.approx_bytes;
    manager.insert_cached(key2.clone(), original2);
    let default_output = resolve_batch_output_path(&input2, None);
    std::fs::write(&default_output, b"existing").unwrap();
    let ai_local = GuiAiOptions {
        ai: GuiAiRequestOptions {
            provider: "heuristic".to_string(),
            heuristic_refine: true,
            ai_base_url: None,
            ai_model: None,
            ai_api_key_env: None,
            ai_key_session: None,
            ai_timeout_secs: None,
            ai_comm_log: None,
        },
        apply_rename: false,
        rename_overrides: None,
    };
    let input2_str = input2.to_string_lossy().to_string();
    let mut used_names2 = std::collections::HashSet::new();
    let mut measurement2 = None;
    let mut ocr_session2 = ocr::GuiBatchOcrSession::new();
    let err2 = batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input2,
        file_str: &input2_str,
        file_name: "overwrite.pdf",
        core_opts: core_opts.clone(),
        out_dir: None,
        idx: 0,
        total_files: 1,
        ocr: None,
        ai: Some(&ai_local),
        force: false,
        force_ocr_overrides: None,
        used_names: &mut used_names2,
        ocr_measurement: &mut measurement2,
        ocr_session: &mut ocr_session2,
    })
    .err()
    .expect("existing output without force must fail after AI stage");
    assert!(!err2.contains("--force"), "{err2}");
    assert_eq!(manager.status(&key2), SpeculativeStatus::Ready);
    let restored2 = manager.take_or_join(&key2).unwrap().unwrap();
    assert_eq!(restored2.approx_bytes, expected_approx2);
}

#[test]
fn single_file_commit_failure_restores_speculative_cache() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let (core_opts, _) = build_speculative_inputs(default_gui_options(), None, None, None).unwrap();
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = AtomicBool::new(false);

    let input = dir.path().join("commit-fail.pdf");
    write_inspect_parity_pdf(&input, false);
    let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
    let raw = std::fs::read(&input).unwrap();
    let original =
        run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
    let expected_approx = original.approx_bytes;
    let expected_pages = original.report.output_pages;
    manager.insert_cached(key.clone(), original);

    // Inject the failure at the commit stage itself, past every earlier
    // guard: with `force` a directory at the default output path passes both
    // overwrite checks, and the atomic save inside ctx.commit is what fails
    // (the final rename cannot land on a directory).
    let default_output = resolve_batch_output_path(&input, Some(&out_dir));
    std::fs::create_dir(&default_output).unwrap();

    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let emitter = batch::ProgressEmitter::new(&emit);
    let mut used_names = std::collections::HashSet::new();
    let mut measurement = None;
    let mut ocr_session = ocr::GuiBatchOcrSession::new();
    let input_str = input.to_string_lossy().to_string();
    let err = batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input,
        file_str: &input_str,
        file_name: "commit-fail.pdf",
        core_opts,
        out_dir: Some(&out_dir),
        idx: 0,
        total_files: 1,
        ocr: None,
        ai: None,
        force: true,
        force_ocr_overrides: None,
        used_names: &mut used_names,
        ocr_measurement: &mut measurement,
        ocr_session: &mut ocr_session,
    })
    .err()
    .expect("commit onto a directory must fail at the save stage");
    assert!(err.contains("保存できませんでした"), "{err}");
    // The consumed speculative result is restored for a retry, same as the
    // OCR / AI / overwrite-guard failure paths.
    assert_eq!(manager.status(&key), SpeculativeStatus::Ready);
    let restored = manager.take_or_join(&key).unwrap().unwrap();
    assert_eq!(restored.approx_bytes, expected_approx);
    assert_eq!(restored.report.output_pages, expected_pages);
}

#[test]
fn single_file_commit_failure_releases_renamed_reservation_for_later_files() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let (core_opts, _) = build_speculative_inputs(default_gui_options(), None, None, None).unwrap();
    let manager = Arc::new(SpeculativeManager::new());
    let cancel = AtomicBool::new(false);

    // Three files steered to the same rename target via per-file overrides
    // (heuristic provider needs no network). `rename_overrides` is keyed by
    // the file path string, as the frontend sends it. `used_names` is shared
    // across the three calls exactly as process_batch_impl shares it.
    let input1 = dir.path().join("one.pdf");
    let input2 = dir.path().join("two.pdf");
    let input3 = dir.path().join("three.pdf");
    write_inspect_parity_pdf(&input1, false);
    write_inspect_parity_pdf(&input2, false);
    write_inspect_parity_pdf(&input3, false);
    for input in [&input1, &input2] {
        let key = SpeculativeKey::new(input, &core_opts, None).unwrap();
        let raw = std::fs::read(input).unwrap();
        let original =
            run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
        manager.insert_cached(key, original);
    }
    let mut overrides = BTreeMap::new();
    for path_str in [
        input1.to_string_lossy(),
        input2.to_string_lossy(),
        input3.to_string_lossy(),
    ] {
        overrides.insert(path_str.to_string(), "同名資料".to_string());
    }
    let ai = GuiAiOptions {
        ai: GuiAiRequestOptions {
            provider: "heuristic".to_string(),
            heuristic_refine: true,
            ai_base_url: None,
            ai_model: None,
            ai_api_key_env: None,
            ai_key_session: None,
            ai_timeout_secs: None,
            ai_comm_log: None,
        },
        apply_rename: false,
        rename_overrides: Some(overrides),
    };

    // Inject file one's failure at the commit stage: the shared rename target
    // is a directory, which passes the forced overwrite guards and fails the
    // atomic save inside ctx.commit.
    let shared = out_dir.join("同名資料.pdf");
    std::fs::create_dir(&shared).unwrap();

    let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
    let emit = |ev| events.borrow_mut().push(ev);
    let emitter = batch::ProgressEmitter::new(&emit);
    let mut measurement = None;
    let mut used_names = std::collections::HashSet::new();
    let mut ocr_session = ocr::GuiBatchOcrSession::new();
    {
        let input1_str = input1.to_string_lossy().to_string();
        let err = batch::process_single_file(batch::SingleFileContext {
            progress: &emitter,
            network_sink: None,
            speculative: &manager,
            cancel: &cancel,
            input_path: &input1,
            file_str: &input1_str,
            file_name: "one.pdf",
            core_opts: core_opts.clone(),
            out_dir: Some(&out_dir),
            idx: 0,
            total_files: 3,
            ocr: None,
            ai: Some(&ai),
            force: true,
            force_ocr_overrides: None,
            used_names: &mut used_names,
            ocr_measurement: &mut measurement,
            ocr_session: &mut ocr_session,
        })
        .err()
        .expect("file one must fail at the save stage");
        assert!(err.contains("保存できませんでした"), "{err}");
    }
    // The failed file's rename reservation is released on drop and the
    // consumed speculative result is restored.
    assert!(
        !used_names.contains("同名資料.pdf"),
        "the failed rename reservation must be released"
    );
    let key1 = SpeculativeKey::new(&input1, &core_opts, None).unwrap();
    assert_eq!(manager.status(&key1), SpeculativeStatus::Ready);

    // Unblock the target so file two can save under the freed name.
    std::fs::remove_dir(&shared).unwrap();

    let input2_str = input2.to_string_lossy().to_string();
    batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input2,
        file_str: &input2_str,
        file_name: "two.pdf",
        core_opts: core_opts.clone(),
        out_dir: Some(&out_dir),
        idx: 1,
        total_files: 3,
        ocr: None,
        ai: Some(&ai),
        force: true,
        force_ocr_overrides: None,
        used_names: &mut used_names,
        ocr_measurement: &mut measurement,
        ocr_session: &mut ocr_session,
    })
    .expect("file two must save under the freed name");
    assert!(
        shared.is_file(),
        "file two must save under the plain suggestion, not a ghost _2"
    );
    assert!(
        !out_dir.join("同名資料_2.pdf").exists(),
        "no needless _2 suffix may appear after a failed commit"
    );

    // Successful saves keep their reservation: the same suggestion for file
    // three still gets the `_2` collision suffix (unchanged normal path).
    let input3_str = input3.to_string_lossy().to_string();
    batch::process_single_file(batch::SingleFileContext {
        progress: &emitter,
        network_sink: None,
        speculative: &manager,
        cancel: &cancel,
        input_path: &input3,
        file_str: &input3_str,
        file_name: "three.pdf",
        core_opts,
        out_dir: Some(&out_dir),
        idx: 2,
        total_files: 3,
        ocr: None,
        ai: Some(&ai),
        force: true,
        force_ocr_overrides: None,
        used_names: &mut used_names,
        ocr_measurement: &mut measurement,
        ocr_session: &mut ocr_session,
    })
    .expect("file three must save with the _2 suffix");
    assert!(
        out_dir.join("同名資料_2.pdf").is_file(),
        "a committed reservation still forces the _2 suffix onto later files"
    );
    assert!(
        used_names.contains("同名資料.pdf") && used_names.contains("同名資料_2.pdf"),
        "successful commits keep their reservations: {used_names:?}"
    );
}

#[test]
fn run_blocking_returns_value_and_formats_join_errors() {
    let value = tauri::async_runtime::block_on(run_blocking(|| Ok::<usize, String>(7))).unwrap();
    assert_eq!(value, 7);

    let inner = tauri::async_runtime::block_on(run_blocking(|| Err::<(), _>("inner".to_string())));
    assert_eq!(inner, Err("inner".to_string()));

    // A task panic is absorbed by the scaffold instead of surfacing as the
    // raw join message; the wording and position contract is pinned in
    // run_blocking_panic_is_formatted_as_japanese_panic_error_with_position.
    let err =
        tauri::async_runtime::block_on(run_blocking(|| -> Result<(), String> { panic!("boom") }))
            .unwrap_err();
    assert!(err.contains("予期しない問題"), "{err}");
    assert!(!err.starts_with("Task join error: "), "{err}");
}

#[test]
fn run_blocking_panic_is_formatted_as_japanese_panic_error_with_position() {
    // Single-file IPC containment at the run_blocking level: every blocking
    // single-file command (inspect / page previews / cleaned previews /
    // dewarp estimate / metadata suggestion) funnels its untrusted-input
    // work through run_blocking, so unlike the batch per-file test above
    // this drives the real scaffold directly. An injected third-party panic
    // must come back as the existing Japanese PdfukeiError::Panic wording
    // with the recorded panic position, never as the raw join message.
    let err = tauri::async_runtime::block_on(run_blocking(|| -> Result<(), String> {
        panic!("simulated third-party panic: bad pdf");
    }))
    .unwrap_err();
    assert!(
        err.contains("予期しない問題") && err.contains("simulated third-party panic"),
        "panic must be formatted as the Japanese Panic variant: {err}"
    );
    assert!(
        !err.contains("Task join error"),
        "the raw join-error wording must not appear on the panic path: {err}"
    );
    assert!(
        err.contains("発生位置: ") && err.contains("tests.rs"),
        "the recorded panic position must reach the frontend message: {err}"
    );

    // Panic-free responses stay byte-identical: values pass through and an
    // ordinary Err keeps its own message untouched.
    let value = tauri::async_runtime::block_on(run_blocking(|| Ok::<usize, String>(42))).unwrap();
    assert_eq!(value, 42);
    let inner = tauri::async_runtime::block_on(run_blocking(|| Err::<(), _>("inner".to_string())));
    assert_eq!(inner, Err("inner".to_string()));
}

#[test]
fn download_message_formatter_is_shared_for_ocr_and_super_res_labels() {
    let mb = 1024 * 1024;
    let p = sample_download(1, 12 * mb + mb / 4, Some(22 * mb));
    let ocr_msg = ocr::format_download_message(ocr::OCR_MODEL_DOWNLOAD_LABEL, 1, 3, &p);
    let sr_msg = ocr::format_download_message(ocr::SUPER_RES_MODEL_DOWNLOAD_LABEL, 1, 3, &p);
    assert_eq!(
        ocr_msg,
        "OCRモデルを取得中 (2/3件・2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
    );
    assert_eq!(
        sr_msg,
        "超解像モデルを取得中 (2/3件・2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
    );
    let sr_single_0 = ocr::format_download_message(ocr::SUPER_RES_MODEL_DOWNLOAD_LABEL, 0, 0, &p);
    let sr_single_1 = ocr::format_download_message(ocr::SUPER_RES_MODEL_DOWNLOAD_LABEL, 0, 1, &p);
    assert_eq!(
        sr_single_0,
        "超解像モデルを取得中 (2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
    );
    assert_eq!(sr_single_0, sr_single_1);
    let event = preview::super_res_model_progress_event(&p);
    assert_eq!(event.message, sr_single_0);
    assert_eq!(ocr::format_model_download_message(1, 3, &p), ocr_msg);
}

fn build_single_page_ocr_doc() -> (
    lopdf::Document,
    Vec<pdfukei::splitter::OutputPageLayout>,
    OcrOptions,
) {
    use lopdf::dictionary;
    let mut doc = lopdf::Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(lopdf::Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![lopdf::Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let cat_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", cat_id);
    let layout = vec![pdfukei::splitter::OutputPageLayout {
        output_page_number: 1,
        source_input_page: 1,
        crop_box: pdfukei::geometry::PdfRect::new(0.0, 0.0, 200.0, 200.0),
        rotation: pdfukei::geometry::Rotation::Deg0,
    }];
    let opts = OcrOptions {
        dpi: 72.0,
        ..OcrOptions::default()
    };
    (doc, layout, opts)
}

struct SessionMockOcrBackend {
    label: &'static str,
    panic_on_recognize: bool,
}

impl pdfukei::ocr::OcrBackend for SessionMockOcrBackend {
    fn engine_id(&self) -> &str {
        "mock-session"
    }

    fn model_variant(&self) -> &str {
        "tiny"
    }

    fn recognize_image(
        &mut self,
        _image: &image::DynamicImage,
    ) -> pdfukei::Result<Vec<pdfukei::ocr::OcrRawLine>> {
        if self.panic_on_recognize {
            panic!("simulated OCR inference panic");
        }
        Ok(vec![pdfukei::ocr::OcrRawLine {
            text: self.label.to_string(),
            confidence: 0.95,
            quad: [[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
            polygon: vec![[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
        }])
    }
}

#[test]
fn gui_batch_ocr_session_reuses_backend_lazily_and_rebuilds_locally_after_panic() {
    use std::cell::Cell;
    use std::rc::Rc;

    // 1. Unused session (e.g. all speculative hits) performs zero backend builds.
    let unused = ocr::GuiBatchOcrSession::new();
    assert!(!unused.is_initialized());

    // 2. Three-file batch builds once, reuses across all three files, and accumulates metrics.
    let mut session = ocr::GuiBatchOcrSession::new();
    assert!(!session.is_initialized());
    let build_count = Rc::new(Cell::new(0usize));
    let rebuild_count = Rc::new(Cell::new(0usize));
    let mut measurement = None;
    for expected_label in ["file1", "file2", "file3"] {
        let (mut doc, layout, opts) = build_single_page_ocr_doc();
        let bc = Rc::clone(&build_count);
        let rc = Rc::clone(&rebuild_count);
        let res = session
            .extract_with_factories(
                &mut doc,
                &layout,
                &opts,
                &|_done, _total| {},
                &mut measurement,
                None,
                move || {
                    bc.set(bc.get() + 1);
                    Ok(Box::new(SessionMockOcrBackend {
                        label: expected_label,
                        panic_on_recognize: false,
                    }))
                },
                move || {
                    rc.set(rc.get() + 1);
                    Ok(Box::new(SessionMockOcrBackend {
                        label: "rebuilt",
                        panic_on_recognize: false,
                    }))
                },
            )
            .expect("reuse extraction should succeed");
        assert!(session.is_initialized());
        assert_eq!(res.pages[0].lines[0].text, "file1");
    }
    assert_eq!(build_count.get(), 1);
    assert_eq!(rebuild_count.get(), 0);
    assert!(measurement.is_some());

    // 3. File 1 succeeds, file 2 panics inside catch_panic containment,
    // and file 3 lazily rebuilds locally once (initial builder never re-called).
    let mut session2 = ocr::GuiBatchOcrSession::new();
    let b2 = Rc::new(Cell::new(0usize));
    let r2 = Rc::new(Cell::new(0usize));
    let panic_flag = Rc::new(Cell::new(false));
    let mut m2 = None;

    let (mut d1, l1, o1) = build_single_page_ocr_doc();
    let b_c = Rc::clone(&b2);
    let r_c = Rc::clone(&r2);
    let pf_init = Rc::clone(&panic_flag);
    struct FlaggableMockOcrBackend {
        label: &'static str,
        panic_flag: Rc<Cell<bool>>,
    }
    impl pdfukei::ocr::OcrBackend for FlaggableMockOcrBackend {
        fn engine_id(&self) -> &str {
            "mock-flaggable"
        }
        fn model_variant(&self) -> &str {
            "tiny"
        }
        fn recognize_image(
            &mut self,
            _image: &image::DynamicImage,
        ) -> pdfukei::Result<Vec<pdfukei::ocr::OcrRawLine>> {
            if self.panic_flag.get() {
                panic!("simulated file 2 inference panic");
            }
            Ok(vec![pdfukei::ocr::OcrRawLine {
                text: self.label.to_string(),
                confidence: 0.95,
                quad: [[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
                polygon: vec![[10.0, 20.0], [90.0, 20.0], [90.0, 40.0], [10.0, 40.0]],
            }])
        }
    }
    let res1 = session2
        .extract_with_factories(
            &mut d1,
            &l1,
            &o1,
            &|_d, _t| {},
            &mut m2,
            None,
            move || {
                b_c.set(b_c.get() + 1);
                Ok(Box::new(FlaggableMockOcrBackend {
                    label: "initial",
                    panic_flag: pf_init,
                }))
            },
            move || {
                r_c.set(r_c.get() + 1);
                Ok(Box::new(SessionMockOcrBackend {
                    label: "rebuilt_after_panic",
                    panic_on_recognize: false,
                }))
            },
        )
        .expect("file 1 succeeds");
    assert_eq!(res1.pages[0].lines[0].text, "initial");

    // File 2 panics inside catch_panic containment boundary.
    panic_flag.set(true);
    let (mut d2, l2, o2) = build_single_page_ocr_doc();
    let b_c2 = Rc::clone(&b2);
    let r_c2 = Rc::clone(&r2);
    let err2 = pdfukei::panic_guard::catch_panic(|| {
        session2.extract_with_factories(
            &mut d2,
            &l2,
            &o2,
            &|_d, _t| {},
            &mut m2,
            None,
            move || {
                b_c2.set(b_c2.get() + 1);
                unreachable!("must reuse existing session")
            },
            move || {
                r_c2.set(r_c2.get() + 1);
                unreachable!("must reuse existing rebuild closure")
            },
        )
    })
    .expect_err("file 2 panic must be contained");
    assert!(matches!(err2, PdfukeiError::Panic { .. }), "{err2:?}");

    // File 3 lazily invokes rebuild once (build_initial is never re-called).
    let (mut d3, l3, o3) = build_single_page_ocr_doc();
    let b_c3 = Rc::clone(&b2);
    let r_c3 = Rc::clone(&r2);
    let res3 = session2
        .extract_with_factories(
            &mut d3,
            &l3,
            &o3,
            &|_d, _t| {},
            &mut m2,
            None,
            move || {
                b_c3.set(b_c3.get() + 1);
                unreachable!("must not call initial builder after panic")
            },
            move || {
                r_c3.set(r_c3.get() + 1);
                unreachable!("must call original rebuild closure")
            },
        )
        .expect("file 3 must rebuild locally and succeed");
    assert_eq!(res3.pages[0].lines[0].text, "rebuilt_after_panic");
    assert_eq!(b2.get(), 1);
    assert_eq!(r2.get(), 1);
}
