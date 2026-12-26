import assert from "node:assert/strict";
import test from "node:test";

import {
  ACTUAL_SIZE_CSS_PX_PER_PT,
  PREVIEW_RESOLUTION_BUCKETS,
  PREVIEW_SPREAD_GAP_PX,
  PREVIEW_ZOOM_PRESETS,
  canStepPreviewZoom,
  clampComparisonPercent,
  computeFitScale,
  computeSpreadFitScale,
  computeSpreadLayout,
  pageCssSize,
  panScrollOffset,
  previewResolutionBucket,
  resolvePreviewPageSize,
  setActualSizeZoom,
  setFitZoom,
  shiftWheelHorizontalDelta,
  stepPreviewZoom,
} from "../dist/preview_view.js";

const closeTo = (actual, expected, eps = 1e-6) => {
  assert.ok(Math.abs(actual - expected) <= eps, `${actual} != ${expected}`);
};

test("fit scale keeps the real PDF aspect ratio and stays inside the viewport", () => {
  const pageWidthPt = 1190.4;
  const pageHeightPt = 841.68;
  const fit = computeFitScale({
    viewportWidth: 800,
    viewportHeight: 600,
    pageWidthPt,
    pageHeightPt,
    padding: 24,
  });
  assert.ok(fit.width <= 800 - 48 + 1e-6);
  assert.ok(fit.height <= 600 - 48 + 1e-6);
  closeTo(fit.width, 800 - 48, 1e-3);
  closeTo(fit.width / fit.height, pageWidthPt / pageHeightPt, 1e-6);
  closeTo(fit.percent, fit.scale * 100, 1e-9);
});

test("fit scale falls back safely for zero-sized viewports or invalid dimensions", () => {
  const zero = computeFitScale({
    viewportWidth: 0,
    viewportHeight: 600,
    pageWidthPt: 600,
    pageHeightPt: 800,
    padding: 24,
  });
  assert.equal(zero.scale, 1);
  assert.equal(zero.percent, 100);
  assert.equal(zero.width, pageCssSize(600, 800, 100).width);

  const invalid = computeFitScale({
    viewportWidth: 800,
    viewportHeight: 600,
    pageWidthPt: 0,
    pageHeightPt: Number.NaN,
  });
  assert.equal(invalid.scale, 1);
  assert.equal(invalid.width, 0);
  assert.equal(invalid.height, 0);
});

test("actual size maps 1 pt to 96/72 CSS px", () => {
  closeTo(ACTUAL_SIZE_CSS_PX_PER_PT, 96 / 72);
  const size = pageCssSize(612, 792, 100);
  closeTo(size.width, 612 * (96 / 72));
  closeTo(size.height, 792 * (96 / 72));
  assert.equal(size.width / size.height, 612 / 792);
});

test("zoom steps move between presets and handle fit boundaries", () => {
  assert.deepEqual([...PREVIEW_ZOOM_PRESETS], [25, 50, 75, 100, 125, 150, 200, 300, 400]);

  const fit = { mode: "fit", percent: 90, fitPercent: 90 };
  assert.equal(stepPreviewZoom(fit, 1).mode, "manual");
  assert.equal(stepPreviewZoom(fit, 1).percent, 100);
  assert.equal(stepPreviewZoom(fit, -1).mode, "manual");
  assert.equal(stepPreviewZoom(fit, -1).percent, 75);

  const manual = { mode: "manual", percent: 100, fitPercent: 62 };
  assert.equal(stepPreviewZoom(manual, 1).percent, 125);
  assert.equal(stepPreviewZoom(manual, -1).percent, 75);
  assert.equal(setActualSizeZoom(manual).percent, 100);
  assert.equal(setActualSizeZoom(manual).mode, "manual");
  const backToFit = setFitZoom(manual);
  assert.equal(backToFit.mode, "fit");
  assert.equal(backToFit.percent, 62);

  const max = { mode: "manual", percent: 400, fitPercent: 62 };
  assert.equal(stepPreviewZoom(max, 1).percent, 400);
  assert.equal(canStepPreviewZoom(max, 1), false);
  assert.equal(canStepPreviewZoom(max, -1), true);

  const min = { mode: "manual", percent: 25, fitPercent: 62 };
  assert.equal(stepPreviewZoom(min, -1).percent, 25);
  assert.equal(canStepPreviewZoom(min, -1), false);

  const tinyFit = { mode: "fit", percent: 10, fitPercent: 10 };
  assert.equal(stepPreviewZoom(tinyFit, 1).percent, 25);
  assert.equal(canStepPreviewZoom(tinyFit, -1), false);
  assert.equal(stepPreviewZoom(tinyFit, -1).mode, "fit");
});

test("resolution bucket upgrades only when manual zoom needs more pixels", () => {
  assert.deepEqual([...PREVIEW_RESOLUTION_BUCKETS], [960, 1600, 2400]);
  assert.equal(
    previewResolutionBucket({ pageWidthPt: 1190.4, zoomPercent: 30, mode: "fit" }),
    960
  );
  assert.equal(
    previewResolutionBucket({
      pageWidthPt: 1190.4,
      zoomPercent: 100,
      mode: "manual",
      devicePixelRatio: 1,
    }),
    1600
  );
  assert.equal(
    previewResolutionBucket({
      pageWidthPt: 1190.4,
      zoomPercent: 100,
      mode: "manual",
      devicePixelRatio: 2,
    }),
    2400
  );
  assert.equal(
    previewResolutionBucket({
      pageWidthPt: 300,
      zoomPercent: 100,
      mode: "manual",
      devicePixelRatio: 1,
    }),
    960
  );
  assert.equal(
    previewResolutionBucket({
      pageWidthPt: 1000,
      zoomPercent: 400,
      mode: "manual",
      devicePixelRatio: 2,
    }),
    2400
  );
});

test("missing physical page dimensions fall back to the intrinsic image ratio at 960px basis", () => {
  const physical = resolvePreviewPageSize({
    pageWidthPt: 612,
    pageHeightPt: 792,
    renderedWidth: 960,
    renderedHeight: 1242,
  });
  assert.equal(physical.hasPhysicalSize, true);
  assert.equal(physical.widthPt, 612);
  assert.equal(physical.heightPt, 792);

  const fallback = resolvePreviewPageSize({
    renderedWidth: 960,
    renderedHeight: 1280,
  });
  assert.equal(fallback.hasPhysicalSize, false);
  closeTo(fallback.widthPt, 960 / ACTUAL_SIZE_CSS_PX_PER_PT);
  closeTo(fallback.heightPt, 1280 / ACTUAL_SIZE_CSS_PX_PER_PT);
  const css = pageCssSize(fallback.widthPt, fallback.heightPt, 100);
  closeTo(css.width, 960);
  closeTo(css.height, 1280);

  const empty = resolvePreviewPageSize({});
  assert.deepEqual(empty, { widthPt: 0, heightPt: 0, hasPhysicalSize: false });
});

test("shift + wheel maps vertical delta to horizontal and drag pans scroll offsets", () => {
  assert.equal(shiftWheelHorizontalDelta(0, 40), 40);
  assert.equal(shiftWheelHorizontalDelta(-30, 4), -30);
  assert.equal(shiftWheelHorizontalDelta(Number.NaN, 12), 12);

  assert.deepEqual(
    panScrollOffset({
      startScrollLeft: 120,
      startScrollTop: 80,
      startX: 200,
      startY: 150,
      currentX: 170,
      currentY: 190,
    }),
    { scrollLeft: 150, scrollTop: 40 }
  );
});

test("spread fit and layout handle row, column, unequal sizes, gap deduction, and zero viewports", () => {
  assert.equal(PREVIEW_SPREAD_GAP_PX, 16);

  const rowFit = computeSpreadFitScale({
    viewportWidth: 1000,
    viewportHeight: 600,
    pages: [
      { widthPt: 595, heightPt: 842 },
      { widthPt: 595, heightPt: 842 },
    ],
    layout: "row",
    padding: 24,
  });
  assert.ok(rowFit.width <= 1000 - 48 + 1e-6);
  assert.ok(rowFit.height <= 600 - 48 + 1e-6);
  assert.equal(rowFit.gap, 16);
  closeTo(rowFit.width, rowFit.items[0].width + rowFit.items[1].width + 16, 1e-6);
  closeTo(rowFit.items[0].width / rowFit.items[0].height, 595 / 842, 1e-6);

  const colFit = computeSpreadFitScale({
    viewportWidth: 800,
    viewportHeight: 900,
    pages: [
      { widthPt: 595, heightPt: 420 },
      { widthPt: 500, heightPt: 520 },
    ],
    layout: "column",
    padding: 24,
  });
  assert.ok(colFit.width <= 800 - 48 + 1e-6);
  assert.ok(colFit.height <= 900 - 48 + 1e-6);
  closeTo(colFit.height, colFit.items[0].height + colFit.items[1].height + 16, 1e-6);
  closeTo(colFit.width, Math.max(colFit.items[0].width, colFit.items[1].width), 1e-6);
  closeTo(colFit.items[0].width / colFit.items[0].height, 595 / 420, 1e-6);
  closeTo(colFit.items[1].width / colFit.items[1].height, 500 / 520, 1e-6);

  const single = computeSpreadLayout({
    pages: [{ widthPt: 600, heightPt: 800 }],
    layout: "single",
    zoomPercent: 100,
  });
  assert.equal(single.gap, 0);
  assert.equal(single.items.length, 1);
  closeTo(single.width, 800);

  const zeroVp = computeSpreadFitScale({
    viewportWidth: 0,
    viewportHeight: 500,
    pages: [
      { widthPt: 400, heightPt: 600 },
      { widthPt: 400, heightPt: 600 },
    ],
    layout: "row",
    padding: 24,
  });
  assert.equal(zeroVp.scale, 1);
  assert.equal(zeroVp.items.length, 2);

  const invalid = computeSpreadFitScale({
    viewportWidth: 800,
    viewportHeight: 600,
    pages: [
      { widthPt: 0, heightPt: 600 },
      { widthPt: 400, heightPt: 600 },
    ],
    layout: "row",
  });
  assert.equal(invalid.items.length, 0);
  assert.equal(invalid.width, 0);
});

test("clampComparisonPercent clamps range values and falls back for invalid input", () => {
  assert.equal(clampComparisonPercent(0), 0);
  assert.equal(clampComparisonPercent(50), 50);
  assert.equal(clampComparisonPercent(100), 100);
  assert.equal(clampComparisonPercent(-10), 0);
  assert.equal(clampComparisonPercent(150), 100);
  assert.equal(clampComparisonPercent("25"), 25);
  assert.equal(clampComparisonPercent(" 75 "), 75);
  assert.equal(clampComparisonPercent(null), 50);
  assert.equal(clampComparisonPercent(undefined), 50);
  assert.equal(clampComparisonPercent(""), 50);
  assert.equal(clampComparisonPercent("   "), 50);
  assert.equal(clampComparisonPercent(NaN), 50);
  assert.equal(clampComparisonPercent(Infinity), 50);
  assert.equal(clampComparisonPercent(-Infinity), 50);
  assert.equal(clampComparisonPercent("abc"), 50);
  assert.equal(clampComparisonPercent("Infinity"), 50);
  assert.equal(clampComparisonPercent(undefined, 30), 30);
  assert.equal(clampComparisonPercent("bad", 70), 70);
  assert.equal(clampComparisonPercent(200, 30), 100);
});
