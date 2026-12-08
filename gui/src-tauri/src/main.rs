// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pdfukei::PdfukeiError;
use pdfukei::cli::{
    build_split_options, ensure_writable_output, file_name_of, resolve_batch_output_path,
};
use pdfukei::detector::{DirectionMode, PageOverride};
use pdfukei::preview::{inspect_pdf_file as core_inspect_pdf, render_page_preview_png};
use pdfukei::splitter::{SplitOptions, split_pdf_file};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;

/// Fixed destination for issue reports. The frontend cannot override this:
/// `open_issue_report` only accepts a body and always uses this base URL.
pub const ISSUE_NEW_URL: &str = "https://github.com/armaniacs/pdfukei/issues/new";

/// Encoded-length threshold (bytes of percent-encoded body) for falling back
/// to clipboard copy. Must stay in sync with `MAX_ENCODED_BODY_LENGTH` in
/// `gui/dist/report.js`.
pub const MAX_ENCODED_BODY_LEN: usize = 8000;

/// `encodeURIComponent`-compatible percent-encoding for the issue body.
/// Unescaped set matches JavaScript `encodeURIComponent`:
/// `A-Za-z0-9` plus `- _ . ! ~ * ' ( )`. Everything else (including `&`, `#`,
/// newlines, and multibyte UTF-8) is `%XX`-encoded byte by byte.
pub fn percent_encode_issue_body(input: &str) -> String {
    const UNRESERVED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        if UNRESERVED.contains(b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn build_issue_url(body: &str) -> String {
    format!("{}?body={}", ISSUE_NEW_URL, percent_encode_issue_body(body))
}

pub fn issue_body_too_long(body: &str) -> bool {
    percent_encode_issue_body(body).len() > MAX_ENCODED_BODY_LEN
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenIssueResult {
    opened: bool,
    fallback: bool,
    reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiSplitOptions {
    #[serde(default = "default_direction_mode")]
    direction_mode: String,
    ratio: f64,
    overlap: f64,
    no_visual: bool,
    gutter_threshold: f64,
    #[serde(default)]
    drop_blank_pages: bool,
}

fn default_direction_mode() -> String {
    "auto".to_string()
}

fn format_gui_error(err: PdfukeiError) -> String {
    match err {
        PdfukeiError::InvalidDirectionMode(raw) => format!("不正な出力順モードです: {raw}"),
        PdfukeiError::InvalidRatio(v) => {
            format!("アスペクト比しきい値は正の数値にしてください ({v})")
        }
        PdfukeiError::InvalidOverlap(v) => {
            format!("重なり割合は 0.0 以上 0.5 未満にしてください ({v})")
        }
        PdfukeiError::InvalidGutterThreshold(v) => {
            format!("ノド判定しきい値は 0 以上の数値にしてください ({v})")
        }
        PdfukeiError::ZeroPageNumber { .. } => "ページ番号は 1 以上で指定してください".to_string(),
        PdfukeiError::InvalidPageOverride { page, value } => {
            format!("不正なページ上書き指定です (P.{page}): {value}")
        }
        PdfukeiError::OutputExists { path } => format!(
            "出力ファイル '{}' は既にあります。上書きするには「既存の出力ファイルを上書きする」を有効にしてから実行してください",
            path.display()
        ),
        PdfukeiError::OutputSameAsInput { path } => format!(
            "入力ファイル '{}' と同じ場所には出力できません（原本を保護するため処理を中止しました）",
            path.display()
        ),
        other => other.to_string(),
    }
}

fn parse_page_overrides(
    raw: Option<BTreeMap<usize, String>>,
) -> Result<BTreeMap<usize, PageOverride>, String> {
    let mut out = BTreeMap::new();
    let Some(map) = raw else {
        return Ok(out);
    };
    for (page, val) in map {
        if page == 0 {
            return Err(format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "page_overrides",
            }));
        }
        if val == "auto" {
            continue;
        }
        let parsed = PageOverride::from_str(&val).map_err(|()| {
            format_gui_error(PdfukeiError::InvalidPageOverride {
                page,
                value: val.clone(),
            })
        })?;
        out.insert(page, parsed);
    }
    Ok(out)
}

impl GuiSplitOptions {
    fn to_core(
        &self,
        page_overrides: BTreeMap<usize, PageOverride>,
    ) -> Result<SplitOptions, String> {
        let direction_mode =
            DirectionMode::from_str(&self.direction_mode).map_err(format_gui_error)?;
        build_split_options(
            direction_mode,
            self.ratio,
            self.overlap,
            self.no_visual,
            self.gutter_threshold,
            self.drop_blank_pages,
            page_overrides,
        )
        .map_err(format_gui_error)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PageInspectionDto {
    page_number: usize,
    display_width: f64,
    display_height: f64,
    aspect_ratio: f64,
    rotation_degrees: i64,
    should_split: bool,
    auto_should_split: bool,
    action: &'static str,
    auto_action: &'static str,
    whole_page_blank: bool,
    left_half_blank: bool,
    right_half_blank: bool,
    manual_override: Option<&'static str>,
    reason_code: &'static str,
    reason_text: String,
    log_line: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InspectResponse {
    path: String,
    file_name: String,
    input_pages: usize,
    split_count: usize,
    dropped_count: usize,
    output_pages: usize,
    detected_direction: &'static str,
    effective_rtl: bool,
    direction_reason: String,
    pages: Vec<PageInspectionDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewResponse {
    page_number: usize,
    width: u32,
    height: u32,
    data_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    file_index: usize,
    total_files: usize,
    file_path: String,
    file_name: String,
    stage: &'static str,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileProcessResult {
    input_path: String,
    output_path: Option<String>,
    file_name: String,
    ok: bool,
    error: Option<String>,
    input_pages: usize,
    output_pages: usize,
    split_count: usize,
    effective_rtl: bool,
    direction_reason: String,
    logs: Vec<String>,
}

impl FileProcessResult {
    fn failed(input_path: String, file_name: String, error: String) -> Self {
        Self {
            input_path,
            output_path: None,
            file_name,
            ok: false,
            error: Some(error),
            input_pages: 0,
            output_pages: 0,
            split_count: 0,
            effective_rtl: false,
            direction_reason: String::new(),
            logs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchResponse {
    total_files: usize,
    succeeded: usize,
    failed: usize,
    results: Vec<FileProcessResult>,
}

#[tauri::command]
async fn inspect_pdf_file(
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
) -> Result<InspectResponse, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let core_opts = options.to_core(overrides)?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let inspection = core_inspect_pdf(&p, &core_opts).map_err(|e| format!("{e:#}"))?;
        let pages = inspection
            .pages
            .into_iter()
            .map(|pg| PageInspectionDto {
                page_number: pg.page_number,
                display_width: pg.display_width,
                display_height: pg.display_height,
                aspect_ratio: pg.aspect_ratio,
                rotation_degrees: pg.rotation_degrees,
                should_split: pg.should_split,
                auto_should_split: pg.auto_should_split,
                action: pg.action,
                auto_action: pg.auto_action,
                whole_page_blank: pg.whole_page_blank,
                left_half_blank: pg.left_half_blank,
                right_half_blank: pg.right_half_blank,
                manual_override: pg.manual_override.map(PageOverride::as_code),
                reason_code: pg.reason_code,
                reason_text: pg.reason_text,
                log_line: pg.log_line,
            })
            .collect();
        Ok(InspectResponse {
            file_name: file_name_of(&p),
            path,
            input_pages: inspection.input_pages,
            split_count: inspection.split_count,
            dropped_count: inspection.dropped_count,
            output_pages: inspection.output_pages,
            detected_direction: inspection.detected_direction.code(),
            effective_rtl: inspection.effective_rtl,
            direction_reason: inspection.direction_reason,
            pages,
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn render_page_preview(
    path: String,
    page_number: usize,
    max_width: Option<f32>,
) -> Result<PreviewResponse, String> {
    let target_w = max_width.unwrap_or(960.0);
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let rendered =
            render_page_preview_png(&p, page_number, target_w).map_err(|e| format!("{e:#}"))?;
        let b64 = BASE64.encode(&rendered.png_bytes);
        Ok(PreviewResponse {
            page_number,
            width: rendered.width,
            height: rendered.height,
            data_url: format!("data:image/png;base64,{b64}"),
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn process_batch(
    app: AppHandle,
    files: Vec<String>,
    output_dir: Option<String>,
    options: GuiSplitOptions,
    file_overrides: Option<BTreeMap<String, BTreeMap<usize, String>>>,
    force: Option<bool>,
) -> Result<BatchResponse, String> {
    // Validate base options upfront.
    let _ = options.to_core(BTreeMap::new())?;
    let force = force.unwrap_or(false);
    let out_dir_path = output_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let all_overrides = file_overrides.unwrap_or_default();

    tauri::async_runtime::spawn_blocking(move || {
        let total_files = files.len();
        let mut results = Vec::with_capacity(total_files);
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for (idx, file_str) in files.into_iter().enumerate() {
            let input_path = PathBuf::from(&file_str);
            let file_name = file_name_of(&input_path);
            let output_path = resolve_batch_output_path(&input_path, out_dir_path.as_deref());

            // Overwrite guard shared with the CLI: refuse same-path outputs
            // and existing outputs unless `force` is set, before writing.
            if let Err(err) = ensure_writable_output(&input_path, &output_path, force) {
                failed += 1;
                let err_msg = format!("{err:#}");
                let _ = app.emit(
                    "pdfukei://progress",
                    ProgressEvent {
                        file_index: idx + 1,
                        total_files,
                        file_path: file_str.clone(),
                        file_name: file_name.clone(),
                        stage: "error",
                        message: format!("失敗: {file_name}: {err_msg}"),
                    },
                );
                results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                continue;
            }

            let _ = app.emit(
                "pdfukei://progress",
                ProgressEvent {
                    file_index: idx,
                    total_files,
                    file_path: file_str.clone(),
                    file_name: file_name.clone(),
                    stage: "processing",
                    message: format!("処理中 ({}/{}) : {}", idx + 1, total_files, file_name),
                },
            );

            let per_file_ov = match parse_page_overrides(all_overrides.get(&file_str).cloned()) {
                Ok(ov) => ov,
                Err(err_msg) => {
                    failed += 1;
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                    continue;
                }
            };

            let core_opts = match options.to_core(per_file_ov) {
                Ok(o) => o,
                Err(err_msg) => {
                    failed += 1;
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                    continue;
                }
            };

            match split_pdf_file(&input_path, &output_path, &core_opts) {
                Ok(report) => {
                    succeeded += 1;
                    let mut logs = Vec::with_capacity(report.detections.len() + 1);
                    logs.push(format!("Direction: {}", report.direction_reason));
                    logs.extend(report.detections.iter().map(|d| d.format_log()));

                    let _ = app.emit(
                        "pdfukei://progress",
                        ProgressEvent {
                            file_index: idx + 1,
                            total_files,
                            file_path: file_str.clone(),
                            file_name: file_name.clone(),
                            stage: "done",
                            message: format!(
                                "完了: {} ({}p -> {}p, {}見開き分割)",
                                file_name,
                                report.input_pages,
                                report.output_pages,
                                report.split_count
                            ),
                        },
                    );
                    results.push(FileProcessResult {
                        input_path: file_str,
                        output_path: Some(output_path.to_string_lossy().to_string()),
                        file_name,
                        ok: true,
                        error: None,
                        input_pages: report.input_pages,
                        output_pages: report.output_pages,
                        split_count: report.split_count,
                        effective_rtl: report.effective_rtl,
                        direction_reason: report.direction_reason,
                        logs,
                    });
                }
                Err(err) => {
                    failed += 1;
                    let err_msg = format!("{err:#}");
                    let _ = app.emit(
                        "pdfukei://progress",
                        ProgressEvent {
                            file_index: idx + 1,
                            total_files,
                            file_path: file_str.clone(),
                            file_name: file_name.clone(),
                            stage: "error",
                            message: format!("失敗: {}: {}", file_name, err_msg),
                        },
                    );
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                }
            }
        }

        Ok(BatchResponse {
            total_files,
            succeeded,
            failed,
            results,
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn open_issue_report(app: AppHandle, body: String) -> Result<OpenIssueResult, String> {
    if issue_body_too_long(&body) {
        return Ok(OpenIssueResult {
            opened: false,
            fallback: true,
            reason: Some("too_long".to_string()),
        });
    }
    let url = build_issue_url(&body);
    match app.opener().open_url(url, None::<&str>) {
        Ok(()) => Ok(OpenIssueResult {
            opened: true,
            fallback: false,
            reason: None,
        }),
        Err(err) => Ok(OpenIssueResult {
            opened: false,
            fallback: true,
            reason: Some(format!("open_failed: {err}")),
        }),
    }
}

#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_system_arch() -> String {
    std::env::consts::ARCH.to_string()
}

fn is_existing_directory(path: &str) -> bool {
    !path.trim().is_empty() && Path::new(path).is_dir()
}

#[tauri::command]
fn directory_exists(path: &str) -> bool {
    is_existing_directory(path)
}

#[tauri::command]
fn reveal_in_finder(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", path])
            .spawn()
            .map_err(|e| format!("Finder を開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .args(["/select,", path])
            .spawn()
            .map_err(|e| format!("エクスプローラーを開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = path;
        Err("reveal_in_finder is only supported on macOS and Windows".to_string())
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            get_system_arch,
            directory_exists,
            inspect_pdf_file,
            render_page_preview,
            process_batch,
            reveal_in_finder,
            open_issue_report,
        ])
        .run(tauri::generate_context!())
        .expect("error while running pdfukei GUI application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_options_validation_accepts_defaults_and_rejects_out_of_range() {
        let valid = GuiSplitOptions {
            direction_mode: "auto".to_string(),
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: true,
        };
        let core = valid
            .to_core(BTreeMap::new())
            .expect("valid options should convert");
        assert_eq!(core.direction_mode, DirectionMode::Auto);
        assert!((core.overlap - 0.02).abs() < 1e-9);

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
        // Parity pin: the GUI must resolve through the core
        // `pdfukei::cli::resolve_batch_output_path` (no local duplicate), so
        // CLI and GUI agree on default and `--output-dir` naming.
        let input = Path::new("/tmp/books/vol01.pdf");
        assert_eq!(
            resolve_batch_output_path(input, None),
            PathBuf::from("/tmp/books/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, Some(Path::new("/tmp/out"))),
            PathBuf::from("/tmp/out/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, None),
            pdfukei::cli::resolve_batch_output_path(input, None),
        );
        assert_eq!(file_name_of(input), "vol01.pdf");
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
        };
        let via_gui = gui.to_core(BTreeMap::new()).expect("valid options");
        let via_core = build_split_options(
            DirectionMode::Rtl,
            1.2,
            0.02,
            false,
            18.0,
            true,
            BTreeMap::new(),
        )
        .expect("valid options");
        assert_eq!(via_gui.rtl, via_core.rtl);
        assert_eq!(via_gui.direction_mode, via_core.direction_mode);
        assert!((via_gui.ratio - via_core.ratio).abs() < 1e-12);
        assert!((via_gui.overlap - via_core.overlap).abs() < 1e-12);
        assert_eq!(via_gui.no_visual, via_core.no_visual);
        assert!((via_gui.gutter_threshold - via_core.gutter_threshold).abs() < 1e-12);
        assert_eq!(via_gui.drop_blank_pages, via_core.drop_blank_pages);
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
    fn directory_exists_checks_directory_file_and_missing_paths() {
        let base =
            std::env::temp_dir().join(format!("pdfukei-gui-dir-test-{}", std::process::id()));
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
}
