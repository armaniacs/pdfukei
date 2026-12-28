import assert from "node:assert/strict";
import test from "node:test";

import { sanitizeCleanOptions } from "../dist/settings.js";
import {
  DEFAULT_CONTENT_BOX,
  MIN_CONTENT_BOX_SIZE,
  cleanOptionsToCliArgs,
  cleanOverridesToCliArgs,
  clampContentBox,
  cloneCleanState,
  createCleanState,
  dragContentBoxEdge,
  getCleanModePage,
  getContentBox,
  getPageDewarpMesh,
  getPageDewarpMode,
  getPageRotation,
  hasPageCleanOverrides,
  inputPageToOutputPage,
  isFigureProtectionControlEnabled,
  isNoCleanPage,
  normalizeRotation,
  normalizeSelectedOutputPage,
  outputPagesForInputPage,
  pruneCleanState,
  removeFileCleanState,
  resetContentBox,
  resetPageDewarp,
  rotatePage,
  selectedOutputPageForState,
  setCleanModePage,
  setContentBox,
  setNoCleanPage,
  setPageDewarpMesh,
  setPageDewarpMode,
  setPageRotation,
  toCleanBackendPayload,
} from "../dist/clean_controls.js";

import { createDewarpMesh } from "../dist/dewarp_mesh.js";

const FILE = "/tmp/exam.pdf";

test("rotation normalizes multiples of 90 and cleans up zero entries", () => {
  assert.equal(normalizeRotation(90), 90);
  assert.equal(normalizeRotation(-90), 270);
  assert.equal(normalizeRotation(450), 90);
  assert.equal(normalizeRotation(0), 0);

  let state = createCleanState();
  state = rotatePage(state, FILE, 1, 90);
  state = rotatePage(state, FILE, 1, 90);
  assert.equal(getPageRotation(state, FILE, 1), 180);
  state = rotatePage(state, FILE, 1, 180);
  assert.equal(getPageRotation(state, FILE, 1), 0);
  assert.equal(state.rotatePages[FILE], undefined, "zero rotation entry is removed");
  assert.throws(() => setPageRotation(state, FILE, 0, 90), RangeError);
});

test("content box clamp enforces [0,1] bounds and minimum 0.05 size on all edges", () => {
  assert.equal(MIN_CONTENT_BOX_SIZE, 0.05);
  assert.deepEqual(clampContentBox({ x0: -1, y0: 0.2, x1: 2, y1: 3 }), {
    x0: 0,
    y0: 0.2,
    x1: 1,
    y1: 1,
  });
  // Degenerate boxes expand to the minimum size and stay inside [0, 1].
  let rect = clampContentBox({ x0: 0.98, y0: 0.5, x1: 0.99, y1: 0.51 });
  assert.ok(rect.x1 - rect.x0 >= MIN_CONTENT_BOX_SIZE - 1e-9);
  assert.ok(rect.y1 - rect.y0 >= MIN_CONTENT_BOX_SIZE - 1e-9);
  assert.ok(rect.x1 <= 1 && rect.y1 <= 1);
  // Reversed inputs are normalized.
  rect = clampContentBox({ x0: 0.9, y0: 0.8, x1: 0.1, y1: 0.2 });
  assert.deepEqual(rect, { x0: 0.1, y0: 0.2, x1: 0.9, y1: 0.8 });

  let state = createCleanState();
  // left edge cannot pass right edge - minSize.
  state = setContentBox(state, FILE, 2, { x0: 0.1, y0: 0.1, x1: 0.5, y1: 0.5 });
  state = dragContentBoxEdge(state, FILE, 2, "left", 0.9);
  assert.ok(Math.abs(getContentBox(state, FILE, 2).x0 - 0.45) < 1e-9);
  // right edge cannot pass left edge + minSize.
  state = dragContentBoxEdge(state, FILE, 2, "right", 0.2);
  assert.ok(Math.abs(getContentBox(state, FILE, 2).x1 - 0.5) < 1e-9);
  // top/bottom clamp to bounds.
  state = dragContentBoxEdge(state, FILE, 2, "top", -2);
  assert.equal(getContentBox(state, FILE, 2).y0, 0);
  state = dragContentBoxEdge(state, FILE, 2, "bottom", 5);
  assert.equal(getContentBox(state, FILE, 2).y1, 1);
  // Outside range values clamp to [0,1].
  state = dragContentBoxEdge(state, FILE, 2, "right", 9);
  assert.equal(getContentBox(state, FILE, 2).x1, 1);
  // Full box resets the override.
  state = setContentBox(state, FILE, 2, { ...DEFAULT_CONTENT_BOX });
  assert.equal(state.contentBoxes[FILE], undefined);
  // resetContentBox removes an override.
  state = setContentBox(state, FILE, 2, { x0: 0.2, y0: 0.2, x1: 0.8, y1: 0.8 });
  state = resetContentBox(state, FILE, 2);
  assert.deepEqual(getContentBox(state, FILE, 2), { ...DEFAULT_CONTENT_BOX });
});

test("page clean modes and no-clean flags set, clear, and clean up", () => {
  let state = createCleanState();
  state = setCleanModePage(state, FILE, 1, "mono");
  state = setCleanModePage(state, FILE, 2, "off");
  state = setNoCleanPage(state, FILE, 3, true);
  assert.equal(getCleanModePage(state, FILE, 1), "mono");
  assert.equal(getCleanModePage(state, FILE, 2), "off");
  assert.equal(isNoCleanPage(state, FILE, 3), true);
  state = setCleanModePage(state, FILE, 1, "");
  assert.equal(getCleanModePage(state, FILE, 1), "");
  state = setNoCleanPage(state, FILE, 3, false);
  assert.equal(isNoCleanPage(state, FILE, 3), false);
  assert.equal(state.noCleanPages[FILE], undefined);

  // invalid mode is ignored rather than stored
  state = setCleanModePage(state, FILE, 4, "bogus");
  assert.equal(getCleanModePage(state, FILE, 4), "");

  // removing a file clears every map entry.
  state = setPageRotation(state, FILE, 1, 90);
  state = setContentBox(state, FILE, 1, { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 });
  state = removeFileCleanState(state, FILE);
  assert.deepEqual(state, createCleanState());
});

test("pruneCleanState drops overrides for removed pages and keeps valid ones", () => {
  let state = createCleanState();
  state = setPageRotation(state, FILE, 1, 90);
  state = setPageRotation(state, FILE, 4, 180);
  state = setContentBox(state, FILE, 2, { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 });
  state = setContentBox(state, FILE, 5, { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 });
  state = setCleanModePage(state, FILE, 2, "gray");
  state = setNoCleanPage(state, FILE, 5, true);
  const pruned = pruneCleanState(state, FILE, { inputPages: 2, outputPages: 3 });
  assert.equal(getPageRotation(pruned, FILE, 1), 90);
  assert.equal(getPageRotation(pruned, FILE, 4), 0);
  assert.ok(pruned.contentBoxes[FILE][2]);
  assert.equal(pruned.contentBoxes[FILE][5], undefined);
  assert.equal(getCleanModePage(pruned, FILE, 2), "gray");
  assert.equal(isNoCleanPage(pruned, FILE, 5), false);
  assert.equal(pruned.noCleanPages[FILE], undefined);
});

test("inputPageToOutputPage maps split/drop/keep pages to output page numbers", () => {
  const inspection = {
    pages: [
      { pageNumber: 1, action: "keep" },
      { pageNumber: 2, action: "split" },
      { pageNumber: 3, action: "drop" },
      { pageNumber: 4, action: "left" },
    ],
  };
  assert.equal(inputPageToOutputPage(inspection, 1), 1);
  assert.equal(inputPageToOutputPage(inspection, 2), 2);
  assert.equal(inputPageToOutputPage(inspection, 3), null);
  assert.equal(inputPageToOutputPage(inspection, 4), 4);
  assert.equal(inputPageToOutputPage(inspection, 99), null);
});

test("outputPagesForInputPage exposes both halves and normalizes selection", () => {
  const inspection = {
    pages: [
      { pageNumber: 1, action: "keep" },
      { pageNumber: 2, action: "split" },
      { pageNumber: 3, action: "drop" },
      { pageNumber: 4, action: "left" },
    ],
  };
  const splitPages = outputPagesForInputPage(inspection, 2);
  assert.deepEqual(splitPages, [
    { outputPageNumber: 2, half: "left" },
    { outputPageNumber: 3, half: "right" },
  ]);
  assert.deepEqual(outputPagesForInputPage(inspection, 1), [
    { outputPageNumber: 1, half: "single" },
  ]);
  assert.deepEqual(outputPagesForInputPage(inspection, 3), []);
  assert.deepEqual(outputPagesForInputPage(inspection, 99), []);
  assert.equal(normalizeSelectedOutputPage(splitPages, 3), 3);
  assert.equal(normalizeSelectedOutputPage(splitPages, "2"), 2);
  assert.equal(normalizeSelectedOutputPage(splitPages, 0), 2);
  assert.equal(normalizeSelectedOutputPage(splitPages, 99), 2);
  assert.equal(normalizeSelectedOutputPage([], 2), null);
});

test("split output pages keep independent overrides and prune the second half", () => {
  let state = createCleanState();
  state = setContentBox(state, FILE, 1, { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 });
  state = setContentBox(state, FILE, 2, { x0: 0.2, y0: 0.2, x1: 0.8, y1: 0.8 });
  state = setCleanModePage(state, FILE, 1, "gray");
  state = setCleanModePage(state, FILE, 2, "off");
  state = setNoCleanPage(state, FILE, 2, true);

  const payload = toCleanBackendPayload(state, FILE);
  assert.deepEqual(payload.pageOverrides[1], {
    contentBox: [0.1, 0.1, 0.9, 0.9],
    noClean: false,
    mode: "gray",
    dewarpMode: null,
    dewarpMesh: null,
  });
  assert.deepEqual(payload.pageOverrides[2], {
    contentBox: [0.2, 0.2, 0.8, 0.8],
    noClean: true,
    mode: "off",
    dewarpMode: null,
    dewarpMesh: null,
  });

  const pruned = pruneCleanState(state, FILE, { inputPages: 1, outputPages: 1 });
  assert.ok(pruned.contentBoxes[FILE][1]);
  assert.equal(pruned.contentBoxes[FILE][2], undefined);
  assert.equal(getCleanModePage(pruned, FILE, 1), "gray");
  assert.equal(getCleanModePage(pruned, FILE, 2), "");
  assert.equal(isNoCleanPage(pruned, FILE, 2), false);
});

test("clean overrides serialize to backend payload and equivalent CLI flags", () => {
  let state = createCleanState();
  state = setPageRotation(state, FILE, 1, 90);
  state = setPageRotation(state, FILE, 3, -90);
  state = setContentBox(state, FILE, 2, { x0: 0.1, y0: 0.2, x1: 0.9, y1: 0.8 });
  state = setCleanModePage(state, FILE, 2, "auto");
  state = setCleanModePage(state, FILE, 4, "off");
  state = setNoCleanPage(state, FILE, 5, true);

  const payload = toCleanBackendPayload(state, FILE);
  assert.deepEqual(payload.rotatePages, { 1: 90, 3: 270 });
  assert.deepEqual(payload.pageOverrides, {
    2: {
      contentBox: [0.1, 0.2, 0.9, 0.8],
      noClean: false,
      mode: "auto",
      dewarpMode: null,
      dewarpMesh: null,
    },
    4: {
      contentBox: null,
      noClean: false,
      mode: "off",
      dewarpMode: null,
      dewarpMesh: null,
    },
    5: {
      contentBox: null,
      noClean: true,
      mode: null,
      dewarpMode: null,
      dewarpMesh: null,
    },
  });

  const flags = cleanOverridesToCliArgs(state, FILE);
  assert.deepEqual(flags, [
    "--rotate-pages",
    "1:90,3:270",
    "--content-box",
    "2:0.1,0.2,0.9,0.8",
    "--clean-mode-pages",
    "2:auto,4:off",
    "--no-clean-pages",
    "5",
  ]);

  const cleanFlags = cleanOptionsToCliArgs({
    enabled: true,
    autoRotate: true,
    adaptiveGutter: true,
    marginMode: "a4",
    whiten: true,
    whitenStrength: 0.7,
    darkenInk: true,
    inkStrength: 0.8,
    despeckle: true,
    cleanMode: "mono",
    cleanDpi: 200,
  });
  assert.deepEqual(cleanFlags, [
    "--clean",
    "--auto-rotate",
    "--adaptive-gutter",
    "--margin-mode",
    "a4",
    "--whiten",
    "--whiten-strength",
    "0.7",
    "--darken-ink",
    "--ink-strength",
    "0.8",
    "--despeckle",
    "--clean-mode",
    "mono",
    "--clean-dpi",
    "200",
  ]);
  // Defaults produce no flags (equivalent to CLI defaults).
  assert.deepEqual(
    cleanOptionsToCliArgs({
      enabled: false,
      autoRotate: false,
      adaptiveGutter: false,
      marginMode: "keep-size",
      whiten: false,
      whitenStrength: 0.5,
      darkenInk: false,
      inkStrength: 0.5,
      despeckle: false,
      cleanMode: "auto",
      cleanDpi: 300,
    }),
    []
  );
  // cloneCleanState is a deep, mutation-safe copy.
  const copy = cloneCleanState(state);
  copy.contentBoxes[FILE][2].x0 = 0.99;
  assert.equal(getContentBox(state, FILE, 2).x0, 0.1);
});

test("backend clean-options payload carries darkenInk and inkStrength", () => {
  const defaults = sanitizeCleanOptions({});
  assert.equal(defaults.darkenInk, false);
  assert.equal(defaults.inkStrength, 0.5);
  assert.equal(defaults.enhanceText, false);
  assert.equal(defaults.enhanceStrength, 0.5);

  const payload = sanitizeCleanOptions({ darkenInk: true, inkStrength: 0.65 });
  assert.equal(payload.darkenInk, true);
  assert.equal(payload.inkStrength, 0.65);
  assert.equal(payload.protectFigures, true);

  const enhancePayload = sanitizeCleanOptions({ enhanceText: true, enhanceStrength: 0.8 });
  assert.equal(enhancePayload.enhanceText, true);
  assert.equal(enhancePayload.enhanceStrength, 0.8);
  assert.equal(enhancePayload.protectFigures, true);

  const disabledPayload = sanitizeCleanOptions({ darkenInk: true, protectFigures: false });
  assert.equal(disabledPayload.protectFigures, false);
});

test("figure protection control enablement and CLI arg mapping", () => {
  assert.equal(isFigureProtectionControlEnabled({ whiten: false, darkenInk: false }), false);
  assert.equal(isFigureProtectionControlEnabled({ whiten: true, darkenInk: false }), true);
  assert.equal(isFigureProtectionControlEnabled({ whiten: false, darkenInk: true }), true);
  assert.equal(isFigureProtectionControlEnabled({ whiten: true, darkenInk: true }), true);
  assert.equal(
    isFigureProtectionControlEnabled({ enhanceText: true, enhanceStrength: 0.5 }),
    true
  );
  assert.equal(
    isFigureProtectionControlEnabled({ enhanceText: true, enhanceStrength: 0 }),
    false
  );
  assert.equal(isFigureProtectionControlEnabled({ enhanceText: false, enhanceStrength: 0.5 }), false);
  assert.equal(isFigureProtectionControlEnabled({ superRes: true }), true);
  assert.deepEqual(cleanOptionsToCliArgs({ superRes: true }), ["--super-res"]);
  assert.deepEqual(cleanOptionsToCliArgs({ darkenInk: true }), ["--darken-ink"]);
  assert.deepEqual(cleanOptionsToCliArgs({ darkenInk: true, protectFigures: true }), [
    "--darken-ink",
  ]);
  assert.deepEqual(cleanOptionsToCliArgs({ darkenInk: true, protectFigures: false }), [
    "--darken-ink",
    "--no-protect-figures",
  ]);
  assert.deepEqual(cleanOptionsToCliArgs({ enhanceText: true }), ["--enhance-text"]);
  assert.deepEqual(
    cleanOptionsToCliArgs({ enhanceText: true, enhanceStrength: 0.5 }),
    ["--enhance-text"]
  );
  assert.deepEqual(
    cleanOptionsToCliArgs({ enhanceText: true, enhanceStrength: 0.75, protectFigures: false }),
    ["--enhance-text", "--enhance-strength", "0.75", "--no-protect-figures"]
  );
  assert.deepEqual(cleanOptionsToCliArgs({ enhanceText: false, enhanceStrength: 0.75 }), [
    "--enhance-strength",
    "0.75",
  ]);
});

test("dewarp page mode and manual mesh stay exclusive, serialize, and prune", () => {
  let state = createCleanState();
  const mesh = createDewarpMesh(2.5);
  state = setPageDewarpMode(state, FILE, 1, "auto");
  state = setPageDewarpMode(state, FILE, 2, "off");
  state = setPageDewarpMesh(state, FILE, 3, mesh);
  assert.equal(getPageDewarpMode(state, FILE, 1), "auto");
  assert.equal(getPageDewarpMode(state, FILE, 3), "");
  assert.equal(getPageDewarpMesh(state, FILE, 3).depth, 2.5);
  assert.equal(getPageDewarpMesh(state, FILE, 1), null);

  // Mode and mesh are mutually exclusive per output page.
  state = setPageDewarpMesh(state, FILE, 1, mesh);
  assert.equal(getPageDewarpMode(state, FILE, 1), "");
  assert.ok(getPageDewarpMesh(state, FILE, 1));
  state = setPageDewarpMode(state, FILE, 1, "off");
  assert.equal(getPageDewarpMesh(state, FILE, 1), null);

  const payload = toCleanBackendPayload(state, FILE);
  assert.equal(payload.pageOverrides[1].dewarpMode, "off");
  assert.equal(payload.pageOverrides[2].dewarpMode, "off");
  assert.equal(payload.pageOverrides[3].dewarpMesh.depthPerception, 2.5);
  assert.deepEqual(payload.pageOverrides[3].dewarpMesh.topPts, mesh.top);

  const flags = cleanOverridesToCliArgs(state, FILE);
  assert.equal(flags[flags.indexOf("--dewarp-pages") + 1], "1:off,2:off");
  assert.equal(
    flags[flags.indexOf("--dewarp-mesh") + 1],
    "3:0,0,0.5,0,1,0|0,1,0.5,1,1,1|2.5"
  );
  assert.deepEqual(cleanOptionsToCliArgs({ dewarp: true, dewarpDepth: 3.5 }), [
    "--dewarp",
    "--dewarp-depth",
    "3.5",
  ]);
  assert.deepEqual(cleanOptionsToCliArgs({ dewarp: true, dewarpDepth: 2.0 }), ["--dewarp"]);

  const pruned = pruneCleanState(state, FILE, { inputPages: 1, outputPages: 2 });
  assert.equal(getPageDewarpMode(pruned, FILE, 1), "off");
  assert.equal(getPageDewarpMesh(pruned, FILE, 3), null);
  assert.equal(removeFileCleanState(pruned, FILE).dewarpMeshes[FILE], undefined);

  // Deep clone keeps nested mesh arrays independent.
  const copy = cloneCleanState(state);
  copy.dewarpMeshes[FILE][3].top[1][0] = 0.9;
  assert.equal(getPageDewarpMesh(state, FILE, 3).top[1][0], 0.5);

  // Reset clears both maps for one page.
  const reset = resetPageDewarp(state, FILE, 3);
  assert.equal(getPageDewarpMesh(reset, FILE, 3), null);
  assert.throws(() => setPageDewarpMesh(state, FILE, 0, mesh), RangeError);
});

test("hasPageCleanOverrides detects rotation and per-output-page overrides and resets cleanly", () => {
  const base = createCleanState();
  const splitOutputs = [{ outputPageNumber: 1 }, { outputPageNumber: 2 }];
  assert.equal(hasPageCleanOverrides(base, FILE, 1, splitOutputs), false);

  const rotated = rotatePage(base, FILE, 1, 90);
  assert.equal(hasPageCleanOverrides(rotated, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(rotated, FILE, 2, splitOutputs), false);
  assert.equal(hasPageCleanOverrides(rotatePage(rotated, FILE, 1, -90), FILE, 1, splitOutputs), false);

  const noClean = setNoCleanPage(base, FILE, 2, true);
  assert.equal(hasPageCleanOverrides(noClean, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(noClean, FILE, 1, [1]), false);
  assert.equal(hasPageCleanOverrides(setNoCleanPage(noClean, FILE, 2, false), FILE, 1, splitOutputs), false);

  const mode = setCleanModePage(base, FILE, 2, "gray");
  assert.equal(hasPageCleanOverrides(mode, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(setCleanModePage(mode, FILE, 2, ""), FILE, 1, splitOutputs), false);

  const dewarpMode = setPageDewarpMode(base, FILE, 2, "off");
  assert.equal(hasPageCleanOverrides(dewarpMode, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(resetPageDewarp(dewarpMode, FILE, 2), FILE, 1, splitOutputs), false);

  const mesh = createDewarpMesh(2.0);
  const dewarpMesh = setPageDewarpMesh(base, FILE, 2, mesh);
  assert.equal(hasPageCleanOverrides(dewarpMesh, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(resetPageDewarp(dewarpMesh, FILE, 2), FILE, 1, splitOutputs), false);

  const box = setContentBox(base, FILE, 2, { x0: 0.1, y0: 0, x1: 1, y1: 1 });
  assert.equal(hasPageCleanOverrides(box, FILE, 1, splitOutputs), true);
  assert.equal(hasPageCleanOverrides(resetContentBox(box, FILE, 2), FILE, 1, splitOutputs), false);

  assert.equal(hasPageCleanOverrides(base, FILE, 1, [0, -1, null]), false);
});

test("removing page entries cleans empty file maps while keeping other pages intact", () => {
  let state = createCleanState();
  state = setPageRotation(state, FILE, 1, 90);
  state = setPageRotation(state, FILE, 2, 180);
  state = setContentBox(state, FILE, 1, { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 });
  state = setContentBox(state, FILE, 2, { x0: 0.2, y0: 0.2, x1: 0.8, y1: 0.8 });
  state = setCleanModePage(state, FILE, 1, "mono");
  state = setCleanModePage(state, FILE, 2, "gray");

  state = setPageRotation(state, FILE, 1, 0);
  assert.equal(state.rotatePages[FILE][1], undefined);
  assert.equal(getPageRotation(state, FILE, 2), 180);
  state = setPageRotation(state, FILE, 2, 0);
  assert.equal(state.rotatePages[FILE], undefined);

  state = setContentBox(state, FILE, 1, { ...DEFAULT_CONTENT_BOX });
  assert.equal(state.contentBoxes[FILE][1], undefined);
  assert.equal(state.contentBoxes[FILE][2].x0, 0.2);
  state = resetContentBox(state, FILE, 2);
  assert.equal(state.contentBoxes[FILE], undefined);

  state = setCleanModePage(state, FILE, 1, "");
  assert.equal(state.cleanModePages[FILE][1], undefined);
  assert.equal(getCleanModePage(state, FILE, 2), "gray");
  state = setCleanModePage(state, FILE, 2, "default");
  assert.equal(state.cleanModePages[FILE], undefined);

  const mesh = createDewarpMesh(2.0);
  state = setPageDewarpMode(state, FILE, 1, "auto");
  state = setPageDewarpMesh(state, FILE, 2, mesh);
  assert.ok(state.dewarpModePages[FILE]);
  assert.ok(state.dewarpMeshes[FILE]);
  state = setPageDewarpMode(state, FILE, 1, "");
  assert.equal(state.dewarpModePages[FILE], undefined);
  assert.ok(state.dewarpMeshes[FILE]);
  state = setPageDewarpMesh(state, FILE, 2, null);
  assert.equal(state.dewarpMeshes[FILE], undefined);

  state = setPageDewarpMode(state, FILE, 1, "auto");
  state = setPageDewarpMesh(state, FILE, 6, mesh);
  state = setPageDewarpMesh(state, FILE, 8, mesh);
  const resetOne = resetPageDewarp(state, FILE, 8);
  assert.equal(resetOne.dewarpMeshes[FILE][8], undefined);
  assert.ok(resetOne.dewarpMeshes[FILE][6]);
  assert.equal(getPageDewarpMode(resetOne, FILE, 1), "auto");
  const resetRest = resetPageDewarp(resetOne, FILE, 6);
  assert.equal(resetRest.dewarpMeshes[FILE], undefined);
  assert.ok(resetRest.dewarpModePages[FILE]);
});

test("selectedOutputPageForState is defined once and shared with page_controls", async () => {
  const item = {
    path: FILE,
    inspection: {
      pages: [
        { pageNumber: 1, action: "keep" },
        { pageNumber: 2, action: "split" },
      ],
    },
  };
  const state = { selectedOutputPages: { [`${FILE}::2`]: 3 } };
  assert.equal(selectedOutputPageForState(state, item, { pageNumber: 2 }), 3);
  assert.equal(selectedOutputPageForState(state, item, { pageNumber: 1 }), 1);
  assert.equal(
    selectedOutputPageForState({ selectedOutputPages: { [`${FILE}::1`]: 99 } }, item, {
      pageNumber: 1,
    }),
    1
  );
  assert.equal(selectedOutputPageForState(state, null, { pageNumber: 1 }), null);
  const pageControlsModule = await import("../dist/page_controls.js");
  assert.equal(pageControlsModule.selectedOutputPageForState, selectedOutputPageForState);
});
