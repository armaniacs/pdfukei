// pdfukei Tauri v2 frontend (zero-build ES module)

const tauri = window.__TAURI__;
const invoke = tauri?.core?.invoke;
const listen = tauri?.event?.listen;
const dialog = tauri?.dialog;

const state = {
  /** @type {Array<{path: string, name: string, status: string, inspection: any, outputPath: string|null, error: string|null}>} */
  queue: [],
  selectedPath: null,
  currentPage: 1,
  filter: "all",
  outputDir: null,
  busy: false,
  options: {
    rtl: false,
    ratio: 1.2,
    overlap: 0.0,
    noVisual: false,
    gutterThreshold: 18.0,
  },
  /** Cache rendered PNG data URLs by `${path}::${pageNumber}` */
  previewCache: new Map(),
};

// DOM references
const el = {
  dropzone: document.getElementById("dropzone"),
  btnAddFiles: document.getElementById("btn-add-files"),
  btnClearQueue: document.getElementById("btn-clear-queue"),
  btnResetOptions: document.getElementById("btn-reset-options"),
  btnChooseOutput: document.getElementById("btn-choose-output"),
  btnResetOutput: document.getElementById("btn-reset-output"),
  outputDirLabel: document.getElementById("output-dir-label"),
  queueCount: document.getElementById("queue-count"),
  fileQueue: document.getElementById("file-queue"),

  optRtl: document.getElementById("opt-rtl"),
  optVisual: document.getElementById("opt-visual"),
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
  pageFilter: document.getElementById("page-filter"),
  verdictBanner: document.getElementById("page-verdict-banner"),
  verdictBadge: document.getElementById("verdict-badge"),
  verdictReason: document.getElementById("verdict-reason"),
  verdictMeta: document.getElementById("verdict-meta"),

  previewEmpty: document.getElementById("preview-empty"),
  previewLoading: document.getElementById("preview-loading"),
  previewCanvasWrap: document.getElementById("preview-canvas-wrap"),
  previewImg: document.getElementById("preview-img"),
  splitOverlay: document.getElementById("split-overlay"),
  overlapBand: document.getElementById("overlap-band"),
  badgeLeft: document.getElementById("badge-left"),
  badgeRight: document.getElementById("badge-right"),

  logContainer: document.getElementById("log-container"),
  btnClearLogs: document.getElementById("btn-clear-logs"),
};

let reinspectTimer = null;

function basename(path) {
  return path.split(/[\\/]/).pop() || path;
}

function appendLog(text, kind = "keep") {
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

function syncOptionLabels() {
  el.valRatio.textContent = state.options.ratio.toFixed(2);
  el.valOverlap.textContent = `${(state.options.overlap * 100).toFixed(1)}%`;
  el.valGutter.textContent = state.options.gutterThreshold.toFixed(1);
  el.gutterRow.classList.toggle("disabled", state.options.noVisual);
  el.optGutter.disabled = state.options.noVisual;
}

function renderQueue() {
  el.queueCount.textContent = String(state.queue.length);
  el.btnClearQueue.disabled = state.queue.length === 0 || state.busy;
  el.btnRun.disabled = state.queue.length === 0 || state.busy;

  el.fileQueue.innerHTML = "";
  if (state.queue.length === 0) {
    const li = document.createElement("li");
    li.className = "queue-empty";
    li.textContent = "PDFを追加すると自動でプレビュー・判定します";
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
    if (item.error) {
      meta.textContent = `エラー: ${item.error}`;
    } else if (item.status === "inspecting") {
      meta.textContent = "判定中…";
    } else if (item.status === "done" && item.inspection) {
      meta.textContent = `完了: ${item.inspection.inputPages}p → ${item.inspection.outputPages}p`;
    } else if (item.inspection) {
      meta.textContent = `${item.inspection.inputPages}p (${item.inspection.splitCount}見開き → ${item.inspection.outputPages}p)`;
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
      btnFinder.className = "btn btn-secondary btn-xs";
      btnFinder.textContent = "Finder";
      btnFinder.title = "出力PDFをFinderで表示";
      btnFinder.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke?.("reveal_in_finder", { path: item.outputPath }).catch((err) => {
          appendLog(`Finder表示エラー: ${err}`, "error");
        });
      });
      actions.appendChild(btnFinder);
    }

    const btnRemove = document.createElement("button");
    btnRemove.type = "button";
    btnRemove.className = "btn btn-ghost btn-xs";
    btnRemove.textContent = "×";
    btnRemove.title = "リストから削除";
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
      outputPath: null,
      error: null,
    };
    state.queue.push(item);
    if (!firstAdded) firstAdded = p;
  }

  renderQueue();

  if (!state.selectedPath && firstAdded) {
    await selectFile(firstAdded);
  } else if (firstAdded) {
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
  el.pageFilter.disabled = true;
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
    });
    item.inspection = res;
    item.status = item.outputPath ? "done" : "ready";
  } catch (err) {
    item.status = "error";
    item.error = String(err);
    appendLog(`[検査エラー] ${item.name}: ${err}`, "error");
  }
  renderQueue();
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

function updatePreviewControls() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (!item || !item.inspection) {
    clearPreview();
    return;
  }

  const ins = item.inspection;
  el.summaryStrip.hidden = false;
  el.summaryFile.textContent = ins.fileName;
  el.summaryCounts.textContent = `${ins.inputPages}ページ → ${ins.outputPages}ページ（見開き ${ins.splitCount}件）`;

  const filtered = getFilteredPages(ins);
  el.pageFilter.disabled = false;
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
    const mark = pg.shouldSplit ? "SPLIT" : "KEEP";
    opt.textContent = `P.${pg.pageNumber} / ${ins.inputPages} [${mark}]`;
    el.pageSelect.appendChild(opt);
  }

  el.pageSelect.value = String(state.currentPage);
  el.pageSelect.disabled = false;

  const idx = filtered.findIndex((p) => p.pageNumber === state.currentPage);
  el.btnPrevPage.disabled = idx <= 0;
  el.btnNextPage.disabled = idx < 0 || idx >= filtered.length - 1;

  const pageInfo = filtered[idx];
  updateVerdictBanner(pageInfo);
  updateSplitOverlay(pageInfo);
}

function updateVerdictBanner(pageInfo) {
  if (!pageInfo) {
    el.verdictBanner.hidden = true;
    return;
  }
  el.verdictBanner.hidden = false;
  el.verdictBadge.className = `badge ${pageInfo.shouldSplit ? "badge-split" : "badge-keep"}`;
  el.verdictBadge.textContent = pageInfo.shouldSplit ? "SPLIT (2分割)" : "KEEP (単ページ)";
  el.verdictReason.textContent = pageInfo.reasonText;
  el.verdictMeta.textContent =
    `${Math.round(pageInfo.displayWidth)}×${Math.round(pageInfo.displayHeight)}pt` +
    ` | ratio=${pageInfo.aspectRatio.toFixed(2)}` +
    (pageInfo.rotationDegrees ? ` | rot=${pageInfo.rotationDegrees}°` : "");
}

function updateSplitOverlay(pageInfo) {
  if (!pageInfo || !pageInfo.shouldSplit) {
    el.splitOverlay.hidden = true;
    return;
  }
  el.splitOverlay.hidden = false;
  // Total overlap band width across the center = 2 * overlap * 100%
  const bandPercent = Math.min(state.options.overlap * 2 * 100, 95);
  el.overlapBand.style.width = `${bandPercent}%`;
  el.overlapBand.hidden = state.options.overlap <= 0;

  if (state.options.rtl) {
    el.badgeLeft.textContent = "出力 2 (左)";
    el.badgeRight.textContent = "出力 1 (右)";
  } else {
    el.badgeLeft.textContent = "出力 1 (左)";
    el.badgeRight.textContent = "出力 2 (右)";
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
    updateSplitOverlay(pageInfo);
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
      updateSplitOverlay(pageInfo);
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
    // Invalidate inspection on all items since detection options changed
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
  appendLog(`=== 一括分割開始 (${files.length} ファイル) ===`, "heading");

  try {
    const res = await invoke("process_batch", {
      files,
      outputDir: state.outputDir,
      options: state.options,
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
          `✔ ${fileRes.fileName}: ${fileRes.inputPages}p → ${fileRes.outputPages}p (${fileRes.splitCount}見開き分割) -> ${fileRes.outputPath}`,
          "heading"
        );
        for (const line of fileRes.logs) {
          appendLog(`  ${line}`, line.includes("SPLIT") ? "split" : "keep");
        }
      } else {
        appendLog(`✖ ${fileRes.fileName}: ${fileRes.error}`, "error");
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
    el.outputDirLabel.textContent = selected;
    el.outputDirLabel.title = selected;
    el.btnResetOutput.hidden = false;
  }
}

function wireEvents() {
  el.btnAddFiles.addEventListener("click", (e) => {
    e.stopPropagation();
    openPdfDialog();
  });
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
    clearPreview();
  });

  el.btnResetOptions.addEventListener("click", () => {
    state.options = {
      rtl: false,
      ratio: 1.2,
      overlap: 0.0,
      noVisual: false,
      gutterThreshold: 18.0,
    };
    el.optRtl.checked = false;
    el.optVisual.checked = true;
    el.optRatio.value = "1.2";
    el.optOverlap.value = "0";
    el.optGutter.value = "18";
    syncOptionLabels();
    scheduleReinspect();
  });

  el.optRtl.addEventListener("change", () => {
    state.options.rtl = el.optRtl.checked;
    const item = state.queue.find((q) => q.path === state.selectedPath);
    const pg = item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
    updateSplitOverlay(pg);
  });

  el.optOverlap.addEventListener("input", () => {
    state.options.overlap = Number(el.optOverlap.value);
    syncOptionLabels();
    const item = state.queue.find((q) => q.path === state.selectedPath);
    const pg = item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
    updateSplitOverlay(pg);
  });

  el.optVisual.addEventListener("change", () => {
    state.options.noVisual = !el.optVisual.checked;
    syncOptionLabels();
    scheduleReinspect();
  });

  el.optRatio.addEventListener("input", () => {
    state.options.ratio = Number(el.optRatio.value);
    syncOptionLabels();
    scheduleReinspect();
  });

  el.optGutter.addEventListener("input", () => {
    state.options.gutterThreshold = Number(el.optGutter.value);
    syncOptionLabels();
    scheduleReinspect();
  });

  el.btnChooseOutput.addEventListener("click", () => chooseOutputDir());
  el.btnResetOutput.addEventListener("click", () => {
    state.outputDir = null;
    el.outputDirLabel.textContent = "元PDFと同じフォルダ";
    el.outputDirLabel.title = "元PDFと同じフォルダに出力";
    el.btnResetOutput.hidden = true;
  });

  el.btnRun.addEventListener("click", () => runBatchSplit());

  el.tabPreview.addEventListener("click", () => setActiveTab("preview"));
  el.tabLogs.addEventListener("click", () => setActiveTab("logs"));

  el.pageFilter.addEventListener("change", () => {
    state.filter = el.pageFilter.value;
    updatePreviewControls();
    loadCurrentPagePreview();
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

syncOptionLabels();
wireEvents();
renderQueue();
