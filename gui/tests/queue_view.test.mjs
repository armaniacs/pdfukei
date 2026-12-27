import assert from "node:assert/strict";
import test from "node:test";

import { createCleanState } from "../dist/clean_controls.js";
import {
  appendPdfPaths,
  createQueueView,
  formatDirectionStatus,
  formatQueueItemMeta,
  selectedItemFromState,
  selectedPageFromState,
} from "../dist/queue_view.js";

function makeMockElement(tagName = "div") {
  const listeners = new Map();
  const classSet = new Set();
  const attrs = new Map();
  let html = "";
  const node = {
    tagName: tagName.toUpperCase(),
    textContent: "",
    get innerHTML() {
      return html;
    },
    set innerHTML(val) {
      html = String(val);
      if (html === "") node.children = [];
    },
    get className() {
      return [...classSet].join(" ");
    },
    set className(val) {
      classSet.clear();
      for (const n of String(val).split(/\s+/).filter(Boolean)) classSet.add(n);
    },
    title: "",
    value: "",
    type: "",
    disabled: false,
    children: [],
    classList: {
      add(...names) {
        for (const n of names) classSet.add(n);
      },
      remove(...names) {
        for (const n of names) classSet.delete(n);
      },
      contains(name) {
        return classSet.has(name);
      },
      toggle(name, force) {
        const next = force === undefined ? !classSet.has(name) : Boolean(force);
        if (next) classSet.add(name);
        else classSet.delete(name);
        return next;
      },
    },
    setAttribute(name, val) {
      attrs.set(name, String(val));
    },
    getAttribute(name) {
      return attrs.get(name) ?? null;
    },
    appendChild(child) {
      this.children.push(child);
      return child;
    },
    append(...children) {
      this.children.push(...children);
    },
    replaceChildren(...children) {
      this.children = [...children];
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    dispatch(type, event = {}) {
      const ev = {
        target: this,
        stopPropagation() {},
        ...event,
      };
      for (const fn of listeners.get(type) ?? []) {
        fn(ev);
      }
    },
    querySelector(sel) {
      if (sel.startsWith(".")) {
        const cls = sel.slice(1);
        return findFirst(this, (node) => node.classList?.contains(cls));
      }
      return findFirst(this, (node) => node.tagName === sel.toUpperCase());
    },
  };
  return node;
}

function findFirst(root, predicate) {
  for (const child of root.children ?? []) {
    if (predicate(child)) return child;
    const nested = findFirst(child, predicate);
    if (nested) return nested;
  }
  return null;
}

function makeHarness(overrides = {}) {
  const events = [];
  const logs = [];
  const state = {
    queue: [],
    selectedPath: null,
    currentPage: 1,
    busy: false,
    options: { directionMode: "auto" },
    textDecisions: {},
    cleanControls: createCleanState(),
    selectedOutputPages: {},
    dewarpEstimates: new Map(),
    previewComparePos: 75,
    ...overrides.state,
  };
  const el = {
    queueCount: makeMockElement("span"),
    btnClearQueue: makeMockElement("button"),
    btnRun: makeMockElement("button"),
    fileQueue: makeMockElement("ul"),
    directionStatus: makeMockElement("div"),
    ...overrides.el,
  };
  const documentRef = {
    createElement: (tag) => makeMockElement(tag),
  };
  const inspectionController = overrides.inspectionController ?? {
    async ensureInspected(item) {
      events.push(["ensureInspected", item.path]);
      item.inspection = {
        inputPages: 4,
        outputPages: 6,
        effectiveRtl: true,
        directionReason: "自動判定: 右開き",
        pages: [{ pageNumber: 1 }],
      };
      item.status = "ready";
      item.inspectionInvalidated = false;
      return { applied: true };
    },
    invalidateItem(item) {
      events.push(["invalidateItem", item.path]);
    },
    cancelReinspect() {
      events.push(["cancelReinspect"]);
    },
    invalidateAll() {
      events.push(["invalidateAll"]);
    },
  };
  const speculativeScheduler = overrides.speculativeScheduler ?? {
    cancelForPath(path) {
      events.push(["cancelForPath", path]);
    },
    cancelAll() {
      events.push(["cancelAll"]);
    },
  };
  const previewController = overrides.previewController ?? {
    removePathFromCache(path) {
      events.push(["removePathFromCache", path]);
    },
    clearCache() {
      events.push(["clearCache"]);
    },
  };
  const callbacks = {
    refreshSuggestProgress: () => events.push(["refreshSuggestProgress"]),
    updatePreviewControls: () => events.push(["updatePreviewControls"]),
    loadCurrentPagePreview: async () => events.push(["loadCurrentPagePreview"]),
    clearPreview: () => events.push(["clearPreview"]),
    ...overrides.callbacks,
  };
  const invoke = overrides.invoke ?? (async (cmd, args) => events.push(["invoke", cmd, args]));
  const queueView = createQueueView({
    state,
    el,
    invoke,
    isWindows: overrides.isWindows ?? false,
    appendLog: (msg, kind) => logs.push({ msg, kind }),
    inspectionController,
    speculativeScheduler,
    previewController,
    callbacks,
    documentRef,
  });
  return { queueView, state, el, events, logs };
}

test("formatDirectionStatus covers manual overrides, inspection reason, and fallback", () => {
  assert.equal(
    formatDirectionStatus(null, "rtl"),
    "手動指定: 右開き（縦書き・漫画: 右 → 左）"
  );
  assert.equal(
    formatDirectionStatus(null, "ltr"),
    "手動指定: 左開き（横書き: 左 → 右）"
  );
  assert.equal(
    formatDirectionStatus({ inspection: { directionReason: "縦書き本文" } }, "auto"),
    "縦書き本文"
  );
  assert.equal(
    formatDirectionStatus(null, "auto"),
    "PDFを読み込むと縦書き・横書きを自動判定します"
  );
});

test("formatQueueItemMeta formats error, inspecting, done, inspected, and queued items", () => {
  assert.equal(formatQueueItemMeta({ error: "broken", overrides: {} }), "エラー: broken");
  assert.equal(formatQueueItemMeta({ status: "inspecting", overrides: {} }), "判定中…");
  assert.equal(formatQueueItemMeta({ status: "queued", overrides: {} }), "待機中");
  assert.equal(
    formatQueueItemMeta({
      status: "done",
      overrides: { 1: "split" },
      inspection: { inputPages: 2, outputPages: 3, textLayer: { pagesWithText: 1 } },
    }),
    "完了: 2p → 3p / 手動1p / テキスト 1p"
  );
  assert.equal(
    formatQueueItemMeta(
      {
        status: "ready",
        overrides: {},
        inspection: { inputPages: 5, outputPages: 8, effectiveRtl: false },
      },
      "rtl"
    ),
    "5p → 8p (右開き)"
  );
  assert.equal(
    formatQueueItemMeta(
      {
        status: "ready",
        overrides: {},
        inspection: { inputPages: 5, outputPages: 8, effectiveRtl: true },
      },
      "ltr"
    ),
    "5p → 8p (左開き)"
  );
});

test("appendPdfPaths filters non-PDFs, deduplicates, and returns first added path", () => {
  const state = { queue: [] };
  assert.equal(appendPdfPaths(state, ["/tmp/note.txt", 42, null]), null);
  assert.equal(state.queue.length, 0);

  const first = appendPdfPaths(state, [
    "/tmp/ignore.png",
    "/tmp/books/a.PDF",
    "C:\\scans\\b.pdf",
    "/tmp/books/a.PDF",
  ]);
  assert.equal(first, "/tmp/books/a.PDF");
  assert.deepEqual(
    state.queue.map((item) => ({ path: item.path, name: item.name, status: item.status })),
    [
      { path: "/tmp/books/a.PDF", name: "a.PDF", status: "queued" },
      { path: "C:\\scans\\b.pdf", name: "b.pdf", status: "queued" },
    ]
  );
  assert.equal(appendPdfPaths(state, ["/tmp/books/a.PDF"]), null);
  assert.equal(state.queue.length, 2);
});

test("selectedItemFromState and selectedPageFromState follow selection and pageNumber", () => {
  const page2 = { pageNumber: 2 };
  const state = {
    queue: [{ path: "/tmp/a.pdf", inspection: { pages: [{ pageNumber: 1 }, page2] } }],
    selectedPath: "/tmp/a.pdf",
    currentPage: 2,
  };
  const item = selectedItemFromState(state);
  assert.equal(item.path, "/tmp/a.pdf");
  assert.equal(selectedPageFromState(state, item), page2);
});

test("renderQueue handles empty queue, output reveal, text decision select, and removal", () => {
  const { queueView, state, el, events } = makeHarness({ isWindows: true });
  queueView.renderQueue();
  assert.equal(el.queueCount.textContent, "(0)");
  assert.equal(el.btnClearQueue.disabled, true);
  assert.equal(el.btnRun.disabled, true);
  assert.equal(el.fileQueue.children.length, 1);
  assert.equal(el.fileQueue.children[0].className, "queue-empty");

  state.queue = [
    {
      path: "/tmp/a.pdf",
      name: "a.pdf",
      status: "done",
      overrides: {},
      outputPath: "/tmp/out/a_split.pdf",
      error: null,
      inspection: {
        inputPages: 2,
        outputPages: 4,
        effectiveRtl: true,
        textLayer: { pagesWithText: 2 },
        pages: [{ pageNumber: 1 }],
      },
    },
  ];
  state.selectedPath = "/tmp/a.pdf";
  queueView.renderQueue();

  assert.equal(el.queueCount.textContent, "(1)");
  assert.equal(el.btnClearQueue.disabled, false);
  const row = el.fileQueue.children[0];
  assert.equal(row.classList.contains("selected"), true);
  const revealBtn = row.querySelector(".text-action");
  assert.equal(revealBtn.textContent, "Explorer");
  revealBtn.dispatch("click");
  assert.deepEqual(events.at(-1), [
    "invoke",
    "reveal_in_finder",
    { path: "/tmp/out/a_split.pdf" },
  ]);

  const select = row.querySelector(".text-decision");
  select.dispatch("change", { target: { value: "replace" } });
  assert.equal(state.textDecisions["/tmp/a.pdf"], "replace");
  el.fileQueue.children[0].querySelector(".text-decision").dispatch("change", {
    target: { value: "auto" },
  });
  assert.equal("/tmp/a.pdf" in state.textDecisions, false);
});

test("addFiles selects and inspects first new PDF, and removeFile/clearQueue clean all caches", async () => {
  const { queueView, state, el, events } = makeHarness();
  await queueView.addFiles(["/tmp/skip.txt", "/tmp/a.pdf", "/tmp/b.pdf"]);
  assert.equal(state.selectedPath, "/tmp/a.pdf");
  assert.equal(state.previewComparePos, 50);
  assert.equal(el.directionStatus.textContent, "自動判定: 右開き");
  assert.ok(events.some(([kind, arg]) => kind === "ensureInspected" && arg === "/tmp/a.pdf"));
  assert.ok(events.some(([kind]) => kind === "updatePreviewControls"));
  assert.ok(events.some(([kind]) => kind === "loadCurrentPagePreview"));

  state.selectedOutputPages["/tmp/a.pdf::1"] = 2;
  state.selectedOutputPages["/tmp/b.pdf::1"] = 1;
  state.dewarpEstimates.set("/tmp/a.pdf::1::sig", {});
  state.dewarpEstimates.set("/tmp/b.pdf::1::sig", {});
  state.cleanControls.rotatePages["/tmp/a.pdf"] = { 1: 90 };

  queueView.removeFile("/tmp/a.pdf");
  assert.equal(state.selectedPath, "/tmp/b.pdf");
  assert.equal("/tmp/a.pdf::1" in state.selectedOutputPages, false);
  assert.equal("/tmp/b.pdf::1" in state.selectedOutputPages, true);
  assert.equal(state.dewarpEstimates.has("/tmp/a.pdf::1::sig"), false);
  assert.equal(state.dewarpEstimates.has("/tmp/b.pdf::1::sig"), true);
  assert.equal("/tmp/a.pdf" in state.cleanControls.rotatePages, false);
  assert.ok(events.some(([kind, arg]) => kind === "cancelForPath" && arg === "/tmp/a.pdf"));
  assert.ok(events.some(([kind, arg]) => kind === "invalidateItem" && arg === "/tmp/a.pdf"));
  assert.ok(events.some(([kind, arg]) => kind === "removePathFromCache" && arg === "/tmp/a.pdf"));

  events.length = 0;
  queueView.bindEvents();
  el.btnClearQueue.dispatch("click");
  assert.equal(state.queue.length, 0);
  assert.equal(state.selectedPath, null);
  assert.equal(state.dewarpEstimates.size, 0);
  assert.ok(events.some(([kind]) => kind === "cancelAll"));
  assert.ok(events.some(([kind]) => kind === "cancelReinspect"));
  assert.ok(events.some(([kind]) => kind === "invalidateAll"));
  assert.ok(events.some(([kind]) => kind === "clearCache"));
  assert.ok(events.some(([kind]) => kind === "clearPreview"));
});

test("selectFile ignores stale inspection settlement", async () => {
  const { queueView, state, events } = makeHarness({
    inspectionController: {
      async ensureInspected() {
        return { stale: true };
      },
      invalidateItem() {},
      cancelReinspect() {},
      invalidateAll() {},
    },
  });
  state.queue = [
    { path: "/tmp/a.pdf", name: "a.pdf", status: "queued", overrides: {}, inspection: null },
  ];
  await queueView.selectFile("/tmp/a.pdf");
  assert.equal(events.some(([kind]) => kind === "updatePreviewControls"), false);
  assert.equal(events.some(([kind]) => kind === "loadCurrentPagePreview"), false);
});
