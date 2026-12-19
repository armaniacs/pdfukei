// Persistent GUI preferences with strict validation against core SplitOptions bounds.

export const SETTINGS_STORAGE_KEY = "pdfukei.gui.settings.v1";

export const DEFAULT_CLEAN_OPTIONS = Object.freeze({
  enabled: false,
  autoRotate: false,
  adaptiveGutter: false,
  marginMode: "keep-size",
  whiten: false,
  whitenStrength: 0.5,
  darkenInk: false,
  inkStrength: 0.5,
  enhanceText: false,
  enhanceStrength: 0.5,
  protectFigures: true,
  despeckle: false,
  cleanMode: "auto",
  cleanDpi: 300,
  dewarp: false,
  dewarpDepth: 2.0,
});

export const DEFAULT_OPTIONS = Object.freeze({
  directionMode: "auto",
  ratio: 1.2,
  overlap: 0.0,
  noVisual: false,
  gutterThreshold: 18.0,
  dropBlankPages: true,
  pruneDroppedPages: false,
  redactHidden: false,
  splitAxis: "auto",
  verticalOrder: "ttb",
  clean: DEFAULT_CLEAN_OPTIONS,
});

export const DEFAULT_SETTINGS = Object.freeze({
  options: DEFAULT_OPTIONS,
  outputDir: null,
});

const VALID_DIRECTION_MODES = new Set(["auto", "rtl", "ltr"]);
const VALID_SPLIT_AXES = new Set(["auto", "lr", "tb"]);
const VALID_VERTICAL_ORDERS = new Set(["ttb", "btt"]);
const VALID_MARGIN_MODES = new Set(["keep-size", "trim", "a4", "b5"]);
const VALID_CLEAN_MODES = new Set(["auto", "gray", "mono"]);

function isFiniteInRange(value, min, max) {
  return typeof value === "number" && Number.isFinite(value) && value >= min && value <= max;
}

function clampFinite(value, min, max, fallback) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, value));
}

export function sanitizeCleanOptions(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    enabled:
      typeof src.enabled === "boolean" ? src.enabled : DEFAULT_CLEAN_OPTIONS.enabled,
    autoRotate:
      typeof src.autoRotate === "boolean" ? src.autoRotate : DEFAULT_CLEAN_OPTIONS.autoRotate,
    adaptiveGutter:
      typeof src.adaptiveGutter === "boolean"
        ? src.adaptiveGutter
        : DEFAULT_CLEAN_OPTIONS.adaptiveGutter,
    marginMode: VALID_MARGIN_MODES.has(src.marginMode)
      ? src.marginMode
      : DEFAULT_CLEAN_OPTIONS.marginMode,
    whiten: typeof src.whiten === "boolean" ? src.whiten : DEFAULT_CLEAN_OPTIONS.whiten,
    whitenStrength: clampFinite(
      src.whitenStrength,
      0.0,
      1.0,
      DEFAULT_CLEAN_OPTIONS.whitenStrength
    ),
    darkenInk:
      typeof src.darkenInk === "boolean" ? src.darkenInk : DEFAULT_CLEAN_OPTIONS.darkenInk,
    inkStrength: clampFinite(
      src.inkStrength,
      0.0,
      1.0,
      DEFAULT_CLEAN_OPTIONS.inkStrength
    ),
    enhanceText:
      typeof src.enhanceText === "boolean"
        ? src.enhanceText
        : DEFAULT_CLEAN_OPTIONS.enhanceText,
    enhanceStrength: clampFinite(
      src.enhanceStrength,
      0.0,
      1.0,
      DEFAULT_CLEAN_OPTIONS.enhanceStrength
    ),
    protectFigures:
      typeof src.protectFigures === "boolean"
        ? src.protectFigures
        : DEFAULT_CLEAN_OPTIONS.protectFigures,
    despeckle:
      typeof src.despeckle === "boolean" ? src.despeckle : DEFAULT_CLEAN_OPTIONS.despeckle,
    cleanMode: VALID_CLEAN_MODES.has(src.cleanMode)
      ? src.cleanMode
      : DEFAULT_CLEAN_OPTIONS.cleanMode,
    cleanDpi: clampFinite(src.cleanDpi, 72.0, 600.0, DEFAULT_CLEAN_OPTIONS.cleanDpi),
    dewarp: typeof src.dewarp === "boolean" ? src.dewarp : DEFAULT_CLEAN_OPTIONS.dewarp,
    dewarpDepth: clampFinite(
      src.dewarpDepth,
      0.5,
      5.0,
      DEFAULT_CLEAN_OPTIONS.dewarpDepth
    ),
  };
}

export function sanitizeOptions(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    directionMode: VALID_DIRECTION_MODES.has(src.directionMode)
      ? src.directionMode
      : DEFAULT_OPTIONS.directionMode,
    ratio: isFiniteInRange(src.ratio, 1.0, 2.0) ? src.ratio : DEFAULT_OPTIONS.ratio,
    overlap: isFiniteInRange(src.overlap, 0.0, 0.15) ? src.overlap : DEFAULT_OPTIONS.overlap,
    noVisual: typeof src.noVisual === "boolean" ? src.noVisual : DEFAULT_OPTIONS.noVisual,
    gutterThreshold: isFiniteInRange(src.gutterThreshold, 5.0, 40.0)
      ? src.gutterThreshold
      : DEFAULT_OPTIONS.gutterThreshold,
    dropBlankPages:
      typeof src.dropBlankPages === "boolean"
        ? src.dropBlankPages
        : DEFAULT_OPTIONS.dropBlankPages,
    pruneDroppedPages:
      typeof src.pruneDroppedPages === "boolean"
        ? src.pruneDroppedPages
        : DEFAULT_OPTIONS.pruneDroppedPages,
    redactHidden:
      typeof src.redactHidden === "boolean"
        ? src.redactHidden
        : DEFAULT_OPTIONS.redactHidden,
    splitAxis: VALID_SPLIT_AXES.has(src.splitAxis)
      ? src.splitAxis
      : DEFAULT_OPTIONS.splitAxis,
    verticalOrder: VALID_VERTICAL_ORDERS.has(src.verticalOrder)
      ? src.verticalOrder
      : DEFAULT_OPTIONS.verticalOrder,
    clean: sanitizeCleanOptions(src.clean),
  };
}

function defaultSettings() {
  return {
    options: { ...DEFAULT_OPTIONS, clean: { ...DEFAULT_CLEAN_OPTIONS } },
    outputDir: null,
  };
}

export function sanitizeSettings(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const outputDir =
    typeof src.outputDir === "string" && src.outputDir.trim().length > 0 ? src.outputDir : null;
  return {
    options: sanitizeOptions(src.options),
    outputDir,
  };
}

export function loadSettings(storage = globalThis.localStorage) {
  try {
    if (!storage || typeof storage.getItem !== "function") {
      return defaultSettings();
    }
    const rawText = storage.getItem(SETTINGS_STORAGE_KEY);
    if (typeof rawText !== "string" || rawText.trim().length === 0) {
      return defaultSettings();
    }
    const parsed = JSON.parse(rawText);
    return sanitizeSettings(parsed);
  } catch {
    return defaultSettings();
  }
}

export function saveSettings(settings, storage = globalThis.localStorage) {
  try {
    if (!storage || typeof storage.setItem !== "function") {
      return false;
    }
    const normalized = sanitizeSettings(settings);
    const payload = JSON.stringify({
      version: 1,
      options: normalized.options,
      outputDir: normalized.outputDir,
    });
    storage.setItem(SETTINGS_STORAGE_KEY, payload);
    return true;
  } catch {
    return false;
  }
}
