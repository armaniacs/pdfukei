import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  AI_SETTINGS_STORAGE_KEY,
  DEFAULT_AI_METADATA_SETTINGS,
  DEFAULT_OCR_SETTINGS,
  buildBatchAiParams,
  buildBatchOcrParams,
  buildRenameOverrides,
  buildSuggestParams,
  buildTextOverrides,
  clearRenameDecision,
  clearSessionApiKey,
  clearTextDecision,
  commFinished,
  commStarted,
  createCommState,
  createSuggestProgressState,
  extractOutputFilename,
  formatElapsedProgressMessage,
  formatFallbackReason,
  getSessionApiKey,
  applyEngineChoice,
  loadAiSettings,
  needsEngineChoice,
  normalizeFilenameInput,
  reconcileOcrSettings,
  sanitizeAiSettings,
  sanitizeSuggestion,
  saveAiSettings,
  setRenameDecision,
  setSessionApiKey,
  setTextDecision,
  updateSuggestProgress,
} from "../dist/ai_metadata.js";
import { toCleanBackendPayload } from "../dist/clean_controls.js";

function createMemoryStorage(initial = {}) {
  const store = new Map(Object.entries(initial));
  return {
    getItem(key) {
      return store.has(key) ? store.get(key) : null;
    },
    setItem(key, value) {
      store.set(key, String(value));
    },
    dump() {
      return Object.fromEntries(store.entries());
    },
  };
}

test("roundtrips OCR/AI settings without secrets", () => {
  const storage = createMemoryStorage();
  const custom = {
    ocr: {
      enabled: true,
      engine: "pp-ocrv6",
      model: "medium",
      engineChosen: true,
      minScore: 0.7,
      forceOcr: true,
      sidecar: true,
    },
    ai: {
      suggest: true,
      provider: "openai-compat",
      baseUrl: "https://example.com/v1",
      model: "m",
      keyEnv: "MY_KEY",
      timeoutSecs: 45,
      applyRename: true,
      heuristicRefine: false,
    },
  };
  assert.equal(saveAiSettings(custom, storage), true);
  assert.deepEqual(loadAiSettings(storage), custom);
});

test("never persists API keys even when the input object leaks them", () => {
  const storage = createMemoryStorage();
  const leaked = {
    ocr: { enabled: true, model: "small", minScore: 0.5, forceOcr: false },
    ai: {
      suggest: true,
      provider: "openai-compat",
      baseUrl: "",
      model: "",
      keyEnv: "K",
      timeoutSecs: 30,
      applyRename: false,
      apiKey: "sk-LEAKED",
      sessionKey: "sk-LEAKED-TOO",
    },
    apiKey: "sk-TOP-LEVEL",
  };
  assert.equal(saveAiSettings(leaked, storage), true);
  const raw = storage.getItem(AI_SETTINGS_STORAGE_KEY);
  assert.ok(!raw.includes("sk-"), `secrets must not be persisted, got: ${raw}`);
  const restored = loadAiSettings(storage);
  assert.ok(!("apiKey" in restored.ai));
  assert.ok(!("sessionKey" in restored.ai));
});

test("falls back to defaults on corrupted JSON and sanitizes bad values", () => {
  for (const raw of ["{broken", "null", "[]", '"hi"', ""]) {
    const storage = createMemoryStorage({ [AI_SETTINGS_STORAGE_KEY]: raw });
    assert.deepEqual(loadAiSettings(storage), DEFAULT_AI_METADATA_SETTINGS);
  }
  const sanitized = sanitizeAiSettings({
    ocr: { enabled: "yes", model: 42, minScore: 9, forceOcr: 1 },
    ai: {
      suggest: 1,
      provider: "gpt",
      keyEnv: "",
      timeoutSecs: 0,
      applyRename: "yes",
      baseUrl: 42,
    },
  });
  assert.deepEqual(sanitized, DEFAULT_AI_METADATA_SETTINGS);
});

test("session API key stays in memory only", () => {
  try {
    setSessionApiKey("sk-session");
    assert.equal(getSessionApiKey(), "sk-session");
    const storage = createMemoryStorage();
    saveAiSettings(DEFAULT_AI_METADATA_SETTINGS, storage);
    assert.ok(!storage.getItem(AI_SETTINGS_STORAGE_KEY).includes("sk-session"));
  } finally {
    clearSessionApiKey();
  }
  assert.equal(getSessionApiKey(), "");
});

test("rename decisions build batch overrides with explicit keep", () => {
  let decisions = {};
  decisions = setRenameDecision(decisions, "/a.pdf", "approved", "請求書_2026");
  decisions = setRenameDecision(decisions, "/b.pdf", "rejected");
  decisions = setRenameDecision(decisions, "/c.pdf", "bogus");
  assert.deepEqual(buildRenameOverrides(decisions), {
    "/a.pdf": "請求書_2026",
    "/b.pdf": "",
  });
  decisions = clearRenameDecision(decisions, "/a.pdf");
  assert.deepEqual(buildRenameOverrides(decisions), { "/b.pdf": "" });
});

test("comm status machine tracks active/done with host and status", () => {
  let state = createCommState();
  assert.equal(state.phase, "idle");
  state = commStarted(state, { host: "api.example.com", model: "m" });
  assert.deepEqual(state, { phase: "active", host: "api.example.com", model: "m", status: null });
  state = commFinished(state, { status: 200 });
  assert.deepEqual(state, {
    phase: "done",
    host: "api.example.com",
    model: "m",
    status: 200,
  });
  const failed = commFinished(commStarted(createCommState(), { host: "h", model: "m" }), {});
  assert.equal(failed.phase, "done");
  assert.equal(failed.status, null);
});

test("suggest progress state tracks stages, OCR page progress, and reset", () => {
  assert.deepEqual(createSuggestProgressState(), {
    active: false,
    stage: "idle",
    message: "",
    pageDone: null,
    pageTotal: null,
    percent: null,
  });
  assert.deepEqual(
    updateSuggestProgress({ active: true, stage: "prepare", message: "PDFを解析しています…" }),
    {
      active: true,
      stage: "prepare",
      message: "PDFを解析しています…",
      pageDone: null,
      pageTotal: null,
      percent: null,
    }
  );
  assert.deepEqual(
    updateSuggestProgress({
      active: true,
      stage: "ocr",
      message: "OCRでテキストを抽出しています… (4/16ページ)",
      pageDone: 4,
      pageTotal: 16,
    }),
    {
      active: true,
      stage: "ocr",
      message: "OCRでテキストを抽出しています… (4/16ページ)",
      pageDone: 4,
      pageTotal: 16,
      percent: 25,
    }
  );
  assert.equal(
    updateSuggestProgress({ active: true, stage: "ocr", message: "x", pageDone: 20, pageTotal: 16 })
      .percent,
    100
  );
  assert.deepEqual(updateSuggestProgress({ active: false, stage: "done" }), createSuggestProgressState());
  assert.deepEqual(updateSuggestProgress(null), createSuggestProgressState());
});

test("elapsed progress message formats seconds without losing the base label", () => {
  assert.equal(formatElapsedProgressMessage("AI提案を生成中", 0), "AI提案を生成中");
  assert.equal(formatElapsedProgressMessage("AI提案を生成中", 12.9), "AI提案を生成中（12秒）");
  assert.equal(formatElapsedProgressMessage("  保存中  ", -3), "保存中");
  assert.equal(formatElapsedProgressMessage("", 5), "5秒");
  assert.equal(formatElapsedProgressMessage("  ", 0), "");
});

test("sanitizes suggestion DTOs and rejects empty filenames", () => {
  assert.equal(sanitizeSuggestion(null), null);
  assert.equal(sanitizeSuggestion({ suggestedFilename: "  " }), null);
  assert.deepEqual(sanitizeSuggestion({ suggestedFilename: "請求書", category: 42 }), {
    suggestedFilename: "請求書",
    category: "",
    summary: "",
    providerUsed: "",
    fallbackReason: null,
  });
});

test("builders keep IPC shapes stable and secrets out of settings", () => {
  const params = buildSuggestParams({
    filePath: "/a.pdf",
    options: { dropBlankPages: true },
    pageOverrides: null,
    ocr: { enabled: true, model: "small", minScore: 0.5, forceOcr: false },
    ai: {
      provider: "openai-compat",
      baseUrl: "https://x",
      model: "m",
      keyEnv: "K",
      timeoutSecs: 30,
    },
    sessionKey: "sk-live",
  });
  assert.equal(params.suggest.aiKeySession, "sk-live");
  assert.equal(params.suggest.ocr.engine, "orono-tiny");
  assert.equal(params.suggest.ocr.model, "small");
  assert.equal(
    buildSuggestParams({
      filePath: "/a.pdf",
      options: {},
      pageOverrides: null,
      ocr: { enabled: false },
      ai: { provider: "auto" },
      sessionKey: "",
    }).suggest.aiKeySession,
    null
  );

  assert.equal(buildBatchOcrParams({ enabled: false }), null);
  assert.deepEqual(
    buildBatchOcrParams({ enabled: true, model: "small", minScore: 0.5, sidecar: true }),
    {
      engine: "orono-tiny",
      model: "small",
      minScore: 0.5,
      noSplit: false,
      forceOcr: false,
      sidecar: true,
    }
  );
  assert.equal(
    buildBatchOcrParams({ enabled: true, model: "small", minScore: 0.5 }).sidecar,
    false,
    "sidecar defaults off for existing saved settings"
  );
  assert.equal(buildBatchAiParams({ ai: { suggest: false } }), null);
  const batch = buildBatchAiParams({
    ai: { suggest: true, provider: "heuristic", applyRename: true },
    sessionKey: "",
    renameOverrides: { "/a.pdf": "x" },
  });
  assert.equal(batch.provider, "heuristic");
  assert.equal(batch.applyRename, true);
  assert.equal(batch.heuristicRefine, true);
  const batchOptOut = buildBatchAiParams({
    ai: { suggest: true, provider: "auto", applyRename: false, heuristicRefine: false },
    sessionKey: "",
    renameOverrides: {},
  });
  assert.equal(batchOptOut.heuristicRefine, false);
});

test("text decisions build per-file overrides with explicit keep", () => {
  let decisions = {};
  decisions = setTextDecision(decisions, "/a.pdf", "replace");
  decisions = setTextDecision(decisions, "/b.pdf", "keep");
  decisions = setTextDecision(decisions, "/c.pdf", "bogus");
  assert.deepEqual(buildTextOverrides(decisions), { "/a.pdf": true, "/b.pdf": false });
  decisions = clearTextDecision(decisions, "/a.pdf");
  assert.deepEqual(buildTextOverrides(decisions), { "/b.pdf": false });
});

test("sanitizeAiSettings accepts minScore boundaries and rejects out-of-range values", () => {
  for (const [input, expected] of [
    [0, 0],
    [1, 1],
    [0.5, 0.5],
    [-0.01, DEFAULT_OCR_SETTINGS.minScore],
    [1.01, DEFAULT_OCR_SETTINGS.minScore],
    [Number.NaN, DEFAULT_OCR_SETTINGS.minScore],
    [Number.POSITIVE_INFINITY, DEFAULT_OCR_SETTINGS.minScore],
    ["0.5", DEFAULT_OCR_SETTINGS.minScore],
    [null, DEFAULT_OCR_SETTINGS.minScore],
  ]) {
    const sanitized = sanitizeAiSettings({ ocr: { minScore: input } });
    assert.equal(sanitized.ocr.minScore, expected, `minScore input ${String(input)}`);
  }
});

test("extractOutputFilename returns converted basename for POSIX and Windows paths", () => {
  assert.equal(
    extractOutputFilename("/Users/a/docs/2023年度_江戸川学園取手中学校_社会.pdf"),
    "2023年度_江戸川学園取手中学校_社会.pdf"
  );
  assert.equal(
    extractOutputFilename("C:\\Users\\a\\out\\kokugo_split.pdf"),
    "kokugo_split.pdf"
  );
  assert.equal(extractOutputFilename("shakai_split.pdf"), "shakai_split.pdf");
  assert.equal(extractOutputFilename("/tmp/dir/"), "dir");
  assert.equal(extractOutputFilename(null), null);
  assert.equal(extractOutputFilename("   "), null);
  assert.equal(extractOutputFilename("/"), null);
});

test("reconcileOcrSettings snaps unknown engine/model to registry defaults", () => {
  const engines = [
    { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "medium" },
    { id: "extra", variants: ["tiny"], defaultVariant: "tiny" },
  ];
  const base = { enabled: true, engine: "pp-ocrv6", model: "small", minScore: 0.5, forceOcr: false };

  assert.deepEqual(reconcileOcrSettings(base, engines), base);
  assert.equal(reconcileOcrSettings({ ...base, model: "xl" }, engines).model, "medium");
  const switched = reconcileOcrSettings({ ...base, engine: "extra" }, engines);
  assert.equal(switched.engine, "extra");
  assert.equal(switched.model, "tiny");
  const gone = reconcileOcrSettings({ ...base, engine: "removed" }, engines);
  assert.equal(gone.engine, "pp-ocrv6");
  assert.equal(gone.model, "small");
  assert.deepEqual(reconcileOcrSettings(base, []), base);
});

test("sanitize keeps well-formed engine ids and drops malformed ones", () => {
  const ok = sanitizeAiSettings({ ocr: { enabled: true, engine: "extra-1", model: "tiny" } });
  assert.equal(ok.ocr.engine, "extra-1");
  assert.equal(ok.ocr.model, "tiny");
  const bad = sanitizeAiSettings({ ocr: { engine: "../x", model: "a b" } });
  assert.equal(bad.ocr.engine, "orono-tiny");
  assert.equal(bad.ocr.model, "tiny");
});

test("reconcileOcrSettings falls back to the default variant for an empty model", () => {
  const engines = [
    { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "medium" },
    { id: "extra", variants: ["tiny", "big"], defaultVariant: "big" },
  ];
  const base = { enabled: true, engine: "extra", model: "", minScore: 0.5, forceOcr: false };
  assert.equal(reconcileOcrSettings(base, engines).model, "big");
  assert.equal(reconcileOcrSettings({ ...base, engine: "pp-ocrv6" }, engines).model, "medium");
});

test("legacy settings without engine and malformed engine values sanitize to defaults", () => {
  const legacy = sanitizeAiSettings({ ocr: { model: "small" } });
  assert.equal(legacy.ocr.engine, "orono-tiny");
  assert.equal(legacy.ocr.model, "tiny");
  const nonString = sanitizeAiSettings({ ocr: { engine: 42 } });
  assert.equal(nonString.ocr.engine, DEFAULT_AI_METADATA_SETTINGS.ocr.engine);
});

test("buildSuggestParams defaults the OCR engine when settings lack it", () => {
  const params = buildSuggestParams({
    filePath: "/a.pdf",
    options: {},
    pageOverrides: null,
    ocr: { enabled: true, model: "small", minScore: 0.5, forceOcr: false },
    ai: { provider: "auto" },
    sessionKey: "",
  });
  assert.equal(params.suggest.ocr.engine, "orono-tiny");
});

test("buildSuggestParams sends cleanOverrides with the inspect/preview payload shape", () => {
  const legacy = buildSuggestParams({
    filePath: "/a.pdf",
    options: {},
    pageOverrides: null,
    ocr: { enabled: false },
    ai: { provider: "auto" },
    sessionKey: "",
  });
  assert.deepEqual(legacy.cleanOverrides, { rotatePages: {}, pageOverrides: {} });

  const cleanControls = {
    rotatePages: { "/a.pdf": { 1: 90 } },
    contentBoxes: { "/a.pdf": { 2: { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 } } },
    cleanModePages: { "/a.pdf": { 2: "mono" } },
    noCleanPages: { "/a.pdf": [3] },
    dewarpModePages: {},
    dewarpMeshes: {},
  };
  const params = buildSuggestParams({
    filePath: "/a.pdf",
    options: {},
    pageOverrides: null,
    cleanControls,
    ocr: { enabled: false },
    ai: { provider: "auto" },
    sessionKey: "",
  });
  assert.deepEqual(params.cleanOverrides, toCleanBackendPayload(cleanControls, "/a.pdf"));
  assert.deepEqual(params.cleanOverrides.rotatePages, { "1": 90 });
  assert.equal(params.cleanOverrides.pageOverrides["2"].mode, "mono");
  assert.equal(params.cleanOverrides.pageOverrides["2"].noClean, false);
  assert.equal(params.cleanOverrides.pageOverrides["3"].noClean, true);

  const explicitPayload = { rotatePages: {}, pageOverrides: {} };
  const explicit = buildSuggestParams({
    filePath: "/a.pdf",
    options: {},
    pageOverrides: null,
    cleanOverrides: explicitPayload,
    cleanControls,
    ocr: { enabled: false },
    ai: { provider: "auto" },
    sessionKey: "",
  });
  assert.deepEqual(explicit.cleanOverrides, explicitPayload);
});

// --- First-run engine choice (`ocr.engineChosen`) ---

const ENGINES = [
  { id: "orono-tiny", variants: ["tiny"], defaultVariant: "tiny" },
  { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "medium" },
];

function storageWith(ocr) {
  const storage = createMemoryStorage();
  storage.setItem(AI_SETTINGS_STORAGE_KEY, JSON.stringify({ version: 1, ocr }));
  return storage;
}

test("defaults recommend orono-tiny and ask for a choice", () => {
  const ocr = DEFAULT_AI_METADATA_SETTINGS.ocr;
  assert.equal(ocr.engine, "orono-tiny");
  assert.equal(ocr.model, "tiny");
  assert.equal(ocr.engineChosen, false);
  assert.equal(needsEngineChoice(ocr), true);
});

test("nothing saved asks for a choice", () => {
  const loaded = loadAiSettings(createMemoryStorage());
  assert.equal(needsEngineChoice(loaded.ocr), true);
});

test("a saved choice is kept and never asked again", () => {
  const storage = createMemoryStorage();
  const picked = applyEngineChoice(
    { ...DEFAULT_AI_METADATA_SETTINGS.ocr, enabled: true },
    "pp-ocrv6",
    ENGINES
  );
  saveAiSettings({ ...DEFAULT_AI_METADATA_SETTINGS, ocr: picked }, storage);
  const loaded = loadAiSettings(storage);
  assert.equal(needsEngineChoice(loaded.ocr), false);
  assert.equal(loaded.ocr.engine, "pp-ocrv6");
  assert.equal(loaded.ocr.model, "medium");
});

test("legacy settings with OCR enabled count as chosen and keep their engine", () => {
  const loaded = loadAiSettings(
    storageWith({ enabled: true, engine: "pp-ocrv6", model: "small", minScore: 0.5 })
  );
  assert.equal(needsEngineChoice(loaded.ocr), false);
  assert.equal(loaded.ocr.engine, "pp-ocrv6");
  assert.equal(loaded.ocr.model, "small");
});

test("legacy settings that never enabled OCR ask for a choice and drop the stored engine", () => {
  const loaded = loadAiSettings(
    storageWith({ enabled: false, engine: "pp-ocrv6", model: "medium", minScore: 0.5 })
  );
  assert.equal(needsEngineChoice(loaded.ocr), true);
  assert.equal(loaded.ocr.engine, "orono-tiny");
  assert.equal(loaded.ocr.model, "tiny");
});

test("an explicit engineChosen flag wins over the enabled heuristic", () => {
  const unchosen = loadAiSettings(
    storageWith({ enabled: true, engine: "pp-ocrv6", model: "small", engineChosen: false })
  );
  assert.equal(needsEngineChoice(unchosen.ocr), true);
  assert.equal(unchosen.ocr.engine, "orono-tiny");
});

test("choosing orono-tiny snaps the model so pp-ocrv6's medium never lingers", () => {
  const picked = applyEngineChoice(
    { enabled: true, engine: "pp-ocrv6", model: "medium", engineChosen: false, minScore: 0.5, forceOcr: false },
    "orono-tiny",
    ENGINES
  );
  assert.equal(picked.engine, "orono-tiny");
  assert.equal(picked.model, "tiny");
  assert.equal(picked.engineChosen, true);
});

test("default OCR engine and min score match the Rust core constants", () => {
  const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const engineRs = readFileSync(join(repoRoot, "src", "ocr", "engine.rs"), "utf8");
  const ocrModRs = readFileSync(join(repoRoot, "src", "ocr", "mod.rs"), "utf8");
  const engineId = engineRs.match(/pub const DEFAULT_ENGINE_ID: &str = "([^"]+)";/);
  const minScore = ocrModRs.match(/pub const DEFAULT_OCR_MIN_SCORE: f64 = ([\d.]+);/);
  assert.ok(engineId, "DEFAULT_ENGINE_ID must exist in src/ocr/engine.rs");
  assert.ok(minScore, "DEFAULT_OCR_MIN_SCORE must exist in src/ocr/mod.rs");
  assert.equal(engineId[1], DEFAULT_OCR_SETTINGS.engine);
  assert.equal(Number(minScore[1]), DEFAULT_OCR_SETTINGS.minScore);
});

test("formatFallbackReason maps all 13 coded reasons and preserves legacy strings", () => {
  const cases = [
    ["apple_unavailable", "not_enabled", /Apple Intelligence がオフ/],
    ["apple_unavailable", "model_not_ready", /モデル準備中/],
    ["apple_unavailable", "device_not_eligible", /利用できない/],
    ["apple_unavailable", "unavailable", /利用できない/],
    ["apple_unavailable", "not_compiled", /利用できない/],
    ["apple_failed", "context_exceeded", /上限を超えた/],
    ["apple_failed", "guardrail", /自動要約を制限/],
    ["apple_failed", "refusal", /自動要約を制限/],
    ["apple_failed", "rate_limited", /利用制限が一時的に/],
    ["apple_failed", "timeout", /タイムアウト/],
    ["apple_failed", "unsupported_locale", /言語に対応していない/],
    ["apple_failed", "empty_context", /OCR をオン/],
    ["apple_failed", "inference_error", /処理中にエラー/],
  ];
  assert.equal(cases.length, 13);
  for (const [prefix, code, pattern] of cases) {
    const raw = `${prefix}: [${code}] detail for ${code}`;
    const out = formatFallbackReason(raw);
    assert.match(out.summary, pattern, `${code}: ${out.summary}`);
    assert.equal(out.detail, raw);
  }
  assert.deepEqual(formatFallbackReason("fallback"), {
    summary: "フォールバック: fallback",
    detail: null,
  });
  assert.deepEqual(formatFallbackReason(""), { summary: "", detail: null });
  assert.deepEqual(formatFallbackReason(null), { summary: "", detail: null });
});

test("normalizeFilenameInput strips newlines and outer whitespace", () => {
  assert.equal(normalizeFilenameInput("  2026年度_\r\n江戸川学園\n社会  "), "2026年度_江戸川学園社会");
  assert.equal(normalizeFilenameInput(""), "");
  assert.equal(normalizeFilenameInput(null), "");
});
