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
//! - GUI single-file IPC commands (`gui/src-tauri/src/main.rs`): the whole
//!   blocking closure executed by the shared `run_blocking` scaffold
//!   (inspect, page previews, cleaned previews, dewarp estimate, metadata
//!   suggestion), formatted for the frontend via `format_gui_error`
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
//!
//! # Panic position recording
//!
//! Every catch also records *where* the panic happened. A process-wide hook
//! (installed once, chaining to the previously installed hook so the default
//! stderr output is untouched) stores the panicking thread's
//! `src/…:line:col` in a thread-local slot; [`catch_panic`] moves it into
//! [`PdfukeiError::Panic`]'s `location` field. The attribution policy and the
//! stderr guarantee are documented on [`LAST_PANIC_LOCATION`] and
//! [`catch_panic`]. CLI error *wording* never changes — the position reaches
//! users only through structured channels (the error field, the batch JSON
//! `panic_location` key, and the GUI error message).

use crate::error::PdfukeiError;
use std::cell::Cell;

// The `src/…:line:col` position of the most recent panic on this thread,
// recorded by the hook installed in [`ensure_location_hook`].
//
// Position attribution policy:
//
// The recorded position is the panic position **on the thread that catches**:
// the hook runs on the panicking thread and writes that thread's slot, and
// `catch_panic` reads only its own thread's slot after `catch_unwind`.
// Positions therefore never cross a thread boundary: a panic inside a worker
// thread of a third-party crate stays on that worker's slot, and if a
// framework re-raises the panic on the caller (e.g. `join().unwrap()`), the
// recorded position is that re-raise site on the catching thread. Guessing
// across threads was rejected: a wrong position is worse than no position.
//
// The slot is cleared when a catch begins, so a catch can only observe a
// position from its own closure's panic, never a stale one from an earlier
// panic on the same thread.
//
// A plain comment, not a doc comment: `thread_local!` does not forward outer
// doc comments to the generated static (rustdoc cannot document macro
// invocations), so the policy lives here and is repeated where it is
// enforced: `ensure_location_hook` writes the panicking thread's slot and
// `catch_panic` reads only its own thread's slot.
thread_local! {
    static LAST_PANIC_LOCATION: Cell<Option<String>> = const { Cell::new(None) };
}

/// Install (once) the location-recording panic hook.
///
/// The hook stores `PanicHookInfo::location()` into the panicking thread's
/// [`LAST_PANIC_LOCATION`] slot and then chains to the previously installed
/// hook, so the default stderr output (`thread … panicked at src/…:line:col:`)
/// stays byte-identical. `take_hook`/`set_hook` compose with whatever hook is
/// installed without dropping it; the swap happens once, before any catch on
/// any thread observes a position.
fn ensure_location_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(location) = info.location() {
                LAST_PANIC_LOCATION.with(|slot| slot.set(Some(location.to_string())));
            }
            previous(info);
        }));
    });
}

/// Forget any position left on this thread by an earlier panic.
fn clear_recorded_location() {
    LAST_PANIC_LOCATION.with(Cell::take);
}

/// Take the recorded panic position of this thread, if any.
fn take_recorded_location() -> Option<String> {
    LAST_PANIC_LOCATION.with(Cell::take)
}

/// Run `f`, converting a panic payload into `Err(to_error(message))`.
///
/// `AssertUnwindSafe` is required because callers capture `&mut` state that is
/// not statically unwind-safe; see the existing speculative-layer pattern.
///
/// Any stale panic position on this thread is discarded before `f` runs, so a
/// [`PdfukeiError::Panic`] built through [`catch_panic`] can only carry a
/// position from `f`'s own panic.
pub fn catch_panic_with<T, E>(
    f: impl FnOnce() -> T,
    to_error: impl FnOnce(String) -> E,
) -> Result<T, E> {
    ensure_location_hook();
    clear_recorded_location();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => Err(to_error(panic_payload_message(payload.as_ref()))),
    }
}

/// Run `f`, converting a panic into [`PdfukeiError::Panic`].
///
/// The error's `location` field carries the `src/…:line:col` position recorded
/// on this thread for the panic that unwound through the boundary (`None` when
/// no position could be determined — see the position attribution policy in
/// the module docs). The `Display` wording is unchanged by the position: CLI
/// error lines stay byte-identical, and machine-readable consumers read the
/// field (or the JSON `panic_location` key) directly.
pub fn catch_panic<T>(f: impl FnOnce() -> T) -> Result<T, PdfukeiError> {
    catch_panic_with(f, |message| PdfukeiError::Panic {
        message,
        location: take_recorded_location(),
    })
}

/// A panic caught on a worker thread, carrying both its payload and the
/// panic location recorded on that worker.
///
/// The normal [`catch_panic`] policy deliberately never crosses thread
/// boundaries. This type is the explicit opt-in for a thread that a caller
/// later joins and whose payload it re-throws on the joining thread via
/// [`resume_worker_panic`]: the worker captures its own location at the panic
/// site, and the joining thread restores that location into its own TLS slot
/// immediately before `resume_unwind`, so an outer [`catch_panic`] reports the
/// worker's panic site instead of the re-throw site.
pub struct WorkerPanic {
    payload: Box<dyn std::any::Any + Send>,
    location: Option<String>,
}

/// Run `f` on a worker thread, catching a panic as a [`WorkerPanic`] with the
/// worker's panic location attached.
///
/// The thread-local recording slot is cleared first so only `f`'s own panic
/// can supply the location. The worker itself does not unwind when this
/// returns `Err`; the caller must re-throw exactly once with
/// [`resume_worker_panic`].
pub fn catch_worker_panic<T>(f: impl FnOnce() -> T) -> Result<T, WorkerPanic> {
    ensure_location_hook();
    clear_recorded_location();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => Err(WorkerPanic {
            payload,
            location: take_recorded_location(),
        }),
    }
}

/// Re-throw a panic captured by [`catch_worker_panic`], preserving its original
/// panic location for an outer [`catch_panic`].
///
/// `resume_unwind` does not invoke the panic hook, so installing the captured
/// location in this thread's slot just before resuming makes the outer
/// [`catch_panic`] report the worker's panic site. This is the only path that
/// intentionally carries a position across a thread boundary.
pub fn resume_worker_panic(panic: WorkerPanic) -> ! {
    ensure_location_hook();
    let WorkerPanic { payload, location } = panic;
    LAST_PANIC_LOCATION.with(|slot| slot.set(location));
    std::panic::resume_unwind(payload)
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
        assert!(matches!(err, PdfukeiError::Panic { .. }));
        assert!(err.to_string().contains("hayro render boom"));
    }

    #[test]
    fn string_payload_becomes_panic_error_with_payload_message() {
        let err = catch_panic(|| {
            std::panic::panic_any("owned payload".to_string());
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::Panic { .. }));
        assert!(err.to_string().contains("owned payload"));
    }

    #[test]
    fn non_string_payload_falls_back_to_unknown_panic() {
        let err = catch_panic(|| {
            std::panic::panic_any(42_i32);
        })
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::Panic { .. }));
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

    #[test]
    fn same_thread_panic_records_its_position_in_the_structured_error() {
        // Position policy: the recorded position is the panic position on the
        // thread that catches — the `src/…:line:col` of the `panic!` site, as
        // the default hook would print it. The injection site here is this
        // file, so the loose `contains` assert is deterministic without
        // pinning a line number that would shift on every edit.
        let err = catch_panic(|| {
            panic!("located boom");
        })
        .unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "located boom");
        let location = location
            .as_deref()
            .expect("a same-thread injected panic must record its position");
        assert!(
            location.contains("panic_guard.rs") && location.contains(':'),
            "the recorded position must point at the panic site: {location}"
        );
        // The default stderr output is intentionally untouched by the
        // recording hook (it chains through to the previous hook); the
        // real-binary regression guard is the e2e print-panic contract in
        // tests/e2e/e2e_cli.rs, which asserts the default hook's
        // `failed printing to stdout` wording on stderr with this hook
        // installed.
    }

    #[test]
    fn panic_positions_never_cross_thread_boundaries() {
        // Policy: the hook records into the panicking thread's slot and each
        // catch reads only its own thread's slot. A worker thread's panic is
        // recorded on the worker; a later catch on the main thread can only
        // ever observe its own panic's position.
        let worker = std::thread::spawn(|| {
            let err = catch_panic(|| panic!("worker-side boom")).unwrap_err();
            let PdfukeiError::Panic { location, .. } = err else {
                panic!("expected PdfukeiError::Panic")
            };
            location
        });
        let worker_location = worker
            .join()
            .unwrap()
            .expect("the worker-side catch records its own panic");
        assert!(worker_location.contains("panic_guard.rs"));

        // The main thread's slot was never touched by the worker's panic.
        let ok: Result<(), PdfukeiError> = catch_panic(|| {});
        assert!(ok.is_ok());

        let err = catch_panic(|| panic!("main-side boom")).unwrap_err();
        let PdfukeiError::Panic { location, .. } = err else {
            panic!("expected PdfukeiError::Panic")
        };
        let main_location = location.expect("the main-side catch records its own panic");
        assert_ne!(
            worker_location, main_location,
            "positions are per-thread: the worker's panic site must not be attributed to the main thread"
        );
    }

    #[test]
    fn joined_worker_panic_carries_its_location_and_payload_to_the_catcher() {
        // Explicit opt-in path: the worker captures its own panic location and
        // payload; the joining thread restores the location and resumes the
        // unwind so the outer catch reports the worker's panic site.
        let worker_panic = std::thread::spawn(|| {
            catch_worker_panic(|| {
                panic!("worker captured boom");
            })
            .unwrap_err()
        })
        .join()
        .unwrap();

        let err = catch_panic(|| resume_worker_panic(worker_panic)).unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "worker captured boom");
        let location = location
            .as_deref()
            .expect("the worker's panic position must survive the join");
        assert!(
            location.contains("panic_guard.rs") && location.contains(':'),
            "the recorded position must point at the worker panic site: {location}"
        );
        // Display wording is unchanged by location propagation.
        assert_eq!(
            err.to_string(),
            "unexpected panic while processing: worker captured boom"
        );
    }

    #[test]
    fn joined_worker_panic_without_recorded_location_does_not_reuse_caller_slot() {
        // The explicit path never invents or leaks a position: restoring
        // `None` must clear the caller's stale slot too.
        let _ = catch_panic(|| panic!("earlier main boom"));
        let worker_panic = std::thread::spawn(|| {
            // Capture a real payload on a worker, then drop its location to
            // model a panic that happened before the hook could record one.
            let mut panic = catch_worker_panic(|| {
                panic!("worker boom");
            })
            .unwrap_err();
            panic.location = None;
            panic
        })
        .join()
        .unwrap();
        let err = catch_panic(|| resume_worker_panic(worker_panic)).unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "worker boom");
        assert_eq!(*location, None);
    }

    #[test]
    fn a_later_panic_gets_fresh_position_not_a_stale_one() {
        // The slot is cleared at entry, so a catch can only observe a
        // position from its own closure's panic — never one left by an
        // earlier panic on this thread.
        let _ = catch_panic(|| panic!("first boom"));
        let err = catch_panic(|| panic!("second boom")).unwrap_err();
        let PdfukeiError::Panic { message, location } = &err else {
            panic!("expected PdfukeiError::Panic, got {err:?}")
        };
        assert_eq!(message, "second boom");
        let location = location.as_deref().expect("second panic must record");
        assert!(
            !location.contains("first"),
            "a stale position must not leak into a later catch: {location}"
        );
    }
}
