import assert from "node:assert/strict";
import test from "node:test";

import { createCleanState } from "../dist/clean_controls.js";
import { DEFAULT_OPTIONS } from "../dist/settings.js";
import {
  VERDICT_STATUS,
  contentBoxRectStyle,
  createPageControls,
  inferPageAxis,
  pageAxisKeyFor,
  selectedOutputPageForState,
  verdictDisplayModel,
} from "../dist/page_controls.js";

function makeMockElement(tagName = "div", id = "") {
  const listeners = new Map();
  const classSet = new Set();
  const attrs = new Map();
  const props = new Map();
  const children = [];
  const node = {
    tagName: tagName.toUpperCase(),
    id,
    textContent: "",
    innerHTML: "",
    value: "",
    type: "",
    name: "",
    checked: false,
    disabled: false,
    hidden: false,
    dataset: {},
    parentElement: null,
    children,
    style: {
      setProperty(k, v) {
        props.set(k, String(v));
      },
      getPropertyValue(k) {
        return props.get(k) ?? "";
      },
    },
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
    setAttribute(k, v) {
      attrs.set(k, String(v));
    },
    getAttribute(k) {
      return attrs.get(k) ?? null;
    },
    appendChild(child) {
      if (child.parentElement && child.parentElement !== node) {
        const idx = child.parentElement.children.indexOf(child);
        if (idx >= 0) child.parentElement.children.splice(idx, 1);
      }
      child.parentElement = node;
      children.push(child);
      return child;
    },
    append(...items) {
      for (const item of items) node.appendChild(item);
    },
    replaceChildren(...items) {
      for (const c of children) c.parentElement = null;
      children.length = 0;
      for (const item of items) node.appendChild(item);
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    dispatch(type, event = {}) {
      const ev = { target: node, ...event };
      for (const fn of listeners.get(type) ?? []) {
        fn(ev);
      }
    },
    querySelector(sel) {
      if (sel === "legend") return children.find((c) => c.tagName === "LEGEND") ?? null;
      const radioMatch = sel.match(/^input\[name="([^"]+)"\]\[value="([^"]+)"\]$/);
      if (radioMatch) {
        return findFirst(
          node,
          (c) => c.tagName === "INPUT" && c.name === radioMatch[1] && c.value === radioMatch[2]
        );
      }
      return findFirst(node, (c) => c.tagName === sel.toUpperCase());
    },
    querySelectorAll(sel) {
      if (sel.startsWith(".")) {
        const cls = sel.slice(1);
        return findAll(node, (c) => c.classList?.contains(cls));
      }
      return [];
    },
  };
  return node;
}

function findFirst(root, pred) {
  for (const child of root.children ?? []) {
    if (pred(child)) return child;
    const hit = findFirst(child, pred);
    if (hit) return hit;
  }
  return null;
}

function findAll(root, pred, out = []) {
  for (const child of root.children ?? []) {
    if (pred(child)) out.push(child);
    findAll(child, pred, out);
  }
  return out;
}

function makeHarness({ item = null, previewMode = "before", filter = "all" } = {}) {
  const events = [];
  const state = {
    queue: item ? [item] : [],
    selectedPath: item?.path ?? null,
    currentPage: 1,
    filter,
    previewMode,
    previewComparePos: 65,
    previewAfterState: null,
    options: structuredClone(DEFAULT_OPTIONS),
    cleanControls: createCleanState(),
    selectedOutputPages: {},
    pageAxis: {},
  };
  const badgeStore = new Map();
  const pageNav = makeMockElement("div");
  const documentRef = {
    createElement: (tag) => makeMockElement(tag),
    getElementById: (id) => badgeStore.get(id) ?? null,
    querySelector: (sel) => (sel === ".page-nav" ? pageNav : null),
    querySelectorAll: () => [],
  };
  const origCreate = documentRef.createElement;
  documentRef.createElement = (tag) => {
    const node = origCreate(tag);
    Object.defineProperty(node, "id", {
      get: () => node._id ?? "",
      set: (v) => {
        node._id = v;
        if (v) badgeStore.set(v, node);
      },
    });
    return node;
  };
  const windowListeners = new Map();
  const windowRef = {
    addEventListener(type, fn) {
      if (!windowListeners.has(type)) windowListeners.set(type, []);
      windowListeners.get(type).push(fn);
    },
    removeEventListener() {},
    dispatch(type, ev) {
      for (const fn of windowListeners.get(type) ?? []) fn(ev);
    },
  };
  const legend = makeMockElement("legend");
  const pageOverrideGroup = makeMockElement("fieldset");
  pageOverrideGroup.appendChild(legend);
  const pageAxisGroup = makeMockElement("fieldset");
  for (const val of ["lr", "tb"]) {
    const input = makeMockElement("input");
    input.name = "page-axis";
    input.value = val;
    pageAxisGroup.appendChild(input);
  }
  const el = {
    summaryStrip: makeMockElement("div"),
    summaryFile: makeMockElement("span"),
    summaryCounts: makeMockElement("span"),
    pageFilterGroup: makeMockElement("fieldset"),
    pageSelect: makeMockElement("select"),
    btnPrevPage: makeMockElement("button"),
    btnNextPage: makeMockElement("button"),
    verdictBanner: makeMockElement("div"),
    verdictStatus: makeMockElement("span"),
    verdictReason: makeMockElement("span"),
    verdictMeta: makeMockElement("span"),
    pageOverrideGroup,
    pageAxisGroup,
    previewModeGroup: makeMockElement("fieldset"),
    previewCanvasWrap: makeMockElement("div"),
    previewImg: makeMockElement("img"),
    afterSpreadWrap: makeMockElement("div"),
    previewLoading: makeMockElement("div"),
    previewEmpty: makeMockElement("div"),
    splitOverlay: makeMockElement("div"),
    overlapBand: makeMockElement("div"),
    dropMask: makeMockElement("div"),
    cropMarkTop: makeMockElement("div"),
    splitLine: makeMockElement("div"),
    cropMarkBottom: makeMockElement("div"),
    badgeLeft: makeMockElement("span"),
    badgeRight: makeMockElement("span"),
    cleanPageControls: Object.assign(makeMockElement("details"), { open: false }),
    cleanPageControlsBadge: makeMockElement("span"),
    cleanPageControlsOutputHint: makeMockElement("span"),
    outputPageSelectRow: makeMockElement("div"),
    outputPageSelect: makeMockElement("select"),
    cleanRotationLabel: makeMockElement("span"),
    optCleanPageDisable: makeMockElement("input"),
    optCleanPageMode: makeMockElement("select"),
    optDewarpPageMode: makeMockElement("select"),
    btnCleanBoxReset: makeMockElement("button"),
    btnDewarpReset: makeMockElement("button"),
    btnCleanRotateLeft: makeMockElement("button"),
    btnCleanRotateRight: makeMockElement("button"),
    cleanBoxOverlay: makeMockElement("div"),
    cleanBoxRect: makeMockElement("div"),
    dewarpOverlay: makeMockElement("div"),
  };
  el.previewCanvasWrap.appendChild(el.cleanBoxOverlay);
  el.previewCanvasWrap.appendChild(el.dewarpOverlay);

  const previewLayout = {
    finishPreviewPan: () => events.push(["finishPreviewPan"]),
    hideComparisonStage: () => events.push(["hideComparisonStage"]),
    updateComparisonPosition: (v) => events.push(["updateComparisonPosition", v]),
    updatePreviewZoomControls: () => events.push(["updatePreviewZoomControls"]),
  };
  const dewarpOverlay = {
    hideDewarpOverlay: () => events.push(["hideDewarpOverlay"]),
    refreshDewarpOverlay: (it, pg) => events.push(["refreshDewarpOverlay", it.path, pg.pageNumber]),
    displayedDewarpMesh: () => null,
  };
  const previewController = {
    resetPreviewState: () => events.push(["resetPreviewState"]),
    cancelPendingPreview: () => events.push(["cancelPendingPreview"]),
    loadCurrentPagePreview: () => events.push(["loadCurrentPagePreview"]),
  };
  const speculativeScheduler = {
    cancelForPath: () => events.push(["cancelForPath"]),
    schedule: () => events.push(["schedule"]),
  };
  const controls = createPageControls({
    state,
    el,
    previewLayout,
    dewarpOverlay,
    previewController,
    speculativeScheduler,
    selectedItem: () => state.queue.find((q) => q.path === state.selectedPath),
    selectedPage: (it) =>
      (it ?? state.queue.find((q) => q.path === state.selectedPath))?.inspection?.pages.find(
        (p) => p.pageNumber === state.currentPage
      ),
    renderQueue: () => events.push(["renderQueue"]),
    scheduleReinspect: () => events.push(["scheduleReinspect"]),
    documentRef,
    windowRef,
  });
  return { controls, state, el, events, pageNav, documentRef, windowRef };
}

function makeSampleItem() {
  return {
    path: "/tmp/book.pdf",
    name: "book.pdf",
    overrides: {},
    inspection: {
      fileName: "book.pdf",
      inputPages: 2,
      outputPages: 3,
      splitCount: 1,
      droppedCount: 0,
      effectiveRtl: true,
      textLayer: { pages: [{ sourceInputPage: 2, outputPageNumber: 3 }] },
      pages: [
        {
          pageNumber: 1,
          autoAction: "split",
          action: "split",
          manualOverride: null,
          shouldSplit: true,
          reasonText: "横長かつノド検出",
          rightHalfBlank: true,
          displayWidth: 842.4,
          displayHeight: 595.2,
          aspectRatio: 1.42,
          rotationDegrees: 0,
        },
        {
          pageNumber: 2,
          autoAction: "keep",
          action: "keep",
          manualOverride: null,
          shouldSplit: false,
          reasonText: "単ページ",
          displayWidth: 595,
          displayHeight: 842,
          aspectRatio: 0.71,
          rotationDegrees: 90,
        },
      ],
    },
  };
}

test("VERDICT_STATUS and verdictDisplayModel cover all verdicts, blanks, and overrides", () => {
  assert.equal(VERDICT_STATUS.get("drop")[1], "ページ削除");
  assert.equal(VERDICT_STATUS.get("left")[1], "左のみ出力（右削除）");
  assert.equal(VERDICT_STATUS.get("right")[1], "右のみ出力（左削除）");
  assert.equal(VERDICT_STATUS.get("top")[1], "上のみ出力（下削除）");
  assert.equal(VERDICT_STATUS.get("bottom")[1], "下のみ出力（上削除）");
  assert.equal(VERDICT_STATUS.get("split_tb")[1], "上下2分割対象");
  assert.equal(VERDICT_STATUS.get("split")[1], "2分割対象");

  const splitModel = verdictDisplayModel(makeSampleItem().inspection.pages[0]);
  assert.equal(splitModel.statusText, "2分割対象");
  assert.equal(splitModel.reasonText, "横長かつノド検出（右半分はほぼ白紙）");
  assert.equal(splitModel.metaText, "842×595pt / 比率 1.42");
  assert.equal(splitModel.overrideVal, "auto");

  const tbModel = verdictDisplayModel({
    action: "split_tb",
    reasonText: "縦長見開き",
    topHalfBlank: true,
    displayWidth: 400,
    displayHeight: 900,
    aspectRatio: 0.44,
    rotationDegrees: 180,
  });
  assert.equal(tbModel.reasonText, "縦長見開き（上半分はほぼ白紙）");
  assert.equal(tbModel.metaText, "400×900pt / 比率 0.44 / 回転 180°");

  const manualModel = verdictDisplayModel({
    action: "keep",
    manualOverride: "keep",
    reasonText: "ignored",
    displayWidth: 500,
    displayHeight: 700,
    aspectRatio: 0.71,
    rotationDegrees: 0,
  });
  assert.equal(manualModel.statusText, "単ページ維持");
  assert.equal(manualModel.reasonText, "手動指定により単ページ維持");
  assert.equal(manualModel.overrideVal, "keep");
});

test("pure axis, key, selected output page, and content box style helpers", () => {
  assert.equal(pageAxisKeyFor("/tmp/a.pdf", 3), "/tmp/a.pdf::3");
  assert.equal(
    inferPageAxis({ manualOverride: "split_tb", displayWidth: 800, displayHeight: 600 }, "auto", null),
    "tb"
  );
  assert.equal(
    inferPageAxis({ manualOverride: null, displayWidth: 800, displayHeight: 600 }, "auto", "lr"),
    "lr"
  );
  const item = makeSampleItem();
  const state = { selectedOutputPages: { "/tmp/book.pdf::1": 2 } };
  assert.equal(selectedOutputPageForState(state, item, item.inspection.pages[0]), 2);
  assert.deepEqual(contentBoxRectStyle({ x0: 0.125, y0: 0.25, x1: 0.875, y1: 0.75 }), {
    left: "12.5%",
    top: "25%",
    width: "75%",
    height: "50%",
  });
});

test("updateTextBadge matches sourceInputPage and clearPreview resets overlays and state", () => {
  const item = makeSampleItem();
  const { controls, state, el, pageNav, events } = makeHarness({ item });

  controls.updateTextBadge(item, 1);
  const badge = pageNav.children[0];
  assert.equal(badge.textContent, "テキスト層あり");
  assert.equal(badge.hidden, true);

  controls.updateTextBadge(item, 2);
  assert.equal(badge.hidden, false);

  controls.clearPreview();
  assert.equal(state.previewComparePos, 50);
  assert.equal(el.summaryStrip.hidden, true);
  assert.equal(el.verdictBanner.hidden, true);
  assert.equal(el.previewEmpty.hidden, false);
  assert.equal(el.pageSelect.disabled, true);
  assert.equal(el.cleanPageControls.hidden, true);
  assert.equal(el.cleanPageControls.open, false);
  assert.equal(el.cleanPageControlsBadge.hidden, true);
  assert.equal(el.cleanPageControlsOutputHint.hidden, true);
  assert.equal(el.cleanPageControlsOutputHint.textContent, "");
  assert.equal(badge.hidden, true);
  assert.ok(events.some(([kind]) => kind === "resetPreviewState"));
  assert.ok(events.some(([kind]) => kind === "hideComparisonStage"));
  assert.ok(events.some(([kind, val]) => kind === "updateComparisonPosition" && val === 50));
  assert.ok(events.some(([kind]) => kind === "hideDewarpOverlay"));
});

test("updateCleanBoxOverlay reparents overlays onto selected After card and back", () => {
  const item = makeSampleItem();
  const { controls, state, el } = makeHarness({ item, previewMode: "after" });
  const card1 = makeMockElement("div");
  card1.classList.add("preview-page-card");
  card1.dataset.outputPage = "1";
  const card2 = makeMockElement("div");
  card2.classList.add("preview-page-card");
  card2.dataset.outputPage = "2";
  el.afterSpreadWrap.append(card1, card2);
  state.previewAfterState = {
    slots: [{ outputPageNumber: 1 }, { outputPageNumber: 2 }],
    selectedOutputPage: 1,
  };
  el.previewCanvasWrap.hidden = false;

  controls.updateCleanBoxOverlay(item, 2);
  assert.equal(el.cleanBoxOverlay.hidden, false);
  assert.equal(el.cleanBoxOverlay.parentElement, card2);
  assert.equal(el.dewarpOverlay.parentElement, card2);
  assert.equal(card2.classList.contains("is-selected"), true);
  assert.equal(card1.classList.contains("is-selected"), false);

  state.previewMode = "before";
  controls.updateCleanBoxOverlay(item, 2);
  assert.equal(el.cleanBoxOverlay.hidden, true);
  assert.equal(el.cleanBoxOverlay.parentElement, el.previewCanvasWrap);
  assert.equal(el.dewarpOverlay.parentElement, el.previewCanvasWrap);
});

test("updatePreviewControls, stepPage, verdict override, and clean output selection stay synced", () => {
  const item = makeSampleItem();
  const { controls, state, el, events } = makeHarness({ item, previewMode: "after" });

  controls.updatePreviewControls();
  assert.equal(el.summaryCounts.textContent, "2ページ → 3ページ（見開き 1件 / 右開き）");
  assert.equal(el.pageSelect.value, "1");
  assert.equal(el.btnPrevPage.disabled, true);
  assert.equal(el.btnNextPage.disabled, false);
  assert.equal(el.cleanPageControls.hidden, false);
  assert.equal(el.cleanPageControls.open, false);
  assert.equal(el.cleanPageControlsBadge.hidden, true);
  assert.equal(el.cleanPageControlsOutputHint.hidden, false);
  assert.equal(el.cleanPageControlsOutputHint.textContent, "出力 1・右");
  assert.equal(el.outputPageSelectRow.hidden, false);
  assert.equal(el.outputPageSelect.children.length, 2);

  controls.bindVerdictEvents();
  controls.bindNavigationEvents();
  controls.bindCleanPageEvents();

  el.pageOverrideGroup.dispatch("change", {
    target: { tagName: "INPUT", name: "page-override", value: "keep" },
  });
  assert.equal(item.overrides[1], "keep");
  assert.equal(item.inspection.splitCount, 0);
  assert.equal(el.cleanPageControlsOutputHint.hidden, true);
  assert.ok(events.some(([kind]) => kind === "renderQueue"));
  assert.ok(events.some(([kind]) => kind === "schedule"));

  events.length = 0;
  state.previewAfterState = {
    slots: [{ outputPageNumber: 1 }, { outputPageNumber: 2 }],
    selectedOutputPage: 1,
  };
  el.outputPageSelect.value = "2";
  el.outputPageSelect.dispatch("change");
  assert.equal(state.selectedOutputPages["/tmp/book.pdf::1"], 2);
  assert.equal(events.some(([kind]) => kind === "loadCurrentPagePreview"), false);

  el.btnCleanRotateRight.dispatch("click");
  assert.equal(state.cleanControls.rotatePages["/tmp/book.pdf"][1], 90);
  assert.equal(el.cleanPageControlsBadge.hidden, false);
  assert.ok(events.some(([kind]) => kind === "scheduleReinspect"));

  el.cleanPageControls.open = true;
  controls.stepPage(1);
  assert.equal(state.currentPage, 2);
  assert.equal(el.cleanPageControls.open, true);
  assert.equal(el.cleanPageControlsOutputHint.hidden, true);
  assert.equal(el.cleanPageControlsOutputHint.textContent, "");
  assert.equal(el.cleanPageControlsBadge.hidden, true);

  controls.clearPreview();
  assert.equal(el.cleanPageControls.open, false);
  assert.equal(el.cleanPageControlsBadge.hidden, true);
  assert.equal(el.cleanPageControlsOutputHint.hidden, true);

  el.previewModeGroup.dispatch("change", {
    target: { tagName: "INPUT", name: "preview-mode", value: "compare" },
  });
  assert.equal(state.previewMode, "compare");
  assert.ok(events.some(([kind]) => kind === "finishPreviewPan"));
});
