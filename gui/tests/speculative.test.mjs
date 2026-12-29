import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  SPECULATIVE_DEBOUNCE_MS,
  createSpeculativeScheduler,
} from "../dist/speculative_scheduler.js";

// Contract + behavioral tests for speculative background scheduling:
// - 10s debounce before invoking schedule_speculative_job when enabled
// - reset on re-schedule, disable cancels pending + all jobs, enable re-schedules
// - busy/absent targets skip IPC; cancel/dispose semantics are explicit
// - app.js delegates scheduling/cancellation to the DOM-free scheduler module

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const queueViewJs = readFileSync(join(distDir, "queue_view.js"), "utf8");
const dewarpOverlayJs = readFileSync(join(distDir, "dewarp_overlay.js"), "utf8");
const tauriSrcDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const backendRs = [
  readFileSync(join(tauriSrcDir, "main.rs"), "utf8"),
  readFileSync(join(tauriSrcDir, "tests.rs"), "utf8"),
].join("\n");
const previewRs = readFileSync(join(tauriSrcDir, "preview.rs"), "utf8");
const batchRs = readFileSync(join(tauriSrcDir, "batch.rs"), "utf8");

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
      for (const task of pending) {
        task.cleared = true;
        task.fn();
      }
    },
  };
}

function createState(overrides = {}) {
  return {
    busy: false,
    selectedPath: "/tmp/scan.pdf",
    queue: [
      {
        path: "/tmp/scan.pdf",
        name: "scan.pdf",
        inspection: { pages: [{ pageNumber: 1 }] },
        overrides: {},
      },
    ],
    options: {},
    cleanControls: {},
    aiSettings: { ocr: {}, ai: {} },
    guiPreferences: { speculativeBackground: true },
    ...overrides,
  };
}

function createRecorder({ fail = false } = {}) {
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    if (fail) throw new Error("ipc boom");
  };
  return { calls, invoke };
}

test("scheduler debounces schedule_speculative_job by 10s and resets on re-schedule", async () => {
  assert.equal(SPECULATIVE_DEBOUNCE_MS, 10000);
  const timers = createTimers();
  const state = createState();
  const { calls, invoke } = createRecorder();
  const scheduler = createSpeculativeScheduler({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    buildPayload: (item) => ({ path: item.path, pages: item.inspection.pages.length }),
  });

  scheduler.schedule();
  assert.equal(timers.pending().length, 1);
  assert.equal(timers.pending()[0].ms, 10000);
  scheduler.schedule();
  assert.equal(timers.pending().length, 1, "re-schedule keeps a single pending timer");
  await timers.runPending();
  await Promise.resolve();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "schedule_speculative_job");
  assert.deepEqual(calls[0].args, { path: "/tmp/scan.pdf", pages: 1 });
  assert.equal(scheduler.isPending(), false);
});

test("scheduler skips busy, disabled, missing-inspection, and missing-target runs", async () => {
  const timers = createTimers();
  const state = createState({ busy: true });
  const { calls, invoke } = createRecorder();
  const scheduler = createSpeculativeScheduler({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    buildPayload: (item) => ({ path: item.path }),
  });

  scheduler.schedule();
  await timers.runPending();
  await Promise.resolve();
  assert.equal(calls.length, 0, "busy skips scheduling");

  state.busy = false;
  scheduler.schedule();
  scheduler.cancelPending();
  await timers.runPending();
  assert.equal(calls.length, 0, "cancelPending cancels the timer");

  state.queue[0].inspection = null;
  scheduler.schedule();
  await timers.runPending();
  await Promise.resolve();
  assert.equal(calls.length, 0, "missing inspection skips scheduling");

  state.queue[0].inspection = { pages: [{ pageNumber: 1 }] };
  state.selectedPath = "/tmp/other.pdf";
  scheduler.schedule();
  await timers.runPending();
  await Promise.resolve();
  assert.equal(calls.length, 0, "missing selected target skips scheduling");

  const errors = [];
  const failing = createSpeculativeScheduler({
    state: createState(),
    invoke: createRecorder({ fail: true }).invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    buildPayload: () => ({ path: "/tmp/scan.pdf" }),
    onError: (err) => errors.push(String(err)),
  });
  failing.schedule();
  await timers.runPending();
  await Promise.resolve();
  assert.equal(errors.length, 1);
  assert.match(errors[0], /ipc boom/);
});

test("setEnabled(false) cancels pending and all jobs once; enabling re-schedules", async () => {
  const timers = createTimers();
  const state = createState();
  const { calls, invoke } = createRecorder();
  const scheduler = createSpeculativeScheduler({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    buildPayload: (item) => ({ path: item.path }),
  });

  scheduler.schedule();
  assert.equal(scheduler.isPending(), true);
  state.guiPreferences.speculativeBackground = false;
  assert.equal(scheduler.setEnabled(false), true);
  assert.equal(scheduler.isPending(), false);
  await Promise.resolve();
  assert.deepEqual(calls, [{ cmd: "cancel_speculative_job_all", args: undefined }]);
  assert.equal(scheduler.setEnabled(false), false, "already disabled must not cancel twice");
  await Promise.resolve();
  assert.equal(calls.length, 1);

  // Scheduling while disabled cancels only the selected path and sets no timer.
  assert.equal(scheduler.schedule(), false);
  await Promise.resolve();
  assert.equal(scheduler.isPending(), false);
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1], {
    cmd: "cancel_speculative_job",
    args: { path: "/tmp/scan.pdf" },
  });

  state.guiPreferences.speculativeBackground = true;
  assert.equal(scheduler.setEnabled(true), true);
  assert.equal(timers.pending().length, 1);
  await timers.runPending();
  await Promise.resolve();
  assert.equal(calls.at(-1).cmd, "schedule_speculative_job");
  assert.equal(scheduler.setEnabled(true), false, "already enabled must not reschedule");

  // A scheduler created while disabled stays quiet when setEnabled(false) is called.
  const disabledCalls = createRecorder();
  const disabledState = createState({ guiPreferences: { speculativeBackground: false } });
  const disabled = createSpeculativeScheduler({
    state: disabledState,
    invoke: disabledCalls.invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
  });
  assert.equal(disabled.setEnabled(false), false);
  await Promise.resolve();
  assert.equal(disabledCalls.calls.length, 0);
});

test("cancel/dispose helpers clear timers and dispatch the expected IPC", async () => {
  const timers = createTimers();
  const state = createState();
  const { calls, invoke } = createRecorder();
  const scheduler = createSpeculativeScheduler({
    state,
    invoke,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
    buildPayload: (item) => ({ path: item.path }),
  });

  scheduler.schedule();
  assert.equal(scheduler.cancelForPath("/tmp/dropped.pdf"), true);
  assert.equal(scheduler.isPending(), false);
  await Promise.resolve();
  assert.deepEqual(calls.at(-1), {
    cmd: "cancel_speculative_job",
    args: { path: "/tmp/dropped.pdf" },
  });

  scheduler.schedule();
  assert.deepEqual(scheduler.reschedule(), { cancelled: true, scheduled: true });
  assert.equal(timers.pending().length, 1);
  await Promise.resolve();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1], {
    cmd: "cancel_speculative_job",
    args: { path: "/tmp/scan.pdf" },
  });

  scheduler.cancelPending();
  assert.equal(scheduler.isPending(), false);
  assert.equal(scheduler.cancelPending(), false);

  scheduler.schedule();
  scheduler.cancelAll();
  assert.equal(scheduler.isPending(), false);
  await Promise.resolve();
  assert.equal(calls.at(-1).cmd, "cancel_speculative_job_all");

  scheduler.schedule();
  assert.equal(scheduler.dispose(), true);
  assert.equal(scheduler.isPending(), false);
  await Promise.resolve();
  assert.equal(calls.at(-1).cmd, "cancel_speculative_job_all");

  const noInvoke = createSpeculativeScheduler({
    state,
    invoke: undefined,
    setTimeoutFn: timers.setTimeoutFn,
    clearTimeoutFn: timers.clearTimeoutFn,
  });
  assert.equal(noInvoke.schedule(), false);
  assert.equal(noInvoke.cancelForPath("/tmp/a.pdf"), false);
  assert.equal(noInvoke.cancelAll(), false);
  assert.equal(noInvoke.dispose(), false);
  assert.equal(noInvoke.syncEnabled(), true);
});

test("app.js delegates speculative scheduling to the scheduler module", () => {
  assert.match(appJs, /import \{ createSpeculativeScheduler \} from "\.\/speculative_scheduler\.js"/);
  assert.match(appJs, /const speculativeScheduler = createSpeculativeScheduler\(\{/);
  assert.match(
    appJs,
    /buildPayload: \(item\) => \(\{[\s\S]*?path: item\.path[\s\S]*?options: state\.options[\s\S]*?pageOverrides: item\.overrides[\s\S]*?cleanOverrides: toCleanBackendPayload\(state\.cleanControls, item\.path\)[\s\S]*?ocr: buildBatchOcrParams\(state\.aiSettings\.ocr\)[\s\S]*?ai: buildBatchAiParams/
  );
  assert.match(appJs, /beforeRun: \(\) => speculativeScheduler\.cancelPending\(\)/);
  assert.match(appJs, /optCleanSpeculativeBackground:\s*document\.getElementById\("opt-clean-speculative-background"\)/);
  assert.match(
    appJs,
    /el\.optCleanSpeculativeBackground\?\.addEventListener\("change",[\s\S]*?speculativeBackground: el\.optCleanSpeculativeBackground\.checked === true[\s\S]*?speculativeScheduler\.setEnabled\(state\.guiPreferences\.speculativeBackground\)/
  );
  assert.match(appJs, /function scheduleReinspect\(\) \{[\s\S]*?speculativeScheduler\.cancelForPath\(\)/);
  assert.match(queueViewJs, /function removeFile\(path\) \{[\s\S]*?speculativeScheduler\.cancelForPath\(path\)/);
  assert.match(queueViewJs, /function clearQueue\(\) \{[\s\S]*?speculativeScheduler\.cancelAll\(\)/);
  assert.match(queueViewJs, /el\.btnClearQueue\.addEventListener\("click", \(\) => clearQueue\(\)\)/);
  assert.match(appJs, /queueView\.bindEvents\(\);/);
  assert.match(appJs, /window\.addEventListener\("beforeunload", \(\) => \{[\s\S]*?speculativeScheduler\.dispose\(\)/);
  assert.match(appJs, /speculativeScheduler\.syncEnabled\(\)/);
  for (const [label, source] of [
    ["app.js", appJs],
    ["queue_view.js", queueViewJs],
  ]) {
    assert.equal(source.includes("speculativeTimer"), false, `timer state must live in the scheduler module (${label})`);
    assert.equal(source.includes('invoke("schedule_speculative_job"'), false);
    assert.equal(source.includes('invoke("cancel_speculative_job"'), false);
    assert.equal(source.includes('invoke("cancel_speculative_job_all"'), false);
  }
});

test("backend wires Tauri state, join on run, cache-backed After preview, and cancel commands", () => {
  assert.match(backendRs, /struct SpeculativeState/);
  assert.match(backendRs, /SpeculativeManager::new\(\)/);
  assert.match(backendRs, /fn schedule_speculative_job\(/);
  assert.match(backendRs, /fn get_speculative_status\(/);
  assert.match(backendRs, /fn cancel_speculative_job\(/);
  assert.match(backendRs, /fn cancel_speculative_job_all\(/);
  // PBI 2026-12-29-10: the batch join escapes through the cancel flag via the
  // cancellable helper (same manager, join-on-run contract unchanged).
  assert.match(batchRs, /take_or_join_cancellable\(self\.speculative, &key, self\.cancel\)/);
  assert.match(previewRs, /manager\.render_cached_preview\(/);
  assert.match(backendRs, /preview::render_cleaned_pages_preview_impl\(/);
  for (const command of [
    "schedule_speculative_job,",
    "get_speculative_status,",
    "cancel_speculative_job,",
    "cancel_speculative_job_all,",
  ]) {
    assert.ok(backendRs.includes(command), `invoke_handler must register ${command}`);
  }
});

test("dewarp mesh edits redraw at 60fps and only reschedule IPC on pointerup", () => {
  assert.match(appJs, /import \{ createDewarpOverlay \} from "\.\/dewarp_overlay\.js"/);
  assert.match(appJs, /const dewarpOverlay = createDewarpOverlay\(\{/);
  assert.match(
    appJs,
    /bindDewarpDragEvents\(\{ selectedCleanContext, refreshAfterCleanOverride \}\);/
  );
  const start = dewarpOverlayJs.indexOf('el.dewarpHandles?.addEventListener("pointerdown"');
  assert.ok(start >= 0, "dewarp handle drag handler must exist");
  const end = dewarpOverlayJs.indexOf('window.addEventListener("pointerup", onUp);', start);
  assert.ok(end > start, "drag handler must register a pointerup listener");
  const dragBlock = dewarpOverlayJs.slice(start, end);
  assert.match(dragBlock, /requestAnimationFrame\(/, "pointermove redraws via rAF");
  assert.match(dragBlock, /drawDewarpOverlay\(/, "pointermove only redraws the SVG grid");
  assert.doesNotMatch(dragBlock, /invoke\(/, "no IPC during pointermove");
  assert.match(dragBlock, /setPageDewarpMesh\(/, "pointerup commits the draft mesh");
  assert.match(dragBlock, /refreshAfterCleanOverride\(\)/, "pointerup reschedules once");
  // Dewarp state flows into the speculative fingerprint payload.
  assert.match(appJs, /cleanOverrides: toCleanBackendPayload\(state\.cleanControls, item\.path\)/);
  assert.match(backendRs, /fn estimate_dewarp_mesh\(/);
  assert.ok(backendRs.includes("estimate_dewarp_mesh,"), "invoke_handler registers estimate_dewarp_mesh");
});
