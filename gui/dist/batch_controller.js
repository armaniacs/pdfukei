// Batch execution and progress display controllers (DOM-free except injected UI callbacks).

import {
  buildBatchAiParams,
  buildBatchOcrParams,
  buildRenameOverrides,
  buildTextOverrides,
  formatElapsedProgressMessage,
} from "./ai_metadata.js";
import { toCleanBackendPayload } from "./clean_controls.js";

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
    const fileIndex =
      payload.stage === "done" || payload.stage === "error"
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
    if (payload.stage === "ai" || payload.stage === "save") {
      startTicker(payload.message);
    }
  }

  function finish(result) {
    stopTicker();
    ui.setBar(100);
    ui.setPercent("100%");
    ui.setLabel(`完了: 成功 ${result.succeeded} / 失敗 ${result.failed}`);
  }

  function error() {
    stopTicker();
    ui.setLabel("エラーが発生しました");
  }

  return {
    begin,
    update,
    finish,
    error,
    startTicker,
    stopTicker,
    isTicking: () => tickerId !== null,
  };
}

export function createBatchController({
  state,
  invoke,
  appendLog,
  renderQueue,
  progress,
  sessionKey = () => "",
  beforeRun = () => {},
}) {
  async function runBatchSplit() {
    if (state.busy || state.queue.length === 0 || !invoke) return;
    beforeRun();
    state.busy = true;
    progress.stopTicker();
    renderQueue();

    progress.begin();
    appendLog(`=== 一括分割開始 (${state.queue.length} ファイル) ===`, "heading");

    try {
      const payload = buildBatchPayload(state, { sessionKey: sessionKey() });
      const res = await invoke("process_batch", payload);

      for (const fileRes of res.results) {
        const q = state.queue.find((item) => item.path === fileRes.inputPath);
        if (q) {
          q.status = fileRes.ok ? "done" : "error";
          q.outputPath = fileRes.outputPath;
          q.error = fileRes.error;
        }

        if (fileRes.ok) {
          appendLog(
            `[完了] ${fileRes.fileName}: ${fileRes.inputPages}p -> ${fileRes.outputPages}p (${fileRes.splitCount}見開き分割) -> ${fileRes.outputPath}`,
            "heading"
          );
          for (const line of fileRes.logs) {
            appendLog(`  ${line}`, line.includes("SPLIT") ? "split" : "keep");
          }
        } else {
          appendLog(`[失敗] ${fileRes.fileName}: ${fileRes.error}`, "error");
        }
      }

      progress.finish(res);
    } catch (err) {
      progress.error();
      appendLog(`実行エラー: ${err}`, "error");
    } finally {
      progress.stopTicker();
      state.busy = false;
      renderQueue();
    }
  }

  return {
    runBatchSplit,
    buildPayload: () => buildBatchPayload(state, { sessionKey: sessionKey() }),
  };
}
