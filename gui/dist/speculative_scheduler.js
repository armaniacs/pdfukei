// DOM-free speculative background scheduler (10s debounce + cancel coordination).
//
// Keeps the timing and cancellation state machine out of app.js so real
// behavior (debounce, reset, disable/enable, busy skip, cancellation) can be
// tested in Node with injected timers and IPC.

export const SPECULATIVE_DEBOUNCE_MS = 10000;

export function createSpeculativeScheduler({
  state,
  invoke,
  buildPayload = () => null,
  delayMs = SPECULATIVE_DEBOUNCE_MS,
  isEnabled = () => state?.guiPreferences?.speculativeBackground !== false,
  setTimeoutFn = globalThis.setTimeout,
  clearTimeoutFn = globalThis.clearTimeout,
  onError = () => {},
} = {}) {
  let timer = null;
  let lastEnabled = isEnabled() !== false;

  function hasInvoke() {
    return typeof invoke === "function";
  }

  function cancelPending() {
    if (timer !== null) {
      clearTimeoutFn(timer);
      timer = null;
      return true;
    }
    return false;
  }

  function invokeCancelForPath(path) {
    if (!hasInvoke() || !path) return false;
    Promise.resolve(invoke("cancel_speculative_job", { path })).catch(onError);
    return true;
  }

  function cancelForPath(path = state?.selectedPath) {
    cancelPending();
    return invokeCancelForPath(path);
  }

  function cancelAll() {
    cancelPending();
    if (!hasInvoke()) return false;
    Promise.resolve(invoke("cancel_speculative_job_all")).catch(onError);
    return true;
  }

  function schedule() {
    cancelPending();
    if (!hasInvoke()) return false;
    const enabled = isEnabled() !== false;
    lastEnabled = enabled;
    if (!enabled) {
      invokeCancelForPath(state?.selectedPath);
      return false;
    }
    timer = setTimeoutFn(() => {
      timer = null;
      if (state?.busy) return;
      if (isEnabled() === false) return;
      const item = state?.queue?.find((q) => q.path === state.selectedPath);
      if (!item?.inspection) return;
      let payload;
      try {
        payload = buildPayload(item);
      } catch (err) {
        onError(err);
        return;
      }
      if (!payload) return;
      Promise.resolve(invoke("schedule_speculative_job", payload)).catch(onError);
    }, delayMs);
    return true;
  }

  function reschedule() {
    cancelPending();
    const cancelled = invokeCancelForPath(state?.selectedPath);
    const scheduled = schedule();
    return { cancelled, scheduled };
  }

  function setEnabled(enabled) {
    const next = enabled !== false;
    if (!next) {
      const hadPending = cancelPending();
      if (!lastEnabled) return false;
      lastEnabled = false;
      if (!hasInvoke()) return false;
      Promise.resolve(invoke("cancel_speculative_job_all")).catch(onError);
      return true;
    }
    const wasDisabled = !lastEnabled;
    lastEnabled = true;
    if (wasDisabled) {
      schedule();
      return true;
    }
    return false;
  }

  function syncEnabled() {
    lastEnabled = isEnabled() !== false;
    return lastEnabled;
  }

  function dispose() {
    cancelPending();
    lastEnabled = false;
    if (!hasInvoke()) return false;
    Promise.resolve(invoke("cancel_speculative_job_all")).catch(onError);
    return true;
  }

  return {
    schedule,
    reschedule,
    setEnabled,
    syncEnabled,
    cancelForPath,
    cancelAll,
    cancelPending,
    dispose,
    isPending: () => timer !== null,
  };
}
