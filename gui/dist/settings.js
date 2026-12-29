// Persistent GUI preferences with strict validation against core SplitOptions bounds.

import { isFiniteInRange } from "./queue.js";

export const SETTINGS_STORAGE_KEY = "pdfukei.gui.settings.v1";

// The three generic factories below build both option tables: the scan-clean
// fields (CLEAN_OPTION_FIELDS) and the split fields (SPLIT_OPTION_FIELDS).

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

/**
 * Single source of truth for the GUI split options (every DEFAULT_OPTIONS key
 * except `clean`): defaults, validation bounds, DOM binding metadata, and CLI
 * flag mapping. Same field shape as CLEAN_OPTION_FIELDS, built by the same
 * generic factories.
 *
 * Numeric `min`/`max` are the GUI slider bounds, which sit *inside* the wider
 * core bounds enforced by `SplitOptions::validate` (src/splitter/options.rs).
 * The shared snapshot tests/fixtures/option_bounds.json pins these bounds for
 * both languages (see tests/guards/option_bounds_parity.rs and
 * gui/tests/option_boundary.test.mjs). The declaration order below is also
 * the key order of DEFAULT_OPTIONS / sanitizeOptions output and therefore of
 * the persisted settings JSON.
 */
export const SPLIT_OPTION_FIELDS = Object.freeze([
  cleanEnumField("directionMode", "auto", ["auto", "rtl", "ltr"], null, {
    cliFlag: "--direction",
    // Bound to the `direction-mode` radio group rather than a single element.
    radioName: "direction-mode",
  }),
  cleanNumberField("ratio", 1.2, 1.0, 2.0, "opt-ratio", {
    cliFlag: "--ratio",
    outputId: "val-ratio",
    outputDecimals: 2,
  }),
  cleanNumberField("overlap", 0.0, 0.0, 0.15, "opt-overlap", {
    cliFlag: "--overlap",
    outputId: "val-overlap",
    outputDecimals: 1,
    outputPercent: true,
  }),
  cleanBooleanField("noVisual", false, "opt-visual", {
    cliFlag: "--no-visual",
    // The checkbox is labelled "画像認識を行う": the inverse of `noVisual`.
    checkedUnlessTrue: true,
  }),
  cleanNumberField("gutterThreshold", 18.0, 5.0, 40.0, "opt-gutter", {
    cliFlag: "--gutter-threshold",
    outputId: "val-gutter",
    outputDecimals: 1,
    rowId: "gutter-row",
    enabledWhen: (o) => o.noVisual !== true,
  }),
  cleanBooleanField("dropBlankPages", true, "opt-drop-blank", {
    cliFlag: "--drop-blank",
  }),
  cleanBooleanField("pruneDroppedPages", false, "opt-prune-dropped-pages", {
    cliFlag: "--prune-dropped-pages",
  }),
  cleanBooleanField("redactHidden", false, "opt-redact-hidden", {
    cliFlag: "--redact-hidden",
  }),
  cleanEnumField("splitAxis", "auto", ["auto", "lr", "tb"], "opt-split-axis", {
    cliFlag: "--split-axis",
  }),
  cleanEnumField("verticalOrder", "ttb", ["ttb", "btt"], "opt-vertical-order", {
    cliFlag: "--vertical-order",
  }),
]);

export const DEFAULT_OPTIONS = Object.freeze(
  Object.fromEntries([
    ...SPLIT_OPTION_FIELDS.map((field) => [field.key, field.default]),
    // `clean` stays a nested table and must remain the same object reference
    // as DEFAULT_CLEAN_OPTIONS (asserted in gui/tests/option_boundary.test.mjs).
    ["clean", DEFAULT_CLEAN_OPTIONS],
  ])
);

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

/**
 * Sanitize one split field value. Booleans and enums fall back to the field
 * default on a type/value mismatch; numbers must be finite and inside
 * `[min, max]`, and out-of-range values fall back to the default — split
 * numbers are deliberately *not* clamped, unlike the clean numeric fields
 * (pinned by gui/tests/settings.test.mjs).
 */
function sanitizeSplitField(field, value) {
  if (field.kind === "boolean") {
    return typeof value === "boolean" ? value : field.default;
  }
  if (field.kind === "enum") {
    return field.values.includes(value) ? value : field.default;
  }
  return isFiniteInRange(value, field.min, field.max) ? value : field.default;
}

export function sanitizeOptions(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const options = Object.fromEntries(
    SPLIT_OPTION_FIELDS.map((field) => [field.key, sanitizeSplitField(field, src[field.key])])
  );
  // `clean` keeps its own nested sanitizer; appending it last preserves the
  // key order of the former hand-written literal.
  return { ...options, clean: sanitizeCleanOptions(src.clean) };
}

function defaultSplitOptionsElementLookup() {
  return (selector) => globalThis.document?.querySelector(selector) ?? null;
}

/**
 * Apply split options to the DOM controls described by `SPLIT_OPTION_FIELDS`.
 *
 * `query` receives a CSS selector (schema element ids are prefixed with `#`,
 * the `directionMode` radio group is addressed through its `radioName`), so
 * the default lookup is `document.querySelector` based, unlike the id-based
 * clean lookup. Mirrors app.js's current hand-written bindings (inverted
 * `noVisual` checkbox, percent-formatted overlap output, gutter row disabled
 * while `noVisual`) so rewiring app.js onto this table stays
 * behavior-preserving. `options` must be a full options object (the
 * `enabledWhen` predicates read sibling fields).
 */
export function applySplitOptionsToDom(options, query = defaultSplitOptionsElementLookup()) {
  const o = options ?? DEFAULT_OPTIONS;
  for (const field of SPLIT_OPTION_FIELDS) {
    if (field.radioName) {
      for (const value of field.values) {
        const node = query(`input[name="${field.radioName}"][value="${value}"]`);
        if (node) node.checked = value === o[field.key];
      }
      continue;
    }
    const node = field.domId ? query(`#${field.domId}`) : null;
    if (!node) continue;
    if (field.kind === "boolean") {
      node.checked = field.checkedUnlessTrue ? o[field.key] !== true : o[field.key] === true;
    } else {
      node.value = String(o[field.key]);
    }
    if (field.enabledWhen) {
      const enabled = Boolean(field.enabledWhen(o));
      node.disabled = !enabled;
      if (field.rowId) {
        query(`#${field.rowId}`)?.classList.toggle("disabled", !enabled);
      }
    }
    if (field.outputId) {
      const output = query(`#${field.outputId}`);
      if (output) {
        const value = Number(o[field.key]);
        output.textContent = field.outputPercent
          ? `${(value * 100).toFixed(field.outputDecimals ?? 1)}%`
          : value.toFixed(field.outputDecimals ?? 2);
      }
    }
  }
}

/**
 * Read and sanitize split options from the DOM controls described by
 * `SPLIT_OPTION_FIELDS` (see `applySplitOptionsToDom` for the `query`
 * contract). Missing controls fall back to the field default. The result goes
 * through `sanitizeOptions`, so `clean` is always the default clean options —
 * app.js manages `clean` separately through the clean schema.
 */
export function readSplitOptionsFromDom(query = defaultSplitOptionsElementLookup()) {
  const raw = {};
  for (const field of SPLIT_OPTION_FIELDS) {
    if (field.radioName) {
      const checked = query(`input[name="${field.radioName}"]:checked`);
      raw[field.key] = checked ? checked.value : field.default;
      continue;
    }
    const node = field.domId ? query(`#${field.domId}`) : null;
    if (!node) {
      raw[field.key] = field.default;
    } else if (field.kind === "boolean") {
      raw[field.key] = field.checkedUnlessTrue ? node.checked !== true : node.checked === true;
    } else if (field.kind === "enum") {
      raw[field.key] = node.value || field.default;
    } else {
      raw[field.key] = Number(node.value);
    }
  }
  return sanitizeOptions(raw);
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
