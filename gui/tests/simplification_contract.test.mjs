import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contracts and injected-dependency behavior tests for the PBI-08 preview /
// clean-control / settings-handler simplification.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const source = (name) => readFileSync(join(distDir, name), "utf8");
const previewControllerJs = source("preview_controller.js");
const previewLayoutJs = source("preview_layout.js");
const cleanControlsJs = source("clean_controls.js");
const dewarpMeshJs = source("dewarp_mesh.js");
const pageControlsJs = source("page_controls.js");
const appJs = source("app.js");

/** Extract a top-level/local function declaration by matching braces. */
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

test("preview controller consolidates mode plans, invalidation, and direct cache access", () => {
  for (const helper of [
    "function invalidateRequests(",
    "function planAfterPreview(",
    "function planSinglePreview(",
    "function planComparePreview(",
    "function planBeforePreview(",
  ]) {
    assert.ok(previewControllerJs.includes(helper), `preview_controller.js must define ${helper}`);
  }
  assert.doesNotMatch(previewControllerJs, /function cache(Has|Get|Set|Delete|Clear)\(/);
  assert.doesNotMatch(previewControllerJs, /\b(cacheHas|cacheGet|cacheSet|cacheDelete|cacheClear)\(/);
  assert.match(
    previewControllerJs,
    /function resetPreviewState\([\s\S]*?invalidateRequests\(\{ clearAfterState: true \}\)/
  );
  assert.match(
    previewControllerJs,
    /function cancelPendingPreview\(\) \{\s*invalidateRequests\(\);\s*\}/
  );
  assert.doesNotMatch(previewControllerJs, /^\s{4}cleanPreviewSignature\(/m);
  assert.doesNotMatch(previewControllerJs, /^\s{4}afterSlotBaseKey\(/m);
  assert.doesNotMatch(previewControllerJs, /^\s{4}comparisonBaseKey\(/m);
});

test("preview layout extracts finalize/scroll helpers and removes old closure", () => {
  assert.match(previewLayoutJs, /const finalizeLayout = \(\) => \{/);
  assert.match(previewLayoutJs, /const applyScrollPosition = \(\{ centerX, centerY \}\) => \{/);
  assert.doesNotMatch(previewLayoutJs, /scrollToPreservedCenter/);
  assert.ok(
    (previewLayoutJs.match(/finalizeLayout\(\);/g) || []).length >= 5,
    "all early returns and normal ends must call finalizeLayout()"
  );
  assert.ok(
    (previewLayoutJs.match(/applyScrollPosition\(center\);/g) || []).length >= 2,
    "both spread and single-page branches must share applyScrollPosition"
  );
});

test("clean controls shares numeric helpers and removes dead cleanup export", () => {
  assert.match(cleanControlsJs, /function removePageEntry\(state, field, filePath, page\)/);
  assert.doesNotMatch(cleanControlsJs, /function resetCleanControlsForFile/);
  assert.doesNotMatch(cleanControlsJs, /function clamp01\(|function round6\(/);
  assert.match(
    cleanControlsJs,
    /import \{[\s\S]*?\bclamp01\b[\s\S]*?\bround6\b[\s\S]*?\} from "\.\/dewarp_mesh\.js"/
  );
  assert.match(dewarpMeshJs, /export function clamp01\(/);
  assert.match(dewarpMeshJs, /export function round6\(/);
  assert.doesNotMatch(cleanControlsJs, /const map = .*\n\s*if \(map\) \{\s*delete/);
});

test("selectedOutputPageForState has one implementation shared across modules", () => {
  assert.match(cleanControlsJs, /export function selectedOutputPageForState\(state, item, pageInfo\)/);
  assert.match(
    previewControllerJs,
    /import \{[\s\S]*?\bselectedOutputPageForState\b[\s\S]*?\} from "\.\/clean_controls\.js"/
  );
  assert.doesNotMatch(previewControllerJs, /function selectedOutputPageForState\(/);
  assert.match(
    pageControlsJs,
    /import \{[\s\S]*?\bselectedOutputPageForState\b[\s\S]*?\} from "\.\/clean_controls\.js"/
  );
  assert.match(pageControlsJs, /\nexport \{ selectedOutputPageForState \};/);
  assert.doesNotMatch(pageControlsJs, /function selectedOutputPageForState\(/);
});

test("app.js removes thin key wrappers and binds state once", () => {
  assert.match(
    appJs,
    /const cleanPreviewSignatureForPage = cleanPreviewSignatureForState\.bind\(null, state\);/
  );
  assert.match(appJs, /const afterSlotBaseKey = afterSlotBaseKeyForState\.bind\(null, state\);/);
  assert.doesNotMatch(appJs, /function cleanPreviewSignatureForPage\(/);
  assert.doesNotMatch(appJs, /function afterSlotBaseKey\(/);
  assert.match(appJs, /cleanPreviewSignature: cleanPreviewSignatureForPage/);
  assert.match(appJs, /afterSlotBaseKey,/);
});

test("app.js AI handlers share DOM-read/persist helpers", () => {
  assert.match(
    appJs,
    /function persistAiSettingsFromDom\(\) \{\s*readAiSettingsFromDom\(\);\s*persistAiSettings\(\);\s*\}/
  );
  assert.match(
    appJs,
    /function syncAiSettingsFromDom\(\) \{\s*persistAiSettingsFromDom\(\);\s*syncAiVisibility\(\);\s*\}/
  );
  assert.equal(
    (appJs.match(/readAiSettingsFromDom\(\);/g) || []).length,
    1,
    "readAiSettingsFromDom() must only live inside the shared helper"
  );
  for (const handler of ["optOcrModel", "optForceOcr", "optOcrSidecar", "optSuggest", "aiProvider"]) {
    const pattern = new RegExp(`${handler}[^\\n]*\\.addEventListener\\([^\\n]*`);
    assert.match(appJs, pattern, `${handler} handler must be registered`);
  }
  assert.match(appJs, /el\.optForceOcr\.addEventListener\("change", persistAiSettingsFromDom\)/);
  assert.match(appJs, /el\.optOcrSidecar\?\.addEventListener\("change", \(\) => \{\s*persistAiSettingsFromDom\(\);\s*\}\)/);
  assert.match(appJs, /el\.optSuggest\.addEventListener\("change", syncAiSettingsFromDom\)/);
  assert.match(appJs, /el\.aiProvider\.addEventListener\("change", syncAiSettingsFromDom\)/);
  assert.match(appJs, /input\?\.addEventListener\("change", persistAiSettingsFromDom\)/);
});

test("app.js split option handlers share the commit helper", () => {
  assert.match(
    appJs,
    /function commitSplitOptionChange\(\{[\s\S]*?if \(syncLabels\) syncOptionLabels\(\);[\s\S]*?persistSettings\(\);[\s\S]*?if \(reschedule\) speculativeScheduler\.reschedule\(\);[\s\S]*?if \(cancelForPath\) speculativeScheduler\.cancelForPath\(\);[\s\S]*?if \(refreshOverlay\) \{[\s\S]*?updateSplitOverlay\(item, pg\);[\s\S]*?if \(!reschedule\) scheduleReinspect\(\);/
  );
  assert.equal(
    (appJs.match(/commitSplitOptionChange\(/g) || []).length,
    10,
    "helper definition plus all 9 split-option handlers must use commitSplitOptionChange"
  );
  assert.match(appJs, /el\.optDropBlank\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\);/);
  assert.match(
    appJs,
    /el\.optPruneDroppedPages\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ reschedule: true \}\);/
  );
  assert.match(
    appJs,
    /el\.optRedactHidden\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ reschedule: true \}\);/
  );
  assert.match(
    appJs,
    /el\.optSplitAxis\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true, cancelForPath: true \}\);/
  );
  assert.match(
    appJs,
    /el\.optVerticalOrder\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true, reschedule: true, refreshOverlay: true \}\);/
  );
  assert.match(
    appJs,
    /el\.optOverlap\.addEventListener\("input", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true, reschedule: true, refreshOverlay: true \}\);/
  );
  assert.match(appJs, /el\.optVisual\.addEventListener\("change", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true \}\);/);
  assert.match(appJs, /el\.optRatio\.addEventListener\("input", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true \}\);/);
  assert.match(appJs, /el\.optGutter\.addEventListener\("input", \(\) => \{[\s\S]*?commitSplitOptionChange\(\{ syncLabels: true \}\);/);
});

test("AI helper behavior preserves read/persist/sync order and call counts", () => {
  const body = `${extractFunction(appJs, "persistAiSettingsFromDom")}\n${extractFunction(
    appJs,
    "syncAiSettingsFromDom"
  )}`;
  const events = [];
  const { persistAiSettingsFromDom, syncAiSettingsFromDom } = new Function(
    "readAiSettingsFromDom",
    "persistAiSettings",
    "syncAiVisibility",
    `${body}\nreturn { persistAiSettingsFromDom, syncAiSettingsFromDom };`
  )(
    () => events.push("read"),
    () => events.push("persist"),
    () => events.push("syncVisibility")
  );
  persistAiSettingsFromDom();
  assert.deepEqual(events, ["read", "persist"]);
  events.length = 0;
  syncAiSettingsFromDom();
  assert.deepEqual(events, ["read", "persist", "syncVisibility"]);
});

test("split option commit helper preserves ordering and call counts", () => {
  const body = extractFunction(appJs, "commitSplitOptionChange");
  const makeHelper = (events) =>
    new Function(
      "syncOptionLabels",
      "persistSettings",
      "speculativeScheduler",
      "selectedItem",
      "selectedPage",
      "updateSplitOverlay",
      "scheduleReinspect",
      `${body}\nreturn commitSplitOptionChange;`
    )(
      () => events.push("syncLabels"),
      () => events.push("persist"),
      {
        reschedule: () => events.push("reschedule"),
        cancelForPath: () => events.push("cancelForPath"),
      },
      () => {
        events.push("selectedItem");
        return { path: "/tmp/a.pdf" };
      },
      () => {
        events.push("selectedPage");
        return { pageNumber: 1 };
      },
      () => events.push("updateSplitOverlay"),
      () => events.push("scheduleReinspect")
    );
  const run = (options) => {
    const events = [];
    makeHelper(events)(options);
    return events;
  };
  assert.deepEqual(run(), ["persist", "scheduleReinspect"]);
  assert.deepEqual(run({ syncLabels: true }), [
    "syncLabels",
    "persist",
    "scheduleReinspect",
  ]);
  assert.deepEqual(run({ reschedule: true }), ["persist", "reschedule"]);
  assert.deepEqual(run({ syncLabels: true, cancelForPath: true }), [
    "syncLabels",
    "persist",
    "cancelForPath",
    "scheduleReinspect",
  ]);
  assert.deepEqual(run({ syncLabels: true, reschedule: true, refreshOverlay: true }), [
    "syncLabels",
    "persist",
    "reschedule",
    "selectedItem",
    "selectedPage",
    "updateSplitOverlay",
  ]);
});

test("bindCleanRangeSlider derives DOM inputs/outputs from schema with same behavior", () => {
  assert.match(appJs, /function bindCleanRangeSlider\(field\) \{/);
  assert.doesNotMatch(appJs, /bindCleanRangeSlider\(el\.optClean/);
  const body = extractFunction(appJs, "bindCleanRangeSlider");
  const events = [];
  const listeners = {};
  const valueEl = { textContent: "" };
  const inputEl = {
    addEventListener(type, fn) {
      events.push(`bind:${type}`);
      listeners[type] = fn;
    },
  };
  const elements = {
    "opt-clean-dewarp-depth": inputEl,
    "val-clean-dewarp-depth": valueEl,
  };
  const state = { options: { clean: { dewarpDepth: 2.0 } } };
  const bind = new Function(
    "document",
    "state",
    "readCleanOptionsFromDom",
    "ensureComparisonPreviewForCleanEdit",
    "persistSettings",
    "scheduleReinspect",
    `${body}\nreturn bindCleanRangeSlider;`
  )(
    { getElementById: (id) => elements[id] ?? null },
    state,
    () => {
      events.push("read");
      state.options.clean = { ...state.options.clean, dewarpDepth: 2.34 };
      return state.options.clean;
    },
    () => events.push("compare"),
    () => events.push("persist"),
    () => events.push("scheduleReinspect")
  );
  bind({
    key: "dewarpDepth",
    kind: "number",
    domId: "opt-clean-dewarp-depth",
    outputId: "val-clean-dewarp-depth",
    outputDecimals: 1,
  });
  assert.deepEqual(events, ["bind:input"]);
  events.length = 0;
  listeners.input();
  assert.deepEqual(events, ["read", "compare", "persist", "scheduleReinspect"]);
  assert.equal(valueEl.textContent, "2.3");
});
