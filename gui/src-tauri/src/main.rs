// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use pdfukei::PdfukeiError;
use pdfukei::ai::MetadataSuggestion;
use pdfukei::ai::openai_compat::{AiCommLogger, CommLogTarget, default_comm_log_dir};
use pdfukei::ocr::OcrOptions;
use pdfukei::output_policy::file_name_of;
use pdfukei::preview::{
    InspectResponseDto, estimate_cleaned_page_dewarp, inspect_pdf_file_with_text_layer,
};
use pdfukei::speculative::{
    ScheduleOutcome, SpeculativeKey, SpeculativeManager, SpeculativeStatus,
    run_local_speculative_stage,
};
use pdfukei::splitter::SplitOptions;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

mod ai;
mod batch;
mod dto;
mod error_format;
mod ocr;
mod preview;

pub(crate) use dto::{
    GuiAiOptions, GuiAiRequestOptions, GuiCleanFileOverrides, GuiOcrOptions, GuiSplitOptions,
    GuiSuggestOptions, OcrEngineInfo, parse_gui_ai_provider, resolve_gui_split_options,
};
pub(crate) use error_format::format_gui_error;

/// Fixed destination for issue reports. The frontend cannot override this:
/// `open_issue_report` only accepts a body and always uses this base URL.
pub const ISSUE_NEW_URL: &str = "https://github.com/armaniacs/pdfukei/issues/new";

/// Fixed destination for the official documentation site (GitHub Pages).
/// The frontend cannot override this: `open_homepage` always opens this URL.
pub const HOMEPAGE_URL: &str = "https://armaniacs.github.io/pdfukei/";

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

/// Run a blocking task on the Tauri async runtime. This is the shared
/// scaffold for every blocking command: the task returns `Result<T, String>`
/// and the scaffold absorbs a task panic through `catch_panic`, formatting it
/// with `format_gui_error` so single-file IPC commands report the same
/// Japanese `PdfukeiError::Panic` wording (with the recorded panic position)
/// as the GUI batch path. Join failures that are not task panics keep the
/// existing raw join-error wording.
#[allow(clippy::redundant_closure)]
async fn run_blocking<T, F>(task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        // Keep the explicit block closure shared by every blocking command.
        // Panic containment mirrors the GUI batch composition
        // (gui/src-tauri/src/batch.rs): catch_panic -> format_gui_error.
        match pdfukei::panic_guard::catch_panic(task) {
            Ok(inner) => inner,
            Err(err) => Err(format_gui_error(err)),
        }
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))
    .flatten()
}

#[tauri::command]
fn list_ocr_engines() -> Vec<OcrEngineInfo> {
    pdfukei::ocr::engine::registry()
        .iter()
        .map(|d| OcrEngineInfo {
            id: d.id.to_string(),
            variants: d.variants.iter().map(|v| (*v).to_string()).collect(),
            default_variant: d.default_variant.to_string(),
        })
        .collect()
}

/// Live progress event for single-file metadata suggestion (`pdfukei://ai-suggest-progress`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AiSuggestProgressEvent {
    active: bool,
    stage: &'static str,
    message: String,
    page_done: Option<usize>,
    page_total: Option<usize>,
}

fn emit_suggest_progress(
    app: Option<&AppHandle>,
    active: bool,
    stage: &'static str,
    message: impl Into<String>,
    page_done: Option<usize>,
    page_total: Option<usize>,
) {
    if let Some(app_handle) = app {
        let _ = app_handle.emit(
            "pdfukei://ai-suggest-progress",
            AiSuggestProgressEvent {
                active,
                stage,
                message: message.into(),
                page_done,
                page_total,
            },
        );
    }
}

/// Shared inspection path for the Tauri command and backend tests: one file
/// read and one parse feed both the inspection DTO and the text-layer summary.
fn inspect_pdf_impl(path: String, core_opts: &SplitOptions) -> Result<InspectResponseDto, String> {
    let p = PathBuf::from(&path);
    let inspected = inspect_pdf_file_with_text_layer(&p, core_opts)
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    Ok(InspectResponseDto::new(
        path,
        file_name_of(&p),
        &inspected.inspection,
        inspected.text_layer,
    ))
}

#[tauri::command]
async fn inspect_pdf_file(
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<InspectResponseDto, String> {
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
    run_blocking(move || inspect_pdf_impl(path, &core_opts)).await
}

#[tauri::command]
async fn render_page_preview(
    path: String,
    page_number: usize,
    max_width: Option<f32>,
) -> Result<preview::PreviewResponse, String> {
    let target_w = preview_target_width(max_width);
    run_blocking(move || preview::render_page_preview_impl(Path::new(&path), page_number, target_w))
        .await
}

#[derive(Clone)]
struct SpeculativeState {
    manager: Arc<SpeculativeManager>,
}

/// Cancel flag slot of the currently running batch. `process_batch` acquires
/// a run guard that installs a fresh flag and clears it on drop (success,
/// error, panic containment, or a dropped future); `cancel_batch` sets the
/// flag of the installed run. The backend admits at most one running batch —
/// a concurrent `process_batch` is rejected while a guard is held — so the
/// slot always maps 1:1 to the running batch instead of relying on the
/// frontend's `state.busy` guard.
#[derive(Default)]
struct BatchCancelState {
    current: Mutex<Option<Arc<AtomicBool>>>,
    running: AtomicBool,
}

/// New failure mode of a concurrent `process_batch` request.
const BATCH_ALREADY_RUNNING_ERROR: &str = "別のバッチ処理が実行中です";

/// RAII guard of one admitted batch run. Holds the single-run slot in
/// `BatchCancelState` and clears it on drop so every exit path (including a
/// future dropped mid-await) leaves `cancel_batch` returning `Ok(false)`.
struct BatchRunGuard<'a> {
    state: &'a BatchCancelState,
}

impl BatchCancelState {
    /// Admit one batch run, installing `cancel` as the active stop flag.
    /// Returns `None` when a batch is already running (the caller rejects the
    /// second request with [`BATCH_ALREADY_RUNNING_ERROR`]).
    fn try_acquire(&self, cancel: Arc<AtomicBool>) -> Option<BatchRunGuard<'_>> {
        if self.running.swap(true, Ordering::SeqCst) {
            return None;
        }
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel);
        Some(BatchRunGuard { state: self })
    }

    /// Request the active batch to stop. Returns whether a batch was running
    /// (`true`) or not (`false`).
    fn request_stop(&self) -> bool {
        let slot = self.current.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }
}

impl Drop for BatchRunGuard<'_> {
    fn drop(&mut self) {
        // Clear the slot before releasing the single-run flag so a newly
        // admitted run cannot have its slot wiped by this guard's cleanup.
        *self.state.current.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.state.running.store(false, Ordering::SeqCst);
    }
}

fn build_speculative_inputs(
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<(SplitOptions, Option<OcrOptions>), String> {
    let no_split_from_ocr = ocr.as_ref().map(|o| o.no_split);
    let core_opts = resolve_gui_split_options(
        &options,
        page_overrides,
        clean_overrides.as_ref(),
        no_split_from_ocr,
    )?;
    let local_ocr = match ocr {
        Some(gui_ocr) => Some(gui_ocr.to_core()?),
        None => None,
    };
    Ok((core_opts, local_ocr))
}

fn schedule_speculative_impl(
    manager: &SpeculativeManager,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
) -> Result<String, String> {
    // AI provider settings are validated for parity but never used here:
    // speculative work is strictly local (no network / no model downloads).
    if let Some(ai_opts) = ai {
        let _ = parse_gui_ai_provider(&ai_opts.ai.provider)?;
    }
    let (core_opts, local_ocr) =
        build_speculative_inputs(options, page_overrides, clean_overrides, ocr)?;
    if core_opts.clean.super_res
        && !pdfukei::clean::super_res::is_local_super_res_backend_available(
            core_opts.clean.super_res_model_dir.as_deref(),
        )
    {
        // Keep speculative work strictly local: never download the super-resolution model here.
        return Ok("skipped".to_string());
    }
    let path_buf = PathBuf::from(&path);
    let key =
        SpeculativeKey::new(&path_buf, &core_opts, local_ocr.as_ref()).map_err(format_gui_error)?;
    let outcome = manager.schedule(key, move |cancel| {
        let raw = std::fs::read(&path_buf).map_err(|source| PdfukeiError::Io {
            path: path_buf.clone(),
            source,
        })?;
        run_local_speculative_stage(raw, &core_opts, local_ocr.as_ref(), cancel)
    });
    Ok(match outcome {
        ScheduleOutcome::Started => "started",
        ScheduleOutcome::AlreadyRunning => "running",
        ScheduleOutcome::AlreadyCached => "ready",
    }
    .to_string())
}

fn speculative_status_impl(
    manager: &SpeculativeManager,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<String, String> {
    let (core_opts, local_ocr) =
        build_speculative_inputs(options, page_overrides, clean_overrides, ocr)?;
    let path_buf = PathBuf::from(&path);
    let key =
        SpeculativeKey::new(&path_buf, &core_opts, local_ocr.as_ref()).map_err(format_gui_error)?;
    Ok(match manager.status(&key) {
        SpeculativeStatus::Missing => "missing",
        SpeculativeStatus::Running => "running",
        SpeculativeStatus::Ready => "ready",
    }
    .to_string())
}

#[tauri::command]
fn schedule_speculative_job(
    speculative: State<'_, SpeculativeState>,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
) -> Result<String, String> {
    schedule_speculative_impl(
        &speculative.manager,
        path,
        options,
        page_overrides,
        clean_overrides,
        ocr,
        ai,
    )
}

#[tauri::command]
fn get_speculative_status(
    speculative: State<'_, SpeculativeState>,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<String, String> {
    speculative_status_impl(
        &speculative.manager,
        path,
        options,
        page_overrides,
        clean_overrides,
        ocr,
    )
}

#[tauri::command]
fn cancel_speculative_job(speculative: State<'_, SpeculativeState>, path: String) -> usize {
    speculative.manager.cancel_and_remove_file(Path::new(&path))
}

#[tauri::command]
fn cancel_speculative_job_all(speculative: State<'_, SpeculativeState>) {
    speculative.manager.cancel_all_and_clear();
}

/// Event name for super-resolution model download/preparation progress.
const SUPER_RES_MODEL_PROGRESS_EVENT: &str = "pdfukei://super-res-model-progress";

/// Default preview width (px) shared by all preview commands.
const DEFAULT_PREVIEW_MAX_WIDTH: f32 = 960.0;

fn preview_target_width(max_width: Option<f32>) -> f32 {
    max_width.unwrap_or(DEFAULT_PREVIEW_MAX_WIDTH)
}

/// Build the super-resolution model progress callback shared by preview
/// commands so every preview path emits the same event shape.
fn super_res_progress_handler(
    app: &AppHandle,
) -> impl Fn(&pdfukei::ocr::ModelDownloadProgress) + Send + 'static {
    let app = app.clone();
    move |p| {
        let _ = app.emit(
            SUPER_RES_MODEL_PROGRESS_EVENT,
            preview::super_res_model_progress_event(p),
        );
    }
}

/// Shared blocking scaffold for cleaned preview commands: resolves the width,
/// forwards the model progress handler as an `Option` slice, and converts join
/// errors through `run_blocking`.
async fn run_preview_blocking<T, F>(
    on_model: impl Fn(&pdfukei::ocr::ModelDownloadProgress) + Send + 'static,
    max_width: Option<f32>,
    run: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(f32, Option<&dyn Fn(&pdfukei::ocr::ModelDownloadProgress)>) -> Result<T, String>
        + Send
        + 'static,
{
    let target_w = preview_target_width(max_width);
    run_blocking(move || run(target_w, Some(&on_model))).await
}

/// Shared blocking scaffold for speculative-cache cleaned preview commands:
/// clones the manager for the blocking task in addition to width/handler setup.
async fn run_speculative_preview_blocking<T, F>(
    on_model: impl Fn(&pdfukei::ocr::ModelDownloadProgress) + Send + 'static,
    manager: &Arc<SpeculativeManager>,
    max_width: Option<f32>,
    run: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(
            Arc<SpeculativeManager>,
            f32,
            Option<&dyn Fn(&pdfukei::ocr::ModelDownloadProgress)>,
        ) -> Result<T, String>
        + Send
        + 'static,
{
    let manager = Arc::clone(manager);
    run_preview_blocking(on_model, max_width, move |target_w, on_model| {
        run(manager, target_w, on_model)
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn render_cleaned_page_preview(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<preview::PreviewResponse, String> {
    let on_model = super_res_progress_handler(&app);
    run_speculative_preview_blocking(
        on_model,
        &speculative.manager,
        max_width,
        move |manager, target_w, on_model| {
            preview::render_cleaned_page_preview_impl_with_progress(
                &manager,
                Path::new(&path),
                output_page_number,
                options,
                page_overrides,
                clean_overrides,
                target_w,
                on_model,
            )
        },
    )
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn render_cleaned_pages_preview(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_numbers: Vec<usize>,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<Vec<preview::PreviewResponse>, String> {
    let on_model = super_res_progress_handler(&app);
    run_speculative_preview_blocking(
        on_model,
        &speculative.manager,
        max_width,
        move |manager, target_w, on_model| {
            preview::render_cleaned_pages_preview_impl_with_progress(
                &manager,
                Path::new(&path),
                &output_page_numbers,
                options,
                page_overrides,
                clean_overrides,
                target_w,
                on_model,
            )
        },
    )
    .await
}

#[tauri::command]
async fn render_cleaned_comparison_preview(
    app: AppHandle,
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<preview::ComparisonPreviewResponse, String> {
    let on_model = super_res_progress_handler(&app);
    run_preview_blocking(on_model, max_width, move |target_w, on_model| {
        preview::render_cleaned_comparison_preview_impl_with_progress(
            Path::new(&path),
            output_page_number,
            options,
            page_overrides,
            clean_overrides,
            target_w,
            on_model,
        )
    })
    .await
}

/// Explicitly resolve/warm up the super-resolution model, reporting download
/// progress on `pdfukei://super-res-model-progress`.
#[tauri::command]
async fn provision_super_res_model(
    app: AppHandle,
    model_dir: Option<String>,
) -> Result<String, String> {
    run_blocking(move || {
        let emit_progress = |event: preview::SuperResModelProgressEvent| {
            let _ = app.emit(SUPER_RES_MODEL_PROGRESS_EVENT, event);
        };
        emit_progress(preview::SuperResModelProgressEvent {
            percent: 0,
            message: "超解像モデルの準備を確認しています…".to_string(),
        });
        let on_model = super_res_progress_handler(&app);
        let result = preview::provision_super_res_model_impl(
            model_dir.as_deref().map(Path::new),
            Some(&on_model),
        );
        if result.is_ok() {
            emit_progress(preview::SuperResModelProgressEvent {
                percent: 100,
                message: "超解像モデルの準備が完了しました".to_string(),
            });
        }
        result
    })
    .await
}

/// One-page dewarp mesh/curvature estimate for the GUI mesh editor.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DewarpMeshOut {
    top_pts: Vec<[f64; 2]>,
    bottom_pts: Vec<[f64; 2]>,
    depth_perception: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DewarpEstimateResponse {
    status: pdfukei::clean::DewarpStatus,
    curvature: Option<f64>,
    mesh: Option<DewarpMeshOut>,
}

#[tauri::command]
async fn estimate_dewarp_mesh(
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<DewarpEstimateResponse, String> {
    run_blocking(move || {
        estimate_dewarp_mesh_impl(
            path,
            output_page_number,
            options,
            page_overrides,
            clean_overrides,
        )
    })
    .await
}

fn estimate_dewarp_mesh_impl(
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<DewarpEstimateResponse, String> {
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
    let info = estimate_cleaned_page_dewarp(Path::new(&path), output_page_number, &core_opts)
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    Ok(DewarpEstimateResponse {
        status: info.status,
        curvature: info.curvature,
        mesh: info.mesh.map(|mesh| DewarpMeshOut {
            top_pts: mesh.top_pts,
            bottom_pts: mesh.bottom_pts,
            depth_perception: mesh.depth_perception,
        }),
    })
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn process_batch(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    batch_cancel: State<'_, BatchCancelState>,
    files: Vec<String>,
    output_dir: Option<String>,
    options: GuiSplitOptions,
    file_overrides: Option<BTreeMap<String, BTreeMap<usize, String>>>,
    clean_file_overrides: Option<BTreeMap<String, GuiCleanFileOverrides>>,
    force: Option<bool>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
    force_ocr_overrides: Option<BTreeMap<String, bool>>,
) -> Result<batch::BatchResponse, String> {
    let manager = Arc::clone(&speculative.manager);
    // One stop flag per admitted batch run; the guard installs it and clears
    // the slot on every exit path. A concurrent request is rejected and never
    // steals the active stop flag.
    let cancel = Arc::new(AtomicBool::new(false));
    let Some(_run_guard) = batch_cancel.try_acquire(Arc::clone(&cancel)) else {
        return Err(BATCH_ALREADY_RUNNING_ERROR.to_string());
    };
    run_blocking(move || {
        let progress_app = app.clone();
        let emit_progress = |event: batch::ProgressEvent| {
            let _ = progress_app.emit("pdfukei://progress", event);
        };
        let progress = batch::ProgressEmitter::new(&emit_progress);
        let network_app = app.clone();
        let network_sink: ai::NetworkSink = Arc::new(move |event| {
            let _ = network_app.emit("pdfukei://ai-network-status", event);
        });
        batch::process_batch_impl(
            &progress,
            Some(&network_sink),
            &manager,
            &cancel,
            files,
            output_dir,
            options,
            file_overrides,
            clean_file_overrides,
            force,
            ocr,
            ai,
            force_ocr_overrides,
        )
    })
    .await
}

/// Set the current batch's stop flag (new IPC; existing command names are
/// untouched). Returns whether a batch was actually running.
#[tauri::command]
fn cancel_batch(batch_cancel: State<'_, BatchCancelState>) -> Result<bool, String> {
    Ok(batch_cancel.request_stop())
}

/// Preview a metadata suggestion for one file (no output is written).
#[tauri::command]
async fn suggest_metadata(
    app: AppHandle,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    suggest: GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    run_blocking(move || {
        let progress_app = app.clone();
        let progress = move |active: bool,
                             stage: &'static str,
                             message: String,
                             page_done: Option<usize>,
                             page_total: Option<usize>| {
            emit_suggest_progress(
                Some(&progress_app),
                active,
                stage,
                message,
                page_done,
                page_total,
            );
        };
        let network_app = app.clone();
        let network_sink: ai::NetworkSink = Arc::new(move |event| {
            let _ = network_app.emit("pdfukei://ai-network-status", event);
        });
        let result = ai::suggest_metadata_impl(
            &progress,
            Some(&network_sink),
            &path,
            options,
            page_overrides,
            clean_overrides,
            &suggest,
        );
        let stage = if result.is_ok() { "done" } else { "error" };
        emit_suggest_progress(Some(&app), false, stage, "", None, None);
        result
    })
    .await
}

/// Reveal the 7-day communication-log folder after purging expired logs.
#[tauri::command]
fn get_ai_comm_log_dir() -> Result<String, String> {
    let dir = default_comm_log_dir().ok_or_else(|| {
        "通信ログフォルダを特定できませんでした（OSのデータフォルダが見つかりません）".to_string()
    })?;
    AiCommLogger::new(
        CommLogTarget::DailyDir(dir.clone()),
        std::time::SystemTime::now,
    )
    .purge()
    .map_err(|e| format!("通信ログの整理に失敗しました: {e:#}"))?;
    Ok(dir.to_string_lossy().to_string())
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
async fn open_homepage(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(HOMEPAGE_URL, None::<&str>)
        .map_err(|e| format!("Web ページを開けませんでした: {e}"))
}

/// Anonymous OCR measurement of the latest batch as Markdown (`None` before any OCR ran).
#[tauri::command]
fn get_ocr_measurement_report() -> Option<String> {
    batch::latest_batch_measurement_markdown()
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
        .manage(SpeculativeState {
            manager: Arc::new(SpeculativeManager::new()),
        })
        .manage(BatchCancelState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            get_system_arch,
            directory_exists,
            inspect_pdf_file,
            render_page_preview,
            render_cleaned_page_preview,
            render_cleaned_pages_preview,
            render_cleaned_comparison_preview,
            provision_super_res_model,
            estimate_dewarp_mesh,
            schedule_speculative_job,
            get_speculative_status,
            cancel_speculative_job,
            cancel_speculative_job_all,
            process_batch,
            cancel_batch,
            list_ocr_engines,
            suggest_metadata,
            get_ai_comm_log_dir,
            reveal_in_finder,
            open_issue_report,
            open_homepage,
            get_ocr_measurement_report,
        ])
        .run(tauri::generate_context!())
        .expect("error while running pdfukei GUI application");
}

#[cfg(test)]
mod tests;
