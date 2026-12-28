//! Shared cooperative cancellation check for long-running pipeline stages.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::{PdfukeiError, Result};

/// Return [`PdfukeiError::CleanCancelled`] when `cancel` is set.
///
/// Every pipeline stage shares this check so cancellation status, ordering
/// (`Relaxed`), and the returned error variant/message stay identical.
pub(crate) fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn returns_ok_for_none_unset_and_cancelled_returns_clean_cancelled() {
        assert!(check_cancel(None).is_ok());

        let unset = AtomicBool::new(false);
        assert!(check_cancel(Some(&unset)).is_ok());

        let set = AtomicBool::new(true);
        let err = check_cancel(Some(&set)).unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));
        assert_eq!(err.to_string(), PdfukeiError::CleanCancelled.to_string());
    }

    #[test]
    fn observes_flag_set_from_another_thread_with_same_error() {
        let flag = Arc::new(AtomicBool::new(false));
        assert!(check_cancel(Some(flag.as_ref())).is_ok());

        let writer = Arc::clone(&flag);
        thread::spawn(move || writer.store(true, Ordering::Relaxed))
            .join()
            .unwrap();

        // Repeated checks (as called at every pipeline page boundary) produce the same error.
        for _ in 0..3 {
            let err = check_cancel(Some(flag.as_ref())).unwrap_err();
            assert!(matches!(err, PdfukeiError::CleanCancelled));
            assert_eq!(err.to_string(), "Scan cleanup was cancelled");
        }
    }
}
