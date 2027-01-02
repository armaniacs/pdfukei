// OCR + AI metadata settings, rename approvals, and comm status (zero-build ES module).
//
// Secrets policy: NOTHING in this module is ever persisted. API keys live
// only in the module-level session variable (cleared on demand, never passed
// to saveAiSettings). saveAiSettings allowlists known keys, so even a leaked
// field on the input object cannot reach localStorage.

import { toCleanBackendPayload } from "./clean_controls.js";
import { basename, isFiniteInRange } from "./queue.js";

export const AI_SETTINGS_STORAGE_KEY = "pdfukei.ai.settings.v1";

export const DEFAULT_OCR_SETTINGS = Object.freeze({
  enabled: false,
  engine: "orono-tiny",
  model: "tiny",
  engineChosen: false,
  minScore: 0.5,
  forceOcr: false,
  sidecar: false,
});

export const DEFAULT_AI_SETTINGS = Object.freeze({
  suggest: false,
  provider: "auto",
  baseUrl: "",
  model: "",
  keyEnv: "PDFUKEI_AI_API_KEY",
  timeoutSecs: 30,
  applyRename: false,
  heuristicRefine: true,
});

export const DEFAULT_AI_METADATA_SETTINGS = Object.freeze({
  ocr: { ...DEFAULT_OCR_SETTINGS },
  ai: { ...DEFAULT_AI_SETTINGS },
});

export const AI_PROVIDERS = Object.freeze(["auto", "apple", "heuristic", "openai-compat"]);

const OCR_ID_PATTERN = /^[a-z0-9][a-z0-9._-]{0,31}$/;

function sanitizeOcrId(value, fallback) {
  return typeof value === "string" && OCR_ID_PATTERN.test(value) ? value : fallback;
}

function sanitizeOcr(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  // Settings saved before the first-run dialog have no flag; OCR having been enabled is the only
  // proof the user used an engine. `engine` itself proves nothing: it was always written out.
  const engineChosen =
    typeof src.engineChosen === "boolean" ? src.engineChosen : src.enabled === true;
  return {
    enabled: src.enabled === true,
    engine: engineChosen
      ? sanitizeOcrId(src.engine, DEFAULT_OCR_SETTINGS.engine)
      : DEFAULT_OCR_SETTINGS.engine,
    model: engineChosen
      ? sanitizeOcrId(src.model, DEFAULT_OCR_SETTINGS.model)
      : DEFAULT_OCR_SETTINGS.model,
    engineChosen,
    minScore: isFiniteInRange(src.minScore, 0.0, 1.0)
      ? src.minScore
      : DEFAULT_OCR_SETTINGS.minScore,
    forceOcr: src.forceOcr === true,
    sidecar: src.sidecar === true,
  };
}

function sanitizeTimeoutSecs(raw) {
  const n = typeof raw === "string" && raw.trim() !== "" ? Number(raw) : raw;
  if (typeof n === "number" && Number.isInteger(n) && n >= 1 && n <= 600) {
    return n;
  }
  return DEFAULT_AI_SETTINGS.timeoutSecs;
}

function sanitizeAi(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    suggest: src.suggest === true,
    provider: AI_PROVIDERS.includes(src.provider) ? src.provider : DEFAULT_AI_SETTINGS.provider,
    baseUrl: typeof src.baseUrl === "string" ? src.baseUrl.trim() : "",
    model: typeof src.model === "string" ? src.model.trim() : "",
    keyEnv:
      typeof src.keyEnv === "string" && src.keyEnv.trim().length > 0
        ? src.keyEnv.trim()
        : DEFAULT_AI_SETTINGS.keyEnv,
    timeoutSecs: sanitizeTimeoutSecs(src.timeoutSecs),
    applyRename: src.applyRename === true,
    heuristicRefine: src.heuristicRefine !== false,
  };
}

export function sanitizeAiSettings(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    ocr: sanitizeOcr(src.ocr),
    ai: sanitizeAi(src.ai),
  };
}

export function loadAiSettings(storage = globalThis.localStorage) {
  try {
    if (!storage || typeof storage.getItem !== "function") {
      return structuredClone(DEFAULT_AI_METADATA_SETTINGS);
    }
    const rawText = storage.getItem(AI_SETTINGS_STORAGE_KEY);
    if (typeof rawText !== "string" || rawText.trim().length === 0) {
      return structuredClone(DEFAULT_AI_METADATA_SETTINGS);
    }
    return sanitizeAiSettings(JSON.parse(rawText));
  } catch {
    return structuredClone(DEFAULT_AI_METADATA_SETTINGS);
  }
}

export function saveAiSettings(settings, storage = globalThis.localStorage) {
  try {
    if (!storage || typeof storage.setItem !== "function") {
      return false;
    }
    // Allowlist only: session secrets can never be persisted, even when the
    // caller accidentally includes them.
    const normalized = sanitizeAiSettings(settings);
    storage.setItem(AI_SETTINGS_STORAGE_KEY, JSON.stringify({ version: 1, ...normalized }));
    return true;
  } catch {
    return false;
  }
}

// --- Session-only secrets (never persisted, never logged) ---

let sessionApiKey = "";

export function setSessionApiKey(value) {
  sessionApiKey = typeof value === "string" ? value : "";
}

export function getSessionApiKey() {
  return sessionApiKey;
}

export function clearSessionApiKey() {
  sessionApiKey = "";
}

// --- Rename approvals: { [path]: { mode: "approved"|"rejected", name: string } } ---

export function setRenameDecision(decisions, path, mode, name = "") {
  const next = { ...(decisions ?? {}) };
  if (mode !== "approved" && mode !== "rejected") {
    delete next[path];
    return next;
  }
  next[path] = { mode, name: typeof name === "string" ? name : "" };
  return next;
}

export function clearRenameDecision(decisions, path) {
  const next = { ...(decisions ?? {}) };
  delete next[path];
  return next;
}

/**
 * Build the `rename_overrides` map for `process_batch`:
 * approved -> edited-or-suggested name, rejected -> "" (explicit keep).
 */
export function buildRenameOverrides(decisions) {
  const overrides = {};
  for (const [path, decision] of Object.entries(decisions ?? {})) {
    if (!decision || typeof decision !== "object") continue;
    if (decision.mode === "approved") {
      overrides[path] = typeof decision.name === "string" ? decision.name : "";
    } else if (decision.mode === "rejected") {
      overrides[path] = "";
    }
  }
  return overrides;
}

// --- Per-file text decisions: { [path]: "keep" | "replace" } ---

export function setTextDecision(decisions, path, mode) {
  const next = { ...(decisions ?? {}) };
  if (mode !== "keep" && mode !== "replace") {
    delete next[path];
    return next;
  }
  next[path] = mode;
  return next;
}

export function clearTextDecision(decisions, path) {
  const next = { ...(decisions ?? {}) };
  delete next[path];
  return next;
}

/**
 * Build the `force_ocr_overrides` map for `process_batch`:
 * "replace" -> true, "keep" -> false. Missing entries fall back
 * to the global checkbox.
 */
export function buildTextOverrides(decisions) {
  const overrides = {};
  for (const [path, mode] of Object.entries(decisions ?? {})) {
    if (mode === "replace") {
      overrides[path] = true;
    } else if (mode === "keep") {
      overrides[path] = false;
    }
  }
  return overrides;
}

// --- Communication indicator state machine ---

export function createCommState() {
  return { phase: "idle", host: "", model: "", status: null };
}

export function commStarted(state, { host, model }) {
  return {
    phase: "active",
    host: typeof host === "string" ? host : "",
    model: typeof model === "string" ? model : "",
    status: null,
  };
}

export function commFinished(state, { status } = {}) {
  return {
    phase: state?.phase === "active" ? "done" : state?.phase ?? "idle",
    host: state?.host ?? "",
    model: state?.model ?? "",
    status: typeof status === "number" ? status : null,
  };
}

// --- Single-file AI suggestion live progress state ---

export function createSuggestProgressState() {
  return {
    active: false,
    stage: "idle",
    message: "",
    pageDone: null,
    pageTotal: null,
    percent: null,
  };
}

export function updateSuggestProgress(payload) {
  if (!payload || typeof payload !== "object" || payload.active !== true) {
    return createSuggestProgressState();
  }
  const pageDone =
    typeof payload.pageDone === "number" && Number.isFinite(payload.pageDone) && payload.pageDone >= 0
      ? Math.floor(payload.pageDone)
      : null;
  const pageTotal =
    typeof payload.pageTotal === "number" && Number.isFinite(payload.pageTotal) && payload.pageTotal > 0
      ? Math.floor(payload.pageTotal)
      : null;
  const percent =
    pageDone != null && pageTotal != null
      ? Math.max(0, Math.min(100, Math.round((Math.min(pageDone, pageTotal) / pageTotal) * 100)))
      : null;
  const message =
    typeof payload.message === "string" && payload.message.trim().length > 0
      ? payload.message.trim()
      : "提案を生成しています…";
  return {
    active: true,
    stage: typeof payload.stage === "string" && payload.stage.length > 0 ? payload.stage : "working",
    message,
    pageDone,
    pageTotal,
    percent,
  };
}

export function formatElapsedProgressMessage(message, elapsedSeconds) {
  const base = typeof message === "string" ? message.trim() : "";
  const seconds =
    typeof elapsedSeconds === "number" && Number.isFinite(elapsedSeconds)
      ? Math.max(0, Math.floor(elapsedSeconds))
      : 0;
  if (seconds <= 0) return base;
  return base ? `${base}（${seconds}秒）` : `${seconds}秒`;
}

// --- Queue output filename formatting ---

export function extractOutputFilename(outputPath) {
  if (typeof outputPath !== "string") return null;
  const trimmed = outputPath.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return null;
  const name = basename(trimmed);
  return name.length > 0 ? name : null;
}

// --- Suggestion DTO validation & display helpers (backend contract) ---

export const FALLBACK_REASON_MESSAGES = Object.freeze({
  not_enabled:
    "Apple Intelligence がオフのため、ルールベースで作成しました（システム設定で有効化できます）",
  model_not_ready: "Apple Intelligence のモデル準備中のため、ルールベースで作成しました",
  device_not_eligible: "この環境では Apple Intelligence が利用できないため、ルールベースで作成しました",
  unavailable: "この環境では Apple Intelligence が利用できないため、ルールベースで作成しました",
  not_compiled: "この環境では Apple Intelligence が利用できないため、ルールベースで作成しました",
  context_exceeded: "文書の文字数がオンデバイス AI の上限を超えたため、ルールベースで作成しました",
  guardrail: "オンデバイス AI が内容の自動要約を制限したため、ルールベースで作成しました",
  refusal: "オンデバイス AI が内容の自動要約を制限したため、ルールベースで作成しました",
  rate_limited: "オンデバイス AI の利用制限が一時的にかかったため、ルールベースで作成しました",
  timeout: "オンデバイス AI の応答がタイムアウトしたため、ルールベースで作成しました",
  unsupported_locale: "オンデバイス AI がこの言語に対応していないため、ルールベースで作成しました",
  empty_context:
    "PDF からテキストを取得できなかったため、ルールベースで作成しました（スキャン PDF は OCR をオンにしてください）",
  inference_error: "オンデバイス AI の処理中にエラーが発生したため、ルールベースで作成しました",
});

export function normalizeFilenameInput(value) {
  return typeof value === "string" ? value.replace(/[\r\n]+/g, "").trim() : "";
}

export function formatFallbackReason(reason) {
  if (typeof reason !== "string") {
    return { summary: "", detail: null };
  }
  const trimmed = reason.trim();
  if (!trimmed) {
    return { summary: "", detail: null };
  }
  const match = trimmed.match(/^apple_(?:unavailable|failed):\s*\[([a-z0-9_]+)\]\s*/);
  if (match && Object.hasOwn(FALLBACK_REASON_MESSAGES, match[1])) {
    return {
      summary: FALLBACK_REASON_MESSAGES[match[1]],
      detail: trimmed,
    };
  }
  return {
    summary: `フォールバック: ${trimmed}`,
    detail: null,
  };
}

export function sanitizeSuggestion(raw) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const text = (v) => (typeof v === "string" ? v : "");
  const filename = text(raw.suggestedFilename).trim();
  if (filename.length === 0) return null;
  return {
    suggestedFilename: filename,
    category: text(raw.category),
    summary: text(raw.summary),
    providerUsed: text(raw.providerUsed),
    fallbackReason:
      typeof raw.fallbackReason === "string" && raw.fallbackReason.length > 0
        ? raw.fallbackReason
        : null,
  };
}

// --- GUI request builders (pure; keep IPC shape in one place) ---

export function buildSuggestParams({
  filePath,
  options,
  pageOverrides,
  cleanOverrides,
  cleanControls,
  ocr,
  ai,
  sessionKey,
}) {
  // Mirror inspect/preview: accept a prebuilt payload or serialize clean
  // control state with the same helper, and always send the same shape.
  const resolvedCleanOverrides = cleanOverrides ?? toCleanBackendPayload(cleanControls, filePath);
  return {
    path: filePath,
    options,
    pageOverrides: pageOverrides ?? null,
    cleanOverrides: resolvedCleanOverrides,
    suggest: {
      ocr: ocr?.enabled
        ? {
            engine: ocr.engine ?? DEFAULT_OCR_SETTINGS.engine,
            model: ocr.model,
            minScore: ocr.minScore,
            noSplit: false,
            forceOcr: ocr.forceOcr === true,
          }
        : null,
      provider: ai?.provider ?? "auto",
      heuristicRefine: ai?.heuristicRefine !== false,
      aiBaseUrl: ai?.baseUrl || null,
      aiModel: ai?.model || null,
      aiApiKeyEnv: ai?.keyEnv || null,
      aiKeySession: typeof sessionKey === "string" && sessionKey.length > 0 ? sessionKey : null,
      aiTimeoutSecs: ai?.timeoutSecs ?? null,
      aiCommLog: null,
    },
  };
}

export function buildBatchAiParams({ ai, sessionKey, renameOverrides }) {
  if (!ai?.suggest) return null;
  return {
    provider: ai.provider,
    heuristicRefine: ai.heuristicRefine !== false,
    applyRename: ai.applyRename === true,
    renameOverrides,
    aiBaseUrl: ai.baseUrl || null,
    aiModel: ai.model || null,
    aiApiKeyEnv: ai.keyEnv || null,
    aiKeySession: typeof sessionKey === "string" && sessionKey.length > 0 ? sessionKey : null,
    aiTimeoutSecs: ai.timeoutSecs ?? null,
    aiCommLog: null,
  };
}

/**
 * Snap `ocr.engine` / `ocr.model` onto the engines the backend reports.
 * Unknown engines fall back to the default (or first) engine; unknown variants to its default.
 */
export function reconcileOcrSettings(ocr, engines) {
  const list = Array.isArray(engines) ? engines : [];
  const engine =
    list.find((e) => e.id === ocr.engine) ??
    list.find((e) => e.id === DEFAULT_OCR_SETTINGS.engine) ??
    list[0];
  if (!engine) return ocr;
  const model = engine.variants.includes(ocr.model) ? ocr.model : engine.defaultVariant;
  return { ...ocr, engine: engine.id, model };
}

/** True while the user has not yet picked an OCR engine (the first-run dialog is due). */
export function needsEngineChoice(ocr) {
  return ocr?.engineChosen !== true;
}

/** Record an explicit engine pick; the model snaps to that engine's default variant. */
export function applyEngineChoice(ocr, engineId, engines) {
  return reconcileOcrSettings(
    { ...ocr, engine: engineId, model: "", engineChosen: true },
    engines
  );
}

export function buildBatchOcrParams(ocr) {
  if (!ocr?.enabled) return null;
  return {
    engine: ocr.engine ?? DEFAULT_OCR_SETTINGS.engine,
    model: ocr.model,
    minScore: ocr.minScore,
    noSplit: false,
    forceOcr: ocr.forceOcr === true,
    sidecar: ocr.sidecar === true,
  };
}
