//! GUI AI metadata advisor helpers (OpenAI-compatible request builder and
//! metadata suggestion preview) independent of Tauri's `AppHandle`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use pdfukei::ai::openai_compat::{AiNetworkEvent, NetworkReporter};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::ocr::ModelDownloadProgress;
use pdfukei::pdf_text::extract_document_text;
use pdfukei::pipeline::suggest_metadata_for_pages;
use pdfukei::splitter::split_pdf_bytes;
use serde::Serialize;

use super::ocr::{MODEL_PROGRESS_UNITS, format_model_download_message, model_download_units};
use super::{
    GuiSplitOptions, GuiSuggestOptions, file_name_of, format_gui_error, parse_gui_ai_provider,
    parse_page_overrides,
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
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_openai_request(
    network_sink: &NetworkSink,
    ai_base_url: Option<String>,
    ai_model: Option<String>,
    ai_api_key_env: Option<String>,
    ai_key_session: Option<String>,
    ai_timeout_secs: Option<u64>,
    ai_comm_log: Option<String>,
    file_name: &str,
) -> OpenAiCompatRequest {
    let key_env = ai_api_key_env
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "PDFUKEI_AI_API_KEY".to_string());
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
        base_url: ai_base_url,
        model: ai_model,
        api_key_env: key_env,
        api_key_session: ai_key_session,
        timeout_secs: ai_timeout_secs.unwrap_or(30),
        comm_log: ai_comm_log.map(PathBuf::from),
        file_name: Some(file_name.to_string()),
        reporter,
    }
}

/// Metadata suggestion for one file (no output is written).
///
/// `network_sink` is required only for the OpenAI-compatible backend (live
/// network indicator); heuristic/Apple paths work with `None`, which keeps
/// this helper unit-testable without a Tauri runtime.
pub(crate) fn suggest_metadata_impl(
    progress: &SuggestProgressSink<'_>,
    network_sink: Option<&NetworkSink>,
    path: &str,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    suggest: &GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(ref ocr_opts_gui) = suggest.ocr {
        core_opts.no_split = ocr_opts_gui.no_split;
    }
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
        // OCR measurement report.
        let mut preview_measurement = None;
        let extracted = super::ocr::extract_with_progress(
            &mut doc,
            &report.output_layout,
            &ocr_options,
            &on_model,
            &on_page,
            &mut preview_measurement,
        )?;
        extracted.pages.iter().map(|p| p.full_text()).collect()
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

    let provider = parse_gui_ai_provider(&suggest.provider)?;
    progress(
        true,
        "infer",
        suggest_infer_stage_message(provider).to_string(),
        None,
        None,
    );
    let openai = if matches!(provider, AiProvider::OpenAiCompat) {
        let sink =
            network_sink.ok_or_else(|| "AIプロバイダの通信にはアプリ本体が必要です".to_string())?;
        Some(build_openai_request(
            sink,
            suggest.ai_base_url.clone(),
            suggest.ai_model.clone(),
            suggest.ai_api_key_env.clone(),
            suggest.ai_key_session.clone(),
            suggest.ai_timeout_secs,
            suggest.ai_comm_log.clone(),
            &file_name,
        ))
    } else {
        None
    };
    let request = SuggestionRequest {
        provider,
        heuristic_refine: suggest.heuristic_refine,
        openai,
    };
    let suggestion = suggest_metadata_for_pages(&pages, &request).map_err(format_gui_error)?;
    Ok(suggestion)
}
