import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { createBatchController } from "../dist/batch_controller.js";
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
    recentErrors: [],
    ...overrides,
  };
}

function makeProgressRecorder() {
  const calls = [];
  return {
    calls,
    begin: () => calls.push("begin"),
    update: () => calls.push("update"),
    finish: (res) => calls.push(["finish", res.succeeded, res.failed]),
    stopped: (res) => calls.push(["stopped", res.succeeded, res.failed]),
    error: () => calls.push("error"),
    startTicker: () => {},
    stopTicker: () => calls.push("stop"),
  };
}

function cancelledResult(path) {
  return {
    inputPath: path,
    outputPath: null,
    fileName: "a.pdf",
    ok: false,
    error: "清書処理がキャンセルされました",
    inputPages: 0,
    outputPages: 0,
    splitCount: 0,
    logs: [],
    pageActions: [],
  };
}

test("stopBatch only fires cancel_batch while a batch is running", async () => {
  const commands = [];
  const controller = createBatchController({
    state: makeState(),
    invoke: async (cmd) => {
      commands.push(cmd);
      return true;
    },
    appendLog: () => {},
    renderQueue: () => {},
    progress: makeProgressRecorder(),
  });

  // Not busy: the stop request is a no-op and never touches the IPC.
  await controller.stopBatch();
  assert.deepEqual(commands, []);
});

test("stop during a run invokes cancel_batch and labels the run as stopped", async () => {
  const state = makeState({
    queue: [{ path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" }],
  });
  const commands = [];
  let releaseBatch;
  const batchResult = {
    totalFiles: 1,
    succeeded: 0,
    failed: 1,
    results: [cancelledResult("/tmp/a.pdf")],
  };
  const batchGate = new Promise((resolve) => {
    releaseBatch = () => resolve(batchResult);
  });
  const invoke = async (cmd) => {
    commands.push(cmd);
    if (cmd === "process_batch") return batchGate;
    return true;
  };

  const progress = makeProgressRecorder();
  const stopVisibility = [];
  const logs = [];
  const controller = createBatchController({
    state,
    invoke,
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress,
    ui: {
      setStopVisible: (visible) => stopVisibility.push(visible),
    },
  });

  const runPromise = controller.runBatchSplit();
  assert.equal(state.busy, true, "the run marks the app busy synchronously");
  assert.deepEqual(stopVisibility, [true], "the stop button appears while running");

  await controller.stopBatch();
  assert.ok(commands.includes("cancel_batch"), "cancel_batch IPC must be invoked");
  assert.ok(
    logs.some((l) => l.text.includes("停止を要求しました") && l.kind === "keep"),
    "the stop request is acknowledged in the log"
  );

  releaseBatch();
  await runPromise;
  assert.equal(state.busy, false);
  assert.deepEqual(
    stopVisibility,
    [true, false],
    "the stop button hides again once the run settles"
  );
  assert.deepEqual(
    progress.calls.at(-2),
    ["stopped", 0, 1],
    "a stopped run uses the stopped terminal label"
  );
  assert.equal(progress.calls.at(-1), "stop");
});

test("a stop request rejected by the backend (Ok(false)) keeps the finished label", async () => {
  // PBI 2026-12-30-06: cancel_batch answers false when the backend run has
  // already settled; a fully-successful batch must not be labelled stopped.
  const state = makeState({
    queue: [{ path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" }],
  });
  let releaseBatch;
  const batchResult = {
    totalFiles: 1,
    succeeded: 1,
    failed: 0,
    results: [
      {
        inputPath: "/tmp/a.pdf",
        outputPath: "/tmp/out/a_single.pdf",
        fileName: "a.pdf",
        ok: true,
        error: null,
        inputPages: 2,
        outputPages: 2,
        splitCount: 0,
        logs: [],
        pageActions: [],
      },
    ],
  };
  const batchGate = new Promise((resolve) => {
    releaseBatch = () => resolve(batchResult);
  });
  const invoke = async (cmd) => {
    if (cmd === "process_batch") return batchGate;
    return false;
  };
  const progress = makeProgressRecorder();
  const logs = [];
  const controller = createBatchController({
    state,
    invoke,
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress,
  });

  const runPromise = controller.runBatchSplit();
  await controller.stopBatch();
  assert.equal(
    logs.some((l) => l.text.includes("停止を要求しました")),
    false,
    "an unaccepted stop must not log the stop acknowledgement"
  );
  releaseBatch();
  await runPromise;
  assert.deepEqual(
    progress.calls.at(-2),
    ["finish", 1, 0],
    "an unaccepted stop keeps the finished label"
  );
});

test("a failing cancel_batch logs the failure and keeps the finished label", async () => {
  const state = makeState({
    queue: [{ path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" }],
  });
  let releaseBatch;
  const batchResult = {
    totalFiles: 1,
    succeeded: 1,
    failed: 0,
    results: [
      {
        inputPath: "/tmp/a.pdf",
        outputPath: "/tmp/out/a_single.pdf",
        fileName: "a.pdf",
        ok: true,
        error: null,
        inputPages: 2,
        outputPages: 2,
        splitCount: 0,
        logs: [],
        pageActions: [],
      },
    ],
  };
  const batchGate = new Promise((resolve) => {
    releaseBatch = () => resolve(batchResult);
  });
  const invoke = async (cmd) => {
    if (cmd === "process_batch") return batchGate;
    throw new Error("ipc down");
  };
  const progress = makeProgressRecorder();
  const logs = [];
  const controller = createBatchController({
    state,
    invoke,
    appendLog: (text, kind) => logs.push({ text, kind }),
    renderQueue: () => {},
    progress,
  });

  const runPromise = controller.runBatchSplit();
  await controller.stopBatch();
  assert.ok(
    logs.some((l) => l.text.includes("停止に失敗しました") && l.kind === "error"),
    "a failing cancel_batch logs the failure"
  );
  releaseBatch();
  await runPromise;
  assert.deepEqual(
    progress.calls.at(-2),
    ["finish", 1, 0],
    "a failed stop request must not mark the run as stopped"
  );
});

test("a run without a stop request keeps the finished label", async () => {
  const state = makeState({
    queue: [{ path: "/tmp/a.pdf", name: "a.pdf", overrides: {}, status: "queued" }],
  });
  const commands = [];
  const progress = makeProgressRecorder();
  const controller = createBatchController({
    state,
    invoke: async (cmd) => {
      commands.push(cmd);
      return {
        totalFiles: 1,
        succeeded: 1,
        failed: 0,
        results: [
          {
            inputPath: "/tmp/a.pdf",
            outputPath: "/tmp/out/a_single.pdf",
            fileName: "a.pdf",
            ok: true,
            error: null,
            inputPages: 2,
            outputPages: 2,
            splitCount: 0,
            logs: [],
            pageActions: [],
          },
        ],
      };
    },
    appendLog: () => {},
    renderQueue: () => {},
    progress,
  });

  await controller.runBatchSplit();
  assert.deepEqual(commands, ["process_batch"]);
  assert.deepEqual(
    progress.calls.at(-2),
    ["finish", 1, 0],
    "without a stop the wording stays the historical finished label"
  );
  assert.equal(state.queue[0].status, "done");
});

test("stop button and cancel IPC are wired in app.js and index.html", () => {
  const appJs = readFileSync(join(distDir, "app.js"), "utf8");
  const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
  const indexHtml = readFileSync(join(distDir, "index.html"), "utf8");

  assert.match(indexHtml, /id="btn-cancel-batch"[^>]*hidden/);
  assert.match(appJs, /btnCancelBatch: document\.getElementById\("btn-cancel-batch"\)/);
  assert.match(appJs, /batchController\.stopBatch\(\)/);
  assert.match(batchJs, /invoke\("cancel_batch"\)/);

  // batch_controller.js stays DOM-free (same guard as log-cap.test.mjs).
  assert.doesNotMatch(batchJs, /\bdocument\b/);
});
