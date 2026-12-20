// Pure (DOM-free) scan-cleanup page override state and CLI flag mapping.
//
// State shape:
//   {
//     rotatePages: { [filePath]: { [inputPage]: degrees } },
//     contentBoxes: { [filePath]: { [outputPage]: { x0, y0, x1, y1 } } },
//     cleanModePages: { [filePath]: { [outputPage]: "auto"|"gray"|"mono"|"off" } },
//     noCleanPages: { [filePath]: number[] },
//     dewarpModePages: { [filePath]: { [outputPage]: "auto"|"off" } },
//     dewarpMeshes: { [filePath]: { [outputPage]: { top, bottom, depth } } },
//   }
// Page rotations target 1-based input pages (--rotate-pages); content boxes,
// clean modes, no-clean overrides, and dewarp overrides target 1-based output
// pages. Coordinates are normalized to the displayed image top-left origin
// [0, 1] (matching core `NormalizedRect` / `DewarpMesh`).

import { sanitizeDewarpMesh, toBackendMesh, toCliMeshSpec } from "./dewarp_mesh.js";

export const MIN_CONTENT_BOX_SIZE = 0.05;
export const DEFAULT_CONTENT_BOX = Object.freeze({ x0: 0, y0: 0, x1: 1, y1: 1 });
export const CLEAN_MODE_VALUES = Object.freeze(["auto", "gray", "mono", "off"]);
export const DEWARP_MODE_VALUES = Object.freeze(["auto", "off"]);
const VALID_MARGIN_MODES = new Set(["keep-size", "trim", "a4", "b5"]);
const VALID_CLEAN_MODES = new Set(["auto", "gray", "mono"]);
const VALID_DEWARP_MODES = new Set(DEWARP_MODE_VALUES);

function isPlainObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function cloneNested(source) {
  const out = {};
  if (!isPlainObject(source)) return out;
  for (const [key, map] of Object.entries(source)) {
    if (!isPlainObject(map)) continue;
    const copied = {};
    for (const [k, v] of Object.entries(map)) {
      copied[k] = isPlainObject(v) ? { ...v } : v;
    }
    out[key] = copied;
  }
  return out;
}

function cloneArrays(source) {
  const out = {};
  if (!isPlainObject(source)) return out;
  for (const [key, arr] of Object.entries(source)) {
    if (Array.isArray(arr)) out[key] = arr.slice();
  }
  return out;
}

function cloneMeshMap(source) {
  const out = {};
  if (!isPlainObject(source)) return out;
  for (const [key, map] of Object.entries(source)) {
    if (!isPlainObject(map)) continue;
    const copied = {};
    for (const [k, mesh] of Object.entries(map)) {
      if (isPlainObject(mesh)) copied[k] = structuredClone(mesh);
    }
    out[key] = copied;
  }
  return out;
}

export function cloneCleanState(state) {
  const src = state ?? {};
  return {
    rotatePages: cloneNested(src.rotatePages),
    contentBoxes: cloneNested(src.contentBoxes),
    cleanModePages: cloneNested(src.cleanModePages),
    noCleanPages: cloneArrays(src.noCleanPages),
    dewarpModePages: cloneNested(src.dewarpModePages),
    dewarpMeshes: cloneMeshMap(src.dewarpMeshes),
  };
}

export function createCleanState() {
  return cloneCleanState({});
}

function ensureFileMap(state, field, filePath) {
  if (!state[field][filePath]) state[field][filePath] = {};
  return state[field][filePath];
}

function ensureFileArray(state, filePath) {
  if (!Array.isArray(state.noCleanPages[filePath])) state.noCleanPages[filePath] = [];
  return state.noCleanPages[filePath];
}

function cleanupEmptyFile(state, field, filePath) {
  const map = state[field][filePath];
  if (map && Object.keys(map).length === 0) delete state[field][filePath];
}

function clamp01(value, fallback) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(1, Math.max(0, value));
}

function round6(value) {
  return Math.round(value * 1e6) / 1e6;
}

export function normalizeRotation(degrees) {
  if (typeof degrees !== "number" || !Number.isFinite(degrees)) return 0;
  const snapped = Math.round(degrees / 90) * 90;
  return ((snapped % 360) + 360) % 360;
}

export function getPageRotation(state, filePath, inputPage) {
  const value = state?.rotatePages?.[filePath]?.[inputPage];
  return typeof value === "number" && Number.isFinite(value) ? normalizeRotation(value) : 0;
}

export function setPageRotation(state, filePath, inputPage, degrees) {
  if (!Number.isInteger(inputPage) || inputPage < 1) {
    throw new RangeError("inputPage must be a positive integer");
  }
  const next = cloneCleanState(state);
  const value = normalizeRotation(degrees);
  if (value === 0) {
    const map = next.rotatePages[filePath];
    if (map) {
      delete map[inputPage];
      cleanupEmptyFile(next, "rotatePages", filePath);
    }
    return next;
  }
  ensureFileMap(next, "rotatePages", filePath)[inputPage] = value;
  return next;
}

export function rotatePage(state, filePath, inputPage, deltaDegrees) {
  const current = getPageRotation(state, filePath, inputPage);
  return setPageRotation(state, filePath, inputPage, current + deltaDegrees);
}

export function clampContentBox(rect, minSize = MIN_CONTENT_BOX_SIZE) {
  const src = isPlainObject(rect) ? rect : {};
  const min = Math.min(1, Math.max(0, Number.isFinite(minSize) ? minSize : MIN_CONTENT_BOX_SIZE));
  let x0 = clamp01(src.x0, DEFAULT_CONTENT_BOX.x0);
  let y0 = clamp01(src.y0, DEFAULT_CONTENT_BOX.y0);
  let x1 = clamp01(src.x1, DEFAULT_CONTENT_BOX.x1);
  let y1 = clamp01(src.y1, DEFAULT_CONTENT_BOX.y1);
  if (x1 < x0) [x0, x1] = [x1, x0];
  if (y1 < y0) [y0, y1] = [y1, y0];
  if (x1 - x0 < min) {
    if (x0 + min <= 1) {
      x1 = x0 + min;
    } else {
      x0 = 1 - min;
      x1 = 1;
    }
  }
  if (y1 - y0 < min) {
    if (y0 + min <= 1) {
      y1 = y0 + min;
    } else {
      y0 = 1 - min;
      y1 = 1;
    }
  }
  return {
    x0: round6(x0),
    y0: round6(y0),
    x1: round6(x1),
    y1: round6(y1),
  };
}

function isFullContentBox(rect) {
  return (
    rect.x0 === DEFAULT_CONTENT_BOX.x0 &&
    rect.y0 === DEFAULT_CONTENT_BOX.y0 &&
    rect.x1 === DEFAULT_CONTENT_BOX.x1 &&
    rect.y1 === DEFAULT_CONTENT_BOX.y1
  );
}

export function getContentBox(state, filePath, outputPage) {
  const value = state?.contentBoxes?.[filePath]?.[outputPage];
  if (!isPlainObject(value)) return { ...DEFAULT_CONTENT_BOX };
  return clampContentBox(value);
}

export function setContentBox(state, filePath, outputPage, rect, minSize = MIN_CONTENT_BOX_SIZE) {
  if (!Number.isInteger(outputPage) || outputPage < 1) {
    throw new RangeError("outputPage must be a positive integer");
  }
  const normalized = clampContentBox(rect, minSize);
  const next = cloneCleanState(state);
  if (isFullContentBox(normalized)) {
    const map = next.contentBoxes[filePath];
    if (map) {
      delete map[outputPage];
      cleanupEmptyFile(next, "contentBoxes", filePath);
    }
    return next;
  }
  ensureFileMap(next, "contentBoxes", filePath)[outputPage] = normalized;
  return next;
}

export function dragContentBoxEdge(
  state,
  filePath,
  outputPage,
  edge,
  value,
  minSize = MIN_CONTENT_BOX_SIZE
) {
  if (typeof value !== "number" || !Number.isFinite(value)) return cloneCleanState(state);
  const min = Math.min(1, Math.max(0, Number.isFinite(minSize) ? minSize : MIN_CONTENT_BOX_SIZE));
  const current = getContentBox(state, filePath, outputPage);
  const v = Math.min(1, Math.max(0, value));
  let nextRect = { ...current };
  if (edge === "left") {
    nextRect.x0 = Math.min(v, current.x1 - min);
  } else if (edge === "right") {
    nextRect.x1 = Math.max(v, current.x0 + min);
  } else if (edge === "top") {
    nextRect.y0 = Math.min(v, current.y1 - min);
  } else if (edge === "bottom") {
    nextRect.y1 = Math.max(v, current.y0 + min);
  } else {
    return cloneCleanState(state);
  }
  return setContentBox(state, filePath, outputPage, nextRect, min);
}

export function resetContentBox(state, filePath, outputPage) {
  const next = cloneCleanState(state);
  const map = next.contentBoxes[filePath];
  if (map) {
    delete map[outputPage];
    cleanupEmptyFile(next, "contentBoxes", filePath);
  }
  return next;
}

export function getCleanModePage(state, filePath, outputPage) {
  const value = state?.cleanModePages?.[filePath]?.[outputPage];
  return typeof value === "string" && CLEAN_MODE_VALUES.includes(value) ? value : "";
}

export function setCleanModePage(state, filePath, outputPage, mode) {
  if (!Number.isInteger(outputPage) || outputPage < 1) {
    throw new RangeError("outputPage must be a positive integer");
  }
  const next = cloneCleanState(state);
  const normalized = typeof mode === "string" ? mode.trim() : "";
  if (!normalized || normalized === "default" || !CLEAN_MODE_VALUES.includes(normalized)) {
    const map = next.cleanModePages[filePath];
    if (map) {
      delete map[outputPage];
      cleanupEmptyFile(next, "cleanModePages", filePath);
    }
    return next;
  }
  ensureFileMap(next, "cleanModePages", filePath)[outputPage] = normalized;
  return next;
}

export function isNoCleanPage(state, filePath, outputPage) {
  const list = state?.noCleanPages?.[filePath];
  return Array.isArray(list) && list.includes(outputPage);
}

export function setNoCleanPage(state, filePath, outputPage, disabled) {
  if (!Number.isInteger(outputPage) || outputPage < 1) {
    throw new RangeError("outputPage must be a positive integer");
  }
  const next = cloneCleanState(state);
  const list = new Set(ensureFileArray(next, filePath));
  if (disabled === true) {
    list.add(outputPage);
  } else {
    list.delete(outputPage);
  }
  if (list.size === 0) {
    delete next.noCleanPages[filePath];
  } else {
    next.noCleanPages[filePath] = [...list].sort((a, b) => a - b);
  }
  return next;
}

/** Per-output-page dewarp mode override (`--dewarp-pages`): "" (default), "auto", or "off". */
export function getPageDewarpMode(state, filePath, outputPage) {
  const value = state?.dewarpModePages?.[filePath]?.[outputPage];
  return typeof value === "string" && VALID_DEWARP_MODES.has(value) ? value : "";
}

export function setPageDewarpMode(state, filePath, outputPage, mode) {
  if (!Number.isInteger(outputPage) || outputPage < 1) {
    throw new RangeError("outputPage must be a positive integer");
  }
  const next = cloneCleanState(state);
  const normalized = typeof mode === "string" ? mode.trim() : "";
  if (!normalized || normalized === "default" || !VALID_DEWARP_MODES.has(normalized)) {
    const map = next.dewarpModePages[filePath];
    if (map) {
      delete map[outputPage];
      cleanupEmptyFile(next, "dewarpModePages", filePath);
    }
    return next;
  }
  // A mode override and a manual mesh are mutually exclusive (core
  // precedence: off > manual mesh > auto).
  const meshMap = next.dewarpMeshes[filePath];
  if (meshMap) {
    delete meshMap[outputPage];
    cleanupEmptyFile(next, "dewarpMeshes", filePath);
  }
  ensureFileMap(next, "dewarpModePages", filePath)[outputPage] = normalized;
  return next;
}

/** Manual dewarp mesh for one output page (null when unset). */
export function getPageDewarpMesh(state, filePath, outputPage) {
  const value = state?.dewarpMeshes?.[filePath]?.[outputPage];
  return isPlainObject(value) ? sanitizeDewarpMesh(value) : null;
}

export function setPageDewarpMesh(state, filePath, outputPage, mesh) {
  if (!Number.isInteger(outputPage) || outputPage < 1) {
    throw new RangeError("outputPage must be a positive integer");
  }
  const next = cloneCleanState(state);
  const map = next.dewarpModePages[filePath];
  if (map) {
    delete map[outputPage];
    cleanupEmptyFile(next, "dewarpModePages", filePath);
  }
  const normalized = sanitizeDewarpMesh(mesh);
  if (!normalized) {
    const meshMap = next.dewarpMeshes[filePath];
    if (meshMap) {
      delete meshMap[outputPage];
      cleanupEmptyFile(next, "dewarpMeshes", filePath);
    }
    return next;
  }
  ensureFileMap(next, "dewarpMeshes", filePath)[outputPage] = normalized;
  return next;
}

/** Clear both the dewarp mode override and manual mesh for one output page. */
export function resetPageDewarp(state, filePath, outputPage) {
  const next = cloneCleanState(state);
  for (const field of ["dewarpModePages", "dewarpMeshes"]) {
    const map = next[field][filePath];
    if (map) {
      delete map[outputPage];
      cleanupEmptyFile(next, field, filePath);
    }
  }
  return next;
}

export function removeFileCleanState(state, filePath) {
  const next = cloneCleanState(state);
  delete next.rotatePages[filePath];
  delete next.contentBoxes[filePath];
  delete next.cleanModePages[filePath];
  delete next.noCleanPages[filePath];
  delete next.dewarpModePages[filePath];
  delete next.dewarpMeshes[filePath];
  return next;
}

export function resetCleanControlsForFile(state, filePath) {
  return removeFileCleanState(state, filePath);
}

export function pruneCleanState(state, filePath, { inputPages, outputPages } = {}) {
  const next = cloneCleanState(state);
  const pruneMap = (field, maxPage) => {
    const map = next[field][filePath];
    if (!map) return;
    if (typeof maxPage === "number") {
      for (const key of Object.keys(map)) {
        const page = Number(key);
        if (!Number.isInteger(page) || page < 1 || page > maxPage) delete map[key];
      }
    }
    cleanupEmptyFile(next, field, filePath);
  };
  pruneMap("rotatePages", inputPages);
  pruneMap("contentBoxes", outputPages);
  pruneMap("cleanModePages", outputPages);
  pruneMap("dewarpModePages", outputPages);
  pruneMap("dewarpMeshes", outputPages);
  const noCleanList = next.noCleanPages[filePath];
  if (Array.isArray(noCleanList)) {
    const filtered = noCleanList.filter(
      (page) =>
        Number.isInteger(page) &&
        page >= 1 &&
        (typeof outputPages !== "number" || page <= outputPages)
    );
    if (filtered.length === 0) delete next.noCleanPages[filePath];
    else next.noCleanPages[filePath] = [...new Set(filtered)].sort((a, b) => a - b);
  }
  return next;
}

/** List all 1-based output pages produced by one input page (empty if dropped). */
export function outputPagesForInputPage(inspection, inputPageNumber) {
  const pages = inspection?.pages;
  if (!Array.isArray(pages)) return [];
  let outputPage = 1;
  for (const pg of pages) {
    const action = pg?.action ?? pg?.autoAction ?? "keep";
    const isSplit = action === "split" || action === "split_tb";
    const count = isSplit ? 2 : action === "drop" ? 0 : 1;
    if (pg?.pageNumber === inputPageNumber) {
      if (count === 0) return [];
      if (isSplit) {
        return [
          { outputPageNumber: outputPage, half: "left" },
          { outputPageNumber: outputPage + 1, half: "right" },
        ];
      }
      return [
        {
          outputPageNumber: outputPage,
          half: action === "left" ? "left" : action === "right" ? "right" : "single",
        },
      ];
    }
    outputPage += count;
  }
  return [];
}

/** Clamp a selected output page to one of the input page's valid outputs. */
export function normalizeSelectedOutputPage(pages, selected) {
  if (!Array.isArray(pages) || pages.length === 0) return null;
  const n = Number(selected);
  if (Number.isInteger(n) && pages.some((p) => p.outputPageNumber === n)) return n;
  return pages[0].outputPageNumber;
}

/** Map a 1-based input page number to its first 1-based output page (or null if dropped). */
export function inputPageToOutputPage(inspection, inputPageNumber) {
  const pages = outputPagesForInputPage(inspection, inputPageNumber);
  return pages.length > 0 ? pages[0].outputPageNumber : null;
}

/** Whether the figure/photo protection toggle is interactive (`whiten || darkenInk || enhanceText with strength > 0`). */
export function isFigureProtectionControlEnabled(clean) {
  return Boolean(
    clean?.whiten ||
      clean?.darkenInk ||
      (clean?.enhanceText && clean?.enhanceStrength > 0)
  );
}

/** Map clean setting values to the equivalent non-default CLI flags. */
export function cleanOptionsToCliArgs(clean) {
  const c = isPlainObject(clean) ? clean : {};
  const args = [];
  if (c.enabled) args.push("--clean");
  if (c.autoRotate) args.push("--auto-rotate");
  if (c.adaptiveGutter) args.push("--adaptive-gutter");
  if (VALID_MARGIN_MODES.has(c.marginMode) && c.marginMode !== "keep-size") {
    args.push("--margin-mode", c.marginMode);
  }
  if (c.whiten) args.push("--whiten");
  if (typeof c.whitenStrength === "number" && Number.isFinite(c.whitenStrength) && c.whitenStrength !== 0.5) {
    args.push("--whiten-strength", String(c.whitenStrength));
  }
  if (c.darkenInk) args.push("--darken-ink");
  if (typeof c.inkStrength === "number" && Number.isFinite(c.inkStrength) && c.inkStrength !== 0.5) {
    args.push("--ink-strength", String(c.inkStrength));
  }
  if (c.enhanceText) args.push("--enhance-text");
  if (
    typeof c.enhanceStrength === "number" &&
    Number.isFinite(c.enhanceStrength) &&
    c.enhanceStrength !== 0.5
  ) {
    args.push("--enhance-strength", String(c.enhanceStrength));
  }
  if (c.protectFigures === false) args.push("--no-protect-figures");
  if (c.despeckle) args.push("--despeckle");
  if (VALID_CLEAN_MODES.has(c.cleanMode) && c.cleanMode !== "auto") {
    args.push("--clean-mode", c.cleanMode);
  }
  if (typeof c.cleanDpi === "number" && Number.isFinite(c.cleanDpi) && c.cleanDpi !== 300) {
    args.push("--clean-dpi", String(c.cleanDpi));
  }
  if (c.dewarp) args.push("--dewarp");
  if (
    typeof c.dewarpDepth === "number" &&
    Number.isFinite(c.dewarpDepth) &&
    c.dewarpDepth !== 2.0
  ) {
    args.push("--dewarp-depth", String(c.dewarpDepth));
  }
  return args;
}

function formatBox(rect) {
  return [rect.x0, rect.y0, rect.x1, rect.y1].map((v) => String(round6(v))).join(",");
}

/** Map per-file clean overrides to the equivalent non-default CLI flags. */
export function cleanOverridesToCliArgs(state, filePath) {
  const args = [];
  const rotate = state?.rotatePages?.[filePath] ?? {};
  const rotateEntries = Object.entries(rotate)
    .map(([page, deg]) => [Number(page), normalizeRotation(Number(deg))])
    .filter(([page, deg]) => Number.isInteger(page) && page >= 1 && deg !== 0)
    .sort((a, b) => a[0] - b[0])
    .map(([page, deg]) => `${page}:${deg}`);
  if (rotateEntries.length > 0) args.push("--rotate-pages", rotateEntries.join(","));

  const boxes = state?.contentBoxes?.[filePath] ?? {};
  const boxEntries = Object.entries(boxes)
    .map(([page, rect]) => [Number(page), clampContentBox(rect)])
    .filter(([page]) => Number.isInteger(page) && page >= 1)
    .sort((a, b) => a[0] - b[0])
    .map(([page, rect]) => `${page}:${formatBox(rect)}`);
  if (boxEntries.length > 0) args.push("--content-box", boxEntries.join(";"));

  const modes = state?.cleanModePages?.[filePath] ?? {};
  const modeEntries = Object.entries(modes)
    .filter(([page, mode]) => Number(page) >= 1 && CLEAN_MODE_VALUES.includes(mode))
    .sort((a, b) => Number(a[0]) - Number(b[0]))
    .map(([page, mode]) => `${page}:${mode}`);
  if (modeEntries.length > 0) args.push("--clean-mode-pages", modeEntries.join(","));

  const noClean = state?.noCleanPages?.[filePath] ?? [];
  if (Array.isArray(noClean) && noClean.length > 0) {
    args.push("--no-clean-pages", [...new Set(noClean)].sort((a, b) => a - b).join(","));
  }

  const dewarpModes = state?.dewarpModePages?.[filePath] ?? {};
  const dewarpModeEntries = Object.entries(dewarpModes)
    .filter(([page, mode]) => Number(page) >= 1 && VALID_DEWARP_MODES.has(mode))
    .sort((a, b) => Number(a[0]) - Number(b[0]))
    .map(([page, mode]) => `${page}:${mode}`);
  if (dewarpModeEntries.length > 0) {
    args.push("--dewarp-pages", dewarpModeEntries.join(","));
  }

  const meshes = state?.dewarpMeshes?.[filePath] ?? {};
  const meshEntries = Object.entries(meshes)
    .map(([page, mesh]) => [Number(page), sanitizeDewarpMesh(mesh)])
    .filter(([page, mesh]) => Number.isInteger(page) && page >= 1 && mesh)
    .sort((a, b) => a[0] - b[0])
    .map(([page, mesh]) => toCliMeshSpec(mesh, page));
  if (meshEntries.length > 0) {
    args.push("--dewarp-mesh", meshEntries.join(";"));
  }
  return args;
}

/** Serialize per-file clean overrides for the Tauri backend DTO. */
export function toCleanBackendPayload(state, filePath) {
  const rotatePages = {};
  const rotate = state?.rotatePages?.[filePath] ?? {};
  for (const [page, deg] of Object.entries(rotate)) {
    const p = Number(page);
    const d = normalizeRotation(Number(deg));
    if (Number.isInteger(p) && p >= 1 && d !== 0) rotatePages[String(p)] = d;
  }

  const pageOverrides = {};
  const outputPages = new Set();
  for (const page of Object.keys(state?.contentBoxes?.[filePath] ?? {})) outputPages.add(Number(page));
  for (const page of Object.keys(state?.cleanModePages?.[filePath] ?? {})) outputPages.add(Number(page));
  for (const page of state?.noCleanPages?.[filePath] ?? []) outputPages.add(Number(page));
  for (const page of Object.keys(state?.dewarpModePages?.[filePath] ?? {})) outputPages.add(Number(page));
  for (const page of Object.keys(state?.dewarpMeshes?.[filePath] ?? {})) outputPages.add(Number(page));

  for (const page of [...outputPages].filter((n) => Number.isInteger(n) && n >= 1).sort((a, b) => a - b)) {
    const storedBox = state?.contentBoxes?.[filePath]?.[page];
    const contentBox = isPlainObject(storedBox)
      ? (() => {
          const r = clampContentBox(storedBox);
          return isFullContentBox(r) ? null : [r.x0, r.y0, r.x1, r.y1];
        })()
      : null;
    const mode = getCleanModePage(state, filePath, page) || null;
    const noClean = isNoCleanPage(state, filePath, page);
    const dewarpMode = getPageDewarpMode(state, filePath, page) || null;
    const manualMesh = getPageDewarpMesh(state, filePath, page);
    const dewarpMesh = manualMesh ? toBackendMesh(manualMesh) : null;
    if (
      contentBox === null &&
      mode === null &&
      !noClean &&
      dewarpMode === null &&
      dewarpMesh === null
    ) {
      continue;
    }
    pageOverrides[String(page)] = {
      contentBox,
      noClean,
      mode,
      dewarpMode,
      dewarpMesh,
    };
  }
  return { rotatePages, pageOverrides };
}
