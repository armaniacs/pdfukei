// Preview request/cache controller (DOM-free, injectable for Node tests).
//
// Coordinates Before/After preview fetches, cache keys, request generations,
// and debounced high-resolution upgrades. DOM rendering and zoom layout stay
// in app.js via injected callbacks.

import { getEffectiveRtl, getFilteredPages } from "./queue.js";
import {
  normalizeSelectedOutputPage,
  outputPagesForInputPage,
  toCleanBackendPayload,
} from "./clean_controls.js";
import { afterPreviewSlots } from "./split_controls.js";
import {
  DEFAULT_PREVIEW_RENDER_WIDTH,
  previewResolutionBucket,
} from "./preview_view.js";

export function cleanPreviewSignatureForState(state, item, outputPageNumber) {
  const payload = toCleanBackendPayload(state.cleanControls, item.path);
  return JSON.stringify({
    options: state.options,
    overrides: item.overrides,
    rotatePages: payload.rotatePages,
    pageOverride: payload.pageOverrides[String(outputPageNumber)] ?? null,
    outputPageNumber,
  });
}

export function afterSlotBaseKeyForState(state, item, inputPageNumber, outputPageNumber) {
  return `${item.path}::${inputPageNumber}::after::${outputPageNumber}::${cleanPreviewSignatureForState(
    state,
    item,
    outputPageNumber
  )}`;
}

export function comparisonBaseKeyForState(state, item, inputPageNumber, outputPageNumber) {
  return `${item.path}::${inputPageNumber}::compare::${outputPageNumber}::${cleanPreviewSignatureForState(
    state,
    item,
    outputPageNumber
  )}`;
}

function selectedOutputPageForState(state, item, pageInfo) {
  const pages = outputPagesForInputPage(item.inspection, pageInfo.pageNumber);
  const key = `${item.path}::${pageInfo.pageNumber}`;
  return normalizeSelectedOutputPage(pages, state.selectedOutputPages?.[key]);
}

const noop = () => {};

export function createPreviewController({
  state,
  invoke,
  callbacks = {},
  setTimeoutFn = globalThis.setTimeout,
  clearTimeoutFn = globalThis.clearTimeout,
  getDevicePixelRatio = () => globalThis.window?.devicePixelRatio || 1,
} = {}) {
  const cb = {
    onPreviewRequestStarted: noop,
    onBeforeRender: noop,
    onAfterRender: noop,
    onLoading: noop,
    onLoadingError: noop,
    onLog: noop,
    onHighResBefore: noop,
    onHighResAfter: noop,
    onCompareRender: noop,
    onCompareHighRes: noop,
    isPreviewVisible: () => true,
    ...callbacks,
  };
  let previewHighResTimer = null;
  let previewRequestSeq = 0;

  function clearHighResTimer() {
    if (previewHighResTimer !== null) {
      clearTimeoutFn(previewHighResTimer);
      previewHighResTimer = null;
    }
  }

  function setActivePreview(baseKey, requestContext, initialBucket) {
    state.previewBaseKey = baseKey;
    state.previewContext = requestContext;
    state.previewRenderBucket = initialBucket;
  }

  function clearActivePreview() {
    state.previewBaseKey = null;
    state.previewContext = null;
    state.previewAfterState = null;
  }

  function schedulePreviewHighRes() {
    clearHighResTimer();
    if (!invoke || !state.previewBaseKey || !cb.isPreviewVisible()) return;
    const z = state.previewZoom;
    if (!z || z.mode !== "manual") return;
    const baseKey = state.previewBaseKey;
    const ctx = state.previewContext;
    if (!ctx) return;

    if (ctx.effectiveMode === "after" && state.previewAfterState) {
      const dpr = getDevicePixelRatio();
      const bucketGroups = new Map();
      for (const slot of state.previewAfterState.slots) {
        const needed = previewResolutionBucket({
          pageWidthPt: slot.pageSize.widthPt,
          zoomPercent: z.percent,
          mode: z.mode,
          devicePixelRatio: dpr,
        });
        if (needed <= slot.bucket) continue;
        if (!bucketGroups.has(needed)) bucketGroups.set(needed, []);
        bucketGroups.get(needed).push(slot);
      }
      if (bucketGroups.size === 0) return;

      previewHighResTimer = setTimeoutFn(async () => {
        previewHighResTimer = null;
        if (!invoke || state.previewBaseKey !== baseKey || !cb.isPreviewVisible()) return;
        for (const [needed, slots] of bucketGroups.entries()) {
          const ready = [];
          const missing = [];
          for (const slot of slots) {
            const bucketKey = `${slot.baseKey}::w${needed}`;
            if (state.previewCache.has(bucketKey)) {
              ready.push(state.previewCache.get(bucketKey));
            } else {
              missing.push(slot);
            }
          }
          if (ready.length > 0) cb.onHighResAfter(ready, baseKey, needed);
          if (missing.length === 0) continue;
          try {
            const fetched = await invoke("render_cleaned_pages_preview", {
              path: ctx.path,
              outputPageNumbers: missing.map((s) => s.outputPageNumber),
              options: ctx.options,
              pageOverrides: ctx.pageOverrides,
              cleanOverrides: ctx.cleanOverrides,
              maxWidth: needed,
            });
            missing.forEach((slot, idx) => {
              if (fetched[idx]) {
                state.previewCache.set(`${slot.baseKey}::w${needed}`, fetched[idx]);
              }
            });
            cb.onHighResAfter(fetched, baseKey, needed);
          } catch (err) {
            cb.onLog(`[プレビュー高解像度化失敗] ${ctx.path}: ${err}`, "error");
          }
        }
      }, 180);
      return;
    }

    if (ctx.effectiveMode === "compare") {
      if (state.previewMode !== "compare") return;
      const needed = previewResolutionBucket({
        pageWidthPt: state.previewPageSize.widthPt,
        zoomPercent: z.percent,
        mode: z.mode,
        devicePixelRatio: getDevicePixelRatio(),
      });
      if (needed <= state.previewRenderBucket) return;

      previewHighResTimer = setTimeoutFn(async () => {
        previewHighResTimer = null;
        if (!invoke || state.previewBaseKey !== baseKey || !cb.isPreviewVisible()) return;
        if (state.previewMode !== "compare") return;
        const bucketKey = `${baseKey}::w${needed}`;
        if (state.previewCache.has(bucketKey)) {
          cb.onCompareHighRes(state.previewCache.get(bucketKey), baseKey, needed);
          return;
        }
        try {
          const res = await invoke("render_cleaned_comparison_preview", {
            path: ctx.path,
            outputPageNumber: ctx.outputPageNumber,
            options: ctx.options,
            pageOverrides: ctx.pageOverrides,
            cleanOverrides: ctx.cleanOverrides,
            maxWidth: needed,
          });
          state.previewCache.set(bucketKey, res);
          if (state.previewBaseKey === baseKey && state.previewMode === "compare") {
            cb.onCompareHighRes(res, baseKey, needed);
          }
        } catch (err) {
          cb.onLog(`[プレビュー高解像度化失敗] ${ctx.path}: ${err}`, "error");
        }
      }, 180);
      return;
    }

    const needed = previewResolutionBucket({
      pageWidthPt: state.previewPageSize.widthPt,
      zoomPercent: z.percent,
      mode: z.mode,
      devicePixelRatio: getDevicePixelRatio(),
    });
    if (needed <= state.previewRenderBucket) return;

    previewHighResTimer = setTimeoutFn(async () => {
      previewHighResTimer = null;
      if (!invoke || state.previewBaseKey !== baseKey || !cb.isPreviewVisible()) return;
      const bucketKey = `${baseKey}::w${needed}`;
      if (state.previewCache.has(bucketKey)) {
        cb.onHighResBefore(state.previewCache.get(bucketKey), baseKey, needed);
        return;
      }
      try {
        const res = await invoke("render_page_preview", {
          path: ctx.path,
          pageNumber: ctx.pageNumber,
          maxWidth: needed,
        });
        state.previewCache.set(bucketKey, res);
        cb.onHighResBefore(res, baseKey, needed);
      } catch (err) {
        cb.onLog(`[プレビュー高解像度化失敗] ${ctx.path}: ${err}`, "error");
      }
    }, 180);
  }

  async function loadCurrentPagePreview() {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item || !item.inspection || !invoke) return;

    const filtered = getFilteredPages(item.inspection, state.filter);
    const pageInfo = filtered.find((p) => p.pageNumber === state.currentPage);
    if (!pageInfo) return;

    const requestSeq = ++previewRequestSeq;
    clearHighResTimer();
    const outputPages = outputPagesForInputPage(item.inspection, pageInfo.pageNumber);
    const slotSpec = afterPreviewSlots(pageInfo, outputPages, state.options, {
      effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
    });
    const modeAtRequest = state.previewMode;
    const compareOutputPage =
      modeAtRequest === "compare" ? selectedOutputPageForState(state, item, pageInfo) : null;
    const effectiveMode =
      modeAtRequest === "compare" && compareOutputPage != null
        ? "compare"
        : modeAtRequest === "after" && slotSpec.slots.length > 0
          ? "after"
          : "before";
    const initialBucket = DEFAULT_PREVIEW_RENDER_WIDTH;
    const requestContext = {
      path: item.path,
      pageNumber: pageInfo.pageNumber,
      effectiveMode,
      outputPageNumber: compareOutputPage,
      options: structuredClone(state.options),
      pageOverrides: { ...item.overrides },
      cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
    };
    cb.onPreviewRequestStarted(item, pageInfo);

    if (effectiveMode === "after") {
      const slotKeys = slotSpec.slots.map((slot) =>
        afterSlotBaseKeyForState(state, item, pageInfo.pageNumber, slot.outputPageNumber)
      );
      const baseKey = `${item.path}::${pageInfo.pageNumber}::after::${slotSpec.layout}::${slotKeys.join("|")}`;
      requestContext.baseKey = baseKey;
      const responses = new Array(slotSpec.slots.length);
      const missing = [];
      slotSpec.slots.forEach((slot, idx) => {
        const ck = `${slotKeys[idx]}::w${initialBucket}`;
        if (state.previewCache.has(ck)) {
          responses[idx] = state.previewCache.get(ck);
        } else {
          missing.push({ idx, slot, cacheKey: ck });
        }
      });

      if (missing.length === 0) {
        setActivePreview(baseKey, requestContext, initialBucket);
        cb.onAfterRender(responses, slotSpec, item, pageInfo);
        schedulePreviewHighRes();
        return;
      }

      clearActivePreview();
      cb.onLoading(item, pageInfo);
      const requestedPath = item.path;
      const requestedPage = pageInfo.pageNumber;
      try {
        const fetched = await invoke("render_cleaned_pages_preview", {
          path: requestContext.path,
          outputPageNumbers: missing.map((m) => m.slot.outputPageNumber),
          options: requestContext.options,
          pageOverrides: requestContext.pageOverrides,
          cleanOverrides: requestContext.cleanOverrides,
          maxWidth: initialBucket,
        });
        missing.forEach((m, i) => {
          if (fetched[i]) {
            state.previewCache.set(m.cacheKey, fetched[i]);
            responses[m.idx] = fetched[i];
          }
        });
        if (
          requestSeq === previewRequestSeq &&
          state.selectedPath === requestedPath &&
          state.currentPage === requestedPage &&
          state.previewMode === modeAtRequest
        ) {
          setActivePreview(baseKey, requestContext, initialBucket);
          cb.onAfterRender(responses, slotSpec, item, pageInfo);
          schedulePreviewHighRes();
        }
      } catch (err) {
        if (requestSeq === previewRequestSeq && state.selectedPath === requestedPath) {
          cb.onLoadingError(item, pageInfo);
        }
        cb.onLog(`[プレビュー失敗] ${item.name} P.${requestedPage}: ${err}`, "error");
      }
      return;
    }

    if (effectiveMode === "compare") {
      const baseKey = comparisonBaseKeyForState(
        state,
        item,
        pageInfo.pageNumber,
        compareOutputPage
      );
      const cacheKey = `${baseKey}::w${initialBucket}`;
      requestContext.baseKey = baseKey;

      if (state.previewCache.has(cacheKey)) {
        setActivePreview(baseKey, requestContext, initialBucket);
        cb.onCompareRender(state.previewCache.get(cacheKey), item, pageInfo);
        schedulePreviewHighRes();
        return;
      }

      clearActivePreview();
      cb.onLoading(item, pageInfo);
      const requestedPath = item.path;
      const requestedPage = pageInfo.pageNumber;
      try {
        const res = await invoke("render_cleaned_comparison_preview", {
          path: requestContext.path,
          outputPageNumber: compareOutputPage,
          options: requestContext.options,
          pageOverrides: requestContext.pageOverrides,
          cleanOverrides: requestContext.cleanOverrides,
          maxWidth: initialBucket,
        });
        state.previewCache.set(cacheKey, res);
        if (
          requestSeq === previewRequestSeq &&
          state.selectedPath === requestedPath &&
          state.currentPage === requestedPage &&
          state.previewMode === modeAtRequest &&
          selectedOutputPageForState(state, item, pageInfo) === compareOutputPage
        ) {
          setActivePreview(baseKey, requestContext, initialBucket);
          cb.onCompareRender(res, item, pageInfo);
          schedulePreviewHighRes();
        }
      } catch (err) {
        if (requestSeq === previewRequestSeq && state.selectedPath === requestedPath) {
          cb.onLoadingError(item, pageInfo);
        }
        cb.onLog(`[プレビュー失敗] ${item.name} P.${requestedPage}: ${err}`, "error");
      }
      return;
    }

    const baseKey = `${item.path}::${pageInfo.pageNumber}::before`;
    const cacheKey = `${baseKey}::w${initialBucket}`;
    requestContext.baseKey = baseKey;

    if (state.previewCache.has(cacheKey)) {
      setActivePreview(baseKey, requestContext, initialBucket);
      cb.onBeforeRender(state.previewCache.get(cacheKey), item, pageInfo);
      schedulePreviewHighRes();
      return;
    }

    clearActivePreview();
    cb.onLoading(item, pageInfo);
    const requestedPath = item.path;
    const requestedPage = pageInfo.pageNumber;

    try {
      const res = await invoke("render_page_preview", {
        path: requestContext.path,
        pageNumber: requestContext.pageNumber,
        maxWidth: initialBucket,
      });
      state.previewCache.set(cacheKey, res);
      if (
        requestSeq === previewRequestSeq &&
        state.selectedPath === requestedPath &&
        state.currentPage === requestedPage &&
        state.previewMode === modeAtRequest
      ) {
        setActivePreview(baseKey, requestContext, initialBucket);
        cb.onBeforeRender(res, item, pageInfo);
        schedulePreviewHighRes();
      }
    } catch (err) {
      if (requestSeq === previewRequestSeq && state.selectedPath === requestedPath) {
        cb.onLoadingError(item, pageInfo);
      }
      cb.onLog(`[プレビュー失敗] ${item.name} P.${requestedPage}: ${err}`, "error");
    }
  }

  function resetPreviewState({ resetPageSize = true } = {}) {
    ++previewRequestSeq;
    clearHighResTimer();
    state.previewBaseKey = null;
    state.previewContext = null;
    state.previewAfterState = null;
    if (resetPageSize) {
      state.previewPageSize = { widthPt: 0, heightPt: 0, hasPhysicalSize: false };
    }
  }

  function cancelPendingPreview() {
    ++previewRequestSeq;
    clearHighResTimer();
    state.previewBaseKey = null;
    state.previewContext = null;
  }

  function removePathFromCache(path) {
    for (const key of [...state.previewCache.keys()]) {
      if (key.startsWith(`${path}::`)) state.previewCache.delete(key);
    }
  }

  function clearCache() {
    state.previewCache.clear();
  }

  return {
    loadCurrentPagePreview,
    schedulePreviewHighRes,
    clearHighResTimer,
    resetPreviewState,
    cancelPendingPreview,
    removePathFromCache,
    clearCache,
    cleanPreviewSignature(item, outputPageNumber) {
      return cleanPreviewSignatureForState(state, item, outputPageNumber);
    },
    afterSlotBaseKey(item, inputPageNumber, outputPageNumber) {
      return afterSlotBaseKeyForState(state, item, inputPageNumber, outputPageNumber);
    },
    comparisonBaseKey(item, inputPageNumber, outputPageNumber) {
      return comparisonBaseKeyForState(state, item, inputPageNumber, outputPageNumber);
    },
  };
}
