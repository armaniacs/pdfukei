import assert from "node:assert/strict";
import test from "node:test";

import {
  afterPreviewSlots,
  inferAxis,
  matchesSplitFilter,
  overlayState,
  overrideChoices,
} from "../dist/split_controls.js";
import { getFilteredPages, recalcInspectionCounts } from "../dist/queue.js";

const portrait = { action: "keep", displayWidth: 842, displayHeight: 1191 };
const landscape = { action: "keep", displayWidth: 1191, displayHeight: 842 };

test("inferAxis prefers page choice, then global axis, then cut axis, then orientation", () => {
  assert.equal(inferAxis(portrait, "auto", "lr"), "lr");
  assert.equal(inferAxis(landscape, "tb", null), "tb");
  assert.equal(inferAxis(portrait, "lr", null), "lr");
  assert.equal(inferAxis({ ...landscape, action: "split_tb" }, "auto", null), "tb");
  assert.equal(inferAxis({ ...portrait, action: "left" }, "auto", null), "lr");
  assert.equal(inferAxis(portrait, "auto", null), "tb");
  assert.equal(inferAxis(landscape, "auto", null), "lr");
  assert.equal(inferAxis(null, "auto", null), "lr");
});

test("overrideChoices offers six choices whose cut values follow the axis", () => {
  const lr = overrideChoices("lr");
  const tb = overrideChoices("tb");
  assert.equal(lr.length, 6);
  assert.equal(tb.length, 6);
  assert.deepEqual(
    lr.map((c) => c.value),
    ["auto", "split", "keep", "left", "right", "drop"]
  );
  assert.deepEqual(
    tb.map((c) => c.value),
    ["auto", "split_tb", "keep", "top", "bottom", "drop"]
  );
  assert.deepEqual(
    tb.map((c) => c.label),
    ["自動", "上下2分割", "単ページ", "上のみ", "下のみ", "削除"]
  );
});

test("overlayState hides for keep pages and defaults the line to 50%", () => {
  assert.equal(overlayState({ action: "keep" }, {}).hidden, true);
  assert.equal(overlayState(null, {}).hidden, true);
  const lr = overlayState({ action: "split" }, { overlap: 0 });
  assert.equal(lr.isVertical, false);
  assert.equal(lr.lineOffsetPct, 50);
  assert.equal(lr.showOverlap, false);
});

test("overlayState follows splitFrac and overlap for both axes", () => {
  const lr = overlayState({ action: "split", splitFrac: 0.47 }, { overlap: 0.02 });
  assert.equal(lr.lineOffsetPct, 47);
  assert.equal(lr.overlapPct, 4);
  assert.equal(lr.showOverlap, true);
  const tb = overlayState({ action: "split_tb", splitFrac: 0.55 }, { overlap: 0.5 });
  assert.equal(tb.isVertical, true);
  assert.ok(Math.abs(tb.lineOffsetPct - 55) < 1e-9);
  assert.equal(tb.overlapPct, 95);
});

test("overlayState picks the mask for the dropped side", () => {
  const mask = (action) => overlayState({ action }, {}).maskClass;
  assert.equal(mask("left"), "mask-right");
  assert.equal(mask("right"), "mask-left");
  assert.equal(mask("top"), "mask-bottom");
  assert.equal(mask("bottom"), "mask-top");
  assert.equal(mask("drop"), "mask-all");
  assert.equal(mask("split_tb"), "");
});

test("overlayState labels top/bottom outputs and reverses them for btt", () => {
  const ttb = overlayState({ action: "split_tb" }, { verticalOrder: "ttb" });
  assert.equal(ttb.first.text, "出力 1・上");
  assert.equal(ttb.second.text, "出力 2・下");
  const btt = overlayState({ action: "split_tb" }, { verticalOrder: "btt" });
  assert.equal(btt.first.text, "出力 2・上");
  assert.equal(btt.second.text, "出力 1・下");

  const bottom = overlayState({ action: "bottom" }, {});
  assert.deepEqual(bottom.first, { text: "削除・上", dropped: true });
  assert.deepEqual(bottom.second, { text: "出力・下", dropped: false });
  const top = overlayState({ action: "top" }, {});
  assert.deepEqual(top.first, { text: "出力・上", dropped: false });
  assert.deepEqual(top.second, { text: "削除・下", dropped: true });
});

test("overlayState keeps left/right labels and RTL order unchanged", () => {
  const ltr = overlayState({ action: "split" }, {}, { effectiveRtl: false });
  assert.equal(ltr.first.text, "出力 1・左");
  assert.equal(ltr.second.text, "出力 2・右");
  const rtl = overlayState({ action: "split" }, {}, { effectiveRtl: true });
  assert.equal(rtl.first.text, "出力 2・左");
  assert.equal(rtl.second.text, "出力 1・右");
  const drop = overlayState({ action: "drop" }, {});
  assert.equal(drop.first.text, "このページは削除");
  assert.equal(drop.second, null);
});

test("the split filter includes both left/right and top/bottom splits", () => {
  assert.equal(matchesSplitFilter({ action: "split" }), true);
  assert.equal(matchesSplitFilter({ action: "split_tb" }), true);
  for (const action of ["keep", "left", "right", "top", "bottom", "drop"]) {
    assert.equal(matchesSplitFilter({ action }), false);
  }
  const inspection = {
    pages: [
      { pageNumber: 1, action: "split" },
      { pageNumber: 2, action: "split_tb" },
      { pageNumber: 3, action: "keep" },
    ],
  };
  assert.deepEqual(
    getFilteredPages(inspection, "split").map((p) => p.pageNumber),
    [1, 2]
  );
});

test("recalcInspectionCounts counts top/bottom overrides like left/right ones", () => {
  const item = {
    overrides: { 1: "split_tb", 2: "top", 3: "bottom" },
    inspection: {
      pages: [1, 2, 3, 4].map((pageNumber) => ({ pageNumber, autoAction: "keep" })),
    },
  };
  recalcInspectionCounts(item);
  assert.equal(item.inspection.splitCount, 1);
  assert.equal(item.inspection.droppedCount, 2);
  assert.equal(item.inspection.outputPages, 5);
  assert.equal(item.inspection.pages[0].shouldSplit, true);
  assert.equal(item.inspection.pages[1].manualOverride, "top");
});

test("afterPreviewSlots mirrors Before placement across all actions and reading orders", () => {
  const two = [
    { outputPageNumber: 4, half: "left" },
    { outputPageNumber: 5, half: "right" },
  ];
  assert.deepEqual(
    afterPreviewSlots({ action: "split" }, two, {}, { effectiveRtl: false }),
    {
      layout: "row",
      slots: [
        { outputPageNumber: 4, side: "left", label: "出力 4・左" },
        { outputPageNumber: 5, side: "right", label: "出力 5・右" },
      ],
    }
  );
  assert.deepEqual(
    afterPreviewSlots({ action: "split" }, two, {}, { effectiveRtl: true }),
    {
      layout: "row",
      slots: [
        { outputPageNumber: 5, side: "left", label: "出力 5・左" },
        { outputPageNumber: 4, side: "right", label: "出力 4・右" },
      ],
    }
  );
  assert.deepEqual(
    afterPreviewSlots({ action: "split_tb" }, two, { verticalOrder: "ttb" }),
    {
      layout: "column",
      slots: [
        { outputPageNumber: 4, side: "top", label: "出力 4・上" },
        { outputPageNumber: 5, side: "bottom", label: "出力 5・下" },
      ],
    }
  );
  assert.deepEqual(
    afterPreviewSlots({ action: "split_tb" }, two, { verticalOrder: "btt" }),
    {
      layout: "column",
      slots: [
        { outputPageNumber: 5, side: "top", label: "出力 5・上" },
        { outputPageNumber: 4, side: "bottom", label: "出力 4・下" },
      ],
    }
  );
  assert.deepEqual(afterPreviewSlots({ action: "left" }, [{ outputPageNumber: 3, half: "left" }]), {
    layout: "single",
    slots: [{ outputPageNumber: 3, side: "left", label: "出力 3・左" }],
  });
  assert.deepEqual(afterPreviewSlots({ action: "right" }, [{ outputPageNumber: 3, half: "right" }]), {
    layout: "single",
    slots: [{ outputPageNumber: 3, side: "right", label: "出力 3・右" }],
  });
  assert.deepEqual(afterPreviewSlots({ action: "top" }, [{ outputPageNumber: 3, half: "single" }]), {
    layout: "single",
    slots: [{ outputPageNumber: 3, side: "top", label: "出力 3・上" }],
  });
  assert.deepEqual(afterPreviewSlots({ action: "bottom" }, [{ outputPageNumber: 3, half: "single" }]), {
    layout: "single",
    slots: [{ outputPageNumber: 3, side: "bottom", label: "出力 3・下" }],
  });
  assert.deepEqual(afterPreviewSlots({ action: "keep" }, [{ outputPageNumber: 2, half: "single" }]), {
    layout: "single",
    slots: [{ outputPageNumber: 2, side: "single", label: "出力 2" }],
  });
  assert.deepEqual(afterPreviewSlots({ action: "drop" }, two), { layout: "none", slots: [] });
  assert.deepEqual(afterPreviewSlots({ action: "split" }, []), { layout: "none", slots: [] });
  assert.deepEqual(afterPreviewSlots(null, two), { layout: "none", slots: [] });
});
