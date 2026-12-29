// pdfukei Tauri v2 frontend (zero-build ES module)

import {
  CLEAN_OPTION_FIELDS,
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_GUI_PREFERENCES,
  DEFAULT_OPTIONS,
  applyCleanOptionsToDom as applyCleanOptionsToDomFromSchema,
  isCleanOptionsModified,
  loadSettings,
  readCleanOptionsFromDom,
  saveSettings,
} from "./settings.js";
import {
  createCleanState,
  toCleanBackendPayload,
} from "./clean_controls.js";
import {
  DEFAULT_AI_METADATA_SETTINGS,
  DEFAULT_OCR_SETTINGS,
  buildBatchAiParams,
  buildBatchOcrParams,
  clearSessionApiKey,
  createCommState,
  createSuggestProgressState,
  getSessionApiKey,
  loadAiSettings,
  setRenameDecision,
  setSessionApiKey,
} from "./ai_metadata.js";
import { applyDialogScheme, createReportDialog } from "./report_dialog.js";
import { DEFAULT_PREVIEW_RENDER_WIDTH } from "./preview_view.js";
import { createDewarpOverlay } from "./dewarp_overlay.js";
import { createPreviewLayout } from "./preview_layout.js";
import {
  afterSlotBaseKeyForState,
  cleanPreviewSignatureForState,
  createBoundedPreviewCache,
  createPreviewController,
} from "./preview_controller.js";
import { createSpeculativeScheduler } from "./speculative_scheduler.js";
import {
  createBatchController,
  createProgressController,
} from "./batch_controller.js";
import {
  LOG_DOM_MAX_LINES,
  collectLogOverflow,
} from "./log_overflow.js";
import { recordRecentError } from "./recent_errors.js";
import { createOcrAiController } from "./ocr_ai_controller.js";
import { createInspectionController } from "./inspection_controller.js";
import { createQueueView } from "./queue_view.js";
import { createPageControls } from "./page_controls.js";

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
  /** Bounded cache of rendered PNG data URLs by `${path}::${pageNumber}::${mode}...` */
  previewCache: createBoundedPreviewCache(),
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

const cleanPreviewSignatureForPage = cleanPreviewSignatureForState.bind(null, state);
const afterSlotBaseKey = afterSlotBaseKeyForState.bind(null, state);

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
  aiStatusLine: document.getElementById("ai-status-line"),
  queueCount: document.getElementById("queue-count"),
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
  cleanPageControlsBadge: document.getElementById("clean-page-controls-badge"),
  cleanPageControlsOutputHint: document.getElementById("clean-page-controls-output-hint"),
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
  btnCancelBatch: document.getElementById("btn-cancel-batch"),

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

// --- Controllers & Workflow Modules ---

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
  appendLog,
  askOcrEngine: () => askOcrEngine(),
  sessionKey: () => getSessionApiKey(),
});

const {
  persistAiSettings,
  setAiStatus,
  loadOcrEngines,
  applyAiSettingsToDom,
  syncAiVisibility,
  refreshSuggestProgress,
  runSuggestPreview,
  openCommLog,
  readAiSettingsFromDom,
} = aiController;

const speculativeScheduler = createSpeculativeScheduler({
  state,
  invoke,
  buildPayload: (item) => ({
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
  }),
});

const batchController = createBatchController({
  state,
  invoke,
  appendLog,
  appendLogEntries,
  renderQueue: () => queueView.renderQueue(),
  progress: progressController,
  sessionKey: () => getSessionApiKey(),
  beforeRun: () => speculativeScheduler.cancelPending(),
  ui: {
    setStopVisible: (visible) => {
      if (el.btnCancelBatch) el.btnCancelBatch.hidden = !visible;
    },
  },
});

const { runBatchSplit } = batchController;

const inspectionController = createInspectionController({
  state,
  invoke,
  callbacks: {
    onQueueChanged: () => queueView.renderQueue(),
    onDirectionChanged: () => queueView.updateDirectionStatus(),
    onLog: appendLog,
    onInspectionSettled: () => {
      queueView.renderQueue();
      queueView.updateDirectionStatus();
      speculativeScheduler.schedule();
    },
    onReinspected: async () => {
      pageControls.updatePreviewControls();
      await loadCurrentPagePreview();
    },
    onError: (err) => appendLog(`[再検査エラー] ${err}`, "error"),
  },
});

const reportDialogController = createReportDialog({
  state,
  el,
  invoke,
  appendLog,
  fetchOcrMeasurementReport: () => aiController.fetchOcrMeasurementReport(),
  navigatorRef: typeof navigator !== "undefined" ? navigator : undefined,
});

const previewLayout = createPreviewLayout({
  state,
  el,
  attachCleanOverlaysToTarget: (target) => pageControls.attachCleanOverlaysToTarget(target),
  updateSplitOverlay: (item, pageInfo) => pageControls.updateSplitOverlay(item, pageInfo),
  updateCleanPageControls: (item, pageInfo) =>
    pageControls.updateCleanPageControls(item, pageInfo),
  selectedOutputPageFor: (item, pageInfo) => pageControls.selectedOutputPageFor(item, pageInfo),
  afterSlotBaseKey,
  schedulePreviewHighRes: () => previewController.schedulePreviewHighRes(),
  documentRef: typeof document !== "undefined" ? document : undefined,
});

const {
  updatePreviewZoomControls,
  finishPreviewPan,
  showPreviewResponse,
  showAfterSpreadResponse,
  hideComparisonStage,
  showComparisonResponse,
  applyComparisonHighRes,
  applyHighResPreview,
  applyAfterHighResResponses,
  bindEvents: bindPreviewEvents,
} = previewLayout;

const dewarpOverlay = createDewarpOverlay({
  state,
  el,
  invoke,
  cleanPreviewSignature: cleanPreviewSignatureForPage,
  selectedOutputPageFor: (item, pageInfo) => pageControls.selectedOutputPageFor(item, pageInfo),
  documentRef: typeof document !== "undefined" ? document : undefined,
});

const { bindDragEvents: bindDewarpDragEvents } = dewarpOverlay;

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
      pageControls.attachCleanOverlaysToTarget(el.previewCanvasWrap);
      el.previewCanvasWrap.hidden = true;
      el.previewLoading.hidden = false;
      pageControls.updateCleanBoxOverlay(null, null);
      updatePreviewZoomControls();
    },
    onLoadingError: () => {
      el.previewLoading.hidden = true;
      el.previewEmpty.hidden = false;
      hideComparisonStage();
      pageControls.updateCleanBoxOverlay(null, null);
      updatePreviewZoomControls();
    },
    onLog: appendLog,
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

const { loadCurrentPagePreview } = previewController;

const queueView = createQueueView({
  state,
  el,
  invoke,
  isWindows,
  appendLog,
  inspectionController,
  speculativeScheduler,
  previewController,
  callbacks: {
    refreshSuggestProgress,
    updatePreviewControls: () => pageControls.updatePreviewControls(),
    loadCurrentPagePreview,
    clearPreview: () => pageControls.clearPreview(),
  },
  documentRef: typeof document !== "undefined" ? document : undefined,
});

const {
  selectedItem,
  selectedPage,
  updateDirectionStatus,
  renderQueue,
  addFiles,
} = queueView;

const pageControls = createPageControls({
  state,
  el,
  previewLayout,
  dewarpOverlay,
  previewController,
  speculativeScheduler,
  selectedItem,
  selectedPage,
  renderQueue,
  scheduleReinspect,
  documentRef: typeof document !== "undefined" ? document : undefined,
  windowRef: typeof window !== "undefined" ? window : undefined,
});

const {
  updatePreviewControls,
  updateSplitOverlay,
  selectedCleanContext,
  refreshAfterCleanOverride,
} = pageControls;

function scheduleReinspect() {
  speculativeScheduler.cancelForPath();
  inspectionController.scheduleReinspect();
}

// --- Super-resolution Model Provisioning UI ---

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

// --- Logging, Tabs & Option DOM Sync ---

function appendLog(text, kind = "keep") {
  if (kind === "error") {
    recordRecentError(state.recentErrors, text);
  }
  const div = document.createElement("div");
  div.className = `log-line log-${kind}`;
  div.textContent = text;
  el.logContainer.appendChild(div);
  trimLogOverflow();
  el.logContainer.scrollTop = el.logContainer.scrollHeight;
}

// Keep the log DOM bounded: drop the oldest lines beyond LOG_DOM_MAX_LINES.
function trimLogOverflow() {
  for (const node of collectLogOverflow(el.logContainer.children, LOG_DOM_MAX_LINES)) {
    node.remove();
  }
}

// Bulk path for batch result logs: one fragment append, one trim, and one
// scrollTop update no matter how many lines the batch produced. Error lines
// still reach state.recentErrors through the shared recorder, matching the
// per-line appendLog path, so the report dialog keeps its diagnostics even
// when every file in a batch failed. (The legacy per-line fallback records
// via appendLog; recording on the bulk side only keeps one record per line.)
function appendLogEntries(entries) {
  if (!Array.isArray(entries) || entries.length === 0) return;
  const fragment = document.createDocumentFragment();
  for (const entry of entries) {
    if (entry.kind === "error") {
      recordRecentError(state.recentErrors, entry.text);
    }
    const div = document.createElement("div");
    div.className = `log-line log-${entry.kind ?? "keep"}`;
    div.textContent = entry.text;
    fragment.appendChild(div);
  }
  el.logContainer.appendChild(fragment);
  trimLogOverflow();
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

// --- Native Dialogs ---

async function openPdfDialog() {
  if (!dialog) return;
  try {
    const selected = await dialog.open({
      multiple: true,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await addFiles(paths);
  } catch (err) {
    appendLog(`[PDF追加エラー] ${err}`, "error");
  }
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

// --- Domain Event Registration ---

function registerAppChromeEvents() {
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

  el.btnRun.addEventListener("click", () => runBatchSplit());
  el.btnCancelBatch?.addEventListener("click", () => batchController.stopBatch());
  el.tabPreview.addEventListener("click", () => setActiveTab("preview"));
  el.tabLogs.addEventListener("click", () => setActiveTab("logs"));
  el.btnClearLogs.addEventListener("click", () => {
    el.logContainer.innerHTML = "";
  });
}

function bindCleanRangeSlider(field) {
  const inputEl = document.getElementById(field.domId);
  const valueEl = field.outputId ? document.getElementById(field.outputId) : null;
  inputEl?.addEventListener("input", () => {
    state.options.clean = readCleanOptionsFromDom();
    if (valueEl) {
      valueEl.textContent = Number(state.options.clean[field.key]).toFixed(
        field.outputDecimals ?? 2
      );
    }
    ensureComparisonPreviewForCleanEdit();
    persistSettings();
    scheduleReinspect();
  });
}

function registerCleanOptionEvents() {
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
    speculativeScheduler.setEnabled(state.guiPreferences.speculativeBackground);
  });

  for (const field of CLEAN_OPTION_FIELDS) {
    if (field.kind === "number" && field.outputId) {
      bindCleanRangeSlider(field);
    }
  }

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
}

function registerAiEvents() {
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
    speculativeScheduler.reschedule();
  });

  el.optOcrEngine.addEventListener("change", () => {
    aiController.handleOcrEngineChange();
    speculativeScheduler.reschedule();
  });

  el.optOcrModel.addEventListener("change", () => {
    persistAiSettingsFromDom();
    speculativeScheduler.reschedule();
  });

  el.optForceOcr.addEventListener("change", persistAiSettingsFromDom);

  el.optOcrSidecar?.addEventListener("change", () => {
    persistAiSettingsFromDom();
  });

  el.optSuggest.addEventListener("change", syncAiSettingsFromDom);

  el.aiProvider.addEventListener("change", syncAiSettingsFromDom);

  for (const input of [
    el.aiBaseUrl,
    el.aiModel,
    el.aiKeyEnv,
    el.optApplyRename,
    el.optAiHeuristicRefine,
  ]) {
    input?.addEventListener("change", persistAiSettingsFromDom);
  }

  el.aiKeySession.addEventListener("input", () => {
    // Session-only: stored in module memory, never persisted.
    setSessionApiKey(el.aiKeySession.value);
  });

  el.btnSuggest.addEventListener("click", () => runSuggestPreview());
  el.btnOpenCommLog.addEventListener("click", () => openCommLog());

  el.btnApproveRename.addEventListener("click", () => {
    const item = selectedItem();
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
    const item = selectedItem();
    if (!item) return;
    state.renameDecisions = setRenameDecision(state.renameDecisions, item.path, "rejected");
    setAiStatus("却下しました: 既定のファイル名で出力します");
  });

  function persistAiSettingsFromDom() {
    readAiSettingsFromDom();
    persistAiSettings();
  }

  function syncAiSettingsFromDom() {
    persistAiSettingsFromDom();
    syncAiVisibility();
  }
}

function registerSplitOptionEvents() {
  el.btnResetOptions.addEventListener("click", () => {
    state.options = { ...DEFAULT_OPTIONS, clean: { ...DEFAULT_CLEAN_OPTIONS } };
    // Safety switch: always return to refuse-to-overwrite.
    state.allowOverwrite = false;
    if (el.optOverwrite) el.optOverwrite.checked = false;
    applyOptionsToDom();
    persistSettings();
    scheduleReinspect();
  });

  el.optDropBlank.addEventListener("change", () => {
    state.options.dropBlankPages = el.optDropBlank.checked;
    commitSplitOptionChange();
  });

  el.optPruneDroppedPages.addEventListener("change", () => {
    state.options.pruneDroppedPages = el.optPruneDroppedPages.checked;
    commitSplitOptionChange({ reschedule: true });
  });

  el.optRedactHidden.addEventListener("change", () => {
    state.options.redactHidden = el.optRedactHidden.checked;
    commitSplitOptionChange({ reschedule: true });
  });

  // Session-only: never persisted (see `state.allowOverwrite`).
  el.optOverwrite.addEventListener("change", () => {
    state.allowOverwrite = el.optOverwrite.checked === true;
  });

  el.directionGroup.addEventListener("change", (e) => {
    if (!(e.target instanceof HTMLInputElement) || e.target.name !== "direction-mode") return;
    state.options.directionMode = e.target.value;
    persistSettings();
    speculativeScheduler.reschedule();
    updateDirectionStatus();
    renderQueue();
    const item = selectedItem();
    if (item?.inspection) {
      updatePreviewControls();
      const pg = selectedPage(item);
      updateSplitOverlay(item, pg);
    }
  });

  el.optSplitAxis.addEventListener("change", () => {
    state.options.splitAxis = el.optSplitAxis.value;
    commitSplitOptionChange({ syncLabels: true, cancelForPath: true });
  });

  el.optVerticalOrder.addEventListener("change", () => {
    state.options.verticalOrder = el.optVerticalOrder.value;
    commitSplitOptionChange({ syncLabels: true, reschedule: true, refreshOverlay: true });
  });

  el.optOverlap.addEventListener("input", () => {
    state.options.overlap = Number(el.optOverlap.value);
    commitSplitOptionChange({ syncLabels: true, reschedule: true, refreshOverlay: true });
  });

  el.optVisual.addEventListener("change", () => {
    state.options.noVisual = !el.optVisual.checked;
    commitSplitOptionChange({ syncLabels: true });
  });

  el.optRatio.addEventListener("input", () => {
    state.options.ratio = Number(el.optRatio.value);
    commitSplitOptionChange({ syncLabels: true });
  });

  el.optGutter.addEventListener("input", () => {
    state.options.gutterThreshold = Number(el.optGutter.value);
    commitSplitOptionChange({ syncLabels: true });
  });

  el.btnChooseOutput.addEventListener("click", () => chooseOutputDir());
  el.btnResetOutput.addEventListener("click", () => {
    state.outputDir = null;
    applyOutputDirToDom();
    persistSettings();
  });

  function commitSplitOptionChange({
    syncLabels = false,
    reschedule = false,
    cancelForPath = false,
    refreshOverlay = false,
  } = {}) {
    if (syncLabels) syncOptionLabels();
    persistSettings();
    if (reschedule) speculativeScheduler.reschedule();
    if (cancelForPath) speculativeScheduler.cancelForPath();
    if (refreshOverlay) {
      const item = selectedItem();
      const pg = selectedPage(item);
      updateSplitOverlay(item, pg);
    }
    if (!reschedule) scheduleReinspect();
  }
}

function registerPageAndPreviewEvents() {
  pageControls.bindVerdictEvents();
  pageControls.bindNavigationEvents();
  bindPreviewEvents({ selectedCleanContext });
  pageControls.bindCleanPageEvents();
  bindDewarpDragEvents({ selectedCleanContext, refreshAfterCleanOverride });
  pageControls.bindCleanBoxDragEvents();
  pageControls.bindPagerEvents();
}

function registerReportEvents() {
  el.btnReport.addEventListener("click", () => reportDialogController.openReportDialog());
  el.btnOcrReport?.addEventListener("click", () =>
    reportDialogController.openOcrMeasurementReport()
  );
  el.reportUserText.addEventListener("input", () =>
    reportDialogController.handleUserTextInput()
  );
  el.reportBodyText.addEventListener("input", () =>
    reportDialogController.markBodyManuallyEdited()
  );
  el.btnReportCancel.addEventListener("click", () => el.reportDialog.close());
  el.reportDialog.addEventListener("close", () => {
    el.btnReport.focus();
  });
  el.btnReportOpen.addEventListener("click", () => reportDialogController.submitReport());
}

function registerTauriEvents() {
  if (!listen) return;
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
      addFiles(paths).catch((err) => {
        appendLog(`[PDF追加エラー] ${err}`, "error");
      });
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

function wireEvents() {
  registerAppChromeEvents();
  queueView.bindEvents();
  registerSplitOptionEvents();
  registerCleanOptionEvents();
  registerAiEvents();
  registerPageAndPreviewEvents();
  registerReportEvents();
  registerTauriEvents();
}

// --- Initialization ---

const restored = loadSettings();
state.options = {
  ...restored.options,
  clean: { ...DEFAULT_CLEAN_OPTIONS, ...(restored.options.clean ?? {}) },
};
state.outputDir = restored.outputDir;
state.guiPreferences = { ...DEFAULT_GUI_PREFERENCES, ...(restored.guiPreferences ?? {}) };
speculativeScheduler.syncEnabled();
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
  inspectionController.cancelReinspect();
  speculativeScheduler.dispose();
});
