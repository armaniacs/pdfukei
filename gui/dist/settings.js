// Persistent GUI preferences with strict validation against core SplitOptions bounds.

export const SETTINGS_STORAGE_KEY = "pdfukei.gui.settings.v1";

export const DEFAULT_OPTIONS = Object.freeze({
  directionMode: "auto",
  ratio: 1.2,
  overlap: 0.0,
  noVisual: false,
  gutterThreshold: 18.0,
  dropBlankPages: true,
  pruneDroppedPages: false,
  redactHidden: false,
});

export const DEFAULT_SETTINGS = Object.freeze({
  options: DEFAULT_OPTIONS,
  outputDir: null,
});

const VALID_DIRECTION_MODES = new Set(["auto", "rtl", "ltr"]);

function isFiniteInRange(value, min, max) {
  return typeof value === "number" && Number.isFinite(value) && value >= min && value <= max;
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
      return { options: { ...DEFAULT_OPTIONS }, outputDir: null };
    }
    const rawText = storage.getItem(SETTINGS_STORAGE_KEY);
    if (typeof rawText !== "string" || rawText.trim().length === 0) {
      return { options: { ...DEFAULT_OPTIONS }, outputDir: null };
    }
    const parsed = JSON.parse(rawText);
    return sanitizeSettings(parsed);
  } catch {
    return { options: { ...DEFAULT_OPTIONS }, outputDir: null };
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
