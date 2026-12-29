// Batch execution and progress display controllers (DOM-free except injected UI callbacks).

import {
  buildBatchAiParams,
  buildBatchOcrParams,
  buildRenameOverrides,
  buildTextOverrides,
  formatElapsedProgressMessage,
} from "./ai_metadata.js";
import { toCleanBackendPayload } from "./clean_controls.js";

/**
 * Batch stage vocabulary shared with the Rust `BatchStage` enum
 * (gui/src-tauri/src/batch.rs, pinned there via `as_str()`). The IPC values
 * are part of the contract; tests/batch_stage_boundary.test.mjs guards that
 * both sides stay in sync. Branch on these constants, never on raw literals.
 */
export const BATCH_STAGE = Object.freeze({
  processing: "processing",
  ocr: "ocr",
  model: "model",
  ai: "ai",
  save: "save",
  done: "done",
  error: "error",
});

const TERMINAL_STAGES = new Set([BATCH_STAGE.done, BATCH_STAGE.error]);
const TICKER_STAGES = new Set([BATCH_STAGE.ai, BATCH_STAGE.save]);

export function buildBatchPayload(state, { sessionKey = "" } = {}) {
  const files = state.queue.map((item) => item.path);
  const fileOverrides = {};
  const cleanFileOverrides = {};
  for (const item of state.queue) {
    if (Object.keys(item.overrides).length > 0) {
      fileOverrides[item.path] = item.overrides;
    }
    const cleanPayload = toCleanBackendPayload(state.cleanControls, item.path);
    if (
      Object.keys(cleanPayload.rotatePages).length > 0 ||
      Object.keys(cleanPayload.pageOverrides).length > 0
    ) {
      cleanFileOverrides[item.path] = cleanPayload;
    }
  }
  return {
    files,
    outputDir: state.outputDir,
    options: state.options,
    fileOverrides,
    cleanFileOverrides,
    force: state.allowOverwrite === true,
    ocr: buildBatchOcrParams(state.aiSettings.ocr),
    ai: buildBatchAiParams({
      ai: state.aiSettings.ai,
      sessionKey,
      renameOverrides: buildRenameOverrides(state.renameDecisions),
    }),
    forceOcrOverrides: buildTextOverrides(state.textDecisions),
  };
}

export function computeProgressPercent(payload) {
  if (!payload) return 0;
  if (typeof payload.percent === "number" && Number.isFinite(payload.percent)) {
    return Math.max(0, Math.min(100, Math.round(payload.percent)));
  }
  if (payload.totalFiles > 0) {
    const fileIndex = TERMINAL_STAGES.has(payload.stage)
      ? payload.fileIndex
      : Math.max(0, payload.fileIndex - 1);
    return Math.round((fileIndex / payload.totalFiles) * 100);
  }
  return 0;
}

export function createProgressController({
  ui,
  now = () => Date.now(),
  setIntervalFn = (fn, ms) => globalThis.setInterval(fn, ms),
  clearIntervalFn = (id) => globalThis.clearInterval(id),
  formatElapsed = formatElapsedProgressMessage,
} = {}) {
  let tickerId = null;
  let tickerBase = "";
  let tickerStartedAt = 0;

  function stopTicker() {
    if (tickerId !== null) {
      clearIntervalFn(tickerId);
      tickerId = null;
    }
  }

  function startTicker(message) {
    stopTicker();
    tickerBase = message;
    tickerStartedAt = now();
    tickerId = setIntervalFn(() => {
      const elapsed = Math.floor((now() - tickerStartedAt) / 1000);
      ui.setLabel(formatElapsed(tickerBase, elapsed));
    }, 1000);
  }

  function begin() {
    stopTicker();
    ui.setVisible(true);
    ui.setBar(0);
    ui.setPercent("0%");
    ui.setLabel("処理を開始しています…");
  }

  function update(payload) {
    if (!payload) return;
    stopTicker();
    const pct = computeProgressPercent(payload);
    ui.setVisible(true);
    ui.setBar(pct);
    ui.setPercent(`${pct}%`);
    ui.setLabel(payload.message);
    if (TICKER_STAGES.has(payload.stage)) {
      startTicker(payload.message);
    }
  }

  function finish(result) {
    stopTicker();
    ui.setBar(100);
    ui.setPercent("100%");
    ui.setLabel(`完了: 成功 ${result.succeeded} / 失敗 ${result.failed}`);
  }

  function stopped(result) {
    stopTicker();
    ui.setBar(100);
    ui.setPercent("100%");
    ui.setLabel(`停止しました: 成功 ${result.succeeded} / 失敗 ${result.failed}`);
  }

  function error() {
    stopTicker();
    ui.setLabel("エラーが発生しました");
  }

  return {
    begin,
    update,
    finish,
    stopped,
    error,
    startTicker,
    stopTicker,
    isTicking: () => tickerId !== null,
  };
}

/**
 * Log kind for one page's result line, derived from the structured page
 * action (`SplitDecision::action_code()` on the Rust side, carried by
 * `FileProcessResult.pageActions`). Vertical spreads report `split_tb`,
 * which the legacy substring rule also colored as a split; every other
 * action keeps the default kind. Unknown codes stay safe (keep).
 */
export function logKindForPageAction(action) {
  return action === "split" || action === "split_tb" ? "split" : "keep";
}

/**
 * Append one file's result logs. `logs` is human-readable display text only;
 * the backend always provides structured `pageActions`
 * (`{ pageNumber, action, logIndex }`, serialized even for failed files),
 * so each line's kind comes from the action mapped at its `logIndex` and
 * incidental "SPLIT" substrings in the display wording can never
 * misclassify a line. A result without the field is treated defensively:
 * every line keeps the default kind (no display-text parsing).
 */
export function appendFileLogEntries(entries, fileRes) {
  const pageActions = Array.isArray(fileRes.pageActions)
    ? fileRes.pageActions
    : null;
  if (pageActions) {
    const actionByLogIndex = new Map();
    for (const pa of pageActions) {
      if (pa && typeof pa.logIndex === "number") {
        actionByLogIndex.set(pa.logIndex, pa.action);
      }
    }
    for (let i = 0; i < fileRes.logs.length; i++) {
      const action = actionByLogIndex.get(i);
      entries.push({
        text: `  ${fileRes.logs[i]}`,
        kind:
          action !== undefined ? logKindForPageAction(action) : "keep",
      });
    }
    return;
  }
  // Defensive: a result without pageActions never re-parses display text.
  for (const line of fileRes.logs) {
    entries.push({
      text: `  ${line}`,
      kind: "keep",
    });
  }
}

export function createBatchController({
  state,
  invoke,
  appendLog,
  appendLogEntries = null,
  renderQueue,
  progress,
  sessionKey = () => "",
  beforeRun = () => {},
  ui = {},
}) {
  // Result logs of one batch run: either one bulk append (fragment on the
  // app.js side, single scrollTop update) or the legacy per-line fallback.
  function appendBatchLogEntries(entries) {
    if (entries.length === 0) return;
    if (typeof appendLogEntries === "function") {
      appendLogEntries(entries);
      return;
    }
    for (const entry of entries) {
      appendLog(entry.text, entry.kind);
    }
  }

  // Set when the user pressed the stop button during the current run; the
  // next terminal update labels the run as stopped instead of finished.
  let stopRequested = false;

  /**
   * Ask the backend to stop the running batch (`cancel_batch` IPC). The
   * in-progress file turns into the CleanCancelled per-file error and
   * unstarted files are never processed; already-finished files keep their
   * results.
   */
  async function stopBatch() {
    if (!state.busy || !invoke) return;
    try {
      // cancel_batch returns false when the backend batch has already settled
      // (e.g. the user just finished and the result is still in flight), so
      // only an accepted request (true) marks the run as stopped.
      const accepted = await invoke("cancel_batch");
      if (!accepted) return;
      stopRequested = true;
      appendLog("停止を要求しました。進行中のファイルを中断します…", "keep");
    } catch (err) {
      appendLog(`停止に失敗しました: ${err}`, "error");
    }
  }

  async function runBatchSplit() {
    if (state.busy || state.queue.length === 0 || !invoke) return;
    beforeRun();
    state.busy = true;
    stopRequested = false;
    progress.stopTicker();
    renderQueue();

    progress.begin();
    ui.setStopVisible?.(true);
    appendLog(`=== 一括分割開始 (${state.queue.length} ファイル) ===`, "heading");

    try {
      const payload = buildBatchPayload(state, { sessionKey: sessionKey() });
      const res = await invoke("process_batch", payload);

      const entries = [];
      for (const fileRes of res.results) {
        const q = state.queue.find((item) => item.path === fileRes.inputPath);
        if (q) {
          q.status = fileRes.ok ? "done" : "error";
          q.outputPath = fileRes.outputPath;
          q.error = fileRes.error;
        }

        if (fileRes.ok) {
          entries.push({
            text: `[完了] ${fileRes.fileName}: ${fileRes.inputPages}p -> ${fileRes.outputPages}p (${fileRes.splitCount}見開き分割) -> ${fileRes.outputPath}`,
            kind: "heading",
          });
          appendFileLogEntries(entries, fileRes);
        } else {
          entries.push({
            text: `[失敗] ${fileRes.fileName}: ${fileRes.error}`,
            kind: "error",
          });
        }
      }
      appendBatchLogEntries(entries);

      if (stopRequested && typeof progress.stopped === "function") {
        progress.stopped(res);
      } else {
        progress.finish(res);
      }
    } catch (err) {
      progress.error();
      appendLog(`実行エラー: ${err}`, "error");
    } finally {
      progress.stopTicker();
      stopRequested = false;
      ui.setStopVisible?.(false);
      state.busy = false;
      renderQueue();
    }
  }

  return {
    runBatchSplit,
    stopBatch,
    buildPayload: () => buildBatchPayload(state, { sessionKey: sessionKey() }),
  };
}
