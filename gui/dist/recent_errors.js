// Shared recorder for diagnostic error lines (zero-build ES module,
// DOM-independent).
//
// Error log lines must reach state.recentErrors no matter which append path
// rendered them: the per-line appendLog path and the bulk appendLogEntries
// path (batch results) both record through this single helper, so the report
// dialog (state.recentErrors.slice(-5)) keeps its diagnostics even when every
// file in a batch failed. Centralizing push + cap here keeps the 20-entry
// arithmetic in exactly one place.

/**
 * Append one raw error text to `recentErrors` as a string, keeping at most
 * the 20 most recent entries (oldest dropped first). Entry objects are never
 * stored: the report dialog expects plain strings.
 */
export function recordRecentError(recentErrors, text) {
  recentErrors.push(String(text));
  if (recentErrors.length > 20) {
    recentErrors.splice(0, recentErrors.length - 20);
  }
}
