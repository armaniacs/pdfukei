//! GUI batch processing and progress orchestration (Tauri-runtime independent).
//!
//! The Tauri command wrapper only builds progress/network callbacks and runs
//! [`process_batch_impl`] inside `spawn_blocking`. Ordering is preserved:
//! input/option validation -> per-file output/sidecar guard -> speculative cache
//! reuse/restore -> OCR -> AI suggestion/rename -> overwrite check -> atomic
//! PDF/sidecar commit.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use pdfukei::PdfukeiError;
use pdfukei::ai::MetadataSuggestion;
use pdfukei::ai::{AiProvider, SuggestionRequest};
use pdfukei::cli::{
    ensure_writable_output, file_name_of, find_duplicate_input, resolve_batch_output_path,
};
use pdfukei::ocr::ModelDownloadProgress;
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::pipeline::{
    RenameAction, commit_document_with_sidecar, metadata_pages, resolve_output_path,
    resolve_rename_decision, suggest_metadata_for_pages,
};
use pdfukei::speculative::{SpeculativeKey, SpeculativeManager, SpeculativeResult};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes, split_pdf_bytes_with_cancel_and_super_res};
use serde::Serialize;

use super::ai;
use super::ocr::{MODEL_PROGRESS_UNITS, format_model_download_message, model_download_units};
use super::{
    GuiAiOptions, GuiCleanFileOverrides, GuiOcrOptions, GuiSplitOptions, format_gui_error,
    parse_gui_ai_provider, parse_page_overrides,
};

/// Measurement of the latest batch run only. Suggestion previews never touch it.
static LAST_BATCH_MEASUREMENT: Mutex<Option<OcrMeasurement>> = Mutex::new(None);

pub(crate) fn store_last_batch_measurement(measurement: Option<OcrMeasurement>) {
    *LAST_BATCH_MEASUREMENT
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = measurement;
}

pub(crate) fn latest_batch_measurement_markdown() -> Option<String> {
    LAST_BATCH_MEASUREMENT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|m| m.to_markdown(pdfukei::ocr::measurement::peak_rss_bytes()))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProgressEvent {
    pub(crate) file_index: usize,
    pub(crate) total_files: usize,
    pub(crate) page_done: Option<usize>,
    pub(crate) page_total: Option<usize>,
    pub(crate) percent: u8,
    pub(crate) file_path: String,
    pub(crate) file_name: String,
    pub(crate) stage: &'static str,
    pub(crate) message: String,
}

/// Compute overall batch progress percentage (`0..=100`) accounting for both
/// completed files (`idx`) and intra-file stage/page progress.
///
/// Only terminal stages (`"done"`, `"error"`) may reach `100%`; in-flight
/// stages (`"processing"`, `"ocr"`, `"ai"`) are capped at `99%` so a single-file
/// job never falsely displays `100%` while pages are still being OCR'd.
pub(crate) fn compute_progress_percent(
    idx: usize,
    total_files: usize,
    stage: &str,
    page_done: Option<usize>,
    page_total: Option<usize>,
) -> u8 {
    if total_files == 0 {
        return 0;
    }
    let (in_file, cap): (f64, u8) = match stage {
        "done" | "error" => (1.0, 100),
        "ocr" | "model" | "processing" => {
            let frac = match (page_done, page_total) {
                (Some(done), Some(total)) if total > 0 => (done.min(total) as f64) / (total as f64),
                _ => 0.0,
            };
            (frac, 99)
        }
        "ai" | "save" => (1.0, 99),
        _ => (0.0, 99),
    };
    let ratio = ((idx as f64) + in_file) / (total_files as f64);
    let pct = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
    pct.min(cap)
}

/// Progress callback wrapper for the batch service.
pub(crate) struct ProgressEmitter<'a> {
    emit: &'a dyn Fn(ProgressEvent),
}

impl<'a> ProgressEmitter<'a> {
    pub(crate) fn new(emit: &'a dyn Fn(ProgressEvent)) -> Self {
        Self { emit }
    }

    fn emit_progress(
        &self,
        idx: usize,
        total_files: usize,
        file_str: &str,
        file_name: &str,
        stage: &'static str,
        message: String,
    ) {
        self.emit_with_pages(
            idx,
            total_files,
            None,
            None,
            file_str,
            file_name,
            stage,
            message,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_with_pages(
        &self,
        idx: usize,
        total_files: usize,
        page_done: Option<usize>,
        page_total: Option<usize>,
        file_str: &str,
        file_name: &str,
        stage: &'static str,
        message: String,
    ) {
        let percent = compute_progress_percent(idx, total_files, stage, page_done, page_total);
        (self.emit)(ProgressEvent {
            file_index: idx + 1,
            total_files,
            page_done,
            page_total,
            percent,
            file_path: file_str.to_string(),
            file_name: file_name.to_string(),
            stage,
            message,
        });
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileProcessResult {
    pub(crate) input_path: String,
    pub(crate) output_path: Option<String>,
    pub(crate) file_name: String,
    pub(crate) ok: bool,
    pub(crate) error: Option<String>,
    pub(crate) input_pages: usize,
    pub(crate) output_pages: usize,
    pub(crate) split_count: usize,
    pub(crate) effective_rtl: bool,
    pub(crate) direction_reason: String,
    pub(crate) logs: Vec<String>,
    pub(crate) metadata: Option<MetadataSuggestion>,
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
            metadata: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchResponse {
    pub(crate) total_files: usize,
    pub(crate) succeeded: usize,
    pub(crate) failed: usize,
    pub(crate) results: Vec<FileProcessResult>,
}

pub(crate) fn format_super_res_download_message(
    idx: usize,
    total_files: usize,
    p: &ModelDownloadProgress,
) -> String {
    format_model_download_message(idx, total_files, p)
        .replace("OCRモデルを取得中", "超解像モデルを取得中")
}

/// Reject duplicate batch inputs with the same identity rule as the CLI
/// (exact, relative/absolute, and symlink duplicates).
pub(crate) fn validate_batch_inputs(files: &[String]) -> Result<(), String> {
    let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    match find_duplicate_input(&paths) {
        Some(path) => Err(format_gui_error(PdfukeiError::DuplicateInput { path })),
        None => Ok(()),
    }
}

/// Effective embed mode for one file: per-file override wins, else global flag.
pub(crate) fn resolve_text_mode(
    global_force_ocr: Option<bool>,
    overrides: Option<&BTreeMap<String, bool>>,
    file_str: &str,
) -> pdfukei::pdf_text::TextEmbedMode {
    let force = overrides
        .and_then(|m| m.get(file_str))
        .copied()
        .unwrap_or(global_force_ocr.unwrap_or(false));
    pdfukei::pdf_text::TextEmbedMode::from(force)
}

/// Destination directory for GUI OCR sidecars (output dir when chosen, else
/// the input's own directory, matching the default output PDF location).
pub(crate) fn gui_sidecar_output_dir(
    input_path: &Path,
    out_dir: Option<&Path>,
    ocr: Option<&GuiOcrOptions>,
) -> Option<PathBuf> {
    let ocr = ocr?;
    if !ocr.sidecar {
        return None;
    }
    if let Some(dir) = out_dir {
        return Some(dir.to_path_buf());
    }
    match input_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => Some(parent.to_path_buf()),
        _ => Some(PathBuf::from(".")),
    }
}

/// Validate the default output path before consuming a speculative cache entry.
/// AI rename can change the destination later, so that path defers the check.
pub(crate) fn pre_cache_ensure_writable(
    input_path: &Path,
    default_output: &Path,
    force: bool,
    ai_present: bool,
) -> Result<(), PdfukeiError> {
    if ai_present {
        Ok(())
    } else {
        ensure_writable_output(input_path, default_output, force)
    }
}

pub(crate) fn resolve_batch_name(
    override_name: Option<&str>,
    suggested: Option<&str>,
    apply_rename: bool,
) -> RenameAction {
    resolve_rename_decision(override_name, suggested, apply_rename)
}

pub(crate) struct FileSuccess {
    output_path: String,
    report: pdfukei::splitter::SplitReport,
    metadata: Option<FileMetadata>,
    logs: Vec<String>,
}

pub(crate) struct FileMetadata {
    suggestion: MetadataSuggestion,
    output_path: String,
    renamed: bool,
}

/// Validate options, process all files in order, and store the latest-batch
/// OCR measurement. Tauri-runtime independent; callers inject progress and
/// network sinks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn process_batch_impl(
    progress: &ProgressEmitter<'_>,
    network_sink: Option<&ai::NetworkSink>,
    speculative: &SpeculativeManager,
    files: Vec<String>,
    output_dir: Option<String>,
    options: GuiSplitOptions,
    file_overrides: Option<BTreeMap<String, BTreeMap<usize, String>>>,
    clean_file_overrides: Option<BTreeMap<String, GuiCleanFileOverrides>>,
    force: Option<bool>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
    force_ocr_overrides: Option<BTreeMap<String, bool>>,
) -> Result<BatchResponse, String> {
    // Validate base options upfront.
    let _ = options.to_core(BTreeMap::new())?;
    if let Some(ref ocr_opts) = ocr {
        let _ = ocr_opts.to_core()?;
    }
    if let Some(ref ai_opts) = ai {
        let _ = parse_gui_ai_provider(&ai_opts.provider)?;
    }
    validate_batch_inputs(&files)?;
    let force = force.unwrap_or(false);
    let out_dir_path = output_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let all_overrides = file_overrides.unwrap_or_default();
    let all_clean_overrides = clean_file_overrides.unwrap_or_default();

    let total_files = files.len();
    let mut results = Vec::with_capacity(total_files);
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut used_names = HashSet::new();
    let mut measurement: Option<OcrMeasurement> = None;

    for (idx, file_str) in files.into_iter().enumerate() {
        let input_path = PathBuf::from(&file_str);
        let file_name = file_name_of(&input_path);

        let per_file_ov = match parse_page_overrides(all_overrides.get(&file_str).cloned()) {
            Ok(ov) => ov,
            Err(err_msg) => {
                failed += 1;
                progress.emit_progress(
                    idx,
                    total_files,
                    &file_str,
                    &file_name,
                    "error",
                    format!("失敗: {file_name}: {err_msg}"),
                );
                results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                continue;
            }
        };

        let mut core_opts = match options.to_core(per_file_ov) {
            Ok(o) => o,
            Err(err_msg) => {
                failed += 1;
                progress.emit_progress(
                    idx,
                    total_files,
                    &file_str,
                    &file_name,
                    "error",
                    format!("失敗: {file_name}: {err_msg}"),
                );
                results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                continue;
            }
        };
        if let Some(clean_ov) = all_clean_overrides.get(&file_str)
            && let Err(err_msg) = clean_ov.apply_to(&mut core_opts.clean)
        {
            failed += 1;
            progress.emit_progress(
                idx,
                total_files,
                &file_str,
                &file_name,
                "error",
                format!("失敗: {file_name}: {err_msg}"),
            );
            results.push(FileProcessResult::failed(file_str, file_name, err_msg));
            continue;
        }

        match process_single_file(
            progress,
            network_sink,
            speculative,
            &input_path,
            &file_str,
            &file_name,
            core_opts,
            out_dir_path.as_deref(),
            idx,
            total_files,
            ocr.as_ref(),
            ai.as_ref(),
            force,
            force_ocr_overrides.as_ref(),
            &mut used_names,
            &mut measurement,
        ) {
            Ok(FileSuccess {
                output_path,
                report,
                metadata,
                mut logs,
            }) => {
                succeeded += 1;
                if let Some(ref meta) = metadata {
                    logs.push(format!(
                        "AI提案: {} [{}] ({})",
                        meta.suggestion.suggested_filename,
                        meta.suggestion.category,
                        meta.suggestion.provider_used
                    ));
                }
                let mut message = format!(
                    "完了: {} ({}p -> {}p, {}見開き分割)",
                    file_name, report.input_pages, report.output_pages, report.split_count
                );
                if let Some(ref meta) = metadata
                    && meta.renamed
                {
                    message.push_str(&format!(" -> {}", meta.output_path));
                }
                progress.emit_progress(idx, total_files, &file_str, &file_name, "done", message);
                results.push(FileProcessResult {
                    input_path: file_str,
                    output_path: Some(output_path),
                    file_name,
                    ok: true,
                    error: None,
                    input_pages: report.input_pages,
                    output_pages: report.output_pages,
                    split_count: report.split_count,
                    effective_rtl: report.effective_rtl,
                    direction_reason: report.direction_reason,
                    logs,
                    metadata: metadata.map(|m| m.suggestion),
                });
            }
            Err(err_msg) => {
                failed += 1;
                progress.emit_progress(
                    idx,
                    total_files,
                    &file_str,
                    &file_name,
                    "error",
                    format!("失敗: {file_name}: {err_msg}"),
                );
                results.push(FileProcessResult::failed(file_str, file_name, err_msg));
            }
        }
    }

    store_last_batch_measurement(measurement);
    Ok(BatchResponse {
        total_files,
        succeeded,
        failed,
        results,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_single_file(
    progress: &ProgressEmitter<'_>,
    network_sink: Option<&ai::NetworkSink>,
    speculative: &SpeculativeManager,
    input_path: &Path,
    file_str: &str,
    file_name: &str,
    core_opts: SplitOptions,
    out_dir: Option<&Path>,
    idx: usize,
    total_files: usize,
    ocr: Option<&GuiOcrOptions>,
    ai: Option<&GuiAiOptions>,
    force: bool,
    force_ocr_overrides: Option<&BTreeMap<String, bool>>,
    used_names: &mut HashSet<String>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<FileSuccess, String> {
    let mut core_opts = core_opts;
    let local_ocr_options = match ocr {
        Some(ocr_opts_gui) => {
            core_opts.no_split = ocr_opts_gui.no_split;
            Some(ocr_opts_gui.to_core()?)
        }
        None => None,
    };
    let default_output = resolve_batch_output_path(input_path, out_dir);
    let sidecar_dir = gui_sidecar_output_dir(input_path, out_dir, ocr);
    if let Some(ref dir) = sidecar_dir {
        pdfukei::ocr::sidecar::validate_sidecar_output(input_path, dir, force)
            .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    }
    // Check the default output guard before consuming a speculative result
    // when no AI rename can change the final destination.
    pre_cache_ensure_writable(input_path, &default_output, force, ai.is_some())
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;

    progress.emit_progress(
        idx,
        total_files,
        file_str,
        file_name,
        "processing",
        format!("処理中 ({}/{}): {}", idx + 1, total_files, file_name),
    );

    // Reuse a ready speculative result or join an in-progress job for the
    // same fingerprint; otherwise run the normal in-memory split.
    let mut precomputed_ocr = None;
    let mut consumed_cache: Option<(SpeculativeKey, usize)> = None;
    let (mut doc, report) = match SpeculativeKey::new(
        input_path,
        &core_opts,
        local_ocr_options.as_ref(),
    )
    .ok()
    .and_then(|key| speculative.take_or_join(&key).map(|res| (key, res)))
    {
        Some((key, Ok(result))) => {
            let SpeculativeResult {
                document,
                report,
                ocr,
                approx_bytes,
            } = result;
            precomputed_ocr = ocr;
            consumed_cache = Some((key, approx_bytes));
            (document, report)
        }
        _ => {
            let raw = std::fs::read(input_path)
                .map_err(|e| format!("入力ファイルを読み込めませんでした: {e}"))?;
            if core_opts.clean.super_res {
                let on_sr_model = |p: &ModelDownloadProgress| {
                    progress.emit_with_pages(
                        idx,
                        total_files,
                        Some(model_download_units(p)),
                        Some(MODEL_PROGRESS_UNITS),
                        file_str,
                        file_name,
                        "model",
                        format_super_res_download_message(idx, total_files, p),
                    );
                };
                let sr_backend = pdfukei::clean::super_res::resolve_cached_backend(
                    core_opts.clean.super_res_model_dir.as_deref(),
                    Some(&on_sr_model),
                )
                .map_err(|e| format!("{:#}", format_gui_error(e)))?;
                let on_sr_page = |done: usize, total: usize| {
                    let message = if total_files > 1 {
                        format!(
                            "超解像処理中 ({}/{total_files}件・{done}/{total}ページ): {file_name}",
                            idx + 1
                        )
                    } else {
                        format!("超解像処理中 ({done}/{total}ページ): {file_name}")
                    };
                    progress.emit_with_pages(
                        idx,
                        total_files,
                        Some(done),
                        Some(total),
                        file_str,
                        file_name,
                        "processing",
                        message,
                    );
                };
                split_pdf_bytes_with_cancel_and_super_res(
                    raw,
                    &core_opts,
                    None,
                    Some(sr_backend.as_ref()),
                    Some(&on_sr_page),
                )
                .map_err(|e| format!("{:#}", format_gui_error(e)))?
            } else {
                split_pdf_bytes(raw, &core_opts)
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?
            }
        }
    };

    // OCR extraction + transparent-text embedding.
    let mut ocr_result = None;
    if ocr.is_some() {
        let ocr_options = local_ocr_options
            .as_ref()
            .cloned()
            .ok_or_else(|| "OCR options were not initialized".to_string())?;
        let extracted_result: Result<_, String> = if let Some(precomputed) = precomputed_ocr.take()
        {
            Ok(precomputed)
        } else {
            let on_model = |p: &ModelDownloadProgress| {
                progress.emit_with_pages(
                    idx,
                    total_files,
                    Some(model_download_units(p)),
                    Some(MODEL_PROGRESS_UNITS),
                    file_str,
                    file_name,
                    "model",
                    format_model_download_message(idx, total_files, p),
                );
            };
            let on_page = |done: usize, total: usize| {
                let message = if total_files > 1 {
                    format!(
                        "OCR処理中 ({}/{total_files}件・{done}/{total}ページ): {file_name}",
                        idx + 1
                    )
                } else {
                    format!("OCR処理中 ({done}/{total}ページ): {file_name}")
                };
                progress.emit_with_pages(
                    idx,
                    total_files,
                    Some(done),
                    Some(total),
                    file_str,
                    file_name,
                    "ocr",
                    message,
                );
            };
            super::ocr::extract_with_progress(
                &mut doc,
                &report.output_layout,
                &ocr_options,
                &on_model,
                &on_page,
                ocr_measurement,
            )
        };
        let extracted = match extracted_result {
            Ok(extracted) => extracted,
            Err(msg) => {
                if let Some((key, approx_bytes)) = consumed_cache.take() {
                    speculative.restore_cached(
                        key,
                        SpeculativeResult::with_approx_bytes(
                            doc,
                            report,
                            ocr_result.take().or(precomputed_ocr.take()),
                            approx_bytes,
                        ),
                    );
                }
                return Err(msg);
            }
        };
        ocr_result = Some(extracted);
    }
    // Metadata suggestion (optional). Validation/rename/AI failures restore
    // the consumed speculative result so a retry can reuse it.
    let mut metadata: Option<FileMetadata> = None;
    if let Some(ai_opts) = ai {
        let ai_result: Result<FileMetadata, String> = (|| {
            let provider = parse_gui_ai_provider(&ai_opts.provider)?;
            let pages = metadata_pages(ocr_result.as_ref(), &doc);
            progress.emit_progress(
                idx,
                total_files,
                file_str,
                file_name,
                "ai",
                format!("AI提案を生成中: {file_name}"),
            );
            let openai = if matches!(provider, AiProvider::OpenAiCompat) {
                let sink = network_sink
                    .ok_or_else(|| "AIプロバイダの通信にはアプリ本体が必要です".to_string())?;
                Some(ai::build_openai_request(
                    sink,
                    ai_opts.ai_base_url.clone(),
                    ai_opts.ai_model.clone(),
                    ai_opts.ai_api_key_env.clone(),
                    ai_opts.ai_key_session.clone(),
                    ai_opts.ai_timeout_secs,
                    ai_opts.ai_comm_log.clone(),
                    file_name,
                ))
            } else {
                None
            };
            let request = SuggestionRequest {
                provider,
                heuristic_refine: ai_opts.heuristic_refine,
                openai,
            };
            let suggestion =
                suggest_metadata_for_pages(&pages, &request).map_err(format_gui_error)?;
            let rename_override = ai_opts
                .rename_overrides
                .as_ref()
                .and_then(|m| m.get(file_str))
                .map(String::as_str);
            let action = resolve_batch_name(
                rename_override,
                Some(suggestion.suggested_filename.as_str()),
                ai_opts.apply_rename,
            );
            let (resolved_output, renamed) =
                resolve_output_path(input_path, &default_output, action, used_names, force)
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
            let output_path = resolved_output.to_string_lossy().to_string();
            Ok(FileMetadata {
                suggestion,
                output_path,
                renamed,
            })
        })();
        match ai_result {
            Ok(meta) => metadata = Some(meta),
            Err(msg) => {
                if let Some((key, approx_bytes)) = consumed_cache.take() {
                    speculative.restore_cached(
                        key,
                        SpeculativeResult::with_approx_bytes(
                            doc,
                            report,
                            ocr_result.take().or(precomputed_ocr.take()),
                            approx_bytes,
                        ),
                    );
                }
                return Err(msg);
            }
        }
    }

    let final_output = match metadata.as_ref() {
        Some(meta) if meta.renamed => PathBuf::from(&meta.output_path),
        _ => default_output,
    };
    if let Err(err) = ensure_writable_output(input_path, &final_output, force) {
        if let Some((key, approx_bytes)) = consumed_cache.take() {
            speculative.restore_cached(
                key,
                SpeculativeResult::with_approx_bytes(
                    doc,
                    report,
                    ocr_result.take().or(precomputed_ocr.take()),
                    approx_bytes,
                ),
            );
        }
        return Err(format!("{:#}", format_gui_error(err)));
    }
    progress.emit_progress(
        idx,
        total_files,
        file_str,
        file_name,
        "save",
        format!("出力PDFを保存しています: {file_name}"),
    );
    let sidecar_paths = commit_document_with_sidecar(
        input_path,
        &final_output,
        &mut doc,
        &report,
        ocr_result.as_ref(),
        metadata.as_ref().map(|m| &m.suggestion),
        resolve_text_mode(
            ocr.as_ref().map(|o| o.force_ocr),
            force_ocr_overrides,
            file_str,
        ),
        sidecar_dir.as_deref(),
        force,
    )
    .map_err(|e| format!("{:#}", format_gui_error(e)))?;

    let mut logs = Vec::with_capacity(report.detections.len() + 3);
    logs.push(format!("Direction: {}", report.direction_reason));
    logs.extend(report.detections.iter().map(|d| d.format_log()));
    if let Some(ref ocr) = ocr_result {
        logs.push(format!(
            "OCR: {}行を抽出 (モデル={}, 信頼度しきい値={})",
            ocr.total_lines, ocr.model, ocr.min_score
        ));
    }
    if let Some(ref sidecar) = sidecar_paths {
        logs.push(format!(
            "OCR sidecar: {} , {}",
            sidecar.markdown.display(),
            sidecar.html.display()
        ));
    }

    Ok(FileSuccess {
        output_path: final_output.to_string_lossy().to_string(),
        report,
        metadata,
        logs,
    })
}
