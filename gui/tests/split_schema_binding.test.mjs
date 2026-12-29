import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_OPTIONS,
  SPLIT_OPTION_FIELDS,
  applySplitOptionsToDom as settingsApplySplitOptionsToDom,
  readSplitOptionsFromDom as settingsReadSplitOptionsFromDom,
} from "../dist/settings.js";

// PBI 2026-12-30-02: the split-option DOM wiring must be driven from
// SPLIT_OPTION_FIELDS (same shape as PBI 2026-12-29-13 / clean_binding). The
// real registerSplitOptionEvents is extracted from app.js and run against a
// mock DOM, so the behavioral parity pin holds before and after the
// schema-driven rewrite without app.js exporting anything.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const html = readFileSync(join(distDir, "index.html"), "utf8");

/** Extract a function declaration by matching braces (same approach as clean_binding). */
function extractFunction(sourceText, name) {
  const start = sourceText.indexOf(`function ${name}(`);
  assert.ok(start >= 0, `missing function ${name}`);
  let depth = 0;
  let parenDepth = 0;
  let bodyStart = -1;
  let quote = null;
  let lineComment = false;
  let blockComment = false;
  for (let i = sourceText.indexOf("(", start); i < sourceText.length; i += 1) {
    const ch = sourceText[i];
    const next = sourceText[i + 1];
    if (lineComment) {
      if (ch === "\n") lineComment = false;
      continue;
    }
    if (blockComment) {
      if (ch === "*" && next === "/") {
        blockComment = false;
        i += 1;
      }
      continue;
    }
    if (quote) {
      if (ch === "\\") {
        i += 1;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === "/" && next === "/") {
      lineComment = true;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      blockComment = true;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      continue;
    }
    if (bodyStart < 0) {
      if (ch === "(") parenDepth += 1;
      if (ch === ")") {
        parenDepth -= 1;
        if (parenDepth === 0) bodyStart = sourceText.indexOf("{", i);
      }
      continue;
    }
    if (ch === "{") depth += 1;
    if (ch === "}") {
      depth -= 1;
      if (depth === 0) return sourceText.slice(start, i + 1);
    }
  }
  throw new Error(`unbalanced function ${name}`);
}

/** Extract `const NAME = Object.freeze({ ... });` as a JS object literal, if present. */
function extractConstObject(sourceText, name) {
  const marker = `const ${name} = `;
  const start = sourceText.indexOf(marker);
  if (start < 0) return undefined;
  const braceStart = sourceText.indexOf("{", start);
  let depth = 0;
  let quote = null;
  for (let i = braceStart; i < sourceText.length; i += 1) {
    const ch = sourceText[i];
    if (quote) {
      if (ch === "\\") i += 1;
      else if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      continue;
    }
    if (ch === "{") depth += 1;
    if (ch === "}") {
      depth -= 1;
      if (depth === 0) {
        // The literal may be wrapped in Object.freeze(...); tokenize as JS and
        // evaluate the object expression only (no closures in the table).
        const literal = sourceText.slice(braceStart, i + 1);
        return new Function(`return (${literal});`)();
      }
    }
  }
  return undefined;
}

function bindingKey(domId) {
  return domId.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
}

function eventTypeFor(field) {
  return field.kind === "number" ? "input" : "change";
}

function createFakeDom() {
  const byId = new Map();
  const radios = new Map();
  const makeNode = (id, extra = {}) => {
    const node = {
      id,
      checked: false,
      value: "",
      disabled: false,
      textContent: "",
      classes: new Set(),
      listeners: [],
      addEventListener(type, handler) {
        node.listeners.push({ type, handler });
      },
      classList: {
        toggle(name, force) {
          if (force) node.classes.add(name);
          else node.classes.delete(name);
        },
      },
      ...extra,
    };
    if (id) byId.set(id, node);
    return node;
  };

  for (const field of SPLIT_OPTION_FIELDS) {
    if (field.radioName) {
      for (const value of field.values) {
        const node = makeNode(null, { name: field.radioName, value });
        radios.set(`${field.radioName}:${value}`, node);
      }
      continue;
    }
    makeNode(field.domId, { tag: field.kind === "enum" ? "select" : "input" });
    if (field.outputId) makeNode(field.outputId, { tag: "output" });
    if (field.rowId) makeNode(field.rowId, { tag: "div" });
  }
  const query = (selector) => {
    let match = selector.match(/^#(.+)$/);
    if (match) return byId.get(match[1]) ?? null;
    match = selector.match(/^input\[name="([^"]+)"\]\[value="([^"]+)"\]$/);
    if (match) return radios.get(`${match[1]}:${match[2]}`) ?? null;
    match = selector.match(/^input\[name="([^"]+)"\]:checked$/);
    if (match) {
      const prefix = `${match[1]}:`;
      for (const [key, node] of radios) {
        if (key.startsWith(prefix) && node.checked) return node;
      }
      return null;
    }
    return null;
  };
  return { byId, radios, query };
}

class FakeHTMLInputElement {}

function createMockEnv(extraFields = []) {
  const dom = createFakeDom();
  const log = [];
  const fields = [...SPLIT_OPTION_FIELDS, ...extraFields];
  // Extra schema fields added by a test also need mock nodes.
  for (const field of extraFields) {
    if (field.domId && !dom.byId.has(field.domId)) {
      const node = {
        id: field.domId,
        checked: false,
        value: "",
        listeners: [],
        addEventListener(type, handler) {
          node.listeners.push({ type, handler });
        },
      };
      dom.byId.set(field.domId, node);
      const selectorNode = node;
      const originalQuery = dom.query;
      dom.query = (selector) => {
        if (selector === `#${field.domId}`) return selectorNode;
        return originalQuery(selector);
      };
    }
  }

  const makeExtra = (id, extra = {}) => {
    const node = {
      id,
      checked: false,
      value: "",
      listeners: [],
      addEventListener(type, handler) {
        node.listeners.push({ type, handler });
      },
      ...extra,
    };
    dom.byId.set(id, node);
    return node;
  };
  const directionGroup = makeExtra("direction-group");
  directionGroup.querySelector = (selector) => dom.query(selector);
  const btnResetOptions = makeExtra("btn-reset-options");
  const optOverwrite = makeExtra("opt-overwrite");
  const btnChooseOutput = makeExtra("btn-choose-output");
  const btnResetOutput = makeExtra("btn-reset-output");

  const el = {
    directionGroup,
    btnResetOptions,
    optOverwrite,
    btnChooseOutput,
    btnResetOutput,
  };
  for (const field of fields) {
    if (field.domId && !field.radioName) el[bindingKey(field.domId)] = dom.byId.get(field.domId);
    if (field.outputId) el[bindingKey(field.outputId)] = dom.byId.get(field.outputId);
    if (field.rowId) el[bindingKey(field.rowId)] = dom.byId.get(field.rowId);
  }

  const state = {
    options: { ...DEFAULT_OPTIONS, clean: { ...DEFAULT_CLEAN_OPTIONS } },
    outputDir: null,
    allowOverwrite: true,
  };

  const deps = {
    document: { getElementById: (id) => dom.byId.get(id) ?? null, querySelector: dom.query },
    el,
    state,
    HTMLInputElement: FakeHTMLInputElement,
    DEFAULT_OPTIONS,
    DEFAULT_CLEAN_OPTIONS,
    SPLIT_OPTION_FIELDS: fields,
    SPLIT_FIELD_COMMIT: extractConstObject(appJs, "SPLIT_FIELD_COMMIT") ?? {},
    SPLIT_OPTION_CHANGE_EVENTS: extractConstObject(appJs, "SPLIT_OPTION_CHANGE_EVENTS") ?? {},
    readSplitOptionsFromDom: () => settingsReadSplitOptionsFromDom(dom.query),
    applyOptionsToDom: () => log.push("applyOptions"),
    persistSettings: () => log.push("persist"),
    scheduleReinspect: () => log.push("reinspect"),
    speculativeScheduler: {
      reschedule: () => log.push("reschedule"),
      cancelForPath: () => log.push("cancelForPath"),
    },
    updateDirectionStatus: () => log.push("direction"),
    renderQueue: () => log.push("renderQueue"),
    selectedItem: () => null,
    selectedPage: () => null,
    updatePreviewControls: () => log.push("previewControls"),
    updateSplitOverlay: () => log.push("overlay"),
    syncOptionLabels: () => log.push("sync"),
    chooseOutputDir: () => log.push("chooseOutput"),
    applyOutputDirToDom: () => log.push("applyOutputDir"),
  };
  return { dom, el, state, deps, log };
}

function loadRegisterSplitOptionEvents(deps) {
  const register = extractFunction(appJs, "registerSplitOptionEvents");
  const factory = new Function(
    "document",
    "el",
    "state",
    "HTMLInputElement",
    "DEFAULT_OPTIONS",
    "DEFAULT_CLEAN_OPTIONS",
    "SPLIT_OPTION_FIELDS",
    "SPLIT_FIELD_COMMIT",
    "SPLIT_OPTION_CHANGE_EVENTS",
    "readSplitOptionsFromDom",
    "applyOptionsToDom",
    "persistSettings",
    "scheduleReinspect",
    "speculativeScheduler",
    "updateDirectionStatus",
    "renderQueue",
    "selectedItem",
    "selectedPage",
    "updatePreviewControls",
    "updateSplitOverlay",
    "syncOptionLabels",
    "chooseOutputDir",
    "applyOutputDirToDom",
    `${register}\nreturn registerSplitOptionEvents;`
  );
  return factory(
    deps.document,
    deps.el,
    deps.state,
    deps.HTMLInputElement,
    deps.DEFAULT_OPTIONS,
    deps.DEFAULT_CLEAN_OPTIONS,
    deps.SPLIT_OPTION_FIELDS,
    deps.SPLIT_FIELD_COMMIT,
    deps.SPLIT_OPTION_CHANGE_EVENTS,
    deps.readSplitOptionsFromDom,
    deps.applyOptionsToDom,
    deps.persistSettings,
    deps.scheduleReinspect,
    deps.speculativeScheduler,
    deps.updateDirectionStatus,
    deps.renderQueue,
    deps.selectedItem,
    deps.selectedPage,
    deps.updatePreviewControls,
    deps.updateSplitOverlay,
    deps.syncOptionLabels,
    deps.chooseOutputDir,
    deps.applyOutputDirToDom
  );
}

function typesFor(node) {
  return node.listeners.map((entry) => entry.type);
}

test("split wiring set matches SPLIT_OPTION_FIELDS exactly (parity pin)", () => {
  const env = createMockEnv();
  const register = loadRegisterSplitOptionEvents(env.deps);
  register();

  for (const field of SPLIT_OPTION_FIELDS) {
    if (field.radioName) continue;
    const node = env.dom.byId.get(field.domId);
    assert.equal(node.listeners.length, 1, `${field.domId} must have exactly one listener`);
    assert.equal(node.listeners[0].type, eventTypeFor(field), `${field.domId} event type`);
    assert.deepEqual(typesFor(node), [eventTypeFor(field)], `${field.domId} extra listeners`);
  }
  assert.deepEqual(
    typesFor(env.el.directionGroup),
    ["change"],
    "direction radio group keeps its change handler"
  );

  const wiredIds = [
    ...SPLIT_OPTION_FIELDS.filter((field) => !field.radioName).map((field) => field.domId),
    "direction-group",
    "btn-reset-options",
    "opt-overwrite",
    "btn-choose-output",
    "btn-reset-output",
  ].sort();
  const actualWired = [...env.dom.byId.values()]
    .filter((node) => node.listeners && node.listeners.length > 0)
    .map((node) => node.id)
    .sort();
  assert.deepEqual(actualWired, wiredIds);
});

test("per-field split change effects keep the pinned commit flags", () => {
  // state key → (dom mutation, expected new state value, expected log sequence)
  // Logs come from commitSplitOptionChange: syncLabels → persist → reschedule →
  // cancelForPath → refreshOverlay → scheduleReinspect (when !reschedule).
  const cases = [
    ["ratio", (n) => (n.value = "1.35"), 1.35, ["sync", "persist", "reinspect"]],
    [
      "overlap",
      (n) => (n.value = "0.04"),
      0.04,
      ["sync", "persist", "reschedule", "overlay"],
    ],
    ["noVisual", (n) => (n.checked = false), true, ["sync", "persist", "reinspect"]],
    [
      "gutterThreshold",
      (n) => (n.value = "25"),
      25,
      ["sync", "persist", "reinspect"],
    ],
    ["dropBlankPages", (n) => (n.checked = false), false, ["persist", "reinspect"]],
    ["pruneDroppedPages", (n) => (n.checked = true), true, ["persist", "reschedule"]],
    ["redactHidden", (n) => (n.checked = true), true, ["persist", "reschedule"]],
    [
      "splitAxis",
      (n) => (n.value = "tb"),
      "tb",
      ["sync", "persist", "cancelForPath", "reinspect"],
    ],
    [
      "verticalOrder",
      (n) => (n.value = "btt"),
      "btt",
      ["sync", "persist", "reschedule", "overlay"],
    ],
  ];
  for (const [key, mutate, expected, expectedLog] of cases) {
    const env = createMockEnv();
    const register = loadRegisterSplitOptionEvents(env.deps);
    register();
    const field = SPLIT_OPTION_FIELDS.find((f) => f.key === key);
    assert.ok(field, `missing schema field ${key}`);
    const node = env.dom.byId.get(field.domId);
    mutate(node);
    env.log.length = 0;
    node.listeners[0].handler();
    assert.equal(env.state.options[key], expected, `${key} state update`);
    assert.deepEqual(env.log, expectedLog, `${key} commit effects`);
  }
});

test("direction radio change keeps its pinned effect sequence", () => {
  const env = createMockEnv();
  const register = loadRegisterSplitOptionEvents(env.deps);
  register();
  const target = Object.assign(new FakeHTMLInputElement(), {
    name: "direction-mode",
    value: "rtl",
  });
  // Mirror the real DOM: the selected radio becomes the checked one before the
  // group change event fires.
  env.dom.radios.get("direction-mode:rtl").checked = true;
  env.log.length = 0;
  env.el.directionGroup.listeners[0].handler({ target });
  assert.equal(env.state.options.directionMode, "rtl");
  assert.deepEqual(env.log, ["persist", "reschedule", "direction", "renderQueue"]);
});

test("reset options keeps its click contract", () => {
  const env = createMockEnv();
  const register = loadRegisterSplitOptionEvents(env.deps);
  register();
  env.state.options.ratio = 1.9;
  env.state.allowOverwrite = true;
  env.log.length = 0;
  env.el.btnResetOptions.listeners[0].handler();
  assert.deepEqual(env.log, ["applyOptions", "persist", "reinspect"]);
  assert.equal(env.state.options.ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(env.state.allowOverwrite, false);
});

// --- PBI 2026-12-30-02 guard: schema-driven wiring + fail-closed checks -----

test("app.js carries no hand-written split control literals and uses the generated functions", () => {
  const ids = SPLIT_OPTION_FIELDS.flatMap((field) =>
    [field.domId, field.outputId, field.rowId, field.radioName].filter(Boolean)
  );
  for (const id of ids) {
    assert.equal(
      appJs.includes(`"${id}"`) || appJs.includes(`'${id}'`) || appJs.includes(`\`${id}\``),
      false,
      `${id} must come from SPLIT_OPTION_FIELDS, not be hand-written in app.js`
    );
  }
  assert.match(appJs, /applySplitOptionsToDom\(state\.options\)/);
  assert.match(appJs, /readSplitOptionsFromDom\(\)/);
  assert.match(appJs, /for \(const field of SPLIT_OPTION_FIELDS\) \{/);
  assert.match(appJs, /document\.getElementById\(field\.domId\)/);
});

test("SPLIT_FIELD_COMMIT covers exactly the non-radio split schema fields", () => {
  const table = extractConstObject(appJs, "SPLIT_FIELD_COMMIT");
  assert.ok(table, "missing SPLIT_FIELD_COMMIT table in app.js");
  assert.deepEqual(
    Object.keys(table).sort(),
    SPLIT_OPTION_FIELDS.filter((field) => !field.radioName)
      .map((field) => field.key)
      .sort(),
    "a new split schema field must come with its per-field commit flags decision"
  );
});

test("every split schema id exists in index.html", () => {
  for (const field of SPLIT_OPTION_FIELDS) {
    for (const id of [field.domId, field.outputId, field.rowId].filter(Boolean)) {
      assert.match(html, new RegExp(`id="${id}"`), `${field.key}: ${id} missing in index.html`);
    }
    if (field.radioName) {
      assert.match(
        html,
        new RegExp(`name="${field.radioName}"`),
        `${field.key}: radio group ${field.radioName} missing in index.html`
      );
    }
  }
});

test("applyOptionsToDom drives the split DOM through the generated schema pass", () => {
  const env = createMockEnv();
  Object.assign(env.state.options, {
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
  });
  const calls = [];
  const apply = new Function(
    "state",
    "applySplitOptionsToDom",
    "applyCleanOptionsToDom",
    "syncOptionLabels",
    `${extractFunction(appJs, "applyOptionsToDom")}\nreturn applyOptionsToDom;`
  )(
    env.state,
    (options) => {
      calls.push("split");
      settingsApplySplitOptionsToDom(options, env.dom.query);
    },
    () => calls.push("clean"),
    () => calls.push("sync")
  );
  apply();
  assert.deepEqual(calls, ["split", "clean", "sync"]);
  assert.equal(env.dom.query('input[name="direction-mode"][value="rtl"]').checked, true);
  assert.equal(env.dom.byId.get("opt-visual").checked, false);
  assert.equal(env.dom.byId.get("opt-drop-blank").checked, false);
  assert.equal(env.dom.byId.get("opt-prune-dropped-pages").checked, true);
  assert.equal(env.dom.byId.get("opt-redact-hidden").checked, true);
  assert.equal(env.dom.byId.get("opt-split-axis").value, "tb");
  assert.equal(env.dom.byId.get("opt-vertical-order").value, "btt");
  assert.equal(env.dom.byId.get("opt-ratio").value, "1.45");
  assert.equal(env.dom.byId.get("opt-overlap").value, "0.025");
  assert.equal(env.dom.byId.get("opt-gutter").value, "24");
  assert.equal(env.dom.byId.get("val-ratio").textContent, "1.45");
  assert.equal(env.dom.byId.get("val-overlap").textContent, "2.5%");
  assert.equal(env.dom.byId.get("val-gutter").textContent, "24.0");
  assert.equal(env.dom.byId.get("opt-gutter").disabled, true);
  assert.equal(env.dom.byId.get("gutter-row").classes.has("disabled"), true);
});

test("syncOptionLabels reflects labels, gutter row and badge from the schema", () => {
  const env = createMockEnv();
  env.el.advancedOptionsBadge = { hidden: false };
  let direction = 0;
  const sync = new Function(
    "state",
    "el",
    "DEFAULT_OPTIONS",
    "applySplitOptionsToDom",
    "updateDirectionStatus",
    `${extractFunction(appJs, "syncOptionLabels")}\nreturn syncOptionLabels;`
  )(
    env.state,
    env.el,
    DEFAULT_OPTIONS,
    (options) => settingsApplySplitOptionsToDom(options, env.dom.query),
    () => {
      direction += 1;
    }
  );
  sync();
  assert.equal(env.dom.byId.get("val-ratio").textContent, "1.20");
  assert.equal(env.dom.byId.get("val-overlap").textContent, "0.0%");
  assert.equal(env.dom.byId.get("val-gutter").textContent, "18.0");
  assert.equal(env.dom.byId.get("opt-gutter").disabled, false);
  assert.equal(env.dom.byId.get("gutter-row").classes.has("disabled"), false);
  assert.equal(env.el.advancedOptionsBadge.hidden, true);
  assert.equal(direction, 1);

  env.state.options.gutterThreshold = 30;
  env.state.options.noVisual = true;
  sync();
  assert.equal(env.dom.byId.get("val-gutter").textContent, "30.0");
  assert.equal(env.dom.byId.get("opt-gutter").disabled, true);
  assert.equal(env.dom.byId.get("gutter-row").classes.has("disabled"), true);
  assert.equal(env.el.advancedOptionsBadge.hidden, false);
  assert.equal(direction, 2);
});

test("a new schema-only split option binds itself without app.js changes", () => {
  const futureField = {
    key: "futureOption",
    kind: "boolean",
    default: false,
    domId: "opt-future",
  };
  const env = createMockEnv([futureField]);
  const register = loadRegisterSplitOptionEvents(env.deps);
  register();
  const node = env.dom.byId.get("opt-future");
  assert.deepEqual(
    node.listeners.map((entry) => entry.type),
    ["change"],
    "a schema-only field must get its change wiring from the generated loop"
  );
});
