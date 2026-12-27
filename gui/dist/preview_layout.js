// Preview zoom/pan, spread layout, and response display workflow
// (zero-build ES module).
//
// Pure layout/zoom helpers are exported for Node tests; DOM-bound response
// rendering and input wiring live in `createPreviewLayout` with injected
// app state/elements and sibling-module callbacks.

import {
  DEFAULT_PREVIEW_RENDER_WIDTH,
  PREVIEW_SPREAD_GAP_PX,
  canStepPreviewZoom,
  clampComparisonPercent,
  computeFitScale,
  computeSpreadFitScale,
  computeSpreadLayout,
  pageCssSize,
  panScrollOffset,
  resolvePreviewPageSize,
  shiftWheelHorizontalDelta,
  stepPreviewZoom,
  setActualSizeZoom,
  setFitZoom,
} from "./preview_view.js";
import { getFilteredPages } from "./queue.js";

export const PREVIEW_FIT_PADDING = 24;

export function isSpaceKey(event) {
  return event.key === " " || event.code === "Space";
}

export function isTextEditingTarget(target) {
  if (typeof HTMLElement === "undefined" || !(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  return ["INPUT", "TEXTAREA", "SELECT", "BUTTON", "SUMMARY"].includes(target.tagName);
}

/** Pure model for the preview zoom toolbar / hand-tool active state. */
export function previewZoomControlsModel({ zoom, previewVisible, previewMode } = {}) {
  const z = zoom && typeof zoom === "object" ? zoom : {};
  const compareMode = previewMode === "compare";
  const handActive = !compareMode && (z.handTool === true || z.spaceHeld === true);
  return {
    previewVisible: Boolean(previewVisible),
    zoomOutDisabled: !canStepPreviewZoom(z, -1),
    zoomInDisabled: !canStepPreviewZoom(z, 1),
    fitActive: z.mode === "fit",
    actualSizeActive: z.mode === "manual" && Math.abs(z.percent - 100) < 1e-6,
    compareMode,
    handActive,
    handDisabled: compareMode,
  };
}

/** Combined physical page size for an After spread layout. */
export function afterSpreadPageSize(slotEntries, layout) {
  return {
    widthPt:
      layout === "row"
        ? slotEntries.reduce((sum, s) => sum + s.pageSize.widthPt, 0)
        : Math.max(...slotEntries.map((s) => s.pageSize.widthPt)),
    heightPt:
      layout === "column"
        ? slotEntries.reduce((sum, s) => sum + s.pageSize.heightPt, 0)
        : Math.max(...slotEntries.map((s) => s.pageSize.heightPt)),
    hasPhysicalSize: slotEntries.every((s) => s.pageSize.hasPhysicalSize),
  };
}

/** Normalized center anchor of the current canvas inside the scroll viewport. */
export function previewCenterAnchor({
  preserveCenter = false,
  hidden = false,
  stageRect,
  stageClientWidth,
  stageClientHeight,
  rect,
} = {}) {
  let centerX = 0.5;
  let centerY = 0.5;
  if (preserveCenter && !hidden) {
    if (rect.width > 0) {
      centerX = (stageRect.left + stageClientWidth / 2 - rect.left) / rect.width;
    }
    if (rect.height > 0) {
      centerY = (stageRect.top + stageClientHeight / 2 - rect.top) / rect.height;
    }
  }
  return { centerX, centerY };
}

/** Scroll deltas needed to keep the normalized anchor centered after a resize. */
export function preserveCenterScrollDelta({
  stageRect,
  stageClientWidth,
  stageClientHeight,
  rect,
  centerX,
  centerY,
}) {
  return {
    deltaX: rect.left + centerX * rect.width - (stageRect.left + stageClientWidth / 2),
    deltaY: rect.top + centerY * rect.height - (stageRect.top + stageClientHeight / 2),
  };
}

/** True when a hand-tool drag moved past the click-suppression threshold. */
export function isPanMoved(startX, startY, currentX, currentY) {
  return Math.hypot(currentX - startX, currentY - startY) > 4;
}

/** High-res renders are accepted when they are at least as sharp as the current one. */
export function shouldAcceptHighRes(bucket, currentBucket) {
  return !(bucket < currentBucket);
}

/** Active After preview card (selected card first, then the first card). */
export function activeAfterCard(el, outputPageNumber = null) {
  if (!el?.afterSpreadWrap || el.afterSpreadWrap.hidden) return null;
  if (outputPageNumber != null) {
    return el.afterSpreadWrap.querySelector(
      `.preview-page-card[data-output-page="${outputPageNumber}"]`
    );
  }
  return (
    el.afterSpreadWrap.querySelector(".preview-page-card.is-selected") ??
    el.afterSpreadWrap.querySelector(".preview-page-card")
  );
}

export function createPreviewLayout({
  state,
  el,
  attachCleanOverlaysToTarget,
  updateSplitOverlay,
  updateCleanPageControls,
  selectedOutputPageFor,
  afterSlotBaseKey,
  schedulePreviewHighRes,
  documentRef = typeof document !== "undefined" ? document : null,
} = {}) {
  let previewStageObserver = null;
  let previewPanState = null;
  let previewPanMoved = false;

  function updatePreviewZoomControls() {
    const z = state.previewZoom;
    const previewVisible = Boolean(el.previewCanvasWrap && !el.previewCanvasWrap.hidden);
    const model = previewZoomControlsModel({
      zoom: z,
      previewVisible,
      previewMode: state.previewMode,
    });
    if (el.previewZoomBar) el.previewZoomBar.hidden = !model.previewVisible;
    if (el.btnPreviewZoomOut) el.btnPreviewZoomOut.disabled = model.zoomOutDisabled;
    if (el.btnPreviewZoomIn) el.btnPreviewZoomIn.disabled = model.zoomInDisabled;
    if (el.btnPreviewFit) el.btnPreviewFit.classList.toggle("is-active", model.fitActive);
    if (el.btnPreviewActualSize) {
      el.btnPreviewActualSize.classList.toggle("is-active", model.actualSizeActive);
    }
    if (el.btnPreviewHandTool) {
      el.btnPreviewHandTool.disabled = model.handDisabled;
      el.btnPreviewHandTool.setAttribute("aria-pressed", String(model.handActive));
      el.btnPreviewHandTool.classList.toggle("is-active", model.handActive);
    }
    if (el.previewStage) el.previewStage.classList.toggle("is-hand-tool", model.handActive);
  }

  function applyPreviewZoomState(nextState) {
    state.previewZoom = { ...state.previewZoom, ...nextState };
    applyPreviewLayout({ preserveCenter: true });
    updatePreviewZoomControls();
    schedulePreviewHighRes();
  }

  function handlePreviewStageResize() {
    if (el.previewCanvasWrap?.hidden || !(state.previewPageSize.widthPt > 0)) return;
    if (state.previewZoom.mode === "fit") {
      applyPreviewLayout();
    }
  }

  function applyPreviewLayout({ preserveCenter = false, resetScroll = false } = {}) {
    const stage = el.previewScroll;
    if (!stage || !el.previewCanvasWrap) {
      updatePreviewZoomControls();
      return;
    }
    const computeCenter = () => {
      let centerX = 0.5;
      let centerY = 0.5;
      if (preserveCenter && !el.previewCanvasWrap.hidden) {
        const stageRect = stage.getBoundingClientRect();
        const rect = el.previewCanvasWrap.getBoundingClientRect();
        ({ centerX, centerY } = previewCenterAnchor({
          preserveCenter: true,
          hidden: false,
          stageRect,
          stageClientWidth: stage.clientWidth,
          stageClientHeight: stage.clientHeight,
          rect,
        }));
      }
      return { centerX, centerY };
    };
    const scrollToPreservedCenter = ({ centerX, centerY }) => {
      const stageRect = stage.getBoundingClientRect();
      const rect = el.previewCanvasWrap.getBoundingClientRect();
      const { deltaX, deltaY } = preserveCenterScrollDelta({
        stageRect,
        stageClientWidth: stage.clientWidth,
        stageClientHeight: stage.clientHeight,
        rect,
        centerX,
        centerY,
      });
      stage.scrollLeft += deltaX;
      stage.scrollTop += deltaY;
    };

    const afterState = state.previewMode === "after" ? state.previewAfterState : null;
    if (afterState && afterState.slots.length > 0) {
      const pages = afterState.slots.map((slot) => slot.pageSize);
      if (pages.some((p) => !(p.widthPt > 0) || !(p.heightPt > 0))) {
        updatePreviewZoomControls();
        return;
      }
      let spread;
      if (state.previewZoom.mode === "fit") {
        spread = computeSpreadFitScale({
          viewportWidth: stage.clientWidth,
          viewportHeight: stage.clientHeight,
          pages,
          layout: afterState.layout,
          padding: PREVIEW_FIT_PADDING,
          gap: PREVIEW_SPREAD_GAP_PX,
        });
        state.previewZoom.fitPercent = spread.percent;
        state.previewZoom.percent = spread.percent;
      } else {
        spread = computeSpreadLayout({
          pages,
          layout: afterState.layout,
          zoomPercent: state.previewZoom.percent,
          gap: PREVIEW_SPREAD_GAP_PX,
        });
      }
      if (spread.items.length === 0) {
        updatePreviewZoomControls();
        return;
      }
      const { centerX, centerY } = computeCenter();
      el.previewCanvasWrap.style.width = `${spread.width}px`;
      el.previewCanvasWrap.style.height = `${spread.height}px`;
      if (el.afterSpreadWrap) {
        el.afterSpreadWrap.style.gap = `${spread.gap}px`;
        const cards = el.afterSpreadWrap.querySelectorAll(".preview-page-card");
        cards.forEach((card, index) => {
          const dim = spread.items[index];
          if (dim) {
            card.style.width = `${dim.width}px`;
            card.style.height = `${dim.height}px`;
          }
        });
      }
      if (resetScroll) {
        stage.scrollLeft = 0;
        stage.scrollTop = 0;
      } else if (preserveCenter) {
        scrollToPreservedCenter({ centerX, centerY });
      }
      updatePreviewZoomControls();
      return;
    }

    const size = state.previewPageSize;
    if (!(size.widthPt > 0) || !(size.heightPt > 0)) {
      updatePreviewZoomControls();
      return;
    }
    if (state.previewZoom.mode === "fit") {
      const fit = computeFitScale({
        viewportWidth: stage.clientWidth,
        viewportHeight: stage.clientHeight,
        pageWidthPt: size.widthPt,
        pageHeightPt: size.heightPt,
        padding: PREVIEW_FIT_PADDING,
      });
      state.previewZoom.fitPercent = fit.percent;
      state.previewZoom.percent = fit.percent;
    }

    const { centerX, centerY } = computeCenter();

    const css = pageCssSize(size.widthPt, size.heightPt, state.previewZoom.percent);
    if (css.width > 0 && css.height > 0) {
      el.previewCanvasWrap.style.width = `${css.width}px`;
      el.previewCanvasWrap.style.height = `${css.height}px`;
    }

    if (resetScroll) {
      stage.scrollLeft = 0;
      stage.scrollTop = 0;
    } else if (preserveCenter) {
      scrollToPreservedCenter({ centerX, centerY });
    }
    updatePreviewZoomControls();
  }

  function finishPreviewPan() {
    if (previewPanState && el.previewCanvasWrap?.releasePointerCapture) {
      try {
        el.previewCanvasWrap.releasePointerCapture(previewPanState.pointerId);
      } catch {
        // Capture may already be gone after pointer cancel or window blur.
      }
    }
    previewPanState = null;
    el.previewStage?.classList.remove("is-panning");
  }

  function showPreviewResponse(res, item, pageInfo, { resetScroll = false } = {}) {
    const size = resolvePreviewPageSize({
      pageWidthPt: res.pageWidthPt,
      pageHeightPt: res.pageHeightPt,
      renderedWidth: res.width,
      renderedHeight: res.height,
    });
    state.previewAfterState = null;
    state.previewPageSize = size;
    attachCleanOverlaysToTarget(el.previewCanvasWrap);
    el.previewCanvasWrap.classList.remove("is-after-spread");
    if (el.afterSpreadWrap) {
      el.afterSpreadWrap.hidden = true;
      el.afterSpreadWrap.replaceChildren();
    }
    hideComparisonStage();
    el.previewImg.hidden = false;
    el.previewLoading.hidden = true;
    el.previewCanvasWrap.hidden = false;
    el.previewImg.src = res.dataUrl;
    applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
    updateSplitOverlay(item, pageInfo);
    updateCleanPageControls(item, pageInfo);
    updatePreviewZoomControls();
  }

  function showAfterSpreadResponse(
    slotResponses,
    slotSpec,
    item,
    pageInfo,
    { resetScroll = false } = {}
  ) {
    attachCleanOverlaysToTarget(el.previewCanvasWrap);
    const slotEntries = slotSpec.slots.map((slot, idx) => {
      const res = slotResponses[idx];
      const pageSize = resolvePreviewPageSize({
        pageWidthPt: res.pageWidthPt,
        pageHeightPt: res.pageHeightPt,
        renderedWidth: res.width,
        renderedHeight: res.height,
      });
      return {
        ...slot,
        pageSize,
        bucket: DEFAULT_PREVIEW_RENDER_WIDTH,
        baseKey: afterSlotBaseKey(item, pageInfo.pageNumber, slot.outputPageNumber),
      };
    });
    const selectedOutputPage = selectedOutputPageFor(item, pageInfo);
    state.previewAfterState = {
      layout: slotSpec.layout,
      slots: slotEntries,
      selectedOutputPage,
    };
    state.previewPageSize = afterSpreadPageSize(slotEntries, slotSpec.layout);

    const multi = slotEntries.length > 1;
    const doc =
      documentRef ?? (typeof document !== "undefined" ? document : null);
    const cards = slotEntries.map((slot, idx) => {
      const res = slotResponses[idx];
      const card = doc.createElement("div");
      card.className = "preview-page-card";
      if (!multi) card.classList.add("is-single");
      if (multi && slot.outputPageNumber === selectedOutputPage) {
        card.classList.add("is-selected");
      }
      card.dataset.outputPage = String(slot.outputPageNumber);
      card.dataset.side = slot.side;
      card.setAttribute("role", multi ? "button" : "group");
      card.setAttribute("aria-label", slot.label);
      if (multi) {
        card.setAttribute(
          "aria-pressed",
          String(slot.outputPageNumber === selectedOutputPage)
        );
      }

      const img = doc.createElement("img");
      img.src = res.dataUrl;
      img.alt = `${slot.label} プレビュー`;
      img.draggable = false;

      const badge = doc.createElement("span");
      badge.className = "side-label tabular-num";
      badge.textContent = slot.label;

      card.append(img, badge);
      return card;
    });

    hideComparisonStage();
    el.previewLoading.hidden = true;
    el.previewImg.hidden = true;
    el.splitOverlay.hidden = true;
    el.previewCanvasWrap.classList.add("is-after-spread");
    if (el.afterSpreadWrap) {
      el.afterSpreadWrap.classList.toggle("is-column", slotSpec.layout === "column");
      el.afterSpreadWrap.replaceChildren(...cards);
      el.afterSpreadWrap.hidden = false;
    }
    el.previewCanvasWrap.hidden = false;
    applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
    updateCleanPageControls(item, pageInfo);
    updatePreviewZoomControls();
  }

  function hideComparisonStage(clearImages = true) {
    if (el.comparisonWrap) el.comparisonWrap.hidden = true;
    if (clearImages) {
      el.comparisonBefore?.removeAttribute("src");
      el.comparisonAfter?.removeAttribute("src");
    }
  }

  function updateComparisonPosition(percent) {
    const pos = clampComparisonPercent(percent);
    state.previewComparePos = pos;
    if (el.comparisonWrap) el.comparisonWrap.style.setProperty("--compare-pos", `${pos}%`);
    if (el.comparisonRange && el.comparisonRange.value !== String(pos)) {
      el.comparisonRange.value = String(pos);
    }
  }

  function showComparisonResponse(res, item, pageInfo, { resetScroll = false } = {}) {
    const size = resolvePreviewPageSize({
      pageWidthPt: res.after.pageWidthPt,
      pageHeightPt: res.after.pageHeightPt,
      renderedWidth: res.after.width,
      renderedHeight: res.after.height,
    });
    state.previewAfterState = null;
    state.previewPageSize = size;
    attachCleanOverlaysToTarget(el.previewCanvasWrap);
    el.previewCanvasWrap.classList.remove("is-after-spread");
    if (el.afterSpreadWrap) {
      el.afterSpreadWrap.hidden = true;
      el.afterSpreadWrap.replaceChildren();
    }
    el.previewImg.hidden = true;
    el.splitOverlay.hidden = true;
    if (el.comparisonBefore) el.comparisonBefore.src = res.before.dataUrl;
    if (el.comparisonAfter) el.comparisonAfter.src = res.after.dataUrl;
    if (el.comparisonWrap) el.comparisonWrap.hidden = false;
    el.previewLoading.hidden = true;
    el.previewCanvasWrap.hidden = false;
    updateComparisonPosition(state.previewComparePos);
    applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll });
    updateCleanPageControls(item, pageInfo);
    updatePreviewZoomControls();
  }

  function applyComparisonHighRes(res, _baseKey, bucket) {
    // Staleness (baseKey/mode/visibility) is owned by preview_controller.
    if (!res?.before || !res?.after) return false;
    if (!shouldAcceptHighRes(bucket, state.previewRenderBucket)) return false;
    const size = resolvePreviewPageSize({
      pageWidthPt: res.after.pageWidthPt,
      pageHeightPt: res.after.pageHeightPt,
      renderedWidth: res.after.width,
      renderedHeight: res.after.height,
    });
    if (size.widthPt > 0 && size.heightPt > 0) state.previewPageSize = size;
    if (el.comparisonBefore) el.comparisonBefore.src = res.before.dataUrl;
    if (el.comparisonAfter) el.comparisonAfter.src = res.after.dataUrl;
    state.previewRenderBucket = bucket;
    applyPreviewLayout({ preserveCenter: true });
    updateComparisonPosition(state.previewComparePos);
    return true;
  }

  function applyHighResPreview(res, _baseKey, bucket) {
    // Staleness (baseKey/visibility) is owned by preview_controller.
    if (!shouldAcceptHighRes(bucket, state.previewRenderBucket)) return false;
    const size = resolvePreviewPageSize({
      pageWidthPt: res.pageWidthPt,
      pageHeightPt: res.pageHeightPt,
      renderedWidth: res.width,
      renderedHeight: res.height,
    });
    if (size.widthPt > 0 && size.heightPt > 0) state.previewPageSize = size;
    el.previewImg.src = res.dataUrl;
    state.previewRenderBucket = bucket;
    applyPreviewLayout({ preserveCenter: true });
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (item?.inspection) {
      const pageInfo = getFilteredPages(item.inspection, state.filter).find(
        (p) => p.pageNumber === state.currentPage
      );
      if (pageInfo) {
        updateSplitOverlay(item, pageInfo);
        updateCleanPageControls(item, pageInfo);
      }
    }
    return true;
  }

  function applyAfterHighResResponses(responses, _baseKey, bucket) {
    // Staleness (baseKey/visibility) is owned by preview_controller.
    if (!state.previewAfterState) return false;
    let changed = false;
    for (const res of responses) {
      const slot = state.previewAfterState.slots.find(
        (s) => s.outputPageNumber === res.pageNumber
      );
      if (!slot || !shouldAcceptHighRes(bucket, slot.bucket)) continue;
      const size = resolvePreviewPageSize({
        pageWidthPt: res.pageWidthPt,
        pageHeightPt: res.pageHeightPt,
        renderedWidth: res.width,
        renderedHeight: res.height,
      });
      if (size.widthPt > 0 && size.heightPt > 0) slot.pageSize = size;
      const img = activeAfterCard(el, res.pageNumber)?.querySelector("img");
      if (img) img.src = res.dataUrl;
      slot.bucket = bucket;
      changed = true;
    }
    if (changed) applyPreviewLayout({ preserveCenter: true });
    return changed;
  }

  function bindEvents({ selectedCleanContext } = {}) {
    el.comparisonRange?.addEventListener("input", () => {
      updateComparisonPosition(el.comparisonRange.value);
    });

    el.btnPreviewZoomOut?.addEventListener("click", () => {
      applyPreviewZoomState(stepPreviewZoom(state.previewZoom, -1));
    });

    el.btnPreviewZoomIn?.addEventListener("click", () => {
      applyPreviewZoomState(stepPreviewZoom(state.previewZoom, 1));
    });

    el.btnPreviewActualSize?.addEventListener("click", () => {
      applyPreviewZoomState(setActualSizeZoom(state.previewZoom));
    });

    el.btnPreviewFit?.addEventListener("click", () => {
      applyPreviewZoomState(setFitZoom(state.previewZoom));
    });

    el.btnPreviewHandTool?.addEventListener("click", () => {
      state.previewZoom = {
        ...state.previewZoom,
        handTool: !state.previewZoom.handTool,
      };
      updatePreviewZoomControls();
    });

    el.previewScroll?.addEventListener(
      "wheel",
      (event) => {
        if (!event.shiftKey) return;
        const delta = shiftWheelHorizontalDelta(event.deltaX, event.deltaY);
        if (!delta) return;
        event.preventDefault();
        el.previewScroll.scrollLeft += delta;
      },
      { passive: false }
    );

    el.previewCanvasWrap?.addEventListener("pointerdown", (event) => {
      previewPanMoved = false;
      if (state.previewMode === "compare") return;
      if (event.button !== 0) return;
      if (!(state.previewZoom.handTool === true || state.previewZoom.spaceHeld === true)) return;
      if (event.target instanceof Element && event.target.closest(".clean-box-handle, .dewarp-handle")) return;
      if (!el.previewScroll) return;
      event.preventDefault();
      previewPanState = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        startScrollLeft: el.previewScroll.scrollLeft,
        startScrollTop: el.previewScroll.scrollTop,
      };
      el.previewCanvasWrap.setPointerCapture?.(event.pointerId);
      el.previewStage?.classList.add("is-panning");
    });

    el.previewCanvasWrap?.addEventListener("pointermove", (event) => {
      if (!previewPanState || event.pointerId !== previewPanState.pointerId) return;
      if (!el.previewScroll) return;
      if (
        isPanMoved(
          previewPanState.startX,
          previewPanState.startY,
          event.clientX,
          event.clientY
        )
      ) {
        previewPanMoved = true;
      }
      const next = panScrollOffset({
        startScrollLeft: previewPanState.startScrollLeft,
        startScrollTop: previewPanState.startScrollTop,
        startX: previewPanState.startX,
        startY: previewPanState.startY,
        currentX: event.clientX,
        currentY: event.clientY,
      });
      el.previewScroll.scrollLeft = next.scrollLeft;
      el.previewScroll.scrollTop = next.scrollTop;
    });

    el.previewCanvasWrap?.addEventListener("pointerup", finishPreviewPan);
    el.previewCanvasWrap?.addEventListener("pointercancel", finishPreviewPan);

    window.addEventListener("keydown", (event) => {
      if (!isSpaceKey(event) || event.repeat) return;
      if (isTextEditingTarget(event.target)) return;
      if (!el.previewCanvasWrap || el.previewCanvasWrap.hidden) return;
      if (state.previewMode === "compare") return;
      if (state.previewZoom.spaceHeld) return;
      state.previewZoom = { ...state.previewZoom, spaceHeld: true };
      updatePreviewZoomControls();
      event.preventDefault();
    });

    window.addEventListener("keyup", (event) => {
      if (!isSpaceKey(event) || !state.previewZoom.spaceHeld) return;
      state.previewZoom = { ...state.previewZoom, spaceHeld: false };
      updatePreviewZoomControls();
    });

    window.addEventListener("blur", () => {
      if (state.previewZoom.spaceHeld) {
        state.previewZoom = { ...state.previewZoom, spaceHeld: false };
        updatePreviewZoomControls();
      }
      finishPreviewPan();
    });

    if (el.previewStage) {
      if (typeof ResizeObserver === "function") {
        previewStageObserver = new ResizeObserver(() => handlePreviewStageResize());
        previewStageObserver.observe(el.previewStage);
      } else {
        window.addEventListener("resize", handlePreviewStageResize);
      }
    }

    el.afterSpreadWrap?.addEventListener("click", (event) => {
      if (state.previewMode !== "after") return;
      if (previewPanMoved) {
        previewPanMoved = false;
        return;
      }
      if (state.previewZoom.handTool === true || state.previewZoom.spaceHeld === true) return;
      if (!(event.target instanceof Element)) return;
      if (event.target.closest(".clean-box-handle, .dewarp-handle")) return;
      const card = event.target.closest(".preview-page-card");
      if (!card) return;
      const value = Number(card.dataset.outputPage);
      if (!Number.isInteger(value) || value < 1) return;
      const ctx = selectedCleanContext ? selectedCleanContext() : null;
      if (!ctx || ctx.outputPage === value) return;
      state.selectedOutputPages[`${ctx.item.path}::${ctx.pageInfo.pageNumber}`] = value;
      updateCleanPageControls(ctx.item, ctx.pageInfo);
    });
  }

  return {
    updatePreviewZoomControls,
    applyPreviewZoomState,
    handlePreviewStageResize,
    applyPreviewLayout,
    finishPreviewPan,
    showPreviewResponse,
    showAfterSpreadResponse,
    hideComparisonStage,
    updateComparisonPosition,
    showComparisonResponse,
    applyComparisonHighRes,
    applyHighResPreview,
    applyAfterHighResResponses,
    bindEvents,
  };
}
