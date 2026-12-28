//! Panic containment shared by every execution boundary that runs untrusted
//! input. Third-party crates (lopdf, hayro, dct-io, doc-restoration) may panic
//! on malformed PDFs, so each boundary wraps its untrusted-input processing
//! with these helpers and one file's panic becomes a regular error instead of
//! aborting the batch or the process.
//!
//! # Containment unit ("untrusted-input processing")
//!
//! The unit is exactly the per-file analysis and conversion work that feeds
//! untrusted bytes into third-party crates: PDF parsing, splitting, OCR,
//! text/clean layers, AI metadata requests, and document save. Concretely:
//!
//! - CLI single input: the two analysis blocks inside `run_single`
//!   (`inspect_dry_run`, and the split/resolve/save block)
//! - CLI batch real-run and `--dry-run` per-file work: the `work` closure
//!   wrapped per file by `run_batch_files`
//! - GUI batch file processing (`gui/src-tauri/src/batch.rs`): the analysis
//!   only; GUI reports through ProgressEvent, not CLI streams
//!
//! Report rendering and printing are NOT part of the unit and stay outside
//! every containment. A panic while printing (e.g. EPIPE because the stdout
//! reader exited first — Rust ignores SIGPIPE, so a broken pipe surfaces as a
//! write error and `println!` panics) unwinds as a raw panic and exits with
//! code 101, identically on the single and batch paths. It is deliberately
//! not converted into a contained error: a user-initiated output close is not
//! an analysis failure, and wrapping print would report it as the misleading
//! `unexpected panic while processing` (`PdfukeiError::Panic`). Handling EPIPE
//! explicitly was rejected as well: it would thread fallible writes through
//! every print path (Text lines, JSON, stderr notes) to invent new exit
//! semantics for a closed stream, while the raw panic already surfaces the
//! real cause (`failed printing to stdout: …`) honestly and consistently.

use crate::error::PdfukeiError;

/// Run `f`, converting a panic payload into `Err(to_error(message))`.
///
/// `AssertUnwindSafe` is required because callers capture `&mut` state that is
/// not statically unwind-safe; see the existing speculative-layer pattern.
pub fn catch_panic_with<T, E>(
    f: impl FnOnce() -> T,
    to_error: impl FnOnce(String) -> E,
) -> Result<T, E> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => Err(to_error(panic_payload_message(payload.as_ref()))),
    }
}

/// Run `f`, converting a panic into [`PdfukeiError::Panic`].
pub fn catch_panic<T>(f: impl FnOnce() -> T) -> Result<T, PdfukeiError> {
    catch_panic_with(f, PdfukeiError::Panic)
}

/// Human-readable message for a panic payload (`&str`, `String`, or other).
pub fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_closure_returns_value_unchanged() {
        assert_eq!(catch_panic(|| 40 + 2).unwrap(), 42);
    }

    #[test]
    fn str_payload_becomes_panic_error_with_payload_message() {
        let err = catch_panic(|| {
            panic!("hayro render boom");
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::Panic(_)));
        assert!(err.to_string().contains("hayro render boom"));
    }

    #[test]
    fn string_payload_becomes_panic_error_with_payload_message() {
        let err = catch_panic(|| {
            std::panic::panic_any("owned payload".to_string());
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::Panic(_)));
        assert!(err.to_string().contains("owned payload"));
    }

    #[test]
    fn non_string_payload_falls_back_to_unknown_panic() {
        let err = catch_panic(|| {
            std::panic::panic_any(42_i32);
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::Panic(_)));
        assert!(err.to_string().contains("unknown panic"));
    }

    #[test]
    fn custom_error_mapping_preserves_payload_message() {
        let result: Result<i32, String> = catch_panic_with(
            || {
                panic!("job failed");
            },
            |msg| format!("speculative job panicked: {msg}"),
        );
        assert_eq!(result.unwrap_err(), "speculative job panicked: job failed");
    }
}
