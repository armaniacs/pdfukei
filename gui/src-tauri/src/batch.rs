//! GUI batch processing and progress orchestration (Tauri-runtime independent).
//!
//! The Tauri command wrapper only builds progress/network callbacks and runs
//! [`process_batch_impl`] inside `spawn_blocking`. Ordering is preserved:
//! input/option validation -> per-file output/sidecar guard -> speculative cache
//! reuse/restore -> OCR -> AI suggestion/rename -> overwrite check -> atomic
//! PDF/sidecar commit.
//!
//! Cancellation: `process_batch` creates a fresh `Arc<AtomicBool>` per run
//! and `cancel_batch` sets it. The flag is checked before each file, at the
//! split entry, inside `split_pdf_bytes_with_cancel_and_super_res` (page
//! boundaries), inside the cancel-aware OCR extraction, and while joining an
//! in-progress speculative job ([`take_or_join_cancellable`]). A stopped file
//! fails with the pinned `CleanCancelled` wording (`cancelled_message`); a
//! normal cancel runs the usual `Drop` cleanup, so `StagedFile` staged
//! temporaries are removed like on any other error path. SIGINT/SIGKILL and
//! power loss still bypass `Drop` and can leave staged temporaries behind —
//! that remains a known ledger limitation untouched by this flag.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lopdf::Document;
use pdfukei::PdfukeiError;
use pdfukei::ai::MetadataSuggestion;
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::{ModelDownloadProgress, OcrDocumentResult, OcrOptions, SidecarPaths};
use pdfukei::output_policy::{
    RenamedReservation, ensure_writable_output, file_name_of, find_duplicate_input,
    resolve_batch_output_path,
};
use pdfukei::pipeline::{
    RenameAction, commit_document_with_sidecar, metadata_pages, resolve_output_path,
    resolve_rename_decision, suggest_metadata_for_pages,
};
use pdfukei::speculative::{SpeculativeKey, SpeculativeManager, SpeculativeResult};
use pdfukei::splitter::{SplitOptions, SplitReport, split_pdf_bytes_with_cancel_and_super_res};
use serde::Serialize;

use super::ai;
use super::ocr::{
    MODEL_PROGRESS_UNITS, OCR_MODEL_DOWNLOAD_LABEL, SUPER_RES_MODEL_DOWNLOAD_LABEL,
    format_download_message, model_download_units,
};
use super::{
    GuiAiOptions, GuiCleanFileOverrides, GuiOcrOptions, GuiSplitOptions, format_gui_error,
    parse_gui_ai_provider, resolve_gui_split_options,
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

/// Poll interval of the cancellable speculative join ([`take_or_join_cancellable`]).
const CANCEL_POLL_MS: u64 = 50;

/// Per-file error message of the batch stop. This is the only new failure
/// mode this PBI adds: it reuses the pinned `CleanCancelled` wording from
/// `format_gui_error`, so no existing error/log wording changes and the
/// wording stays identical no matter which stage observed the stop.
pub(crate) fn cancelled_message() -> String {
    format_gui_error(PdfukeiError::CleanCancelled)
}

/// Batch progress stage vocabulary. This enum is the single source of truth
/// for the stage values on the wire: [`BatchStage::as_str`] pins the IPC
/// strings, and `gui/tests/batch_stage_boundary.test.mjs` guards that the JS
/// side branches on exactly the same set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchStage {
    /// Per-file work started (split, super-resolution page progress).
    Processing,
    /// OCR page progress.
    Ocr,
    /// Model download progress (OCR or super-resolution).
    Model,
    /// AI metadata suggestion.
    Ai,
    /// Output PDF/sidecar commit.
    Save,
    /// File finished successfully (terminal).
    Done,
    /// File failed (terminal).
    Error,
}

impl BatchStage {
    /// IPC string carried by `ProgressEvent.stage`. These values are part of
    /// the JS contract (`gui/dist/batch_controller.js` branches on them) and
    /// must stay byte-identical to the historical `&'static str` literals.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Processing => "processing",
            Self::Ocr => "ocr",
            Self::Model => "model",
            Self::Ai => "ai",
            Self::Save => "save",
            Self::Done => "done",
            Self::Error => "error",
        }
    }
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
/// Only terminal stages ([`BatchStage::Done`], [`BatchStage::Error`]) may
/// reach `100%`; in-flight stages are capped at `99%` so a single-file job
/// never falsely displays `100%` while pages are still being OCR'd.
pub(crate) fn compute_progress_percent(
    idx: usize,
    total_files: usize,
    stage: BatchStage,
    page_done: Option<usize>,
    page_total: Option<usize>,
) -> u8 {
    if total_files == 0 {
        return 0;
    }
    let (in_file, cap): (f64, u8) = match stage {
        BatchStage::Done | BatchStage::Error => (1.0, 100),
        BatchStage::Ocr | BatchStage::Model | BatchStage::Processing => {
            let frac = match (page_done, page_total) {
                (Some(done), Some(total)) if total > 0 => (done.min(total) as f64) / (total as f64),
                _ => 0.0,
            };
            (frac, 99)
        }
        BatchStage::Ai | BatchStage::Save => (1.0, 99),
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
        stage: BatchStage,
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
        stage: BatchStage,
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
            stage: stage.as_str(),
            message,
        });
    }
}

/// Machine-readable per-page action record for one detection, aligned with
/// the human-readable `FileProcessResult.logs` entry at `log_index`. The GUI
/// colors log lines from `action` (`SplitDecision::action_code()`), so the
/// display wording in `logs` can change without breaking the UI. Added-only
/// field: `logs` stays the display source and keeps its exact wording.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageAction {
    pub(crate) page_number: usize,
    pub(crate) action: &'static str,
    pub(crate) log_index: usize,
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
    pub(crate) page_actions: Vec<PageAction>,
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
            page_actions: Vec::new(),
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
    page_actions: Vec<PageAction>,
}

pub(crate) struct FileMetadata {
    suggestion: MetadataSuggestion,
    output_path: String,
    renamed: bool,
}

/// Record one failed file (validation or processing stage): bump the failure
/// counter, emit the terminal error progress event, and push the matching
/// failed result.
pub(crate) fn record_failure(
    progress: &ProgressEmitter<'_>,
    results: &mut Vec<FileProcessResult>,
    failed: &mut usize,
    idx: usize,
    total_files: usize,
    file_str: String,
    err_msg: String,
) {
    let file_name = file_name_of(Path::new(&file_str));
    *failed += 1;
    progress.emit_progress(
        idx,
        total_files,
        &file_str,
        &file_name,
        BatchStage::Error,
        format!("失敗: {file_name}: {err_msg}"),
    );
    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
}

/// Validate options, process all files in order, and store the latest-batch
/// OCR measurement. Tauri-runtime independent; callers inject progress and
/// network sinks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn process_batch_impl(
    progress: &ProgressEmitter<'_>,
    network_sink: Option<&ai::NetworkSink>,
    speculative: &Arc<SpeculativeManager>,
    cancel: &AtomicBool,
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
    let _ = resolve_gui_split_options(&options, None, None, None)?;
    if let Some(ref ocr_opts) = ocr {
        let _ = ocr_opts.to_core()?;
    }
    if let Some(ref ai_opts) = ai {
        let _ = parse_gui_ai_provider(&ai_opts.ai.provider)?;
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
        // Stop requested before this file started: it is never processed
        // ("未着手のファイルはこれ以上処理されない"). It is recorded through
        // the same CleanCancelled failure mode so every file keeps a result
        // entry and the queue shows why nothing happened.
        if cancel.load(Ordering::Relaxed) {
            record_failure(
                progress,
                &mut results,
                &mut failed,
                idx,
                total_files,
                file_str,
                cancelled_message(),
            );
            continue;
        }
        let input_path = PathBuf::from(&file_str);
        let file_name = file_name_of(&input_path);

        let core_opts = match resolve_gui_split_options(
            &options,
            all_overrides.get(&file_str).cloned(),
            all_clean_overrides.get(&file_str),
            ocr.as_ref().map(|o| o.no_split),
        ) {
            Ok(o) => o,
            Err(err_msg) => {
                record_failure(
                    progress,
                    &mut results,
                    &mut failed,
                    idx,
                    total_files,
                    file_str,
                    err_msg,
                );
                continue;
            }
        };

        // Panic containment: third-party crates may panic on malformed input.
        // A panic becomes a per-file error string and flows into
        // record_failure like any other processing failure.
        let outcome: Result<FileSuccess, String> = match pdfukei::panic_guard::catch_panic(|| {
            process_single_file(SingleFileContext {
                progress,
                network_sink,
                speculative,
                cancel,
                input_path: &input_path,
                file_str: &file_str,
                file_name: &file_name,
                core_opts,
                out_dir: out_dir_path.as_deref(),
                idx,
                total_files,
                ocr: ocr.as_ref(),
                ai: ai.as_ref(),
                force,
                force_ocr_overrides: force_ocr_overrides.as_ref(),
                used_names: &mut used_names,
                ocr_measurement: &mut measurement,
            })
        }) {
            Ok(inner) => inner,
            Err(err) => Err(format_gui_error(err)),
        };
        match outcome {
            Ok(FileSuccess {
                output_path,
                report,
                metadata,
                mut logs,
                page_actions,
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
                progress.emit_progress(
                    idx,
                    total_files,
                    &file_str,
                    &file_name,
                    BatchStage::Done,
                    message,
                );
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
                    page_actions,
                    metadata: metadata.map(|m| m.suggestion),
                });
            }
            Err(err_msg) => {
                record_failure(
                    progress,
                    &mut results,
                    &mut failed,
                    idx,
                    total_files,
                    file_str,
                    err_msg,
                );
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
/// Per-file inputs bundled so [`process_single_file`] and its stage helpers
/// stay readable as the pipeline grows.
pub(crate) struct SingleFileContext<'a> {
    pub(crate) progress: &'a ProgressEmitter<'a>,
    pub(crate) network_sink: Option<&'a ai::NetworkSink>,
    pub(crate) speculative: &'a Arc<SpeculativeManager>,
    /// Batch-scoped stop flag (`process_batch` creates one per run and
    /// `cancel_batch` sets it). Checked at every cooperative seam below.
    pub(crate) cancel: &'a AtomicBool,
    pub(crate) input_path: &'a Path,
    pub(crate) file_str: &'a str,
    pub(crate) file_name: &'a str,
    pub(crate) core_opts: SplitOptions,
    pub(crate) out_dir: Option<&'a Path>,
    pub(crate) idx: usize,
    pub(crate) total_files: usize,
    pub(crate) ocr: Option<&'a GuiOcrOptions>,
    pub(crate) ai: Option<&'a GuiAiOptions>,
    pub(crate) force: bool,
    pub(crate) force_ocr_overrides: Option<&'a BTreeMap<String, bool>>,
    pub(crate) used_names: &'a mut HashSet<String>,
    pub(crate) ocr_measurement: &'a mut Option<OcrMeasurement>,
}

/// Output of the validation/preparation stage.
struct PreparedFile {
    core_opts: SplitOptions,
    local_ocr_options: Option<OcrOptions>,
    default_output: PathBuf,
    sidecar_dir: Option<PathBuf>,
}

/// Output of the speculative-consume / split stage.
struct LoadedSplit {
    doc: Document,
    report: SplitReport,
    precomputed_ocr: Option<OcrDocumentResult>,
    consumed_cache: Option<(SpeculativeKey, usize)>,
}

impl SingleFileContext<'_> {
    /// Validation stage: OCR option conversion, sidecar/default output guards,
    /// and the initial `processing` progress event.
    fn prepare(&mut self) -> Result<PreparedFile, String> {
        let mut core_opts = std::mem::take(&mut self.core_opts);
        let local_ocr_options = match self.ocr {
            Some(ocr_opts_gui) => {
                core_opts.no_split = ocr_opts_gui.no_split;
                Some(ocr_opts_gui.to_core()?)
            }
            None => None,
        };
        let default_output = resolve_batch_output_path(self.input_path, self.out_dir);
        let sidecar_dir = gui_sidecar_output_dir(self.input_path, self.out_dir, self.ocr);
        if let Some(ref dir) = sidecar_dir {
            pdfukei::ocr::sidecar::validate_sidecar_output(self.input_path, dir, self.force)
                .map_err(|e| format!("{:#}", format_gui_error(e)))?;
        }
        // Check the default output guard before consuming a speculative result
        // when no AI rename can change the final destination.
        pre_cache_ensure_writable(
            self.input_path,
            &default_output,
            self.force,
            self.ai.is_some(),
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;

        self.progress.emit_progress(
            self.idx,
            self.total_files,
            self.file_str,
            self.file_name,
            BatchStage::Processing,
            format!(
                "処理中 ({}/{}): {}",
                self.idx + 1,
                self.total_files,
                self.file_name
            ),
        );

        Ok(PreparedFile {
            core_opts,
            local_ocr_options,
            default_output,
            sidecar_dir,
        })
    }

    /// Speculative-cache consumption or in-memory split, preserving the
    /// existing progress callbacks for model downloads and super-resolution.
    fn load_split(&self, prepared: &PreparedFile) -> Result<LoadedSplit, String> {
        // Stop requested: never start split work (the direct-split path below
        // would fail fast on its own entry check, so skip the read too).
        if self.cancel.load(Ordering::Relaxed) {
            return Err(cancelled_message());
        }
        let core_opts = &prepared.core_opts;
        let mut precomputed_ocr = None;
        let mut consumed_cache = None;
        let (doc, report) = match SpeculativeKey::new(
            self.input_path,
            core_opts,
            prepared.local_ocr_options.as_ref(),
        )
        .ok()
        .and_then(|key| {
            take_or_join_cancellable(self.speculative, &key, self.cancel).map(|res| (key, res))
        }) {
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
                let raw = std::fs::read(self.input_path)
                    .map_err(|e| format!("入力ファイルを読み込めませんでした: {e}"))?;
                if core_opts.clean.super_res {
                    let on_sr_model = |p: &ModelDownloadProgress| {
                        self.progress.emit_with_pages(
                            self.idx,
                            self.total_files,
                            Some(model_download_units(p)),
                            Some(MODEL_PROGRESS_UNITS),
                            self.file_str,
                            self.file_name,
                            BatchStage::Model,
                            format_download_message(
                                SUPER_RES_MODEL_DOWNLOAD_LABEL,
                                self.idx,
                                self.total_files,
                                p,
                            ),
                        );
                    };
                    let sr_backend = pdfukei::clean::super_res::resolve_cached_backend(
                        core_opts.clean.super_res_model_dir.as_deref(),
                        Some(&on_sr_model),
                    )
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
                    let on_sr_page = |done: usize, total: usize| {
                        let message = if self.total_files > 1 {
                            format!(
                                "超解像処理中 ({}/{}件・{done}/{total}ページ): {}",
                                self.idx + 1,
                                self.total_files,
                                self.file_name
                            )
                        } else {
                            format!("超解像処理中 ({done}/{total}ページ): {}", self.file_name)
                        };
                        self.progress.emit_with_pages(
                            self.idx,
                            self.total_files,
                            Some(done),
                            Some(total),
                            self.file_str,
                            self.file_name,
                            BatchStage::Processing,
                            message,
                        );
                    };
                    split_pdf_bytes_with_cancel_and_super_res(
                        raw,
                        core_opts,
                        Some(self.cancel),
                        Some(sr_backend.as_ref()),
                        Some(&on_sr_page),
                    )
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?
                } else {
                    split_pdf_bytes_with_cancel_and_super_res(
                        raw,
                        core_opts,
                        Some(self.cancel),
                        None,
                        None,
                    )
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?
                }
            }
        };
        Ok(LoadedSplit {
            doc,
            report,
            precomputed_ocr,
            consumed_cache,
        })
    }

    /// OCR extraction + transparent-text embedding stage.
    fn extract_ocr(
        &mut self,
        prepared: &PreparedFile,
        doc: &mut Document,
        report: &SplitReport,
        precomputed_ocr: &mut Option<OcrDocumentResult>,
    ) -> Result<Option<OcrDocumentResult>, String> {
        if self.ocr.is_none() {
            return Ok(None);
        }
        let ocr_options = prepared
            .local_ocr_options
            .as_ref()
            .cloned()
            .ok_or_else(|| "OCR options were not initialized".to_string())?;
        let extracted_result: Result<OcrDocumentResult, String> =
            if let Some(precomputed) = precomputed_ocr.take() {
                Ok(precomputed)
            } else {
                let idx = self.idx;
                let total_files = self.total_files;
                let file_str = self.file_str;
                let file_name = self.file_name;
                let progress = self.progress;
                let on_model = |p: &ModelDownloadProgress| {
                    progress.emit_with_pages(
                        idx,
                        total_files,
                        Some(model_download_units(p)),
                        Some(MODEL_PROGRESS_UNITS),
                        file_str,
                        file_name,
                        BatchStage::Model,
                        format_download_message(OCR_MODEL_DOWNLOAD_LABEL, idx, total_files, p),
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
                        BatchStage::Ocr,
                        message,
                    );
                };
                super::ocr::extract_with_progress_and_cancel(
                    doc,
                    &report.output_layout,
                    &ocr_options,
                    &on_model,
                    &on_page,
                    self.ocr_measurement,
                    Some(self.cancel),
                )
            };
        extracted_result.map(Some)
    }

    /// AI metadata suggestion / rename stage (optional).
    fn suggest_metadata(
        &mut self,
        prepared: &PreparedFile,
        doc: &Document,
        ocr_result: Option<&OcrDocumentResult>,
    ) -> Result<Option<FileMetadata>, String> {
        let Some(ai_opts) = self.ai else {
            return Ok(None);
        };
        let network_sink = self.network_sink;
        let progress = self.progress;
        let idx = self.idx;
        let total_files = self.total_files;
        let file_str = self.file_str;
        let file_name = self.file_name;
        let input_path = self.input_path;
        let default_output = &prepared.default_output;
        let force = self.force;
        let used_names = &mut *self.used_names;
        let ai_result: Result<FileMetadata, String> = (|| {
            let request = ai::build_suggestion_request(&ai_opts.ai, network_sink, file_name)?;
            let pages = metadata_pages(ocr_result, doc);
            progress.emit_progress(
                idx,
                total_files,
                file_str,
                file_name,
                BatchStage::Ai,
                format!("AI提案を生成中: {file_name}"),
            );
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
                resolve_output_path(input_path, default_output, action, used_names, force)
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
            let output_path = resolved_output.to_string_lossy().to_string();
            Ok(FileMetadata {
                suggestion,
                output_path,
                renamed,
            })
        })();
        ai_result.map(Some)
    }

    /// Save stage: emits the `save` progress event and atomically commits the
    /// PDF and optional OCR sidecars.
    ///
    /// The write is bracketed by a [`RenamedReservation`] with the same shape
    /// as the CLI batch (src/main.rs): the reservation is committed only after
    /// a successful save and released on drop otherwise, so a failed write —
    /// or a panic unwinding through the batch containment — never leaves a
    /// ghost rename that forces a needless `_2` suffix onto later
    /// same-suggestion files.
    fn commit(
        &mut self,
        prepared: &PreparedFile,
        final_output: &Path,
        doc: &mut Document,
        report: &SplitReport,
        ocr_result: Option<&OcrDocumentResult>,
        metadata: Option<&FileMetadata>,
    ) -> Result<Option<SidecarPaths>, String> {
        self.progress.emit_progress(
            self.idx,
            self.total_files,
            self.file_str,
            self.file_name,
            BatchStage::Save,
            format!("出力PDFを保存しています: {}", self.file_name),
        );
        let reservation = RenamedReservation::acquire(
            metadata.is_some_and(|m| m.renamed),
            final_output,
            self.used_names,
        );
        let outcome = commit_document_with_sidecar(
            self.input_path,
            final_output,
            doc,
            report,
            ocr_result,
            metadata.map(|m| &m.suggestion),
            resolve_text_mode(
                self.ocr.map(|o| o.force_ocr),
                self.force_ocr_overrides,
                self.file_str,
            ),
            prepared.sidecar_dir.as_deref(),
            self.force,
        );
        match outcome {
            Ok(paths) => {
                // The file exists under this name now: keep the reservation.
                reservation.commit();
                Ok(paths)
            }
            Err(err) => {
                // The write never happened: release the name so later files
                // in the batch are not haunted by a ghost `_2` suffix.
                drop(reservation);
                Err(format!("{:#}", format_gui_error(err)))
            }
        }
    }
}

/// [`SpeculativeManager::take_or_join`] with a batch-stop escape hatch.
///
/// The core `take_or_join` waits without a timeout for an in-progress job
/// (`wait_outcome`, src/speculative.rs), so a batch joining a heavy job could
/// only be stopped by killing the app. The join therefore runs on a detached
/// helper thread (one thread per call; its JoinHandle is intentionally not
/// kept — the helper exits as soon as the job finishes and never blocks the
/// batch loop) while this thread polls the batch cancel flag with
/// `recv_timeout`. On cancel the joined job is cancelled through the manager
/// so it winds down at its next page boundary instead of running to
/// completion. Returns `None` when stopped (routes the file into the
/// direct-split path that fails fast on the same flag) or when the helper
/// dropped its sender without delivering a result (`Disconnected`, e.g. a
/// panicking helper) — the latter is NOT a stop request: with the flag clear
/// the caller simply falls back to the direct split path, same as the
/// no-cache case.
pub(crate) fn take_or_join_cancellable(
    speculative: &Arc<SpeculativeManager>,
    key: &SpeculativeKey,
    cancel: &AtomicBool,
) -> Option<Result<SpeculativeResult, PdfukeiError>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let manager_for_helper = Arc::clone(speculative);
    let key_for_helper = key.clone();
    let helper = std::thread::Builder::new()
        .name("pdfukei-batch-join".to_string())
        .spawn(move || {
            let _ = tx.send(manager_for_helper.take_or_join(&key_for_helper));
        });
    let Ok(_helper) = helper else {
        // Degraded fallback (thread spawn failed): wait inline like before
        // this PBI; the batch flag is then only observed after the join.
        return speculative.take_or_join(key);
    };
    match wait_join_channel(&rx, cancel) {
        WaitJoinOutcome::Joined(joined) => joined,
        WaitJoinOutcome::Stopped => {
            // Stop the joined job too: the user asked the batch to stop, so
            // the background job must not keep burning CPU. (If the job had
            // already finished, this also drops its fresh cache entry —
            // acceptable on an explicit stop.)
            speculative.cancel(key);
            None
        }
        WaitJoinOutcome::StoppedWith(joined) => {
            // Stop landed while the joined result arrived: put the result back
            // so a retry can reuse it, then honour the stop. (The job has
            // finished here, so there is nothing left to cancel — and
            // `cancel` would drop the entry we just restored.)
            if let Some(Ok(result)) = joined {
                speculative.restore_cached(key.clone(), result);
            }
            None
        }
        WaitJoinOutcome::HelperDisconnected => {
            // The helper thread unwound without sending (e.g. a panic in the
            // speculative join). No stop was requested; fall back to the
            // direct split path silently, matching the no-cache behavior.
            None
        }
    }
}

/// Outcome of [`wait_join_channel`]: a delivered join result, a stop
/// observation (before a result or racing with its arrival), or a helper
/// whose sender was dropped without delivering (`Disconnected`).
pub(crate) enum WaitJoinOutcome {
    Joined(Option<Result<SpeculativeResult, PdfukeiError>>),
    Stopped,
    StoppedWith(Option<Result<SpeculativeResult, PdfukeiError>>),
    HelperDisconnected,
}

/// Poll one cancellable speculative-join channel every [`CANCEL_POLL_MS`]
/// while checking the batch stop flag. Kept separate from
/// [`take_or_join_cancellable`] so the stop/result/disconnect outcomes are
/// directly unit-testable.
pub(crate) fn wait_join_channel(
    rx: &std::sync::mpsc::Receiver<Option<Result<SpeculativeResult, PdfukeiError>>>,
    cancel: &AtomicBool,
) -> WaitJoinOutcome {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return WaitJoinOutcome::Stopped;
        }
        match rx.recv_timeout(Duration::from_millis(CANCEL_POLL_MS)) {
            Ok(joined) => {
                if cancel.load(Ordering::Relaxed) {
                    return WaitJoinOutcome::StoppedWith(joined);
                }
                return WaitJoinOutcome::Joined(joined);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return WaitJoinOutcome::HelperDisconnected;
            }
        }
    }
}

/// Restore a consumed speculative result on a post-split failure so a retry
/// can reuse it. Preserves `ocr_result.take().or(precomputed_ocr.take())`
/// precedence and the original `approx_bytes`.
pub(crate) fn restore_consumed_cache(
    speculative: &SpeculativeManager,
    consumed_cache: &mut Option<(SpeculativeKey, usize)>,
    doc: Document,
    report: SplitReport,
    ocr_result: &mut Option<OcrDocumentResult>,
    precomputed_ocr: &mut Option<OcrDocumentResult>,
) {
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
}

/// Human-readable log lines plus the structured page-action records for the
/// GUI. `lines` is display-only wording; `page_actions` is the machine-
/// readable coloring source (`logs[page_actions[i].log_index]` is the line
/// for that page, so the GUI never re-parses display text).
struct BuiltLogs {
    lines: Vec<String>,
    page_actions: Vec<PageAction>,
}

fn build_logs(
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    sidecar_paths: Option<&SidecarPaths>,
) -> BuiltLogs {
    let mut lines = Vec::with_capacity(report.detections.len() + 3);
    let mut page_actions = Vec::with_capacity(report.detections.len());
    lines.push(format!("Direction: {}", report.direction_reason));
    for d in &report.detections {
        page_actions.push(PageAction {
            page_number: d.page_number,
            action: d.decision.action_code(),
            log_index: lines.len(),
        });
        lines.push(d.format_log());
    }
    if let Some(ocr) = ocr_result {
        lines.push(format!(
            "OCR: {}行を抽出 (モデル={}, 信頼度しきい値={})",
            ocr.total_lines, ocr.model, ocr.min_score
        ));
    }
    if let Some(sidecar) = sidecar_paths {
        lines.push(format!(
            "OCR sidecar: {} , {}",
            sidecar.markdown.display(),
            sidecar.html.display()
        ));
    }
    BuiltLogs {
        lines,
        page_actions,
    }
}

pub(crate) fn process_single_file(mut ctx: SingleFileContext<'_>) -> Result<FileSuccess, String> {
    let prepared = ctx.prepare()?;
    let LoadedSplit {
        mut doc,
        report,
        mut precomputed_ocr,
        mut consumed_cache,
    } = ctx.load_split(&prepared)?;

    let mut ocr_result: Option<OcrDocumentResult> = None;
    match ctx.extract_ocr(&prepared, &mut doc, &report, &mut precomputed_ocr) {
        Ok(extracted) => ocr_result = extracted,
        Err(msg) => {
            restore_consumed_cache(
                ctx.speculative,
                &mut consumed_cache,
                doc,
                report,
                &mut ocr_result,
                &mut precomputed_ocr,
            );
            return Err(msg);
        }
    }

    let metadata = match ctx.suggest_metadata(&prepared, &doc, ocr_result.as_ref()) {
        Ok(meta) => meta,
        Err(msg) => {
            restore_consumed_cache(
                ctx.speculative,
                &mut consumed_cache,
                doc,
                report,
                &mut ocr_result,
                &mut precomputed_ocr,
            );
            return Err(msg);
        }
    };

    let final_output = match metadata.as_ref() {
        Some(meta) if meta.renamed => PathBuf::from(&meta.output_path),
        _ => prepared.default_output.clone(),
    };
    if let Err(err) = ensure_writable_output(ctx.input_path, &final_output, ctx.force) {
        restore_consumed_cache(
            ctx.speculative,
            &mut consumed_cache,
            doc,
            report,
            &mut ocr_result,
            &mut precomputed_ocr,
        );
        return Err(format!("{:#}", format_gui_error(err)));
    }

    let sidecar_paths = match ctx.commit(
        &prepared,
        &final_output,
        &mut doc,
        &report,
        ocr_result.as_ref(),
        metadata.as_ref(),
    ) {
        Ok(paths) => paths,
        Err(msg) => {
            restore_consumed_cache(
                ctx.speculative,
                &mut consumed_cache,
                doc,
                report,
                &mut ocr_result,
                &mut precomputed_ocr,
            );
            return Err(msg);
        }
    };
    let built_logs = build_logs(&report, ocr_result.as_ref(), sidecar_paths.as_ref());

    Ok(FileSuccess {
        output_path: final_output.to_string_lossy().to_string(),
        report,
        metadata,
        logs: built_logs.lines,
        page_actions: built_logs.page_actions,
    })
}
