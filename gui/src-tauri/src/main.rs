// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pdfukei::cli::default_output_path;
use pdfukei::preview::{inspect_pdf_file as core_inspect_pdf, render_page_preview_png};
use pdfukei::splitter::{SplitOptions, split_pdf_file};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiSplitOptions {
    rtl: bool,
    ratio: f64,
    overlap: f64,
    no_visual: bool,
    gutter_threshold: f64,
}

impl GuiSplitOptions {
    fn to_core(self) -> Result<SplitOptions, String> {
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
            rtl: self.rtl,
            ratio: self.ratio,
            overlap: self.overlap,
            no_visual: self.no_visual,
            gutter_threshold: self.gutter_threshold,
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
    output_pages: usize,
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
) -> Result<InspectResponse, String> {
    let core_opts = options.to_core()?;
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
            output_pages: inspection.output_pages,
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
) -> Result<BatchResponse, String> {
    let core_opts = options.to_core()?;
    let out_dir_path = output_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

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

            match split_pdf_file(&input_path, &output_path, core_opts) {
                Ok(report) => {
                    succeeded += 1;
                    let logs = report.detections.iter().map(|d| d.format_log()).collect();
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
                            message: format!("失敗: {} — {}", file_name, err_msg),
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
fn reveal_in_finder(path: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", &path])
            .spawn()
            .map_err(|e| format!("Finder を開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err("reveal_in_finder is only supported on macOS".to_string())
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            inspect_pdf_file,
            render_page_preview,
            process_batch,
            reveal_in_finder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running pdfukei GUI application");
}
