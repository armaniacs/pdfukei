import assert from "node:assert/strict";
import test from "node:test";
import {
  actionShortLabel,
  basename,
  getEffectiveRtl,
  getFilteredPages,
  isFiniteInRange,
  recalcInspectionCounts,
} from "../dist/queue.js";

// Behavior tests for the DOM-free queue/inspection logic (PBI 17).
// These import the module directly and never touch window/document.

function page(overrides = {}) {
  return {
    pageNumber: 1,
    autoAction: "keep",
    action: "keep",
    manualOverride: null,
    shouldSplit: false,
    ...overrides,
  };
}

test("recalcInspectionCounts recalculates counts and per-page action fields", () => {
  const item = {
    overrides: {
      2: "keep",
      3: "left",
      4: "right",
      5: "drop",
      6: "split",
      7: "keep",
      8: "bogus",
    },
    inspection: {
      pages: [
        page({ pageNumber: 1, autoAction: "split", action: "keep", shouldSplit: false }),
        page({ pageNumber: 2, autoAction: "split" }),
        page({ pageNumber: 3, autoAction: "keep" }),
        page({ pageNumber: 4, autoAction: "keep" }),
        page({ pageNumber: 5, autoAction: "split" }),
        page({ pageNumber: 6, autoAction: "drop", action: "drop" }),
        page({ pageNumber: 7, autoAction: "keep" }),
        page({ pageNumber: 8, autoAction: "split", action: "drop" }),
      ],
    },
  };

  recalcInspectionCounts(item);

  const pages = item.inspection.pages;
  // No override: falls back to autoAction and clears manualOverride.
  assert.deepEqual(
    { action: pages[0].action, manualOverride: pages[0].manualOverride, shouldSplit: pages[0].shouldSplit },
    { action: "split", manualOverride: null, shouldSplit: true }
  );
  // keep override on an auto-split page.
  assert.deepEqual(
    { action: pages[1].action, manualOverride: pages[1].manualOverride, shouldSplit: pages[1].shouldSplit },
    { action: "keep", manualOverride: "keep", shouldSplit: false }
  );
  // left / right / drop / split overrides.
  assert.deepEqual(
    { action: pages[2].action, manualOverride: pages[2].manualOverride, shouldSplit: pages[2].shouldSplit },
    { action: "left", manualOverride: "left", shouldSplit: false }
  );
  assert.deepEqual(
    { action: pages[3].action, manualOverride: pages[3].manualOverride, shouldSplit: pages[3].shouldSplit },
    { action: "right", manualOverride: "right", shouldSplit: false }
  );
  assert.deepEqual(
    { action: pages[4].action, manualOverride: pages[4].manualOverride, shouldSplit: pages[4].shouldSplit },
    { action: "drop", manualOverride: "drop", shouldSplit: false }
  );
  assert.deepEqual(
    { action: pages[5].action, manualOverride: pages[5].manualOverride, shouldSplit: pages[5].shouldSplit },
    { action: "split", manualOverride: "split", shouldSplit: true }
  );
  // Invalid override values fall back to autoAction.
  assert.deepEqual(
    { action: pages[7].action, manualOverride: pages[7].manualOverride, shouldSplit: pages[7].shouldSplit },
    { action: "split", manualOverride: null, shouldSplit: true }
  );

  // split=2 output for 1, 6, 8 -> 6; left/right output+1 for 3, 4 -> 2;
  // keep output+1 for 2, 7 -> 2; drop outputs 0 for 5 -> total 10.
  assert.equal(item.inspection.splitCount, 3);
  // dropped = left(3) + right(4) + drop(5) = 3.
  assert.equal(item.inspection.droppedCount, 3);
  assert.equal(item.inspection.outputPages, 10);
});

test("recalcInspectionCounts handles each action output rule in isolation", () => {
  const cases = [
    { action: "split", autoAction: "split", output: 2, split: 1, dropped: 0, shouldSplit: true },
    { action: "keep", autoAction: "keep", output: 1, split: 0, dropped: 0, shouldSplit: false },
    { action: "left", autoAction: "split", output: 1, split: 0, dropped: 1, shouldSplit: false },
    { action: "right", autoAction: "split", output: 1, split: 0, dropped: 1, shouldSplit: false },
    { action: "drop", autoAction: "keep", output: 0, split: 0, dropped: 1, shouldSplit: false },
  ];
  for (const c of cases) {
    const pg = page({ pageNumber: 1, autoAction: c.autoAction });
    const item = {
      overrides: { 1: c.action },
      inspection: { pages: [pg] },
    };
    recalcInspectionCounts(item);
    assert.equal(pg.action, c.action);
    assert.equal(pg.manualOverride, c.action);
    assert.equal(pg.shouldSplit, c.shouldSplit);
    assert.equal(item.inspection.splitCount, c.split, `split for ${c.action}`);
    assert.equal(item.inspection.droppedCount, c.dropped, `dropped for ${c.action}`);
    assert.equal(item.inspection.outputPages, c.output, `output for ${c.action}`);
  }
});

test("recalcInspectionCounts with no inspection is a no-op", () => {
  assert.doesNotThrow(() => recalcInspectionCounts({ overrides: {} }));
  assert.doesNotThrow(() => recalcInspectionCounts(null));
  assert.doesNotThrow(() => recalcInspectionCounts(undefined));
});

test("getFilteredPages filters by split/keep and returns all for all/unknown", () => {
  const split1 = page({ pageNumber: 1, shouldSplit: true });
  const keep2 = page({ pageNumber: 2, shouldSplit: false });
  const split3 = page({ pageNumber: 3, shouldSplit: true });
  const keep4 = page({ pageNumber: 4, shouldSplit: false });
  const inspection = { pages: [split1, keep2, split3, keep4] };

  assert.deepEqual(getFilteredPages(inspection, "split"), [split1, split3]);
  assert.deepEqual(getFilteredPages(inspection, "keep"), [keep2, keep4]);
  assert.deepEqual(getFilteredPages(inspection, "all"), [split1, keep2, split3, keep4]);
  assert.deepEqual(getFilteredPages(inspection), [split1, keep2, split3, keep4]);
  assert.deepEqual(getFilteredPages(inspection, "other"), [split1, keep2, split3, keep4]);
});

test("getFilteredPages returns an empty array without an inspection", () => {
  assert.deepEqual(getFilteredPages(null, "split"), []);
  assert.deepEqual(getFilteredPages(undefined, "keep"), []);
  assert.deepEqual(getFilteredPages(null, "all"), []);
});

test("getEffectiveRtl prioritizes directionMode over inspection.effectiveRtl", () => {
  const rtlItem = { inspection: { effectiveRtl: true } };
  const ltrItem = { inspection: { effectiveRtl: false } };
  assert.equal(getEffectiveRtl(rtlItem, "rtl"), true);
  assert.equal(getEffectiveRtl(ltrItem, "rtl"), true);
  assert.equal(getEffectiveRtl(rtlItem, "ltr"), false);
  assert.equal(getEffectiveRtl(ltrItem, "ltr"), false);
  // auto (and default) defer to the inspection verdict.
  assert.equal(getEffectiveRtl(rtlItem, "auto"), true);
  assert.equal(getEffectiveRtl(ltrItem, "auto"), false);
  assert.equal(getEffectiveRtl(rtlItem), true);
  assert.equal(getEffectiveRtl(ltrItem), false);
  // Missing inspection/verdict is left-opening; directionReason alone does not override.
  assert.equal(getEffectiveRtl({ inspection: { directionReason: "縦書き" } }, "auto"), false);
  assert.equal(getEffectiveRtl({ inspection: null }, "auto"), false);
  assert.equal(getEffectiveRtl(null, "auto"), false);
  assert.equal(getEffectiveRtl(undefined, "rtl"), true);
});

test("actionShortLabel returns the existing Japanese short labels", () => {
  assert.equal(actionShortLabel("split"), "2分割");
  assert.equal(actionShortLabel("left"), "左のみ");
  assert.equal(actionShortLabel("right"), "右のみ");
  assert.equal(actionShortLabel("split_tb"), "上下2分割");
  assert.equal(actionShortLabel("top"), "上のみ");
  assert.equal(actionShortLabel("bottom"), "下のみ");
  assert.equal(actionShortLabel("drop"), "削除");
  assert.equal(actionShortLabel("keep"), "単ページ");
  assert.equal(actionShortLabel("unknown"), "単ページ");
  assert.equal(actionShortLabel(undefined), "単ページ");
});

test("isFiniteInRange accepts finite numbers inside inclusive bounds only", () => {
  assert.equal(isFiniteInRange(0, 0, 1), true);
  assert.equal(isFiniteInRange(1, 0, 1), true);
  assert.equal(isFiniteInRange(0.5, 0, 1), true);
  assert.equal(isFiniteInRange(-0.01, 0, 1), false);
  assert.equal(isFiniteInRange(1.01, 0, 1), false);
  assert.equal(isFiniteInRange(Number.NaN, 0, 1), false);
  assert.equal(isFiniteInRange(Number.POSITIVE_INFINITY, 0, 1), false);
  assert.equal(isFiniteInRange(Number.NEGATIVE_INFINITY, 0, 1), false);
  assert.equal(isFiniteInRange("0.5", 0, 1), false);
  assert.equal(isFiniteInRange(null, 0, 1), false);
  assert.equal(isFiniteInRange(undefined, 0, 1), false);
  assert.equal(isFiniteInRange(true, 0, 1), false);
});

test("basename extracts filenames from cross-platform paths", () => {
  assert.equal(basename("/Users/foo/Documents/scan.pdf"), "scan.pdf");
  assert.equal(basename("relative/dir/file.pdf"), "file.pdf");
  assert.equal(basename("file.pdf"), "file.pdf");
  assert.equal(basename("C:\\Users\\foo\\Documents\\scan.pdf"), "scan.pdf");
  assert.equal(basename("C:/Users/foo/scan.pdf"), "scan.pdf");
  assert.equal(basename("mixed\\dir/sub\\file.pdf"), "file.pdf");
  // A trailing separator has no basename; the original path is returned.
  assert.equal(basename("/tmp/dir/"), "/tmp/dir/");
  assert.equal(basename(""), "");
});
