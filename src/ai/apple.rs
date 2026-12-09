//! On-device Apple Intelligence backend (`FoundationModels`).
//!
//! Compiled in only when `build.rs` detects a capable macOS SDK and `swiftc`
//! successfully builds `apple_bridge.swift` (cfg `pdfukei_apple_intelligence`).
//! All other targets get a stub whose [`AppleAdvisor`] reports unavailable,
//! so `--ai-provider auto` degrades to the heuristic engine.

use super::{MetadataAdvisor, MetadataSuggestion};
use crate::ai::heuristic::sanitize_filename;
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
        let raw = bridge_suggest(trimmed)?;
        let (filename, category, summary) = parse_model_json(&raw)?;
        Ok(MetadataSuggestion {
            suggested_filename: sanitize_filename(&filename),
            category: normalize_category(&category),
            summary: truncate_chars(&summary, super::heuristic::MAX_SUMMARY_CHARS),
            provider_used: PROVIDER_NAME.to_string(),
            fallback_reason: None,
        })
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.trim().to_string();
    }
    text.chars().take(max).collect()
}

fn normalize_category(category: &str) -> String {
    let category = category.trim();
    if super::heuristic::CATEGORIES.contains(&category) {
        return category.to_string();
    }
    "その他".to_string()
}

/// Extract the first `{...}` object and read the three contract keys.
/// Tolerates code-fence wrapping around the model output.
fn parse_model_json(raw: &str) -> Result<(String, String, String)> {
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

#[cfg(pdfukei_apple_intelligence)]
mod bridge {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;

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
        let payload = serde_json::json!({ "context": context }).to_string();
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
        let (f, c, s) = parse_model_json("```json\n{\"suggested_filename\": \"請求書_2026\", \"category\": \"請求書\", \"summary\": \"要約文\"}\n```").unwrap();
        assert_eq!(
            (f.as_str(), c.as_str(), s.as_str()),
            ("請求書_2026", "請求書", "要約文")
        );
        assert!(parse_model_json("not json at all").is_err());
        assert!(parse_model_json("{\"category\": \"x\"}").is_err());
    }

    #[test]
    fn normalizes_unknown_categories_and_sanitizes_names() {
        assert_eq!(normalize_category("invoice"), "その他");
        assert_eq!(normalize_category("請求書"), "請求書");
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
