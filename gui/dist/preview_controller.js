// Preview request/cache controller (DOM-free, injectable for Node tests).
//
// Coordinates Before/After/Compare preview fetches, bounded caching, request
// generations, and debounced high-resolution upgrades. DOM rendering and zoom
// layout stay in app.js via injected callbacks.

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

export const PREVIEW_CACHE_MAX_ENTRIES = 64;
export const PREVIEW_CACHE_MAX_CHARS = 32 * 1024 * 1024;

function previewValueSize(value) {
  if (typeof value === "string") return value.length;
  if (value == null) return 0;
  try {
    return JSON.stringify(value)?.length ?? 0;
  } catch {
    return 0;
  }
}

function normalizePreserveKeys(options, ownKey) {
  const raw =
    options?.preserveKeys ?? options?.preserve ?? options?.preserveKey ?? [];
  const list = typeof raw === "string" ? [raw] : Array.isArray(raw) ? raw : [];
  const keys = new Set(list.filter((key) => typeof key === "string"));
  if (typeof ownKey === "string") keys.add(ownKey);
  return keys;
}

/**
 * DOM-free bounded preview cache with a Map-compatible read/delete API.
 * Evicts least-recently-used entries when entry or char budgets are exceeded,
 * while preserving the key currently being written and any active keys.
 */
export function createBoundedPreviewCache({
  maxEntries = PREVIEW_CACHE_MAX_ENTRIES,
  maxChars = PREVIEW_CACHE_MAX_CHARS,
  maxBytes,
} = {}) {
  const entryLimit = Math.max(1, Math.floor(Number(maxEntries) || PREVIEW_CACHE_MAX_ENTRIES));
  const byteLimitRaw = maxBytes != null ? Number(maxBytes) : Number(maxChars);
  const charLimit = Math.max(
    1,
    Math.floor(
      Number.isFinite(byteLimitRaw) ? byteLimitRaw : PREVIEW_CACHE_MAX_CHARS
    )
  );
  const entries = new Map();
  let totalChars = 0;

  function removeEntry(key) {
    const existing = entries.get(key);
    if (!existing) return false;
    entries.delete(key);
    totalChars -= existing.size;
    return true;
  }

  function evictOverflow(ownKey, preserveKeys) {
    while (
      entries.size > entryLimit ||
      totalChars > charLimit
    ) {
      let victim = null;
      for (const key of entries.keys()) {
        if (!preserveKeys.has(key)) {
          victim = key;
          break;
        }
      }
      if (victim === null) {
        // Keep the active/current keys if possible, but never exceed the hard
        // entry budget because of protection hints.
        for (const key of entries.keys()) {
          if (key !== ownKey) {
            victim = key;
            break;
          }
        }
      }
      if (victim === null) break;
      removeEntry(victim);
    }
  }

  const cache = {
    get size() {
      return entries.size;
    },
    get totalChars() {
      return totalChars;
    },
    get maxEntries() {
      return entryLimit;
    },
    get maxChars() {
      return charLimit;
    },
    get maxBytes() {
      return charLimit;
    },
    has(key) {
      return entries.has(key);
    },
    get(key) {
      const existing = entries.get(key);
      if (!existing) return undefined;
      // Touch on access so the oldest (least recently used) entry is evicted.
      entries.delete(key);
      entries.set(key, existing);
      return existing.value;
    },
    set(key, value, options) {
      const size = previewValueSize(value);
      removeEntry(key);
      if (size > charLimit) {
        return cache;
      }
      entries.set(key, { value, size });
      totalChars += size;
      evictOverflow(key, normalizePreserveKeys(options, key));
      return cache;
    },
    delete(key) {
      return removeEntry(key);
    },
    clear() {
      entries.clear();
      totalChars = 0;
    },
    keys() {
      return entries.keys();
    },
    values() {
      return (function* values() {
        for (const entry of entries.values()) yield entry.value;
      })();
    },
    entries() {
      return (function* entryPairs() {
        for (const [key, entry] of entries.entries()) yield [key, entry.value];
      })();
    },
    forEach(callback, thisArg) {
      for (const [key, entry] of [...entries.entries()]) {
        callback.call(thisArg, entry.value, key, cache);
      }
    },
    [Symbol.iterator]() {
      return cache.entries();
    },
  };
  Object.defineProperty(cache, "isBoundedPreviewCache", {
    value: true,
    enumerable: false,
  });
  return cache;
}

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
  previewCacheOptions,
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

  function ensurePreviewCache() {
    const current = state.previewCache;
    if (current && current.isBoundedPreviewCache === true) return current;
    const bounded = createBoundedPreviewCache(previewCacheOptions);
    if (current && typeof current.entries === "function") {
      for (const [key, value] of current.entries()) bounded.set(key, value);
    }
    state.previewCache = bounded;
    return bounded;
  }

  const previewCache = ensurePreviewCache();

  function activePreviewCacheKeys() {
    const keys = [];
    if (!state.previewBaseKey) return keys;
    if (state.previewAfterState?.slots) {
      for (const slot of state.previewAfterState.slots) {
        if (slot.baseKey) keys.push(`${slot.baseKey}::w${slot.bucket}`);
      }
      return keys;
    }
    keys.push(`${state.previewBaseKey}::w${state.previewRenderBucket}`);
    return keys;
  }

  function cacheHas(key) {
    return previewCache.has(key);
  }

  function cacheGet(key) {
    return previewCache.get(key);
  }

  function cacheSet(key, value) {
    if (value === undefined || value === null) return;
    previewCache.set(key, value, {
      preserveKeys: [key, ...activePreviewCacheKeys()],
    });
  }

  function cacheDelete(key) {
    previewCache.delete(key);
  }

  function cacheClear() {
    previewCache.clear();
  }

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

  // Single staleness predicate for both initial and high-resolution requests.
  function isPreviewCurrent(token) {
    if (token.kind === "load") {
      const { requestSeq, item, pageInfo, modeAtRequest, effectiveMode, compareOutputPage } =
        token;
      return (
        requestSeq === previewRequestSeq &&
        state.selectedPath === item.path &&
        state.currentPage === pageInfo.pageNumber &&
        state.previewMode === modeAtRequest &&
        (effectiveMode !== "compare" ||
          selectedOutputPageForState(state, item, pageInfo) === compareOutputPage)
      );
    }
    if (!invoke || !cb.isPreviewVisible()) return false;
    if (state.previewBaseKey !== token.baseKey) return false;
    if (state.previewContext !== token.context) return false;
    if (
      token.context?.requestedMode != null &&
      state.previewMode !== token.context.requestedMode
    ) {
      return false;
    }
    return true;
  }

  // Common completion path: staleness -> cache write -> render -> high-res.
  function completePreviewRequest({
    token,
    cacheEntries = [],
    apply,
    scheduleHighRes = true,
  }) {
    if (!isPreviewCurrent(token)) return false;
    for (const [key, value] of cacheEntries) {
      cacheSet(key, value);
    }
    apply();
    if (scheduleHighRes) schedulePreviewHighRes();
    return true;
  }

  async function runPreviewRequest({
    token,
    fetch,
    toCacheEntries = () => [],
    apply,
    onError,
    scheduleHighRes = true,
  }) {
    try {
      const result = await fetch();
      return completePreviewRequest({
        token,
        cacheEntries: toCacheEntries(result),
        apply: () => apply(result),
        scheduleHighRes,
      });
    } catch (err) {
      if (onError) onError(err);
      return false;
    }
  }

  function scheduleHighResTimer(token, run) {
    previewHighResTimer = setTimeoutFn(async () => {
      previewHighResTimer = null;
      if (!isPreviewCurrent(token)) return;
      await run();
    }, 180);
  }

  function highResErrorLogger(ctx) {
    return (err) => cb.onLog(`[プレビュー高解像度化失敗] ${ctx.path}: ${err}`, "error");
  }

  function schedulePreviewHighRes() {
    clearHighResTimer();
    if (!invoke || !state.previewBaseKey || !cb.isPreviewVisible()) return;
    const z = state.previewZoom;
    if (!z || z.mode !== "manual") return;
    const baseKey = state.previewBaseKey;
    const ctx = state.previewContext;
    if (!ctx) return;
    const token = { kind: "highres", baseKey, context: ctx };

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

      scheduleHighResTimer(token, async () => {
        for (const [needed, slots] of bucketGroups.entries()) {
          if (!isPreviewCurrent(token)) return;
          const ready = [];
          const missing = [];
          for (const slot of slots) {
            const bucketKey = `${slot.baseKey}::w${needed}`;
            if (cacheHas(bucketKey)) {
              ready.push(cacheGet(bucketKey));
            } else {
              missing.push(slot);
            }
          }
          if (ready.length > 0 && isPreviewCurrent(token)) {
            cb.onHighResAfter(ready, baseKey, needed);
          }
          if (missing.length === 0) continue;
          if (!isPreviewCurrent(token)) return;
          await runPreviewRequest({
            token,
            fetch: () =>
              invoke("render_cleaned_pages_preview", {
                path: ctx.path,
                outputPageNumbers: missing.map((s) => s.outputPageNumber),
                options: ctx.options,
                pageOverrides: ctx.pageOverrides,
                cleanOverrides: ctx.cleanOverrides,
                maxWidth: needed,
              }),
            toCacheEntries: (fetched) =>
              missing.map((slot, idx) => [`${slot.baseKey}::w${needed}`, fetched[idx]]),
            apply: (fetched) => cb.onHighResAfter(fetched, baseKey, needed),
            onError: highResErrorLogger(ctx),
            scheduleHighRes: false,
          });
        }
      });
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

      scheduleHighResTimer(token, async () => {
        const bucketKey = `${baseKey}::w${needed}`;
        if (cacheHas(bucketKey)) {
          if (isPreviewCurrent(token)) {
            cb.onCompareHighRes(cacheGet(bucketKey), baseKey, needed);
          }
          return;
        }
        await runPreviewRequest({
          token,
          fetch: () =>
            invoke("render_cleaned_comparison_preview", {
              path: ctx.path,
              outputPageNumber: ctx.outputPageNumber,
              options: ctx.options,
              pageOverrides: ctx.pageOverrides,
              cleanOverrides: ctx.cleanOverrides,
              maxWidth: needed,
            }),
          toCacheEntries: (res) => [[bucketKey, res]],
          apply: (res) => cb.onCompareHighRes(res, baseKey, needed),
          onError: highResErrorLogger(ctx),
          scheduleHighRes: false,
        });
      });
      return;
    }

    const needed = previewResolutionBucket({
      pageWidthPt: state.previewPageSize.widthPt,
      zoomPercent: z.percent,
      mode: z.mode,
      devicePixelRatio: getDevicePixelRatio(),
    });
    if (needed <= state.previewRenderBucket) return;

    scheduleHighResTimer(token, async () => {
      const bucketKey = `${baseKey}::w${needed}`;
      if (cacheHas(bucketKey)) {
        if (isPreviewCurrent(token)) {
          cb.onHighResBefore(cacheGet(bucketKey), baseKey, needed);
        }
        return;
      }
      await runPreviewRequest({
        token,
        fetch: () =>
          invoke("render_page_preview", {
            path: ctx.path,
            pageNumber: ctx.pageNumber,
            maxWidth: needed,
          }),
        toCacheEntries: (res) => [[bucketKey, res]],
        apply: (res) => cb.onHighResBefore(res, baseKey, needed),
        onError: highResErrorLogger(ctx),
        scheduleHighRes: false,
      });
    });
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
      requestedMode: modeAtRequest,
      outputPageNumber: compareOutputPage,
      options: structuredClone(state.options),
      pageOverrides: { ...item.overrides },
      cleanOverrides: toCleanBackendPayload(state.cleanControls, item.path),
    };
    cb.onPreviewRequestStarted(item, pageInfo);

    const loadToken = (baseKey) => ({
      kind: "load",
      requestSeq,
      baseKey,
      modeAtRequest,
      effectiveMode,
      compareOutputPage,
      item,
      pageInfo,
    });

    let plan;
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
        if (cacheHas(ck)) {
          responses[idx] = cacheGet(ck);
        } else {
          missing.push({ idx, slot, cacheKey: ck });
        }
      });
      const token = loadToken(baseKey);
      const applyResponses = (fetched) => {
        if (fetched) {
          missing.forEach((m, i) => {
            if (fetched[i]) responses[m.idx] = fetched[i];
          });
        }
        setActivePreview(baseKey, requestContext, initialBucket);
        cb.onAfterRender(responses, slotSpec, item, pageInfo);
      };
      if (missing.length === 0) {
        plan = { baseKey, token, cacheHit: true, apply: () => applyResponses() };
      } else {
        plan = {
          baseKey,
          token,
          cacheHit: false,
          fetch: () =>
            invoke("render_cleaned_pages_preview", {
              path: requestContext.path,
              outputPageNumbers: missing.map((m) => m.slot.outputPageNumber),
              options: requestContext.options,
              pageOverrides: requestContext.pageOverrides,
              cleanOverrides: requestContext.cleanOverrides,
              maxWidth: initialBucket,
            }),
          toCacheEntries: (fetched) =>
            missing.map((m, i) => [m.cacheKey, fetched[i]]),
          apply: applyResponses,
        };
      }
    } else if (effectiveMode === "compare") {
      const baseKey = comparisonBaseKeyForState(
        state,
        item,
        pageInfo.pageNumber,
        compareOutputPage
      );
      const cacheKey = `${baseKey}::w${initialBucket}`;
      requestContext.baseKey = baseKey;
      const token = loadToken(baseKey);
      if (cacheHas(cacheKey)) {
        plan = {
          baseKey,
          token,
          cacheHit: true,
          apply: () => {
            setActivePreview(baseKey, requestContext, initialBucket);
            cb.onCompareRender(cacheGet(cacheKey), item, pageInfo);
          },
        };
      } else {
        plan = {
          baseKey,
          token,
          cacheHit: false,
          fetch: () =>
            invoke("render_cleaned_comparison_preview", {
              path: requestContext.path,
              outputPageNumber: compareOutputPage,
              options: requestContext.options,
              pageOverrides: requestContext.pageOverrides,
              cleanOverrides: requestContext.cleanOverrides,
              maxWidth: initialBucket,
            }),
          toCacheEntries: (res) => [[cacheKey, res]],
          apply: (res) => {
            setActivePreview(baseKey, requestContext, initialBucket);
            cb.onCompareRender(res, item, pageInfo);
          },
        };
      }
    } else {
      const baseKey = `${item.path}::${pageInfo.pageNumber}::before`;
      const cacheKey = `${baseKey}::w${initialBucket}`;
      requestContext.baseKey = baseKey;
      const token = loadToken(baseKey);
      if (cacheHas(cacheKey)) {
        plan = {
          baseKey,
          token,
          cacheHit: true,
          apply: () => {
            setActivePreview(baseKey, requestContext, initialBucket);
            cb.onBeforeRender(cacheGet(cacheKey), item, pageInfo);
          },
        };
      } else {
        plan = {
          baseKey,
          token,
          cacheHit: false,
          fetch: () =>
            invoke("render_page_preview", {
              path: requestContext.path,
              pageNumber: requestContext.pageNumber,
              maxWidth: initialBucket,
            }),
          toCacheEntries: (res) => [[cacheKey, res]],
          apply: (res) => {
            setActivePreview(baseKey, requestContext, initialBucket);
            cb.onBeforeRender(res, item, pageInfo);
          },
        };
      }
    }

    if (plan.cacheHit) {
      completePreviewRequest({
        token: plan.token,
        apply: plan.apply,
        scheduleHighRes: true,
      });
      return;
    }

    clearActivePreview();
    cb.onLoading(item, pageInfo);
    await runPreviewRequest({
      token: plan.token,
      fetch: plan.fetch,
      toCacheEntries: plan.toCacheEntries,
      apply: plan.apply,
      onError: (err) => {
        if (plan.token.requestSeq === previewRequestSeq && state.selectedPath === item.path) {
          cb.onLoadingError(item, pageInfo);
        }
        cb.onLog(`[プレビュー失敗] ${item.name} P.${pageInfo.pageNumber}: ${err}`, "error");
      },
      scheduleHighRes: true,
    });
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
    for (const key of [...previewCache.keys()]) {
      if (key.startsWith(`${path}::`)) cacheDelete(key);
    }
  }

  function clearCache() {
    cacheClear();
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
