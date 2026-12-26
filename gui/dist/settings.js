// Persistent GUI preferences with strict validation against core SplitOptions bounds.

export const SETTINGS_STORAGE_KEY = "pdfukei.gui.settings.v1";

function cleanBooleanField(key, defaultValue, domId, extra = {}) {
  return Object.freeze({ key, kind: "boolean", default: defaultValue, domId, ...extra });
}

function cleanNumberField(key, defaultValue, min, max, domId, extra = {}) {
  return Object.freeze({ key, kind: "number", default: defaultValue, min, max, domId, ...extra });
}

function cleanEnumField(key, defaultValue, values, domId, extra = {}) {
  return Object.freeze({
    key,
    kind: "enum",
    default: defaultValue,
    values: Object.freeze([...values]),
    domId,
    ...extra,
  });
}

/**
 * Single source of truth for GUI scan-clean options: defaults, validation,
 * DOM binding, modified-state comparison, and CLI flag mapping.
 */
export const CLEAN_OPTION_FIELDS = Object.freeze([
  cleanBooleanField("enabled", false, "opt-clean-enabled", { cliFlag: "--clean" }),
  cleanBooleanField("autoRotate", false, "opt-clean-auto-rotate", { cliFlag: "--auto-rotate" }),
  cleanBooleanField("adaptiveGutter", false, "opt-clean-adaptive-gutter", {
    cliFlag: "--adaptive-gutter",
  }),
  cleanEnumField("marginMode", "keep-size", ["keep-size", "trim", "a4", "b5"], "opt-clean-margin-mode", {
    cliFlag: "--margin-mode",
  }),
  cleanBooleanField("whiten", false, "opt-clean-whiten", { cliFlag: "--whiten" }),
  cleanNumberField("whitenStrength", 0.5, 0.0, 1.0, "opt-clean-whiten-strength", {
    cliFlag: "--whiten-strength",
    outputId: "val-clean-whiten-strength",
    outputDecimals: 2,
  }),
  cleanBooleanField("darkenInk", false, "opt-clean-darken-ink", { cliFlag: "--darken-ink" }),
  cleanNumberField("inkStrength", 0.5, 0.0, 1.0, "opt-clean-ink-strength", {
    cliFlag: "--ink-strength",
    outputId: "val-clean-ink-strength",
    outputDecimals: 2,
    rowId: "ink-strength-row",
    enabledWhen: (c) => c.darkenInk === true,
  }),
  cleanBooleanField("enhanceText", false, "opt-clean-enhance-text", {
    cliFlag: "--enhance-text",
  }),
  cleanNumberField("enhanceStrength", 0.5, 0.0, 1.0, "opt-clean-enhance-strength", {
    cliFlag: "--enhance-strength",
    outputId: "val-clean-enhance-strength",
    outputDecimals: 2,
    rowId: "enhance-strength-row",
    enabledWhen: (c) => c.enhanceText === true,
  }),
  cleanBooleanField("superRes", false, "opt-clean-super-res", {
    cliFlag: "--super-res",
  }),
  cleanBooleanField("protectFigures", true, "opt-clean-protect-figures", {
    cliFalseFlag: "--no-protect-figures",
    checkedUnlessFalse: true,
    rowId: "protect-figures-row",
    enabledWhen: (c) =>
      Boolean(c.whiten || c.darkenInk || (c.enhanceText && c.enhanceStrength > 0) || c.superRes),
  }),
  cleanBooleanField("despeckle", false, "opt-clean-despeckle", { cliFlag: "--despeckle" }),
  cleanEnumField("cleanMode", "auto", ["auto", "gray", "mono"], "opt-clean-mode", {
    cliFlag: "--clean-mode",
  }),
  cleanNumberField("cleanDpi", 300, 72.0, 600.0, "opt-clean-dpi", { cliFlag: "--clean-dpi" }),
  cleanBooleanField("dewarp", false, "opt-clean-dewarp", { cliFlag: "--dewarp" }),
  cleanNumberField("dewarpDepth", 2.0, 0.5, 5.0, "opt-clean-dewarp-depth", {
    cliFlag: "--dewarp-depth",
    outputId: "val-clean-dewarp-depth",
    outputDecimals: 1,
  }),
]);

const CLEAN_OPTION_FIELD_BY_KEY = new Map(CLEAN_OPTION_FIELDS.map((field) => [field.key, field]));

export const DEFAULT_CLEAN_OPTIONS = Object.freeze(
  Object.fromEntries(CLEAN_OPTION_FIELDS.map((field) => [field.key, field.default]))
);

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

/**
 * GUI-only preferences kept outside the core clean-option schema so they are
 * never sent to the backend's `CleanOptions` DTOs.
 */
export const DEFAULT_GUI_PREFERENCES = Object.freeze({
  speculativeBackground: true,
});

export const DEFAULT_SETTINGS = Object.freeze({
  options: DEFAULT_OPTIONS,
  outputDir: null,
  guiPreferences: DEFAULT_GUI_PREFERENCES,
});

export function sanitizeGuiPreferences(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return {
    speculativeBackground:
      typeof src.speculativeBackground === "boolean"
        ? src.speculativeBackground
        : DEFAULT_GUI_PREFERENCES.speculativeBackground,
  };
}

export function isGuiPreferencesModified(preferences) {
  const p = preferences ?? DEFAULT_GUI_PREFERENCES;
  return p.speculativeBackground !== DEFAULT_GUI_PREFERENCES.speculativeBackground;
}

const VALID_DIRECTION_MODES = new Set(["auto", "rtl", "ltr"]);
const VALID_SPLIT_AXES = new Set(["auto", "lr", "tb"]);
const VALID_VERTICAL_ORDERS = new Set(["ttb", "btt"]);

function isFiniteInRange(value, min, max) {
  return typeof value === "number" && Number.isFinite(value) && value >= min && value <= max;
}

function clampFinite(value, min, max, fallback) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, value));
}

function sanitizeCleanField(field, value) {
  if (field.kind === "boolean") {
    return typeof value === "boolean" ? value : field.default;
  }
  if (field.kind === "enum") {
    return field.values.includes(value) ? value : field.default;
  }
  return clampFinite(value, field.min, field.max, field.default);
}

export function sanitizeCleanOptions(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  return Object.fromEntries(
    CLEAN_OPTION_FIELDS.map((field) => [field.key, sanitizeCleanField(field, src[field.key])])
  );
}

function defaultCleanElementLookup() {
  return (id) => globalThis.document?.getElementById(id) ?? null;
}

/** Return true when `clean` differs from the default clean options. */
export function isCleanOptionsModified(clean) {
  const c = clean ?? DEFAULT_CLEAN_OPTIONS;
  for (const field of CLEAN_OPTION_FIELDS) {
    const value = c[field.key];
    if (field.kind === "number") {
      if (Math.abs(value - field.default) > 1e-6) return true;
    } else if (value !== field.default) {
      return true;
    }
  }
  return false;
}

/** Apply clean options to DOM controls described by `CLEAN_OPTION_FIELDS`. */
export function applyCleanOptionsToDom(clean, getElement = defaultCleanElementLookup()) {
  const c = clean ?? DEFAULT_CLEAN_OPTIONS;
  for (const field of CLEAN_OPTION_FIELDS) {
    const node = field.domId ? getElement(field.domId) : null;
    if (!node) continue;
    if (field.kind === "boolean") {
      node.checked = field.checkedUnlessFalse ? c[field.key] !== false : c[field.key] === true;
    } else {
      node.value = String(c[field.key]);
    }
    if (field.enabledWhen) {
      const enabled = Boolean(field.enabledWhen(c));
      node.disabled = !enabled;
      if (field.rowId) {
        getElement(field.rowId)?.classList.toggle("disabled", !enabled);
      }
    }
    if (field.outputId) {
      const output = getElement(field.outputId);
      if (output) {
        output.textContent = Number(c[field.key]).toFixed(field.outputDecimals ?? 2);
      }
    }
  }
}

/** Read and sanitize clean options from DOM controls described by `CLEAN_OPTION_FIELDS`. */
export function readCleanOptionsFromDom(getElement = defaultCleanElementLookup()) {
  const raw = {};
  for (const field of CLEAN_OPTION_FIELDS) {
    const node = field.domId ? getElement(field.domId) : null;
    if (!node) {
      raw[field.key] = field.default;
    } else if (field.kind === "boolean") {
      raw[field.key] = node.checked === true;
    } else if (field.kind === "enum") {
      raw[field.key] = node.value || field.default;
    } else {
      raw[field.key] = Number(node.value);
    }
  }
  return sanitizeCleanOptions(raw);
}

/** Whether a derived control is interactive (e.g. strength/protection fields). */
export function isCleanOptionControlEnabled(key, clean) {
  const field = CLEAN_OPTION_FIELD_BY_KEY.get(key);
  if (!field?.enabledWhen) return true;
  return Boolean(field.enabledWhen(clean ?? DEFAULT_CLEAN_OPTIONS));
}

/** Map clean setting values to the equivalent non-default CLI flags. */
export function cleanOptionsToCliArgs(clean) {
  const c = clean && typeof clean === "object" && !Array.isArray(clean) ? clean : {};
  const args = [];
  for (const field of CLEAN_OPTION_FIELDS) {
    const value = c[field.key];
    if (field.kind === "boolean") {
      if (field.cliFlag && value) args.push(field.cliFlag);
      if (field.cliFalseFlag && value === false) args.push(field.cliFalseFlag);
    } else if (field.kind === "enum") {
      if (field.values.includes(value) && value !== field.default) {
        args.push(field.cliFlag, value);
      }
    } else if (
      typeof value === "number" &&
      Number.isFinite(value) &&
      value !== field.default
    ) {
      args.push(field.cliFlag, String(value));
    }
  }
  return args;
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
    guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
  };
}

export function sanitizeSettings(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const outputDir =
    typeof src.outputDir === "string" && src.outputDir.trim().length > 0 ? src.outputDir : null;
  // Migrate the legacy `options.clean.speculativeBackground` (GUI-only) out
  // of the core clean schema; prefer the new top-level preferences object.
  const legacySpec = src.options?.clean?.speculativeBackground;
  const prefsSrc =
    src.guiPreferences && typeof src.guiPreferences === "object" && !Array.isArray(src.guiPreferences)
      ? src.guiPreferences
      : typeof legacySpec === "boolean"
        ? { speculativeBackground: legacySpec }
        : {};
  return {
    options: sanitizeOptions(src.options),
    outputDir,
    guiPreferences: sanitizeGuiPreferences(prefsSrc),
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
      guiPreferences: normalized.guiPreferences,
    });
    storage.setItem(SETTINGS_STORAGE_KEY, payload);
    return true;
  } catch {
    return false;
  }
}
