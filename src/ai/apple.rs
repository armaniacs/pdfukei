//! On-device Apple Intelligence backend (`FoundationModels`).
//!
//! Compiled in only when `build.rs` detects a capable macOS SDK and `swiftc`
//! successfully builds `apple_bridge.swift` (cfg `pdfukei_apple_intelligence`).
//! All other targets get a stub whose [`AppleAdvisor`] reports unavailable,
//! so `--ai-provider auto` degrades to the heuristic engine.

use super::{MetadataAdvisor, MetadataSuggestion, normalize_category, parse_model_json};
use crate::ai::heuristic::{
    APPLE_MAX_CONTEXT_CHARS, MAX_SUMMARY_CHARS, distill_apple_context, sanitize_filename,
    truncate_chars,
};
use crate::{PdfukeiError, Result};

/// Backend id for [`AppleAdvisor`].
pub const PROVIDER_NAME: &str = "apple";

/// Structured error codes produced by the Apple Intelligence backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppleErrorCode {
    NotEnabled,
    ModelNotReady,
    DeviceNotEligible,
    Unavailable,
    NotCompiled,
    ContextExceeded,
    Guardrail,
    Refusal,
    RateLimited,
    Timeout,
    UnsupportedLocale,
    EmptyContext,
    InferenceError,
}

impl AppleErrorCode {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 13] = [
        Self::NotEnabled,
        Self::ModelNotReady,
        Self::DeviceNotEligible,
        Self::Unavailable,
        Self::NotCompiled,
        Self::ContextExceeded,
        Self::Guardrail,
        Self::Refusal,
        Self::RateLimited,
        Self::Timeout,
        Self::UnsupportedLocale,
        Self::EmptyContext,
        Self::InferenceError,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotEnabled => "not_enabled",
            Self::ModelNotReady => "model_not_ready",
            Self::DeviceNotEligible => "device_not_eligible",
            Self::Unavailable => "unavailable",
            Self::NotCompiled => "not_compiled",
            Self::ContextExceeded => "context_exceeded",
            Self::Guardrail => "guardrail",
            Self::Refusal => "refusal",
            Self::RateLimited => "rate_limited",
            Self::Timeout => "timeout",
            Self::UnsupportedLocale => "unsupported_locale",
            Self::EmptyContext => "empty_context",
            Self::InferenceError => "inference_error",
        }
    }

    pub(crate) fn from_code(raw: &str) -> Option<Self> {
        match raw.trim() {
            "not_enabled" => Some(Self::NotEnabled),
            "model_not_ready" => Some(Self::ModelNotReady),
            "device_not_eligible" => Some(Self::DeviceNotEligible),
            "unavailable" => Some(Self::Unavailable),
            "not_compiled" => Some(Self::NotCompiled),
            "context_exceeded" => Some(Self::ContextExceeded),
            "guardrail" => Some(Self::Guardrail),
            "refusal" => Some(Self::Refusal),
            "rate_limited" => Some(Self::RateLimited),
            "timeout" => Some(Self::Timeout),
            "unsupported_locale" => Some(Self::UnsupportedLocale),
            "empty_context" => Some(Self::EmptyContext),
            "inference_error" => Some(Self::InferenceError),
            _ => None,
        }
    }

    pub(crate) fn fallback_prefix(self) -> &'static str {
        match self {
            Self::NotEnabled
            | Self::ModelNotReady
            | Self::DeviceNotEligible
            | Self::Unavailable
            | Self::NotCompiled => "apple_unavailable",
            Self::ContextExceeded
            | Self::Guardrail
            | Self::Refusal
            | Self::RateLimited
            | Self::Timeout
            | Self::UnsupportedLocale
            | Self::EmptyContext
            | Self::InferenceError => "apple_failed",
        }
    }
}

/// Format an Apple Intelligence error carrying a machine-readable `[<code>]` tag
/// while retaining `"Apple Intelligence"` for explicit-provider error contracts.
pub(crate) fn format_apple_error(code: AppleErrorCode, detail: &str) -> PdfukeiError {
    let clean = detail.trim();
    let body = clean.strip_prefix("Apple Intelligence: ").unwrap_or(clean);
    PdfukeiError::AiMetadata(format!("[{}] Apple Intelligence: {body}", code.as_str()))
}

/// Parse a coded Apple error message back into `(code, detail)` without the
/// outer `PdfukeiError::AiMetadata` or `"Apple Intelligence: "` prefixes.
pub(crate) fn parse_coded_error(msg: &str) -> Option<(AppleErrorCode, &str)> {
    let rest = msg.trim().strip_prefix('[')?;
    let end = rest.find(']')?;
    let code = AppleErrorCode::from_code(&rest[..end])?;
    let tail = rest[end + 1..].trim();
    let detail = tail.strip_prefix("Apple Intelligence: ").unwrap_or(tail);
    Some((code, detail))
}

fn parse_bridge_error(raw: &str) -> Option<PdfukeiError> {
    let v = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let err = v.get("error").and_then(|e| e.as_str())?;
    let code = v
        .get("code")
        .and_then(|c| c.as_str())
        .and_then(AppleErrorCode::from_code)
        .unwrap_or(AppleErrorCode::InferenceError);
    Some(format_apple_error(code, err))
}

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
            return Err(format_apple_error(
                AppleErrorCode::EmptyContext,
                "empty document context",
            ));
        }
        let bounded = distill_apple_context(trimmed, APPLE_MAX_CONTEXT_CHARS);
        let raw = bridge_suggest(&bounded)?;
        if let Some(err) = parse_bridge_error(&raw) {
            return Err(err);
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

/// RAII owner for a non-NULL C string returned by the Swift bridge.
///
/// Invariant: `ptr` is non-NULL (enforced by `NonNull`), NUL-terminated, and
/// owned exclusively by this guard. [`Drop`] frees it exactly once via `free`.
/// NULL results are never wrapped (see [`OwnedFmString::from_raw`]), so the
/// free function is never called with NULL and no manual free may be issued.
#[cfg(any(pdfukei_apple_intelligence, test))]
struct OwnedFmString {
    ptr: std::ptr::NonNull<std::ffi::c_char>,
    free: unsafe extern "C" fn(*mut std::ffi::c_char),
}

#[cfg(any(pdfukei_apple_intelligence, test))]
impl OwnedFmString {
    /// Takes ownership of a non-NULL bridge result; returns `None` for NULL.
    ///
    /// # Safety
    /// If `ptr` is non-NULL it must be a valid NUL-terminated C string
    /// allocated by the bridge and `free` must be the matching deallocator.
    unsafe fn from_raw(
        ptr: *mut std::ffi::c_char,
        free: unsafe extern "C" fn(*mut std::ffi::c_char),
    ) -> Option<Self> {
        std::ptr::NonNull::new(ptr).map(|ptr| Self { ptr, free })
    }

    fn as_ptr(&self) -> *const std::ffi::c_char {
        self.ptr.as_ptr()
    }
}

#[cfg(any(pdfukei_apple_intelligence, test))]
impl Drop for OwnedFmString {
    fn drop(&mut self) {
        // SAFETY: the guard exclusively owns a non-NULL pointer produced by
        // the bridge, and this is the only place it is freed; it is freed once.
        unsafe { (self.free)(self.ptr.as_ptr()) };
    }
}

/// Converts a raw bridge result into a Rust `String`, freeing any non-NULL
/// pointer exactly once via `free` on both success and error paths.
#[cfg(any(pdfukei_apple_intelligence, test))]
fn suggest_from_raw(
    out: *mut std::ffi::c_char,
    free: unsafe extern "C" fn(*mut std::ffi::c_char),
) -> crate::Result<String> {
    use std::ffi::CStr;

    // SAFETY: `out` is either NULL or a valid NUL-terminated string returned
    // by the bridge; `free` is the matching deallocator. Ownership moves into
    // the guard, which frees it exactly once when dropped (success or error).
    let guard = unsafe { OwnedFmString::from_raw(out, free) }.ok_or_else(|| {
        format_apple_error(
            AppleErrorCode::Unavailable,
            "unavailable, disabled, or timed out",
        )
    })?;
    // SAFETY: the guard guarantees a non-NULL, NUL-terminated string that
    // remains alive until the guard is dropped at the end of this function.
    let text = unsafe { CStr::from_ptr(guard.as_ptr()) }
        .to_str()
        .map_err(|e| crate::PdfukeiError::AiMetadata(format!("invalid UTF-8: {e}")))?
        .to_string();
    Ok(text)
}

#[cfg(pdfukei_apple_intelligence)]
mod bridge {
    use std::ffi::CString;
    use std::os::raw::c_char;

    use super::suggest_from_raw;
    use crate::ai::heuristic::CATEGORIES;
    use crate::ai::{build_apple_metadata_instructions, build_apple_minimal_instructions};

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
            "instructions": build_apple_metadata_instructions(),
            "minimal_instructions": build_apple_minimal_instructions(),
        })
        .to_string();
        let input = CString::new(payload)
            .map_err(|e| crate::PdfukeiError::AiMetadata(format!("context contains NUL: {e}")))?;
        // SAFETY: `input` is a valid NUL-terminated string; the bridge copies
        // it and returns NULL or a freshly allocated NUL-terminated string.
        // Ownership of the non-NULL result is transferred to `OwnedFmString`
        // via `suggest_from_raw`, which frees it exactly once on every path.
        let out = unsafe { pdfukei_fm_suggest(input.as_ptr()) };
        suggest_from_raw(out, pdfukei_fm_free)
    }
}

#[cfg(not(pdfukei_apple_intelligence))]
mod bridge {
    pub(super) fn bridge_available() -> bool {
        false
    }

    pub(super) fn bridge_suggest(_context: &str) -> crate::Result<String> {
        Err(super::format_apple_error(
            super::AppleErrorCode::NotCompiled,
            "backend not compiled into this binary",
        ))
    }
}

use bridge::{bridge_available, bridge_suggest};

#[cfg(test)]
#[path = "apple_sdk_flags.rs"]
mod apple_sdk_flags;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_error_codes_roundtrip_and_classify_prefix() {
        let unavailable = [
            AppleErrorCode::NotEnabled,
            AppleErrorCode::ModelNotReady,
            AppleErrorCode::DeviceNotEligible,
            AppleErrorCode::Unavailable,
            AppleErrorCode::NotCompiled,
        ];
        for code in AppleErrorCode::ALL {
            assert_eq!(AppleErrorCode::from_code(code.as_str()), Some(code));
            let expected_prefix = if unavailable.contains(&code) {
                "apple_unavailable"
            } else {
                "apple_failed"
            };
            assert_eq!(code.fallback_prefix(), expected_prefix, "{code:?}");
            let err = format_apple_error(code, "detail text");
            let PdfukeiError::AiMetadata(msg) = err else {
                panic!("expected AiMetadata");
            };
            assert!(msg.contains("Apple Intelligence"), "{msg}");
            assert_eq!(parse_coded_error(&msg), Some((code, "detail text")));
        }
        assert_eq!(AppleErrorCode::from_code("unknown_code"), None);
        assert_eq!(parse_coded_error("plain error"), None);
    }

    #[test]
    fn parse_bridge_error_handles_coded_and_uncoded_payloads() {
        let coded = r#"{"code":"context_exceeded","error":"4099 > 4096"}"#;
        let PdfukeiError::AiMetadata(msg) = parse_bridge_error(coded).unwrap() else {
            panic!("expected AiMetadata");
        };
        assert_eq!(
            parse_coded_error(&msg),
            Some((AppleErrorCode::ContextExceeded, "4099 > 4096"))
        );

        let uncoded = r#"{"error":"boom"}"#;
        let PdfukeiError::AiMetadata(msg) = parse_bridge_error(uncoded).unwrap() else {
            panic!("expected AiMetadata");
        };
        assert_eq!(
            parse_coded_error(&msg),
            Some((AppleErrorCode::InferenceError, "boom"))
        );

        let unknown = r#"{"code":"future_code","error":"boom"}"#;
        let PdfukeiError::AiMetadata(msg) = parse_bridge_error(unknown).unwrap() else {
            panic!("expected AiMetadata");
        };
        assert_eq!(
            parse_coded_error(&msg),
            Some((AppleErrorCode::InferenceError, "boom"))
        );
        assert!(parse_bridge_error(r#"{"suggested_filename":"x"}"#).is_none());
    }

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

    mod owned_fm_string {
        use std::ffi::CString;
        use std::os::raw::c_char;
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use super::super::{OwnedFmString, suggest_from_raw};

        static FREE_CALLS: AtomicUsize = AtomicUsize::new(0);
        static TEST_LOCK: Mutex<()> = Mutex::new(());

        unsafe extern "C" fn counting_free(ptr: *mut c_char) {
            FREE_CALLS.fetch_add(1, Ordering::SeqCst);
            // SAFETY: the pointer was produced by `CString::into_raw` in these tests.
            drop(unsafe { CString::from_raw(ptr) });
        }

        fn reset_calls() {
            FREE_CALLS.store(0, Ordering::SeqCst);
        }

        fn calls() -> usize {
            FREE_CALLS.load(Ordering::SeqCst)
        }

        #[test]
        fn invalid_utf8_returns_error_and_frees_once() {
            let _lock = TEST_LOCK.lock().unwrap();
            reset_calls();
            let raw = CString::new(vec![b'o', b'k', 0xff]).unwrap().into_raw();
            // SAFETY: `raw` is a valid allocated C string, freed once by the guard.
            let result = suggest_from_raw(raw, counting_free);
            assert!(result.is_err());
            assert_eq!(calls(), 1, "error path must still free the bridge string");
        }

        #[test]
        fn valid_string_returns_text_and_frees_once() {
            let _lock = TEST_LOCK.lock().unwrap();
            reset_calls();
            let raw = CString::new(r#"{"ok":true}"#).unwrap().into_raw();
            // SAFETY: `raw` is a valid allocated C string, freed once by the guard.
            let result = suggest_from_raw(raw, counting_free);
            assert_eq!(result.unwrap(), r#"{"ok":true}"#);
            assert_eq!(calls(), 1, "success path must free the bridge string");
        }

        #[test]
        fn null_result_errors_without_calling_free() {
            let _lock = TEST_LOCK.lock().unwrap();
            reset_calls();
            // SAFETY: NULL is explicitly permitted and must not be freed.
            let result = suggest_from_raw(std::ptr::null_mut(), counting_free);
            assert!(result.is_err());
            assert_eq!(calls(), 0, "NULL must never be passed to free");
        }

        #[test]
        fn guard_drop_frees_once_and_null_is_not_wrapped() {
            let _lock = TEST_LOCK.lock().unwrap();
            reset_calls();
            // SAFETY: NULL is explicitly permitted and rejected without owning.
            let none = unsafe { OwnedFmString::from_raw(std::ptr::null_mut(), counting_free) };
            assert!(none.is_none());
            assert_eq!(calls(), 0);

            let raw = CString::new("owned").unwrap().into_raw();
            {
                // SAFETY: `raw` is a valid allocated C string owned by the guard.
                let guard = unsafe { OwnedFmString::from_raw(raw, counting_free) };
                assert!(guard.is_some());
                assert_eq!(calls(), 0, "free must happen only on Drop");
                // Dropping another Option-wrapped NULL does not free.
                // SAFETY: NULL is rejected by `from_raw` before ownership.
                let _ = unsafe { OwnedFmString::from_raw(std::ptr::null_mut(), counting_free) };
            }
            assert_eq!(calls(), 1, "guard must free exactly once on Drop");
        }
    }
}
