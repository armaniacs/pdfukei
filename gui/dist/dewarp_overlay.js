// Dewarp mesh SVG overlay/editor workflow (zero-build ES module).
//
// Pure coordinate/descriptor helpers are exported for Node tests; the
// DOM-bound overlay state is created via `createDewarpOverlay` with injected
// app state/elements and dependencies.

import {
  getPageDewarpMesh,
  getPageDewarpMode,
  outputPagesForInputPage,
  setPageDewarpMesh,
  toCleanBackendPayload,
} from "./clean_controls.js";
import {
  dragMeshPoint,
  fromBackendMesh,
  halfOverlayRect,
  meshGridLines,
} from "./dewarp_mesh.js";
import { getEffectiveRtl } from "./queue.js";

export function dewarpHalfFor(
  item,
  pageInfo,
  outputPage,
  {
    directionMode = "auto",
    pagesFor = outputPagesForInputPage,
    rtlFor = getEffectiveRtl,
  } = {}
) {
  const pages = pagesFor(item?.inspection, pageInfo?.pageNumber);
  const entry = pages.find((p) => p.outputPageNumber === outputPage);
  let half = entry?.half ?? "single";
  // A split emits both halves, but RTL output order lists the right half
  // first; the Before preview still shows the full spread image.
  if (
    pages.length === 2 &&
    (half === "left" || half === "right") &&
    rtlFor(item, directionMode)
  ) {
    half = half === "left" ? "right" : "left";
  }
  return half;
}

export function dewarpEstimateKey(item, outputPage, cleanPreviewSignature) {
  return `${item.path}::${outputPage}::${cleanPreviewSignature(item, outputPage)}`;
}

export function pageDewarpIsActive({
  item,
  outputPage,
  cleanControls,
  cleanOptions,
  pageModeFor = getPageDewarpMode,
  pageMeshFor = getPageDewarpMesh,
} = {}) {
  if (!item || outputPage == null) return false;
  const mode = pageModeFor(cleanControls, item.path, outputPage);
  if (mode === "off") return false;
  if (pageMeshFor(cleanControls, item.path, outputPage) != null) return true;
  return Boolean(cleanOptions?.dewarp) || mode === "auto";
}

/** Convert a pointer event position into normalized overlay coordinates. */
export function pointerToMeshPoint({ clientX, clientY, overlayRect }) {
  return {
    x: (clientX - overlayRect.left) / overlayRect.width,
    y: (clientY - overlayRect.top) / overlayRect.height,
  };
}

/** Resolve the dragged curve/index from a handle dataset. */
export function handleDragTarget(dataset) {
  return {
    curve: dataset?.curve,
    index: Number(dataset?.index),
  };
}

/** Resolve a pointerdown target to a `.dewarp-handle` element (or null). */
export function dewarpHandleFromEventTarget(
  target,
  isElement = (value) => typeof Element !== "undefined" && value instanceof Element
) {
  return isElement(target) ? target.closest(".dewarp-handle") : null;
}

/** Overlay bounding rect relative to the displayed preview image. */
export function dewarpOverlayRect(previewMode, half) {
  return previewMode === "after"
    ? { left: 0, top: 0, width: 1, height: 1 }
    : halfOverlayRect(half);
}

/** SVG polyline descriptors for the blue dewarp grid (horizontals then verticals). */
export function dewarpPolylineDescriptors(mesh, { columns = 8, rows = 5 } = {}) {
  const grid = meshGridLines(mesh, { columns, rows });
  const descriptors = [];
  grid.horizontals.forEach((points, i) =>
    descriptors.push({
      points,
      boundary: i === 0 || i === grid.horizontals.length - 1,
    })
  );
  grid.verticals.forEach((points) => descriptors.push({ points, boundary: false }));
  return descriptors;
}

/** Descriptor list for the red control-point handles (top curve, then bottom). */
export function dewarpHandleDescriptors(mesh) {
  const handles = [];
  for (const curve of ["top", "bottom"]) {
    mesh[curve].forEach(([x, y], index) => {
      handles.push({
        curve,
        index,
        x,
        y,
        ariaLabel: `${curve === "top" ? "上辺" : "下辺"}の湾曲制御点 ${index + 1}`,
      });
    });
  }
  return handles;
}

export function createDewarpOverlay({
  state,
  el,
  invoke,
  cleanPreviewSignature,
  selectedOutputPageFor,
  documentRef = typeof document !== "undefined" ? document : null,
} = {}) {
  function estimateKey(item, outputPage) {
    return dewarpEstimateKey(item, outputPage, cleanPreviewSignature);
  }

  function pageDewarpIsActiveFor(item, outputPage) {
    return pageDewarpIsActive({
      item,
      outputPage,
      cleanControls: state.cleanControls,
      cleanOptions: state.options.clean,
    });
  }

  /** Manual mesh if set, otherwise the cached auto-estimated mesh (null when off). */
  function displayedDewarpMesh(item, outputPage) {
    if (!pageDewarpIsActiveFor(item, outputPage)) return null;
    const manual = getPageDewarpMesh(state.cleanControls, item.path, outputPage);
    if (manual) return manual;
    return state.dewarpEstimates.get(estimateKey(item, outputPage)) ?? null;
  }

  function hideDewarpOverlay() {
    if (!el.dewarpOverlay) return;
    el.dewarpOverlay.hidden = true;
  }

  function drawDewarpOverlay(item, pageInfo, outputPage, mesh) {
    if (state.previewMode === "compare") {
      hideDewarpOverlay();
      return;
    }
    if (!el.dewarpOverlay || !el.dewarpGridLines || !el.dewarpHandles || !mesh) {
      hideDewarpOverlay();
      return;
    }
    const after = state.previewMode === "after";
    const half = after
      ? null
      : dewarpHalfFor(item, pageInfo, outputPage, {
          directionMode: state.options.directionMode,
        });
    const rect = dewarpOverlayRect(state.previewMode, half);
    el.dewarpOverlay.hidden = false;
    el.dewarpOverlay.style.left = `${rect.left * 100}%`;
    el.dewarpOverlay.style.top = `${rect.top * 100}%`;
    el.dewarpOverlay.style.width = `${rect.width * 100}%`;
    el.dewarpOverlay.style.height = `${rect.height * 100}%`;
    el.dewarpOverlay.classList.toggle("is-readonly", after);

    const doc =
      documentRef ?? (typeof document !== "undefined" ? document : null);
    const polyline = (descriptor) => {
      const line = doc.createElementNS("http://www.w3.org/2000/svg", "polyline");
      line.setAttribute(
        "points",
        descriptor.points.map(([x, y]) => `${x},${y}`).join(" ")
      );
      line.setAttribute(
        "class",
        descriptor.boundary
          ? "dewarp-grid-line dewarp-grid-boundary"
          : "dewarp-grid-line"
      );
      return line;
    };
    const lines = dewarpPolylineDescriptors(mesh, { columns: 8, rows: 5 }).map(
      polyline
    );
    el.dewarpGridLines.replaceChildren(...lines);

    const handles = dewarpHandleDescriptors(mesh).map(
      ({ curve, index, x, y, ariaLabel }) => {
        const handle = doc.createElement("button");
        handle.type = "button";
        handle.className = "dewarp-handle";
        handle.dataset.curve = curve;
        handle.dataset.index = String(index);
        handle.style.left = `${x * 100}%`;
        handle.style.top = `${y * 100}%`;
        handle.setAttribute("aria-label", ariaLabel);
        return handle;
      }
    );
    el.dewarpHandles.replaceChildren(...handles);
  }

  /**
   * Redraw the mesh for the selected output page. Auto meshes are fetched once
   * per configuration signature and cached; no IPC runs while dragging.
   */
  async function refreshDewarpOverlay(item, pageInfo) {
    if (!el.dewarpOverlay) return;
    if (!item || !pageInfo || el.previewCanvasWrap.hidden || state.previewMode === "compare") {
      hideDewarpOverlay();
      return;
    }
    const outputPage = selectedOutputPageFor(item, pageInfo);
    if (outputPage == null || !pageDewarpIsActiveFor(item, outputPage)) {
      hideDewarpOverlay();
      return;
    }
    const mesh = displayedDewarpMesh(item, outputPage);
    if (mesh) {
      drawDewarpOverlay(item, pageInfo, outputPage, mesh);
      return;
    }
    hideDewarpOverlay();
    if (!invoke) return;
    const key = estimateKey(item, outputPage);
    if (state.dewarpEstimates.has(key) || state.dewarpEstimatePending.has(key)) return;
    state.dewarpEstimatePending.add(key);
    const modeAtRequest = state.previewMode;
    try {
      const res = await invoke("estimate_dewarp_mesh", {
        path: item.path,
        outputPageNumber: outputPage,
        options: state.options,
        pageOverrides: item.overrides,
        cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
      });
      const estimated = fromBackendMesh(res?.mesh);
      if (estimated) state.dewarpEstimates.set(key, estimated);
    } catch {
      // The preview error path already reports failures; a missing mesh just
      // hides the editor overlay.
    } finally {
      state.dewarpEstimatePending.delete(key);
    }
    if (
      state.selectedPath === item.path &&
      state.currentPage === pageInfo.pageNumber &&
      state.previewMode === modeAtRequest
    ) {
      const current = displayedDewarpMesh(item, outputPage);
      if (current && estimateKey(item, outputPage) === key) {
        drawDewarpOverlay(item, pageInfo, outputPage, current);
      }
    }
  }

  // Dragging redraws the SVG grid at animation-frame rate; the expensive IPC
  // (After preview + speculative reschedule) fires once on pointerup.
  function bindDragEvents({ selectedCleanContext, refreshAfterCleanOverride }) {
    el.dewarpHandles?.addEventListener("pointerdown", (e) => {
      const handle = dewarpHandleFromEventTarget(e.target);
      if (!handle || state.previewMode !== "before") return;
      const ctx = selectedCleanContext();
      if (!ctx || ctx.outputPage == null) return;
      const startMesh = displayedDewarpMesh(ctx.item, ctx.outputPage);
      if (!startMesh) return;
      const overlayRect = el.dewarpOverlay?.getBoundingClientRect();
      if (!overlayRect || overlayRect.width <= 0 || overlayRect.height <= 0) return;
      e.preventDefault();
      let draft = startMesh;
      let frame = null;
      const target = handleDragTarget(handle.dataset);
      const onMove = (ev) => {
        const { x, y } = pointerToMeshPoint({
          clientX: ev.clientX,
          clientY: ev.clientY,
          overlayRect,
        });
        draft = dragMeshPoint(draft, target, { x, y });
        if (frame == null) {
          frame = requestAnimationFrame(() => {
            frame = null;
            drawDewarpOverlay(ctx.item, ctx.pageInfo, ctx.outputPage, draft);
          });
        }
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        if (frame != null) cancelAnimationFrame(frame);
        state.cleanControls = setPageDewarpMesh(
          state.cleanControls,
          ctx.item.path,
          ctx.outputPage,
          draft
        );
        refreshAfterCleanOverride();
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    });
  }

  return {
    dewarpHalfFor: (item, pageInfo, outputPage) =>
      dewarpHalfFor(item, pageInfo, outputPage, {
        directionMode: state.options.directionMode,
      }),
    dewarpEstimateKey: estimateKey,
    pageDewarpIsActive: pageDewarpIsActiveFor,
    displayedDewarpMesh,
    hideDewarpOverlay,
    drawDewarpOverlay,
    refreshDewarpOverlay,
    bindDragEvents,
  };
}
