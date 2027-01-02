//! GUI AI metadata advisor helpers (OpenAI-compatible request builder and
//! metadata suggestion preview) independent of Tauri's `AppHandle`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use pdfukei::ai::openai_compat::{
    AiNetworkEvent, DEFAULT_API_KEY_ENV, DEFAULT_TIMEOUT_SECS, NetworkReporter,
};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::ocr::ModelDownloadProgress;
use pdfukei::pdf_text::extract_document_text;
use pdfukei::pipeline::suggest_metadata_for_pages;
use pdfukei::splitter::split_pdf_bytes;
use serde::Serialize;

use super::ocr::{MODEL_PROGRESS_UNITS, format_model_download_message, model_download_units};
use super::{
    GuiAiRequestOptions, GuiCleanFileOverrides, GuiSplitOptions, GuiSuggestOptions, file_name_of,
    format_gui_error, parse_gui_ai_provider, resolve_gui_split_options,
};

/// Live AI-network indicator event (`pdfukei://ai-network-status`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AiNetworkStatusEvent {
    pub(crate) active: bool,
    pub(crate) host: String,
    pub(crate) model: String,
    pub(crate) status: Option<u16>,
}

/// Callback injected by the Tauri adapter to emit network-status events.
pub(crate) type NetworkSink = Arc<dyn Fn(AiNetworkStatusEvent) + Send + Sync>;

/// Callback for suggestion progress updates
/// `(active, stage, message, page_done, page_total)`.
pub(crate) type SuggestProgressSink<'a> =
    dyn Fn(bool, &'static str, String, Option<usize>, Option<usize>) + 'a;

pub(crate) fn suggest_infer_stage_message(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::Auto => "AI（オンデバイス）で提案を生成しています…",
        AiProvider::Apple => "Apple Intelligenceで提案を生成しています…",
        AiProvider::OpenAiCompat => "AI（OpenAI互換）で提案を生成しています…",
        AiProvider::Heuristic => "ルールベースで提案を生成しています…",
    }
}

/// Build the user-selected OpenAI-compatible advisor for GUI-initiated runs.
///
/// The API key comes from the session-memory input when non-empty, otherwise
/// from the named environment variable. It is never written to disk.
pub(crate) fn build_openai_request(
    network_sink: &NetworkSink,
    ai: &GuiAiRequestOptions,
    file_name: &str,
) -> OpenAiCompatRequest {
    let key_env = ai
        .ai_api_key_env
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API_KEY_ENV.to_string());
    let sink = Arc::clone(network_sink);
    let last: Arc<std::sync::Mutex<(String, String)>> =
        Arc::new(std::sync::Mutex::new((String::new(), String::new())));
    let reporter: NetworkReporter = Arc::new(move |event| {
        let (active, host, model, status) = match &event {
            AiNetworkEvent::Started { host, model, .. } => {
                *last.lock().unwrap_or_else(|e| e.into_inner()) = (host.clone(), model.clone());
                (true, host.clone(), model.clone(), None)
            }
            AiNetworkEvent::Finished { status_code, .. } => {
                let (host, model) = last.lock().unwrap_or_else(|e| e.into_inner()).clone();
                (false, host, model, *status_code)
            }
        };
        sink(AiNetworkStatusEvent {
            active,
            host,
            model,
            status,
        });
    });
    OpenAiCompatRequest {
        base_url: ai.ai_base_url.clone(),
        model: ai.ai_model.clone(),
        api_key_env: key_env,
        api_key_session: ai.ai_key_session.clone(),
        timeout_secs: ai.ai_timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS),
        comm_log: ai.ai_comm_log.clone().map(PathBuf::from),
        file_name: Some(file_name.to_string()),
        reporter,
    }
}

/// Single GUI AI request boundary shared by single-file suggestions and batch
/// processing: resolves the provider and builds the OpenAI-compatible request
/// only when needed, producing the same `SuggestionRequest` for the same input.
pub(crate) fn build_suggestion_request(
    ai: &GuiAiRequestOptions,
    network_sink: Option<&NetworkSink>,
    file_name: &str,
) -> Result<SuggestionRequest, String> {
    let provider = parse_gui_ai_provider(&ai.provider)?;
    let openai = if matches!(provider, AiProvider::OpenAiCompat) {
        let sink =
            network_sink.ok_or_else(|| "AIプロバイダの通信にはアプリ本体が必要です".to_string())?;
        Some(build_openai_request(sink, ai, file_name))
    } else {
        None
    };
    Ok(SuggestionRequest {
        provider,
        heuristic_refine: ai.heuristic_refine,
        openai,
    })
}

/// Metadata suggestion for one file (no output is written).
///
/// `network_sink` is required only for the OpenAI-compatible backend (live
/// network indicator); heuristic/Apple paths work with `None`, which keeps
/// this helper unit-testable without a Tauri runtime.
#[allow(clippy::too_many_arguments)]
pub(crate) fn suggest_metadata_impl(
    progress: &SuggestProgressSink<'_>,
    network_sink: Option<&NetworkSink>,
    path: &str,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    suggest: &GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    let no_split_from_ocr = suggest.ocr.as_ref().map(|o| o.no_split);
    let core_opts = resolve_gui_split_options(
        &options,
        page_overrides,
        clean_overrides.as_ref(),
        no_split_from_ocr,
    )?;
    let input_path = PathBuf::from(path);
    let file_name = file_name_of(&input_path);
    progress(
        true,
        "prepare",
        format!("PDFを解析しています: {file_name}"),
        None,
        None,
    );
    let raw = std::fs::read(&input_path)
        .map_err(|e| format!("入力ファイルを読み込めませんでした: {e}"))?;
    let (mut doc, report) =
        split_pdf_bytes(raw, &core_opts).map_err(|e| format!("{:#}", format_gui_error(e)))?;

    let pages: Vec<String> = if let Some(ref ocr_opts_gui) = suggest.ocr {
        let ocr_options = ocr_opts_gui.to_core()?;
        progress(
            true,
            "ocr_model",
            format!(
                "OCRモデル（{} / {}）を準備しています…",
                ocr_opts_gui.engine,
                ocr_opts_gui.model.as_deref().unwrap_or("既定")
            ),
            None,
            None,
        );
        let on_model = |p: &ModelDownloadProgress| {
            progress(
                true,
                "ocr_model",
                format_model_download_message(0, 1, p),
                Some(model_download_units(p)),
                Some(MODEL_PROGRESS_UNITS),
            );
        };
        let on_page = |done: usize, total: usize| {
            progress(
                true,
                "ocr",
                format!("OCRでテキストを抽出しています… ({done}/{total}ページ)"),
                Some(done),
                Some(total),
            );
        };
        // A preview writes no PDF and must not affect the latest-batch
        // OCR measurement report. Sample only the pages metadata context uses.
        let mut preview_measurement = None;
        let selected = pdfukei::ai::heuristic::sampled_page_indices(report.output_layout.len());
        let extracted = super::ocr::extract_selected_pages_with_progress(
            &mut doc,
            &report.output_layout,
            &selected,
            &ocr_options,
            &on_model,
            &on_page,
            &mut preview_measurement,
        )?;
        let mut pages = vec![String::new(); report.output_layout.len()];
        for (&page_idx, page) in selected.iter().zip(&extracted.pages) {
            pages[page_idx] = page.full_text();
        }
        pages
    } else {
        progress(
            true,
            "extract_text",
            "PDF内の埋め込みテキストを抽出しています…".to_string(),
            None,
            None,
        );
        extract_document_text(&doc)
    };

    let request = build_suggestion_request(&suggest.ai, network_sink, &file_name)?;
    progress(
        true,
        "infer",
        suggest_infer_stage_message(request.provider).to_string(),
        None,
        None,
    );
    let suggestion = suggest_metadata_for_pages(&pages, &request).map_err(format_gui_error)?;
    Ok(suggestion)
}
