import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { createBatchController } from "../dist/batch_controller.js";
import {
  collectLogOverflow,
  LOG_DOM_MAX_LINES,
} from "../dist/log_overflow.js";
import { DEFAULT_AI_METADATA_SETTINGS } from "../dist/ai_metadata.js";
import { createCleanState } from "../dist/clean_controls.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");

function makeState(overrides = {}) {
  return {
    queue: [],
    options: structuredClone(DEFAULT_OPTIONS),
    outputDir: "/tmp/out",
    allowOverwrite: false,
    busy: false,
    cleanControls: createCleanState(),
    aiSettings: structuredClone(DEFAULT_AI_METADATA_SETTINGS),
    renameDecisions: {},
    textDecisions: {},
    ...overrides,
  };
}

// Minimal backend result fixture for the routing tests below. It keeps only
// the fields the batch controller needs to route logs and update queue
// status: inputPath (queue match), fileName + ok + error ([完了]/[失敗]
// headers), logs (page lines), and pageActions (the coloring source the
// backend always serializes, batch.rs FileProcessResult.page_actions — an
// empty array for failed files — so kinds follow the structured actions).
// Display-wording-only fields (page counts, output path, run totals) are
// omitted; the full display wording is pinned in batch_controller.test.mjs,
// which exercises the real wording end to end.
const batchResult = () => ({
  results: [
    {
      inputPath: "/tmp/a.pdf",
      fileName: "a.pdf",
      ok: true,
      error: null,
      logs: ["SPLIT P.1", "keep P.2"],
      pageActions: [{ pageNumber: 1, action: "split", logIndex: 0 }],
    },
    {
      inputPath: "/tmp/b.pdf",
      fileName: "b.pdf",
      ok: false,
      error: "入力ファイルを読み込めませんでした",
      logs: [],
      pageActions: [],
    },
  ],
});

function makeBatchState() {
  const state = makeState();
  state.queue = [
    { path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" },
    { path: "/tmp/b.pdf", name: "b.pdf", overrides: {}, status: "queued" },
  ];
  return state;
}

const progressStub = (finished = []) => ({
  begin: () => {},
  finish: (res) => finished.push(res),
  error: () => {},
  stopTicker: () => {},
});

/**
 * Extract the source text of a top-level `function NAME(...)` declaration in
 * app.js. app.js touches `document`/`el` and cannot be imported in Node, so
 * structural assertions parse the source text instead. The body runs from
 * the declaration to the first closing brace at indentation 0 (`\n}`), which
 * under the repo's formatting is the end of a zero-indented top-level
 * function; nested braces are indented and never match. Scoping at the
 * function boundary keeps a call inside another function from satisfying an
 * assertion about this one (a global occurrence count cannot). Returns null
 * on any parse failure so callers can fail the test with assert.ok instead
 * of passing silently.
 */
function extractFunctionBody(source, name) {
  const start = source.indexOf(`function ${name}(`);
  if (start === -1) return null;
  const end = source.indexOf("\n}", start);
  if (end === -1) return null;
  return source.slice(start, end + 2);
}

test("LOG_DOM_MAX_LINES is a named integer cap within the agreed 1,000-2,000 range", () => {
  assert.equal(Number.isInteger(LOG_DOM_MAX_LINES), true);
  assert.ok(LOG_DOM_MAX_LINES >= 1000 && LOG_DOM_MAX_LINES <= 2000);
});

test("collectLogOverflow returns no children at or below the cap", () => {
  const children = [{ id: 1 }, { id: 2 }, { id: 3 }];
  assert.deepEqual(collectLogOverflow(children, 3), []);
  assert.deepEqual(collectLogOverflow(children, 10), []);
  assert.deepEqual(collectLogOverflow([], 1), []);
});

test("collectLogOverflow returns exactly the oldest children past the cap", () => {
  const children = [{ id: 1 }, { id: 2 }, { id: 3 }, { id: 4 }, { id: 5 }];
  // One past the cap: only the oldest line is dropped.
  assert.deepEqual(collectLogOverflow(children, 4), [{ id: 1 }]);
  // Well past the cap: oldest lines first, in order.
  const over = [{ id: 1 }, { id: 2 }, { id: 3 }, { id: 4 }, { id: 5 }, { id: 6 }, { id: 7 }];
  assert.deepEqual(collectLogOverflow(over, 5), [{ id: 1 }, { id: 2 }]);
  // The input array is never mutated.
  assert.equal(over.length, 7);
});

test("collectLogOverflow handles a zero cap and defensive inputs", () => {
  const children = [{ id: 1 }, { id: 2 }];
  assert.deepEqual(collectLogOverflow(children, 0), children);
  assert.deepEqual(collectLogOverflow(children, -3), children);
  assert.deepEqual(collectLogOverflow(children, Number.NaN), children);
  assert.deepEqual(collectLogOverflow(null, 5), []);
  assert.deepEqual(collectLogOverflow(undefined, 5), []);
});

test("collectLogOverflow accepts array-likes such as a live HTMLCollection", () => {
  const arrayLike = { 0: "first", 1: "second", 2: "third", length: 3 };
  assert.deepEqual(collectLogOverflow(arrayLike, 1), ["first", "second"]);
  assert.deepEqual(collectLogOverflow(arrayLike, 3), []);
});

test("simulated appendLog keeps the DOM at the cap and preserves the most recent lines", () => {
  // Mirrors the app.js append path: append one line, then trim from the front.
  const log = { children: [] };
  const append = (line) => {
    log.children.push(line);
    for (const node of collectLogOverflow(log.children, LOG_DOM_MAX_LINES)) {
      log.children.splice(log.children.indexOf(node), 1);
    }
  };
  const total = LOG_DOM_MAX_LINES + 25;
  for (let i = 0; i < total; i += 1) {
    append({ id: i });
  }
  assert.equal(log.children.length, LOG_DOM_MAX_LINES);
  assert.equal(log.children[0].id, total - LOG_DOM_MAX_LINES);
  assert.equal(log.children[log.children.length - 1].id, total - 1);
});

test("batch controller routes result logs through the bulk append callback exactly once", async () => {
  const state = makeBatchState();
  const startLogs = [];
  const bulkCalls = [];
  const finished = [];
  const controller = createBatchController({
    state,
    invoke: async () => batchResult(),
    appendLog: (text, kind) => startLogs.push({ text, kind }),
    appendLogEntries: (entries) => bulkCalls.push(entries),
    renderQueue: () => {},
    progress: progressStub(finished),
  });

  await controller.runBatchSplit();

  // Routing contract: one bulk append covering every result line, in the
  // original order, with the right kind per line. The exact display wording
  // of the [完了]/[失敗] headers is generated by batch_controller.js and
  // pinned in batch_controller.test.mjs, so only an identifying prefix of
  // that wording is asserted here. Page lines pass through the fixture text
  // unchanged and stay pinned as-is.
  assert.equal(bulkCalls.length, 1);
  assert.equal(
    bulkCalls[0].length,
    4,
    "one bulk entry per display line, in the original order"
  );
  assert.ok(
    bulkCalls[0][0].text.startsWith("[完了] a.pdf") &&
      bulkCalls[0][0].kind === "heading",
    `first bulk entry must be the a.pdf completion heading, got: ${JSON.stringify(bulkCalls[0][0])}`
  );
  assert.deepEqual(bulkCalls[0][1], { text: "  SPLIT P.1", kind: "split" });
  assert.deepEqual(bulkCalls[0][2], { text: "  keep P.2", kind: "keep" });
  assert.ok(
    bulkCalls[0][3].text.startsWith("[失敗] b.pdf") &&
      bulkCalls[0][3].kind === "error",
    `last bulk entry must be the b.pdf failure line, got: ${JSON.stringify(bulkCalls[0][3])}`
  );
  // The start banner still goes through the single-line path.
  assert.deepEqual(startLogs, [{ text: "=== 一括分割開始 (2 ファイル) ===", kind: "heading" }]);
  // Queue status updates and completion behavior are preserved.
  assert.equal(state.queue[0].status, "done");
  assert.equal(state.queue[1].status, "error");
  assert.equal(state.busy, false);
  assert.equal(finished.length, 1);
});

test("batch controller falls back to per-line appendLog when no bulk callback is injected", async () => {
  const state = makeBatchState();
  const logs = [];
  const controller = createBatchController({
    state,
    invoke: async () => batchResult(),
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress: progressStub(),
  });

  await controller.runBatchSplit();

  // Legacy fallback routing: the banner and every result line reach appendLog
  // one call per line, in the original order, with the right kind. Header
  // display wording is pinned in batch_controller.test.mjs, so only an
  // identifying prefix of it is asserted here. Page lines pass through the
  // fixture text unchanged and stay pinned as-is.
  assert.equal(
    logs.length,
    5,
    "banner + one appendLog call per display line, nothing else"
  );
  assert.ok(
    logs[0].text.startsWith("=== 一括分割開始") && logs[0].kind === "heading",
    `first log must be the start banner heading, got: ${JSON.stringify(logs[0])}`
  );
  assert.ok(
    logs[1].text.startsWith("[完了] a.pdf") && logs[1].kind === "heading",
    `second log must be the a.pdf completion heading, got: ${JSON.stringify(logs[1])}`
  );
  assert.deepEqual(logs[2], { text: "  SPLIT P.1", kind: "split" });
  assert.deepEqual(logs[3], { text: "  keep P.2", kind: "keep" });
  assert.ok(
    logs[4].text.startsWith("[失敗] b.pdf") && logs[4].kind === "error",
    `last log must be the b.pdf failure line, got: ${JSON.stringify(logs[4])}`
  );
});

test("app.js wires the shared cap into both append paths and trims inside each append body", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");

  const importBlock = appJs.match(/import \{[^}]*\} from "\.\/log_overflow\.js"/);
  assert.ok(importBlock, "app.js must import log cap helpers from log_overflow.js");
  assert.match(importBlock[0], /\bcollectLogOverflow\b/);
  assert.match(importBlock[0], /\bLOG_DOM_MAX_LINES\b/);

  assert.match(appJs, /function appendLogEntries\(entries\) \{/);
  assert.match(appJs, /document\.createDocumentFragment\(\)/);

  // The cap must be applied on each append path itself: parse each function
  // body at its top-level function boundary and require the trimLogOverflow()
  // call there. A global occurrence count would survive deleting the call
  // from appendLog (the helper definition and the bulk path keep matching),
  // which is exactly the unbounded-DOM regression this closes.
  const appendLogBody = extractFunctionBody(appJs, "appendLog");
  assert.ok(appendLogBody, "appendLog must exist as a top-level function in app.js");
  assert.match(
    appendLogBody,
    /\btrimLogOverflow\(\)/,
    "appendLog must call trimLogOverflow() inside its own body to keep the log DOM bounded"
  );
  const appendLogEntriesBody = extractFunctionBody(appJs, "appendLogEntries");
  assert.ok(appendLogEntriesBody, "appendLogEntries must exist as a top-level function in app.js");
  assert.match(
    appendLogEntriesBody,
    /\btrimLogOverflow\(\)/,
    "appendLogEntries must call trimLogOverflow() inside its own body to keep the log DOM bounded"
  );

  // batch_controller.js stays DOM-free; the cap judgment is pure.
  assert.doesNotMatch(batchJs, /\bdocument\b/);
});

test("log cap helpers live only in the neutral log_overflow module", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
  const logOverflowJs = readFileSync(join(distDir, "log_overflow.js"), "utf8");

  // Single import path: batch_controller.js must not define or re-export the
  // cap helpers, so a batch-module rename can never break the app-wide log
  // cap (an import resolution failure there would otherwise take down app
  // startup).
  assert.doesNotMatch(batchJs, /\bcollectLogOverflow\b/);
  assert.doesNotMatch(batchJs, /\bLOG_DOM_MAX_LINES\b/);

  // The neutral module stays DOM-free like batch_controller.js.
  assert.doesNotMatch(logOverflowJs, /\bdocument\b/);

  // app.js no longer pulls the cap helpers through batch_controller.js.
  const batchImport = appJs.match(/import \{[^}]*\} from "\.\/batch_controller\.js"/);
  assert.ok(batchImport, "app.js must still import the batch controller");
  assert.doesNotMatch(batchImport[0], /\bcollectLogOverflow\b/);
  assert.doesNotMatch(batchImport[0], /\bLOG_DOM_MAX_LINES\b/);
});

test("app.js pins exactly one scrollTop update inside each append body", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const scrollTopRe = /scrollTop = el\.logContainer\.scrollHeight/;

  const appendLogBody = extractFunctionBody(appJs, "appendLog");
  assert.ok(appendLogBody, "appendLog must exist as a top-level function in app.js");
  const appendLogEntriesBody = extractFunctionBody(appJs, "appendLogEntries");
  assert.ok(appendLogEntriesBody, "appendLogEntries must exist as a top-level function in app.js");

  // Exactly one scroll-to-bottom update per append path, counted inside the
  // append function bodies. Counting at the function boundary keeps an
  // unrelated function gaining its own scrollTop update from tripping the
  // count, unlike the previous global occurrence count.
  assert.equal(
    (appendLogBody.match(scrollTopRe) || []).length,
    1,
    "appendLog must update scrollTop exactly once inside its own body"
  );
  assert.equal(
    (appendLogEntriesBody.match(scrollTopRe) || []).length,
    1,
    "appendLogEntries must update scrollTop exactly once inside its own body"
  );
});

test("extractFunctionBody returns null on a missing or unterminated function so guards fail loudly", () => {
  // The guards assert.ok on the extracted body, so a null here surfaces as a
  // test failure instead of a silent pass.
  assert.equal(extractFunctionBody("const x = 1;", "appendLog"), null);
  assert.equal(extractFunctionBody("function appendLog( { unterminated", "appendLog"), null);
});
