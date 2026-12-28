import assert from "node:assert/strict";
import test from "node:test";

import {
  activeAfterCard,
  afterSpreadPageSize,
  createPreviewLayout,
  isPanMoved,
  isSpaceKey,
  isTextEditingTarget,
  preserveCenterScrollDelta,
  previewCenterAnchor,
  previewZoomControlsModel,
  shouldAcceptHighRes,
} from "../dist/preview_layout.js";
import {
  DEFAULT_PREVIEW_RENDER_WIDTH,
  computeFitScale,
  computeSpreadFitScale,
  pageCssSize,
} from "../dist/preview_view.js";

function createClassList() {
  const classes = new Set();
  return {
    classes,
    add(name) {
      classes.add(name);
    },
    remove(name) {
      classes.delete(name);
    },
    toggle(name, force) {
      const next = force === undefined ? !classes.has(name) : force;
      if (next) classes.add(name);
      else classes.delete(name);
      return next;
    },
    contains(name) {
      return classes.has(name);
    },
  };
}

function createEl(overrides = {}) {
  const styleProps = {};
  const el = {
    previewScroll: {
      clientWidth: 1000,
      clientHeight: 800,
      scrollLeft: 50,
      scrollTop: 40,
      rect: { left: 0, top: 0, width: 1000, height: 800 },
      getBoundingClientRect() {
        return this.rect;
      },
    },
    previewCanvasWrap: {
      hidden: false,
      classList: createClassList(),
      style: {},
      rect: { left: 0, top: 0, width: 0, height: 0 },
      getBoundingClientRect() {
        return this.rect;
      },
      releasedPointerId: null,
      releasePointerCapture(pointerId) {
        this.releasedPointerId = pointerId;
      },
      setPointerCapture() {},
    },
    afterSpreadWrap: {
      hidden: true,
      style: {},
      classList: createClassList(),
      children: [],
      cards: [],
      queryMap: {},
      replaceChildren(...children) {
        this.children = children;
      },
      querySelectorAll(selector) {
        return selector === ".preview-page-card" ? this.cards : [];
      },
      querySelector(selector) {
        return this.queryMap[selector] ?? null;
      },
    },
    previewImg: { hidden: false, src: "" },
    previewLoading: { hidden: false },
    splitOverlay: { hidden: false },
    comparisonWrap: {
      hidden: true,
      style: {
        props: {},
        setProperty(name, value) {
          this.props[name] = value;
        },
      },
    },
    comparisonBefore: {
      src: "",
      removeAttribute(name) {
        if (name === "src") this.src = "";
      },
    },
    comparisonAfter: {
      src: "",
      removeAttribute(name) {
        if (name === "src") this.src = "";
      },
    },
    comparisonRange: { value: "50" },
    previewZoomBar: { hidden: false },
    btnPreviewZoomOut: { disabled: false },
    btnPreviewZoomIn: { disabled: false },
    btnPreviewFit: { classList: createClassList() },
    btnPreviewActualSize: { classList: createClassList() },
    btnPreviewHandTool: {
      disabled: false,
      attrs: {},
      classList: createClassList(),
      setAttribute(name, value) {
        this.attrs[name] = value;
      },
    },
    previewStage: { classList: createClassList() },
    ...overrides,
  };
  return el;
}

function createState(overrides = {}) {
  return {
    previewMode: "before",
    previewAfterState: null,
    previewPageSize: { widthPt: 0, heightPt: 0, hasPhysicalSize: false },
    previewZoom: {
      mode: "fit",
      percent: 100,
      fitPercent: 100,
      handTool: false,
      spaceHeld: false,
    },
    previewRenderBucket: DEFAULT_PREVIEW_RENDER_WIDTH,
    previewComparePos: 50,
    queue: [],
    selectedPath: null,
    filter: "all",
    currentPage: 1,
    ...overrides,
  };
}

function createFakeDocument() {
  const makeNode = (tag) => ({
    tag,
    className: "",
    src: "",
    alt: "",
    draggable: true,
    dataset: {},
    attrs: {},
    children: [],
    classList: createClassList(),
    setAttribute(name, value) {
      this.attrs[name] = String(value);
    },
    append(...children) {
      this.children.push(...children);
    },
  });
  return {
    createElement: (tag) => makeNode(tag),
  };
}

function createHarness({ state = createState(), el = createEl() } = {}) {
  const calls = {
    attach: [],
    split: [],
    clean: [],
    highRes: 0,
  };
  const layout = createPreviewLayout({
    state,
    el,
    attachCleanOverlaysToTarget: (target) => calls.attach.push(target),
    updateSplitOverlay: (item, pageInfo) => calls.split.push([item, pageInfo]),
    updateCleanPageControls: (item, pageInfo) => calls.clean.push([item, pageInfo]),
    selectedOutputPageFor: () => 1,
    afterSlotBaseKey: (item, inputPage, outputPage) =>
      `${item.path}::${inputPage}::after::${outputPage}`,
    schedulePreviewHighRes: () => {
      calls.highRes += 1;
    },
    documentRef: createFakeDocument(),
  });
  return { state, el, calls, layout };
}

test("previewZoomControlsModel derives toolbar disabled/active states", () => {
  const fit = previewZoomControlsModel({
    zoom: { mode: "fit", percent: 100, fitPercent: 100 },
    previewVisible: true,
    previewMode: "before",
  });
  assert.deepEqual(fit, {
    previewVisible: true,
    zoomOutDisabled: false,
    zoomInDisabled: false,
    fitActive: true,
    actualSizeActive: false,
    compareMode: false,
    handActive: false,
    handDisabled: false,
  });

  const actual = previewZoomControlsModel({
    zoom: { mode: "manual", percent: 100 },
    previewVisible: false,
    previewMode: "before",
  });
  assert.equal(actual.previewVisible, false);
  assert.equal(actual.fitActive, false);
  assert.equal(actual.actualSizeActive, true);

  const maxZoom = previewZoomControlsModel({
    zoom: { mode: "manual", percent: 400 },
    previewVisible: true,
    previewMode: "before",
  });
  assert.equal(maxZoom.zoomInDisabled, true);
  assert.equal(maxZoom.zoomOutDisabled, false);
  const minZoom = previewZoomControlsModel({
    zoom: { mode: "manual", percent: 25 },
    previewVisible: true,
    previewMode: "before",
  });
  assert.equal(minZoom.zoomOutDisabled, true);

  const compare = previewZoomControlsModel({
    zoom: { mode: "manual", percent: 100, handTool: true },
    previewVisible: true,
    previewMode: "compare",
  });
  assert.equal(compare.compareMode, true);
  assert.equal(compare.handDisabled, true);
  assert.equal(compare.handActive, false);

  const spaceHeld = previewZoomControlsModel({
    zoom: { mode: "manual", percent: 100, spaceHeld: true },
    previewVisible: true,
    previewMode: "before",
  });
  assert.equal(spaceHeld.handActive, true);
});

test("afterSpreadPageSize sums/maxes slots per row/column layout", () => {
  const slots = [
    { pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true } },
    { pageSize: { widthPt: 200, heightPt: 450, hasPhysicalSize: false } },
  ];
  assert.deepEqual(afterSpreadPageSize([slots[0]], "single"), {
    widthPt: 300,
    heightPt: 400,
    hasPhysicalSize: true,
  });
  assert.deepEqual(afterSpreadPageSize(slots, "row"), {
    widthPt: 500,
    heightPt: 450,
    hasPhysicalSize: false,
  });
  assert.deepEqual(afterSpreadPageSize(slots, "column"), {
    widthPt: 300,
    heightPt: 850,
    hasPhysicalSize: false,
  });
});

test("previewCenterAnchor preserves the canvas center ratio only when requested", () => {
  const base = {
    stageRect: { left: 0, top: 0 },
    stageClientWidth: 800,
    stageClientHeight: 600,
    rect: { left: 100, top: 50, width: 400, height: 500 },
  };
  assert.deepEqual(previewCenterAnchor(base), { centerX: 0.5, centerY: 0.5 });
  assert.deepEqual(previewCenterAnchor({ ...base, preserveCenter: true, hidden: true }), {
    centerX: 0.5,
    centerY: 0.5,
  });
  assert.deepEqual(previewCenterAnchor({ ...base, preserveCenter: true }), {
    centerX: 0.75,
    centerY: 0.5,
  });
  assert.deepEqual(
    previewCenterAnchor({
      ...base,
      preserveCenter: true,
      rect: { left: 100, top: 50, width: 0, height: 500 },
    }),
    { centerX: 0.5, centerY: 0.5 }
  );
});

test("preserveCenterScrollDelta compensates for layout shifts", () => {
  const delta = preserveCenterScrollDelta({
    stageRect: { left: 10, top: 20 },
    stageClientWidth: 800,
    stageClientHeight: 600,
    rect: { left: 130, top: 90, width: 400, height: 500 },
    centerX: 0.75,
    centerY: 0.5,
  });
  assert.deepEqual(delta, { deltaX: 20, deltaY: 20 });
});

test("isPanMoved uses a strict 4px threshold", () => {
  assert.equal(isPanMoved(0, 0, 3, 0), false);
  assert.equal(isPanMoved(0, 0, 4, 0), false);
  assert.equal(isPanMoved(0, 0, 4.01, 0), true);
  assert.equal(isPanMoved(0, 0, 3, 3), true);
});

test("shouldAcceptHighRes accepts equal or sharper buckets and rejects stale ones", () => {
  assert.equal(shouldAcceptHighRes(960, 960), true);
  assert.equal(shouldAcceptHighRes(1600, 960), true);
  assert.equal(shouldAcceptHighRes(2400, 960), true);
  assert.equal(shouldAcceptHighRes(960, 1600), false);
});

test("isSpaceKey matches space key and Space code only", () => {
  assert.equal(isSpaceKey({ key: " ", code: "Space" }), true);
  assert.equal(isSpaceKey({ key: "Unidentified", code: "Space" }), true);
  assert.equal(isSpaceKey({ key: " ", code: "" }), true);
  assert.equal(isSpaceKey({ key: "Enter", code: "Enter" }), false);
});

test("activeAfterCard finds a selected/first card and page-specific cards", () => {
  const selected = { dataset: { outputPage: "2" } };
  const first = { dataset: { outputPage: "1" } };
  const pageTwo = { dataset: { outputPage: "2" } };
  const el = {
    afterSpreadWrap: {
      hidden: false,
      querySelector(selector) {
        if (selector === ".preview-page-card.is-selected") return selected;
        if (selector === ".preview-page-card") return first;
        if (selector === '.preview-page-card[data-output-page="2"]') return pageTwo;
        return null;
      },
    },
  };
  assert.equal(activeAfterCard(el), selected);
  assert.equal(activeAfterCard(el, 2), pageTwo);
  assert.equal(activeAfterCard(el, 9), null);
  el.afterSpreadWrap.hidden = true;
  assert.equal(activeAfterCard(el), null);
});

test("applyPreviewLayout fits a Before page into the stage and resets scroll", () => {
  const { state, el, layout } = createHarness();
  state.previewPageSize = { widthPt: 600, heightPt: 800, hasPhysicalSize: true };
  layout.applyPreviewLayout({ resetScroll: true });
  const expectedFit = computeFitScale({
    viewportWidth: 1000,
    viewportHeight: 800,
    pageWidthPt: 600,
    pageHeightPt: 800,
    padding: 24,
  });
  const expectedCss = pageCssSize(600, 800, expectedFit.percent);
  assert.equal(state.previewZoom.fitPercent, expectedFit.percent);
  assert.equal(state.previewZoom.percent, expectedFit.percent);
  assert.equal(el.previewCanvasWrap.style.width, `${expectedCss.width}px`);
  assert.equal(el.previewCanvasWrap.style.height, `${expectedCss.height}px`);
  assert.equal(el.previewScroll.scrollLeft, 0);
  assert.equal(el.previewScroll.scrollTop, 0);
  assert.equal(el.previewZoomBar.hidden, false);
  assert.equal(el.btnPreviewFit.classList.contains("is-active"), true);
});

test("applyPreviewLayout uses manual zoom and preserves center scroll", () => {
  const { state, el, layout } = createHarness();
  state.previewPageSize = { widthPt: 600, heightPt: 800, hasPhysicalSize: true };
  state.previewZoom = {
    mode: "manual",
    percent: 100,
    fitPercent: 50,
    handTool: false,
    spaceHeld: false,
  };
  el.previewScroll.scrollLeft = 100;
  el.previewScroll.scrollTop = 20;
  el.previewScroll.rect = { left: 0, top: 0, width: 1000, height: 800 };
  let canvasReads = 0;
  el.previewCanvasWrap.getBoundingClientRect = () => {
    canvasReads += 1;
    return canvasReads === 1
      ? { left: 100, top: 0, width: 400, height: 400 }
      : { left: 50, top: 20, width: 500, height: 500 };
  };
  layout.applyPreviewLayout({ preserveCenter: true });
  const expectedCss = pageCssSize(600, 800, 100);
  assert.equal(el.previewCanvasWrap.style.width, `${expectedCss.width}px`);
  assert.equal(el.previewCanvasWrap.style.height, `${expectedCss.height}px`);
  assert.equal(el.previewScroll.scrollLeft, 150);
  assert.equal(el.previewScroll.scrollTop, 140);
  assert.equal(el.btnPreviewActualSize.classList.contains("is-active"), true);
});

test("applyPreviewLayout fits and sizes After spread cards in row and column layouts", () => {
  {
    const { state, el, layout } = createHarness();
    state.previewMode = "after";
    const pages = [
      { widthPt: 300, heightPt: 400, hasPhysicalSize: true },
      { widthPt: 200, heightPt: 400, hasPhysicalSize: true },
    ];
    state.previewAfterState = {
      layout: "row",
      slots: pages.map((pageSize) => ({ pageSize })),
      selectedOutputPage: 1,
    };
    el.afterSpreadWrap.cards = [{ style: {} }, { style: {} }];
    layout.applyPreviewLayout({ resetScroll: true });
    const expected = computeSpreadFitScale({
      viewportWidth: 1000,
      viewportHeight: 800,
      pages,
      layout: "row",
      padding: 24,
      gap: 16,
    });
    assert.equal(state.previewZoom.percent, expected.percent);
    assert.equal(el.previewCanvasWrap.style.width, `${expected.width}px`);
    assert.equal(el.previewCanvasWrap.style.height, `${expected.height}px`);
    assert.equal(el.afterSpreadWrap.style.gap, `${expected.gap}px`);
    assert.equal(el.afterSpreadWrap.cards[0].style.width, `${expected.items[0].width}px`);
    assert.equal(el.afterSpreadWrap.cards[1].style.height, `${expected.items[1].height}px`);
  }
  {
    const { state, el, layout } = createHarness();
    state.previewMode = "after";
    state.previewZoom = {
      mode: "manual",
      percent: 50,
      fitPercent: 100,
      handTool: false,
      spaceHeld: false,
    };
    state.previewAfterState = {
      layout: "column",
      slots: [
        { pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true } },
        { pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true } },
      ],
      selectedOutputPage: 1,
    };
    el.afterSpreadWrap.cards = [{ style: {} }, { style: {} }];
    layout.applyPreviewLayout();
    assert.equal(state.previewZoom.percent, 50, "manual mode leaves percent untouched");
    assert.ok(parseFloat(el.previewCanvasWrap.style.width) > 0);
    assert.equal(el.afterSpreadWrap.style.gap, "16px");
  }
});

test("updateComparisonPosition clamps percent and updates CSS var and range", () => {
  const { state, el, layout } = createHarness();
  el.comparisonRange.value = "10";
  layout.updateComparisonPosition(120);
  assert.equal(state.previewComparePos, 100);
  assert.equal(el.comparisonWrap.style.props["--compare-pos"], "100%");
  assert.equal(el.comparisonRange.value, "100");
  layout.updateComparisonPosition(-5);
  assert.equal(state.previewComparePos, 0);
  assert.equal(el.comparisonWrap.style.props["--compare-pos"], "0%");
  assert.equal(el.comparisonRange.value, "0");
  layout.updateComparisonPosition("not-a-number");
  assert.equal(state.previewComparePos, 50);
  assert.equal(el.comparisonRange.value, "50");
});

test("hideComparisonStage hides and clears comparison images optionally", () => {
  const { el, layout } = createHarness();
  el.comparisonWrap.hidden = false;
  el.comparisonBefore.src = "data:before";
  el.comparisonAfter.src = "data:after";
  layout.hideComparisonStage(false);
  assert.equal(el.comparisonWrap.hidden, true);
  assert.equal(el.comparisonBefore.src, "data:before");
  assert.equal(el.comparisonAfter.src, "data:after");
  el.comparisonWrap.hidden = false;
  layout.hideComparisonStage();
  assert.equal(el.comparisonWrap.hidden, true);
  assert.equal(el.comparisonBefore.src, "");
  assert.equal(el.comparisonAfter.src, "");
});

test("showPreviewResponse resets after/comparison state and wires overlays", () => {
  const { state, el, calls, layout } = createHarness();
  const item = { path: "/tmp/a.pdf" };
  const pageInfo = { pageNumber: 2 };
  state.previewAfterState = { layout: "row", slots: [] };
  el.afterSpreadWrap.hidden = false;
  el.afterSpreadWrap.children = ["stale"];
  el.previewLoading.hidden = false;
  el.previewCanvasWrap.hidden = true;
  layout.showPreviewResponse(
    { pageWidthPt: 612, pageHeightPt: 792, width: 1224, height: 1584, dataUrl: "data:before" },
    item,
    pageInfo,
    { resetScroll: true }
  );
  assert.deepEqual(state.previewPageSize, {
    widthPt: 612,
    heightPt: 792,
    hasPhysicalSize: true,
  });
  assert.equal(state.previewAfterState, null);
  assert.equal(el.afterSpreadWrap.hidden, true);
  assert.deepEqual(el.afterSpreadWrap.children, []);
  assert.equal(el.previewImg.hidden, false);
  assert.equal(el.previewImg.src, "data:before");
  assert.equal(el.previewLoading.hidden, true);
  assert.equal(el.previewCanvasWrap.hidden, false);
  assert.equal(el.comparisonWrap.hidden, true);
  assert.equal(calls.attach.at(-1), el.previewCanvasWrap);
  assert.deepEqual(calls.split.at(-1), [item, pageInfo]);
  assert.deepEqual(calls.clean.at(-1), [item, pageInfo]);
});

test("showComparisonResponse displays before/after images and clamps position", () => {
  const { state, el, calls, layout } = createHarness();
  const item = { path: "/tmp/a.pdf" };
  const pageInfo = { pageNumber: 1 };
  state.previewComparePos = 75;
  el.comparisonRange.value = "10";
  layout.showComparisonResponse(
    {
      before: { dataUrl: "data:before" },
      after: {
        pageWidthPt: 300,
        pageHeightPt: 400,
        width: 600,
        height: 800,
        dataUrl: "data:after",
      },
    },
    item,
    pageInfo,
    { resetScroll: true }
  );
  assert.deepEqual(state.previewPageSize, {
    widthPt: 300,
    heightPt: 400,
    hasPhysicalSize: true,
  });
  assert.equal(state.previewAfterState, null);
  assert.equal(el.previewImg.hidden, true);
  assert.equal(el.splitOverlay.hidden, true);
  assert.equal(el.comparisonBefore.src, "data:before");
  assert.equal(el.comparisonAfter.src, "data:after");
  assert.equal(el.comparisonWrap.hidden, false);
  assert.equal(el.previewLoading.hidden, true);
  assert.equal(el.previewCanvasWrap.hidden, false);
  assert.equal(el.comparisonWrap.style.props["--compare-pos"], "75%");
  assert.equal(el.comparisonRange.value, "75");
  assert.deepEqual(calls.clean.at(-1), [item, pageInfo]);
});

test("showAfterSpreadResponse builds multi-card DOM, summary size, and selection", () => {
  const { state, el, layout } = createHarness();
  const item = { path: "/tmp/a.pdf" };
  const pageInfo = { pageNumber: 1 };
  const slotSpec = {
    layout: "row",
    slots: [
      { outputPageNumber: 1, side: "left", label: "左" },
      { outputPageNumber: 2, side: "right", label: "右" },
    ],
  };
  const slotResponses = [
    {
      pageWidthPt: 300,
      pageHeightPt: 400,
      width: 600,
      height: 800,
      dataUrl: "data:left",
    },
    {
      pageWidthPt: 200,
      pageHeightPt: 450,
      width: 400,
      height: 900,
      dataUrl: "data:right",
    },
  ];
  state.previewMode = "after";
  layout.showAfterSpreadResponse(slotResponses, slotSpec, item, pageInfo, {
    resetScroll: true,
  });
  assert.equal(state.previewAfterState.layout, "row");
  assert.equal(state.previewAfterState.selectedOutputPage, 1);
  assert.equal(state.previewAfterState.slots.length, 2);
  assert.equal(state.previewAfterState.slots[0].bucket, DEFAULT_PREVIEW_RENDER_WIDTH);
  assert.equal(state.previewAfterState.slots[0].baseKey, "/tmp/a.pdf::1::after::1");
  assert.equal(state.previewAfterState.slots[1].baseKey, "/tmp/a.pdf::1::after::2");
  assert.deepEqual(state.previewPageSize, {
    widthPt: 500,
    heightPt: 450,
    hasPhysicalSize: true,
  });
  assert.equal(el.previewImg.hidden, true);
  assert.equal(el.splitOverlay.hidden, true);
  assert.equal(el.previewCanvasWrap.classList.contains("is-after-spread"), true);
  assert.equal(el.afterSpreadWrap.hidden, false);
  assert.equal(el.afterSpreadWrap.classList.contains("is-column"), false);
  assert.equal(el.afterSpreadWrap.children.length, 2);
  const [first, second] = el.afterSpreadWrap.children;
  assert.equal(first.className, "preview-page-card");
  assert.equal(first.classList.contains("is-selected"), true);
  assert.equal(first.dataset.outputPage, "1");
  assert.equal(first.dataset.side, "left");
  assert.equal(first.attrs.role, "button");
  assert.equal(first.attrs["aria-label"], "左");
  assert.equal(first.attrs["aria-pressed"], "true");
  assert.equal(first.children[0].tag, "img");
  assert.equal(first.children[0].src, "data:left");
  assert.equal(first.children[0].alt, "左 プレビュー");
  assert.equal(first.children[1].tag, "span");
  assert.equal(first.children[1].textContent, "左");
  assert.equal(second.classList.contains("is-selected"), false);
  assert.equal(second.attrs["aria-pressed"], "false");
});

test("applyHighResPreview replaces image only when bucket is not stale", () => {
  const { state, el, calls, layout } = createHarness();
  const item = { path: "/tmp/a.pdf", inspection: { pages: [{ pageNumber: 1, action: "keep" }] } };
  state.queue = [item];
  state.selectedPath = item.path;
  state.currentPage = 1;
  state.previewRenderBucket = 960;
  el.previewImg.src = "data:low";
  const ok = layout.applyHighResPreview(
    { pageWidthPt: 300, pageHeightPt: 400, width: 600, height: 800, dataUrl: "data:high" },
    "base",
    1600
  );
  assert.equal(ok, true);
  assert.equal(el.previewImg.src, "data:high");
  assert.equal(state.previewRenderBucket, 1600);
  assert.deepEqual(state.previewPageSize, {
    widthPt: 300,
    heightPt: 400,
    hasPhysicalSize: true,
  });
  assert.equal(calls.split.length, 1);
  assert.equal(calls.clean.length, 1);

  const stale = layout.applyHighResPreview(
    { pageWidthPt: 300, pageHeightPt: 400, width: 600, height: 800, dataUrl: "data:stale" },
    "base",
    960
  );
  assert.equal(stale, false);
  assert.equal(el.previewImg.src, "data:high");
  assert.equal(state.previewRenderBucket, 1600);
});

test("applyComparisonHighRes honors missing payloads and bucket ordering", () => {
  const { state, el, layout } = createHarness();
  state.previewRenderBucket = 960;
  state.previewComparePos = 60;
  assert.equal(layout.applyComparisonHighRes({}, "base", 1600), false);
  const ok = layout.applyComparisonHighRes(
    {
      before: { dataUrl: "data:b" },
      after: {
        pageWidthPt: 300,
        pageHeightPt: 400,
        width: 600,
        height: 800,
        dataUrl: "data:a",
      },
    },
    "base",
    1600
  );
  assert.equal(ok, true);
  assert.equal(state.previewRenderBucket, 1600);
  assert.equal(el.comparisonBefore.src, "data:b");
  assert.equal(el.comparisonAfter.src, "data:a");
  assert.equal(el.comparisonWrap.style.props["--compare-pos"], "60%");
  assert.deepEqual(state.previewPageSize, {
    widthPt: 300,
    heightPt: 400,
    hasPhysicalSize: true,
  });
  const stale = layout.applyComparisonHighRes(
    {
      before: { dataUrl: "data:b2" },
      after: {
        pageWidthPt: 300,
        pageHeightPt: 400,
        width: 600,
        height: 800,
        dataUrl: "data:a2",
      },
    },
    "base",
    960
  );
  assert.equal(stale, false);
  assert.equal(el.comparisonBefore.src, "data:b");
  assert.equal(state.previewRenderBucket, 1600);
});

test("applyAfterHighResResponses updates matching slots once per bucket", () => {
  const { state, el, layout } = createHarness();
  const img = { src: "data:low" };
  const card = { querySelector: (selector) => (selector === "img" ? img : null) };
  el.afterSpreadWrap.hidden = false;
  el.afterSpreadWrap.queryMap['.preview-page-card[data-output-page="1"]'] = card;
  state.previewMode = "after";
  state.previewAfterState = {
    layout: "single",
    slots: [
      {
        outputPageNumber: 1,
        pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true },
        bucket: 960,
      },
    ],
    selectedOutputPage: 1,
  };
  const changed = layout.applyAfterHighResResponses(
    [
      {
        pageNumber: 1,
        pageWidthPt: 600,
        pageHeightPt: 800,
        width: 1200,
        height: 1600,
        dataUrl: "data:hi",
      },
      {
        pageNumber: 2,
        pageWidthPt: 600,
        pageHeightPt: 800,
        width: 1200,
        height: 1600,
        dataUrl: "data:ignored",
      },
    ],
    "base",
    1600
  );
  assert.equal(changed, true);
  assert.equal(state.previewAfterState.slots[0].bucket, 1600);
  assert.deepEqual(state.previewAfterState.slots[0].pageSize, {
    widthPt: 600,
    heightPt: 800,
    hasPhysicalSize: true,
  });
  assert.equal(img.src, "data:hi");

  const notChanged = layout.applyAfterHighResResponses(
    [
      {
        pageNumber: 1,
        pageWidthPt: 600,
        pageHeightPt: 800,
        width: 1200,
        height: 1600,
        dataUrl: "data:stale",
      },
    ],
    "base",
    960
  );
  assert.equal(notChanged, false);
  assert.equal(img.src, "data:hi");
  state.previewAfterState = null;
  assert.equal(layout.applyAfterHighResResponses([], "base", 2400), false);
});

test("updatePreviewZoomControls applies model state and compare-mode hand guard", () => {
  const { state, el, layout } = createHarness();
  state.previewMode = "compare";
  state.previewZoom = {
    mode: "manual",
    percent: 100,
    fitPercent: 100,
    handTool: true,
    spaceHeld: false,
  };
  layout.updatePreviewZoomControls();
  assert.equal(el.previewZoomBar.hidden, false);
  assert.equal(el.btnPreviewHandTool.disabled, true);
  assert.equal(el.btnPreviewHandTool.attrs["aria-pressed"], "false");
  assert.equal(el.btnPreviewHandTool.classList.contains("is-active"), false);
  assert.equal(el.previewStage.classList.contains("is-hand-tool"), false);
  assert.equal(el.btnPreviewActualSize.classList.contains("is-active"), true);
  assert.equal(el.btnPreviewFit.classList.contains("is-active"), false);

  state.previewMode = "before";
  state.previewZoom = {
    mode: "fit",
    percent: 100,
    fitPercent: 100,
    handTool: false,
    spaceHeld: true,
  };
  el.previewCanvasWrap.hidden = true;
  layout.updatePreviewZoomControls();
  assert.equal(el.previewZoomBar.hidden, true);
  assert.equal(el.btnPreviewHandTool.disabled, false);
  assert.equal(el.btnPreviewHandTool.attrs["aria-pressed"], "true");
  assert.equal(el.btnPreviewHandTool.classList.contains("is-active"), true);
  assert.equal(el.previewStage.classList.contains("is-hand-tool"), true);
});

test("applyPreviewLayout early returns refresh zoom controls without sizing the canvas", () => {
  {
    const el = createEl({ previewScroll: null });
    const { layout } = createHarness({ el });
    el.previewZoomBar.hidden = true;
    layout.applyPreviewLayout({ preserveCenter: true });
    assert.equal(el.previewZoomBar.hidden, false);
    assert.deepEqual(el.previewCanvasWrap.style, {});
  }
  {
    const { state, el, layout } = createHarness();
    el.previewZoomBar.hidden = true;
    state.previewPageSize = { widthPt: 0, heightPt: 400, hasPhysicalSize: false };
    layout.applyPreviewLayout({ preserveCenter: true });
    assert.equal(el.previewZoomBar.hidden, false);
    assert.deepEqual(el.previewCanvasWrap.style, {});
  }
  {
    const { state, el, layout } = createHarness();
    el.previewZoomBar.hidden = true;
    state.previewMode = "after";
    state.previewAfterState = {
      layout: "row",
      slots: [{ pageSize: { widthPt: 0, heightPt: 400, hasPhysicalSize: true } }],
    };
    layout.applyPreviewLayout({ preserveCenter: true });
    assert.equal(el.previewZoomBar.hidden, false);
    assert.deepEqual(el.previewCanvasWrap.style, {});
  }
  {
    const { state, el, layout } = createHarness();
    el.previewZoomBar.hidden = true;
    state.previewMode = "after";
    state.previewZoom = {
      mode: "manual",
      percent: 0,
      fitPercent: 100,
      handTool: false,
      spaceHeld: false,
    };
    state.previewAfterState = {
      layout: "row",
      slots: [{ pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true } }],
    };
    layout.applyPreviewLayout({ preserveCenter: true });
    assert.equal(el.previewZoomBar.hidden, false);
    assert.deepEqual(el.previewCanvasWrap.style, {});
  }
});

test("applyPreviewLayout keeps reset/preserve/no-scroll branches for After spreads", () => {
  const { state, el, layout } = createHarness();
  state.previewMode = "after";
  state.previewZoom = {
    mode: "manual",
    percent: 100,
    fitPercent: 100,
    handTool: false,
    spaceHeld: false,
  };
  state.previewAfterState = {
    layout: "row",
    slots: [
      { pageSize: { widthPt: 300, heightPt: 400, hasPhysicalSize: true } },
      { pageSize: { widthPt: 200, heightPt: 400, hasPhysicalSize: true } },
    ],
  };
  el.afterSpreadWrap.cards = [{ style: {} }, { style: {} }];

  el.previewScroll.scrollLeft = 75;
  el.previewScroll.scrollTop = 25;
  layout.applyPreviewLayout({ resetScroll: true });
  assert.equal(el.previewScroll.scrollLeft, 0);
  assert.equal(el.previewScroll.scrollTop, 0);

  el.previewScroll.scrollLeft = 100;
  el.previewScroll.scrollTop = 20;
  el.previewScroll.rect = { left: 0, top: 0, width: 1000, height: 800 };
  let canvasReads = 0;
  el.previewCanvasWrap.getBoundingClientRect = () => {
    canvasReads += 1;
    return canvasReads === 1
      ? { left: 100, top: 0, width: 400, height: 400 }
      : { left: 50, top: 20, width: 500, height: 500 };
  };
  layout.applyPreviewLayout({ preserveCenter: true });
  assert.equal(canvasReads, 2);
  assert.equal(el.previewScroll.scrollLeft, 150);
  assert.equal(el.previewScroll.scrollTop, 140);

  layout.applyPreviewLayout();
  assert.equal(el.previewScroll.scrollLeft, 150);
  assert.equal(el.previewScroll.scrollTop, 140);
});

test("isTextEditingTarget guards SUMMARY elements so Space toggles native details", () => {
  const prev = globalThis.HTMLElement;
  class FakeHTMLElement {
    constructor(tagName) {
      this.tagName = tagName;
      this.isContentEditable = false;
    }
  }
  globalThis.HTMLElement = FakeHTMLElement;
  try {
    assert.equal(isTextEditingTarget(new FakeHTMLElement("SUMMARY")), true);
    assert.equal(isTextEditingTarget(new FakeHTMLElement("INPUT")), true);
    assert.equal(isTextEditingTarget(new FakeHTMLElement("BUTTON")), true);
    assert.equal(isTextEditingTarget(new FakeHTMLElement("DIV")), false);
  } finally {
    if (prev === undefined) delete globalThis.HTMLElement;
    else globalThis.HTMLElement = prev;
  }
});
