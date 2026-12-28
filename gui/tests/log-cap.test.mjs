import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  collectLogOverflow,
  createBatchController,
  LOG_DOM_MAX_LINES,
} from "../dist/batch_controller.js";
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

const batchResult = () => ({
  totalFiles: 2,
  succeeded: 1,
  failed: 1,
  results: [
    {
      inputPath: "/tmp/a.pdf",
      outputPath: "/tmp/out/a_single.pdf",
      fileName: "a.pdf",
      ok: true,
      error: null,
      inputPages: 2,
      outputPages: 3,
      splitCount: 1,
      logs: ["SPLIT P.1", "keep P.2"],
    },
    {
      inputPath: "/tmp/b.pdf",
      outputPath: null,
      fileName: "b.pdf",
      ok: false,
      error: "入力ファイルを読み込めませんでした",
      logs: [],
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

  // One bulk append covering every result line, in the original order.
  assert.equal(bulkCalls.length, 1);
  assert.deepEqual(bulkCalls[0], [
    {
      text: "[完了] a.pdf: 2p -> 3p (1見開き分割) -> /tmp/out/a_single.pdf",
      kind: "heading",
    },
    { text: "  SPLIT P.1", kind: "split" },
    { text: "  keep P.2", kind: "keep" },
    { text: "[失敗] b.pdf: 入力ファイルを読み込めませんでした", kind: "error" },
  ]);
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

  assert.deepEqual(logs, [
    { text: "=== 一括分割開始 (2 ファイル) ===", kind: "heading" },
    {
      text: "[完了] a.pdf: 2p -> 3p (1見開き分割) -> /tmp/out/a_single.pdf",
      kind: "heading",
    },
    { text: "  SPLIT P.1", kind: "split" },
    { text: "  keep P.2", kind: "keep" },
    { text: "[失敗] b.pdf: 入力ファイルを読み込めませんでした", kind: "error" },
  ]);
});

test("app.js wires the shared cap into both append paths with a single bulk scrollTop update", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");

  const importBlock = appJs.match(/import \{[^}]*\} from "\.\/batch_controller\.js"/);
  assert.ok(importBlock, "app.js must import log cap helpers from batch_controller.js");
  assert.match(importBlock[0], /\bcollectLogOverflow\b/);
  assert.match(importBlock[0], /\bLOG_DOM_MAX_LINES\b/);

  assert.match(appJs, /function appendLogEntries\(entries\) \{/);
  assert.match(appJs, /document\.createDocumentFragment\(\)/);
  const scrollTopSites = appJs.match(/scrollTop = el\.logContainer\.scrollHeight/g) || [];
  assert.equal(
    scrollTopSites.length,
    2,
    "single appendLog and the bulk path must each update scrollTop exactly once"
  );

  // batch_controller.js stays DOM-free; the cap judgment is pure.
  assert.doesNotMatch(batchJs, /\bdocument\b/);
});
