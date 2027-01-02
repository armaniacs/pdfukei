//! AI-assisted metadata suggestions (filename, category, summary).
//!
//! [`MetadataAdvisor`] abstracts the suggestion backend. The built-in
//! [`heuristic::HeuristicAdvisor`] works everywhere with zero network access;
//! [`apple::AppleAdvisor`] uses on-device Apple Intelligence when the binary
//! was built with the `pdfukei_apple_intelligence` cfg (see `build.rs`) and
//! the OS supports it. [`suggest_with_fallback`] implements the `auto`
//! policy: Apple first, heuristic fallback with a recorded reason.

pub mod apple;
mod comm_log;
pub mod heuristic;
pub mod openai_compat;

use std::path::PathBuf;

use apple::AppleAdvisor;
use heuristic::HeuristicAdvisor;
pub use heuristic::refine_with_heuristic;
use openai_compat::{NetworkReporter, OpenAiCompatAdvisor, OpenAiCompatConfig};
use serde::Serialize;

use crate::{PdfukeiError, Result};

/// Shared error message when `openai-compat` is selected without endpoint
/// configuration.
const OPENAI_COMPAT_ENDPOINT_ERROR: &str = "openai-compat requires endpoint configuration";

fn openai_compat_endpoint_error() -> PdfukeiError {
    PdfukeiError::AiMetadata(OPENAI_COMPAT_ENDPOINT_ERROR.to_string())
}

/// Metadata proposal for one document.
///
/// Serializes as camelCase for the GUI contract; [`Self::to_json`] exposes
/// the documented snake_case CLI contract from the same field list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSuggestion {
    /// Filesystem-safe base name (no extension, no separators).
    pub suggested_filename: String,
    /// One of the 12 shared categories in [`heuristic::CATEGORIES`].
    pub category: String,
    /// One-sentence summary (Japanese, max 200 chars).
    pub summary: String,
    /// Backend that produced this suggestion (`apple`, `openai-compat`, or `heuristic`).
    pub provider_used: String,
    /// Why the heuristic was used instead of Apple Intelligence, if applicable.
    pub fallback_reason: Option<String>,
}

impl MetadataSuggestion {
    /// Minimal JSON contract for `--suggest-metadata --format json`.
    pub fn to_json(&self) -> serde_json::Value {
        crate::json_contract::snake_case_keys(
            serde_json::to_value(self).expect("MetadataSuggestion is serializable"),
        )
    }
}

/// Pluggable metadata backend.
pub trait MetadataAdvisor {
    /// Backend id reported as `provider_used` (`apple`, `openai-compat`, or `heuristic`).
    fn provider_name(&self) -> &'static str;
    /// Propose metadata for the sampled document `context`.
    fn suggest(&self, context: &str) -> Result<MetadataSuggestion>;
}

/// OpenAI-compatible endpoint settings for [`SuggestionRequest`].
pub struct OpenAiCompatRequest {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key_env: String,
    /// Session-memory key (GUI only); takes precedence when non-empty.
    pub api_key_session: Option<String>,
    pub timeout_secs: u64,
    pub comm_log: Option<PathBuf>,
    pub file_name: Option<String>,
    pub reporter: NetworkReporter,
}

/// Frontend-independent request to produce one metadata suggestion.
pub struct SuggestionRequest {
    pub provider: AiProvider,
    pub heuristic_refine: bool,
    /// Required when `provider` is [`AiProvider::OpenAiCompat`].
    pub openai: Option<OpenAiCompatRequest>,
}

/// Build the sampled context used for metadata suggestion from page texts.
pub fn metadata_context(pages: &[String]) -> String {
    let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
    heuristic::sample_context(&refs)
}

const APPLE_UNAVAILABLE_NOT_COMPILED: &str =
    "apple_unavailable: [not_compiled] backend not available on this system";

/// Resolve a metadata suggestion directly from per-page texts.
///
/// On-device Apple Intelligence receives [`heuristic::sample_apple_context`]
/// directly so low-signal noise lines are distilled before truncation instead
/// of double-truncating [`metadata_context`]. Heuristic, OpenAI-compatible,
/// fallback, and post-refinement paths continue to use [`metadata_context`].
pub fn suggest_for_pages(
    pages: &[String],
    request: &SuggestionRequest,
) -> Result<MetadataSuggestion> {
    suggest_for_pages_using(pages, request, &AppleAdvisor)
}

/// Like [`suggest_for_pages`] with an injectable Apple provider seam.
pub(crate) fn suggest_for_pages_using(
    pages: &[String],
    request: &SuggestionRequest,
    apple: &dyn AppleProvider,
) -> Result<MetadataSuggestion> {
    let full_context = metadata_context(pages);
    let suggestion = match request.provider {
        AiProvider::Apple => {
            let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
            let apple_context = heuristic::sample_apple_context(&refs);
            apple.suggest(&apple_context)?
        }
        AiProvider::Auto => {
            if apple.is_available() {
                let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
                let apple_context = heuristic::sample_apple_context(&refs);
                match apple.suggest(&apple_context) {
                    Ok(mut suggestion) => {
                        suggestion.provider_used = apple.provider_name().to_string();
                        suggestion.fallback_reason = None;
                        suggestion
                    }
                    Err(err) => heuristic_fallback(
                        &full_context,
                        &HeuristicAdvisor,
                        format_apple_fallback_reason(&err),
                    ),
                }
            } else {
                heuristic_fallback(
                    &full_context,
                    &HeuristicAdvisor,
                    APPLE_UNAVAILABLE_NOT_COMPILED.to_string(),
                )
            }
        }
        AiProvider::Heuristic | AiProvider::OpenAiCompat => {
            return suggest_for_request(&full_context, request);
        }
    };
    Ok(apply_heuristic_refine(
        suggestion,
        &full_context,
        request.heuristic_refine,
    ))
}

/// Resolve a metadata suggestion with the shared provider policy.
///
/// This is the single place where provider dispatch, OpenAI-compatible
/// configuration, and heuristic post-processing are wired together so the
/// CLI and GUI cannot drift.
pub fn suggest_for_request(
    context: &str,
    request: &SuggestionRequest,
) -> Result<MetadataSuggestion> {
    match request.provider {
        AiProvider::OpenAiCompat => {
            let req = request
                .openai
                .as_ref()
                .ok_or_else(openai_compat_endpoint_error)?;
            let config = match req.api_key_session.clone().filter(|key| !key.is_empty()) {
                Some(key) => OpenAiCompatConfig::resolve_with_key(
                    req.base_url.clone(),
                    req.model.clone(),
                    &key,
                    req.timeout_secs,
                    req.comm_log.clone(),
                )?,
                None => OpenAiCompatConfig::resolve(
                    req.base_url.clone(),
                    req.model.clone(),
                    &req.api_key_env,
                    req.timeout_secs,
                    req.comm_log.clone(),
                )?,
            };
            let advisor =
                OpenAiCompatAdvisor::new(config, req.file_name.clone(), req.reporter.clone());
            let suggestion = advisor.suggest(context)?;
            Ok(apply_heuristic_refine(
                suggestion,
                context,
                request.heuristic_refine,
            ))
        }
        other => suggest_for_provider_with_options(other, context, request.heuristic_refine),
    }
}

/// Backend selector for [`suggest_for_provider`], mirroring `--ai-provider`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiProvider {
    /// Apple Intelligence when available, otherwise the heuristic engine.
    #[default]
    Auto,
    /// Apple Intelligence only (fails when unavailable — no silent fallback).
    Apple,
    /// Explicit user-selected OpenAI-compatible endpoint (AC: the only
    /// provider that performs network I/O, and only on explicit selection).
    OpenAiCompat,
    /// Rule-based engine only (zero network, all platforms).
    Heuristic,
}

/// Suggest metadata with an explicit backend.
///
/// `Auto` tries Apple Intelligence first and records a fallback reason when
/// the heuristic is used instead. `Apple` propagates unavailability as an
/// error: an explicit choice must not silently degrade. `OpenAiCompat`
/// requires endpoint configuration and is routed by the caller
/// (`resolve_openai_suggestion`); reaching it here is an internal error.
pub fn suggest_for_provider(provider: AiProvider, context: &str) -> Result<MetadataSuggestion> {
    suggest_for_provider_with_options(provider, context, true)
}

/// On-device Apple provider seam used by provider resolution.
///
/// [`AppleAdvisor`] is the production implementation (including its OS
/// bridge); tests can inject availability and suggestion behavior by
/// implementing this trait together with [`MetadataAdvisor`], without touching
/// the real FoundationModels service.
pub trait AppleProvider: MetadataAdvisor {
    /// Whether the on-device Apple provider can be attempted now.
    fn is_available(&self) -> bool;
}

impl AppleProvider for AppleAdvisor {
    fn is_available(&self) -> bool {
        AppleAdvisor::is_available()
    }
}

/// Suggest metadata with an explicit backend and optional heuristic refinement.
///
/// When `heuristic_refine` is `true` (default), non-heuristic provider outputs
/// (`apple` / `auto` resolving to `apple`) are passed through
/// [`refine_with_heuristic`] to normalize kanji-numeral Japanese eras,
/// complement missing cover dates/fiscal years, and rescue placeholder names.
pub fn suggest_for_provider_with_options(
    provider: AiProvider,
    context: &str,
    heuristic_refine: bool,
) -> Result<MetadataSuggestion> {
    suggest_for_provider_with_options_using(provider, context, heuristic_refine, &AppleAdvisor)
}

/// Like [`suggest_for_provider_with_options`] with an injectable Apple provider seam.
pub fn suggest_for_provider_with_options_using(
    provider: AiProvider,
    context: &str,
    heuristic_refine: bool,
    apple: &dyn AppleProvider,
) -> Result<MetadataSuggestion> {
    let suggestion = match provider {
        AiProvider::Heuristic => HeuristicAdvisor.suggest(context)?,
        AiProvider::Apple => apple.suggest(context)?,
        AiProvider::OpenAiCompat => return Err(openai_compat_endpoint_error()),
        AiProvider::Auto => {
            let advisor: Option<&dyn MetadataAdvisor> = if apple.is_available() {
                Some(apple)
            } else {
                None
            };
            suggest_with_fallback(context, advisor, &HeuristicAdvisor)
        }
    };
    Ok(apply_heuristic_refine(
        suggestion,
        context,
        heuristic_refine,
    ))
}

/// Apply heuristic refinement to non-heuristic provider output when enabled.
///
/// Heuristic output is already canonical, so it is returned unchanged even
/// when `heuristic_refine` is `true`.
fn apply_heuristic_refine(
    suggestion: MetadataSuggestion,
    context: &str,
    heuristic_refine: bool,
) -> MetadataSuggestion {
    if heuristic_refine && suggestion.provider_used != heuristic::PROVIDER_NAME {
        refine_with_heuristic(suggestion, context)
    } else {
        suggestion
    }
}

/// Upper bound (chars) for compact on-device Apple Intelligence instructions.
#[cfg(test)]
pub(crate) const APPLE_INSTRUCTIONS_MAX_CHARS: usize = 260;
/// Upper bound (chars) for minimal retry instructions on Apple Intelligence.
#[cfg(test)]
pub(crate) const APPLE_MINIMAL_INSTRUCTIONS_MAX_CHARS: usize = 100;

/// Compact instructions for Apple Intelligence (`FoundationModels`).
///
/// The 12-category vocabulary is enforced by `DynamicGenerationSchema`'s
/// `anyOf`, so listing all 12 categories and their descriptions again here
/// wastes on-device context budget. Keep only disambiguation hints and output
/// rules.
#[cfg(any(pdfukei_apple_intelligence, test))]
pub(crate) fn build_apple_metadata_instructions() -> String {
    "日本語PDF整理アシスタントとして表紙・見出し・解答用紙ヘッダー・奥付から文書全体のメタデータを作成。\
     分類はスキーマの12種から選択（入試・解答用紙=試験・評価、問題集=教材・学習資料、IT/専門書=技術書）。\
     本文にない学校名・企業名・日付は捏造せず不明項目は省略。\
     suggested_filenameは日本語で「年度または日付_発行元や学校名_文書種別や科目」（算用数字・拡張子なし・_区切り・汎用名とローマ字禁止）。\
     summaryは文書全体の自然な日本語1文（200字以内）。"
        .to_string()
}

/// Minimal instructions used on the final Apple Intelligence retry steps.
#[cfg(any(pdfukei_apple_intelligence, test))]
pub(crate) fn build_apple_minimal_instructions() -> String {
    "表紙と末尾から文書全体の分類・日本語ファイル名(年度/日付_発行元_種別、算用数字、拡張子なし)・日本語1文要約を作成。本文にない固有名詞は書かない。"
        .to_string()
}

/// Build the shared Japanese instructions describing the 12-category taxonomy,
/// filename convention, and whole-document summary rules.
pub(crate) fn build_metadata_instructions() -> String {
    let mut guide = String::new();
    for spec in heuristic::CATEGORY_SPECS {
        guide.push_str(&format!("- {}: {}\n", spec.name, spec.description));
    }
    format!(
        "日本語スキャンPDFの整理アシスタントとして、冒頭・末尾ページ抜粋から文書全体のメタデータを作成してください。\n\
         【カテゴリ（12種から1つ選択）】\n\
         {guide}\
         【ルール】\n\
         - 個別の設問・引用文ではなく、表紙・見出し・解答用紙ヘッダー・奥付から文書全体を判断する。\n\
         - 本文にない学校名・企業名・日付は捏造せず、不明項目は省略する。\n\
         - suggested_filename: 日本語で「年度または日付_発行元や学校名_文書種別や科目」（拡張子なし、区切りは _ 、数字は算用数字、汎用名・ローマ字禁止）。例: 2025年度_○○中学校_入学試験問題_算数 / 2026-12-09_株式会社サンプル_請求書\n\
         - summary: 文書全体が何の資料かを説明する自然な日本語1文（200字以内）。"
    )
}

/// Extract the three contract keys from a model JSON reply.
/// Tolerates code-fence wrapping around the model output.
pub(crate) fn parse_model_json(raw: &str) -> Result<(String, String, String)> {
    let start = raw
        .find('{')
        .ok_or_else(|| PdfukeiError::AiMetadata(format!("model output is not JSON: {raw}")))?;
    let end = raw
        .rfind('}')
        .ok_or_else(|| PdfukeiError::AiMetadata(format!("model output is not JSON: {raw}")))?;
    // `{` and `}` are single-byte ASCII, so both offsets are valid UTF-8
    // boundaries; reject inverted ("}{") or empty spans before slicing.
    if start >= end {
        return Err(PdfukeiError::AiMetadata(format!(
            "model output is not JSON: {raw}"
        )));
    }
    let value: serde_json::Value = serde_json::from_str(&raw[start..=end])
        .map_err(|e| PdfukeiError::AiMetadata(format!("model JSON unparseable: {e}")))?;
    let get = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| PdfukeiError::AiMetadata(format!("model JSON lacks '{key}'")))
    };
    Ok((
        get("suggested_filename")?,
        get("category")?,
        get("summary")?,
    ))
}

/// Clamp to the shared 12-category vocabulary, normalizing legacy names and
/// defaulting to [`heuristic::DEFAULT_CATEGORY`].
pub(crate) fn normalize_category(category: &str) -> String {
    let category = category.trim();
    if heuristic::CATEGORIES.contains(&category) {
        return category.to_string();
    }
    match category {
        "試験問題" | "過去問" | "テスト" | "模試" => "試験・評価",
        "教材" | "学習資料" | "問題集" => "教材・学習資料",
        "契約書" | "規約" | "法務" => "契約・法務",
        "請求書" | "領収書" | "領収証" | "納品書" | "見積書" | "経理" => {
            "会計・経理"
        }
        "公的書類" | "行政書類" | "通知書" | "証明書" => "公的・行政・手続き",
        "会議資料" | "議事録" | "提案書" | "報告書" => "業務・企画・会議",
        "マニュアル" | "仕様書" | "手順書" | "説明書" => "マニュアル・仕様書・手順書",
        "論文" | "調査レポート" | "レポート" => "論文・調査レポート",
        "書籍" | "単行本" | "小説" => "一般書籍",
        "専門書" => "技術書",
        "漫画" | "コミック" | "マンガ" => "漫画・コミック",
        "その他" => heuristic::DEFAULT_CATEGORY,
        _ => heuristic::DEFAULT_CATEGORY,
    }
    .to_string()
}

fn format_apple_fallback_reason(err: &PdfukeiError) -> String {
    if let PdfukeiError::AiMetadata(msg) = err
        && let Some((code, detail)) = apple::parse_coded_error(msg)
    {
        return format!("{}: [{}] {detail}", code.fallback_prefix(), code.as_str());
    }
    format!("apple_failed: {err:#}")
}

/// `auto` provider policy: try `apple` first, fall back to `heuristic` with
/// a recorded reason when Apple Intelligence is unavailable or fails.
///
/// `apple` is `None` when the caller already knows the backend is unavailable
/// (e.g. non-Apple build); the heuristic is then used directly with an
/// `apple_unavailable` reason.
pub fn suggest_with_fallback(
    context: &str,
    apple: Option<&dyn MetadataAdvisor>,
    heuristic: &dyn MetadataAdvisor,
) -> MetadataSuggestion {
    match apple {
        Some(advisor) => match advisor.suggest(context) {
            Ok(mut suggestion) => {
                suggestion.provider_used = advisor.provider_name().to_string();
                suggestion.fallback_reason = None;
                suggestion
            }
            Err(err) => heuristic_fallback(context, heuristic, format_apple_fallback_reason(&err)),
        },
        None => heuristic_fallback(
            context,
            heuristic,
            APPLE_UNAVAILABLE_NOT_COMPILED.to_string(),
        ),
    }
}

/// Run the heuristic backend and stamp shared fallback metadata.
///
/// `HeuristicAdvisor` is infallible by contract; the `expect` documents that
/// invariant for any advisor passed into [`suggest_with_fallback`].
fn heuristic_fallback(
    context: &str,
    heuristic: &dyn MetadataAdvisor,
    reason: String,
) -> MetadataSuggestion {
    let mut suggestion = heuristic
        .suggest(context)
        .expect("heuristic advisor is infallible");
    suggestion.provider_used = heuristic.provider_name().to_string();
    suggestion.fallback_reason = Some(reason);
    suggestion
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PdfukeiError;
    use crate::ai::heuristic::HeuristicAdvisor;

    struct FailingApple;
    impl MetadataAdvisor for FailingApple {
        fn provider_name(&self) -> &'static str {
            "apple"
        }
        fn suggest(&self, _context: &str) -> Result<MetadataSuggestion> {
            Err(PdfukeiError::AiMetadata("model disabled".to_string()))
        }
    }

    struct WorkingApple;
    impl MetadataAdvisor for WorkingApple {
        fn provider_name(&self) -> &'static str {
            "apple"
        }
        fn suggest(&self, _context: &str) -> Result<MetadataSuggestion> {
            Ok(MetadataSuggestion {
                suggested_filename: "apple案".to_string(),
                category: "一般書籍".to_string(),
                summary: "要約".to_string(),
                provider_used: "apple".to_string(),
                fallback_reason: None,
            })
        }
    }

    #[test]
    fn auto_uses_apple_when_it_succeeds() {
        let out = suggest_with_fallback("本文", Some(&WorkingApple), &HeuristicAdvisor);
        assert_eq!(out.provider_used, "apple");
        assert_eq!(out.fallback_reason, None);
    }

    #[test]
    fn auto_falls_back_with_reason_when_apple_fails() {
        let out = suggest_with_fallback(
            "請求書 2026年1月5日",
            Some(&FailingApple),
            &HeuristicAdvisor,
        );
        assert_eq!(out.provider_used, "heuristic");
        assert!(
            out.fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("apple_failed")
        );
        assert_eq!(out.category, "会計・経理");
    }

    #[test]
    fn auto_falls_back_with_reason_when_apple_missing() {
        let out = suggest_with_fallback("本文", None, &HeuristicAdvisor);
        assert_eq!(out.provider_used, "heuristic");
        assert!(
            out.fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("apple_unavailable")
        );
    }

    #[test]
    fn heuristic_refine_applies_to_non_heuristic_output_only() {
        let context = "[ページ 1/1]\n請求書\n株式会社テスト御中\n2026年12月9日";
        let raw = MetadataSuggestion {
            suggested_filename: "株式会社テスト_請求書".to_string(),
            category: "会計・経理".to_string(),
            summary: "請求書です。".to_string(),
            provider_used: "apple".to_string(),
            fallback_reason: None,
        };
        let unrefined = apply_heuristic_refine(raw.clone(), context, false);
        assert_eq!(unrefined.suggested_filename, "株式会社テスト_請求書");
        let refined = apply_heuristic_refine(raw, context, true);
        assert_eq!(
            refined.suggested_filename,
            "2026-12-09_株式会社テスト_請求書"
        );

        let heuristic_output = MetadataSuggestion {
            suggested_filename: "document_01".to_string(),
            provider_used: "heuristic".to_string(),
            ..refined
        };
        let untouched = apply_heuristic_refine(heuristic_output.clone(), context, true);
        assert_eq!(untouched, heuristic_output);
    }

    #[test]
    fn suggest_for_provider_with_options_honors_heuristic_refine_flag() {
        let context = "請求書 2026年1月5日";
        let refined =
            suggest_for_provider_with_options(AiProvider::Heuristic, context, true).unwrap();
        let unrefined =
            suggest_for_provider_with_options(AiProvider::Heuristic, context, false).unwrap();
        assert_eq!(refined, unrefined);
        assert_eq!(refined.provider_used, "heuristic");
    }

    #[test]
    fn normalizes_all_12_categories_and_legacy_aliases() {
        for cat in heuristic::CATEGORIES {
            assert_eq!(normalize_category(cat), cat);
        }
        assert_eq!(normalize_category("請求書"), "会計・経理");
        assert_eq!(normalize_category("領収書"), "会計・経理");
        assert_eq!(normalize_category("契約書"), "契約・法務");
        assert_eq!(normalize_category("試験問題"), "試験・評価");
        assert_eq!(normalize_category("教材"), "教材・学習資料");
        assert_eq!(normalize_category("書籍"), "一般書籍");
        assert_eq!(normalize_category("論文"), "論文・調査レポート");
        assert_eq!(normalize_category("その他"), "その他・一時保管");
        assert_eq!(normalize_category("invoice"), "その他・一時保管");
    }

    #[test]
    fn suggest_for_request_uses_shared_provider_policy() {
        let request = SuggestionRequest {
            provider: AiProvider::Heuristic,
            heuristic_refine: true,
            openai: None,
        };
        let suggestion = suggest_for_request("請求書 2026年1月5日", &request).unwrap();
        assert_eq!(suggestion.provider_used, "heuristic");
    }

    #[test]
    fn suggest_for_request_openai_requires_endpoint_configuration() {
        let request = SuggestionRequest {
            provider: AiProvider::OpenAiCompat,
            heuristic_refine: true,
            openai: None,
        };
        assert!(suggest_for_request("本文", &request).is_err());
    }

    #[test]
    fn metadata_context_uses_page_texts() {
        let context = metadata_context(&["請求書".to_string(), "2026年1月5日".to_string()]);
        assert!(context.contains("請求書"), "{context}");
        assert!(context.contains("2026年1月5日"), "{context}");
    }

    #[test]
    fn parse_model_json_rejects_inverted_braces_without_panicking() {
        for raw in ["}{", "}text{", "} 説明 {"] {
            let err = parse_model_json(raw).expect_err(raw);
            assert!(
                matches!(&err, PdfukeiError::AiMetadata(msg) if msg.starts_with("model output is not JSON:")),
                "unexpected error for {raw:?}: {err}"
            );
        }
    }

    #[test]
    fn parse_model_json_rejects_missing_braces_without_panicking() {
        for raw in ["{", "}", ""] {
            let err = parse_model_json(raw).expect_err(raw);
            assert!(
                matches!(&err, PdfukeiError::AiMetadata(msg) if msg.starts_with("model output is not JSON:")),
                "unexpected error for {raw:?}: {err}"
            );
        }
    }

    #[test]
    fn parse_model_json_extracts_bare_and_fenced_json() {
        let bare =
            r#"{"suggested_filename": "2026_請求書", "category": "会計・経理", "summary": "要約"}"#;
        assert_eq!(
            parse_model_json(bare).unwrap(),
            (
                "2026_請求書".to_string(),
                "会計・経理".to_string(),
                "要約".to_string()
            )
        );
        let fenced = format!("```json\n{bare}\n```");
        assert_eq!(
            parse_model_json(&fenced).unwrap(),
            parse_model_json(bare).unwrap()
        );
    }

    #[test]
    fn metadata_suggestion_serializes_camel_case_for_gui_and_snake_case_for_cli() {
        let suggestion = MetadataSuggestion {
            suggested_filename: "2026_試験".to_string(),
            category: "試験・評価".to_string(),
            summary: "要約".to_string(),
            provider_used: "heuristic".to_string(),
            fallback_reason: Some("reason".to_string()),
        };
        let camel = serde_json::to_value(&suggestion).unwrap();
        assert_eq!(camel["suggestedFilename"], "2026_試験");
        assert_eq!(camel["providerUsed"], "heuristic");
        assert_eq!(camel["fallbackReason"], "reason");
        assert!(camel.get("suggested_filename").is_none());

        let snake = suggestion.to_json();
        assert_eq!(snake["suggested_filename"], "2026_試験");
        assert_eq!(snake["provider_used"], "heuristic");
        assert_eq!(snake["fallback_reason"], "reason");
        assert!(snake.get("suggestedFilename").is_none());
    }
    struct StubAppleProvider {
        available: bool,
        suggestion: Option<MetadataSuggestion>,
        error: Option<String>,
    }

    impl MetadataAdvisor for StubAppleProvider {
        fn provider_name(&self) -> &'static str {
            apple::PROVIDER_NAME
        }
        fn suggest(&self, _context: &str) -> Result<MetadataSuggestion> {
            if let Some(err) = &self.error {
                return Err(PdfukeiError::AiMetadata(err.clone()));
            }
            Ok(self.suggestion.clone().expect("suggestion fixture"))
        }
    }

    impl AppleProvider for StubAppleProvider {
        fn is_available(&self) -> bool {
            self.available
        }
    }

    fn apple_fixture() -> MetadataSuggestion {
        MetadataSuggestion {
            suggested_filename: "2026-12-18_サンプル".to_string(),
            category: "一般書籍".to_string(),
            summary: "要約".to_string(),
            provider_used: "apple".to_string(),
            fallback_reason: None,
        }
    }

    #[test]
    fn injected_apple_provider_failure_never_silently_falls_back_on_explicit_apple() {
        let provider = StubAppleProvider {
            available: true,
            suggestion: None,
            error: Some("Apple Intelligence disabled".to_string()),
        };
        let err =
            suggest_for_provider_with_options_using(AiProvider::Apple, "hello", true, &provider)
                .expect_err("explicit apple must surface error");
        assert!(format!("{err}").contains("Apple Intelligence"));
    }

    #[test]
    fn injected_auto_provider_falls_back_with_reason_when_apple_unavailable_or_fails() {
        let unavailable = StubAppleProvider {
            available: false,
            suggestion: None,
            error: None,
        };
        let out =
            suggest_for_provider_with_options_using(AiProvider::Auto, "hello", false, &unavailable)
                .unwrap();
        assert_eq!(out.provider_used, "heuristic");
        assert!(
            out.fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("apple_unavailable")
        );

        let failing = StubAppleProvider {
            available: true,
            suggestion: None,
            error: Some("Apple Intelligence timed out".to_string()),
        };
        let out =
            suggest_for_provider_with_options_using(AiProvider::Auto, "hello", false, &failing)
                .unwrap();
        assert_eq!(out.provider_used, "heuristic");
        assert!(
            out.fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("apple_failed")
        );
    }

    #[test]
    fn injected_auto_provider_uses_apple_when_available_and_succeeds() {
        let provider = StubAppleProvider {
            available: true,
            suggestion: Some(apple_fixture()),
            error: None,
        };
        let out =
            suggest_for_provider_with_options_using(AiProvider::Auto, "hello", false, &provider)
                .unwrap();
        assert_eq!(out.provider_used, "apple");
        assert_eq!(out.fallback_reason, None);
    }

    #[test]
    fn production_apple_provider_matches_apple_advisor_availability() {
        let provider: &dyn AppleProvider = &AppleAdvisor;
        assert_eq!(provider.is_available(), AppleAdvisor::is_available());
    }

    #[test]
    fn openai_compat_without_configuration_reports_shared_error_message() {
        let expected =
            "AI metadata suggestion failed: openai-compat requires endpoint configuration";
        let request = SuggestionRequest {
            provider: AiProvider::OpenAiCompat,
            heuristic_refine: true,
            openai: None,
        };
        let err = suggest_for_request("本文", &request).unwrap_err();
        assert_eq!(format!("{err}"), expected);

        let provider = StubAppleProvider {
            available: false,
            suggestion: None,
            error: None,
        };
        let err = suggest_for_provider_with_options_using(
            AiProvider::OpenAiCompat,
            "本文",
            true,
            &provider,
        )
        .unwrap_err();
        assert_eq!(format!("{err}"), expected);
    }

    #[test]
    fn apple_instructions_stay_within_char_budgets_and_keep_core_rules() {
        let normal = build_apple_metadata_instructions();
        let minimal = build_apple_minimal_instructions();
        assert!(
            normal.chars().count() <= APPLE_INSTRUCTIONS_MAX_CHARS,
            "normal instructions too long: {} chars",
            normal.chars().count()
        );
        assert!(
            minimal.chars().count() <= APPLE_MINIMAL_INSTRUCTIONS_MAX_CHARS,
            "minimal instructions too long: {} chars",
            minimal.chars().count()
        );
        assert!(normal.contains("suggested_filename"));
        assert!(normal.contains("捏造"));
        assert!(normal.contains("算用数字"));
        // Normal Apple prompt delegates the full 12-category list to schema anyOf.
        assert!(!normal.contains("チケット・パンフレット"));
        assert!(minimal.contains("算用数字"));
        assert!(minimal.contains("書かない"));
    }

    #[test]
    fn coded_apple_errors_map_without_double_prefix() {
        for code in apple::AppleErrorCode::ALL {
            let provider = StubAppleProvider {
                available: true,
                suggestion: None,
                error: Some(match apple::format_apple_error(code, "sample detail") {
                    PdfukeiError::AiMetadata(msg) => msg,
                    other => panic!("unexpected error: {other}"),
                }),
            };
            let out = suggest_for_provider_with_options_using(
                AiProvider::Auto,
                "請求書 2026年1月5日",
                false,
                &provider,
            )
            .unwrap();
            let reason = out.fallback_reason.expect("fallback reason");
            let expected_prefix = format!(
                "{}: [{}] sample detail",
                code.fallback_prefix(),
                code.as_str()
            );
            assert_eq!(reason, expected_prefix);
            assert!(
                !reason.contains("AI metadata suggestion failed:"),
                "{reason}"
            );
            assert!(
                !reason.contains("Apple Intelligence inference error:"),
                "{reason}"
            );
        }
    }

    #[test]
    fn explicit_apple_provider_returns_apple_suggestion_without_fallback() {
        let provider = StubAppleProvider {
            available: false,
            suggestion: Some(apple_fixture()),
            error: None,
        };
        let out =
            suggest_for_provider_with_options_using(AiProvider::Apple, "hello", false, &provider)
                .unwrap();
        assert_eq!(out, apple_fixture());
        assert_eq!(out.fallback_reason, None);
    }

    struct CapturingAppleProvider {
        available: bool,
        captured: std::cell::RefCell<Option<String>>,
        error: Option<String>,
    }

    impl MetadataAdvisor for CapturingAppleProvider {
        fn provider_name(&self) -> &'static str {
            "apple"
        }

        fn suggest(&self, context: &str) -> Result<MetadataSuggestion> {
            *self.captured.borrow_mut() = Some(context.to_string());
            if let Some(err) = &self.error {
                return Err(PdfukeiError::AiMetadata(err.clone()));
            }
            Ok(apple_fixture())
        }
    }

    impl AppleProvider for CapturingAppleProvider {
        fn is_available(&self) -> bool {
            self.available
        }
    }

    #[test]
    fn suggest_for_pages_distills_noise_before_truncation_for_apple_and_preserves_full_fallback() {
        let noise = "氏名\n受験番号\n評点\n1 2 3 4 5\n".repeat(70);
        let pages = vec![
            format!("{noise}2026年度 テスト中学校 入学試験問題 社会"),
            "試験上の注意".to_string(),
            "解答方法".to_string(),
            "中間ページ3".to_string(),
            "中間ページ4".to_string(),
            "テスト中学校 解答用紙".to_string(),
        ];
        // Prove the legacy metadata_context truncation dropped the title behind noise.
        let full_context = metadata_context(&pages);
        assert!(
            !full_context.contains("2026年度 テスト中学校"),
            "expected noise to push title past metadata_context budget: {full_context}"
        );

        let capturing = CapturingAppleProvider {
            available: true,
            captured: std::cell::RefCell::new(None),
            error: None,
        };
        let auto_req = SuggestionRequest {
            provider: AiProvider::Auto,
            heuristic_refine: false,
            openai: None,
        };
        let out = suggest_for_pages_using(&pages, &auto_req, &capturing).unwrap();
        assert_eq!(out.provider_used, "apple");
        let fed = capturing
            .captured
            .borrow()
            .clone()
            .expect("Apple provider must receive distilled context");
        assert!(fed.chars().count() <= heuristic::APPLE_MAX_CONTEXT_CHARS);
        assert!(
            fed.contains("2026年度 テスト中学校 入学試験問題 社会"),
            "title must survive noise distillation: {fed}"
        );
        assert!(
            fed.contains("テスト中学校 解答用紙"),
            "tail header must survive noise distillation: {fed}"
        );
        assert!(!fed.contains("\n氏名\n"), "noise must be stripped: {fed}");

        // Under Auto failure, fallback still runs against metadata_context(&pages)
        // with the structured error code preserved.
        let failing = CapturingAppleProvider {
            available: true,
            captured: std::cell::RefCell::new(None),
            error: Some(
                match apple::format_apple_error(apple::AppleErrorCode::Timeout, "timed out") {
                    PdfukeiError::AiMetadata(msg) => msg,
                    other => panic!("unexpected error: {other}"),
                },
            ),
        };
        let fallback = suggest_for_pages_using(&pages, &auto_req, &failing).unwrap();
        assert_eq!(fallback.provider_used, "heuristic");
        assert_eq!(
            fallback.fallback_reason.as_deref(),
            Some("apple_failed: [timeout] timed out")
        );
    }
}
