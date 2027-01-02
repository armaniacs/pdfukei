//! GUI OCR extraction helpers and model-download progress formatting.
//!
//! These helpers are independent of Tauri: callers inject model/page progress
//! sinks and the shared OCR measurement slot.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use lopdf::Document;
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::{
    ModelDownloadProgress, OcrBackend, OcrDocumentResult, OcrOptions, RebuildingOcrBackend,
    build_backend_with_progress, extract_ocr_on_selected_pages_with_progress_and_cancel,
    extract_ocr_on_split_document_with_progress_and_cancel,
};
use pdfukei::splitter::OutputPageLayout;

use super::format_gui_error;

/// Denominator of the `page_done`/`page_total` pair that encodes model download progress.
pub(crate) const MODEL_PROGRESS_UNITS: usize = 1000;

/// Overall model download fraction over all pinned files, as `0..=MODEL_PROGRESS_UNITS`.
pub(crate) fn model_download_units(p: &ModelDownloadProgress) -> usize {
    let within_file = match p.bytes_total {
        Some(total) if total > 0 => (p.bytes_done as f64 / total as f64).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let fraction = if p.file_count == 0 {
        0.0
    } else {
        ((p.file_index as f64 + within_file) / p.file_count as f64).clamp(0.0, 1.0)
    };
    (fraction * MODEL_PROGRESS_UNITS as f64).round() as usize
}

pub(crate) const OCR_MODEL_DOWNLOAD_LABEL: &str = "OCRモデルを取得中";
pub(crate) const SUPER_RES_MODEL_DOWNLOAD_LABEL: &str = "超解像モデルを取得中";

/// Single formatter for model-download progress messages (OCR and super-resolution).
/// Only the label differs; the layout must stay identical for every label.
pub(crate) fn format_download_message(
    label: &str,
    idx: usize,
    total_files: usize,
    p: &ModelDownloadProgress,
) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mut detail = format!("{}/{}ファイル", p.file_index + 1, p.file_count);
    if let Some(total) = p.bytes_total {
        detail.push_str(&format!(
            "・{:.1}/{:.1} MB",
            p.bytes_done as f64 / MIB,
            total as f64 / MIB
        ));
    }
    if total_files > 1 {
        format!(
            "{label} ({}/{total_files}件・{detail}): {}",
            idx + 1,
            p.file_name
        )
    } else {
        format!("{label} ({detail}): {}", p.file_name)
    }
}

/// OCR-labelled wrapper for callers that only need the OCR message.
pub(crate) fn format_model_download_message(
    idx: usize,
    total_files: usize,
    p: &ModelDownloadProgress,
) -> String {
    format_download_message(OCR_MODEL_DOWNLOAD_LABEL, idx, total_files, p)
}

/// Build the OCR backend with model-download progress and extract OCR text only
/// for the 0-based `selected_indices` within `output_layout`.
///
/// Used by metadata-suggestion previews, which write no PDF and discard middle
/// pages beyond [`pdfukei::ai::heuristic::sampled_page_indices`].
/// Placed above [`extract_with_progress_and_cancel`] so the source-order
/// measurement-window guard stays anchored on the batch wrapper.
pub(crate) fn extract_selected_pages_with_progress(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    selected_indices: &[usize],
    ocr_options: &OcrOptions,
    on_model: &dyn Fn(&ModelDownloadProgress),
    on_page: &dyn Fn(usize, usize),
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<OcrDocumentResult, String> {
    let mut backend =
        build_backend_with_progress(ocr_options, Some(on_model)).map_err(format_gui_error)?;
    let started = Instant::now();
    let result = extract_ocr_on_selected_pages_with_progress_and_cancel(
        doc,
        output_layout,
        selected_indices,
        ocr_options,
        &mut *backend,
        Some(on_page),
        None,
    )
    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    OcrMeasurement::accumulate(ocr_measurement, &result, started.elapsed());
    Ok(result)
}

type RebuildFn = Box<dyn FnMut() -> anyhow::Result<Box<dyn OcrBackend>>>;

/// Batch-scoped OCR backend holder reusing one warmed-up backend across files
/// in a single batch run and dropping it automatically when the batch ends.
///
/// Wraps the backend in [`RebuildingOcrBackend`] so a contained panic unwinding
/// through inference drops the tainted instance and lazily rebuilds from local
/// model files only (never re-downloading) before the next file.
pub(crate) struct GuiBatchOcrSession {
    backend: Option<RebuildingOcrBackend<RebuildFn>>,
}

impl GuiBatchOcrSession {
    pub(crate) fn new() -> Self {
        Self { backend: None }
    }

    /// Lazily build (on first use) and run OCR over every output page with
    /// cooperative cancellation: `cancel`, when set, flows into the core OCR
    /// page-boundary checks (rendering and per-page inference) so batch
    /// processing stops at the next page boundary.
    ///
    /// Measurement accumulation matches the shared `extract_ocr_after_split`
    /// core exactly (success-only, same elapsed window starting after the
    /// backend is built).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_with_progress_and_cancel(
        &mut self,
        doc: &mut Document,
        output_layout: &[OutputPageLayout],
        ocr_options: &OcrOptions,
        on_model: &dyn Fn(&ModelDownloadProgress),
        on_page: &dyn Fn(usize, usize),
        ocr_measurement: &mut Option<OcrMeasurement>,
        cancel: Option<&AtomicBool>,
    ) -> Result<OcrDocumentResult, String> {
        if self.backend.is_none() {
            let initial = build_backend_with_progress(ocr_options, Some(on_model))
                .map_err(format_gui_error)?;
            let rebuild_opts = ocr_options.clone();
            self.backend = Some(RebuildingOcrBackend::new(
                initial,
                Box::new(move || {
                    pdfukei::ocr::engine::build_local_backend(&rebuild_opts)
                        .map_err(anyhow::Error::from)
                }),
            ));
        }
        let backend = self
            .backend
            .as_mut()
            .expect("OCR session backend initialized before use");
        extract_with_backend_and_cancel(
            doc,
            output_layout,
            ocr_options,
            backend,
            on_page,
            ocr_measurement,
            cancel,
        )
    }

    #[cfg(test)]
    pub(crate) fn is_initialized(&self) -> bool {
        self.backend.is_some()
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_with_factories(
        &mut self,
        doc: &mut Document,
        output_layout: &[OutputPageLayout],
        ocr_options: &OcrOptions,
        on_page: &dyn Fn(usize, usize),
        ocr_measurement: &mut Option<OcrMeasurement>,
        cancel: Option<&AtomicBool>,
        build_initial: impl FnOnce() -> Result<Box<dyn OcrBackend>, String>,
        rebuild: impl FnMut() -> anyhow::Result<Box<dyn OcrBackend>> + 'static,
    ) -> Result<OcrDocumentResult, String> {
        if self.backend.is_none() {
            let initial = build_initial()?;
            self.backend = Some(RebuildingOcrBackend::new(initial, Box::new(rebuild)));
        }
        let backend = self
            .backend
            .as_mut()
            .expect("OCR session backend initialized before use");
        extract_with_backend_and_cancel(
            doc,
            output_layout,
            ocr_options,
            backend,
            on_page,
            ocr_measurement,
            cancel,
        )
    }
}

/// Run OCR using an already-constructed backend and accumulate elapsed time
/// strictly after backend initialization.
///
/// Placed below [`GuiBatchOcrSession::extract_with_progress_and_cancel`] so the
/// source-order measurement-window guard matches
/// `build_backend_with_progress` -> `Instant::now()` -> `accumulate`.
pub(crate) fn extract_with_backend_and_cancel<B: OcrBackend + ?Sized>(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut B,
    on_page: &dyn Fn(usize, usize),
    ocr_measurement: &mut Option<OcrMeasurement>,
    cancel: Option<&AtomicBool>,
) -> Result<OcrDocumentResult, String> {
    // The elapsed window starts after the backend is built so model download
    // and initialization are not counted as OCR time (matching
    // pipeline::extract_ocr_after_split, which starts its timer after the
    // caller has constructed the backend).
    let started = Instant::now();
    let result = extract_ocr_on_split_document_with_progress_and_cancel(
        doc,
        output_layout,
        ocr_options,
        backend,
        Some(on_page),
        cancel,
    )
    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    OcrMeasurement::accumulate(ocr_measurement, &result, started.elapsed());
    Ok(result)
}
