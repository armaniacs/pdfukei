import assert from "node:assert/strict";
import test from "node:test";

import { createCleanState } from "../dist/clean_controls.js";
import {
  afterSlotBaseKeyForState,
  comparisonBaseKeyForState,
  createBoundedPreviewCache,
  createPreviewController,
} from "../dist/preview_controller.js";
import { DEFAULT_PREVIEW_RENDER_WIDTH } from "../dist/preview_view.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";

function createState(overrides = {}) {
  return {
    queue: [],
    selectedPath: null,
    currentPage: 1,
    filter: "all",
    previewMode: "before",
    options: structuredClone(DEFAULT_OPTIONS),
    cleanControls: createCleanState(),
    selectedOutputPages: {},
    previewCache: new Map(),
    previewPageSize: { widthPt: 0, heightPt: 0, hasPhysicalSize: false },
    previewAfterState: null,
    previewBaseKey: null,
    previewContext: null,
    previewRenderBucket: DEFAULT_PREVIEW_RENDER_WIDTH,
    previewZoom: { mode: "fit", percent: 100, handTool: false, spaceHeld: false },
    ...overrides,
  };
}

function createItem(path = "/tmp/scan.pdf", actions = ["keep", "keep"]) {
  return {
    path,
    name: "scan.pdf",
    overrides: {},
    inspection: {
      effectiveRtl: false,
      pages: actions.map((action, idx) => ({
        pageNumber: idx + 1,
        autoAction: action,
        action,
        shouldSplit: action === "split" || action === "split_tb",
        displayWidth: 400,
        displayHeight: 600,
      })),
    },
  };
}

function createDeferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function createScheduler() {
  let nextId = 1;
  const tasks = [];
  return {
    setTimeoutFn(fn, ms) {
      const task = { id: nextId++, fn, ms, cancelled: false };
      tasks.push(task);
      return task.id;
    },
    clearTimeoutFn(id) {
      const task = tasks.find((t) => t.id === id);
      if (task) task.cancelled = true;
    },
    pending() {
      return tasks.filter((t) => !t.cancelled);
    },
    async runPending() {
      const pending = tasks.filter((t) => !t.cancelled);
      tasks.length = 0;
      for (const task of pending) await task.fn();
    },
  };
}

function response(pageNumber, width = 960) {
  return {
    pageNumber,
    width,
    height: width * 1.5,
    pageWidthPt: 400,
    pageHeightPt: 600,
    dataUrl: `data:image/png;base64,page-${pageNumber}-${width}`,
  };
}

test("Before preview fetches once, caches the response, and renders on cache hits", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    return response(args.pageNumber ?? 1);
  };
  const rendered = [];
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: { onBeforeRender: (res) => rendered.push(res) },
  });
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "render_page_preview");
  assert.equal(calls[0].args.pageNumber, 1);
  assert.equal(state.previewBaseKey, `${item.path}::1::before`);
  assert.equal(state.previewRenderBucket, DEFAULT_PREVIEW_RENDER_WIDTH);
  assert.equal(rendered.length, 1);
  assert.equal(state.previewCache.size, 1);

  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1, "cache hit must not invoke the backend again");
  assert.equal(rendered.length, 2);
});

test("stale Before response is discarded after a newer request", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const first = createDeferred();
  const second = createDeferred();
  let call = 0;
  const invoke = () => {
    call += 1;
    return call === 1 ? first.promise : second.promise;
  };
  const renderedPages = [];
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: {
      onBeforeRender: (res) => renderedPages.push(res.pageNumber),
    },
  });
  const pendingFirst = controller.loadCurrentPagePreview();
  state.currentPage = 2;
  const pendingSecond = controller.loadCurrentPagePreview();
  second.resolve(response(2));
  await pendingSecond;
  first.resolve(response(1));
  await pendingFirst;
  assert.deepEqual(renderedPages, [2], "only the latest request may render");
});

test("After preview batches missing pages, orders slots, and reuses per-page cache", async () => {
  const state = createState({ previewMode: "after" });
  const item = createItem("/tmp/spread.pdf", ["split", "keep"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    return args.outputPageNumbers.map((n) => response(n));
  };
  const renderings = [];
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: {
      onAfterRender: (responses, slotSpec) => {
        renderings.push({ responses, slotSpec });
        state.previewAfterState = {
          layout: slotSpec.layout,
          slots: slotSpec.slots.map((slot, idx) => ({
            ...slot,
            pageSize: {
              widthPt: responses[idx].pageWidthPt,
              heightPt: responses[idx].pageHeightPt,
              hasPhysicalSize: true,
            },
            bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
            baseKey: afterSlotBaseKeyForState(state, item, 1, slot.outputPageNumber),
          })),
          selectedOutputPage: slotSpec.slots[0]?.outputPageNumber ?? null,
        };
      },
    },
  });
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "render_cleaned_pages_preview");
  assert.deepEqual(calls[0].args.outputPageNumbers, [1, 2]);
  assert.equal(renderings[0].responses.length, 2);
  assert.deepEqual(
    renderings[0].responses.map((r) => r.pageNumber),
    [1, 2]
  );
  assert.equal(state.previewContext.effectiveMode, "after");
  assert.equal(state.previewAfterState.slots.length, 2);
  assert.equal(state.previewCache.size, 2);

  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1, "full cache hit must not refetch");
  assert.equal(renderings.length, 2);

  // Only the missing slot is requested when one page is already cached.
  const baseKey = afterSlotBaseKeyForState(state, item, 1, 2);
  state.previewCache.delete(`${baseKey}::w${DEFAULT_PREVIEW_RENDER_WIDTH}`);
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].args.outputPageNumbers, [2]);
});

test("After preview cache keys include page-specific clean overrides and output page", () => {
  const state = createState();
  const item = createItem();
  const key1 = afterSlotBaseKeyForState(state, item, 1, 1);
  const key2 = afterSlotBaseKeyForState(state, item, 1, 2);
  assert.notEqual(key1, key2);
  const cleanChanged = createState();
  cleanChanged.cleanControls = {
    ...createCleanState(),
    cleanModePages: { [item.path]: { 1: "mono" } },
  };
  assert.notEqual(key1, afterSlotBaseKeyForState(cleanChanged, item, 1, 1));
});

test("high-resolution preview is debounced by 180ms and reuses cached buckets", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const scheduler = createScheduler();
  const invocations = [];
  const highRes = [];
  const invoke = async (cmd, args) => {
    invocations.push({ cmd, args });
    return response(args.pageNumber ?? 1, args.maxWidth);
  };
  const controller = createPreviewController({
    state,
    invoke,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    getDevicePixelRatio: () => 2,
    callbacks: {
      onBeforeRender: (res) => {
        state.previewPageSize = {
          widthPt: res.pageWidthPt,
          heightPt: res.pageHeightPt,
          hasPhysicalSize: true,
        };
      },
      onHighResBefore: (res, baseKey, bucket) => {
        highRes.push({ pageNumber: res.pageNumber, bucket });
        state.previewRenderBucket = bucket;
      },
      isPreviewVisible: () => true,
    },
  });
  await controller.loadCurrentPagePreview();
  assert.equal(invocations.length, 1);

  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  controller.schedulePreviewHighRes();
  controller.schedulePreviewHighRes();
  const pending = scheduler.pending();
  assert.equal(pending.length, 1, "debounce must keep only the latest timer");
  assert.equal(pending[0].ms, 180);
  await scheduler.runPending();
  assert.equal(invocations.length, 2);
  assert.equal(invocations[1].cmd, "render_page_preview");
  assert.ok(invocations[1].args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH);
  assert.equal(highRes.length, 1);
  assert.equal(highRes[0].bucket, invocations[1].args.maxWidth);
  const cachedCount = state.previewCache.size;

  // Once the app callback advances previewRenderBucket, no further fetch is needed.
  controller.schedulePreviewHighRes();
  assert.equal(scheduler.pending().length, 0);
  assert.equal(state.previewCache.size, cachedCount);
});

test("After high-resolution fetch requests only missing slots and feeds high-res responses", async () => {
  const state = createState({ previewMode: "after" });
  const item = createItem("/tmp/spread.pdf", ["split"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const scheduler = createScheduler();
  const invocations = [];
  const highRes = [];
  const invoke = async (cmd, args) => {
    invocations.push({ cmd, args });
    if (cmd === "render_cleaned_pages_preview") {
      return args.outputPageNumbers.map((n) => response(n, args.maxWidth));
    }
    return response(1, args.maxWidth);
  };
  const controller = createPreviewController({
    state,
    invoke,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    getDevicePixelRatio: () => 1,
    callbacks: {
      onAfterRender: (responses, slotSpec) => {
        state.previewAfterState = {
          layout: slotSpec.layout,
          slots: slotSpec.slots.map((slot, idx) => ({
            ...slot,
            pageSize: {
              widthPt: responses[idx].pageWidthPt,
              heightPt: responses[idx].pageHeightPt,
              hasPhysicalSize: true,
            },
            bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
            baseKey: afterSlotBaseKeyForState(state, item, 1, slot.outputPageNumber),
          })),
          selectedOutputPage: slotSpec.slots[0]?.outputPageNumber ?? null,
        };
      },
      onHighResAfter: (responses, baseKey, bucket) => {
        highRes.push({ responses, baseKey, bucket });
        for (const slot of state.previewAfterState?.slots ?? []) {
          if (responses.some((r) => r.pageNumber === slot.outputPageNumber)) {
            slot.bucket = bucket;
          }
        }
      },
      isPreviewVisible: () => true,
    },
  });
  await controller.loadCurrentPagePreview();
  assert.equal(invocations.length, 1);
  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 250 };
  controller.schedulePreviewHighRes();
  assert.equal(scheduler.pending()[0].ms, 180);
  await scheduler.runPending();
  const hiCall = invocations.find(
    (c) => c.cmd === "render_cleaned_pages_preview" && c.args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH
  );
  assert.ok(hiCall, "expected a high-resolution After fetch");
  assert.deepEqual(hiCall.args.outputPageNumbers, [1, 2]);
  assert.equal(highRes.length, 1);
  assert.equal(highRes[0].responses[0].width, hiCall.args.maxWidth);
});

test("changing preview state invalidates a pending timer and in-flight request", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const deferred = createDeferred();
  const scheduler = createScheduler();
  let calls = 0;
  const invoke = () => {
    calls += 1;
    return deferred.promise;
  };
  const rendered = [];
  const errors = [];
  const controller = createPreviewController({
    state,
    invoke,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    callbacks: {
      onBeforeRender: () => rendered.push("before"),
      onLoadingError: () => errors.push("error"),
    },
  });
  const pending = controller.loadCurrentPagePreview();
  controller.resetPreviewState();
  deferred.resolve(response(1));
  await pending;
  assert.deepEqual(rendered, []);
  assert.deepEqual(errors, []);
  assert.equal(state.previewBaseKey, null);
  assert.equal(state.previewContext, null);
  assert.equal(calls, 1);

  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  state.previewBaseKey = "base";
  state.previewContext = { path: item.path, pageNumber: 1 };
  state.previewPageSize = { widthPt: 400, heightPt: 600, hasPhysicalSize: true };
  controller.schedulePreviewHighRes();
  assert.equal(scheduler.pending().length, 1);
  controller.cancelPendingPreview();
  assert.equal(scheduler.pending().length, 0);
  assert.equal(state.previewBaseKey, null);
});

test("preview failures call the error/log callbacks and do not throw", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const errors = [];
  const logs = [];
  const controller = createPreviewController({
    state,
    invoke: async () => {
      throw new Error("backend boom");
    },
    callbacks: {
      onLoadingError: () => errors.push("error"),
      onLog: (message, level) => logs.push({ message, level }),
    },
  });
  await controller.loadCurrentPagePreview();
  assert.deepEqual(errors, ["error"]);
  assert.equal(logs.length, 1);
  assert.equal(logs[0].level, "error");
  assert.match(logs[0].message, /^\[プレビュー失敗\] scan\.pdf P\.1: Error: backend boom$/);
});

test("controller ignores missing queue items, non-matching pages, and missing invoke", async () => {
  const state = createState();
  const controller = createPreviewController({ state, invoke: async () => response(1) });
  await controller.loadCurrentPagePreview();
  state.queue = [createItem()];
  state.selectedPath = state.queue[0].path;
  state.currentPage = 9;
  await controller.loadCurrentPagePreview();
  const noInvoke = createPreviewController({
    state: createState({ queue: [createItem()], selectedPath: "/tmp/scan.pdf" }),
    invoke: undefined,
  });
  await noInvoke.loadCurrentPagePreview();
});


test("Compare preview fetches Before/After pair, caches per output page/signature, and falls back to Before", async () => {
  const state = createState({ previewMode: "compare" });
  const item = createItem("/tmp/spread.pdf", ["split", "keep"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const calls = [];
  const rendered = [];
  const invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    return {
      pageNumber: args.outputPageNumber,
      before: response(args.outputPageNumber),
      after: { ...response(args.outputPageNumber), dataUrl: `after-${args.outputPageNumber}` },
    };
  };
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: {
      onCompareRender: (res, _item, _pageInfo) => rendered.push(res),
    },
  });
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "render_cleaned_comparison_preview");
  assert.equal(calls[0].args.outputPageNumber, 1);
  assert.equal(calls[0].args.maxWidth, DEFAULT_PREVIEW_RENDER_WIDTH);
  assert.equal(rendered.length, 1);
  assert.equal(state.previewBaseKey, comparisonBaseKeyForState(state, item, 1, 1));
  assert.equal(state.previewContext.effectiveMode, "compare");
  assert.equal(state.previewCache.size, 1);

  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 1, "cached comparison pair must not refetch");
  assert.equal(rendered.length, 2);

  state.selectedOutputPages[`${item.path}::1`] = 2;
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].args.outputPageNumber, 2);
  assert.match(state.previewBaseKey, /::compare::2::/);
  assert.equal(rendered.length, 3);

  state.selectedOutputPages[`${item.path}::1`] = 1;
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 2, "previous output page pair stays cached");
  assert.equal(rendered.length, 4);

  state.cleanControls = {
    ...createCleanState(),
    cleanModePages: { [item.path]: { 1: "mono" } },
  };
  await controller.loadCurrentPagePreview();
  assert.equal(calls.length, 3, "clean option change invalidates comparison signature");

  const dropped = createItem("/tmp/drop.pdf", ["drop"]);
  state.queue.push(dropped);
  state.selectedPath = dropped.path;
  await controller.loadCurrentPagePreview();
  assert.equal(calls.at(-1).cmd, "render_page_preview");
});

test("Compare preview discards stale output-page responses and debounces high-res pair fetches", async () => {
  const state = createState({ previewMode: "compare" });
  const item = createItem("/tmp/spread.pdf", ["split", "keep"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const first = createDeferred();
  const second = createDeferred();
  let call = 0;
  const calls = [];
  const invoke = (cmd, args) => {
    calls.push({ cmd, args });
    call += 1;
    return call === 1 ? first.promise : second.promise;
  };
  const rendered = [];
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: {
      onCompareRender: (res) => {
        rendered.push(res.pageNumber);
        state.previewPageSize = {
          widthPt: res.after.pageWidthPt,
          heightPt: res.after.pageHeightPt,
          hasPhysicalSize: true,
        };
      },
    },
  });
  const pendingFirst = controller.loadCurrentPagePreview();
  state.selectedOutputPages[`${item.path}::1`] = 2;
  const pendingSecond = controller.loadCurrentPagePreview();
  second.resolve({
    pageNumber: 2,
    before: response(2),
    after: { ...response(2), dataUrl: "after-2" },
  });
  await pendingSecond;
  first.resolve({
    pageNumber: 1,
    before: response(1),
    after: { ...response(1), dataUrl: "after-1" },
  });
  await pendingFirst;
  assert.deepEqual(rendered, [2], "only the latest comparison response may render");
  assert.equal(calls[0].args.outputPageNumber, 1);
  assert.equal(calls[1].args.outputPageNumber, 2);

  const scheduler = createScheduler();
  const timerCalls = [];
  const highRes = [];
  const hiController = createPreviewController({
    state,
    invoke: async (cmd, args) => {
      timerCalls.push({ cmd, args });
      return {
        pageNumber: args.outputPageNumber,
        before: response(args.outputPageNumber, args.maxWidth),
        after: {
          ...response(args.outputPageNumber, args.maxWidth),
          dataUrl: `hi-${args.maxWidth}`,
        },
      };
    },
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    callbacks: {
      onCompareRender: () => {},
      onCompareHighRes: (res, baseKey, bucket) => {
        highRes.push({ res, baseKey, bucket });
        state.previewRenderBucket = bucket;
      },
    },
  });
  const baseKey = state.previewBaseKey;
  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  state.previewPageSize = { widthPt: 400, heightPt: 600, hasPhysicalSize: true };
  state.previewRenderBucket = DEFAULT_PREVIEW_RENDER_WIDTH;
  assert.equal(state.previewMode, "compare");
  assert.equal(state.previewContext.effectiveMode, "compare");
  hiController.schedulePreviewHighRes();
  assert.equal(scheduler.pending().length, 1);
  await scheduler.runPending();
  assert.equal(timerCalls.length, 1);
  assert.equal(timerCalls[0].cmd, "render_cleaned_comparison_preview");
  assert.equal(timerCalls[0].args.outputPageNumber, 2);
  assert.equal(timerCalls[0].args.maxWidth, 1600);
  assert.equal(highRes.length, 1);
  assert.equal(highRes[0].baseKey, baseKey);
  assert.equal(highRes[0].bucket, 1600);
  assert.equal(state.previewCache.has(`${baseKey}::w1600`), true);

  // Cached high-res response is reused without another IPC.
  state.previewRenderBucket = DEFAULT_PREVIEW_RENDER_WIDTH;
  hiController.schedulePreviewHighRes();
  await scheduler.runPending();
  assert.equal(timerCalls.length, 1);
  assert.equal(highRes.length, 2);
  assert.equal(highRes[1].bucket, 1600);
});

test("bounded preview cache evicts oldest entries and chars while preserving active keys", () => {
  const cache = createBoundedPreviewCache({ maxEntries: 3, maxChars: 10 });
  cache.set("a", "1111");
  cache.set("b", "2222");
  cache.set("c", "3333");
  assert.equal(cache.has("a"), false, "oldest entry is evicted when char budget overflows");
  assert.equal(cache.has("b"), true);
  assert.equal(cache.has("c"), true);
  assert.ok(cache.totalChars <= 10);

  cache.set("d", "55555");
  assert.equal(cache.has("b"), false, "next oldest entry is evicted to stay in budget");
  assert.equal(cache.has("c"), true);
  assert.equal(cache.has("d"), true);
  assert.ok(cache.totalChars <= 10);

  const active = createBoundedPreviewCache({ maxEntries: 2, maxChars: 1000 });
  active.set("old", "123");
  active.set("current", "123");
  active.set("new", "123", { preserveKeys: ["current", "new"] });
  assert.equal(active.has("old"), false);
  assert.equal(active.has("current"), true, "active key must survive eviction");
  assert.equal(active.has("new"), true, "newly written key must survive eviction");
  assert.equal(active.size, 2);

  // Renders are not blocked if a single response exceeds the cache budget.
  const tiny = createBoundedPreviewCache({ maxEntries: 2, maxChars: 4 });
  tiny.set("huge", "12345");
  assert.equal(tiny.size, 0);
  tiny.set("ok", "1234");
  assert.equal(tiny.has("ok"), true);

  active.delete("current");
  assert.equal(active.has("current"), false);
  active.clear();
  assert.equal(active.size, 0);
  assert.equal(active.totalChars, 0);
});

test("preview controller bounds its cache and keeps the current key", async () => {
  const state = createState({
    previewCache: createBoundedPreviewCache({ maxEntries: 2, maxChars: 10_000 }),
  });
  const item = createItem("/tmp/bounded.pdf", ["keep", "keep", "keep"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const invoke = async (_cmd, args) => response(args.pageNumber ?? 1);

  const controller = createPreviewController({ state, invoke });
  await controller.loadCurrentPagePreview();
  const key1 = `${item.path}::1::before::w${DEFAULT_PREVIEW_RENDER_WIDTH}`;
  assert.equal(state.previewCache.has(key1), true, "first rendered key is cached");

  state.currentPage = 2;
  await controller.loadCurrentPagePreview();
  const key2 = `${item.path}::2::before::w${DEFAULT_PREVIEW_RENDER_WIDTH}`;
  state.currentPage = 3;
  await controller.loadCurrentPagePreview();
  const key3 = `${item.path}::3::before::w${DEFAULT_PREVIEW_RENDER_WIDTH}`;
  assert.equal(state.previewCache.size, 2);
  assert.equal(state.previewCache.has(key1), false, "oldest entry is evicted");
  assert.equal(state.previewCache.has(key2), true);
  assert.equal(state.previewCache.has(key3), true, "current key stays cached");
  assert.equal(state.previewBaseKey, `${item.path}::3::before`);

  controller.removePathFromCache(item.path);
  assert.equal(state.previewCache.size, 0, "path removal clears all bounded entries for the path");
  state.currentPage = 1;
  await controller.loadCurrentPagePreview();
  assert.equal(state.previewCache.size, 1);
  controller.clearCache();
  assert.equal(state.previewCache.size, 0);
});

test("stale load responses do not render or pollute the preview cache", async () => {
  const state = createState({ previewMode: "after" });
  const item = createItem("/tmp/spread.pdf", ["split", "split"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const first = createDeferred();
  const second = createDeferred();
  let call = 0;
  const invoke = () => {
    call += 1;
    return call === 1 ? first.promise : second.promise;
  };
  const rendered = [];
  const controller = createPreviewController({
    state,
    invoke,
    callbacks: {
      onAfterRender: (responses) => {
        rendered.push(responses.map((r) => r.pageNumber));
        state.previewAfterState = {
          layout: "row",
          slots: responses.map((r) => ({
            pageNumber: r.pageNumber,
            outputPageNumber: r.pageNumber,
            pageSize: {
              widthPt: r.pageWidthPt,
              heightPt: r.pageHeightPt,
              hasPhysicalSize: true,
            },
            bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
            baseKey: `slot-${r.pageNumber}`,
          })),
        };
      },
    },
  });
  const pendingFirst = controller.loadCurrentPagePreview();
  state.currentPage = 2;
  const pendingSecond = controller.loadCurrentPagePreview();
  second.resolve([response(3), response(4)]);
  await pendingSecond;
  first.resolve([response(1), response(2)]);
  await pendingFirst;
  assert.deepEqual(rendered, [[3, 4]], "only the latest After request may render");
  const keys = [...state.previewCache.keys()];
  assert.ok(
    keys.every((key) => !key.includes("::1::after::")),
    "stale After response must not write cache entries"
  );
  assert.equal(keys.filter((key) => key.includes("::2::after::")).length, 2);
});

test("stale After high-res responses are discarded after mode switch", async () => {
  const state = createState({ previewMode: "after" });
  const item = createItem("/tmp/spread.pdf", ["split"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const scheduler = createScheduler();
  const hiRes = createDeferred();
  const highResEvents = [];
  const calls = [];

  const invoke = (cmd, args) => {
    calls.push({ cmd, args });
    if (
      cmd === "render_cleaned_pages_preview" &&
      args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH
    ) {
      return hiRes.promise;
    }
    if (cmd === "render_cleaned_pages_preview") {
      return Promise.resolve(
        args.outputPageNumbers.map((n) => response(n, args.maxWidth))
      );
    }
    return Promise.resolve(response(args.pageNumber ?? 1, args.maxWidth));
  };
  const controller = createPreviewController({
    state,
    invoke,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    getDevicePixelRatio: () => 2,
    callbacks: {
      onAfterRender: (responses, slotSpec) => {
        state.previewAfterState = {
          layout: slotSpec.layout,
          slots: slotSpec.slots.map((slot, idx) => ({
            ...slot,
            pageSize: {
              widthPt: responses[idx].pageWidthPt,
              heightPt: responses[idx].pageHeightPt,
              hasPhysicalSize: true,
            },
            bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
            baseKey: afterSlotBaseKeyForState(state, item, 1, slot.outputPageNumber),
          })),
          selectedOutputPage: slotSpec.slots[0]?.outputPageNumber ?? null,
        };
      },
      onHighResAfter: (responses) => highResEvents.push(responses),
    },
  });
  await controller.loadCurrentPagePreview();
  const slot = state.previewAfterState.slots[0];
  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  controller.schedulePreviewHighRes();
  const timer = scheduler.pending()[0];
  const highResRun = timer.fn();
  await Promise.resolve();

  const hiCall = calls.find(
    (c) => c.cmd === "render_cleaned_pages_preview" && c.args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH
  );
  assert.ok(hiCall);
  state.previewMode = "before";
  state.previewZoom = { ...state.previewZoom, mode: "fit" };
  await controller.loadCurrentPagePreview();
  hiRes.resolve([response(1, hiCall.args.maxWidth)]);
  await highResRun;

  assert.deepEqual(highResEvents, [], "stale After high-res must not reach the callback");
  const hiKey = `${slot.baseKey}::w${hiCall.args.maxWidth}`;
  assert.equal(state.previewCache.has(hiKey), false, "stale high-res must not pollute cache");
});

test("stale Before high-res responses are discarded after mode switch", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const scheduler = createScheduler();
  const hiRes = createDeferred();
  const highResEvents = [];
  const calls = [];

  const invoke = (cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === "render_page_preview" && args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH) {
      return hiRes.promise;
    }
    if (cmd === "render_cleaned_comparison_preview") {
      return Promise.resolve({
        pageNumber: args.outputPageNumber,
        before: response(1, args.maxWidth),
        after: { ...response(1, args.maxWidth), dataUrl: "after" },
      });
    }
    return Promise.resolve(response(args.pageNumber ?? 1, args.maxWidth));
  };
  const controller = createPreviewController({
    state,
    invoke,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    getDevicePixelRatio: () => 2,
    callbacks: {
      onBeforeRender: (res) => {
        state.previewPageSize = {
          widthPt: res.pageWidthPt,
          heightPt: res.pageHeightPt,
          hasPhysicalSize: true,
        };
      },
      onHighResBefore: (res) => highResEvents.push(res),
    },
  });
  await controller.loadCurrentPagePreview();
  const initialBaseKey = state.previewBaseKey;
  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  controller.schedulePreviewHighRes();
  const highResRun = scheduler.pending()[0].fn();
  await Promise.resolve();

  state.previewMode = "compare";
  state.previewZoom = { ...state.previewZoom, mode: "fit" };
  await controller.loadCurrentPagePreview();
  hiRes.resolve(response(1, 3200));
  await highResRun;

  assert.deepEqual(highResEvents, [], "stale Before high-res must not reach the callback");
  const hiCall = calls.find(
    (c) => c.cmd === "render_page_preview" && c.args.maxWidth > DEFAULT_PREVIEW_RENDER_WIDTH
  );
  assert.ok(hiCall);
  assert.equal(
    state.previewCache.has(`${initialBaseKey}::w${hiCall.args.maxWidth}`),
    false,
    "stale high-res must not write into the cache"
  );
});

test("Compare preview failures report loading error and log without throwing", async () => {
  const state = createState({ previewMode: "compare" });
  const item = createItem("/tmp/spread.pdf", ["split", "keep"]);
  state.queue = [item];
  state.selectedPath = item.path;
  const errors = [];
  const logs = [];
  const controller = createPreviewController({
    state,
    invoke: async () => {
      throw new Error("compare boom");
    },
    callbacks: {
      onLoadingError: () => errors.push("error"),
      onLog: (message, level) => logs.push({ message, level }),
    },
  });
  await controller.loadCurrentPagePreview();
  assert.deepEqual(errors, ["error"]);
  assert.equal(logs.length, 1);
  assert.equal(logs[0].level, "error");
  assert.match(logs[0].message, /^\[プレビュー失敗\] scan\.pdf P\.1: Error: compare boom$/);
});

test("all three preview modes share cache hit/miss callback ordering and invoke payloads", async () => {
  async function runMode(mode) {
    const state = createState({ previewMode: mode });
    const item = createItem("/tmp/modes.pdf", ["split", "keep"]);
    state.queue = [item];
    state.selectedPath = item.path;
    const events = [];
    const calls = [];
    const invoke = async (cmd, args) => {
      calls.push({ cmd, args });
      events.push(["invoke", cmd]);
      if (cmd === "render_cleaned_pages_preview") {
        return args.outputPageNumbers.map((n) => response(n));
      }
      if (cmd === "render_cleaned_comparison_preview") {
        return {
          pageNumber: args.outputPageNumber,
          before: response(args.outputPageNumber),
          after: { ...response(args.outputPageNumber), dataUrl: "after" },
        };
      }
      return response(args.pageNumber, args.maxWidth);
    };
    const controller = createPreviewController({
      state,
      invoke,
      callbacks: {
        onPreviewRequestStarted: (_it, pg) => events.push(["started", pg.pageNumber]),
        onLoading: (_it, pg) => events.push(["loading", pg.pageNumber]),
        onBeforeRender: (res) => events.push(["before", res.pageNumber]),
        onAfterRender: (responses) => events.push(["after", responses.length]),
        onCompareRender: (res) => events.push(["compare", res.pageNumber]),
      },
    });
    await controller.loadCurrentPagePreview();
    const firstEvents = events.slice();
    const firstCalls = calls.length;
    events.length = 0;
    await controller.loadCurrentPagePreview();
    return { state, item, calls, firstEvents, secondEvents: events.slice(), firstCalls };
  }

  const before = await runMode("before");
  assert.deepEqual(before.calls[0], {
    cmd: "render_page_preview",
    args: { path: before.item.path, pageNumber: 1, maxWidth: DEFAULT_PREVIEW_RENDER_WIDTH },
  });
  assert.deepEqual(before.firstEvents, [
    ["started", 1],
    ["loading", 1],
    ["invoke", "render_page_preview"],
    ["before", 1],
  ]);
  assert.deepEqual(before.secondEvents, [
    ["started", 1],
    ["before", 1],
  ]);
  assert.equal(before.state.previewBaseKey, `${before.item.path}::1::before`);
  assert.equal(
    before.state.previewCache.has(
      `${before.item.path}::1::before::w${DEFAULT_PREVIEW_RENDER_WIDTH}`
    ),
    true
  );

  const compare = await runMode("compare");
  assert.equal(compare.calls[0].cmd, "render_cleaned_comparison_preview");
  assert.deepEqual(compare.calls[0].args, {
    path: compare.item.path,
    outputPageNumber: 1,
    options: compare.state.options,
    pageOverrides: compare.item.overrides,
    cleanOverrides: { rotatePages: {}, pageOverrides: {} },
    maxWidth: DEFAULT_PREVIEW_RENDER_WIDTH,
  });
  assert.deepEqual(compare.firstEvents, [
    ["started", 1],
    ["loading", 1],
    ["invoke", "render_cleaned_comparison_preview"],
    ["compare", 1],
  ]);
  assert.deepEqual(compare.secondEvents, [
    ["started", 1],
    ["compare", 1],
  ]);
  assert.equal(
    compare.state.previewBaseKey,
    comparisonBaseKeyForState(compare.state, compare.item, 1, 1)
  );

  const after = await runMode("after");
  assert.equal(after.calls[0].cmd, "render_cleaned_pages_preview");
  assert.deepEqual(after.calls[0].args, {
    path: after.item.path,
    outputPageNumbers: [1, 2],
    options: after.state.options,
    pageOverrides: after.item.overrides,
    cleanOverrides: { rotatePages: {}, pageOverrides: {} },
    maxWidth: DEFAULT_PREVIEW_RENDER_WIDTH,
  });
  assert.deepEqual(after.firstEvents, [
    ["started", 1],
    ["loading", 1],
    ["invoke", "render_cleaned_pages_preview"],
    ["after", 2],
  ]);
  assert.deepEqual(after.secondEvents, [
    ["started", 1],
    ["after", 2],
  ]);
  assert.match(after.state.previewBaseKey, /::1::after::/);
});

test("resetPreviewState and cancelPendingPreview invalidate requests while preserving After-state semantics", async () => {
  const state = createState();
  const item = createItem();
  state.queue = [item];
  state.selectedPath = item.path;
  const scheduler = createScheduler();
  const deferred = createDeferred();
  let renders = 0;
  const controller = createPreviewController({
    state,
    invoke: () => deferred.promise,
    setTimeoutFn: scheduler.setTimeoutFn,
    clearTimeoutFn: scheduler.clearTimeoutFn,
    callbacks: {
      onBeforeRender: () => {
        renders += 1;
      },
    },
  });
  const pending = controller.loadCurrentPagePreview();
  state.previewAfterState = { layout: "row", slots: [] };
  state.previewPageSize = { widthPt: 100, heightPt: 200, hasPhysicalSize: true };
  controller.cancelPendingPreview();
  assert.equal(state.previewBaseKey, null);
  assert.equal(state.previewContext, null);
  assert.deepEqual(state.previewAfterState, { layout: "row", slots: [] });
  assert.deepEqual(state.previewPageSize, { widthPt: 100, heightPt: 200, hasPhysicalSize: true });
  deferred.resolve(response(1));
  await pending;
  assert.equal(renders, 0, "cancelled in-flight request must not render");

  state.previewZoom = { ...state.previewZoom, mode: "manual", percent: 300 };
  state.previewBaseKey = "base";
  state.previewContext = { path: item.path, pageNumber: 1, effectiveMode: "before" };
  state.previewPageSize = { widthPt: 400, heightPt: 600, hasPhysicalSize: true };
  state.previewRenderBucket = 1;
  controller.schedulePreviewHighRes();
  assert.equal(scheduler.pending().length, 1);
  controller.resetPreviewState();
  assert.equal(scheduler.pending().length, 0, "reset must clear the high-res timer");
  assert.equal(state.previewBaseKey, null);
  assert.equal(state.previewContext, null);
  assert.equal(state.previewAfterState, null);
  assert.deepEqual(state.previewPageSize, {
    widthPt: 0,
    heightPt: 0,
    hasPhysicalSize: false,
  });

  state.previewPageSize = { widthPt: 300, heightPt: 400, hasPhysicalSize: true };
  controller.resetPreviewState({ resetPageSize: false });
  assert.deepEqual(state.previewPageSize, { widthPt: 300, heightPt: 400, hasPhysicalSize: true });
});
