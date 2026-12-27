import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  REINSPECT_DEBOUNCE_MS,
  createInspectionController,
} from "../dist/inspection_controller.js";
import { createCleanState } from "../dist/clean_controls.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const queueViewJs = readFileSync(join(distDir, "queue_view.js"), "utf8");

function makeInspection(inputPages = 2, outputPages = inputPages) {
  return {
    inputPages,
    outputPages,
    splitCount: 0,
    droppedCount: 0,
    pages: Array.from({ length: inputPages }, (_, idx) => ({
      pageNumber: idx + 1,
      autoAction: "keep",
      action: "keep",
      manualOverride: null,
      shouldSplit: false,
    })),
  };
}

function makeItem(path, overrides = {}) {
  return {
    path,
    name: path.split("/").pop(),
    status: "ready",
    inspection: makeInspection(2),
    inspectionInvalidated: false,
    inspectSeq: 0,
    inspectInFlight: null,
    overrides: {},
    outputPath: null,
    error: null,
    ...overrides,
  };
}

function makeState(queue) {
  return {
    queue,
    selectedPath: queue[0]?.path ?? null,
    options: structuredClone(DEFAULT_OPTIONS),
    cleanControls: createCleanState(),
    selectedOutputPages: {},
  };
}

function deferredInvoke() {
  const calls = [];
  const invoke = (cmd, args) => {
    let resolve;
    let reject;
    const promise = new Promise((res, rej) => {
      resolve = res;
      reject = rej;
    });
    calls.push({ cmd, args, resolve, reject, promise });
    return promise;
  };
  return { calls, invoke };
}

function createTimers() {
  let nextId = 1;
  const tasks = new Map();
  return {
    setTimeoutFn(fn, ms) {
      const task = { id: nextId++, fn, ms, cleared: false };
      tasks.set(task.id, task);
      return task.id;
    },
    clearTimeoutFn(id) {
      const task = tasks.get(id);
      if (task) task.cleared = true;
    },
    pending() {
      return [...tasks.values()].filter((task) => !task.cleared);
    },
    runPending() {
      const pending = this.pending();
      return pending.map((task) => {
        task.cleared = true;
        return task.fn();
      });
    },
  };
}

async function tick() {
  await Promise.resolve();
  await Promise.resolve();
}

test("ensureInspected shares one in-flight inspect_pdf_file request per item", async () => {
  const item = makeItem("/tmp/a.pdf", {
    inspection: null,
    status: "queued",
  });
  const state = makeState([item]);
  const { calls, invoke } = deferredInvoke();
  const controller = createInspectionController({ state, invoke });

  const p1 = controller.ensureInspected(item);
  const p2 = controller.ensureInspected(item);
  await tick();

  assert.equal(calls.length, 1, "duplicate selects must not fire a second IPC call");
  assert.equal(calls[0].cmd, "inspect_pdf_file");
  assert.equal(calls[0].args.path, "/tmp/a.pdf");
  assert.equal(item.status, "inspecting");

  const fresh = makeInspection(5);
  calls[0].resolve(fresh);
  const [o1, o2] = await Promise.all([p1, p2]);
  assert.equal(o1.applied, true);
  assert.equal(o2.applied, true);
  assert.equal(item.inspection, fresh);
  assert.equal(item.status, "ready");
  assert.equal(item.inspectionInvalidated, false);
});

test("stale response is discarded after a newer generation is requested", async () => {
  const item = makeItem("/tmp/a.pdf", {
    inspection: null,
    status: "queued",
  });
  const state = makeState([item]);
  const { calls, invoke } = deferredInvoke();
  const controller = createInspectionController({ state, invoke });

  const first = controller.inspectItem(item);
  await tick();
  assert.equal(calls.length, 1);

  state.options.directionMode = "rtl";
  const second = controller.inspectItem(item, { force: true });
  await tick();
  assert.equal(calls.length, 2);

  const latest = makeInspection(4);
  calls[1].resolve(latest);
  const secondOutcome = await second;
  assert.equal(secondOutcome.applied, true);
  assert.equal(item.inspection, latest);

  const stale = makeInspection(9);
  calls[0].resolve(stale);
  const firstOutcome = await first;
  assert.equal(firstOutcome.stale, true);
  assert.equal(item.inspection, latest, "older response must not overwrite newer result");
  assert.equal(item.status, "ready");
});

test("stale rejected response is ignored without marking error state", async () => {
  const item = makeItem("/tmp/a.pdf", {
    inspection: null,
    status: "queued",
  });
  const state = makeState([item]);
  const { calls, invoke } = deferredInvoke();
  const logs = [];
  const controller = createInspectionController({
    state,
    invoke,
    callbacks: { onLog: (message, level) => logs.push({ message, level }) },
  });

  const first = controller.inspectItem(item);
  await tick();
  const second = controller.inspectItem(item, { force: true });
  await tick();

  const latest = makeInspection(3);
  calls[1].resolve(latest);
  await second;

  calls[0].reject(new Error("late failure"));
  const staleOutcome = await first;
  assert.equal(staleOutcome.stale, true);
  assert.equal(item.inspection, latest);
  assert.equal(item.status, "ready");
  assert.equal(item.error, null);
  assert.equal(logs.length, 0);
});

test("scheduleReinspect invalidates non-selected items consistently and ignores old in-flight", async () => {
  const selected = makeItem("/tmp/a.pdf", {
    inspection: null,
    status: "queued",
  });
  const other = makeItem("/tmp/b.pdf", {
    status: "done",
    outputPath: "/tmp/out/b.pdf",
    inspection: makeInspection(2),
  });
  const state = makeState([selected, other]);
  const { calls, invoke } = deferredInvoke();
  const timers = createTimers();
  let reinspectedCount = 0;
  const controller = createInspectionController({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    callbacks: {
      onReinspected: async () => {
        reinspectedCount += 1;
      },
    },
  });

  const oldRequest = controller.ensureInspected(selected);
  await tick();
  assert.equal(calls.length, 1);

  assert.equal(controller.scheduleReinspect(), true);
  assert.equal(timers.pending().length, 1);
  assert.equal(timers.pending()[0].ms, REINSPECT_DEBOUNCE_MS);

  const runs = timers.runPending();
  assert.equal(runs.length, 1);
  await tick();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].args.path, "/tmp/a.pdf");
  assert.equal(selected.status, "inspecting");
  assert.equal(selected.inspection, null);
  assert.equal(other.inspection, null);
  assert.equal(other.status, "queued");
  assert.equal(other.error, null);
  assert.equal(other.inspectionInvalidated, true);

  // The old request resolves late: it must be discarded while the new one runs.
  calls[0].resolve(makeInspection(9));
  const oldOutcome = await oldRequest;
  assert.equal(oldOutcome.stale, true);
  assert.equal(selected.inspection, null);
  assert.equal(selected.status, "inspecting");

  const latest = makeInspection(6);
  calls[1].resolve(latest);
  await runs[0];
  assert.equal(selected.inspection, latest);
  assert.equal(selected.status, "ready");
  assert.equal(reinspectedCount, 1);
  assert.equal(other.inspection, null);
  assert.equal(other.status, "queued");
  assert.equal(other.inspectionInvalidated, true);
});

test("scheduleReinspect debounces repeated option changes into one request", async () => {
  const selected = makeItem("/tmp/a.pdf");
  const state = makeState([selected]);
  const { calls, invoke } = deferredInvoke();
  const timers = createTimers();
  const controller = createInspectionController({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
  });

  controller.scheduleReinspect();
  controller.scheduleReinspect();
  controller.scheduleReinspect();
  assert.equal(timers.pending().length, 1);

  const runs = timers.runPending();
  await tick();
  assert.equal(calls.length, 1);
  const latest = makeInspection(2);
  calls[0].resolve(latest);
  await runs[0];
  assert.equal(selected.inspection, latest);
});

test("reinspect invoke failure is surfaced without unhandled rejection", async () => {
  const selected = makeItem("/tmp/a.pdf");
  const state = makeState([selected]);
  const { calls, invoke } = deferredInvoke();
  const timers = createTimers();
  const logs = [];
  let reinspectedCount = 0;
  const controller = createInspectionController({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    callbacks: {
      onLog: (message, level) => logs.push({ message, level }),
      onReinspected: async () => {
        reinspectedCount += 1;
      },
    },
  });

  controller.scheduleReinspect();
  const runs = timers.runPending();
  await tick();
  calls[0].reject(new Error("ipc boom"));
  await runs[0];

  assert.equal(selected.status, "error");
  assert.match(selected.error, /ipc boom/);
  assert.equal(logs.length, 1);
  assert.equal(logs[0].level, "error");
  assert.match(logs[0].message, /検査エラー/);
  assert.equal(reinspectedCount, 1);
});

test("app.js delegates inspection coordination and handles unawaited rejections", () => {
  assert.match(
    appJs,
    /import \{ createInspectionController \} from "\.\/inspection_controller\.js"/
  );
  assert.match(appJs, /const inspectionController = createInspectionController\(\{/);
  assert.match(queueViewJs, /inspectionController\.ensureInspected\(item\)/);
  assert.match(
    appJs,
    /function scheduleReinspect\(\) \{[\s\S]*?speculativeScheduler\.cancelForPath\(\)[\s\S]*?inspectionController\.scheduleReinspect\(\)/
  );
  assert.match(
    queueViewJs,
    /function removeFile\(path\) \{[\s\S]*?inspectionController\.invalidateItem\(removed\)/
  );
  assert.match(
    queueViewJs,
    /selectFile\(state\.selectedPath\)\.catch\(\(err\) => \{[\s\S]*?appendLog\(/
  );
  assert.match(
    queueViewJs,
    /selectFile\(item\.path\)\.catch\(\(err\) => \{[\s\S]*?appendLog\(/
  );
  assert.match(
    appJs,
    /listen\("tauri:\/\/drag-drop", \(event\) => \{[\s\S]*?addFiles\(paths\)\.catch\(/
  );
  assert.equal(appJs.includes("q.inspection = null"), false);
  assert.equal(queueViewJs.includes("q.inspection = null"), false);
});
