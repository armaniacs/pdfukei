// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pdfukei::cli::default_output_path;
use pdfukei::detector::{DirectionMode, PageOverride};
use pdfukei::preview::{inspect_pdf_file as core_inspect_pdf, render_page_preview_png};
use pdfukei::splitter::{SplitOptions, split_pdf_file};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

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

fn parse_direction_mode(raw: &str) -> Result<DirectionMode, String> {
    match raw {
        "auto" => Ok(DirectionMode::Auto),
        "ltr" => Ok(DirectionMode::Ltr),
        "rtl" => Ok(DirectionMode::Rtl),
        other => Err(format!("不正な出力順モードです: {other}")),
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
            return Err("ページ番号は 1 以上で指定してください".to_string());
        }
        match val.as_str() {
            "split" => {
                out.insert(page, PageOverride::ForceSplit);
            }
            "keep" => {
                out.insert(page, PageOverride::ForceKeep);
            }
            "left" => {
                out.insert(page, PageOverride::ForceLeftOnly);
            }
            "right" => {
                out.insert(page, PageOverride::ForceRightOnly);
            }
            "drop" => {
                out.insert(page, PageOverride::ForceDrop);
            }
            "auto" => {}
            other => return Err(format!("不正なページ上書き指定です (P.{page}): {other}")),
        }
    }
    Ok(out)
}

impl GuiSplitOptions {
    fn to_core(
        &self,
        page_overrides: BTreeMap<usize, PageOverride>,
    ) -> Result<SplitOptions, String> {
        let direction_mode = parse_direction_mode(&self.direction_mode)?;
        if !self.ratio.is_finite() || self.ratio <= 0.0 {
            return Err(format!(
                "アスペクト比しきい値は正の数値にしてください ({})",
                self.ratio
            ));
        }
        if !self.overlap.is_finite() || !(0.0..0.5).contains(&self.overlap) {
            return Err(format!(
                "重なり割合は 0.0 以上 0.5 未満にしてください ({})",
                self.overlap
            ));
        }
        if !self.gutter_threshold.is_finite() || self.gutter_threshold < 0.0 {
            return Err(format!(
                "ノド判定しきい値は 0 以上の数値にしてください ({})",
                self.gutter_threshold
            ));
        }
        Ok(SplitOptions {
            rtl: direction_mode == DirectionMode::Rtl,
            direction_mode,
            ratio: self.ratio,
            overlap: self.overlap,
            no_visual: self.no_visual,
            gutter_threshold: self.gutter_threshold,
            drop_blank_pages: self.drop_blank_pages,
            page_overrides,
        })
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
    action: String,
    auto_action: String,
    whole_page_blank: bool,
    left_half_blank: bool,
    right_half_blank: bool,
    manual_override: Option<String>,
    reason_code: String,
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
    detected_direction: String,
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
    stage: String,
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchResponse {
    total_files: usize,
    succeeded: usize,
    failed: usize,
    results: Vec<FileProcessResult>,
}

fn resolve_batch_output_path(input: &Path, output_dir: Option<&Path>) -> PathBuf {
    match output_dir {
        Some(dir) => {
            let stem = input
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("output");
            dir.join(format!("{stem}_single.pdf"))
        }
        None => default_output_path(input),
    }
}

fn display_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown.pdf")
        .to_string()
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
        let inspection = core_inspect_pdf(&p, core_opts).map_err(|e| format!("{e:#}"))?;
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
                action: pg.action.to_string(),
                auto_action: pg.auto_action.to_string(),
                whole_page_blank: pg.whole_page_blank,
                left_half_blank: pg.left_half_blank,
                right_half_blank: pg.right_half_blank,
                manual_override: pg.manual_override.map(|ov| match ov {
                    PageOverride::ForceSplit => "split".to_string(),
                    PageOverride::ForceKeep => "keep".to_string(),
                    PageOverride::ForceLeftOnly => "left".to_string(),
                    PageOverride::ForceRightOnly => "right".to_string(),
                    PageOverride::ForceDrop => "drop".to_string(),
                }),
                reason_code: pg.reason_code.to_string(),
                reason_text: pg.reason_text,
                log_line: pg.log_line,
            })
            .collect();
        Ok(InspectResponse {
            file_name: display_file_name(&p),
            path,
            input_pages: inspection.input_pages,
            split_count: inspection.split_count,
            dropped_count: inspection.dropped_count,
            output_pages: inspection.output_pages,
            detected_direction: inspection.detected_direction.code().to_string(),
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
) -> Result<BatchResponse, String> {
    // Validate base options upfront.
    let _ = options.to_core(BTreeMap::new())?;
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
            let file_name = display_file_name(&input_path);
            let output_path = resolve_batch_output_path(&input_path, out_dir_path.as_deref());

            let _ = app.emit(
                "pdfukei://progress",
                ProgressEvent {
                    file_index: idx,
                    total_files,
                    file_path: file_str.clone(),
                    file_name: file_name.clone(),
                    stage: "processing".to_string(),
                    message: format!("処理中 ({}/{}) : {}", idx + 1, total_files, file_name),
                },
            );

            let per_file_ov = match parse_page_overrides(all_overrides.get(&file_str).cloned()) {
                Ok(ov) => ov,
                Err(err_msg) => {
                    failed += 1;
                    results.push(FileProcessResult {
                        input_path: file_str,
                        output_path: None,
                        file_name,
                        ok: false,
                        error: Some(err_msg),
                        input_pages: 0,
                        output_pages: 0,
                        split_count: 0,
                        effective_rtl: false,
                        direction_reason: String::new(),
                        logs: Vec::new(),
                    });
                    continue;
                }
            };

            let core_opts = match options.to_core(per_file_ov) {
                Ok(o) => o,
                Err(err_msg) => {
                    failed += 1;
                    results.push(FileProcessResult {
                        input_path: file_str,
                        output_path: None,
                        file_name,
                        ok: false,
                        error: Some(err_msg),
                        input_pages: 0,
                        output_pages: 0,
                        split_count: 0,
                        effective_rtl: false,
                        direction_reason: String::new(),
                        logs: Vec::new(),
                    });
                    continue;
                }
            };

            match split_pdf_file(&input_path, &output_path, core_opts) {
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
                            stage: "done".to_string(),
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
                            stage: "error".to_string(),
                            message: format!("失敗: {}: {}", file_name, err_msg),
                        },
                    );
                    results.push(FileProcessResult {
                        input_path: file_str,
                        output_path: None,
                        file_name,
                        ok: false,
                        error: Some(err_msg),
                        input_pages: 0,
                        output_pages: 0,
                        split_count: 0,
                        effective_rtl: false,
                        direction_reason: String::new(),
                        logs: Vec::new(),
                    });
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
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn reveal_in_finder(path: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", &path])
            .spawn()
            .map_err(|e| format!("Finder を開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .args(["/select,", &path])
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
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            inspect_pdf_file,
            render_page_preview,
            process_batch,
            reveal_in_finder,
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
    fn resolve_batch_output_path_supports_default_and_custom_dir() {
        let input = Path::new("/tmp/books/vol01.pdf");
        assert_eq!(
            resolve_batch_output_path(input, None),
            PathBuf::from("/tmp/books/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, Some(Path::new("/tmp/out"))),
            PathBuf::from("/tmp/out/vol01_single.pdf")
        );
    }

    #[test]
    fn parse_page_overrides_handles_split_keep_auto() {
        let mut raw = BTreeMap::new();
        raw.insert(9, "keep".to_string());
        raw.insert(3, "split".to_string());
        raw.insert(2, "auto".to_string());
        let parsed = parse_page_overrides(Some(raw)).unwrap();
        assert_eq!(parsed.get(&9), Some(&PageOverride::ForceKeep));
        assert_eq!(parsed.get(&3), Some(&PageOverride::ForceSplit));
        assert!(!parsed.contains_key(&2));
    }
}
