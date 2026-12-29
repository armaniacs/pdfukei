import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { CLEAN_OPTION_FIELDS } from "../dist/settings.js";

// PBI 13 parity pin: the clean-option DOM wiring driven by CLEAN_OPTION_FIELDS
// must stay identical to the previous hand-written wiring — same elements, same
// event types, one shared change handler, range sliders via bindCleanRangeSlider,
// and the GUI-only speculativeBackground left hand-bound. The real
// registerCleanOptionEvents + bindCleanRangeSlider are extracted from app.js and
// run against a mock DOM, so the pin holds before and after the schema-driven
// rewrite without app.js exporting anything.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const html = readFileSync(join(distDir, "index.html"), "utf8");

// Schema-external clean controls that must stay hand-bound (never generated).
const MANUAL_CLEAN_IDS = [
  "opt-clean-speculative-background",
  "opt-clean-page-disable",
  "opt-clean-page-mode",
];

/** Extract a function declaration by matching braces (same approach as simplification_contract). */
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

function bindingKey(domId) {
  return domId.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
}

/** Event type the wiring must use for a schema field. */
function expectedEventType(field) {
  // Range sliders (number + outputId) keep their "input" registration through
  // bindCleanRangeSlider; every other field gets the shared change handler.
  return field.kind === "number" && field.outputId ? "input" : "change";
}

function createMockEnv(extraFields = []) {
  const log = [];
  const schedulerCalls = [];
  const elements = new Map();
  const listeners = new Map();
  const makeElement = (id, tag) => {
    const node = {
      id,
      tag,
      checked: false,
      value: "",
      disabled: false,
      textContent: "",
      addEventListener(type, handler) {
        if (!listeners.has(node)) listeners.set(node, []);
        listeners.get(node).push({ type, handler });
      },
    };
    elements.set(id, node);
    return node;
  };

  const allFields = [...CLEAN_OPTION_FIELDS, ...extraFields];
  const schemaEls = new Map();
  for (const field of allFields) {
    schemaEls.set(field.domId, makeElement(field.domId, field.kind === "enum" ? "select" : "input"));
    if (field.outputId) makeElement(field.outputId, "output");
  }
  for (const id of MANUAL_CLEAN_IDS) makeElement(id, "input");
  const provisionEl = makeElement("btn-provision-super-res", "button");
  const resetEl = makeElement("btn-reset-clean", "button");

  // el mirrors the legacy hand-written bindings; the schema-driven rewrite
  // ignores those keys and looks elements up via document instead. Both paths
  // resolve to the same mock nodes, so the pin is agnostic to the source.
  const el = {};
  for (const field of allFields) {
    el[bindingKey(field.domId)] = schemaEls.get(field.domId);
    if (field.outputId) el[bindingKey(field.outputId)] = elements.get(field.outputId);
  }
  el.optCleanSpeculativeBackground = elements.get("opt-clean-speculative-background");
  el.btnProvisionSuperRes = provisionEl;
  el.btnResetClean = resetEl;

  const defaults = Object.fromEntries(allFields.map((field) => [field.key, field.default]));
  const state = {
    options: { clean: { ...defaults } },
    guiPreferences: { speculativeBackground: true },
    cleanControls: null,
  };

  const deps = {
    document: { getElementById: (id) => elements.get(id) ?? null },
    el,
    state,
    readCleanOptionsFromDom: () => {
      log.push("read");
      return state.options.clean;
    },
    applyCleanOptionsToDom: () => log.push("apply"),
    ensureComparisonPreviewForCleanEdit: () => log.push("compare"),
    syncOptionLabels: () => log.push("sync"),
    persistSettings: () => log.push("persist"),
    scheduleReinspect: () => log.push("reinspect"),
    speculativeScheduler: { setEnabled: (enabled) => schedulerCalls.push(enabled) },
    provisionSuperResModel: () => log.push("provision"),
    DEFAULT_CLEAN_OPTIONS: defaults,
    createCleanState: () => ({ fresh: true }),
    CLEAN_OPTION_FIELDS: allFields,
  };
  return {
    log,
    schedulerCalls,
    elements,
    listeners,
    schemaEls,
    state,
    deps,
    provisionEl,
    resetEl,
  };
}

function loadRegisterCleanOptionEvents(deps) {
  const slider = extractFunction(appJs, "bindCleanRangeSlider");
  const register = extractFunction(appJs, "registerCleanOptionEvents");
  const factory = new Function(
    "document",
    "el",
    "state",
    "readCleanOptionsFromDom",
    "applyCleanOptionsToDom",
    "ensureComparisonPreviewForCleanEdit",
    "syncOptionLabels",
    "persistSettings",
    "scheduleReinspect",
    "speculativeScheduler",
    "provisionSuperResModel",
    "DEFAULT_CLEAN_OPTIONS",
    "createCleanState",
    "CLEAN_OPTION_FIELDS",
    `${slider}\n${register}\nreturn registerCleanOptionEvents;`
  );
  return factory(
    deps.document,
    deps.el,
    deps.state,
    deps.readCleanOptionsFromDom,
    deps.applyCleanOptionsToDom,
    deps.ensureComparisonPreviewForCleanEdit,
    deps.syncOptionLabels,
    deps.persistSettings,
    deps.scheduleReinspect,
    deps.speculativeScheduler,
    deps.provisionSuperResModel,
    deps.DEFAULT_CLEAN_OPTIONS,
    deps.createCleanState,
    deps.CLEAN_OPTION_FIELDS
  );
}

function typesFor(listeners, node) {
  return (listeners.get(node) ?? []).map((entry) => entry.type);
}

test("clean wiring set matches CLEAN_OPTION_FIELDS exactly (parity pin)", () => {
  const env = createMockEnv();
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();

  const changeHandlers = new Set();
  for (const field of CLEAN_OPTION_FIELDS) {
    const node = env.schemaEls.get(field.domId);
    const entries = env.listeners.get(node) ?? [];
    assert.equal(entries.length, 1, `${field.domId} must have exactly one listener`);
    assert.equal(entries[0].type, expectedEventType(field), `${field.domId} event type`);
    if (entries[0].type === "change") changeHandlers.add(entries[0].handler);
    assert.deepEqual(
      typesFor(env.listeners, node),
      [expectedEventType(field)],
      `${field.domId} must not gain extra listeners`
    );
  }
  assert.equal(
    changeHandlers.size,
    1,
    "every change registration must share one onCleanOptionChange handler"
  );

  // No schema-external element may join the generated wiring, and every
  // schema element must be wired: the binding set is exactly schema domIds
  // plus the three hand-bound controls.
  const wiredIds = [...env.listeners.keys()].map((node) => node.id).sort();
  const expectedIds = [
    ...CLEAN_OPTION_FIELDS.map((field) => field.domId),
    "opt-clean-speculative-background",
    "btn-provision-super-res",
    "btn-reset-clean",
  ].sort();
  assert.deepEqual(wiredIds, expectedIds);
});

test("shared clean change handler runs the pinned effect sequence", () => {
  const env = createMockEnv();
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();
  const node = env.schemaEls.get("opt-clean-enabled");
  env.log.length = 0;
  env.listeners.get(node)[0].handler();
  assert.deepEqual(env.log, ["read", "apply", "compare", "sync", "persist", "reinspect"]);
});

test("range sliders stay input-driven with schema-driven output text", () => {
  const env = createMockEnv();
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();
  const sliderFields = CLEAN_OPTION_FIELDS.filter(
    (field) => field.kind === "number" && field.outputId
  );
  assert.ok(sliderFields.length >= 4, "whiten/ink/enhance/dewarp sliders must stay wired");
  for (const field of sliderFields) {
    const node = env.schemaEls.get(field.domId);
    assert.deepEqual(typesFor(env.listeners, node), ["input"], `${field.domId} event type`);
    env.log.length = 0;
    env.listeners.get(node)[0].handler();
    assert.deepEqual(env.log, ["read", "compare", "persist", "reinspect"]);
    const output = env.deps.document.getElementById(field.outputId);
    assert.equal(
      output.textContent,
      Number(env.state.options.clean[field.key]).toFixed(field.outputDecimals ?? 2),
      `${field.outputId} must show the value with schema decimals`
    );
  }
});

test("speculativeBackground keeps its own hand-bound change handler", () => {
  const env = createMockEnv();
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();
  const node = env.elements.get("opt-clean-speculative-background");
  const entries = env.listeners.get(node) ?? [];
  assert.deepEqual(
    entries.map((entry) => entry.type),
    ["change"]
  );
  const sharedNode = env.schemaEls.get("opt-clean-enabled");
  assert.notEqual(
    entries[0].handler,
    env.listeners.get(sharedNode)[0].handler,
    "speculativeBackground must not receive the shared clean-options handler"
  );
  env.log.length = 0;
  node.checked = false;
  entries[0].handler();
  assert.deepEqual(env.log, ["persist"]);
  assert.equal(env.state.guiPreferences.speculativeBackground, false);
  assert.deepEqual(env.schedulerCalls, [false]);
  node.checked = true;
  entries[0].handler();
  assert.deepEqual(env.schedulerCalls, [false, true]);
});

test("reset and provision buttons keep their click handlers", () => {
  const env = createMockEnv();
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();
  assert.deepEqual(typesFor(env.listeners, env.resetEl), ["click"]);
  assert.deepEqual(typesFor(env.listeners, env.provisionEl), ["click"]);
  env.log.length = 0;
  env.listeners.get(env.resetEl)[0].handler();
  assert.deepEqual(env.log, ["apply", "compare", "persist", "reinspect"]);
  assert.deepEqual(env.state.options.clean, { ...env.deps.DEFAULT_CLEAN_OPTIONS });
  assert.deepEqual(env.state.cleanControls, { fresh: true });
  env.log.length = 0;
  env.listeners.get(env.provisionEl)[0].handler();
  assert.deepEqual(env.log, ["provision"]);
});

test("every schema domId/outputId exists in index.html", () => {
  for (const field of CLEAN_OPTION_FIELDS) {
    assert.match(html, new RegExp(`id="${field.domId}"`), `${field.domId} missing in index.html`);
    if (field.outputId) {
      assert.match(
        html,
        new RegExp(`id="${field.outputId}"`),
        `${field.outputId} missing in index.html`
      );
    }
  }
});

test("GUI-only clean controls stay outside the generated schema", () => {
  const schemaIds = new Set(
    CLEAN_OPTION_FIELDS.flatMap((field) => [field.domId, field.outputId, field.rowId].filter(Boolean))
  );
  for (const id of MANUAL_CLEAN_IDS) {
    assert.equal(schemaIds.has(id), false, `${id} must not join CLEAN_OPTION_FIELDS`);
    assert.match(html, new RegExp(`id="${id}"`), `${id} missing in index.html`);
  }
  assert.equal(
    CLEAN_OPTION_FIELDS.some((field) => field.domId === "opt-clean-speculative-background"),
    false,
    "speculativeBackground is a GUI preference, not a clean-option schema field"
  );
});

test("a new schema-only clean option binds itself without app.js changes", () => {
  // Simulate adding one boolean field plus its index.html element: schema 1
  // line + DOM 1 element, zero app.js edits. The hand-written wiring could not
  // provide this (this test is red against the pre-PBI-13 code by design).
  const futureField = {
    key: "futureOption",
    kind: "boolean",
    default: false,
    domId: "opt-clean-future",
  };
  const env = createMockEnv([futureField]);
  const register = loadRegisterCleanOptionEvents(env.deps);
  register();
  const node = env.schemaEls.get("opt-clean-future");
  assert.deepEqual(
    typesFor(env.listeners, node),
    ["change"],
    "schema-only field must get its change wiring from the generated path"
  );
  const enabledNode = env.schemaEls.get("opt-clean-enabled");
  assert.equal(
    env.listeners.get(node)[0].handler,
    env.listeners.get(enabledNode)[0].handler,
    "schema-only field must share the common onCleanOptionChange handler"
  );
});
