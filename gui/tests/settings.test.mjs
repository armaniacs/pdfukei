import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  CLEAN_OPTION_FIELDS,
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_GUI_PREFERENCES,
  DEFAULT_OPTIONS,
  SETTINGS_STORAGE_KEY,
  applyCleanOptionsToDom,
  applySplitOptionsToDom,
  cleanOptionsToCliArgs,
  isCleanOptionsModified,
  isGuiPreferencesModified,
  loadSettings,
  readCleanOptionsFromDom,
  readSplitOptionsFromDom,
  sanitizeCleanOptions,
  sanitizeGuiPreferences,
  sanitizeOptions,
  sanitizeSettings,
  saveSettings,
} from "../dist/settings.js";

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

test("roundtrips custom options and outputDir", () => {
  const storage = createMemoryStorage();
  const custom = {
    options: {
      directionMode: "rtl",
      ratio: 1.45,
      overlap: 0.025,
      noVisual: true,
      gutterThreshold: 24,
      dropBlankPages: false,
      pruneDroppedPages: true,
      redactHidden: true,
      splitAxis: "tb",
      verticalOrder: "btt",
      clean: {
        enabled: true,
        autoRotate: true,
        adaptiveGutter: true,
        marginMode: "a4",
        whiten: true,
        whitenStrength: 0.8,
        darkenInk: true,
        inkStrength: 0.75,
        enhanceText: true,
        enhanceStrength: 0.65,
        superRes: true,
        protectFigures: false,
        despeckle: true,
        cleanMode: "mono",
        cleanDpi: 200,
        dewarp: true,
        dewarpDepth: 3.5,
      },
    },
    outputDir: "/Users/example/output",
    guiPreferences: { speculativeBackground: false },
  };

  assert.equal(saveSettings(custom, storage), true);
  assert.ok(storage.getItem(SETTINGS_STORAGE_KEY));

  const restored = loadSettings(storage);
  assert.deepEqual(restored, custom);
});

test("falls back to defaults on corrupted JSON, null, or unexpected shapes", () => {
  for (const raw of ["{broken", "null", "[]", '"hello"', "42", ""]) {
    const storage = createMemoryStorage({ [SETTINGS_STORAGE_KEY]: raw });
    assert.deepEqual(loadSettings(storage), {
      options: { ...DEFAULT_OPTIONS },
      outputDir: null,
      guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
    });
  }
});

test("sanitizes out-of-range numbers, unknown directionMode, wrong types, and blank outputDir", () => {
  const sanitized = sanitizeSettings({
    options: {
      directionMode: "top-to-bottom",
      ratio: 0.5,
      overlap: 0.5,
      noVisual: "yes",
      gutterThreshold: 99,
      dropBlankPages: 0,
      pruneDroppedPages: "yes",
      redactHidden: "yes",
    },
    outputDir: "   ",
  });

  assert.deepEqual(sanitized, {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
    guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
  });

  assert.equal(sanitizeOptions({ ratio: Number.NaN }).ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(sanitizeOptions({ ratio: 2.5 }).ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(sanitizeOptions({ ratio: 1.0 }).ratio, 1.0);
  assert.equal(sanitizeOptions({ ratio: 2.0 }).ratio, 2.0);
  assert.equal(sanitizeOptions({ overlap: -0.01 }).overlap, DEFAULT_OPTIONS.overlap);
  assert.equal(sanitizeOptions({ overlap: 0.16 }).overlap, DEFAULT_OPTIONS.overlap);
  assert.equal(sanitizeOptions({ overlap: 0.15 }).overlap, 0.15);
  assert.equal(sanitizeOptions({ gutterThreshold: 4 }).gutterThreshold, DEFAULT_OPTIONS.gutterThreshold);
  assert.equal(sanitizeOptions({ gutterThreshold: 40 }).gutterThreshold, 40);
  assert.equal(sanitizeOptions({}).pruneDroppedPages, false);
  assert.equal(sanitizeOptions({ pruneDroppedPages: true }).pruneDroppedPages, true);
  assert.equal(sanitizeOptions({ pruneDroppedPages: "yes" }).pruneDroppedPages, false);
  // Settings saved before the split axis existed must gain safe defaults.
  const legacy = sanitizeOptions({ ratio: 1.3, redactHidden: true });
  assert.equal(legacy.splitAxis, "auto");
  assert.equal(legacy.verticalOrder, "ttb");
  assert.equal(legacy.ratio, 1.3);
  assert.equal(legacy.redactHidden, true);
  assert.equal(sanitizeOptions({ splitAxis: "diagonal" }).splitAxis, "auto");
  assert.equal(sanitizeOptions({ verticalOrder: "up" }).verticalOrder, "ttb");
  assert.equal(sanitizeOptions({ splitAxis: "tb" }).splitAxis, "tb");
  assert.equal(sanitizeOptions({ verticalOrder: "btt" }).verticalOrder, "btt");
  assert.equal(sanitizeOptions({}).redactHidden, false);
  assert.equal(sanitizeOptions({ redactHidden: true }).redactHidden, true);
  assert.equal(sanitizeOptions({ redactHidden: "yes" }).redactHidden, false);
  assert.deepEqual(sanitizeOptions({}).clean, DEFAULT_CLEAN_OPTIONS);
});

test("migrates legacy settings JSON without clean key to default clean options", () => {
  const legacy = {
    version: 1,
    options: {
      directionMode: "rtl",
      ratio: 1.5,
      overlap: 0.03,
      noVisual: true,
      gutterThreshold: 22,
      dropBlankPages: false,
      pruneDroppedPages: true,
      redactHidden: true,
    },
    outputDir: "/tmp/legacy",
  };
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify(legacy),
  });
  const restored = loadSettings(storage);
  assert.deepEqual(restored.options.clean, { ...DEFAULT_CLEAN_OPTIONS });
  assert.equal(restored.options.directionMode, "rtl");
  assert.equal(restored.options.ratio, 1.5);
  assert.equal(restored.options.redactHidden, true);
  assert.equal(restored.outputDir, "/tmp/legacy");
});

test("sanitizes clean options: clamps ranges and validates enums and booleans", () => {
  assert.equal(sanitizeCleanOptions({ whitenStrength: 1.5 }).whitenStrength, 1);
  assert.equal(sanitizeCleanOptions({ whitenStrength: -0.5 }).whitenStrength, 0);
  assert.equal(sanitizeCleanOptions({ whitenStrength: Number.NaN }).whitenStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ whitenStrength: "0.3" }).whitenStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ cleanDpi: 20 }).cleanDpi, 72);
  assert.equal(sanitizeCleanOptions({ cleanDpi: 999 }).cleanDpi, 600);
  assert.equal(sanitizeCleanOptions({ cleanDpi: Number.POSITIVE_INFINITY }).cleanDpi, 300);
  assert.equal(sanitizeCleanOptions({ marginMode: "letter" }).marginMode, "keep-size");
  assert.equal(sanitizeCleanOptions({ marginMode: "b5" }).marginMode, "b5");
  assert.equal(sanitizeCleanOptions({ cleanMode: "color" }).cleanMode, "auto");
  assert.equal(sanitizeCleanOptions({ cleanMode: "mono" }).cleanMode, "mono");
  assert.equal(sanitizeCleanOptions({ enabled: "yes" }).enabled, false);
  assert.equal(sanitizeCleanOptions({ whiten: true }).whiten, true);
  assert.equal(sanitizeCleanOptions({}).darkenInk, false);
  assert.equal(sanitizeCleanOptions({ darkenInk: true }).darkenInk, true);
  assert.equal(sanitizeCleanOptions({ darkenInk: "yes" }).darkenInk, false);
  assert.equal(sanitizeCleanOptions({}).inkStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ inkStrength: 1.5 }).inkStrength, 1);
  assert.equal(sanitizeCleanOptions({ inkStrength: -0.5 }).inkStrength, 0);
  assert.equal(sanitizeCleanOptions({ inkStrength: Number.NaN }).inkStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ inkStrength: Number.POSITIVE_INFINITY }).inkStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ inkStrength: "0.3" }).inkStrength, 0.5);
  assert.equal(sanitizeCleanOptions({}).enhanceText, false);
  assert.equal(sanitizeCleanOptions({ enhanceText: true }).enhanceText, true);
  assert.equal(sanitizeCleanOptions({ enhanceText: "yes" }).enhanceText, false);
  assert.equal(sanitizeCleanOptions({}).enhanceStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ enhanceStrength: 1.5 }).enhanceStrength, 1);
  assert.equal(sanitizeCleanOptions({ enhanceStrength: -0.5 }).enhanceStrength, 0);
  assert.equal(sanitizeCleanOptions({ enhanceStrength: Number.NaN }).enhanceStrength, 0.5);
  assert.equal(
    sanitizeCleanOptions({ enhanceStrength: Number.POSITIVE_INFINITY }).enhanceStrength,
    0.5
  );
  assert.equal(sanitizeCleanOptions({ enhanceStrength: "0.3" }).enhanceStrength, 0.5);
  assert.equal(sanitizeCleanOptions({ despeckle: "yes" }).despeckle, false);
  assert.equal(sanitizeCleanOptions({ autoRotate: true }).autoRotate, true);
  assert.equal(sanitizeCleanOptions({ adaptiveGutter: true }).adaptiveGutter, true);
  assert.equal(sanitizeCleanOptions({ dewarp: true }).dewarp, true);
  assert.equal(sanitizeCleanOptions({ dewarp: "yes" }).dewarp, false);
  assert.equal(sanitizeCleanOptions({ dewarpDepth: 0.1 }).dewarpDepth, 0.5);
  assert.equal(sanitizeCleanOptions({ dewarpDepth: 9 }).dewarpDepth, 5);
  assert.equal(sanitizeCleanOptions({ dewarpDepth: Number.NaN }).dewarpDepth, 2);
  assert.equal("speculativeBackground" in sanitizeCleanOptions({}), false);
  assert.equal(
    "speculativeBackground" in
      sanitizeCleanOptions({ speculativeBackground: false }),
    false
  );
  assert.deepEqual(sanitizeGuiPreferences({}), { speculativeBackground: true });
  assert.deepEqual(
    sanitizeGuiPreferences({ speculativeBackground: false }),
    { speculativeBackground: false }
  );
  assert.deepEqual(
    sanitizeGuiPreferences({ speculativeBackground: "no" }),
    { speculativeBackground: true }
  );
  assert.equal(isGuiPreferencesModified({ speculativeBackground: true }), false);
  assert.equal(isGuiPreferencesModified({ speculativeBackground: false }), true);
  assert.equal(isCleanOptionsModified(DEFAULT_CLEAN_OPTIONS), false);
});

test("migrates legacy clean JSON without dewarp fields to safe defaults", () => {
  const legacyClean = {
    enabled: true,
    autoRotate: false,
    adaptiveGutter: false,
    marginMode: "trim",
    whiten: true,
    whitenStrength: 0.4,
    despeckle: false,
    cleanMode: "gray",
    cleanDpi: 200,
  };
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify({
      version: 1,
      options: { ...DEFAULT_OPTIONS, clean: legacyClean },
      outputDir: null,
    }),
  });
  const restored = loadSettings(storage);
  assert.equal(restored.options.clean.dewarp, false);
  assert.equal(restored.options.clean.dewarpDepth, 2);
  assert.equal(restored.options.clean.enabled, true);
  assert.equal(restored.options.clean.cleanMode, "gray");
});

test("roundtrips clean settings through save and load", () => {
  const storage = createMemoryStorage();
  const settings = {
    options: {
      ...DEFAULT_OPTIONS,
      clean: {
        enabled: true,
        autoRotate: true,
        adaptiveGutter: true,
        marginMode: "trim",
        whiten: true,
        whitenStrength: 0.25,
        darkenInk: true,
        inkStrength: 0.35,
        enhanceText: true,
        enhanceStrength: 0.55,
        superRes: true,
        protectFigures: false,
        despeckle: true,
        cleanMode: "gray",
        cleanDpi: 150,
        dewarp: true,
        dewarpDepth: 1.5,
      },
    },
    outputDir: "/tmp/clean",
    guiPreferences: { speculativeBackground: true },
  };
  assert.equal(saveSettings(settings, storage), true);
  assert.deepEqual(loadSettings(storage), settings);
});

test("handles storage exceptions gracefully without throwing", () => {
  const brokenStorage = {
    getItem() {
      throw new Error("quota/security error");
    },
    setItem() {
      throw new Error("quota/security error");
    },
  };

  assert.deepEqual(loadSettings(brokenStorage), {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
    guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
  });
  assert.equal(saveSettings({ options: DEFAULT_OPTIONS, outputDir: "/tmp" }, brokenStorage), false);
});

test("resetting options and outputDir overwrites persisted values cleanly", () => {
  const storage = createMemoryStorage();
  saveSettings(
    {
      options: {
        directionMode: "ltr",
        ratio: 1.8,
        overlap: 0.05,
        noVisual: true,
        gutterThreshold: 12,
        dropBlankPages: false,
        pruneDroppedPages: true,
      },
      outputDir: "/tmp/custom",
    },
    storage
  );

  saveSettings({ options: DEFAULT_OPTIONS, outputDir: null }, storage);
  assert.deepEqual(loadSettings(storage), {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
    guiPreferences: { ...DEFAULT_GUI_PREFERENCES },
  });
});


test("migrates legacy clean JSON without darkenInk and inkStrength to safe defaults", () => {
  const legacy = {
    version: 1,
    options: {
      directionMode: "rtl",
      ratio: 1.5,
      clean: {
        enabled: true,
        autoRotate: true,
        adaptiveGutter: false,
        marginMode: "trim",
        whiten: true,
        whitenStrength: 0.75,
        despeckle: true,
        cleanMode: "gray",
        cleanDpi: 200,
      },
    },
    outputDir: "/tmp/legacy-clean",
  };
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify(legacy),
  });
  const restored = loadSettings(storage);
  assert.equal(restored.options.clean.darkenInk, false);
  assert.equal(restored.options.clean.inkStrength, 0.5);
  assert.equal(restored.options.clean.enhanceText, false);
  assert.equal(restored.options.clean.enhanceStrength, 0.5);
  assert.equal(restored.options.clean.protectFigures, true);
  assert.equal(restored.options.clean.enabled, true);
  assert.equal(restored.options.clean.whiten, true);
  assert.equal(restored.options.clean.whitenStrength, 0.75);
  assert.equal(restored.options.clean.cleanMode, "gray");
  assert.equal(restored.options.clean.cleanDpi, 200);
  assert.equal(restored.options.directionMode, "rtl");
  assert.equal(restored.outputDir, "/tmp/legacy-clean");
});

test("migrates legacy clean JSON without enhanceText and enhanceStrength to safe defaults", () => {
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify({
      version: 1,
      options: {
        ...DEFAULT_OPTIONS,
        clean: {
          enabled: true,
          whiten: true,
          darkenInk: true,
        },
      },
      outputDir: null,
    }),
  });
  const restored = loadSettings(storage);
  assert.equal(restored.options.clean.enhanceText, false);
  assert.equal(restored.options.clean.enhanceStrength, 0.5);
  assert.equal(restored.options.clean.superRes, false);
  assert.equal("speculativeBackground" in restored.options.clean, false);
  assert.equal(restored.guiPreferences.speculativeBackground, true);
  assert.equal(restored.options.clean.protectFigures, true);
  assert.equal(sanitizeCleanOptions({ superRes: true }).superRes, true);
  assert.equal(sanitizeCleanOptions({ superRes: "yes" }).superRes, false);
});

test("sanitizeCleanOptions covers exactly the DEFAULT_CLEAN_OPTIONS schema keys", () => {
  assert.deepEqual(
    Object.keys(sanitizeCleanOptions({})).sort(),
    Object.keys(DEFAULT_CLEAN_OPTIONS).sort()
  );
  assert.deepEqual(
    Object.keys(sanitizeOptions({})).sort(),
    Object.keys(DEFAULT_OPTIONS).sort()
  );
});

test("sanitizeOptions and DEFAULT_OPTIONS keep the documented split key order", () => {
  // saveSettings serializes `options` via JSON.stringify, so this order is
  // part of the persisted-settings contract. The schema-generated tables
  // (SPLIT_OPTION_FIELDS feeding both objects) must preserve the declaration
  // order that the former hand-written literals used.
  const expectedOrder = [
    "directionMode",
    "ratio",
    "overlap",
    "noVisual",
    "gutterThreshold",
    "dropBlankPages",
    "pruneDroppedPages",
    "redactHidden",
    "splitAxis",
    "verticalOrder",
    "clean",
  ];
  assert.deepEqual(Object.keys(DEFAULT_OPTIONS), expectedOrder);
  assert.deepEqual(Object.keys(sanitizeOptions({})), expectedOrder);
});

test("sanitizeOptions keeps the split fallback semantics (never clamps)", () => {
  // Unlike the clean numeric fields (clamped by clampFinite), split numbers
  // fall back to the default when outside [min, max]. Pinned here so the
  // schema-generated sanitizer cannot silently adopt the clamp semantics.
  assert.equal(sanitizeOptions({ ratio: 2.5 }).ratio, DEFAULT_OPTIONS.ratio);
  assert.notEqual(sanitizeOptions({ ratio: 2.5 }).ratio, 2.0);
  assert.equal(sanitizeOptions({ overlap: 0.16 }).overlap, DEFAULT_OPTIONS.overlap);
  assert.notEqual(sanitizeOptions({ overlap: 0.16 }).overlap, 0.15);
  assert.equal(sanitizeOptions({ gutterThreshold: 99 }).gutterThreshold, DEFAULT_OPTIONS.gutterThreshold);
  assert.notEqual(sanitizeOptions({ gutterThreshold: 99 }).gutterThreshold, 40);
  assert.equal(sanitizeOptions({ ratio: "1.3" }).ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(sanitizeOptions({ overlap: Number.POSITIVE_INFINITY }).overlap, DEFAULT_OPTIONS.overlap);
});

function createFakeSplitDom() {
  // Selector-keyed fake DOM mirroring the split controls that exist in
  // index.html: radio group, checkboxes, selects, sliders, outputs, and the
  // gutter row (see SPLIT_OPTION_FIELDS).
  const nodes = new Map();
  const makeNode = () => ({
    checked: false,
    value: "",
    disabled: false,
    textContent: "",
    classes: new Set(),
    classList: {
      toggle(name, force) {
        if (force) this.owner.classes.add(name);
        else this.owner.classes.delete(name);
      },
      owner: null,
    },
  });
  const selectors = [
    'input[name="direction-mode"][value="auto"]',
    'input[name="direction-mode"][value="rtl"]',
    'input[name="direction-mode"][value="ltr"]',
    "#opt-visual",
    "#opt-drop-blank",
    "#opt-prune-dropped-pages",
    "#opt-redact-hidden",
    "#opt-split-axis",
    "#opt-vertical-order",
    "#opt-ratio",
    "#opt-overlap",
    "#opt-gutter",
    "#val-ratio",
    "#val-overlap",
    "#val-gutter",
    "#gutter-row",
  ];
  for (const selector of selectors) {
    const node = makeNode();
    node.classList.owner = node;
    // Radio inputs carry their value attribute (index.html `<input
    // type="radio" name="direction-mode" value="rtl">`).
    const radioValue = selector.match(/\[value="([^"]+)"\]/);
    if (radioValue) node.value = radioValue[1];
    nodes.set(selector, node);
  }
  const query = (selector) => {
    // Model the derived `:checked` radio state the way a real DOM does.
    if (selector === 'input[name="direction-mode"]:checked') {
      for (const value of ["auto", "rtl", "ltr"]) {
        const node = nodes.get(`input[name="direction-mode"][value="${value}"]`);
        if (node.checked) return node;
      }
      return null;
    }
    return nodes.get(selector) ?? null;
  };
  return { nodes, query };
}

test("applySplitOptionsToDom derives every split binding from the schema", () => {
  const dom = createFakeSplitDom();
  applySplitOptionsToDom(DEFAULT_OPTIONS, dom.query);
  assert.equal(dom.nodes.get('input[name="direction-mode"][value="auto"]').checked, true);
  assert.equal(dom.nodes.get('input[name="direction-mode"][value="rtl"]').checked, false);
  // noVisual is stored inverted: default false renders the checkbox checked.
  assert.equal(dom.nodes.get("#opt-visual").checked, true);
  assert.equal(dom.nodes.get("#opt-drop-blank").checked, true);
  assert.equal(dom.nodes.get("#opt-prune-dropped-pages").checked, false);
  assert.equal(dom.nodes.get("#opt-redact-hidden").checked, false);
  assert.equal(dom.nodes.get("#opt-split-axis").value, "auto");
  assert.equal(dom.nodes.get("#opt-vertical-order").value, "ttb");
  assert.equal(dom.nodes.get("#opt-ratio").value, "1.2");
  assert.equal(dom.nodes.get("#opt-overlap").value, "0");
  assert.equal(dom.nodes.get("#opt-gutter").value, "18");
  assert.equal(dom.nodes.get("#val-ratio").textContent, "1.20");
  assert.equal(dom.nodes.get("#val-overlap").textContent, "0.0%");
  assert.equal(dom.nodes.get("#val-gutter").textContent, "18.0");
  assert.equal(dom.nodes.get("#opt-gutter").disabled, false);
  assert.equal(dom.nodes.get("#gutter-row").classes.has("disabled"), false);

  applySplitOptionsToDom(
    {
      ...DEFAULT_OPTIONS,
      directionMode: "rtl",
      ratio: 1.45,
      overlap: 0.025,
      noVisual: true,
      gutterThreshold: 24,
      splitAxis: "tb",
      verticalOrder: "btt",
    },
    dom.query
  );
  assert.equal(dom.nodes.get('input[name="direction-mode"][value="rtl"]').checked, true);
  assert.equal(dom.nodes.get('input[name="direction-mode"][value="auto"]').checked, false);
  assert.equal(dom.nodes.get("#opt-visual").checked, false);
  // The gutter row disables while visual gutter detection is off.
  assert.equal(dom.nodes.get("#opt-gutter").disabled, true);
  assert.equal(dom.nodes.get("#gutter-row").classes.has("disabled"), true);
  assert.equal(dom.nodes.get("#val-ratio").textContent, "1.45");
  assert.equal(dom.nodes.get("#val-overlap").textContent, "2.5%");
  assert.equal(dom.nodes.get("#val-gutter").textContent, "24.0");
  assert.equal(dom.nodes.get("#opt-split-axis").value, "tb");
  assert.equal(dom.nodes.get("#opt-vertical-order").value, "btt");
});

test("readSplitOptionsFromDom reads through sanitizeOptions and defaults missing controls", () => {
  const dom = createFakeSplitDom();
  const custom = {
    ...DEFAULT_OPTIONS,
    directionMode: "rtl",
    ratio: 1.45,
    overlap: 0.025,
    noVisual: false,
    gutterThreshold: 24,
    splitAxis: "tb",
    verticalOrder: "btt",
    dropBlankPages: false,
    pruneDroppedPages: true,
    redactHidden: true,
  };
  // Simulate the DOM state produced by applySplitOptionsToDom for `custom`,
  // then read it back through the schema.
  applySplitOptionsToDom(custom, dom.query);
  assert.deepEqual(readSplitOptionsFromDom(dom.query), custom);

  // A DOM without any of the split controls sanitizes to the defaults
  // (including `clean`, which stays the default clean table here).
  assert.deepEqual(readSplitOptionsFromDom(() => null), DEFAULT_OPTIONS);
});

test("migrates legacy clean JSON without protectFigures to true and rejects non-booleans", () => {
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify({
      version: 1,
      options: {
        ...DEFAULT_OPTIONS,
        clean: {
          enabled: false,
          whiten: true,
          darkenInk: true,
        },
      },
      outputDir: null,
    }),
  });
  const restored = loadSettings(storage);
  assert.equal(restored.options.clean.protectFigures, true);
  assert.equal(sanitizeCleanOptions({}).protectFigures, true);
  assert.equal(sanitizeCleanOptions({ protectFigures: "no" }).protectFigures, true);
  assert.equal(sanitizeCleanOptions({ protectFigures: 0 }).protectFigures, true);
  assert.equal(sanitizeCleanOptions({ protectFigures: false }).protectFigures, false);
});

function createFakeDom() {
  const nodes = new Map();
  const makeNode = () => ({
    checked: false,
    value: "",
    disabled: false,
    textContent: "",
    classes: new Set(),
    classList: {
      toggle(name, force) {
        if (force) this.owner.classes.add(name);
        else this.owner.classes.delete(name);
      },
      owner: null,
    },
  });
  for (const field of CLEAN_OPTION_FIELDS) {
    for (const id of [field.domId, field.outputId, field.rowId]) {
      if (!id || nodes.has(id)) continue;
      const node = makeNode();
      node.classList.owner = node;
      nodes.set(id, node);
    }
  }
  return { nodes, getElement: (id) => nodes.get(id) ?? null };
}

test("clean option schema is the single list of fields and DOM bindings", () => {
  assert.deepEqual(
    CLEAN_OPTION_FIELDS.map((field) => field.key).sort(),
    Object.keys(DEFAULT_CLEAN_OPTIONS).sort()
  );
  const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
  const html = readFileSync(join(distDir, "index.html"), "utf8");
  for (const field of CLEAN_OPTION_FIELDS) {
    assert.ok(field.kind === "boolean" || field.kind === "enum" || field.kind === "number");
    assert.ok(field.domId && html.includes(`id="${field.domId}"`), field.domId);
    if (field.outputId) assert.ok(html.includes(`id="${field.outputId}"`), field.outputId);
    if (field.rowId) assert.ok(html.includes(`id="${field.rowId}"`), field.rowId);
  }
});

test("applyCleanOptionsToDom and readCleanOptionsFromDom derive from the schema", () => {
  const dom = createFakeDom();
  applyCleanOptionsToDom(DEFAULT_CLEAN_OPTIONS, dom.getElement);
  for (const field of CLEAN_OPTION_FIELDS) {
    const node = dom.nodes.get(field.domId);
    if (field.kind === "boolean") {
      assert.equal(node.checked, field.default, field.key);
    } else {
      assert.equal(node.value, String(field.default), field.key);
    }
  }
  assert.equal(dom.nodes.get("opt-clean-protect-figures").checked, true);
  assert.equal(dom.nodes.get("opt-clean-ink-strength").disabled, true);
  assert.equal(dom.nodes.get("ink-strength-row").classes.has("disabled"), true);
  assert.equal(dom.nodes.get("opt-clean-protect-figures").disabled, true);
  assert.equal(dom.nodes.get("val-clean-whiten-strength").textContent, "0.50");
  assert.equal(dom.nodes.get("val-clean-dewarp-depth").textContent, "2.0");

  const custom = {
    ...DEFAULT_CLEAN_OPTIONS,
    enabled: true,
    marginMode: "a4",
    whiten: true,
    whitenStrength: 0.75,
    darkenInk: true,
    inkStrength: 0.35,
    enhanceText: true,
    enhanceStrength: 0.6,
    superRes: true,
    protectFigures: false,
    despeckle: true,
    cleanMode: "mono",
    cleanDpi: 200,
    dewarp: true,
    dewarpDepth: 3.5,
  };
  applyCleanOptionsToDom(custom, dom.getElement);
  assert.equal(dom.nodes.get("opt-clean-ink-strength").disabled, false);
  assert.equal(dom.nodes.get("enhance-strength-row").classes.has("disabled"), false);
  assert.equal(dom.nodes.get("opt-clean-protect-figures").disabled, false);
  assert.equal(dom.nodes.get("opt-clean-protect-figures").checked, false);
  assert.equal(dom.nodes.get("val-clean-ink-strength").textContent, "0.35");
  assert.deepEqual(readCleanOptionsFromDom(dom.getElement), custom);
});

test("readCleanOptionsFromDom tolerates missing controls and clamps values", () => {
  const dom = createFakeDom();
  for (const node of dom.nodes.values()) {
    if (typeof node.value === "string") node.value = "";
    node.checked = false;
  }
  dom.nodes.get("opt-clean-protect-figures").checked = false;
  const read = readCleanOptionsFromDom((id) => dom.nodes.get(id) ?? null);
  assert.equal(read.protectFigures, false);
  assert.deepEqual(readCleanOptionsFromDom(() => null), DEFAULT_CLEAN_OPTIONS);
});

test("isCleanOptionsModified compares numeric fields with 1e-6 tolerance", () => {
  assert.equal(isCleanOptionsModified(DEFAULT_CLEAN_OPTIONS), false);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, cleanDpi: 300.0000005 }), false);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, cleanDpi: 300.001 }), true);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, cleanMode: "mono" }), true);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, protectFigures: false }), true);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, superRes: true }), true);
  assert.equal(isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, enabled: true }), true);
});

test("cleanOptionsToCliArgs emits every schema-defined flag only when non-default", () => {
  assert.deepEqual(cleanOptionsToCliArgs(DEFAULT_CLEAN_OPTIONS), []);
  for (const field of CLEAN_OPTION_FIELDS) {
    if (!field.cliFlag && !field.cliFalseFlag) continue;
    if (field.kind === "boolean") {
      const toggled = { ...DEFAULT_CLEAN_OPTIONS, [field.key]: !field.default };
      const expected = field.cliFalseFlag && field.default === true
        ? [field.cliFalseFlag]
        : [field.cliFlag];
      assert.deepEqual(cleanOptionsToCliArgs(toggled), expected, field.key);
    } else if (field.kind === "enum") {
      const changed = field.values.find((value) => value !== field.default);
      const toggled = { ...DEFAULT_CLEAN_OPTIONS, [field.key]: changed };
      assert.deepEqual(cleanOptionsToCliArgs(toggled), [field.cliFlag, changed], field.key);
    } else {
      const toggled = { ...DEFAULT_CLEAN_OPTIONS, [field.key]: field.min };
      assert.deepEqual(
        cleanOptionsToCliArgs(toggled),
        [field.cliFlag, String(field.min)],
        field.key
      );
    }
  }
});


test("migrates legacy clean.speculativeBackground into guiPreferences and keeps new field authoritative", () => {
  const storage = createMemoryStorage({
    [SETTINGS_STORAGE_KEY]: JSON.stringify({
      version: 1,
      options: {
        ...DEFAULT_OPTIONS,
        clean: { enabled: true, whiten: true, speculativeBackground: false },
      },
      outputDir: null,
    }),
  });
  const restored = loadSettings(storage);
  assert.equal(restored.options.clean.enabled, true);
  assert.equal(restored.options.clean.whiten, true);
  assert.equal("speculativeBackground" in restored.options.clean, false);
  assert.equal(restored.guiPreferences.speculativeBackground, false);

  const both = sanitizeSettings({
    options: { clean: { speculativeBackground: false } },
    guiPreferences: { speculativeBackground: true },
  });
  assert.equal("speculativeBackground" in both.options.clean, false);
  assert.equal(both.guiPreferences.speculativeBackground, true);

  const saved = saveSettings(
    {
      options: { ...DEFAULT_OPTIONS, clean: { ...DEFAULT_CLEAN_OPTIONS, whiten: true } },
      outputDir: null,
      guiPreferences: { speculativeBackground: false },
    },
    storage
  );
  assert.equal(saved, true);
  const savedJson = JSON.parse(storage.getItem(SETTINGS_STORAGE_KEY));
  assert.equal("speculativeBackground" in savedJson.options.clean, false);
  assert.equal(savedJson.guiPreferences.speculativeBackground, false);
});
