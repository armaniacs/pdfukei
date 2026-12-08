// pdfukei Tauri v2 frontend (zero-build ES module)

import { DEFAULT_OPTIONS, loadSettings, saveSettings } from "./settings.js";
import {
  buildIssueBody,
  detectOsInfo,
} from "./report.js";

const tauri = window.__TAURI__;
const invoke = tauri?.core?.invoke;
const listen = tauri?.event?.listen;
const dialog = tauri?.dialog;
const isWindows = navigator.userAgent.includes("Windows");

const state = {
  /** @type {Array<{path: string, name: string, status: string, inspection: any, overrides: Record<number, "split"|"keep">, outputPath: string|null, error: string|null}>} */
  queue: [],
  selectedPath: null,
  currentPage: 1,
  filter: "all",
  outputDir: null,
  busy: false,
  options: { ...DEFAULT_OPTIONS },
  /**
   * Allow overwriting existing outputs for the next batch run.
   * Session-only safety switch: never persisted, never part of
   * `state.options`, always defaults to false (refuse to overwrite).
   */
  allowOverwrite: false,
  /** Backend CPU arch (e.g. "aarch64"), filled at startup; null in browser. */
  systemArch: null,
  /** Recent raw error strings for issue reports (capped, redacted at build time). */
  recentErrors: [],
  /** Cache rendered PNG data URLs by `${path}::${pageNumber}` */
  previewCache: new Map(),
};

// DOM references
const el = {
  appVersion: document.getElementById("app-version"),
  dropzone: document.getElementById("dropzone"),
  btnClearQueue: document.getElementById("btn-clear-queue"),
  btnResetOptions: document.getElementById("btn-reset-options"),
  btnChooseOutput: document.getElementById("btn-choose-output"),
  btnResetOutput: document.getElementById("btn-reset-output"),
  optOverwrite: document.getElementById("opt-overwrite"),
  outputDirLabel: document.getElementById("output-dir-label"),
  queueCount: document.getElementById("queue-count"),
  fileQueue: document.getElementById("file-queue"),

  directionGroup: document.getElementById("direction-group"),
  directionStatus: document.getElementById("direction-status"),
  optVisual: document.getElementById("opt-visual"),
  optDropBlank: document.getElementById("opt-drop-blank"),
  optRatio: document.getElementById("opt-ratio"),
  optOverlap: document.getElementById("opt-overlap"),
  optGutter: document.getElementById("opt-gutter"),
  gutterRow: document.getElementById("gutter-row"),
  valRatio: document.getElementById("val-ratio"),
  valOverlap: document.getElementById("val-overlap"),
  valGutter: document.getElementById("val-gutter"),

  progressBox: document.getElementById("progress-box"),
  progressLabel: document.getElementById("progress-label"),
  progressPercent: document.getElementById("progress-percent"),
  progressBar: document.getElementById("progress-bar"),
  btnRun: document.getElementById("btn-run"),

  tabPreview: document.getElementById("tab-preview"),
  tabLogs: document.getElementById("tab-logs"),
  panelPreview: document.getElementById("panel-preview"),
  panelLogs: document.getElementById("panel-logs"),
  summaryStrip: document.getElementById("summary-strip"),
  summaryFile: document.getElementById("summary-file"),
  summaryCounts: document.getElementById("summary-counts"),

  btnPrevPage: document.getElementById("btn-prev-page"),
  btnNextPage: document.getElementById("btn-next-page"),
  pageSelect: document.getElementById("page-select"),
  pageFilterGroup: document.getElementById("page-filter-group"),
  verdictBanner: document.getElementById("page-verdict-banner"),
  verdictStatus: document.getElementById("verdict-status"),
  verdictReason: document.getElementById("verdict-reason"),
  verdictMeta: document.getElementById("verdict-meta"),
  pageOverrideGroup: document.getElementById("page-override-group"),

  previewEmpty: document.getElementById("preview-empty"),
  previewLoading: document.getElementById("preview-loading"),
  previewCanvasWrap: document.getElementById("preview-canvas-wrap"),
  previewImg: document.getElementById("preview-img"),
  splitOverlay: document.getElementById("split-overlay"),
  overlapBand: document.getElementById("overlap-band"),
  dropMask: document.getElementById("drop-mask"),
  cropMarkTop: document.getElementById("crop-mark-top"),
  splitLine: document.getElementById("split-line"),
  cropMarkBottom: document.getElementById("crop-mark-bottom"),
  badgeLeft: document.getElementById("badge-left"),
  badgeRight: document.getElementById("badge-right"),

  logContainer: document.getElementById("log-container"),
  btnClearLogs: document.getElementById("btn-clear-logs"),

  btnReport: document.getElementById("btn-report"),
  reportDialog: document.getElementById("report-dialog"),
  reportDiagnostics: document.getElementById("report-diagnostics"),
  reportUserText: document.getElementById("report-user-text"),
  reportBodyText: document.getElementById("report-body-text"),
  reportFallback: document.getElementById("report-fallback"),
  btnReportOpen: document.getElementById("btn-report-open"),
  btnReportCancel: document.getElementById("btn-report-cancel"),
};

let reinspectTimer = null;

function basename(path) {
  return path.split(/[\\/]/).pop() || path;
}

function appendLog(text, kind = "keep") {
  if (kind === "error") {
    state.recentErrors.push(String(text));
    if (state.recentErrors.length > 20) {
      state.recentErrors.splice(0, state.recentErrors.length - 20);
    }
  }
  const div = document.createElement("div");
  div.className = `log-line log-${kind}`;
  div.textContent = text;
  el.logContainer.appendChild(div);
  el.logContainer.scrollTop = el.logContainer.scrollHeight;
}

function setActiveTab(tabName) {
  const isPreview = tabName === "preview";
  el.tabPreview.classList.toggle("active", isPreview);
  el.tabPreview.setAttribute("aria-selected", String(isPreview));
  el.tabLogs.classList.toggle("active", !isPreview);
  el.tabLogs.setAttribute("aria-selected", String(!isPreview));
  el.panelPreview.hidden = !isPreview;
  el.panelLogs.hidden = isPreview;
}

function getEffectiveRtl(item) {
  if (state.options.directionMode === "rtl") return true;
  if (state.options.directionMode === "ltr") return false;
  return Boolean(item?.inspection?.effectiveRtl);
}

function syncOptionLabels() {
  el.valRatio.textContent = state.options.ratio.toFixed(2);
  el.valOverlap.textContent = `${(state.options.overlap * 100).toFixed(1)}%`;
  el.valGutter.textContent = state.options.gutterThreshold.toFixed(1);
  el.gutterRow.classList.toggle("disabled", state.options.noVisual);
  el.optGutter.disabled = state.options.noVisual;
  updateDirectionStatus();
}

function persistSettings() {
  saveSettings({
    options: state.options,
    outputDir: state.outputDir,
  });
}

function applyOptionsToDom() {
  const dirRadio = el.directionGroup.querySelector(
    `input[name="direction-mode"][value="${state.options.directionMode}"]`
  );
  if (dirRadio) dirRadio.checked = true;
  el.optVisual.checked = !state.options.noVisual;
  el.optDropBlank.checked = Boolean(state.options.dropBlankPages);
  el.optRatio.value = String(state.options.ratio);
  el.optOverlap.value = String(state.options.overlap);
  el.optGutter.value = String(state.options.gutterThreshold);
  syncOptionLabels();
}

function applyOutputDirToDom() {
  if (typeof state.outputDir === "string" && state.outputDir.length > 0) {
    el.outputDirLabel.textContent = state.outputDir;
    el.outputDirLabel.title = state.outputDir;
    el.btnResetOutput.hidden = false;
  } else {
    el.outputDirLabel.textContent = "元PDFと同じフォルダ";
    el.outputDirLabel.title = "元PDFと同じフォルダに出力";
    el.btnResetOutput.hidden = true;
  }
}

function updateDirectionStatus() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (state.options.directionMode === "rtl") {
    el.directionStatus.textContent = "手動指定: 右開き（縦書き・漫画: 右 → 左）";
  } else if (state.options.directionMode === "ltr") {
    el.directionStatus.textContent = "手動指定: 左開き（横書き: 左 → 右）";
  } else if (item?.inspection?.directionReason) {
    el.directionStatus.textContent = item.inspection.directionReason;
  } else {
    el.directionStatus.textContent = "PDFを読み込むと縦書き・横書きを自動判定します";
  }
}

function recalcInspectionCounts(item) {
  if (!item?.inspection) return;
  let splitCount = 0;
  let droppedCount = 0;
  let outputPages = 0;
  for (const pg of item.inspection.pages) {
    const ov = item.overrides[pg.pageNumber];
    if (ov === "split" || ov === "keep" || ov === "left" || ov === "right" || ov === "drop") {
      pg.action = ov;
      pg.manualOverride = ov;
    } else {
      pg.action = pg.autoAction;
      pg.manualOverride = null;
    }
    pg.shouldSplit = pg.action === "split";
    if (pg.action === "split") {
      splitCount += 1;
      outputPages += 2;
    } else if (pg.action === "left" || pg.action === "right") {
      droppedCount += 1;
      outputPages += 1;
    } else if (pg.action === "drop") {
      droppedCount += 1;
    } else {
      outputPages += 1;
    }
  }
  item.inspection.splitCount = splitCount;
  item.inspection.droppedCount = droppedCount;
  item.inspection.outputPages = outputPages;
}

function renderQueue() {
  el.queueCount.textContent = `(${state.queue.length})`;
  el.btnClearQueue.disabled = state.queue.length === 0 || state.busy;
  el.btnRun.disabled = state.queue.length === 0 || state.busy;

  el.fileQueue.innerHTML = "";
  if (state.queue.length === 0) {
    const li = document.createElement("li");
    li.className = "queue-empty";
    li.textContent = "PDFを追加すると自動で判定・プレビューします";
    el.fileQueue.appendChild(li);
    return;
  }

  for (const item of state.queue) {
    const li = document.createElement("li");
    li.className = "queue-item";
    if (item.path === state.selectedPath) {
      li.classList.add("selected");
    }

    const main = document.createElement("div");
    main.className = "queue-item-main";
    main.title = item.path;

    const name = document.createElement("div");
    name.className = "queue-item-name";
    name.textContent = item.name;

    const meta = document.createElement("div");
    meta.className = "queue-item-meta";
    const ovCount = Object.keys(item.overrides).length;
    const ovNote = ovCount > 0 ? ` / 手動${ovCount}p` : "";
    if (item.error) {
      meta.textContent = `エラー: ${item.error}`;
    } else if (item.status === "inspecting") {
      meta.textContent = "判定中…";
    } else if (item.status === "done" && item.inspection) {
      meta.textContent = `完了: ${item.inspection.inputPages}p → ${item.inspection.outputPages}p${ovNote}`;
    } else if (item.inspection) {
      const dirTag = getEffectiveRtl(item) ? "右開き" : "左開き";
      meta.textContent = `${item.inspection.inputPages}p → ${item.inspection.outputPages}p (${dirTag}${ovNote})`;
    } else {
      meta.textContent = "待機中";
    }

    main.appendChild(name);
    main.appendChild(meta);

    const actions = document.createElement("div");
    actions.className = "queue-item-actions";

    if (item.outputPath) {
      const btnFinder = document.createElement("button");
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

    const btnRemove = document.createElement("button");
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
    li.addEventListener("click", () => selectFile(item.path));
    el.fileQueue.appendChild(li);
  }
}

async function addFiles(paths) {
  const pdfPaths = paths.filter((p) => typeof p === "string" && p.toLowerCase().endsWith(".pdf"));
  if (pdfPaths.length === 0) return;

  let firstAdded = null;
  for (const p of pdfPaths) {
    if (state.queue.some((item) => item.path === p)) continue;
    const item = {
      path: p,
      name: basename(p),
      status: "queued",
      inspection: null,
      overrides: {},
      outputPath: null,
      error: null,
    };
    state.queue.push(item);
    if (!firstAdded) firstAdded = p;
  }

  renderQueue();

  if (firstAdded) {
    await selectFile(firstAdded);
  }
}

function removeFile(path) {
  state.queue = state.queue.filter((item) => item.path !== path);
  if (state.selectedPath === path) {
    state.selectedPath = state.queue[0]?.path ?? null;
    state.currentPage = 1;
  }
  renderQueue();
  updateDirectionStatus();
  if (state.selectedPath) {
    selectFile(state.selectedPath);
  } else {
    clearPreview();
  }
}

function clearPreview() {
  el.summaryStrip.hidden = true;
  el.verdictBanner.hidden = true;
  el.previewCanvasWrap.hidden = true;
  el.previewLoading.hidden = true;
  el.previewEmpty.hidden = false;
  el.pageSelect.innerHTML = "";
  el.pageSelect.disabled = true;
  el.pageFilterGroup.disabled = true;
  el.btnPrevPage.disabled = true;
  el.btnNextPage.disabled = true;
}

async function selectFile(path) {
  state.selectedPath = path;
  state.currentPage = 1;
  renderQueue();

  const item = state.queue.find((q) => q.path === path);
  if (!item) return;

  if (!item.inspection) {
    await inspectItem(item);
  }
  if (state.selectedPath === path) {
    updateDirectionStatus();
    updatePreviewControls();
    await loadCurrentPagePreview();
  }
}

async function inspectItem(item) {
  if (!invoke) return;
  item.status = "inspecting";
  item.error = null;
  renderQueue();

  try {
    const res = await invoke("inspect_pdf_file", {
      path: item.path,
      options: state.options,
      pageOverrides: item.overrides,
    });
    item.inspection = res;
    recalcInspectionCounts(item);
    item.status = item.outputPath ? "done" : "ready";
  } catch (err) {
    item.status = "error";
    item.error = String(err);
    appendLog(`[検査エラー] ${item.name}: ${err}`, "error");
  }
  renderQueue();
  updateDirectionStatus();
}

function getFilteredPages(inspection) {
  if (!inspection) return [];
  if (state.filter === "split") {
    return inspection.pages.filter((p) => p.shouldSplit);
  }
  if (state.filter === "keep") {
    return inspection.pages.filter((p) => !p.shouldSplit);
  }
  return inspection.pages;
}

function actionShortLabel(action) {
  switch (action) {
    case "split":
      return "2分割";
    case "left":
      return "左のみ";
    case "right":
      return "右のみ";
    case "drop":
      return "削除";
    default:
      return "単ページ";
  }
}

function updatePreviewControls() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (!item || !item.inspection) {
    clearPreview();
    return;
  }

  recalcInspectionCounts(item);
  const ins = item.inspection;
  const dirLabel = getEffectiveRtl(item) ? "右開き" : "左開き";
  const dropNote = ins.droppedCount > 0 ? ` / 削除 ${ins.droppedCount}件` : "";
  el.summaryStrip.hidden = false;
  el.summaryFile.textContent = ins.fileName;
  el.summaryCounts.textContent = `${ins.inputPages}ページ → ${ins.outputPages}ページ（見開き ${ins.splitCount}件${dropNote} / ${dirLabel}）`;

  const filtered = getFilteredPages(ins);
  el.pageFilterGroup.disabled = false;
  el.pageSelect.innerHTML = "";

  if (filtered.length === 0) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = "該当ページなし";
    el.pageSelect.appendChild(opt);
    el.pageSelect.disabled = true;
    el.btnPrevPage.disabled = true;
    el.btnNextPage.disabled = true;
    el.verdictBanner.hidden = true;
    el.previewCanvasWrap.hidden = true;
    el.previewEmpty.hidden = false;
    return;
  }

  if (!filtered.some((p) => p.pageNumber === state.currentPage)) {
    state.currentPage = filtered[0].pageNumber;
  }

  for (const pg of filtered) {
    const opt = document.createElement("option");
    opt.value = String(pg.pageNumber);
    const label = actionShortLabel(pg.action);
    const manual = pg.manualOverride ? "・手動" : "";
    opt.textContent = `P.${pg.pageNumber} / ${ins.inputPages} (${label}${manual})`;
    el.pageSelect.appendChild(opt);
  }

  el.pageSelect.value = String(state.currentPage);
  el.pageSelect.disabled = false;

  const idx = filtered.findIndex((p) => p.pageNumber === state.currentPage);
  el.btnPrevPage.disabled = idx <= 0;
  el.btnNextPage.disabled = idx < 0 || idx >= filtered.length - 1;

  const pageInfo = filtered[idx];
  updateVerdictBanner(pageInfo);
  updateSplitOverlay(item, pageInfo);
}

function updateVerdictBanner(pageInfo) {
  if (!pageInfo) {
    el.verdictBanner.hidden = true;
    return;
  }
  el.verdictBanner.hidden = false;

  const action = pageInfo.action;
  if (action === "drop") {
    el.verdictStatus.className = "verdict-status is-drop";
    el.verdictStatus.textContent = "ページ削除";
  } else if (action === "left") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "左のみ出力（右削除）";
  } else if (action === "right") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "右のみ出力（左削除）";
  } else if (action === "split") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "2分割対象";
  } else {
    el.verdictStatus.className = "verdict-status is-keep";
    el.verdictStatus.textContent = "単ページ維持";
  }

  const manualReasons = {
    split: "手動指定により2分割",
    keep: "手動指定により単ページ維持",
    left: "手動指定により左半分のみ出力（右半分を削除）",
    right: "手動指定により右半分のみ出力（左半分を削除）",
    drop: "手動指定によりページ削除",
  };
  if (pageInfo.manualOverride && manualReasons[pageInfo.manualOverride]) {
    el.verdictReason.textContent = manualReasons[pageInfo.manualOverride];
  } else {
    let text = pageInfo.reasonText;
    if (action === "split" && (pageInfo.leftHalfBlank || pageInfo.rightHalfBlank)) {
      const side = pageInfo.rightHalfBlank ? "右半分" : "左半分";
      text += `（${side}はほぼ白紙）`;
    }
    el.verdictReason.textContent = text;
  }

  el.verdictMeta.textContent =
    `${Math.round(pageInfo.displayWidth)}×${Math.round(pageInfo.displayHeight)}pt` +
    ` / 比率 ${pageInfo.aspectRatio.toFixed(2)}` +
    (pageInfo.rotationDegrees ? ` / 回転 ${pageInfo.rotationDegrees}°` : "");

  const overrideVal = pageInfo.manualOverride ?? "auto";
  const radio = el.pageOverrideGroup.querySelector(
    `input[name="page-override"][value="${overrideVal}"]`
  );
  if (radio) radio.checked = true;
}

function updateSplitOverlay(item, pageInfo) {
  if (!pageInfo || pageInfo.action === "keep") {
    el.splitOverlay.hidden = true;
    return;
  }

  el.splitOverlay.hidden = false;
  const action = pageInfo.action;
  const isWholeDrop = action === "drop";

  el.splitLine.hidden = isWholeDrop;
  el.cropMarkTop.hidden = isWholeDrop;
  el.cropMarkBottom.hidden = isWholeDrop;

  const bandPercent = Math.min(state.options.overlap * 2 * 100, 95);
  el.overlapBand.style.width = `${bandPercent}%`;
  el.overlapBand.hidden = isWholeDrop || state.options.overlap <= 0;

  // Deletion mask
  el.dropMask.className = "drop-mask";
  if (action === "drop") {
    el.dropMask.hidden = false;
    el.dropMask.classList.add("mask-all");
  } else if (action === "left") {
    el.dropMask.hidden = false;
    el.dropMask.classList.add("mask-right");
  } else if (action === "right") {
    el.dropMask.hidden = false;
    el.dropMask.classList.add("mask-left");
  } else {
    el.dropMask.hidden = true;
  }

  // Side labels
  el.badgeLeft.classList.remove("is-dropped");
  el.badgeRight.classList.remove("is-dropped");
  el.badgeLeft.hidden = false;
  el.badgeRight.hidden = false;

  if (action === "drop") {
    el.badgeLeft.textContent = "このページは削除";
    el.badgeLeft.classList.add("is-dropped");
    el.badgeRight.hidden = true;
  } else if (action === "left") {
    el.badgeLeft.textContent = "出力・左";
    el.badgeRight.textContent = "削除・右";
    el.badgeRight.classList.add("is-dropped");
  } else if (action === "right") {
    el.badgeLeft.textContent = "削除・左";
    el.badgeLeft.classList.add("is-dropped");
    el.badgeRight.textContent = "出力・右";
  } else if (getEffectiveRtl(item)) {
    el.badgeLeft.textContent = "出力 2・左";
    el.badgeRight.textContent = "出力 1・右";
  } else {
    el.badgeLeft.textContent = "出力 1・左";
    el.badgeRight.textContent = "出力 2・右";
  }
}

async function loadCurrentPagePreview() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (!item || !item.inspection || !invoke) return;

  const filtered = getFilteredPages(item.inspection);
  const pageInfo = filtered.find((p) => p.pageNumber === state.currentPage);
  if (!pageInfo) return;

  const cacheKey = `${item.path}::${pageInfo.pageNumber}`;
  el.previewEmpty.hidden = true;

  if (state.previewCache.has(cacheKey)) {
    el.previewLoading.hidden = true;
    el.previewImg.src = state.previewCache.get(cacheKey);
    el.previewCanvasWrap.hidden = false;
    updateSplitOverlay(item, pageInfo);
    return;
  }

  el.previewCanvasWrap.hidden = true;
  el.previewLoading.hidden = false;

  const requestedPath = item.path;
  const requestedPage = pageInfo.pageNumber;

  try {
    const res = await invoke("render_page_preview", {
      path: requestedPath,
      pageNumber: requestedPage,
      maxWidth: 960,
    });
    state.previewCache.set(cacheKey, res.dataUrl);
    if (state.selectedPath === requestedPath && state.currentPage === requestedPage) {
      el.previewImg.src = res.dataUrl;
      el.previewLoading.hidden = true;
      el.previewCanvasWrap.hidden = false;
      updateSplitOverlay(item, pageInfo);
    }
  } catch (err) {
    if (state.selectedPath === requestedPath) {
      el.previewLoading.hidden = true;
      el.previewEmpty.hidden = false;
    }
    appendLog(`[プレビュー失敗] ${item.name} P.${requestedPage}: ${err}`, "error");
  }
}

function scheduleReinspect() {
  clearTimeout(reinspectTimer);
  reinspectTimer = setTimeout(async () => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item) return;
    for (const q of state.queue) {
      q.inspection = null;
    }
    await inspectItem(item);
    if (state.selectedPath === item.path) {
      updatePreviewControls();
      await loadCurrentPagePreview();
    }
  }, 220);
}

async function runBatchSplit() {
  if (state.busy || state.queue.length === 0 || !invoke) return;
  state.busy = true;
  renderQueue();

  el.progressBox.hidden = false;
  el.progressBar.value = 0;
  el.progressPercent.textContent = "0%";
  el.progressLabel.textContent = "処理を開始しています…";

  const files = state.queue.map((item) => item.path);
  const fileOverrides = {};
  for (const item of state.queue) {
    if (Object.keys(item.overrides).length > 0) {
      fileOverrides[item.path] = item.overrides;
    }
  }

  appendLog(`=== 一括分割開始 (${files.length} ファイル) ===`, "heading");

  try {
    const res = await invoke("process_batch", {
      files,
      outputDir: state.outputDir,
      options: state.options,
      fileOverrides,
      force: state.allowOverwrite === true,
    });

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

    el.progressBar.value = 100;
    el.progressPercent.textContent = "100%";
    el.progressLabel.textContent = `完了: 成功 ${res.succeeded} / 失敗 ${res.failed}`;
  } catch (err) {
    el.progressLabel.textContent = "エラーが発生しました";
    appendLog(`実行エラー: ${err}`, "error");
  } finally {
    state.busy = false;
    renderQueue();
  }
}

async function openPdfDialog() {
  if (!dialog) return;
  const selected = await dialog.open({
    multiple: true,
    filters: [{ name: "PDF", extensions: ["pdf"] }],
  });
  if (!selected) return;
  const paths = Array.isArray(selected) ? selected : [selected];
  await addFiles(paths);
}

async function chooseOutputDir() {
  if (!dialog) return;
  const selected = await dialog.open({
    directory: true,
    multiple: false,
  });
  if (typeof selected === "string" && selected.length > 0) {
    state.outputDir = selected;
    applyOutputDirToDom();
    persistSettings();
  }
}

function wireEvents() {
  el.dropzone.addEventListener("click", () => openPdfDialog());
  el.dropzone.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      openPdfDialog();
    }
  });

  el.btnClearQueue.addEventListener("click", () => {
    state.queue = [];
    state.selectedPath = null;
    state.previewCache.clear();
    renderQueue();
    updateDirectionStatus();
    clearPreview();
  });

  el.btnResetOptions.addEventListener("click", () => {
    state.options = { ...DEFAULT_OPTIONS };
    // Safety switch: always return to refuse-to-overwrite.
    state.allowOverwrite = false;
    if (el.optOverwrite) el.optOverwrite.checked = false;
    applyOptionsToDom();
    persistSettings();
    scheduleReinspect();
  });

  el.optDropBlank.addEventListener("change", () => {
    state.options.dropBlankPages = el.optDropBlank.checked;
    persistSettings();
    scheduleReinspect();
  });

  // Session-only: never persisted (see `state.allowOverwrite`).
  el.optOverwrite.addEventListener("change", () => {
    state.allowOverwrite = el.optOverwrite.checked === true;
  });

  el.directionGroup.addEventListener("change", (e) => {
    if (!(e.target instanceof HTMLInputElement) || e.target.name !== "direction-mode") return;
    state.options.directionMode = e.target.value;
    persistSettings();
    updateDirectionStatus();
    renderQueue();
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (item?.inspection) {
      updatePreviewControls();
      const pg = item.inspection.pages.find((p) => p.pageNumber === state.currentPage);
      updateSplitOverlay(item, pg);
    }
  });

  el.pageOverrideGroup.addEventListener("change", (e) => {
    if (!(e.target instanceof HTMLInputElement) || e.target.name !== "page-override") return;
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item?.inspection) return;
    const mode = e.target.value;
    if (mode === "auto") {
      delete item.overrides[state.currentPage];
    } else if (
      mode === "split" ||
      mode === "keep" ||
      mode === "left" ||
      mode === "right" ||
      mode === "drop"
    ) {
      item.overrides[state.currentPage] = mode;
    }
    recalcInspectionCounts(item);
    renderQueue();
    updatePreviewControls();
    loadCurrentPagePreview();
  });

  el.optOverlap.addEventListener("input", () => {
    state.options.overlap = Number(el.optOverlap.value);
    syncOptionLabels();
    persistSettings();
    const item = state.queue.find((q) => q.path === state.selectedPath);
    const pg = item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
    updateSplitOverlay(item, pg);
  });

  el.optVisual.addEventListener("change", () => {
    state.options.noVisual = !el.optVisual.checked;
    syncOptionLabels();
    persistSettings();
    scheduleReinspect();
  });

  el.optRatio.addEventListener("input", () => {
    state.options.ratio = Number(el.optRatio.value);
    syncOptionLabels();
    persistSettings();
    scheduleReinspect();
  });

  el.optGutter.addEventListener("input", () => {
    state.options.gutterThreshold = Number(el.optGutter.value);
    syncOptionLabels();
    persistSettings();
    scheduleReinspect();
  });

  el.btnChooseOutput.addEventListener("click", () => chooseOutputDir());
  el.btnResetOutput.addEventListener("click", () => {
    state.outputDir = null;
    applyOutputDirToDom();
    persistSettings();
  });

  el.btnRun.addEventListener("click", () => runBatchSplit());

  el.tabPreview.addEventListener("click", () => setActiveTab("preview"));
  el.tabLogs.addEventListener("click", () => setActiveTab("logs"));

  el.pageFilterGroup.addEventListener("change", (e) => {
    if (e.target instanceof HTMLInputElement && e.target.name === "page-filter") {
      state.filter = e.target.value;
      updatePreviewControls();
      loadCurrentPagePreview();
    }
  });

  el.pageSelect.addEventListener("change", () => {
    state.currentPage = Number(el.pageSelect.value);
    updatePreviewControls();
    loadCurrentPagePreview();
  });

  const stepPage = (delta) => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item?.inspection) return;
    const filtered = getFilteredPages(item.inspection);
    const idx = filtered.findIndex((p) => p.pageNumber === state.currentPage);
    const next = filtered[idx + delta];
    if (!next) return;
    state.currentPage = next.pageNumber;
    updatePreviewControls();
    loadCurrentPagePreview();
  };

  el.btnPrevPage.addEventListener("click", () => stepPage(-1));
  el.btnNextPage.addEventListener("click", () => stepPage(1));

  window.addEventListener("keydown", (e) => {
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return;
    if (e.key === "ArrowLeft") stepPage(-1);
    if (e.key === "ArrowRight") stepPage(1);
  });

  el.btnClearLogs.addEventListener("click", () => {
    el.logContainer.innerHTML = "";
  });

  el.btnReport.addEventListener("click", () => openReportDialog());
  el.reportUserText.addEventListener("input", () => {
    if (reportBodyManuallyEdited) return;
    el.reportBodyText.value = buildReportBody(el.reportUserText.value);
  });
  el.reportBodyText.addEventListener("input", () => {
    reportBodyManuallyEdited = true;
  });
  el.btnReportCancel.addEventListener("click", () => el.reportDialog.close());
  el.reportDialog.addEventListener("close", () => {
    el.btnReport.focus();
  });
  el.btnReportOpen.addEventListener("click", () => submitReport());

  // Tauri native drag-and-drop & progress events
  if (listen) {
    listen("tauri://drag-enter", () => {
      el.dropzone.classList.add("drag-over");
    });
    listen("tauri://drag-leave", () => {
      el.dropzone.classList.remove("drag-over");
    });
    listen("tauri://drag-drop", (event) => {
      el.dropzone.classList.remove("drag-over");
      const paths = event.payload?.paths;
      if (Array.isArray(paths)) {
        addFiles(paths);
      }
    });
    listen("pdfukei://progress", (event) => {
      const p = event.payload;
      if (!p) return;
      const pct = p.totalFiles > 0 ? Math.round((p.fileIndex / p.totalFiles) * 100) : 0;
      el.progressBox.hidden = false;
      el.progressBar.value = pct;
      el.progressPercent.textContent = `${pct}%`;
      el.progressLabel.textContent = p.message;
    });
  }
}

let reportBodyManuallyEdited = false;

function collectReportVerdict() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  const ins = item?.inspection;
  if (!ins) return null;
  const reasonCounts = {};
  for (const pg of ins.pages ?? []) {
    const code = pg.reasonCode ?? pg.reason_code ?? "unknown";
    reasonCounts[code] = (reasonCounts[code] ?? 0) + 1;
  }
  return {
    inputPages: ins.inputPages ?? ins.input_pages ?? 0,
    splitCount: ins.splitCount ?? ins.split_count ?? 0,
    droppedCount: ins.droppedCount ?? ins.dropped_count ?? 0,
    outputPages: ins.outputPages ?? ins.output_pages ?? 0,
    effectiveRtl: getEffectiveRtl(item),
    directionReason: ins.directionReason ?? ins.direction_reason ?? "",
    reasonCounts,
  };
}

function buildReportBody(userContent) {
  const platform = typeof navigator !== "undefined" ? (navigator.platform ?? "") : "";
  const userAgent = typeof navigator !== "undefined" ? (navigator.userAgent ?? "") : "";
  const info = detectOsInfo({ userAgent, platform });
  // The UA compat string hides Apple Silicon; prefer the backend value.
  const arch = typeof state.systemArch === "string" && state.systemArch.length > 0
    ? state.systemArch
    : info.arch;
  const versionText = (el.appVersion?.textContent ?? "").replace(/^v/, "").trim() || "?";
  return buildIssueBody({
    appVersion: versionText,
    os: info.os,
    osVersion: "",
    arch,
    userAgent,
    options: state.options,
    outputDirSet: typeof state.outputDir === "string" && state.outputDir.length > 0,
    verdict: collectReportVerdict(),
    errors: state.recentErrors.slice(-5),
    userContent: userContent ?? "",
    knownPaths: state.queue.map((q) => q.path),
  });
}

function openReportDialog() {
  reportBodyManuallyEdited = false;
  el.reportFallback.hidden = true;
  el.reportFallback.textContent = "";
  el.reportUserText.value = "";
  // The dialog renders in the top layer where color-scheme resolution is
  // pinned to light; pick its theme from the body's computed background.
  try {
    const bg = getComputedStyle(document.body).backgroundColor;
    const rgb = bg.match(/[\d.]+/g)?.map(Number) ?? [255, 255, 255];
    const lum = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255;
    el.reportDialog.dataset.scheme = lum < 0.5 ? "dark" : "light";
  } catch {
    el.reportDialog.dataset.scheme = "light";
  }
  const body = buildReportBody("");
  el.reportDiagnostics.textContent = body.split("## 内容")[0].trimEnd();
  el.reportBodyText.value = body;
  if (typeof el.reportDialog.showModal === "function") {
    el.reportDialog.showModal();
  }
  el.reportUserText.focus();
}

async function submitReport() {
  const body = el.reportBodyText.value;
  el.reportFallback.hidden = true;
  if (!invoke) {
    await copyReportToClipboard(body);
    return;
  }
  try {
    const res = await invoke("open_issue_report", { body });
    if (res && res.opened) {
      el.reportDialog.close();
    } else {
      await copyReportToClipboard(body);
    }
  } catch (err) {
    appendLog(`issue 画面を開けませんでした: ${err}`, "error");
    await copyReportToClipboard(body);
  }
}

async function copyReportToClipboard(body) {
  try {
    await navigator.clipboard.writeText(body);
    el.reportFallback.textContent =
      "本文が長いかブラウザを開けないため、本文をクリップボードにコピーしました。開いた issue 画面（https://github.com/armaniacs/pdfukei/issues/new）に貼り付けてください。";
  } catch {
    el.reportFallback.textContent =
      "ブラウザを開けませんでした。本文をコピーして https://github.com/armaniacs/pdfukei/issues/new に貼り付けてください。";
  }
  el.reportFallback.hidden = false;
  // Keep the dialog open so the user can review the copied body.
}

const restored = loadSettings();
state.options = { ...restored.options };
state.outputDir = restored.outputDir;
applyOptionsToDom();
applyOutputDirToDom();
wireEvents();
renderQueue();

if (invoke && state.outputDir) {
  invoke("directory_exists", { path: state.outputDir })
    .then((exists) => {
      if (!exists && state.outputDir) {
        state.outputDir = null;
        applyOutputDirToDom();
        persistSettings();
        appendLog(
          "[設定] 前回の出力先フォルダが見つからないため「元PDFと同じフォルダ」に戻しました",
          "keep"
        );
      }
    })
    .catch(() => {});
}

if (invoke && el.appVersion) {
  invoke("get_app_version")
    .then((ver) => {
      if (typeof ver === "string" && ver.length > 0) {
        el.appVersion.textContent = `v${ver}`;
      }
    })
    .catch(() => {});
}

if (invoke) {
  invoke("get_system_arch")
    .then((arch) => {
      if (typeof arch === "string" && arch.length > 0) {
        state.systemArch = arch;
      }
    })
    .catch(() => {});
}
