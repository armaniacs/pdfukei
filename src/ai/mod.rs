//! AI-assisted metadata suggestions (filename, category, summary).
//!
//! [`MetadataAdvisor`] abstracts the suggestion backend. The built-in
//! [`heuristic::HeuristicAdvisor`] works everywhere with zero network access;
//! [`apple::AppleAdvisor`] uses on-device Apple Intelligence when the binary
//! was built with the `pdfukei_apple_intelligence` cfg (see `build.rs`) and
//! the OS supports it. [`suggest_with_fallback`] implements the `auto`
//! policy: Apple first, heuristic fallback with a recorded reason.

pub mod apple;
pub mod heuristic;
pub mod openai_compat;

use apple::AppleAdvisor;
use heuristic::HeuristicAdvisor;

use crate::cli::CliAiProvider;
use crate::{PdfukeiError, Result};

impl From<CliAiProvider> for AiProvider {
    fn from(value: CliAiProvider) -> Self {
        match value {
            CliAiProvider::Auto => Self::Auto,
            CliAiProvider::Apple => Self::Apple,
            CliAiProvider::OpenAiCompat => Self::OpenAiCompat,
            CliAiProvider::Heuristic => Self::Heuristic,
        }
    }
}

/// Metadata proposal for one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataSuggestion {
    /// Filesystem-safe base name (no extension, no separators).
    pub suggested_filename: String,
    /// One of: 請求書, 領収書, 契約書, 教材, 書籍, 論文, その他.
    pub category: String,
    /// One-sentence summary (Japanese, max 200 chars).
    pub summary: String,
    /// Backend that produced this suggestion (`apple` or `heuristic`).
    pub provider_used: String,
    /// Why the heuristic was used instead of Apple Intelligence, if applicable.
    pub fallback_reason: Option<String>,
}

impl MetadataSuggestion {
    /// Minimal JSON contract for `--suggest-metadata --format json`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "suggested_filename": self.suggested_filename,
            "category": self.category,
            "summary": self.summary,
            "provider_used": self.provider_used,
            "fallback_reason": self.fallback_reason,
        })
    }
}

/// Pluggable metadata backend.
pub trait MetadataAdvisor {
    /// Backend id reported as `provider_used` (`apple` or `heuristic`).
    fn provider_name(&self) -> &'static str;
    /// Propose metadata for the sampled document `context`.
    fn suggest(&self, context: &str) -> Result<MetadataSuggestion>;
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
    match provider {
        AiProvider::Heuristic => HeuristicAdvisor.suggest(context),
        AiProvider::Apple => AppleAdvisor.suggest(context),
        AiProvider::OpenAiCompat => Err(PdfukeiError::AiMetadata(
            "openai-compat requires endpoint configuration".to_string(),
        )),
        AiProvider::Auto => {
            let apple = AppleAdvisor;
            let apple_ref: Option<&dyn MetadataAdvisor> = if AppleAdvisor::is_available() {
                Some(&apple)
            } else {
                None
            };
            Ok(suggest_with_fallback(context, apple_ref, &HeuristicAdvisor))
        }
    }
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

/// Clamp to the shared category vocabulary, defaulting to その他.
pub(crate) fn normalize_category(category: &str) -> String {
    let category = category.trim();
    if heuristic::CATEGORIES.contains(&category) {
        return category.to_string();
    }
    "その他".to_string()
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
            Err(err) => {
                let mut suggestion = heuristic
                    .suggest(context)
                    .expect("heuristic advisor is infallible");
                suggestion.provider_used = heuristic.provider_name().to_string();
                suggestion.fallback_reason = Some(format!("apple_failed: {err:#}"));
                suggestion
            }
        },
        None => {
            let mut suggestion = heuristic
                .suggest(context)
                .expect("heuristic advisor is infallible");
            suggestion.provider_used = heuristic.provider_name().to_string();
            suggestion.fallback_reason = Some(
                "apple_unavailable: Apple Intelligence backend not available on this system"
                    .to_string(),
            );
            suggestion
        }
    }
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
                category: "書籍".to_string(),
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
        assert_eq!(out.category, "請求書");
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
}
