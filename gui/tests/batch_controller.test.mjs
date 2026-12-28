import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  BATCH_STAGE,
  appendFileLogEntries,
  buildBatchPayload,
  computeProgressPercent,
  createBatchController,
  createProgressController,
  logKindForPageAction,
} from "../dist/batch_controller.js";
import { DEFAULT_AI_METADATA_SETTINGS } from "../dist/ai_metadata.js";
import {
  createCleanState,
  setCleanModePage,
  setPageRotation,
} from "../dist/clean_controls.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";
import { recordRecentError } from "../dist/recent_errors.js";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");

/**
 * Same function-boundary parse as log-cap.test.mjs (kept per-file
 * self-contained, like makeState): app.js touches document/el and cannot be
 * imported in Node, so assertions about app.js wiring parse the source text.
 * The body runs from the declaration to the first closing brace at
 * indentation 0; returns null on any parse failure so callers can fail the
 * test with assert.ok instead of passing silently.
 */
function extractFunctionBody(source, name) {
  const start = source.indexOf(`function ${name}(`);
  if (start === -1) return null;
  const end = source.indexOf("\n}", start);
  if (end === -1) return null;
  return source.slice(start, end + 2);
}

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
    // Production app.js state carries this field for the report dialog
    // (report_dialog.js reads state.recentErrors.slice(-5)).
    recentErrors: [],
    ...overrides,
  };
}

test("buildBatchPayload forwards force, OCR/AI options, and per-file overrides", () => {
  const path = "/tmp/scan.pdf";
  let clean = createCleanState();
  clean = setPageRotation(clean, path, 1, 90);
  clean = setCleanModePage(clean, path, 2, "mono");
  const aiSettings = structuredClone(DEFAULT_AI_METADATA_SETTINGS);
  aiSettings.ocr.enabled = true;
  aiSettings.ocr.sidecar = true;
  aiSettings.ocr.forceOcr = true;
  aiSettings.ai.suggest = true;
  aiSettings.ai.provider = "openai-compat";
  aiSettings.ai.baseUrl = "https://example.invalid/v1";
  aiSettings.ai.model = "test-model";
  aiSettings.ai.applyRename = true;
  const state = makeState({
    queue: [{ path, overrides: { 1: "left" } }],
    allowOverwrite: true,
    cleanControls: clean,
    aiSettings,
    renameDecisions: { [path]: { mode: "approved", name: "renamed" } },
    textDecisions: { [path]: "keep" },
  });

  const payload = buildBatchPayload(state, { sessionKey: "sk-session" });
  assert.deepEqual(payload.files, [path]);
  assert.equal(payload.outputDir, "/tmp/out");
  assert.equal(payload.options, state.options);
  assert.deepEqual(payload.fileOverrides, { [path]: { 1: "left" } });
  assert.deepEqual(payload.cleanFileOverrides[path].rotatePages, { 1: 90 });
  assert.equal(payload.force, true);
  assert.equal(payload.ocr.enabled, undefined);
  assert.equal(payload.ocr.sidecar, true);
  assert.equal(payload.ocr.forceOcr, true);
  assert.equal(payload.ai.provider, "openai-compat");
  assert.equal(payload.ai.aiKeySession, "sk-session");
  assert.deepEqual(payload.ai.renameOverrides, { [path]: "renamed" });
  assert.deepEqual(payload.forceOcrOverrides, { [path]: false });

  const fresh = makeState({
    queue: [{ path, overrides: {} }],
    allowOverwrite: false,
    aiSettings: structuredClone(DEFAULT_AI_METADATA_SETTINGS),
  });
  const defaults = buildBatchPayload(fresh);
  assert.equal(defaults.force, false);
  assert.equal(defaults.ocr, null);
  assert.equal(defaults.ai, null);
  assert.deepEqual(defaults.cleanFileOverrides, {});
});

test("progress percent falls back to file/stage position when percent is absent", () => {
  assert.equal(computeProgressPercent(null), 0);
  assert.equal(computeProgressPercent({ percent: 42.6, totalFiles: 2 }), 43);
  assert.equal(computeProgressPercent({ percent: 150, totalFiles: 2 }), 100);
  assert.equal(computeProgressPercent({ stage: "processing", fileIndex: 2, totalFiles: 4 }), 25);
  assert.equal(computeProgressPercent({ stage: "done", fileIndex: 2, totalFiles: 4 }), 50);
  assert.equal(computeProgressPercent({ stage: "done", fileIndex: 1, totalFiles: 0 }), 0);
});

test("BATCH_STAGE stays frozen; stage vocabulary equality is single-sourced in batch_stage_boundary", () => {
  // The stage vocabulary itself (Rust as_str <-> JS map <-> classification)
  // is guarded once in batch_stage_boundary.test.mjs; duplicating the value
  // list here would create a fourth place to update on every variant
  // addition. Only the freeze guarantee of the shared dist object is checked
  // here.
  assert.equal(Object.isFrozen(BATCH_STAGE), true);
});

test("structured pageActions color result logs without re-parsing display text", () => {
  const entries = [];
  appendFileLogEntries(entries, {
    logs: [
      "Direction: horizontal text",
      "Page    1: KEEP  (ratio=0.67, below threshold)",
      "Page    2: SPLIT (ratio=1.67, gutter detected: min_col_stddev=3.00, page_stddev=40.00)",
      "Page    3: SPLITV(ratio=1.45, visual check skipped)",
      "OCR: 12行を抽出 (モデル=SPLIT-model.onnx, 信頼度しきい値=0.5)",
      "AI提案: report-SPLIT.pdf [書類] (heuristic)",
    ],
    pageActions: [
      { pageNumber: 1, action: "keep", logIndex: 1 },
      { pageNumber: 2, action: "split", logIndex: 2 },
      { pageNumber: 3, action: "split_tb", logIndex: 3 },
    ],
  });
  assert.deepEqual(
    entries.map((entry) => entry.kind),
    ["keep", "keep", "split", "split", "keep", "keep"]
  );
});

test("missing pageActions keeps every line (defensive, no substring re-parsing)", () => {
  // Defensive contract: the Rust backend always serializes pageActions
  // (batch.rs FileProcessResult.page_actions, an empty Vec even for failed
  // files), so a result without the field is malformed input. Every line
  // must keep the default kind; the display wording ("SPLIT") must never be
  // re-parsed.
  const entries = [];
  appendFileLogEntries(entries, {
    logs: ["Page    1: SPLIT (ratio=1.67)", "Page    2: KEEP  (ratio=0.67)"],
  });
  assert.deepEqual(
    entries.map((entry) => entry.kind),
    ["keep", "keep"]
  );
});

test("logKindForPageAction pins the remaining coupling surface: action codes to kinds", () => {
  // After the substring fallback removal the only coloring coupling left is
  // the structured action code from SplitDecision::action_code() (Rust) to
  // the log kind. The CLI display wording (action_label(), e.g. "SPLIT" /
  // "SPLITV") is no longer consulted anywhere in the GUI.
  assert.equal(logKindForPageAction("split"), "split");
  assert.equal(logKindForPageAction("split_tb"), "split");
  assert.equal(logKindForPageAction("keep"), "keep");
  assert.equal(logKindForPageAction("unknown-future-code"), "keep");
  assert.equal(logKindForPageAction(undefined), "keep");
});

test("appendFileLogEntries has no substring fallback left in batch_controller.js", () => {
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
  assert.doesNotMatch(
    batchJs,
    /includes\("SPLIT"\)/,
    'the legacy line.includes("SPLIT") fallback must stay removed; coloring comes only from structured pageActions'
  );
});

test("progress controller manages ticker transitions and UI updates with injected timers", () => {
  const calls = [];
  const ui = {
    setVisible: (v) => calls.push(["visible", v]),
    setBar: (v) => calls.push(["bar", v]),
    setPercent: (v) => calls.push(["percent", v]),
    setLabel: (v) => calls.push(["label", v]),
  };
  let now = 0;
  const intervals = [];
  const controller = createProgressController({
    ui,
    now: () => now,
    setIntervalFn: (fn, ms) => {
      intervals.push({ fn, ms, cancelled: false });
      return intervals.length;
    },
    clearIntervalFn: (id) => {
      intervals[id - 1].cancelled = true;
    },
    formatElapsed: (base, elapsed) => `${base} [${elapsed}s]`,
  });

  controller.begin();
  assert.deepEqual(calls.slice(-4), [
    ["visible", true],
    ["bar", 0],
    ["percent", "0%"],
    ["label", "処理を開始しています…"],
  ]);

  controller.update({ stage: "ocr", message: "OCR中", percent: 30, fileIndex: 1, totalFiles: 2 });
  assert.equal(controller.isTicking(), false);
  assert.deepEqual(calls.slice(-4), [
    ["visible", true],
    ["bar", 30],
    ["percent", "30%"],
    ["label", "OCR中"],
  ]);

  controller.update({ stage: "ai", message: "AI提案", percent: 60 });
  assert.equal(controller.isTicking(), true);
  assert.equal(intervals.length, 1);
  assert.equal(intervals[0].ms, 1000);
  now = 3200;
  intervals[0].fn();
  assert.equal(calls[calls.length - 1][1], "AI提案 [3s]");
  controller.update({ stage: "save", message: "保存", percent: 80 });
  assert.equal(intervals[0].cancelled, true);
  assert.equal(intervals.length, 2);

  controller.finish({ succeeded: 2, failed: 1 });
  assert.equal(controller.isTicking(), false);
  assert.equal(intervals[1].cancelled, true);
  assert.equal(calls[calls.length - 1][1], "完了: 成功 2 / 失敗 1");
  controller.error();
  assert.equal(calls[calls.length - 1][1], "エラーが発生しました");
});

// Legacy per-line fallback path test: createBatchController is built WITHOUT
// an appendLogEntries injection, so batch_controller.js routes every result
// line through the per-line appendLog fallback (appendBatchLogEntries ->
// appendLog, batch_controller.js). Production app.js injects the bulk
// appendLogEntries callback, so this is NOT the production routing path; the
// bulk routing contract is covered in log-cap.test.mjs. (PBI 31 removed the
// substring coloring fallback inside appendFileLogEntries — that is a
// different, now-removed path; this per-line routing fallback stays as the
// defensive no-callback path.) The fixture carries pageActions like the real
// backend, so line kinds come from the structured actions.
test("legacy per-line fallback (no appendLogEntries injected) preserves result ordering, queue status updates, and error handling", async () => {
  const state = makeState();
  const path = "/tmp/a.pdf";
  state.queue = [
    { path, name: "a.pdf", overrides: {}, status: "queued" },
    { path: "/tmp/b.pdf", name: "b.pdf", overrides: {}, status: "queued" },
  ];
  const progressEvents = [];
  const progress = {
    begin: () => progressEvents.push("begin"),
    finish: (res) => progressEvents.push(["finish", res.succeeded, res.failed]),
    error: () => progressEvents.push("error"),
    stopTicker: () => progressEvents.push("stop"),
  };
  const logs = [];
  let renders = 0;
  let beforeRuns = 0;
  let invokeCount = 0;
  const invoke = async (cmd, payload) => {
    invokeCount += 1;
    assert.equal(cmd, "process_batch");
    assert.deepEqual(payload.files, [path, "/tmp/b.pdf"]);
    return {
      totalFiles: 2,
      succeeded: 1,
      failed: 1,
      results: [
        {
          inputPath: path,
          outputPath: "/tmp/out/a_single.pdf",
          fileName: "a.pdf",
          ok: true,
          error: null,
          inputPages: 2,
          outputPages: 3,
          splitCount: 1,
          logs: ["SPLIT P.1", "keep P.2"],
          pageActions: [{ pageNumber: 1, action: "split", logIndex: 0 }],
        },
        {
          inputPath: "/tmp/b.pdf",
          outputPath: null,
          fileName: "b.pdf",
          ok: false,
          error: "入力ファイルを読み込めませんでした",
          logs: [],
          pageActions: [],
        },
      ],
    };
  };
  const controller = createBatchController({
    state,
    invoke,
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {
      renders += 1;
    },
    progress,
    sessionKey: () => "sk-test",
    beforeRun: () => {
      beforeRuns += 1;
    },
  });

  await controller.runBatchSplit();
  assert.equal(invokeCount, 1);
  assert.equal(beforeRuns, 1);
  assert.equal(state.busy, false);
  assert.equal(state.queue[0].status, "done");
  assert.equal(state.queue[0].outputPath, "/tmp/out/a_single.pdf");
  assert.equal(state.queue[1].status, "error");
  assert.equal(state.queue[1].error, "入力ファイルを読み込めませんでした");
  assert.equal(renders, 2);
  assert.ok(progressEvents.includes("begin"));
  assert.deepEqual(progressEvents.at(-2), ["finish", 1, 1]);
  assert.equal(progressEvents.at(-1), "stop");
  assert.ok(logs.some((l) => l.text.includes("=== 一括分割開始 (2 ファイル) ===")));
  assert.ok(logs.some((l) => l.text.includes("[完了] a.pdf") && l.kind === "heading"));
  assert.ok(logs.some((l) => l.text.includes("SPLIT P.1") && l.kind === "split"));
  assert.ok(logs.some((l) => l.text.includes("keep P.2") && l.kind === "keep"));
  assert.ok(logs.some((l) => l.text.includes("[失敗] b.pdf") && l.kind === "error"));
});

test("batch controller colors result logs from structured pageActions end to end", async () => {
  const state = makeState();
  const path = "/tmp/a.pdf";
  state.queue = [{ path, name: "a.pdf", overrides: {}, status: "queued" }];
  const logs = [];
  const controller = createBatchController({
    state,
    invoke: async () => ({
      totalFiles: 1,
      succeeded: 1,
      failed: 0,
      results: [
        {
          inputPath: path,
          outputPath: "/tmp/out/a.pdf",
          fileName: "a.pdf",
          ok: true,
          error: null,
          inputPages: 2,
          outputPages: 3,
          splitCount: 1,
          logs: [
            "Direction: horizontal text",
            "Page    1: KEEP  (ratio=0.67)",
            "Page    2: SPLIT (ratio=1.67)",
            "OCR: 8行を抽出 (モデル=SPLIT-model.onnx, 信頼度しきい値=0.5)",
          ],
          pageActions: [
            { pageNumber: 1, action: "keep", logIndex: 1 },
            { pageNumber: 2, action: "split", logIndex: 2 },
          ],
        },
      ],
    }),
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress: {
      begin: () => {},
      finish: () => {},
      error: () => {},
      stopTicker: () => {},
    },
  });
  await controller.runBatchSplit();
  // Page lines get their kind from the structured action; the OCR display
  // line contains "SPLIT" incidentally but must not be misclassified.
  assert.ok(
    logs.some(
      (l) => l.text.includes("Page    2: SPLIT") && l.kind === "split"
    )
  );
  assert.ok(
    logs.some(
      (l) => l.text.includes("SPLIT-model.onnx") && l.kind === "keep"
    )
  );
});

test("batch controller reports backend failures and always clears busy state", async () => {
  const state = makeState();
  state.queue = [{ path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" }];
  const events = [];
  const logs = [];
  const controller = createBatchController({
    state,
    invoke: async () => {
      throw new Error("boom");
    },
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress: {
      begin: () => events.push("begin"),
      finish: () => events.push("finish"),
      error: () => events.push("error"),
      stopTicker: () => events.push("stop"),
    },
  });
  await controller.runBatchSplit();
  assert.equal(state.busy, false);
  assert.ok(events.includes("error"));
  assert.ok(logs.some((l) => l.text === "実行エラー: Error: boom" && l.kind === "error"));
});

// --- PBI 22: batch failure lines must reach state.recentErrors on the bulk path ---
//
// The bulk appendLogEntries callback injected by production app.js renders
// batch result lines into the log DOM but skips state.recentErrors entirely,
// so an all-failed batch leaves the report dialog without diagnostic errors
// (report_dialog.js reads state.recentErrors.slice(-5)). app.js cannot be
// imported in Node, so the production wiring is pinned structurally at the
// function boundary, mirroring log-cap.test.mjs's approach; the recording
// behavior itself is covered behaviorally through the real shared recorder in
// the tests added below.

test("app.js bulk appendLogEntries records error entries into state.recentErrors", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const appendLogEntriesBody = extractFunctionBody(appJs, "appendLogEntries");
  assert.ok(
    appendLogEntriesBody,
    "appendLogEntries must exist as a top-level function in app.js"
  );
  assert.match(
    appendLogEntriesBody,
    /if \(entry\.kind === "error"\)/,
    "appendLogEntries must filter error-kind entries before recording"
  );
  assert.match(
    appendLogEntriesBody,
    /recordRecentError\(state\.recentErrors, entry\.text\)/,
    "bulk path must record error entry text into state.recentErrors like the per-line appendLog path does (all-failed batches used to leave the report dialog without diagnostics)"
  );
});

test("recentErrors recording stays centralized: shared recorder, single cap, controller side untouched", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
  const recentErrorsJs = readFileSync(join(distDir, "recent_errors.js"), "utf8");

  // The per-line path keeps its kind filter and records through the shared
  // recorder instead of its own push/splice copy.
  const appendLogBody = extractFunctionBody(appJs, "appendLog");
  assert.ok(appendLogBody, "appendLog must exist as a top-level function in app.js");
  assert.match(appendLogBody, /if \(kind === "error"\)/, "appendLog must keep filtering by kind");
  assert.match(
    appendLogBody,
    /recordRecentError\(state\.recentErrors, text\)/,
    "appendLog must record through the shared recorder"
  );

  // The String coercion + 20 cap arithmetic lives in exactly one place: the
  // shared module. app.js must not keep a duplicate of it.
  assert.doesNotMatch(
    appJs,
    /recentErrors\.(push|splice)/,
    "recording must be centralized in recent_errors.js; app.js must not duplicate push/cap"
  );
  assert.match(recentErrorsJs, /recentErrors\.push\(String\(text\)\)/);
  assert.match(recentErrorsJs, /recentErrors\.length > 20/);
  assert.match(recentErrorsJs, /recentErrors\.splice\(0, recentErrors\.length - 20\)/);

  // batch_controller.js stays recording-free: the per-line fallback records
  // via appendLog and the bulk path via the injected appendLogEntries, so
  // each failure line is recorded exactly once.
  assert.doesNotMatch(
    batchJs,
    /recentErrors/,
    "recording belongs to the app.js-side callbacks; batch_controller.js must not record (double-record guard)"
  );
});

test("recordRecentError coerces entries to strings and keeps at most the 20 most recent errors", () => {
  const recentErrors = [];
  for (let i = 0; i < 20; i += 1) {
    recordRecentError(recentErrors, `boom ${i}`);
  }
  assert.equal(recentErrors.length, 20);
  assert.equal(recentErrors[0], "boom 0");
  // One more error: the oldest drops first, the cap stays at 20.
  recordRecentError(recentErrors, "boom 20");
  assert.equal(recentErrors.length, 20);
  assert.equal(recentErrors[0], "boom 1");
  assert.equal(recentErrors.at(-1), "boom 20");
  // Entries are recorded as raw strings, never as objects — the same
  // String(text) contract the per-line appendLog path has always used.
  const coerced = [];
  recordRecentError(coerced, 42);
  recordRecentError(coerced, { message: "nope" });
  assert.deepEqual(coerced, ["42", "[object Object]"]);
});

test("bulk appendLogEntries path records failure lines into recentErrors exactly once", async () => {
  const state = makeState();
  const path = "/tmp/a.pdf";
  state.queue = [
    { path, name: "a.pdf", overrides: {}, status: "queued" },
    { path: "/tmp/b.pdf", name: "b.pdf", overrides: {}, status: "queued" },
  ];
  const startLogs = [];
  const bulkLogs = [];
  let bulkCalls = 0;
  const controller = createBatchController({
    state,
    invoke: async () => ({
      totalFiles: 2,
      succeeded: 1,
      failed: 1,
      results: [
        {
          inputPath: path,
          outputPath: "/tmp/out/a_single.pdf",
          fileName: "a.pdf",
          ok: true,
          error: null,
          inputPages: 2,
          outputPages: 3,
          splitCount: 1,
          logs: ["SPLIT P.1", "keep P.2"],
          pageActions: [{ pageNumber: 1, action: "split", logIndex: 0 }],
        },
        {
          inputPath: "/tmp/b.pdf",
          outputPath: null,
          fileName: "b.pdf",
          ok: false,
          error: "入力ファイルを読み込めませんでした",
          logs: [],
          pageActions: [],
        },
      ],
    }),
    appendLog: (text, kind) => startLogs.push({ text, kind }),
    // Mirrors the production app.js wiring pinned structurally above: one
    // bulk append whose error entries feed state.recentErrors through the
    // real shared recorder. The legacy per-line appendLog is NOT the
    // production routing path here, so startLogs must stay banner-only.
    appendLogEntries: (entries) => {
      bulkCalls += 1;
      for (const entry of entries) {
        bulkLogs.push({ text: entry.text, kind: entry.kind ?? "keep" });
        if (entry.kind === "error") recordRecentError(state.recentErrors, entry.text);
      }
    },
    renderQueue: () => {},
    progress: { begin: () => {}, finish: () => {}, error: () => {}, stopTicker: () => {} },
  });

  await controller.runBatchSplit();

  // DOM contract unchanged: the banner goes through the single-line path and
  // every result line reaches the DOM in exactly one bulk call, in order,
  // with the display wording pinned in this file.
  assert.deepEqual(startLogs, [{ text: "=== 一括分割開始 (2 ファイル) ===", kind: "heading" }]);
  assert.equal(bulkCalls, 1);
  assert.deepEqual(bulkLogs, [
    { text: "[完了] a.pdf: 2p -> 3p (1見開き分割) -> /tmp/out/a_single.pdf", kind: "heading" },
    { text: "  SPLIT P.1", kind: "split" },
    { text: "  keep P.2", kind: "keep" },
    { text: "[失敗] b.pdf: 入力ファイルを読み込めませんでした", kind: "error" },
  ]);
  // The failure line reaches state.recentErrors as a string, exactly once;
  // success lines are not recorded. report_dialog.js attaches the last 5.
  assert.deepEqual(state.recentErrors, [
    "[失敗] b.pdf: 入力ファイルを読み込めませんでした",
  ]);
  assert.deepEqual(state.recentErrors.slice(-5), [
    "[失敗] b.pdf: 入力ファイルを読み込めませんでした",
  ]);
});

test("legacy per-line fallback records failure lines into recentErrors exactly once", async () => {
  // No appendLogEntries injected: every entry flows through appendLog, which
  // (per the app.js contract) records error lines. Recording must stay on
  // that single path — a second record on the controller side would show up
  // as a duplicated entry here.
  const state = makeState();
  state.queue = [{ path: "/tmp/b.pdf", name: "b.pdf", overrides: {}, status: "queued" }];
  const logs = [];
  const controller = createBatchController({
    state,
    invoke: async () => ({
      results: [
        {
          inputPath: "/tmp/b.pdf",
          fileName: "b.pdf",
          ok: false,
          error: "入力ファイルを読み込めませんでした",
          logs: [],
        },
      ],
    }),
    appendLog: (text, kind) => {
      logs.push({ text, kind });
      if (kind === "error") recordRecentError(state.recentErrors, text);
    },
    renderQueue: () => {},
    progress: { begin: () => {}, finish: () => {}, error: () => {}, stopTicker: () => {} },
  });

  await controller.runBatchSplit();

  assert.deepEqual(logs, [
    { text: "=== 一括分割開始 (1 ファイル) ===", kind: "heading" },
    { text: "[失敗] b.pdf: 入力ファイルを読み込めませんでした", kind: "error" },
  ]);
  assert.deepEqual(state.recentErrors, [
    "[失敗] b.pdf: 入力ファイルを読み込めませんでした",
  ]);
});

test("recentErrors stays capped at 20 when the bulk path records more failures", async () => {
  const state = makeState();
  state.recentErrors = Array.from({ length: 20 }, (_, i) => `old error ${i}`);
  state.queue = [{ path: "/tmp/b.pdf", name: "b.pdf", overrides: {}, status: "queued" }];
  const controller = createBatchController({
    state,
    invoke: async () => ({
      results: [
        {
          inputPath: "/tmp/b.pdf",
          fileName: "b.pdf",
          ok: false,
          error: "boom",
          logs: [],
        },
      ],
    }),
    appendLog: () => {},
    appendLogEntries: (entries) => {
      for (const entry of entries) {
        if (entry.kind === "error") recordRecentError(state.recentErrors, entry.text);
      }
    },
    renderQueue: () => {},
    progress: { begin: () => {}, finish: () => {}, error: () => {}, stopTicker: () => {} },
  });

  await controller.runBatchSplit();

  assert.equal(state.recentErrors.length, 20);
  assert.equal(state.recentErrors[0], "old error 1", "the oldest pre-existing error drops first");
  assert.equal(state.recentErrors.at(-1), "[失敗] b.pdf: boom");
});
