// Queue list rendering, file selection, and direction-status workflow
// (zero-build ES module).
//
// Pure queue/status helpers are exported for direct Node testing; DOM-bound
// queue management lives in `createQueueView` with injected state, elements,
// and sibling controllers. Reuses `queue.js` helpers without duplicating them.

import {
  clearTextDecision,
  extractOutputFilename,
  setTextDecision,
} from "./ai_metadata.js";
import { createCleanState, removeFileCleanState } from "./clean_controls.js";
import { basename, getEffectiveRtl } from "./queue.js";

export function selectedItemFromState(state) {
  return state.queue.find((q) => q.path === state.selectedPath);
}

export function selectedPageFromState(state, item = selectedItemFromState(state)) {
  return item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
}

export function formatDirectionStatus(item, directionMode = "auto") {
  if (directionMode === "rtl") {
    return "手動指定: 右開き（縦書き・漫画: 右 → 左）";
  }
  if (directionMode === "ltr") {
    return "手動指定: 左開き（横書き: 左 → 右）";
  }
  if (item?.inspection?.directionReason) {
    return item.inspection.directionReason;
  }
  return "PDFを読み込むと縦書き・横書きを自動判定します";
}

export function formatQueueItemMeta(item, directionMode = "auto") {
  const ovCount = Object.keys(item.overrides ?? {}).length;
  const ovNote = ovCount > 0 ? ` / 手動${ovCount}p` : "";
  const textCount = item.inspection?.textLayer?.pagesWithText ?? 0;
  const textNote = textCount > 0 ? ` / テキスト ${textCount}p` : "";
  if (item.error) {
    return `エラー: ${item.error}`;
  }
  if (item.status === "inspecting") {
    return "判定中…";
  }
  if (item.status === "done" && item.inspection) {
    return `完了: ${item.inspection.inputPages}p → ${item.inspection.outputPages}p${ovNote}${textNote}`;
  }
  if (item.inspection) {
    const dirTag = getEffectiveRtl(item, directionMode) ? "右開き" : "左開き";
    return `${item.inspection.inputPages}p → ${item.inspection.outputPages}p (${dirTag}${ovNote})${textNote}`;
  }
  return "待機中";
}

/**
 * Append unique PDF paths into `state.queue` and return the first added path
 * (or null when nothing new was added).
 */
export function appendPdfPaths(state, paths) {
  const pdfPaths = paths.filter((p) => typeof p === "string" && p.toLowerCase().endsWith(".pdf"));
  if (pdfPaths.length === 0) return null;

  let firstAdded = null;
  for (const p of pdfPaths) {
    if (state.queue.some((item) => item.path === p)) continue;
    state.queue.push({
      path: p,
      name: basename(p),
      status: "queued",
      inspection: null,
      overrides: {},
      outputPath: null,
      error: null,
    });
    if (!firstAdded) firstAdded = p;
  }
  return firstAdded;
}

export function createQueueView({
  state,
  el,
  invoke,
  isWindows = false,
  appendLog = () => {},
  inspectionController,
  speculativeScheduler,
  previewController,
  callbacks = {},
  documentRef = typeof document !== "undefined" ? document : undefined,
} = {}) {
  const {
    refreshSuggestProgress = () => {},
    updatePreviewControls = () => {},
    loadCurrentPagePreview = () => {},
    clearPreview = () => {},
  } = callbacks;

  function selectedItem() {
    return selectedItemFromState(state);
  }

  function selectedPage(item = selectedItem()) {
    return selectedPageFromState(state, item);
  }

  function updateDirectionStatus() {
    el.directionStatus.textContent = formatDirectionStatus(
      selectedItem(),
      state.options.directionMode
    );
  }

  function renderQueue() {
    el.queueCount.textContent = `(${state.queue.length})`;
    el.btnClearQueue.disabled = state.queue.length === 0 || state.busy;
    el.btnRun.disabled = state.queue.length === 0 || state.busy;
    refreshSuggestProgress();

    el.fileQueue.innerHTML = "";
    if (state.queue.length === 0) {
      const li = documentRef.createElement("li");
      li.className = "queue-empty";
      li.textContent = "PDFを追加すると自動で判定・プレビューします";
      el.fileQueue.appendChild(li);
      return;
    }

    for (const item of state.queue) {
      const li = documentRef.createElement("li");
      li.className = "queue-item";
      if (item.path === state.selectedPath) {
        li.classList.add("selected");
      }

      const outputName = extractOutputFilename(item.outputPath);

      const main = documentRef.createElement("div");
      main.className = "queue-item-main";
      main.title = outputName ? `${item.path}\n出力: ${item.outputPath}` : item.path;

      const name = documentRef.createElement("div");
      name.className = "queue-item-name";
      if (outputName) {
        name.classList.add("has-output");
        const srcSpan = documentRef.createElement("span");
        srcSpan.className = "queue-item-source";
        srcSpan.textContent = item.name;
        const arrow = documentRef.createElement("span");
        arrow.className = "queue-item-arrow";
        arrow.setAttribute("aria-hidden", "true");
        arrow.textContent = "→";
        const outSpan = documentRef.createElement("span");
        outSpan.className = "queue-item-output";
        outSpan.textContent = outputName;
        outSpan.title = item.outputPath;
        name.appendChild(srcSpan);
        name.appendChild(arrow);
        name.appendChild(outSpan);
      } else {
        name.textContent = item.name;
      }

      const meta = documentRef.createElement("div");
      meta.className = "queue-item-meta";
      meta.textContent = formatQueueItemMeta(item, state.options.directionMode);

      main.appendChild(name);
      main.appendChild(meta);

      const actions = documentRef.createElement("div");
      actions.className = "queue-item-actions";

      if (item.outputPath) {
        const btnFinder = documentRef.createElement("button");
        btnFinder.type = "button";
        btnFinder.className = "text-action";
        btnFinder.textContent = isWindows ? "Explorer" : "Finder";
        btnFinder.title = isWindows ? "出力PDFをエクスプローラーで表示" : "出力PDFをFinderで表示";
        btnFinder.addEventListener("click", (e) => {
          e.stopPropagation();
          invoke?.("reveal_in_finder", { path: item.outputPath }).catch((err) => {
            appendLog(`${isWindows ? "Explorer" : "Finder"}表示エラー: ${err}`, "error");
          });
        });
        actions.appendChild(btnFinder);
      }

      const textCount = item.inspection?.textLayer?.pagesWithText ?? 0;
      if (textCount > 0) {
        const textSelect = documentRef.createElement("select");
        textSelect.className = "text-decision";
        textSelect.title = "このファイルのテキスト層の扱い";
        textSelect.setAttribute("aria-label", `${item.name} のテキスト層の扱い`);
        textSelect.disabled = state.busy;
        for (const [value, label] of [
          ["auto", "全体設定に従う"],
          ["keep", "残す"],
          ["replace", "置き換える"],
        ]) {
          const opt = documentRef.createElement("option");
          opt.value = value;
          opt.textContent = label;
          textSelect.appendChild(opt);
        }
        textSelect.value = state.textDecisions[item.path] ?? "auto";
        textSelect.addEventListener("click", (e) => e.stopPropagation());
        textSelect.addEventListener("change", (e) => {
          e.stopPropagation();
          const mode = e.target.value;
          if (mode === "keep" || mode === "replace") {
            state.textDecisions = setTextDecision(state.textDecisions, item.path, mode);
          } else {
            state.textDecisions = clearTextDecision(state.textDecisions, item.path);
          }
          renderQueue();
        });
        actions.appendChild(textSelect);
      }

      const btnRemove = documentRef.createElement("button");
      btnRemove.type = "button";
      btnRemove.className = "icon-remove";
      btnRemove.textContent = "×";
      btnRemove.setAttribute("aria-label", `${item.name} を削除`);
      btnRemove.disabled = state.busy;
      btnRemove.addEventListener("click", (e) => {
        e.stopPropagation();
        removeFile(item.path);
      });
      actions.appendChild(btnRemove);

      li.appendChild(main);
      li.appendChild(actions);
      li.addEventListener("click", () => {
        selectFile(item.path).catch((err) => {
          appendLog(`[ファイル選択エラー] ${err}`, "error");
        });
      });
      el.fileQueue.appendChild(li);
    }
  }

  async function addFiles(paths) {
    const firstAdded = appendPdfPaths(state, paths);
    if (!paths.some((p) => typeof p === "string" && p.toLowerCase().endsWith(".pdf"))) {
      return;
    }

    renderQueue();

    if (firstAdded) {
      await selectFile(firstAdded);
    }
  }

  function removeFile(path) {
    speculativeScheduler.cancelForPath(path);
    const removed = state.queue.find((item) => item.path === path);
    if (removed) inspectionController.invalidateItem(removed);
    state.queue = state.queue.filter((item) => item.path !== path);
    state.cleanControls = removeFileCleanState(state.cleanControls, path);
    previewController.removePathFromCache(path);
    for (const key of Object.keys(state.selectedOutputPages)) {
      if (key.startsWith(`${path}::`)) delete state.selectedOutputPages[key];
    }
    for (const key of [...state.dewarpEstimates.keys()]) {
      if (key.startsWith(`${path}::`)) state.dewarpEstimates.delete(key);
    }
    if (state.selectedPath === path) {
      state.selectedPath = state.queue[0]?.path ?? null;
      state.currentPage = 1;
    }
    renderQueue();
    updateDirectionStatus();
    if (state.selectedPath) {
      selectFile(state.selectedPath).catch((err) => {
        appendLog(`[ファイル選択エラー] ${err}`, "error");
      });
    } else {
      clearPreview();
    }
  }

  function clearQueue() {
    speculativeScheduler.cancelAll();
    inspectionController.cancelReinspect();
    inspectionController.invalidateAll();
    state.queue = [];
    state.selectedPath = null;
    previewController.clearCache();
    state.cleanControls = createCleanState();
    state.dewarpEstimates.clear();
    renderQueue();
    updateDirectionStatus();
    clearPreview();
  }

  async function selectFile(path) {
    if (state.selectedPath !== path) state.previewComparePos = 50;
    state.selectedPath = path;
    state.currentPage = 1;
    renderQueue();

    const item = state.queue.find((q) => q.path === path);
    if (!item) return;

    let outcome;
    if (!item.inspection || item.inspectionInvalidated) {
      outcome = await inspectionController.ensureInspected(item);
    }
    if (state.selectedPath === path && outcome?.stale !== true) {
      updateDirectionStatus();
      updatePreviewControls();
      await loadCurrentPagePreview();
    }
  }

  function bindEvents() {
    el.btnClearQueue.addEventListener("click", () => clearQueue());
  }

  return {
    selectedItem,
    selectedPage,
    updateDirectionStatus,
    renderQueue,
    addFiles,
    removeFile,
    clearQueue,
    selectFile,
    bindEvents,
  };
}
