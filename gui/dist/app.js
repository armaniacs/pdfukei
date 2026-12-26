// pdfukei Tauri v2 frontend (zero-build ES module)

import {
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_GUI_PREFERENCES,
  DEFAULT_OPTIONS,
  applyCleanOptionsToDom as applyCleanOptionsToDomFromSchema,
  isCleanOptionsModified,
  loadSettings,
  readCleanOptionsFromDom as readCleanOptionsFromDomFromSchema,
  saveSettings,
} from "./settings.js";
import {
  createCleanState,
  dragContentBoxEdge,
  getCleanModePage,
  getContentBox,
  getPageDewarpMesh,
  getPageDewarpMode,
  getPageRotation,
  isNoCleanPage,
  normalizeSelectedOutputPage,
  outputPagesForInputPage,
  pruneCleanState,
  removeFileCleanState,
  resetContentBox,
  resetPageDewarp,
  rotatePage,
  setCleanModePage,
  setNoCleanPage,
  setPageDewarpMesh,
  setPageDewarpMode,
  toCleanBackendPayload,
} from "./clean_controls.js";
import {
  createDewarpMesh,
  dragMeshPoint,
  fromBackendMesh,
  halfOverlayRect,
  meshGridLines,
} from "./dewarp_mesh.js";
import {
  DEFAULT_AI_METADATA_SETTINGS,
  DEFAULT_OCR_SETTINGS,
  buildBatchAiParams,
  buildBatchOcrParams,
  buildRenameOverrides,
  clearSessionApiKey,
  clearTextDecision,
  createCommState,
  createSuggestProgressState,
  extractOutputFilename,
  getSessionApiKey,
  loadAiSettings,
  setRenameDecision,
  setSessionApiKey,
  setTextDecision,
} from "./ai_metadata.js";
import {
  buildIssueBody,
  buildMeasurementContent,
  detectOsInfo,
} from "./report.js";
import {
  actionShortLabel,
  basename,
  getEffectiveRtl,
  getFilteredPages,
  recalcInspectionCounts,
} from "./queue.js";
import { afterPreviewSlots, inferAxis, overlayState, overrideChoices } from "./split_controls.js";
import {
  DEFAULT_PREVIEW_RENDER_WIDTH,
  PREVIEW_SPREAD_GAP_PX,
  canStepPreviewZoom,
  clampComparisonPercent,
  computeFitScale,
  computeSpreadFitScale,
  computeSpreadLayout,
  pageCssSize,
  panScrollOffset,
  previewResolutionBucket,
  resolvePreviewPageSize,
  setActualSizeZoom,
  setFitZoom,
  shiftWheelHorizontalDelta,
  stepPreviewZoom,
} from "./preview_view.js";
import { createPreviewController } from "./preview_controller.js";
import {
  createBatchController,
  createProgressController,
} from "./batch_controller.js";
import { createOcrAiController } from "./ocr_ai_controller.js";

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
  /** GUI-only preferences kept out of `state.options.clean` and backend clean DTOs. */
  guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
  /**
   * Allow overwriting existing outputs for the next batch run.
   * Session-only safety switch: never persisted, never part of
   * `state.options`, always defaults to false (refuse to overwrite).
   */
  allowOverwrite: false,
  /** Backend CPU arch (e.g. "aarch64"), filled at startup; null in browser. */
  systemArch: null,
  /** OCR + AI metadata settings (persisted; never contains secrets). */
  aiSettings: structuredClone(DEFAULT_AI_METADATA_SETTINGS),
  /** OCR engines reported by the backend: [{ id, variants, defaultVariant }]. Empty until loaded. */
  ocrEngines: [],
  /** Per-file rename approvals: { [path]: { mode: "approved"|"rejected", name } }. Session-only. */
  renameDecisions: {},
  /** Per-file text-layer decisions: { [path]: "keep"|"replace" }. Session-only; missing entries fall back to the global checkbox. */
  textDecisions: {},
  /** AI communication indicator state. */
  comm: createCommState(),
  /** Single-file AI suggestion live progress state. */
  suggestProgress: createSuggestProgressState(),
  /** Recent raw error strings for issue reports (capped, redacted at build time). */
  recentErrors: [],
  /** Cache rendered PNG data URLs by `${path}::${pageNumber}::${mode}...` */
  previewCache: new Map(),
  /** Preview display mode: "before" (editable input page), "compare" (read-only slider), or "after" (cleaned output page). */
  previewMode: "before",
  /** Before/After comparison slider position (0..100). Session-only; reset to 50 on file change/clear. */
  previewComparePos: 50,
  /** Per-file scan-cleanup page overrides (pure state module `clean_controls.js`). */
  cleanControls: createCleanState(),
  /** Per-input-page selected output page for After preview (`${path}::${inputPage}`). */
  selectedOutputPages: {},
  /** Per-input-page axis toggle choice (`${path}::${pageNumber}` -> "lr"|"tb"). Session-only. */
  pageAxis: {},
  /** Preview zoom/pan state. Session-only; fit is the initial view. */
  previewZoom: {
    mode: "fit",
    percent: 100,
    fitPercent: 100,
    handTool: false,
    spaceHeld: false,
  },
  /** Physical page dimensions (pt) for the currently displayed preview. */
  previewPageSize: { widthPt: 0, heightPt: 0, hasPhysicalSize: false },
  /** Currently rendered After spread card metadata ({ layout, slots, selectedOutputPage }). */
  previewAfterState: null,
  /** Base cache key, request snapshot, and render bucket of the current preview. */
  previewBaseKey: null,
  previewContext: null,
  previewRenderBucket: DEFAULT_PREVIEW_RENDER_WIDTH,
  /** Cached auto-estimated dewarp meshes keyed by path::outputPage::signature. */
  dewarpEstimates: new Map(),
  /** In-flight estimate requests (key set) so pointer moves never duplicate IPC. */
  dewarpEstimatePending: new Set(),
};

// DOM references
const el = {
  brandLink: document.getElementById("brand-link"),
  appVersion: document.getElementById("app-version"),
  dropzone: document.getElementById("dropzone"),
  btnClearQueue: document.getElementById("btn-clear-queue"),
  btnResetOptions: document.getElementById("btn-reset-options"),
  btnChooseOutput: document.getElementById("btn-choose-output"),
  btnResetOutput: document.getElementById("btn-reset-output"),
  optOverwrite: document.getElementById("opt-overwrite"),
  outputDirLabel: document.getElementById("output-dir-label"),
  btnResetAi: document.getElementById("btn-reset-ai"),
  optOcr: document.getElementById("opt-ocr"),
  optOcrEngine: document.getElementById("opt-ocr-engine"),
  ocrEngineRow: document.getElementById("ocr-engine-row"),
  optOcrModel: document.getElementById("opt-ocr-model"),
  ocrModelRow: document.getElementById("ocr-model-row"),
  optForceOcr: document.getElementById("opt-force-ocr"),
  forceOcrRow: document.getElementById("force-ocr-row"),
  optOcrSidecar: document.getElementById("opt-ocr-sidecar"),
  ocrSidecarRow: document.getElementById("ocr-sidecar-row"),
  optSuggest: document.getElementById("opt-suggest"),
  aiSettingsBlock: document.getElementById("ai-settings-block"),
  aiProvider: document.getElementById("ai-provider"),
  aiOpenaiFields: document.getElementById("ai-openai-fields"),
  aiBaseUrl: document.getElementById("ai-base-url"),
  aiModel: document.getElementById("ai-model"),
  aiKeyEnv: document.getElementById("ai-key-env"),
  aiKeySession: document.getElementById("ai-key-session"),
  optApplyRename: document.getElementById("opt-apply-rename"),
  optAiHeuristicRefine: document.getElementById("opt-ai-heuristic-refine"),
  commBadge: document.getElementById("comm-badge"),
  commBadgeText: document.getElementById("comm-badge-text"),
  btnSuggest: document.getElementById("btn-suggest"),
  btnOpenCommLog: document.getElementById("btn-open-comm-log"),
  aiSuggestProgress: document.getElementById("ai-suggest-progress"),
  aiSuggestProgressText: document.getElementById("ai-suggest-progress-text"),
  aiSuggestProgressPct: document.getElementById("ai-suggest-progress-pct"),
  aiSuggestProgressBar: document.getElementById("ai-suggest-progress-bar"),
  proposalCard: document.getElementById("proposal-card"),
  proposalFilename: document.getElementById("proposal-filename"),
  proposalCategory: document.getElementById("proposal-category"),
  proposalProvider: document.getElementById("proposal-provider"),
  proposalSummary: document.getElementById("proposal-summary"),
  proposalFallback: document.getElementById("proposal-fallback"),
  btnApproveRename: document.getElementById("btn-approve-rename"),
  btnRejectRename: document.getElementById("btn-reject-rename"),
  aiStatusLine: document.getElementById("ai-status-line"),  queueCount: document.getElementById("queue-count"),
  fileQueue: document.getElementById("file-queue"),

  directionGroup: document.getElementById("direction-group"),
  directionStatus: document.getElementById("direction-status"),
  optVisual: document.getElementById("opt-visual"),
  optDropBlank: document.getElementById("opt-drop-blank"),
  optPruneDroppedPages: document.getElementById("opt-prune-dropped-pages"),
  optRedactHidden: document.getElementById("opt-redact-hidden"),
  optRatio: document.getElementById("opt-ratio"),
  optOverlap: document.getElementById("opt-overlap"),
  optGutter: document.getElementById("opt-gutter"),
  gutterRow: document.getElementById("gutter-row"),
  advancedOptionsBadge: document.getElementById("advanced-options-badge"),
  valRatio: document.getElementById("val-ratio"),
  valOverlap: document.getElementById("val-overlap"),
  valGutter: document.getElementById("val-gutter"),

  btnResetClean: document.getElementById("btn-reset-clean"),
  optCleanEnabled: document.getElementById("opt-clean-enabled"),
  optCleanWhiten: document.getElementById("opt-clean-whiten"),
  optCleanAutoRotate: document.getElementById("opt-clean-auto-rotate"),
  optCleanAdaptiveGutter: document.getElementById("opt-clean-adaptive-gutter"),
  optCleanMarginMode: document.getElementById("opt-clean-margin-mode"),
  optCleanMode: document.getElementById("opt-clean-mode"),
  optCleanDespeckle: document.getElementById("opt-clean-despeckle"),
  optCleanWhitenStrength: document.getElementById("opt-clean-whiten-strength"),
  valCleanWhitenStrength: document.getElementById("val-clean-whiten-strength"),
  optCleanDarkenInk: document.getElementById("opt-clean-darken-ink"),
  optCleanInkStrength: document.getElementById("opt-clean-ink-strength"),
  valCleanInkStrength: document.getElementById("val-clean-ink-strength"),
  inkStrengthRow: document.getElementById("ink-strength-row"),
  optCleanEnhanceText: document.getElementById("opt-clean-enhance-text"),
  optCleanEnhanceStrength: document.getElementById("opt-clean-enhance-strength"),
  valCleanEnhanceStrength: document.getElementById("val-clean-enhance-strength"),
  enhanceStrengthRow: document.getElementById("enhance-strength-row"),
  optCleanProtectFigures: document.getElementById("opt-clean-protect-figures"),
  protectFiguresRow: document.getElementById("protect-figures-row"),
  cleanAdvancedOptionsBadge: document.getElementById("clean-advanced-options-badge"),
  optCleanDpi: document.getElementById("opt-clean-dpi"),
  optCleanDewarp: document.getElementById("opt-clean-dewarp"),
  optCleanSuperRes: document.getElementById("opt-clean-super-res"),
  btnProvisionSuperRes: document.getElementById("btn-provision-super-res"),
  superResModelStatus: document.getElementById("super-res-model-status"),
  superResModelProgress: document.getElementById("super-res-model-progress"),
  optCleanDewarpDepth: document.getElementById("opt-clean-dewarp-depth"),
  valCleanDewarpDepth: document.getElementById("val-clean-dewarp-depth"),
  optCleanSpeculativeBackground: document.getElementById("opt-clean-speculative-background"),

  cleanPageControls: document.getElementById("clean-page-controls"),
  btnCleanRotateLeft: document.getElementById("btn-clean-rotate-left"),
  btnCleanRotateRight: document.getElementById("btn-clean-rotate-right"),
  cleanRotationLabel: document.getElementById("clean-rotation-label"),
  optCleanPageDisable: document.getElementById("opt-clean-page-disable"),
  optCleanPageMode: document.getElementById("opt-clean-page-mode"),
  outputPageSelectRow: document.getElementById("output-page-select-row"),
  outputPageSelect: document.getElementById("output-page-select"),
  optDewarpPageMode: document.getElementById("opt-dewarp-page-mode"),
  btnDewarpReset: document.getElementById("btn-dewarp-reset"),
  dewarpOverlay: document.getElementById("dewarp-overlay"),
  dewarpMeshSvg: document.getElementById("dewarp-mesh-svg"),
  dewarpGridLines: document.getElementById("dewarp-grid-lines"),
  dewarpHandles: document.getElementById("dewarp-handles"),
  btnCleanBoxReset: document.getElementById("btn-clean-box-reset"),
  cleanBoxOverlay: document.getElementById("clean-box-overlay"),
  cleanBoxRect: document.getElementById("clean-box-rect"),
  previewModeGroup: document.getElementById("preview-mode-group"),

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
  pageAxisGroup: document.getElementById("page-axis-group"),
  optSplitAxis: document.getElementById("opt-split-axis"),
  optVerticalOrder: document.getElementById("opt-vertical-order"),

  previewStage: document.getElementById("preview-stage"),
  previewScroll: document.getElementById("preview-scroll"),
  previewEmpty: document.getElementById("preview-empty"),
  previewLoading: document.getElementById("preview-loading"),
  previewCanvasWrap: document.getElementById("preview-canvas-wrap"),
  previewImg: document.getElementById("preview-img"),
  afterSpreadWrap: document.getElementById("after-spread-wrap"),
  comparisonWrap: document.getElementById("comparison-wrap"),
  comparisonBefore: document.getElementById("comparison-before"),
  comparisonAfter: document.getElementById("comparison-after"),
  comparisonRange: document.getElementById("comparison-range"),
  comparisonDivider: document.getElementById("comparison-divider"),
  previewZoomBar: document.getElementById("preview-zoom-bar"),
  btnPreviewZoomOut: document.getElementById("btn-preview-zoom-out"),
  btnPreviewActualSize: document.getElementById("btn-preview-actual-size"),
  btnPreviewZoomIn: document.getElementById("btn-preview-zoom-in"),
  btnPreviewFit: document.getElementById("btn-preview-fit"),
  btnPreviewHandTool: document.getElementById("btn-preview-hand-tool"),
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
  ocrEngineDialog: document.getElementById("ocr-engine-dialog"),
  ocrReportRow: document.getElementById("ocr-report-row"),
  btnOcrReport: document.getElementById("btn-ocr-report"),
  ocrReportNote: document.getElementById("ocr-report-note"),
  reportDiagnostics: document.getElementById("report-diagnostics"),
  reportUserText: document.getElementById("report-user-text"),
  reportBodyText: document.getElementById("report-body-text"),
  reportFallback: document.getElementById("report-fallback"),
  btnReportOpen: document.getElementById("btn-report-open"),
  btnReportCancel: document.getElementById("btn-report-cancel"),
};

// Captured before the first render replaces the static options with registry data.
const staticOcrModelOptions = Array.from(el.optOcrModel?.options ?? [], (o) => [
  o.value,
  o.textContent,
]);

const progressController = createProgressController({
  ui: {
    setVisible: (visible) => {
      if (el.progressBox) el.progressBox.hidden = !visible;
    },
    setBar: (value) => {
      if (el.progressBar) el.progressBar.value = value;
    },
    setPercent: (text) => {
      if (el.progressPercent) el.progressPercent.textContent = text;
    },
    setLabel: (text) => {
      if (el.progressLabel) el.progressLabel.textContent = text;
    },
  },
});

const aiController = createOcrAiController({
  state,
  invoke,
  el,
  staticOcrModelOptions,
  appendLog: (text, kind) => appendLog(text, kind),
  askOcrEngine: () => askOcrEngine(),
  sessionKey: () => getSessionApiKey(),
});

const batchController = createBatchController({
  state,
  invoke,
  appendLog: (text, kind) => appendLog(text, kind),
  renderQueue: () => renderQueue(),
  progress: progressController,
  sessionKey: () => getSessionApiKey(),
  beforeRun: () => clearTimeout(speculativeTimer),
});

let reinspectTimer = null;
let speculativeTimer = null;
let previewStageObserver = null;
let previewPanState = null;
let previewPanMoved = false;

const previewController = createPreviewController({
  state,
  invoke,
  callbacks: {
    onPreviewRequestStarted: () => {
      if (el.previewEmpty) el.previewEmpty.hidden = true;
    },
    onBeforeRender: (res, item, pageInfo) => {
      showPreviewResponse(res, item, pageInfo, { resetScroll: true });
      finishPreviewPan();
    },
    onAfterRender: (responses, slotSpec, item, pageInfo) => {
      showAfterSpreadResponse(responses, slotSpec, item, pageInfo, { resetScroll: true });
      finishPreviewPan();
    },
    onCompareRender: (res, item, pageInfo) => {
      showComparisonResponse(res, item, pageInfo, { resetScroll: true });
      finishPreviewPan();
    },
    onLoading: () => {
      attachCleanOverlaysToTarget(el.previewCanvasWrap);
      el.previewCanvasWrap.hidden = true;
      el.previewLoading.hidden = false;
      updateCleanBoxOverlay(null, null);
      updatePreviewZoomControls();
    },
    onLoadingError: () => {
      el.previewLoading.hidden = true;
      el.previewEmpty.hidden = false;
      hideComparisonStage();
      updateCleanBoxOverlay(null, null);
      updatePreviewZoomControls();
    },
    onLog: (message, level) => appendLog(message, level),
    onHighResBefore: (res, baseKey, bucket) => {
      applyHighResPreview(res, baseKey, bucket);
    },
    onHighResAfter: (responses, baseKey, bucket) => {
      applyAfterHighResResponses(responses, baseKey, bucket);
    },
    onCompareHighRes: (res, baseKey, bucket) => {
      applyComparisonHighRes(res, baseKey, bucket);
    },
    isPreviewVisible: () => Boolean(el.previewCanvasWrap && !el.previewCanvasWrap.hidden),
  },
});

function cancelSpeculativeJob(path = state.selectedPath) {
  if (!invoke || !path) return;
  invoke("cancel_speculative_job", { path }).catch(() => {});
}

function cancelAllSpeculativeJobs() {
  if (!invoke) return;
  invoke("cancel_speculative_job_all").catch(() => {});
}

function scheduleSpeculativeJob() {
  if (!invoke) return;
  clearTimeout(speculativeTimer);
  if (state.guiPreferences.speculativeBackground === false) {
    cancelSpeculativeJob();
    return;
  }
  speculativeTimer = setTimeout(() => {
    speculativeTimer = null;
    if (state.busy) return;
    if (state.guiPreferences.speculativeBackground === false) return;
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item?.inspection) return;
    invoke("schedule_speculative_job", {
      path: item.path,
      options: state.options,
      pageOverrides: item.overrides,
      cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
      ocr: buildBatchOcrParams(state.aiSettings.ocr),
      ai: buildBatchAiParams({
        ai: state.aiSettings.ai,
        sessionKey: getSessionApiKey(),
        renameOverrides: {},
      }),
    }).catch(() => {});
  }, 10000);
}

function setSuperResModelStatus(message, { percent = null, error = false, ready = false } = {}) {
  if (!el.superResModelStatus) return;
  el.superResModelStatus.textContent = message;
  el.superResModelStatus.classList.toggle("is-error", error);
  el.superResModelStatus.classList.toggle("is-ready", ready);
  if (el.superResModelProgress) {
    if (percent == null) {
      el.superResModelProgress.hidden = true;
    } else {
      el.superResModelProgress.hidden = false;
      const clamped = Math.max(0, Math.min(100, Number(percent)));
      el.superResModelProgress.value = Number.isFinite(clamped) ? clamped : 0;
    }
  }
}

function applySuperResModelProgressEvent(payload) {
  if (!payload || typeof payload !== "object") return;
  const percent = Number(payload.percent);
  const clamped = Number.isFinite(percent) ? Math.max(0, Math.min(100, percent)) : 0;
  const message =
    typeof payload.message === "string" && payload.message.trim().length > 0
      ? payload.message
      : `超解像モデルを準備しています… (${clamped}%)`;
  setSuperResModelStatus(message, { percent: clamped });
}

async function provisionSuperResModel() {
  if (!invoke || el.btnProvisionSuperRes?.disabled) return;
  if (el.btnProvisionSuperRes) el.btnProvisionSuperRes.disabled = true;
  setSuperResModelStatus("超解像モデルの準備を確認しています…", { percent: 0 });
  try {
    const clean = state.options.clean ?? {};
    const message = await invoke("provision_super_res_model", {
      modelDir: clean.superResModelDir ?? clean.super_res_model_dir ?? null,
    });
    setSuperResModelStatus(
      typeof message === "string" && message.trim().length > 0
        ? message
        : "超解像モデルの準備が完了しました",
      { percent: 100, ready: true }
    );
  } catch (err) {
    setSuperResModelStatus(`超解像モデルを取得できませんでした: ${err}`, { error: true });
    appendLog(`[超解像モデル取得失敗] ${err}`, "error");
  } finally {
    if (el.btnProvisionSuperRes) el.btnProvisionSuperRes.disabled = false;
  }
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

function syncOptionLabels() {
  el.valRatio.textContent = state.options.ratio.toFixed(2);
  el.valOverlap.textContent = `${(state.options.overlap * 100).toFixed(1)}%`;
  el.valGutter.textContent = state.options.gutterThreshold.toFixed(1);
  el.gutterRow.classList.toggle("disabled", state.options.noVisual);
  el.optGutter.disabled = state.options.noVisual;
  if (el.advancedOptionsBadge) {
    const modified =
      Math.abs(state.options.ratio - DEFAULT_OPTIONS.ratio) > 1e-6 ||
      Math.abs(state.options.overlap - DEFAULT_OPTIONS.overlap) > 1e-6 ||
      Math.abs(state.options.gutterThreshold - DEFAULT_OPTIONS.gutterThreshold) > 1e-6 ||
      state.options.splitAxis !== DEFAULT_OPTIONS.splitAxis ||
      state.options.verticalOrder !== DEFAULT_OPTIONS.verticalOrder;
    el.advancedOptionsBadge.hidden = !modified;
  }
  updateDirectionStatus();
}

function persistSettings() {
  saveSettings({
    options: state.options,
    outputDir: state.outputDir,
    guiPreferences: state.guiPreferences,
  });
}

function applyGuiPreferencesToDom() {
  if (el.optCleanSpeculativeBackground) {
    el.optCleanSpeculativeBackground.checked =
      state.guiPreferences.speculativeBackground !== false;
  }
}

function ensureComparisonPreviewForCleanEdit() {
  if (state.previewMode === "compare") return;
  state.previewMode = "compare";
  const radio = el.previewModeGroup?.querySelector(
    'input[name="preview-mode"][value="compare"]'
  );
  if (radio) radio.checked = true;
}

function applyCleanOptionsToDom() {
  applyCleanOptionsToDomFromSchema(state.options.clean ?? DEFAULT_CLEAN_OPTIONS);
  if (el.cleanAdvancedOptionsBadge) {
    el.cleanAdvancedOptionsBadge.hidden = !isCleanOptionsModified(
      state.options.clean ?? DEFAULT_CLEAN_OPTIONS
    );
  }
}

function readCleanOptionsFromDom() {
  return readCleanOptionsFromDomFromSchema();
}

function applyOptionsToDom() {
  const dirRadio = el.directionGroup.querySelector(
    `input[name="direction-mode"][value="${state.options.directionMode}"]`
  );
  if (dirRadio) dirRadio.checked = true;
  el.optVisual.checked = !state.options.noVisual;
  el.optDropBlank.checked = Boolean(state.options.dropBlankPages);
  el.optPruneDroppedPages.checked = Boolean(state.options.pruneDroppedPages);
  el.optRedactHidden.checked = Boolean(state.options.redactHidden);
  el.optSplitAxis.value = state.options.splitAxis;
  el.optVerticalOrder.value = state.options.verticalOrder;
  el.optRatio.value = String(state.options.ratio);
  el.optOverlap.value = String(state.options.overlap);
  el.optGutter.value = String(state.options.gutterThreshold);
  applyCleanOptionsToDom();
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

function renderQueue() {
  el.queueCount.textContent = `(${state.queue.length})`;
  el.btnClearQueue.disabled = state.queue.length === 0 || state.busy;
  el.btnRun.disabled = state.queue.length === 0 || state.busy;
  refreshSuggestProgress();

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

    const outputName = extractOutputFilename(item.outputPath);

    const main = document.createElement("div");
    main.className = "queue-item-main";
    main.title = outputName ? `${item.path}\n出力: ${item.outputPath}` : item.path;

    const name = document.createElement("div");
    name.className = "queue-item-name";
    if (outputName) {
      name.classList.add("has-output");
      const srcSpan = document.createElement("span");
      srcSpan.className = "queue-item-source";
      srcSpan.textContent = item.name;
      const arrow = document.createElement("span");
      arrow.className = "queue-item-arrow";
      arrow.setAttribute("aria-hidden", "true");
      arrow.textContent = "→";
      const outSpan = document.createElement("span");
      outSpan.className = "queue-item-output";
      outSpan.textContent = outputName;
      outSpan.title = item.outputPath;
      name.appendChild(srcSpan);
      name.appendChild(arrow);
      name.appendChild(outSpan);
    } else {
      name.textContent = item.name;
    }

    const meta = document.createElement("div");
    meta.className = "queue-item-meta";
    const ovCount = Object.keys(item.overrides).length;
    const ovNote = ovCount > 0 ? ` / 手動${ovCount}p` : "";
    const textCount = item.inspection?.textLayer?.pagesWithText ?? 0;
    const textNote = textCount > 0 ? ` / テキスト ${textCount}p` : "";
    if (item.error) {
      meta.textContent = `エラー: ${item.error}`;
    } else if (item.status === "inspecting") {
      meta.textContent = "判定中…";
    } else if (item.status === "done" && item.inspection) {
      meta.textContent = `完了: ${item.inspection.inputPages}p → ${item.inspection.outputPages}p${ovNote}${textNote}`;
    } else if (item.inspection) {
      const dirTag = getEffectiveRtl(item, state.options.directionMode) ? "右開き" : "左開き";
      meta.textContent = `${item.inspection.inputPages}p → ${item.inspection.outputPages}p (${dirTag}${ovNote})${textNote}`;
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

    if (textCount > 0) {
      const textSelect = document.createElement("select");
      textSelect.className = "text-decision";
      textSelect.title = "このファイルのテキスト層の扱い";
      textSelect.setAttribute("aria-label", `${item.name} のテキスト層の扱い`);
      textSelect.disabled = state.busy;
      for (const [value, label] of [
        ["auto", "全体設定に従う"],
        ["keep", "残す"],
        ["replace", "置き換える"],
      ]) {
        const opt = document.createElement("option");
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
  cancelSpeculativeJob(path);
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
    selectFile(state.selectedPath);
  } else {
    clearPreview();
  }
}

function clearPreview() {
  previewController.resetPreviewState();
  finishPreviewPan();
  attachCleanOverlaysToTarget(el.previewCanvasWrap);
  state.previewComparePos = 50;
  hideComparisonStage();
  updateComparisonPosition(50);
  if (el.afterSpreadWrap) {
    el.afterSpreadWrap.hidden = true;
    el.afterSpreadWrap.replaceChildren();
  }
  el.previewCanvasWrap?.classList.remove("is-after-spread");
  if (el.previewImg) el.previewImg.hidden = false;
  el.summaryStrip.hidden = true;
  el.verdictBanner.hidden = true;
  el.previewCanvasWrap.hidden = true;
  el.previewLoading.hidden = true;
  hideDewarpOverlay();
  el.previewEmpty.hidden = false;
  updatePreviewZoomControls();
  el.pageSelect.innerHTML = "";
  el.pageSelect.disabled = true;
  el.pageFilterGroup.disabled = true;
  el.btnPrevPage.disabled = true;
  el.btnNextPage.disabled = true;
  if (el.cleanPageControls) el.cleanPageControls.hidden = true;
  if (el.outputPageSelectRow) el.outputPageSelectRow.hidden = true;
  if (el.cleanBoxOverlay) el.cleanBoxOverlay.hidden = true;
  const badge = document.getElementById("page-text-badge");
  if (badge) badge.hidden = true;
}

async function selectFile(path) {
  if (state.selectedPath !== path) state.previewComparePos = 50;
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
      cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
    });
    item.inspection = res;
    recalcInspectionCounts(item);
    state.cleanControls = pruneCleanState(state.cleanControls, item.path, {
      inputPages: res.inputPages,
      outputPages: res.outputPages,
    });
    for (const key of Object.keys(state.selectedOutputPages)) {
      if (key.startsWith(`${item.path}::`)) delete state.selectedOutputPages[key];
    }
    item.status = item.outputPath ? "done" : "ready";
  } catch (err) {
    item.status = "error";
    item.error = String(err);
    appendLog(`[検査エラー] ${item.name}: ${err}`, "error");
  }
  renderQueue();
  updateDirectionStatus();
  scheduleSpeculativeJob();
}

function updatePreviewControls() {
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (!item || !item.inspection) {
    clearPreview();
    return;
  }

  recalcInspectionCounts(item);
  const ins = item.inspection;
  const dirLabel = getEffectiveRtl(item, state.options.directionMode) ? "右開き" : "左開き";
  const dropNote = ins.droppedCount > 0 ? ` / 削除 ${ins.droppedCount}件` : "";
  el.summaryStrip.hidden = false;
  el.summaryFile.textContent = ins.fileName;
  el.summaryCounts.textContent = `${ins.inputPages}ページ → ${ins.outputPages}ページ（見開き ${ins.splitCount}件${dropNote} / ${dirLabel}）`;

  const filtered = getFilteredPages(ins, state.filter);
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
    previewController.cancelPendingPreview();
    finishPreviewPan();
    updatePreviewZoomControls();
    updateTextBadge(null, 0);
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
  updateTextBadge(item, state.currentPage);
  updateCleanPageControls(item, pageInfo);
}

function updateTextBadge(item, pageNumber) {
  let badge = document.getElementById("page-text-badge");
  if (!badge) {
    badge = document.createElement("span");
    badge.id = "page-text-badge";
    badge.className = "text-layer-badge";
    badge.textContent = "テキスト層あり";
    document.querySelector(".page-nav")?.appendChild(badge);
  }
  const pages = item?.inspection?.textLayer?.pages;
  // The preview pager addresses input pages; match via sourceInputPage
  // (outputPageNumber shifts after splits, so it would misattribute).
  const hasText =
    Array.isArray(pages) && pages.some((pg) => pg?.sourceInputPage === pageNumber);
  badge.hidden = !hasText;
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
  } else if (action === "top") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "上のみ出力（下削除）";
  } else if (action === "bottom") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "下のみ出力（上削除）";
  } else if (action === "split_tb") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "上下2分割対象";
  } else if (action === "split") {
    el.verdictStatus.className = "verdict-status is-split";
    el.verdictStatus.textContent = "2分割対象";
  } else {
    el.verdictStatus.className = "verdict-status is-keep";
    el.verdictStatus.textContent = "単ページ維持";
  }

  const manualReasons = {
    split: "手動指定により2分割",
    split_tb: "手動指定により上下2分割",
    keep: "手動指定により単ページ維持",
    left: "手動指定により左半分のみ出力（右半分を削除）",
    right: "手動指定により右半分のみ出力（左半分を削除）",
    top: "手動指定により上半分のみ出力（下半分を削除）",
    bottom: "手動指定により下半分のみ出力（上半分を削除）",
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
    if (action === "split_tb" && (pageInfo.topHalfBlank || pageInfo.bottomHalfBlank)) {
      const side = pageInfo.bottomHalfBlank ? "下半分" : "上半分";
      text += `（${side}はほぼ白紙）`;
    }
    el.verdictReason.textContent = text;
  }

  el.verdictMeta.textContent =
    `${Math.round(pageInfo.displayWidth)}×${Math.round(pageInfo.displayHeight)}pt` +
    ` / 比率 ${pageInfo.aspectRatio.toFixed(2)}` +
    (pageInfo.rotationDegrees ? ` / 回転 ${pageInfo.rotationDegrees}°` : "");

  const axis = currentPageAxis(pageInfo);
  const axisRadio = el.pageAxisGroup.querySelector(`input[name="page-axis"][value="${axis}"]`);
  if (axisRadio) axisRadio.checked = true;

  const overrideVal = pageInfo.manualOverride ?? "auto";
  renderOverrideChoices(axis, overrideVal);
}

function pageAxisKey(pageInfo) {
  return `${state.selectedPath}::${pageInfo.pageNumber}`;
}

function currentPageAxis(pageInfo) {
  const manualAxis = pageInfo.manualOverride?.endsWith("_tb") ||
    pageInfo.manualOverride === "top" ||
    pageInfo.manualOverride === "bottom"
    ? "tb"
    : null;
  return inferAxis(
    pageInfo,
    state.options.splitAxis,
    state.pageAxis[pageAxisKey(pageInfo)] ?? manualAxis
  );
}

function renderOverrideChoices(axis, selected) {
  const labels = overrideChoices(axis).map((choice) => {
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = "radio";
    input.name = "page-override";
    input.value = choice.value;
    input.checked = choice.value === selected;
    const span = document.createElement("span");
    span.textContent = choice.label;
    label.append(input, span);
    return label;
  });
  const legend = el.pageOverrideGroup.querySelector("legend");
  el.pageOverrideGroup.replaceChildren(...(legend ? [legend] : []), ...labels);
}

function updateSplitOverlay(item, pageInfo) {
  const view = overlayState(pageInfo, state.options, {
    effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
  });
  if (state.previewMode !== "before" || view.hidden) {
    el.splitOverlay.hidden = true;
    return;
  }

  el.splitOverlay.hidden = false;
  el.splitOverlay.classList.toggle("is-vertical", view.isVertical);
  el.splitOverlay.style.setProperty("--split-pos", `${view.lineOffsetPct}%`);

  el.splitLine.hidden = view.isWholeDrop;
  el.cropMarkTop.hidden = view.isWholeDrop;
  el.cropMarkBottom.hidden = view.isWholeDrop;

  el.overlapBand.style.width = view.isVertical ? "" : `${view.overlapPct}%`;
  el.overlapBand.style.height = view.isVertical ? `${view.overlapPct}%` : "";
  el.overlapBand.hidden = !view.showOverlap;

  el.dropMask.className = "drop-mask";
  el.dropMask.hidden = view.maskClass === "";
  if (view.maskClass) el.dropMask.classList.add(view.maskClass);

  el.badgeLeft.classList.toggle("is-dropped", view.first.dropped);
  el.badgeLeft.textContent = view.first.text;
  el.badgeLeft.hidden = false;
  el.badgeRight.hidden = view.second === null;
  el.badgeRight.classList.toggle("is-dropped", view.second?.dropped === true);
  if (view.second) el.badgeRight.textContent = view.second.text;
}

function attachCleanOverlaysToTarget(targetEl) {
  if (!targetEl) return;
  for (const overlay of [el.cleanBoxOverlay, el.dewarpOverlay]) {
    if (overlay && overlay.parentElement !== targetEl) {
      targetEl.appendChild(overlay);
    }
  }
}

function activeAfterCard(outputPageNumber = null) {
  if (!el.afterSpreadWrap || el.afterSpreadWrap.hidden) return null;
  if (outputPageNumber != null) {
    return el.afterSpreadWrap.querySelector(
      `.preview-page-card[data-output-page="${outputPageNumber}"]`
    );
  }
  return (
    el.afterSpreadWrap.querySelector(".preview-page-card.is-selected") ??
    el.afterSpreadWrap.querySelector(".preview-page-card")
  );
}

function activeCleanBoxTargetImg() {
  if (state.previewMode === "after" && state.previewAfterState) {
    return activeAfterCard()?.querySelector("img") ?? el.previewImg;
  }
  return el.previewImg;
}

function syncAfterCardSelection(outputPage) {
  if (!el.afterSpreadWrap || !state.previewAfterState) return null;
  const multi = state.previewAfterState.slots.length > 1;
  let selectedCard = null;
  for (const card of el.afterSpreadWrap.querySelectorAll(".preview-page-card")) {
    const isMatch = Number(card.dataset.outputPage) === outputPage;
    card.classList.toggle("is-selected", multi && isMatch);
    card.classList.toggle("is-single", !multi);
    card.setAttribute("aria-pressed", multi ? String(isMatch) : "false");
    if (isMatch) selectedCard = card;
  }
  state.previewAfterState.selectedOutputPage = outputPage;
  return selectedCard;
}

function updateCleanBoxOverlay(item, outputPageNumber) {
  if (!el.cleanBoxOverlay || !el.cleanBoxRect) return;
  const visible =
    state.previewMode === "after" &&
    item &&
    outputPageNumber != null &&
    !el.previewCanvasWrap.hidden;
  if (visible && state.previewAfterState) {
    const card = syncAfterCardSelection(outputPageNumber);
    attachCleanOverlaysToTarget(card ?? el.previewCanvasWrap);
  } else {
    attachCleanOverlaysToTarget(el.previewCanvasWrap);
  }
  el.cleanBoxOverlay.hidden = !visible;
  if (!visible) return;
  const box = getContentBox(state.cleanControls, item.path, outputPageNumber);
  el.cleanBoxRect.style.left = `${box.x0 * 100}%`;
  el.cleanBoxRect.style.top = `${box.y0 * 100}%`;
  el.cleanBoxRect.style.width = `${(box.x1 - box.x0) * 100}%`;
  el.cleanBoxRect.style.height = `${(box.y1 - box.y0) * 100}%`;
}

/* ---- Dewarp mesh editor (blue grid + red control points) ---- */

function dewarpHalfFor(item, pageInfo, outputPage) {
  const pages = outputPagesForInputPage(item?.inspection, pageInfo?.pageNumber);
  const entry = pages.find((p) => p.outputPageNumber === outputPage);
  let half = entry?.half ?? "single";
  // A split emits both halves, but RTL output order lists the right half
  // first; the Before preview still shows the full spread image.
  if (
    pages.length === 2 &&
    (half === "left" || half === "right") &&
    getEffectiveRtl(item, state.options.directionMode)
  ) {
    half = half === "left" ? "right" : "left";
  }
  return half;
}

function dewarpEstimateKey(item, outputPage) {
  return `${item.path}::${outputPage}::${cleanPreviewSignature(item, outputPage)}`;
}

function pageDewarpIsActive(item, outputPage) {
  if (!item || outputPage == null) return false;
  const mode = getPageDewarpMode(state.cleanControls, item.path, outputPage);
  if (mode === "off") return false;
  if (getPageDewarpMesh(state.cleanControls, item.path, outputPage) != null) return true;
  return state.options.clean.dewarp || mode === "auto";
}

/** Manual mesh if set, otherwise the cached auto-estimated mesh (null when off). */
function displayedDewarpMesh(item, outputPage) {
  if (!pageDewarpIsActive(item, outputPage)) return null;
  const manual = getPageDewarpMesh(state.cleanControls, item.path, outputPage);
  if (manual) return manual;
  return state.dewarpEstimates.get(dewarpEstimateKey(item, outputPage)) ?? null;
}

function hideDewarpOverlay() {
  if (!el.dewarpOverlay) return;
  el.dewarpOverlay.hidden = true;
}

function drawDewarpOverlay(item, pageInfo, outputPage, mesh) {
  if (state.previewMode === "compare") {
    hideDewarpOverlay();
    return;
  }
  if (!el.dewarpOverlay || !el.dewarpGridLines || !el.dewarpHandles || !mesh) {
    hideDewarpOverlay();
    return;
  }
  const after = state.previewMode === "after";
  const rect = after
    ? { left: 0, top: 0, width: 1, height: 1 }
    : halfOverlayRect(dewarpHalfFor(item, pageInfo, outputPage));
  el.dewarpOverlay.hidden = false;
  el.dewarpOverlay.style.left = `${rect.left * 100}%`;
  el.dewarpOverlay.style.top = `${rect.top * 100}%`;
  el.dewarpOverlay.style.width = `${rect.width * 100}%`;
  el.dewarpOverlay.style.height = `${rect.height * 100}%`;
  el.dewarpOverlay.classList.toggle("is-readonly", after);

  const grid = meshGridLines(mesh, { columns: 8, rows: 5 });
  const polyline = (points, boundary) => {
    const line = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
    line.setAttribute("points", points.map(([x, y]) => `${x},${y}`).join(" "));
    line.setAttribute(
      "class",
      boundary ? "dewarp-grid-line dewarp-grid-boundary" : "dewarp-grid-line"
    );
    return line;
  };
  const lines = [];
  grid.horizontals.forEach((points, i) =>
    lines.push(polyline(points, i === 0 || i === grid.horizontals.length - 1))
  );
  grid.verticals.forEach((points) => lines.push(polyline(points, false)));
  el.dewarpGridLines.replaceChildren(...lines);

  const handles = [];
  for (const curve of ["top", "bottom"]) {
    mesh[curve].forEach(([x, y], index) => {
      const handle = document.createElement("button");
      handle.type = "button";
      handle.className = "dewarp-handle";
      handle.dataset.curve = curve;
      handle.dataset.index = String(index);
      handle.style.left = `${x * 100}%`;
      handle.style.top = `${y * 100}%`;
      handle.setAttribute(
        "aria-label",
        `${curve === "top" ? "上辺" : "下辺"}の湾曲制御点 ${index + 1}`
      );
      handles.push(handle);
    });
  }
  el.dewarpHandles.replaceChildren(...handles);
}

/**
 * Redraw the mesh for the selected output page. Auto meshes are fetched once
 * per configuration signature and cached; no IPC runs while dragging.
 */
async function refreshDewarpOverlay(item, pageInfo) {
  if (!el.dewarpOverlay) return;
  if (!item || !pageInfo || el.previewCanvasWrap.hidden || state.previewMode === "compare") {
    hideDewarpOverlay();
    return;
  }
  const outputPage = selectedOutputPageFor(item, pageInfo);
  if (outputPage == null || !pageDewarpIsActive(item, outputPage)) {
    hideDewarpOverlay();
    return;
  }
  const mesh = displayedDewarpMesh(item, outputPage);
  if (mesh) {
    drawDewarpOverlay(item, pageInfo, outputPage, mesh);
    return;
  }
  hideDewarpOverlay();
  if (!invoke) return;
  const key = dewarpEstimateKey(item, outputPage);
  if (state.dewarpEstimates.has(key) || state.dewarpEstimatePending.has(key)) return;
  state.dewarpEstimatePending.add(key);
  const modeAtRequest = state.previewMode;
  try {
    const res = await invoke("estimate_dewarp_mesh", {
      path: item.path,
      outputPageNumber: outputPage,
      options: state.options,
      pageOverrides: item.overrides,
      cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
    });
    const estimated = fromBackendMesh(res?.mesh);
    if (estimated) state.dewarpEstimates.set(key, estimated);
  } catch {
    // The preview error path already reports failures; a missing mesh just
    // hides the editor overlay.
  } finally {
    state.dewarpEstimatePending.delete(key);
  }
  if (
    state.selectedPath === item.path &&
    state.currentPage === pageInfo.pageNumber &&
    state.previewMode === modeAtRequest
  ) {
    const current = displayedDewarpMesh(item, outputPage);
    if (current && dewarpEstimateKey(item, outputPage) === key) {
      drawDewarpOverlay(item, pageInfo, outputPage, current);
    }
  }
}

function selectedOutputPageFor(item, pageInfo) {
  if (!item || !pageInfo) return null;
  const pages = outputPagesForInputPage(item.inspection, pageInfo.pageNumber);
  const key = `${item.path}::${pageInfo.pageNumber}`;
  return normalizeSelectedOutputPage(pages, state.selectedOutputPages[key]);
}

function updateCleanPageControls(item, pageInfo) {
  if (!el.cleanPageControls) return;
  if (!item || !pageInfo || !item.inspection) {
    el.cleanPageControls.hidden = true;
    updateCleanBoxOverlay(null, null);
    hideDewarpOverlay();
    return;
  }
  el.cleanPageControls.hidden = false;
  const inputPage = pageInfo.pageNumber;
  const outputPages = outputPagesForInputPage(item.inspection, inputPage);
  const outputPage = selectedOutputPageFor(item, pageInfo);
  const slotSpec = afterPreviewSlots(pageInfo, outputPages, state.options, {
    effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
  });
  const slotLabelByPage = new Map(slotSpec.slots.map((s) => [s.outputPageNumber, s.label]));
  if (el.outputPageSelect && el.outputPageSelectRow) {
    const show = outputPages.length > 1;
    el.outputPageSelectRow.hidden = !show;
    el.outputPageSelect.disabled = !show;
    el.outputPageSelect.replaceChildren(
      ...outputPages.map((entry) => {
        const opt = document.createElement("option");
        opt.value = String(entry.outputPageNumber);
        opt.textContent = slotLabelByPage.get(entry.outputPageNumber) ?? `出力 ${entry.outputPageNumber}`;
        return opt;
      })
    );
    if (outputPage != null) el.outputPageSelect.value = String(outputPage);
  }
  const rotation = getPageRotation(state.cleanControls, item.path, inputPage);
  if (el.cleanRotationLabel) el.cleanRotationLabel.textContent = `${rotation}°`;
  if (el.optCleanPageDisable) {
    el.optCleanPageDisable.checked =
      outputPage == null ? false : isNoCleanPage(state.cleanControls, item.path, outputPage);
    el.optCleanPageDisable.disabled = outputPage == null;
  }
  if (el.optCleanPageMode) {
    el.optCleanPageMode.value =
      outputPage == null ? "" : getCleanModePage(state.cleanControls, item.path, outputPage);
    el.optCleanPageMode.disabled = outputPage == null;
  }
  if (el.optDewarpPageMode) {
    const manual =
      outputPage == null ? null : getPageDewarpMesh(state.cleanControls, item.path, outputPage);
    el.optDewarpPageMode.value =
      manual != null
        ? "manual"
        : outputPage == null
          ? ""
          : getPageDewarpMode(state.cleanControls, item.path, outputPage);
    el.optDewarpPageMode.disabled = outputPage == null;
  }
  if (el.btnCleanBoxReset) el.btnCleanBoxReset.disabled = outputPage == null;
  if (el.btnDewarpReset) el.btnDewarpReset.disabled = outputPage == null;
  updateCleanBoxOverlay(item, outputPage);
  refreshDewarpOverlay(item, pageInfo);
}

function cleanPreviewSignatureForPage(item, outputPageNumber) {
  return previewController.cleanPreviewSignature(item, outputPageNumber);
}

function cleanPreviewSignature(item, outputPageNumber) {
  return cleanPreviewSignatureForPage(item, outputPageNumber);
}

function afterSlotBaseKey(item, inputPageNumber, outputPageNumber) {
  return previewController.afterSlotBaseKey(item, inputPageNumber, outputPageNumber);
}

const PREVIEW_FIT_PADDING = 24;

function updatePreviewZoomControls() {
  const z = state.previewZoom;
  const previewVisible = Boolean(el.previewCanvasWrap && !el.previewCanvasWrap.hidden);
  if (el.previewZoomBar) el.previewZoomBar.hidden = !previewVisible;
  if (el.btnPreviewZoomOut) el.btnPreviewZoomOut.disabled = !canStepPreviewZoom(z, -1);
  if (el.btnPreviewZoomIn) el.btnPreviewZoomIn.disabled = !canStepPreviewZoom(z, 1);
  if (el.btnPreviewFit) el.btnPreviewFit.classList.toggle("is-active", z.mode === "fit");
  if (el.btnPreviewActualSize) {
    el.btnPreviewActualSize.classList.toggle(
      "is-active",
      z.mode === "manual" && Math.abs(z.percent - 100) < 1e-6
    );
  }
  const compareMode = state.previewMode === "compare";
  const handActive = !compareMode && (z.handTool === true || z.spaceHeld === true);
  if (el.btnPreviewHandTool) {
    el.btnPreviewHandTool.disabled = compareMode;
    el.btnPreviewHandTool.setAttribute("aria-pressed", String(handActive));
    el.btnPreviewHandTool.classList.toggle("is-active", handActive);
  }
  if (el.previewStage) el.previewStage.classList.toggle("is-hand-tool", handActive);
}

function applyPreviewZoomState(nextState) {
  state.previewZoom = { ...state.previewZoom, ...nextState };
  applyPreviewLayout({ preserveCenter: true });
  updatePreviewZoomControls();
  previewController.schedulePreviewHighRes();
}

function handlePreviewStageResize() {
  if (el.previewCanvasWrap?.hidden || !(state.previewPageSize.widthPt > 0)) return;
  if (state.previewZoom.mode === "fit") {
    applyPreviewLayout();
  }
}

function isSpaceKey(event) {
  return event.key === " " || event.code === "Space";
}

function isTextEditingTarget(target) {
  if (typeof HTMLElement === "undefined" || !(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  return ["INPUT", "TEXTAREA", "SELECT", "BUTTON"].includes(target.tagName);
}

function applyPreviewLayout({ preserveCenter = false, resetScroll = false } = {}) {
  const stage = el.previewScroll;
  if (!stage || !el.previewCanvasWrap) {
    updatePreviewZoomControls();
    return;
  }
  const afterState = state.previewMode === "after" ? state.previewAfterState : null;
  if (afterState && afterState.slots.length > 0) {
    const pages = afterState.slots.map((slot) => slot.pageSize);
    if (pages.some((p) => !(p.widthPt > 0) || !(p.heightPt > 0))) {
      updatePreviewZoomControls();
      return;
    }
    let spread;
    if (state.previewZoom.mode === "fit") {
      spread = computeSpreadFitScale({
        viewportWidth: stage.clientWidth,
        viewportHeight: stage.clientHeight,
        pages,
        layout: afterState.layout,
        padding: PREVIEW_FIT_PADDING,
        gap: PREVIEW_SPREAD_GAP_PX,
      });
      state.previewZoom.fitPercent = spread.percent;
      state.previewZoom.percent = spread.percent;
    } else {
      spread = computeSpreadLayout({
        pages,
        layout: afterState.layout,
        zoomPercent: state.previewZoom.percent,
        gap: PREVIEW_SPREAD_GAP_PX,
      });
    }
    if (spread.items.length === 0) {
      updatePreviewZoomControls();
      return;
    }
    let centerX = 0.5;
    let centerY = 0.5;
    if (preserveCenter && !el.previewCanvasWrap.hidden) {
      const stageRect = stage.getBoundingClientRect();
      const rect = el.previewCanvasWrap.getBoundingClientRect();
      if (rect.width > 0) {
        centerX = (stageRect.left + stage.clientWidth / 2 - rect.left) / rect.width;
      }
      if (rect.height > 0) {
        centerY = (stageRect.top + stage.clientHeight / 2 - rect.top) / rect.height;
      }
    }
    el.previewCanvasWrap.style.width = `${spread.width}px`;
    el.previewCanvasWrap.style.height = `${spread.height}px`;
    if (el.afterSpreadWrap) {
      el.afterSpreadWrap.style.gap = `${spread.gap}px`;
      const cards = el.afterSpreadWrap.querySelectorAll(".preview-page-card");
      cards.forEach((card, index) => {
        const dim = spread.items[index];
        if (dim) {
          card.style.width = `${dim.width}px`;
          card.style.height = `${dim.height}px`;
        }
      });
    }
    if (resetScroll) {
      stage.scrollLeft = 0;
      stage.scrollTop = 0;
    } else if (preserveCenter) {
      const stageRect = stage.getBoundingClientRect();
      const rect = el.previewCanvasWrap.getBoundingClientRect();
      const deltaX = rect.left + centerX * rect.width - (stageRect.left + stage.clientWidth / 2);
      const deltaY = rect.top + centerY * rect.height - (stageRect.top + stage.clientHeight / 2);
      stage.scrollLeft += deltaX;
      stage.scrollTop += deltaY;
    }
    updatePreviewZoomControls();
    return;
  }

  const size = state.previewPageSize;
  if (!(size.widthPt > 0) || !(size.heightPt > 0)) {
    updatePreviewZoomControls();
    return;
  }
  if (state.previewZoom.mode === "fit") {
    const fit = computeFitScale({
      viewportWidth: stage.clientWidth,
      viewportHeight: stage.clientHeight,
      pageWidthPt: size.widthPt,
      pageHeightPt: size.heightPt,
      padding: PREVIEW_FIT_PADDING,
    });
    state.previewZoom.fitPercent = fit.percent;
    state.previewZoom.percent = fit.percent;
  }

  let centerX = 0.5;
  let centerY = 0.5;
  if (preserveCenter && !el.previewCanvasWrap.hidden) {
    const stageRect = stage.getBoundingClientRect();
    const rect = el.previewCanvasWrap.getBoundingClientRect();
    if (rect.width > 0) {
      centerX = (stageRect.left + stage.clientWidth / 2 - rect.left) / rect.width;
    }
    if (rect.height > 0) {
      centerY = (stageRect.top + stage.clientHeight / 2 - rect.top) / rect.height;
    }
  }

  const css = pageCssSize(size.widthPt, size.heightPt, state.previewZoom.percent);
  if (css.width > 0 && css.height > 0) {
    el.previewCanvasWrap.style.width = `${css.width}px`;
    el.previewCanvasWrap.style.height = `${css.height}px`;
  }

  if (resetScroll) {
    stage.scrollLeft = 0;
    stage.scrollTop = 0;
  } else if (preserveCenter) {
    const stageRect = stage.getBoundingClientRect();
    const rect = el.previewCanvasWrap.getBoundingClientRect();
    const deltaX = rect.left + centerX * rect.width - (stageRect.left + stage.clientWidth / 2);
    const deltaY = rect.top + centerY * rect.height - (stageRect.top + stage.clientHeight / 2);
    stage.scrollLeft += deltaX;
    stage.scrollTop += deltaY;
  }
  updatePreviewZoomControls();
}

function finishPreviewPan() {
  if (previewPanState && el.previewCanvasWrap?.releasePointerCapture) {
    try {
      el.previewCanvasWrap.releasePointerCapture(previewPanState.pointerId);
    } catch {
      // Capture may already be gone after pointer cancel or window blur.
    }
  }
  previewPanState = null;
  el.previewStage?.classList.remove("is-panning");
}

function showPreviewResponse(res, item, pageInfo, { resetScroll = false } = {}) {
  const size = resolvePreviewPageSize({
    pageWidthPt: res.pageWidthPt,
    pageHeightPt: res.pageHeightPt,
    renderedWidth: res.width,
    renderedHeight: res.height,
  });
  state.previewAfterState = null;
  state.previewPageSize = size;
  attachCleanOverlaysToTarget(el.previewCanvasWrap);
  el.previewCanvasWrap.classList.remove("is-after-spread");
  if (el.afterSpreadWrap) {
    el.afterSpreadWrap.hidden = true;
    el.afterSpreadWrap.replaceChildren();
  }
  hideComparisonStage();
  el.previewImg.hidden = false;
  el.previewLoading.hidden = true;
  el.previewCanvasWrap.hidden = false;
  el.previewImg.src = res.dataUrl;
  applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
  updateSplitOverlay(item, pageInfo);
  updateCleanPageControls(item, pageInfo);
  updatePreviewZoomControls();
}

function showAfterSpreadResponse(slotResponses, slotSpec, item, pageInfo, { resetScroll = false } = {}) {
  attachCleanOverlaysToTarget(el.previewCanvasWrap);
  const slotEntries = slotSpec.slots.map((slot, idx) => {
    const res = slotResponses[idx];
    const pageSize = resolvePreviewPageSize({
      pageWidthPt: res.pageWidthPt,
      pageHeightPt: res.pageHeightPt,
      renderedWidth: res.width,
      renderedHeight: res.height,
    });
    return {
      ...slot,
      pageSize,
      bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
      baseKey: afterSlotBaseKey(item, pageInfo.pageNumber, slot.outputPageNumber),
    };
  });
  const selectedOutputPage = selectedOutputPageFor(item, pageInfo);
  state.previewAfterState = {
    layout: slotSpec.layout,
    slots: slotEntries,
    selectedOutputPage,
  };
  state.previewPageSize = {
    widthPt:
      slotSpec.layout === "row"
        ? slotEntries.reduce((sum, s) => sum + s.pageSize.widthPt, 0)
        : Math.max(...slotEntries.map((s) => s.pageSize.widthPt)),
    heightPt:
      slotSpec.layout === "column"
        ? slotEntries.reduce((sum, s) => sum + s.pageSize.heightPt, 0)
        : Math.max(...slotEntries.map((s) => s.pageSize.heightPt)),
    hasPhysicalSize: slotEntries.every((s) => s.pageSize.hasPhysicalSize),
  };

  const multi = slotEntries.length > 1;
  const cards = slotEntries.map((slot, idx) => {
    const res = slotResponses[idx];
    const card = document.createElement("div");
    card.className = "preview-page-card";
    if (!multi) card.classList.add("is-single");
    if (multi && slot.outputPageNumber === selectedOutputPage) {
      card.classList.add("is-selected");
    }
    card.dataset.outputPage = String(slot.outputPageNumber);
    card.dataset.side = slot.side;
    card.setAttribute("role", multi ? "button" : "group");
    card.setAttribute("aria-label", slot.label);
    if (multi) card.setAttribute("aria-pressed", String(slot.outputPageNumber === selectedOutputPage));

    const img = document.createElement("img");
    img.src = res.dataUrl;
    img.alt = `${slot.label} プレビュー`;
    img.draggable = false;

    const badge = document.createElement("span");
    badge.className = "side-label tabular-num";
    badge.textContent = slot.label;

    card.append(img, badge);
    return card;
  });

  hideComparisonStage();
  el.previewLoading.hidden = true;
  el.previewImg.hidden = true;
  el.splitOverlay.hidden = true;
  el.previewCanvasWrap.classList.add("is-after-spread");
  if (el.afterSpreadWrap) {
    el.afterSpreadWrap.classList.toggle("is-column", slotSpec.layout === "column");
    el.afterSpreadWrap.replaceChildren(...cards);
    el.afterSpreadWrap.hidden = false;
  }
  el.previewCanvasWrap.hidden = false;
  applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
  updateCleanPageControls(item, pageInfo);
  updatePreviewZoomControls();
}

function hideComparisonStage(clearImages = true) {
  if (el.comparisonWrap) el.comparisonWrap.hidden = true;
  if (clearImages) {
    el.comparisonBefore?.removeAttribute("src");
    el.comparisonAfter?.removeAttribute("src");
  }
}

function updateComparisonPosition(percent) {
  const pos = clampComparisonPercent(percent);
  state.previewComparePos = pos;
  if (el.comparisonWrap) el.comparisonWrap.style.setProperty("--compare-pos", `${pos}%`);
  if (el.comparisonRange && el.comparisonRange.value !== String(pos)) {
    el.comparisonRange.value = String(pos);
  }
}

function showComparisonResponse(res, item, pageInfo, { resetScroll = false } = {}) {
  const size = resolvePreviewPageSize({
    pageWidthPt: res.after.pageWidthPt,
    pageHeightPt: res.after.pageHeightPt,
    renderedWidth: res.after.width,
    renderedHeight: res.after.height,
  });
  state.previewAfterState = null;
  state.previewPageSize = size;
  attachCleanOverlaysToTarget(el.previewCanvasWrap);
  el.previewCanvasWrap.classList.remove("is-after-spread");
  if (el.afterSpreadWrap) {
    el.afterSpreadWrap.hidden = true;
    el.afterSpreadWrap.replaceChildren();
  }
  el.previewImg.hidden = true;
  el.splitOverlay.hidden = true;
  if (el.comparisonBefore) el.comparisonBefore.src = res.before.dataUrl;
  if (el.comparisonAfter) el.comparisonAfter.src = res.after.dataUrl;
  if (el.comparisonWrap) el.comparisonWrap.hidden = false;
  el.previewLoading.hidden = true;
  el.previewCanvasWrap.hidden = false;
  updateComparisonPosition(state.previewComparePos);
  applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
  updateCleanPageControls(item, pageInfo);
  updatePreviewZoomControls();
}

function applyComparisonHighRes(res, baseKey, bucket) {
  if (
    state.previewBaseKey !== baseKey ||
    state.previewMode !== "compare" ||
    el.previewCanvasWrap.hidden ||
    !res?.before ||
    !res?.after
  ) {
    return false;
  }
  if (bucket < state.previewRenderBucket) return false;
  const size = resolvePreviewPageSize({
    pageWidthPt: res.after.pageWidthPt,
    pageHeightPt: res.after.pageHeightPt,
    renderedWidth: res.after.width,
    renderedHeight: res.after.height,
  });
  if (size.widthPt > 0 && size.heightPt > 0) state.previewPageSize = size;
  if (el.comparisonBefore) el.comparisonBefore.src = res.before.dataUrl;
  if (el.comparisonAfter) el.comparisonAfter.src = res.after.dataUrl;
  state.previewRenderBucket = bucket;
  applyPreviewLayout({ preserveCenter: true });
  updateComparisonPosition(state.previewComparePos);
  return true;
}

function applyHighResPreview(res, baseKey, bucket) {
  if (state.previewBaseKey !== baseKey || el.previewCanvasWrap.hidden) return false;
  if (bucket < state.previewRenderBucket) return false;
  const size = resolvePreviewPageSize({
    pageWidthPt: res.pageWidthPt,
    pageHeightPt: res.pageHeightPt,
    renderedWidth: res.width,
    renderedHeight: res.height,
  });
  if (size.widthPt > 0 && size.heightPt > 0) state.previewPageSize = size;
  el.previewImg.src = res.dataUrl;
  state.previewRenderBucket = bucket;
  applyPreviewLayout({ preserveCenter: true });
  const item = state.queue.find((q) => q.path === state.selectedPath);
  if (item?.inspection) {
    const pageInfo = getFilteredPages(item.inspection, state.filter).find(
      (p) => p.pageNumber === state.currentPage
    );
    if (pageInfo) {
      updateSplitOverlay(item, pageInfo);
      updateCleanPageControls(item, pageInfo);
    }
  }
  return true;
}

function applyAfterHighResResponses(responses, baseKey, bucket) {
  if (state.previewBaseKey !== baseKey || !state.previewAfterState || el.previewCanvasWrap.hidden) {
    return false;
  }
  let changed = false;
  for (const res of responses) {
    const slot = state.previewAfterState.slots.find((s) => s.outputPageNumber === res.pageNumber);
    if (!slot || bucket < slot.bucket) continue;
    const size = resolvePreviewPageSize({
      pageWidthPt: res.pageWidthPt,
      pageHeightPt: res.pageHeightPt,
      renderedWidth: res.width,
      renderedHeight: res.height,
    });
    if (size.widthPt > 0 && size.heightPt > 0) slot.pageSize = size;
    const img = activeAfterCard(res.pageNumber)?.querySelector("img");
    if (img) img.src = res.dataUrl;
    slot.bucket = bucket;
    changed = true;
  }
  if (changed) applyPreviewLayout({ preserveCenter: true });
  return changed;
}

async function loadCurrentPagePreview() {
  await previewController.loadCurrentPagePreview();
}

function scheduleReinspect() {
  clearTimeout(reinspectTimer);
  clearTimeout(speculativeTimer);
  cancelSpeculativeJob();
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

function persistAiSettings() {
  aiController.persistAiSettings();
}

function setAiStatus(text, isError = false) {
  aiController.setAiStatus(text, isError);
}

function renderOcrEngineOptions() {
  aiController.renderOcrEngineOptions();
}

async function loadOcrEngines() {
  await aiController.loadOcrEngines();
}

function applyAiSettingsToDom() {
  aiController.applyAiSettingsToDom();
}

function syncAiVisibility() {
  aiController.syncAiVisibility();
}

function refreshCommBadge() {
  aiController.refreshCommBadge();
}

function refreshSuggestProgress() {
  aiController.refreshSuggestProgress();
}

function renderProposalCard(item, suggestion) {
  aiController.renderProposalCard(item, suggestion);
}

async function runSuggestPreview() {
  await aiController.runSuggestPreview();
}

async function openCommLog() {
  await aiController.openCommLog();
}

function readAiSettingsFromDom() {
  aiController.readAiSettingsFromDom();
}

async function runBatchSplit() {
  await batchController.runBatchSplit();
}

function wireEvents() {
  if (el.brandLink) {
    el.brandLink.addEventListener("click", async (e) => {
      if (!invoke) return;
      e.preventDefault();
      try {
        await invoke("open_homepage");
      } catch (err) {
        appendLog(`Web ページを開けませんでした: ${err}`, "error");
      }
    });
  }

  el.dropzone.addEventListener("click", () => openPdfDialog());
  el.dropzone.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      openPdfDialog();
    }
  });

  el.btnClearQueue.addEventListener("click", () => {
    clearTimeout(speculativeTimer);
    cancelAllSpeculativeJobs();
    state.queue = [];
    state.selectedPath = null;
    previewController.clearCache();
    state.cleanControls = createCleanState();
    state.dewarpEstimates.clear();
    renderQueue();
    updateDirectionStatus();
    clearPreview();
  });

  el.btnResetOptions.addEventListener("click", () => {
    state.options = { ...DEFAULT_OPTIONS, clean: { ...DEFAULT_CLEAN_OPTIONS } };
    // Safety switch: always return to refuse-to-overwrite.
    state.allowOverwrite = false;
    if (el.optOverwrite) el.optOverwrite.checked = false;
    applyOptionsToDom();
    persistSettings();
    scheduleReinspect();
  });

  const onCleanOptionChange = () => {
    state.options.clean = readCleanOptionsFromDom();
    applyCleanOptionsToDom();
    ensureComparisonPreviewForCleanEdit();
    syncOptionLabels();
    persistSettings();
    scheduleReinspect();
  };

  for (const input of [
    el.optCleanEnabled,
    el.optCleanWhiten,
    el.optCleanAutoRotate,
    el.optCleanAdaptiveGutter,
    el.optCleanMarginMode,
    el.optCleanMode,
    el.optCleanDespeckle,
    el.optCleanDarkenInk,
    el.optCleanEnhanceText,
    el.optCleanProtectFigures,
    el.optCleanDewarp,
    el.optCleanSuperRes,
  ]) {
    input?.addEventListener("change", onCleanOptionChange);
  }

  el.optCleanSpeculativeBackground?.addEventListener("change", () => {
    state.guiPreferences = {
      ...state.guiPreferences,
      speculativeBackground: el.optCleanSpeculativeBackground.checked === true,
    };
    persistSettings();
    if (state.guiPreferences.speculativeBackground === false) {
      clearTimeout(speculativeTimer);
      cancelAllSpeculativeJobs();
    } else {
      scheduleSpeculativeJob();
    }
  });

  el.optCleanWhitenStrength?.addEventListener("input", () => {
    state.options.clean = readCleanOptionsFromDom();
    if (el.valCleanWhitenStrength) {
      el.valCleanWhitenStrength.textContent = Number(
        state.options.clean.whitenStrength
      ).toFixed(2);
    }
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });

  el.optCleanInkStrength?.addEventListener("input", () => {
    state.options.clean = readCleanOptionsFromDom();
    if (el.valCleanInkStrength) {
      el.valCleanInkStrength.textContent = Number(
        state.options.clean.inkStrength
      ).toFixed(2);
    }
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });

  el.optCleanEnhanceStrength?.addEventListener("input", () => {
    state.options.clean = readCleanOptionsFromDom();
    if (el.valCleanEnhanceStrength) {
      el.valCleanEnhanceStrength.textContent = Number(
        state.options.clean.enhanceStrength
      ).toFixed(2);
    }
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });

  el.optCleanDewarpDepth?.addEventListener("input", () => {
    state.options.clean = readCleanOptionsFromDom();
    if (el.valCleanDewarpDepth) {
      el.valCleanDewarpDepth.textContent = Number(
        state.options.clean.dewarpDepth
      ).toFixed(1);
    }
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });

  el.optCleanDpi?.addEventListener("change", onCleanOptionChange);

  el.btnProvisionSuperRes?.addEventListener("click", () => {
    provisionSuperResModel();
  });

  el.btnResetClean?.addEventListener("click", () => {
    state.options.clean = { ...DEFAULT_CLEAN_OPTIONS };
    state.cleanControls = createCleanState();
    applyCleanOptionsToDom();
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });

  el.btnResetAi.addEventListener("click", () => {
    state.aiSettings = structuredClone(DEFAULT_AI_METADATA_SETTINGS);
    state.renameDecisions = {};
    state.textDecisions = {};
    clearSessionApiKey();
    if (el.aiKeySession) el.aiKeySession.value = "";
    applyAiSettingsToDom();
    persistAiSettings();
    setAiStatus("");
  });

  el.optOcr.addEventListener("change", async () => {
    await aiController.handleOcrEnabledChange();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
  });

  el.optOcrEngine.addEventListener("change", () => {
    aiController.handleOcrEngineChange();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
  });

  el.optOcrModel.addEventListener("change", () => {
    readAiSettingsFromDom();
    persistAiSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
  });

  el.optForceOcr.addEventListener("change", () => {
    readAiSettingsFromDom();
    persistAiSettings();
  });

  el.optOcrSidecar?.addEventListener("change", () => {
    readAiSettingsFromDom();
    persistAiSettings();
  });

  el.optSuggest.addEventListener("change", () => {
    readAiSettingsFromDom();
    persistAiSettings();
    syncAiVisibility();
  });

  el.aiProvider.addEventListener("change", () => {
    readAiSettingsFromDom();
    persistAiSettings();
    syncAiVisibility();
  });

  for (const input of [el.aiBaseUrl, el.aiModel, el.aiKeyEnv, el.optApplyRename, el.optAiHeuristicRefine]) {
    input?.addEventListener("change", () => {
      readAiSettingsFromDom();
      persistAiSettings();
    });
  }

  el.aiKeySession.addEventListener("input", () => {
    // Session-only: stored in module memory, never persisted.
    setSessionApiKey(el.aiKeySession.value);
  });

  el.btnSuggest.addEventListener("click", () => runSuggestPreview());
  el.btnOpenCommLog.addEventListener("click", () => openCommLog());

  el.btnApproveRename.addEventListener("click", () => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item || !el.proposalFilename) return;
    const name = el.proposalFilename.value.trim();
    if (!name) {
      setAiStatus("ファイル名案が空です", true);
      return;
    }
    state.renameDecisions = setRenameDecision(state.renameDecisions, item.path, "approved", name);
    setAiStatus("承認しました: 実行時にこのファイル名で出力します");
  });

  el.btnRejectRename.addEventListener("click", () => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item) return;
    state.renameDecisions = setRenameDecision(state.renameDecisions, item.path, "rejected");
    setAiStatus("却下しました: 既定のファイル名で出力します");
  });

  el.optDropBlank.addEventListener("change", () => {
    state.options.dropBlankPages = el.optDropBlank.checked;
    persistSettings();
    scheduleReinspect();
  });

  el.optPruneDroppedPages.addEventListener("change", () => {
    state.options.pruneDroppedPages = el.optPruneDroppedPages.checked;
    persistSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
  });

  el.optRedactHidden.addEventListener("change", () => {
    state.options.redactHidden = el.optRedactHidden.checked;
    persistSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
  });

  // Session-only: never persisted (see `state.allowOverwrite`).
  el.optOverwrite.addEventListener("change", () => {
    state.allowOverwrite = el.optOverwrite.checked === true;
  });

  el.directionGroup.addEventListener("change", (e) => {
    if (!(e.target instanceof HTMLInputElement) || e.target.name !== "direction-mode") return;
    state.options.directionMode = e.target.value;
    persistSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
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
      ["split", "keep", "left", "right", "drop", "split_tb", "top", "bottom"].includes(mode)
    ) {
      item.overrides[state.currentPage] = mode;
    }
    recalcInspectionCounts(item);
    cancelSpeculativeJob();
    renderQueue();
    updatePreviewControls();
    loadCurrentPagePreview();
    scheduleSpeculativeJob();
  });

  el.pageAxisGroup.addEventListener("change", (e) => {
    if (!(e.target instanceof HTMLInputElement) || e.target.name !== "page-axis") return;
    const item = state.queue.find((q) => q.path === state.selectedPath);
    const pg = item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
    if (!pg) return;
    state.pageAxis[pageAxisKey(pg)] = e.target.value === "tb" ? "tb" : "lr";
    updateVerdictBanner(pg);
  });

  el.optSplitAxis.addEventListener("change", () => {
    state.options.splitAxis = el.optSplitAxis.value;
    syncOptionLabels();
    persistSettings();
    cancelSpeculativeJob();
    scheduleReinspect();
  });

  el.optVerticalOrder.addEventListener("change", () => {
    state.options.verticalOrder = el.optVerticalOrder.value;
    syncOptionLabels();
    persistSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
    const item = state.queue.find((q) => q.path === state.selectedPath);
    const pg = item?.inspection?.pages.find((p) => p.pageNumber === state.currentPage);
    updateSplitOverlay(item, pg);
  });

  el.optOverlap.addEventListener("input", () => {
    state.options.overlap = Number(el.optOverlap.value);
    syncOptionLabels();
    persistSettings();
    cancelSpeculativeJob();
    scheduleSpeculativeJob();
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

  el.previewModeGroup?.addEventListener("change", (e) => {
    if (e.target instanceof HTMLInputElement && e.target.name === "preview-mode") {
      const value = e.target.value;
      state.previewMode = value === "compare" || value === "after" ? value : "before";
      if (state.previewMode === "compare") finishPreviewPan();
      updatePreviewControls();
      loadCurrentPagePreview();
    }
  });

  el.comparisonRange?.addEventListener("input", () => {
    updateComparisonPosition(el.comparisonRange.value);
  });

  el.btnPreviewZoomOut?.addEventListener("click", () => {
    applyPreviewZoomState(stepPreviewZoom(state.previewZoom, -1));
  });

  el.btnPreviewZoomIn?.addEventListener("click", () => {
    applyPreviewZoomState(stepPreviewZoom(state.previewZoom, 1));
  });

  el.btnPreviewActualSize?.addEventListener("click", () => {
    applyPreviewZoomState(setActualSizeZoom(state.previewZoom));
  });

  el.btnPreviewFit?.addEventListener("click", () => {
    applyPreviewZoomState(setFitZoom(state.previewZoom));
  });

  el.btnPreviewHandTool?.addEventListener("click", () => {
    state.previewZoom = {
      ...state.previewZoom,
      handTool: !state.previewZoom.handTool,
    };
    updatePreviewZoomControls();
  });

  el.previewScroll?.addEventListener(
    "wheel",
    (event) => {
      if (!event.shiftKey) return;
      const delta = shiftWheelHorizontalDelta(event.deltaX, event.deltaY);
      if (!delta) return;
      event.preventDefault();
      el.previewScroll.scrollLeft += delta;
    },
    { passive: false }
  );

  el.previewCanvasWrap?.addEventListener("pointerdown", (event) => {
    previewPanMoved = false;
    if (state.previewMode === "compare") return;
    if (event.button !== 0) return;
    if (!(state.previewZoom.handTool === true || state.previewZoom.spaceHeld === true)) return;
    if (event.target instanceof Element && event.target.closest(".clean-box-handle, .dewarp-handle")) return;
    if (!el.previewScroll) return;
    event.preventDefault();
    previewPanState = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      startScrollLeft: el.previewScroll.scrollLeft,
      startScrollTop: el.previewScroll.scrollTop,
    };
    el.previewCanvasWrap.setPointerCapture?.(event.pointerId);
    el.previewStage?.classList.add("is-panning");
  });

  el.previewCanvasWrap?.addEventListener("pointermove", (event) => {
    if (!previewPanState || event.pointerId !== previewPanState.pointerId) return;
    if (!el.previewScroll) return;
    if (
      Math.hypot(event.clientX - previewPanState.startX, event.clientY - previewPanState.startY) > 4
    ) {
      previewPanMoved = true;
    }
    const next = panScrollOffset({
      startScrollLeft: previewPanState.startScrollLeft,
      startScrollTop: previewPanState.startScrollTop,
      startX: previewPanState.startX,
      startY: previewPanState.startY,
      currentX: event.clientX,
      currentY: event.clientY,
    });
    el.previewScroll.scrollLeft = next.scrollLeft;
    el.previewScroll.scrollTop = next.scrollTop;
  });

  el.previewCanvasWrap?.addEventListener("pointerup", finishPreviewPan);
  el.previewCanvasWrap?.addEventListener("pointercancel", finishPreviewPan);

  window.addEventListener("keydown", (event) => {
    if (!isSpaceKey(event) || event.repeat) return;
    if (isTextEditingTarget(event.target)) return;
    if (!el.previewCanvasWrap || el.previewCanvasWrap.hidden) return;
    if (state.previewMode === "compare") return;
    if (state.previewZoom.spaceHeld) return;
    state.previewZoom = { ...state.previewZoom, spaceHeld: true };
    updatePreviewZoomControls();
    event.preventDefault();
  });

  window.addEventListener("keyup", (event) => {
    if (!isSpaceKey(event) || !state.previewZoom.spaceHeld) return;
    state.previewZoom = { ...state.previewZoom, spaceHeld: false };
    updatePreviewZoomControls();
  });

  window.addEventListener("blur", () => {
    if (state.previewZoom.spaceHeld) {
      state.previewZoom = { ...state.previewZoom, spaceHeld: false };
      updatePreviewZoomControls();
    }
    finishPreviewPan();
  });

  if (el.previewStage) {
    if (typeof ResizeObserver === "function") {
      previewStageObserver = new ResizeObserver(() => handlePreviewStageResize());
      previewStageObserver.observe(el.previewStage);
    } else {
      window.addEventListener("resize", handlePreviewStageResize);
    }
  }

  const selectedCleanContext = () => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item?.inspection) return null;
    const pageInfo = item.inspection.pages.find((p) => p.pageNumber === state.currentPage);
    if (!pageInfo) return null;
    const outputPage = selectedOutputPageFor(item, pageInfo);
    return { item, pageInfo, outputPage };
  };

  const refreshAfterCleanOverride = () => {
    const ctx = selectedCleanContext();
    if (!ctx) return;
    cancelSpeculativeJob();
    updateCleanPageControls(ctx.item, ctx.pageInfo);
    loadCurrentPagePreview();
    scheduleSpeculativeJob();
  };

  el.outputPageSelect?.addEventListener("change", () => {
    const ctx = selectedCleanContext();
    if (!ctx) return;
    const value = Number(el.outputPageSelect.value);
    if (Number.isInteger(value) && value >= 1) {
      state.selectedOutputPages[`${ctx.item.path}::${ctx.pageInfo.pageNumber}`] = value;
    }
    updateCleanPageControls(ctx.item, ctx.pageInfo);
    const alreadyDisplayed =
      state.previewMode === "after" &&
      state.previewAfterState?.slots.some((slot) => slot.outputPageNumber === value);
    if (!alreadyDisplayed) loadCurrentPagePreview();
  });

  el.afterSpreadWrap?.addEventListener("click", (event) => {
    if (state.previewMode !== "after") return;
    if (previewPanMoved) {
      previewPanMoved = false;
      return;
    }
    if (state.previewZoom.handTool === true || state.previewZoom.spaceHeld === true) return;
    if (!(event.target instanceof Element)) return;
    if (event.target.closest(".clean-box-handle, .dewarp-handle")) return;
    const card = event.target.closest(".preview-page-card");
    if (!card) return;
    const value = Number(card.dataset.outputPage);
    if (!Number.isInteger(value) || value < 1) return;
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage === value) return;
    state.selectedOutputPages[`${ctx.item.path}::${ctx.pageInfo.pageNumber}`] = value;
    updateCleanPageControls(ctx.item, ctx.pageInfo);
  });

  el.btnCleanRotateLeft?.addEventListener("click", () => {
    const ctx = selectedCleanContext();
    if (!ctx) return;
    state.cleanControls = rotatePage(
      state.cleanControls,
      ctx.item.path,
      ctx.pageInfo.pageNumber,
      -90
    );
    updateCleanPageControls(ctx.item, ctx.pageInfo);
    scheduleReinspect();
  });

  el.btnCleanRotateRight?.addEventListener("click", () => {
    const ctx = selectedCleanContext();
    if (!ctx) return;
    state.cleanControls = rotatePage(
      state.cleanControls,
      ctx.item.path,
      ctx.pageInfo.pageNumber,
      90
    );
    updateCleanPageControls(ctx.item, ctx.pageInfo);
    scheduleReinspect();
  });

  el.optCleanPageDisable?.addEventListener("change", () => {
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    state.cleanControls = setNoCleanPage(
      state.cleanControls,
      ctx.item.path,
      ctx.outputPage,
      el.optCleanPageDisable.checked === true
    );
    refreshAfterCleanOverride();
  });

  el.optCleanPageMode?.addEventListener("change", () => {
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    state.cleanControls = setCleanModePage(
      state.cleanControls,
      ctx.item.path,
      ctx.outputPage,
      el.optCleanPageMode.value
    );
    refreshAfterCleanOverride();
  });

  el.btnCleanBoxReset?.addEventListener("click", () => {
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    state.cleanControls = resetContentBox(
      state.cleanControls,
      ctx.item.path,
      ctx.outputPage
    );
    refreshAfterCleanOverride();
  });

  el.optDewarpPageMode?.addEventListener("change", () => {
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    const value = el.optDewarpPageMode.value;
    if (value === "manual") {
      const current =
        displayedDewarpMesh(ctx.item, ctx.outputPage) ??
        createDewarpMesh(state.options.clean.dewarpDepth);
      state.cleanControls = setPageDewarpMesh(
        state.cleanControls,
        ctx.item.path,
        ctx.outputPage,
        current
      );
    } else if (value === "auto" || value === "off") {
      state.cleanControls = setPageDewarpMode(
        state.cleanControls,
        ctx.item.path,
        ctx.outputPage,
        value
      );
    } else {
      state.cleanControls = resetPageDewarp(
        state.cleanControls,
        ctx.item.path,
        ctx.outputPage
      );
    }
    refreshAfterCleanOverride();
  });

  el.btnDewarpReset?.addEventListener("click", () => {
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    state.cleanControls = resetPageDewarp(
      state.cleanControls,
      ctx.item.path,
      ctx.outputPage
    );
    refreshAfterCleanOverride();
  });

  // Dragging redraws the SVG grid at animation-frame rate; the expensive IPC
  // (After preview + speculative reschedule) fires once on pointerup.
  el.dewarpHandles?.addEventListener("pointerdown", (e) => {
    const handle =
      e.target instanceof Element ? e.target.closest(".dewarp-handle") : null;
    if (!handle || state.previewMode !== "before") return;
    const ctx = selectedCleanContext();
    if (!ctx || ctx.outputPage == null) return;
    const startMesh = displayedDewarpMesh(ctx.item, ctx.outputPage);
    if (!startMesh) return;
    const overlayRect = el.dewarpOverlay?.getBoundingClientRect();
    if (!overlayRect || overlayRect.width <= 0 || overlayRect.height <= 0) return;
    e.preventDefault();
    let draft = startMesh;
    let frame = null;
    const target = {
      curve: handle.dataset.curve,
      index: Number(handle.dataset.index),
    };
    const onMove = (ev) => {
      const x = (ev.clientX - overlayRect.left) / overlayRect.width;
      const y = (ev.clientY - overlayRect.top) / overlayRect.height;
      draft = dragMeshPoint(draft, target, { x, y });
      if (frame == null) {
        frame = requestAnimationFrame(() => {
          frame = null;
          drawDewarpOverlay(ctx.item, ctx.pageInfo, ctx.outputPage, draft);
        });
      }
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      if (frame != null) cancelAnimationFrame(frame);
      state.cleanControls = setPageDewarpMesh(
        state.cleanControls,
        ctx.item.path,
        ctx.outputPage,
        draft
      );
      refreshAfterCleanOverride();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  });

  for (const handle of document.querySelectorAll(".clean-box-handle")) {
    handle.addEventListener("pointerdown", (e) => {
      const ctx = selectedCleanContext();
      if (state.previewMode !== "after" || !ctx || ctx.outputPage == null) return;
      e.preventDefault();
      const edge = handle.dataset.edge;
      if (!edge) return;
      const onMove = (ev) => {
        const targetImg = activeCleanBoxTargetImg();
        if (!targetImg) return;
        const rect = targetImg.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) return;
        const nx = (ev.clientX - rect.left) / rect.width;
        const ny = (ev.clientY - rect.top) / rect.height;
        const value = edge === "left" || edge === "right" ? nx : ny;
        state.cleanControls = dragContentBoxEdge(
          state.cleanControls,
          ctx.item.path,
          ctx.outputPage,
          edge,
          value
        );
        updateCleanBoxOverlay(ctx.item, ctx.outputPage);
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        cancelSpeculativeJob();
        loadCurrentPagePreview();
        scheduleSpeculativeJob();
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    });
  }

  const stepPage = (delta) => {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item?.inspection) return;
    const filtered = getFilteredPages(item.inspection, state.filter);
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
  el.btnOcrReport?.addEventListener("click", () => openOcrMeasurementReport());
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
      progressController.update(event.payload);
    });
    listen("pdfukei://ai-network-status", (event) => {
      aiController.applyNetworkStatusEvent(event.payload);
    });
    listen("pdfukei://ai-suggest-progress", (event) => {
      aiController.applySuggestProgressEvent(event.payload);
    });
    listen("pdfukei://super-res-model-progress", (event) => {
      applySuperResModelProgressEvent(event.payload);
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
    effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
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

// Top-layer dialogs pin color resolution to light; pick the theme from the body's background.
function applyDialogScheme(dialog) {
  try {
    const bg = getComputedStyle(document.body).backgroundColor;
    const rgb = bg.match(/[\d.]+/g)?.map(Number) ?? [255, 255, 255];
    const lum = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255;
    dialog.dataset.scheme = lum < 0.5 ? "dark" : "light";
  } catch {
    dialog.dataset.scheme = "light";
  }
}

// Resolves to the picked engine id, or null when dismissed (Esc or "あとで").
function askOcrEngine() {
  const dialog = el.ocrEngineDialog;
  if (!dialog || typeof dialog.showModal !== "function") return Promise.resolve(null);
  return new Promise((resolve) => {
    dialog.addEventListener(
      "close",
      () => {
        const chosen = dialog.querySelector('input[name="ocr-engine-choice"]:checked');
        resolve(dialog.returnValue === "confirm" && chosen ? chosen.value : null);
      },
      { once: true }
    );
    dialog.returnValue = "";
    const recommended = dialog.querySelector(
      `input[name="ocr-engine-choice"][value="${DEFAULT_OCR_SETTINGS.engine}"]`
    );
    if (recommended) recommended.checked = true;
    applyDialogScheme(dialog);
    dialog.showModal();
  });
}

async function openOcrMeasurementReport() {
  const markdown = await aiController.fetchOcrMeasurementReport();
  const content = buildMeasurementContent(markdown);
  if (content.length === 0) {
    el.ocrReportNote.textContent =
      "計測記録がありません。OCRを実行してから、もう一度お試しください。";
    el.ocrReportNote.hidden = false;
    return;
  }
  el.ocrReportNote.hidden = true;
  openReportDialog(content);
}

function openReportDialog(prefill = "") {
  reportBodyManuallyEdited = false;
  el.reportFallback.hidden = true;
  el.reportFallback.textContent = "";
  el.reportUserText.value = prefill;
  applyDialogScheme(el.reportDialog);
  const body = buildReportBody(prefill);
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
state.options = {
  ...restored.options,
  clean: { ...DEFAULT_CLEAN_OPTIONS, ...(restored.options.clean ?? {}) },
};
state.outputDir = restored.outputDir;
state.guiPreferences = { ...DEFAULT_GUI_PREFERENCES, ...(restored.guiPreferences ?? {}) };
state.aiSettings = loadAiSettings();
clearSessionApiKey();
applyOptionsToDom();
applyGuiPreferencesToDom();
applyOutputDirToDom();
applyAiSettingsToDom();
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

if (invoke) {
  loadOcrEngines();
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

// Release speculative cache and cancel running jobs when the window closes.
window.addEventListener("beforeunload", () => {
  clearTimeout(speculativeTimer);
  cancelAllSpeculativeJobs();
});
