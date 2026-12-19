// Pure (DOM-free) preview zoom, fit, pan, and resolution calculations.

export const ACTUAL_SIZE_CSS_PX_PER_PT = 96 / 72;
export const PREVIEW_ZOOM_PRESETS = Object.freeze([25, 50, 75, 100, 125, 150, 200, 300, 400]);
export const PREVIEW_RESOLUTION_BUCKETS = Object.freeze([960, 1600, 2400]);
export const DEFAULT_PREVIEW_RENDER_WIDTH = PREVIEW_RESOLUTION_BUCKETS[0];

function positiveFinite(value) {
  const n = Number(value);
  return Number.isFinite(n) && n > 0;
}

function finiteOr(value, fallback) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

/** CSS pixel size of a page at a percentage of its physical PDF size. */
export function pageCssSize(pageWidthPt, pageHeightPt, zoomPercent) {
  if (!positiveFinite(pageWidthPt) || !positiveFinite(pageHeightPt)) {
    return { width: 0, height: 0 };
  }
  const percent = Math.max(0, finiteOr(zoomPercent, 100));
  const factor = ACTUAL_SIZE_CSS_PX_PER_PT * (percent / 100);
  return {
    width: Number(pageWidthPt) * factor,
    height: Number(pageHeightPt) * factor,
  };
}

/** Fit a page into a viewport while preserving its real aspect ratio. */
export function computeFitScale({
  viewportWidth,
  viewportHeight,
  pageWidthPt,
  pageHeightPt,
  padding = 0,
}) {
  const size = pageCssSize(pageWidthPt, pageHeightPt, 100);
  if (size.width <= 0 || size.height <= 0) {
    return { scale: 1, percent: 100, width: 0, height: 0 };
  }
  const pad = Math.max(0, finiteOr(padding, 0));
  const availableWidth = finiteOr(viewportWidth, 0) - pad * 2;
  const availableHeight = finiteOr(viewportHeight, 0) - pad * 2;
  if (!(availableWidth > 0) || !(availableHeight > 0)) {
    return { scale: 1, percent: 100, width: size.width, height: size.height };
  }
  const scale = Math.min(availableWidth / size.width, availableHeight / size.height);
  return {
    scale,
    percent: scale * 100,
    width: size.width * scale,
    height: size.height * scale,
  };
}

function nextPreset(effectivePercent, direction) {
  const target = finiteOr(effectivePercent, 100);
  if (direction > 0) {
    return PREVIEW_ZOOM_PRESETS.find((preset) => preset > target + 1e-6);
  }
  for (let i = PREVIEW_ZOOM_PRESETS.length - 1; i >= 0; i -= 1) {
    if (PREVIEW_ZOOM_PRESETS[i] < target - 1e-6) return PREVIEW_ZOOM_PRESETS[i];
  }
  return undefined;
}

function zoomStateParts(state) {
  const src = state && typeof state === "object" ? state : {};
  const fitPercent = finiteOr(src.fitPercent, 100);
  const mode = src.mode === "manual" ? "manual" : "fit";
  const effectivePercent =
    mode === "fit" ? fitPercent : finiteOr(src.percent, fitPercent);
  return { src, mode, fitPercent, effectivePercent };
}

/** Move to the next/previous zoom preset; from fit this enters manual zoom. */
export function stepPreviewZoom(state, direction) {
  const { src, mode, fitPercent, effectivePercent } = zoomStateParts(state);
  const next = nextPreset(effectivePercent, direction);
  if (next === undefined) {
    return { ...src, mode, percent: effectivePercent, fitPercent };
  }
  return { ...src, mode: "manual", percent: next, fitPercent };
}

export function canStepPreviewZoom(state, direction) {
  const { effectivePercent } = zoomStateParts(state);
  return nextPreset(effectivePercent, direction) !== undefined;
}

export function setActualSizeZoom(state) {
  const { src, fitPercent } = zoomStateParts(state);
  return { ...src, mode: "manual", percent: 100, fitPercent };
}

export function setFitZoom(state) {
  const { src, fitPercent } = zoomStateParts(state);
  return { ...src, mode: "fit", percent: fitPercent, fitPercent };
}

/** Pick the smallest high-resolution render bucket needed for a manual zoom. */
export function previewResolutionBucket({
  pageWidthPt,
  zoomPercent,
  mode = "manual",
  devicePixelRatio = 1,
}) {
  const base = PREVIEW_RESOLUTION_BUCKETS[0];
  if (mode !== "manual") return base;
  if (!positiveFinite(pageWidthPt) || !positiveFinite(zoomPercent)) return base;
  const dpr = positiveFinite(devicePixelRatio) ? Number(devicePixelRatio) : 1;
  const required =
    Number(pageWidthPt) * ACTUAL_SIZE_CSS_PX_PER_PT * (Number(zoomPercent) / 100) * dpr;
  for (const bucket of PREVIEW_RESOLUTION_BUCKETS) {
    if (required <= bucket + 1e-6) return bucket;
  }
  return PREVIEW_RESOLUTION_BUCKETS[PREVIEW_RESOLUTION_BUCKETS.length - 1];
}

/** Resolve physical page dimensions, falling back to the rendered image ratio. */
export function resolvePreviewPageSize({
  pageWidthPt,
  pageHeightPt,
  renderedWidth,
  renderedHeight,
} = {}) {
  if (positiveFinite(pageWidthPt) && positiveFinite(pageHeightPt)) {
    return {
      widthPt: Number(pageWidthPt),
      heightPt: Number(pageHeightPt),
      hasPhysicalSize: true,
    };
  }
  if (positiveFinite(renderedWidth) && positiveFinite(renderedHeight)) {
    return {
      widthPt: Number(renderedWidth) / ACTUAL_SIZE_CSS_PX_PER_PT,
      heightPt: Number(renderedHeight) / ACTUAL_SIZE_CSS_PX_PER_PT,
      hasPhysicalSize: false,
    };
  }
  return { widthPt: 0, heightPt: 0, hasPhysicalSize: false };
}

/** Shift + wheel: prefer native horizontal delta, else map vertical delta to horizontal. */
export function shiftWheelHorizontalDelta(deltaX, deltaY) {
  const dx = finiteOr(deltaX, 0);
  const dy = finiteOr(deltaY, 0);
  return Math.abs(dx) > Math.abs(dy) ? dx : dy;
}

/** Hand-tool drag: move scroll offsets opposite to the pointer movement. */
export function panScrollOffset({
  startScrollLeft,
  startScrollTop,
  startX,
  startY,
  currentX,
  currentY,
}) {
  return {
    scrollLeft: finiteOr(startScrollLeft, 0) - (finiteOr(currentX, 0) - finiteOr(startX, 0)),
    scrollTop: finiteOr(startScrollTop, 0) - (finiteOr(currentY, 0) - finiteOr(startY, 0)),
  };
}
