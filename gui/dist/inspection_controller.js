// DOM-free inspection request coordinator (zero-build ES module).
//
// Owns per-item request generations, in-flight Promise sharing and debounced
// option-change re-inspection so stale IPC responses can never overwrite newer
// state. DOM rendering and preview loading are injected via callbacks.

import { pruneCleanState, toCleanBackendPayload } from "./clean_controls.js";
import { recalcInspectionCounts } from "./queue.js";

export const REINSPECT_DEBOUNCE_MS = 220;

const noop = () => {};

export function createInspectionController({
  state,
  invoke,
  callbacks = {},
  debounceMs = REINSPECT_DEBOUNCE_MS,
  setTimeoutFn = globalThis.setTimeout,
  clearTimeoutFn = globalThis.clearTimeout,
} = {}) {
  const cb = {
    onQueueChanged: noop,
    onDirectionChanged: noop,
    onLog: noop,
    onInspectionSettled: noop,
    onReinspected: async () => {},
    onError: noop,
    ...callbacks,
  };
  let reinspectTimer = null;

  function bumpGeneration(item) {
    item.inspectSeq = (item.inspectSeq ?? 0) + 1;
    return item.inspectSeq;
  }

  function invalidateItem(item, { status = "queued" } = {}) {
    if (!item) return;
    bumpGeneration(item);
    item.inspectInFlight = null;
    item.inspection = null;
    item.inspectionInvalidated = true;
    if (status !== null) {
      item.status = status;
      item.error = null;
    }
  }

  function invalidateAll({ status = "queued" } = {}) {
    for (const item of state.queue) {
      invalidateItem(item, { status });
    }
  }

  function inspectItem(item, { force = false } = {}) {
    if (!item) return Promise.resolve({ applied: false, stale: false, noop: true });
    if (!invoke) {
      return Promise.resolve({ applied: false, stale: false, noop: true });
    }
    if (!force) {
      if (item.inspectInFlight) return item.inspectInFlight;
      if (item.inspection && !item.inspectionInvalidated) {
        return Promise.resolve({ applied: true, stale: false, inspection: item.inspection });
      }
    }

    const seq = bumpGeneration(item);
    item.inspectionInvalidated = true;
    item.inspection = null;
    item.inspectInFlight = null;
    item.status = "inspecting";
    item.error = null;
    cb.onQueueChanged();

    let requestPromise;
    requestPromise = Promise.resolve().then(async () => {
      let res;
      try {
        res = await invoke("inspect_pdf_file", {
          path: item.path,
          options: state.options,
          pageOverrides: item.overrides,
          cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
        });
      } catch (err) {
        if (item.inspectSeq !== seq) {
          return { applied: false, stale: true };
        }
        item.status = "error";
        item.error = String(err);
        cb.onLog(`[検査エラー] ${item.name}: ${err}`, "error");
        cb.onInspectionSettled(item);
        return { applied: false, stale: false, error: err };
      } finally {
        if (item.inspectSeq === seq && item.inspectInFlight === requestPromise) {
          item.inspectInFlight = null;
        }
      }

      if (item.inspectSeq !== seq) {
        return { applied: false, stale: true };
      }
      item.inspection = res;
      item.inspectionInvalidated = false;
      recalcInspectionCounts(item);
      state.cleanControls = pruneCleanState(state.cleanControls, item.path, {
        inputPages: res.inputPages,
        outputPages: res.outputPages,
      });
      for (const key of Object.keys(state.selectedOutputPages ?? {})) {
        if (key.startsWith(`${item.path}::`)) delete state.selectedOutputPages[key];
      }
      item.status = item.outputPath ? "done" : "ready";
      cb.onInspectionSettled(item);
      return { applied: true, stale: false, inspection: res };
    });
    item.inspectInFlight = requestPromise;
    return requestPromise;
  }

  function ensureInspected(item) {
    if (!item) return Promise.resolve({ applied: false, stale: false, noop: true });
    if (item.inspection && !item.inspectionInvalidated && !item.inspectInFlight) {
      return Promise.resolve({ applied: true, stale: false, inspection: item.inspection });
    }
    return inspectItem(item);
  }

  async function runReinspect() {
    const selected = state.queue.find((q) => q.path === state.selectedPath);
    if (!selected) return;
    for (const item of state.queue) {
      if (item === selected) {
        invalidateItem(item, { status: null });
      } else {
        invalidateItem(item, { status: "queued" });
      }
    }
    cb.onQueueChanged();
    cb.onDirectionChanged();
    const outcome = await inspectItem(selected, { force: true });
    if (outcome?.stale) return;
    if (state.selectedPath !== selected.path) return;
    await cb.onReinspected(selected);
  }

  function scheduleReinspect() {
    cancelReinspect();
    if (!invoke) return false;
    reinspectTimer = setTimeoutFn(() => {
      reinspectTimer = null;
      return runReinspect().catch((err) => {
        try {
          cb.onError(err);
        } catch {
          // Never let error reporting surface as an unhandled rejection.
        }
      });
    }, debounceMs);
    return true;
  }

  function cancelReinspect() {
    if (reinspectTimer === null) return false;
    clearTimeoutFn(reinspectTimer);
    reinspectTimer = null;
    return true;
  }

  return {
    inspectItem,
    ensureInspected,
    invalidateItem,
    invalidateAll,
    scheduleReinspect,
    cancelReinspect,
    runReinspect,
    isReinspectScheduled: () => reinspectTimer !== null,
  };
}
