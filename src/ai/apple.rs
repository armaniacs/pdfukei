//! On-device Apple Intelligence backend (`FoundationModels`).
//!
//! Compiled in only when `build.rs` detects a capable macOS SDK and `swiftc`
//! successfully builds `apple_bridge.swift` (cfg `pdfukei_apple_intelligence`).
//! All other targets get a stub whose [`AppleAdvisor`] reports unavailable,
//! so `--ai-provider auto` degrades to the heuristic engine.

use super::{MetadataAdvisor, MetadataSuggestion, normalize_category, parse_model_json};
use crate::ai::heuristic::{
    MAX_CONTEXT_CHARS, MAX_SUMMARY_CHARS, sanitize_filename, truncate_chars,
};
use crate::{PdfukeiError, Result};

/// Backend id for [`AppleAdvisor`].
pub const PROVIDER_NAME: &str = "apple";

/// On-device Apple Intelligence advisor (or an always-unavailable stub).
pub struct AppleAdvisor;

impl AppleAdvisor {
    /// `true` when this binary can attempt on-device inference.
    pub fn is_available() -> bool {
        bridge_available()
    }
}

impl MetadataAdvisor for AppleAdvisor {
    fn provider_name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn suggest(&self, context: &str) -> Result<MetadataSuggestion> {
        let trimmed = context.trim();
        if trimmed.is_empty() {
            return Err(PdfukeiError::AiMetadata(
                "empty document context".to_string(),
            ));
        }
        let bounded = truncate_chars(trimmed, MAX_CONTEXT_CHARS);
        let raw = bridge_suggest(&bounded)?;
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(err) = v.get("error").and_then(|e| e.as_str())
        {
            return Err(PdfukeiError::AiMetadata(format!(
                "Apple Intelligence inference error: {err}"
            )));
        }
        let (filename, category, summary) = parse_model_json(&raw)?;
        Ok(MetadataSuggestion {
            suggested_filename: sanitize_filename(&filename),
            category: normalize_category(&category),
            summary: truncate_chars(&summary, MAX_SUMMARY_CHARS),
            provider_used: PROVIDER_NAME.to_string(),
            fallback_reason: None,
        })
    }
}

#[cfg(pdfukei_apple_intelligence)]
mod bridge {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;

    use crate::ai::build_metadata_instructions;
    use crate::ai::heuristic::CATEGORIES;

    unsafe extern "C" {
        unsafe fn pdfukei_fm_available() -> bool;
        unsafe fn pdfukei_fm_suggest(input: *const c_char) -> *mut c_char;
        unsafe fn pdfukei_fm_free(s: *mut c_char);
    }

    pub(super) fn bridge_available() -> bool {
        // SAFETY: trivial FFI predicate with no preconditions.
        unsafe { pdfukei_fm_available() }
    }

    pub(super) fn bridge_suggest(context: &str) -> crate::Result<String> {
        let payload = serde_json::json!({
            "context": context,
            "categories": CATEGORIES,
            "instructions": build_metadata_instructions(),
        })
        .to_string();
        let input = CString::new(payload)
            .map_err(|e| crate::PdfukeiError::AiMetadata(format!("context contains NUL: {e}")))?;
        // SAFETY: `input` is a valid NUL-terminated string; the bridge copies
        // or returns NULL, and a non-NULL result is freed exactly once below.
        let out = unsafe { pdfukei_fm_suggest(input.as_ptr()) };
        if out.is_null() {
            return Err(crate::PdfukeiError::AiMetadata(
                "Apple Intelligence unavailable, disabled, or timed out".to_string(),
            ));
        }
        let text = unsafe { CStr::from_ptr(out) }
            .to_str()
            .map_err(|e| crate::PdfukeiError::AiMetadata(format!("invalid UTF-8: {e}")))?
            .to_string();
        unsafe { pdfukei_fm_free(out) };
        Ok(text)
    }
}

#[cfg(not(pdfukei_apple_intelligence))]
mod bridge {
    pub(super) fn bridge_available() -> bool {
        false
    }

    pub(super) fn bridge_suggest(_context: &str) -> crate::Result<String> {
        Err(crate::PdfukeiError::AiMetadata(
            "Apple Intelligence backend not compiled into this binary".to_string(),
        ))
    }
}

use bridge::{bridge_available, bridge_suggest};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_and_bare_model_json() {
        let (f, c, s) = parse_model_json(
            "```json\n{\"suggested_filename\": \"2026-12-09_サンプル_請求書\", \"category\": \"会計・経理\", \"summary\": \"要約文\"}\n```",
        )
        .unwrap();
        assert_eq!(
            (f.as_str(), c.as_str(), s.as_str()),
            ("2026-12-09_サンプル_請求書", "会計・経理", "要約文")
        );
        assert!(parse_model_json("not json at all").is_err());
        assert!(parse_model_json("{\"category\": \"x\"}").is_err());
    }

    #[test]
    fn normalizes_unknown_categories_and_sanitizes_names() {
        assert_eq!(normalize_category("invoice"), "その他・一時保管");
        assert_eq!(normalize_category("会計・経理"), "会計・経理");
        assert_eq!(normalize_category("請求書"), "会計・経理");
    }

    #[test]
    fn stub_reports_unavailable_without_the_cfg() {
        // On this machine the cfg state is whatever build.rs detected; the
        // test only pins the contract, not the value.
        let available = AppleAdvisor::is_available();
        #[cfg(pdfukei_apple_intelligence)]
        assert!(available, "cfg on implies the bridge linked");
        #[cfg(not(pdfukei_apple_intelligence))]
        assert!(!available);
    }
}
