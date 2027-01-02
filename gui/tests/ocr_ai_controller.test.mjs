import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_AI_METADATA_SETTINGS,
  createCommState,
  createSuggestProgressState,
} from "../dist/ai_metadata.js";
import { createOcrAiController } from "../dist/ocr_ai_controller.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";

function classList() {
  const set = new Set();
  return {
    toggle(name, force) {
      if (force === undefined) {
        if (set.has(name)) set.delete(name);
        else set.add(name);
      } else if (force) set.add(name);
      else set.delete(name);
    },
    contains: (name) => set.has(name),
  };
}

function button() {
  return {
    disabled: false,
    hidden: false,
    textContent: "",
    attrs: {},
    setAttribute(name, value) {
      this.attrs[name] = String(value);
    },
  };
}

function makeEl() {
  return {
    aiStatusLine: { textContent: "", classList: classList() },
    optOcr: { checked: false },
    optOcrEngine: { value: "", children: [], replaceChildren(...c) { this.children = c; } },
    optOcrModel: { value: "", children: [], replaceChildren(...c) { this.children = c; } },
    ocrEngineRow: { hidden: false },
    ocrModelRow: { hidden: false },
    forceOcrRow: { hidden: false },
    ocrSidecarRow: { hidden: false },
    ocrReportRow: { hidden: false },
    optForceOcr: { checked: false },
    optOcrSidecar: { checked: false },
    optSuggest: { checked: false },
    aiSettingsBlock: { hidden: false },
    aiProvider: { value: "auto" },
    aiBaseUrl: { value: "" },
    aiModel: { value: "" },
    aiKeyEnv: { value: "" },
    optApplyRename: { checked: false },
    optAiHeuristicRefine: { checked: true },
    aiOpenaiFields: { hidden: true },
    proposalCard: { hidden: true },
    proposalFilename: { value: "" },
    proposalCategory: { textContent: "" },
    proposalProvider: { textContent: "" },
    proposalSummary: { textContent: "" },
    proposalFallback: { hidden: true, textContent: "" },
    commBadge: { hidden: true },
    commBadgeText: { textContent: "" },
    aiSuggestProgress: { hidden: true },
    aiSuggestProgressText: { textContent: "" },
    aiSuggestProgressPct: { hidden: true, textContent: "" },
    aiSuggestProgressBar: { hidden: true, value: 0 },
    btnSuggest: button(),
  };
}

function makeState(overrides = {}) {
  return {
    aiSettings: structuredClone(DEFAULT_AI_METADATA_SETTINGS),
    ocrEngines: [
      { id: "orono-tiny", variants: ["tiny"], defaultVariant: "tiny" },
      { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "small" },
    ],
    queue: [],
    selectedPath: null,
    options: structuredClone(DEFAULT_OPTIONS),
    suggestProgress: createSuggestProgressState(),
    comm: createCommState(),
    renameDecisions: {},
    busy: false,
    ...overrides,
  };
}

function createController(state, el, invoke, extras = {}) {
  const logs = [];
  const controller = createOcrAiController({
    state,
    invoke,
    el,
    staticOcrModelOptions: [
      ["tiny", "tiny（軽量）"],
      ["medium", "medium（高精度）"],
    ],
    appendLog: (text, kind) => logs.push({ text, kind }),
    createOption: (value) => ({ value, textContent: value }),
    ...extras,
  });
  return { controller, logs };
}

test("OCR/AI DOM sync reads settings, applies visibility, and reconciles engine choice", async () => {
  const state = makeState();
  const el = makeEl();
  const { controller } = createController(state, el, async () => []);

  controller.applyAiSettingsToDom();
  assert.equal(el.optOcr.checked, false);
  assert.equal(el.ocrSidecarRow.hidden, true);
  assert.equal(el.aiSettingsBlock.hidden, true);
  assert.equal(el.optOcrEngine.children.length, 2);
  assert.equal(el.optOcrEngine.children[0].textContent, "orono-tiny（推奨）");

  el.optOcr.checked = true;
  el.optOcrSidecar.checked = true;
  el.optSuggest.checked = true;
  el.aiProvider.value = "openai-compat";
  el.aiBaseUrl.value = " https://example.invalid/v1 ";
  el.aiModel.value = " model-x ";
  el.aiKeyEnv.value = " ";
  el.optApplyRename.checked = true;
  el.optAiHeuristicRefine.checked = false;
  controller.readAiSettingsFromDom();
  assert.equal(state.aiSettings.ocr.enabled, true);
  assert.equal(state.aiSettings.ocr.sidecar, true);
  assert.equal(state.aiSettings.ai.suggest, true);
  assert.equal(state.aiSettings.ai.provider, "openai-compat");
  assert.equal(state.aiSettings.ai.baseUrl, "https://example.invalid/v1");
  assert.equal(state.aiSettings.ai.model, "model-x");
  assert.equal(state.aiSettings.ai.keyEnv, "PDFUKEI_AI_API_KEY");
  assert.equal(state.aiSettings.ai.applyRename, true);
  assert.equal(state.aiSettings.ai.heuristicRefine, false);
  controller.applyAiSettingsToDom();
  assert.equal(el.optOcrSidecar.checked, true);
  assert.equal(el.ocrSidecarRow.hidden, false);
  assert.equal(el.ocrReportRow.hidden, false);
  assert.equal(el.aiSettingsBlock.hidden, false);
  assert.equal(el.aiOpenaiFields.hidden, false);

  state.aiSettings.ocr.engineChosen = false;
  const { controller: picking } = createController(state, el, async () => [], {
    askOcrEngine: async () => "pp-ocrv6",
  });
  await picking.handleOcrEnabledChange();
  assert.equal(state.aiSettings.ocr.engine, "pp-ocrv6");
  assert.equal(state.aiSettings.ocr.model, "small");
  assert.equal(state.aiSettings.ocr.engineChosen, true);

  el.optOcrEngine.value = "orono-tiny";
  el.optOcrModel.value = "medium";
  controller.handleOcrEngineChange();
  assert.equal(state.aiSettings.ocr.engine, "orono-tiny");
  assert.equal(state.aiSettings.ocr.engineChosen, true);
  assert.equal(state.aiSettings.ocr.model, "tiny");
});

test("loadOcrEngines reconciles stored settings and updates the model dropdown", async () => {
  const state = makeState();
  state.aiSettings.ocr.engine = "pp-ocrv6";
  state.aiSettings.ocr.model = "missing-variant";
  state.aiSettings.ocr.engineChosen = true;
  const el = makeEl();
  const calls = [];
  const { controller } = createController(state, el, async (cmd) => {
    calls.push(cmd);
    return [
      { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "small" },
      { id: "orono-tiny", variants: ["tiny"], defaultVariant: "tiny" },
    ];
  });
  await controller.loadOcrEngines();
  assert.equal(calls[0], "list_ocr_engines");
  assert.equal(state.ocrEngines.length, 2);
  assert.equal(state.aiSettings.ocr.model, "small");
  assert.equal(el.optOcrEngine.value, "pp-ocrv6");
  assert.equal(el.optOcrModel.value, "small");
});

test("runSuggestPreview renders a proposal and handles errors without throwing", async () => {
  const state = makeState();
  const path = "/tmp/scan.pdf";
  const item = { path, name: "scan.pdf", overrides: {} };
  state.queue = [item];
  state.selectedPath = path;
  state.cleanControls = {
    rotatePages: { [path]: { 1: 90 } },
    contentBoxes: {},
    cleanModePages: { [path]: { 2: "mono" } },
    noCleanPages: {},
    dewarpModePages: {},
    dewarpMeshes: {},
  };
  const el = makeEl();
  const calls = [];
  const { controller, logs } = createController(state, el, async (cmd, args) => {
    calls.push({ cmd, args });
    return {
      suggestedFilename: "2026-12-09_Seikyu-sho",
      category: "請求書",
      summary: "要約",
      providerUsed: "heuristic",
      fallbackReason: null,
    };
  });
  await controller.runSuggestPreview();
  assert.equal(calls[0].cmd, "suggest_metadata");
  assert.equal(calls[0].args.path, path);
  assert.deepEqual(calls[0].args.cleanOverrides.rotatePages, { "1": 90 });
  assert.equal(calls[0].args.cleanOverrides.pageOverrides["2"].mode, "mono");
  assert.equal(el.proposalCard.hidden, false);
  assert.equal(el.proposalFilename.value, "2026-12-09_Seikyu-sho");
  assert.equal(el.proposalCategory.textContent, "請求書");
  assert.equal(el.proposalProvider.textContent, "via heuristic");
  assert.equal(el.proposalSummary.textContent, "要約");
  assert.equal(el.proposalFallback.hidden, true);
  assert.equal(state.suggestProgress.active, false);
  assert.equal(el.btnSuggest.textContent, "選択中の提案を確認");
  assert.ok(logs.some((l) => l.text.includes("[AI提案] scan.pdf")));

  const failing = createController(state, el, async () => {
    throw new Error("AI unavailable");
  });
  await failing.controller.runSuggestPreview();
  assert.match(el.aiStatusLine.textContent, /提案の生成に失敗しました: Error: AI unavailable/);
  assert.equal(el.aiStatusLine.classList.contains("is-error"), true);
  assert.ok(failing.logs.some((l) => l.kind === "error" && l.text.includes("[AI提案失敗]")));

  state.renameDecisions[path] = { mode: "approved", name: "new.pdf" };
  controller.renderProposalCard(item, {
    suggestedFilename: "new.pdf",
    category: "請求書",
    summary: "",
    providerUsed: "heuristic",
    fallbackReason: "fallback",
  });
  assert.equal(el.proposalFallback.hidden, false);
  assert.match(el.proposalFallback.textContent, /^フォールバック: fallback$/);
  assert.equal(el.aiStatusLine.textContent, "承認済み: 実行時にこのファイル名で出力します");
});

test("comm log opening, network badges, suggestion progress, and measurement report", async () => {
  const state = makeState();
  state.selectedPath = "/tmp/scan.pdf";
  const el = makeEl();
  const calls = [];
  let rejectMeasurement = false;
  const { controller } = createController(state, el, async (cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === "get_ai_comm_log_dir") return "/tmp/ai-logs";
    if (cmd === "get_ocr_measurement_report") {
      if (rejectMeasurement) throw new Error("no report");
      return "## OCR measurement";
    }
    return null;
  });
  await controller.openCommLog();
  assert.deepEqual(calls.map((c) => c.cmd), ["get_ai_comm_log_dir", "reveal_in_finder"]);
  assert.deepEqual(calls[1].args, { path: "/tmp/ai-logs" });
  assert.equal(el.aiStatusLine.textContent, "");

  controller.applyNetworkStatusEvent({ active: true, host: "api.example", model: "m1" });
  assert.equal(state.comm.phase, "active");
  assert.equal(el.commBadge.hidden, false);
  assert.match(el.commBadgeText.textContent, /通信中… api\.example \(モデル: m1\)/);
  controller.applyNetworkStatusEvent({ active: false, status: 200 });
  assert.equal(state.comm.phase, "done");
  assert.equal(el.commBadgeText.textContent, "通信完了 (200)");

  controller.applySuggestProgressEvent({
    active: true,
    stage: "ocr",
    message: "OCRでテキストを抽出しています… (1/4ページ)",
    pageDone: 1,
    pageTotal: 4,
  });
  assert.equal(state.suggestProgress.percent, 25);
  assert.equal(el.aiSuggestProgress.hidden, false);
  assert.equal(el.aiSuggestProgressText.textContent, "OCRでテキストを抽出しています… (1/4ページ)");
  assert.equal(el.aiSuggestProgressPct.textContent, "25%");
  assert.equal(el.aiSuggestProgressBar.value, 25);
  assert.equal(el.btnSuggest.disabled, true);
  assert.equal(el.btnSuggest.attrs["aria-busy"], "true");
  controller.applySuggestProgressEvent({ active: false });
  assert.equal(state.suggestProgress.active, false);
  assert.equal(el.aiSuggestProgress.hidden, true);
  assert.equal(el.btnSuggest.textContent, "選択中の提案を確認");

  assert.equal(await controller.fetchOcrMeasurementReport(), "## OCR measurement");
  rejectMeasurement = true;
  assert.equal(await controller.fetchOcrMeasurementReport(), null);
});

test("renderProposalCard displays Japanese guidance, collapsible raw details, and filename title", () => {
  const path = "/tmp/exam.pdf";
  const item = { path, name: "exam.pdf" };
  const state = makeState({ queue: [item], selectedPath: path });
  const el = {
    ...makeEl(),
    proposalFilename: { value: "", title: "" },
    proposalFallbackSummary: { textContent: "" },
    proposalFallbackDetails: { hidden: true, open: true },
    proposalFallbackRaw: { textContent: "" },
  };
  const { controller } = createController(state, el, async () => null);
  const rawReason = "apple_unavailable: [not_enabled] Apple Intelligence is not enabled";
  const longName = "2026年度_江戸川学園取手中学校_入学試験問題（第1回）_社会";
  controller.renderProposalCard(item, {
    suggestedFilename: `  ${longName}\n`,
    category: "試験・評価",
    summary: "要約",
    providerUsed: "heuristic",
    fallbackReason: rawReason,
  });
  assert.equal(el.proposalFilename.value, longName);
  assert.equal(el.proposalFilename.title, longName);
  assert.equal(el.proposalFallback.hidden, false);
  assert.match(el.proposalFallbackSummary.textContent, /Apple Intelligence がオフ/);
  assert.equal(el.proposalFallbackDetails.hidden, false);
  assert.equal(el.proposalFallbackDetails.open, false);
  assert.equal(el.proposalFallbackRaw.textContent, rawReason);

  controller.renderProposalCard(item, {
    suggestedFilename: longName,
    category: "試験・評価",
    summary: "要約",
    providerUsed: "apple",
    fallbackReason: null,
  });
  assert.equal(el.proposalFallback.hidden, true);
  assert.equal(el.proposalFallbackSummary.textContent, "");
  assert.equal(el.proposalFallbackDetails.hidden, true);
  assert.equal(el.proposalFallbackRaw.textContent, "");
});
