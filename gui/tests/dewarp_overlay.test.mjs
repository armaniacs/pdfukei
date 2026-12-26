import assert from "node:assert/strict";
import test from "node:test";

import {
  createCleanState,
  setPageDewarpMesh,
  setPageDewarpMode,
} from "../dist/clean_controls.js";
import { createDewarpMesh, meshGridLines, toBackendMesh } from "../dist/dewarp_mesh.js";
import {
  createDewarpOverlay,
  dewarpEstimateKey,
  dewarpHalfFor,
  dewarpHandleDescriptors,
  dewarpHandleFromEventTarget,
  dewarpOverlayRect,
  dewarpPolylineDescriptors,
  handleDragTarget,
  pageDewarpIsActive,
  pointerToMeshPoint,
} from "../dist/dewarp_overlay.js";

const SPLIT_PAGES = [
  { outputPageNumber: 1, half: "left" },
  { outputPageNumber: 2, half: "right" },
];

test("dewarpHalfFor keeps half for LTR and swaps halves for RTL split spreads", () => {
  const opts = (rtl, pages = SPLIT_PAGES) => ({
    directionMode: rtl ? "rtl" : "ltr",
    pagesFor: () => pages,
    rtlFor: (_item, mode) => mode === "rtl",
  });
  assert.equal(
    dewarpHalfFor({ inspection: {} }, { pageNumber: 1 }, 1, opts(false)),
    "left"
  );
  assert.equal(
    dewarpHalfFor({ inspection: {} }, { pageNumber: 1 }, 1, opts(true)),
    "right"
  );
  assert.equal(
    dewarpHalfFor({ inspection: {} }, { pageNumber: 1 }, 2, opts(false)),
    "right"
  );
  assert.equal(
    dewarpHalfFor({ inspection: {} }, { pageNumber: 1 }, 2, opts(true)),
    "left"
  );
  // A single output page or non-split half is never swapped.
  assert.equal(
    dewarpHalfFor(
      {},
      { pageNumber: 1 },
      1,
      opts(true, [{ outputPageNumber: 1, half: "left" }])
    ),
    "left"
  );
  assert.equal(
    dewarpHalfFor({}, { pageNumber: 1 }, 1, opts(true, [{ outputPageNumber: 1, half: "single" }])),
    "single"
  );
  assert.equal(
    dewarpHalfFor({}, { pageNumber: 1 }, 9, opts(true)),
    "single"
  );
});

test("dewarpEstimateKey composes path, output page, and clean preview signature", () => {
  const key = dewarpEstimateKey({ path: "/tmp/a.pdf" }, 3, (item, page) => `sig:${item.path}:${page}`);
  assert.equal(key, "/tmp/a.pdf::3::sig:/tmp/a.pdf:3");
});

test("pageDewarpIsActive honors off, manual mesh, global dewarp, and auto mode", () => {
  const base = {
    item: { path: "/tmp/a.pdf" },
    outputPage: 1,
    cleanControls: {},
    cleanOptions: { dewarp: false },
  };
  const mode = (value) => ({ pageModeFor: () => value, pageMeshFor: () => null });
  assert.equal(pageDewarpIsActive({ ...base, item: null, ...mode("auto") }), false);
  assert.equal(pageDewarpIsActive({ ...base, outputPage: null, ...mode("auto") }), false);
  assert.equal(pageDewarpIsActive({ ...base, ...mode("off") }), false);
  // A manual mesh activates even when mode is "off" only after off check: clean_controls
  // keeps mode and mesh exclusive, but the off guard must win.
  assert.equal(
    pageDewarpIsActive({
      ...base,
      pageModeFor: () => "off",
      pageMeshFor: () => createDewarpMesh(),
    }),
    false
  );
  assert.equal(
    pageDewarpIsActive({
      ...base,
      pageModeFor: () => "",
      pageMeshFor: () => createDewarpMesh(),
    }),
    true
  );
  assert.equal(pageDewarpIsActive({ ...base, ...mode("auto") }), true);
  assert.equal(pageDewarpIsActive({ ...base, ...mode("") }), false);
  assert.equal(
    pageDewarpIsActive({
      ...base,
      cleanOptions: { dewarp: true },
      ...mode(""),
    }),
    true
  );
});

test("pointerToMeshPoint normalizes pointer coordinates to the overlay rect", () => {
  const overlayRect = { left: 100, top: 50, width: 200, height: 400 };
  assert.deepEqual(
    pointerToMeshPoint({ clientX: 200, clientY: 250, overlayRect }),
    { x: 0.5, y: 0.5 }
  );
  assert.deepEqual(
    pointerToMeshPoint({ clientX: 50, clientY: 650, overlayRect }),
    { x: -0.25, y: 1.5 }
  );
});

test("handleDragTarget converts dataset strings to curve/index", () => {
  assert.deepEqual(handleDragTarget({ curve: "bottom", index: "2" }), {
    curve: "bottom",
    index: 2,
  });
  const invalid = handleDragTarget({});
  assert.equal(invalid.curve, undefined);
  assert.ok(Number.isNaN(invalid.index));
});

test("dewarpHandleFromEventTarget only resolves Element targets with .dewarp-handle", () => {
  const handle = { dataset: { curve: "top", index: "0" } };
  const target = { closest: (selector) => (selector === ".dewarp-handle" ? handle : null) };
  assert.equal(dewarpHandleFromEventTarget({}, () => false), null);
  assert.equal(dewarpHandleFromEventTarget(target, () => true), handle);
  assert.equal(
    dewarpHandleFromEventTarget({ closest: () => null }, () => true),
    null
  );
});

test("dewarpOverlayRect spans the full canvas in After and maps halves in Before", () => {
  assert.deepEqual(dewarpOverlayRect("after", "left"), {
    left: 0,
    top: 0,
    width: 1,
    height: 1,
  });
  assert.deepEqual(dewarpOverlayRect("before", "left"), {
    left: 0,
    top: 0,
    width: 0.5,
    height: 1,
  });
  assert.deepEqual(dewarpOverlayRect("before", "right"), {
    left: 0.5,
    top: 0,
    width: 0.5,
    height: 1,
  });
});

test("dewarpPolylineDescriptors produces boundary horizontals then verticals", () => {
  const mesh = createDewarpMesh();
  const descriptors = dewarpPolylineDescriptors(mesh, { columns: 2, rows: 1 });
  assert.equal(descriptors.length, 5, "2 horizontals + 3 verticals");
  assert.equal(descriptors[0].boundary, true);
  assert.equal(descriptors[1].boundary, true);
  assert.equal(descriptors[2].boundary, false);
  const grid = meshGridLines(mesh, { columns: 2, rows: 1 });
  assert.deepEqual(descriptors[0].points, grid.horizontals[0]);
  assert.deepEqual(descriptors[1].points, grid.horizontals[1]);
  assert.deepEqual(descriptors[2].points, grid.verticals[0]);
  assert.equal(dewarpPolylineDescriptors(mesh).length, 15, "default 5 rows + 8 columns");
});

test("dewarpHandleDescriptors lists top then bottom control points with Japanese labels", () => {
  const handles = dewarpHandleDescriptors(createDewarpMesh());
  assert.equal(handles.length, 6);
  assert.deepEqual(handles[0], {
    curve: "top",
    index: 0,
    x: 0,
    y: 0,
    ariaLabel: "上辺の湾曲制御点 1",
  });
  assert.equal(handles[2].ariaLabel, "上辺の湾曲制御点 3");
  assert.deepEqual(handles[3], {
    curve: "bottom",
    index: 0,
    x: 0,
    y: 1,
    ariaLabel: "下辺の湾曲制御点 1",
  });
  assert.equal(handles[5].ariaLabel, "下辺の湾曲制御点 3");
});

function createFakeDocument() {
  const makeNode = (tag) => ({
    tag,
    className: "",
    type: "",
    attrs: {},
    datasets: {},
    dataset: {},
    style: {},
    src: "",
    setAttribute(name, value) {
      this.attrs[name] = String(value);
    },
  });
  return {
    createElement: (tag) => makeNode(tag),
    createElementNS: (_ns, tag) => makeNode(tag),
  };
}

function createHarness({ stateOverrides = {}, invoke, documentRef } = {}) {
  const state = {
    cleanControls: createCleanState(),
    options: { clean: { dewarp: true, dewarpDepth: 2 }, directionMode: "ltr" },
    previewMode: "before",
    previewCanvasWrap: { hidden: false },
    dewarpEstimates: new Map(),
    dewarpEstimatePending: new Set(),
    selectedOutputPages: {},
    selectedPath: "/tmp/a.pdf",
    currentPage: 1,
    ...stateOverrides,
  };
  const overlayEl = {
    hidden: true,
    style: {},
    toggles: [],
    classList: {
      toggle(name, force) {
        this.owner.toggles.push([name, force]);
      },
    },
  };
  overlayEl.classList.owner = overlayEl;
  const gridLines = {
    children: [],
    replaceChildren(...children) {
      this.children = children;
    },
  };
  const handles = {
    children: [],
    replaceChildren(...children) {
      this.children = children;
    },
  };
  const el = {
    dewarpOverlay: overlayEl,
    dewarpGridLines: gridLines,
    dewarpHandles: handles,
    previewCanvasWrap: state.previewCanvasWrap,
  };
  const overlay = createDewarpOverlay({
    state,
    el,
    invoke,
    cleanPreviewSignature: (item, outputPage) => `sig-${outputPage}`,
    selectedOutputPageFor: () => 1,
    documentRef: documentRef ?? createFakeDocument(),
  });
  return { state, el, overlay, overlayEl, gridLines, handles };
}

const SPLIT_ITEM = {
  path: "/tmp/a.pdf",
  inspection: {
    pages: [{ pageNumber: 1, action: "split" }],
  },
  overrides: {},
};

test("drawDewarpOverlay renders grid/handles and half-rect in Before, full rect in After", () => {
  const { state, overlay, overlayEl, gridLines, handles } = createHarness();
  const pageInfo = { pageNumber: 1 };
  overlay.drawDewarpOverlay(SPLIT_ITEM, pageInfo, 1, createDewarpMesh());
  assert.equal(overlayEl.hidden, false);
  assert.deepEqual(overlayEl.style, {
    left: "0%",
    top: "0%",
    width: "50%",
    height: "100%",
  });
  assert.deepEqual(overlayEl.toggles.at(-1), ["is-readonly", false]);
  assert.equal(gridLines.children.length, 15);
  assert.equal(
    gridLines.children[0].attrs.class,
    "dewarp-grid-line dewarp-grid-boundary"
  );
  assert.ok(gridLines.children[0].attrs.points.length > 0);
  assert.equal(gridLines.children[6].attrs.class, "dewarp-grid-line");
  assert.equal(handles.children.length, 6);
  assert.equal(handles.children[0].className, "dewarp-handle");
  assert.equal(handles.children[0].type, "button");
  assert.equal(handles.children[0].dataset.curve, "top");
  assert.equal(handles.children[0].dataset.index, "0");
  assert.equal(handles.children[0].style.left, "0%");
  assert.equal(handles.children[0].style.top, "0%");
  assert.equal(handles.children[0].attrs["aria-label"], "上辺の湾曲制御点 1");
  assert.equal(handles.children[5].dataset.curve, "bottom");
  assert.equal(handles.children[5].attrs["aria-label"], "下辺の湾曲制御点 3");

  state.previewMode = "after";
  overlay.drawDewarpOverlay(SPLIT_ITEM, pageInfo, 1, createDewarpMesh());
  assert.deepEqual(overlayEl.style, {
    left: "0%",
    top: "0%",
    width: "100%",
    height: "100%",
  });
  assert.deepEqual(overlayEl.toggles.at(-1), ["is-readonly", true]);

  state.previewMode = "compare";
  overlay.drawDewarpOverlay(SPLIT_ITEM, pageInfo, 1, createDewarpMesh());
  assert.equal(overlayEl.hidden, true);
});

test("factory displayedDewarpMesh prefers manual mesh then cached estimate and respects activity", () => {
  const { state, overlay } = createHarness();
  assert.equal(overlay.pageDewarpIsActive(SPLIT_ITEM, 1), true);
  assert.equal(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), null);

  const mesh = createDewarpMesh(2.5);
  state.cleanControls = setPageDewarpMesh(state.cleanControls, SPLIT_ITEM.path, 1, mesh);
  assert.deepEqual(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), mesh);

  // Remove manual mesh and store an estimate under the signature key.
  state.cleanControls = createCleanState();
  const key = overlay.dewarpEstimateKey(SPLIT_ITEM, 1);
  assert.equal(key, "/tmp/a.pdf::1::sig-1");
  state.dewarpEstimates.set(key, mesh);
  assert.deepEqual(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), mesh);

  // Global dewarp off + default mode hides the estimate.
  state.options.clean.dewarp = false;
  assert.equal(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), null);
  state.cleanControls = setPageDewarpMode(state.cleanControls, SPLIT_ITEM.path, 1, "auto");
  assert.deepEqual(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), mesh);
  state.cleanControls = setPageDewarpMode(state.cleanControls, SPLIT_ITEM.path, 1, "off");
  assert.equal(overlay.displayedDewarpMesh(SPLIT_ITEM, 1), null);
});

test("refreshDewarpOverlay requests estimate_dewarp_mesh once, caches it, and draws", async () => {
  const calls = [];
  const mesh = createDewarpMesh(3);
  const { state, overlay, handles } = createHarness({
    invoke: async (cmd, payload) => {
      calls.push({ cmd, payload });
      return { mesh: toBackendMesh(mesh) };
    },
  });
  const pageInfo = { pageNumber: 1 };
  await overlay.refreshDewarpOverlay(SPLIT_ITEM, pageInfo);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "estimate_dewarp_mesh");
  assert.equal(calls[0].payload.path, SPLIT_ITEM.path);
  assert.equal(calls[0].payload.outputPageNumber, 1);
  assert.deepEqual(calls[0].payload.options, state.options);
  assert.deepEqual(calls[0].payload.pageOverrides, SPLIT_ITEM.overrides);
  assert.deepEqual(calls[0].payload.cleanOverrides, {
    rotatePages: {},
    pageOverrides: {},
  });
  assert.equal(state.dewarpEstimatePending.size, 0);
  assert.equal(state.dewarpEstimates.size, 1);
  assert.ok(state.dewarpEstimates.has("/tmp/a.pdf::1::sig-1"));
  assert.equal(handles.children.length, 6, "overlay should draw after estimate resolves");

  // Cached estimate prevents any further IPC on redraw.
  await overlay.refreshDewarpOverlay(SPLIT_ITEM, pageInfo);
  assert.equal(calls.length, 1);
});

test("refreshDewarpOverlay hides without IPC in compare mode or when inactive", async () => {
  let called = false;
  const { state, overlay, overlayEl } = createHarness({
    invoke: async () => {
      called = true;
      return {};
    },
  });
  state.previewMode = "compare";
  await overlay.refreshDewarpOverlay(SPLIT_ITEM, { pageNumber: 1 });
  assert.equal(overlayEl.hidden, true);
  assert.equal(called, false);

  state.previewMode = "before";
  state.options.clean.dewarp = false;
  await overlay.refreshDewarpOverlay(SPLIT_ITEM, { pageNumber: 1 });
  assert.equal(overlayEl.hidden, true);
  assert.equal(called, false);
});

test("hideDewarpOverlay marks the overlay hidden", () => {
  const { overlay, overlayEl } = createHarness();
  overlayEl.hidden = false;
  overlay.hideDewarpOverlay();
  assert.equal(overlayEl.hidden, true);
});
