// DOM-independent split-axis helpers (zero-build ES module).
//
// Axis inference, per-page override choices, overlay geometry/labels and the
// "split only" filter live here so app.js stays a thin DOM binder and the logic
// is covered by node --test.

const TB_ACTIONS = new Set(["split_tb", "top", "bottom"]);
const SPLIT_ACTIONS = new Set(["split", "split_tb"]);
const CUT_ACTIONS = new Set(["split", "left", "right", "split_tb", "top", "bottom"]);

export function isSplitAction(action) {
  return SPLIT_ACTIONS.has(action);
}

export function isTopBottomAction(action) {
  return TB_ACTIONS.has(action);
}

// Axis shown by the per-page toggle. Priority: explicit per-page choice, then
// an explicit global axis, then the page's own cut axis, then page orientation.
export function inferAxis(pageInfo, splitAxisOption = "auto", pageAxisChoice = null) {
  if (pageAxisChoice === "lr" || pageAxisChoice === "tb") return pageAxisChoice;
  if (splitAxisOption === "lr" || splitAxisOption === "tb") return splitAxisOption;
  if (pageInfo && CUT_ACTIONS.has(pageInfo.action)) {
    return isTopBottomAction(pageInfo.action) ? "tb" : "lr";
  }
  if (pageInfo && pageInfo.displayHeight > pageInfo.displayWidth) return "tb";
  return "lr";
}

// The six per-page choices for the selected axis (auto/keep/drop are shared).
export function overrideChoices(axis) {
  const cut =
    axis === "tb"
      ? [
          { value: "split_tb", label: "上下2分割" },
          { value: "top", label: "上のみ" },
          { value: "bottom", label: "下のみ" },
        ]
      : [
          { value: "split", label: "2分割" },
          { value: "left", label: "左のみ" },
          { value: "right", label: "右のみ" },
        ];
  return [
    { value: "auto", label: "自動" },
    ...cut.slice(0, 1),
    { value: "keep", label: "単ページ" },
    ...cut.slice(1),
    { value: "drop", label: "削除" },
  ];
}

// "split" filter keeps every page that is cut into two pages, on either axis.
export function matchesSplitFilter(pageInfo) {
  return pageInfo?.shouldSplit ?? isSplitAction(pageInfo?.action);
}

const MASK_BY_ACTION = Object.freeze({
  drop: "mask-all",
  left: "mask-right",
  right: "mask-left",
  top: "mask-bottom",
  bottom: "mask-top",
});

function labelsFor(action, verticalOrder, effectiveRtl) {
  switch (action) {
    case "drop":
      return { first: { text: "このページは削除", dropped: true }, second: null };
    case "left":
      return {
        first: { text: "出力・左", dropped: false },
        second: { text: "削除・右", dropped: true },
      };
    case "right":
      return {
        first: { text: "削除・左", dropped: true },
        second: { text: "出力・右", dropped: false },
      };
    case "top":
      return {
        first: { text: "出力・上", dropped: false },
        second: { text: "削除・下", dropped: true },
      };
    case "bottom":
      return {
        first: { text: "削除・上", dropped: true },
        second: { text: "出力・下", dropped: false },
      };
    case "split_tb":
      return verticalOrder === "btt"
        ? {
            first: { text: "出力 2・上", dropped: false },
            second: { text: "出力 1・下", dropped: false },
          }
        : {
            first: { text: "出力 1・上", dropped: false },
            second: { text: "出力 2・下", dropped: false },
          };
    default:
      return effectiveRtl
        ? {
            first: { text: "出力 2・左", dropped: false },
            second: { text: "出力 1・右", dropped: false },
          }
        : {
            first: { text: "出力 1・左", dropped: false },
            second: { text: "出力 2・右", dropped: false },
          };
  }
}

// Overlay description for one page. `first` is the left/top badge, `second` the
// right/bottom badge. `lineOffsetPct` is measured from the left (lr) or top (tb).
export function overlayState(pageInfo, options = {}, { effectiveRtl = false } = {}) {
  if (!pageInfo || pageInfo.action === "keep") {
    return { hidden: true };
  }
  const action = pageInfo.action;
  const frac = Number.isFinite(pageInfo.splitFrac) ? pageInfo.splitFrac : 0.5;
  const overlap = Number.isFinite(options.overlap) ? options.overlap : 0;
  const isWholeDrop = action === "drop";
  const labels = labelsFor(action, options.verticalOrder ?? "ttb", effectiveRtl);
  return {
    hidden: false,
    isVertical: isTopBottomAction(action),
    isWholeDrop,
    lineOffsetPct: frac * 100,
    overlapPct: Math.min(overlap * 2 * 100, 95),
    showOverlap: !isWholeDrop && overlap > 0,
    maskClass: MASK_BY_ACTION[action] ?? "",
    first: labels.first,
    second: labels.second,
  };
}

const SINGLE_SIDE_LABEL = Object.freeze({
  left: "左",
  right: "右",
  top: "上",
  bottom: "下",
});

/**
 * Spatial slots for After preview cards matching Before placement:
 * - `split`: horizontal row (`left`, `right`; RTL swaps output numbers)
 * - `split_tb`: vertical column (`top`, `bottom`; BTT swaps output numbers)
 * - single-side / `keep`: one card
 * - `drop` / empty: `{ layout: "none", slots: [] }` (caller falls back to Before)
 */
export function afterPreviewSlots(
  pageInfo,
  outputPages,
  options = {},
  { effectiveRtl = false } = {}
) {
  if (
    !pageInfo ||
    pageInfo.action === "drop" ||
    !Array.isArray(outputPages) ||
    outputPages.length === 0
  ) {
    return { layout: "none", slots: [] };
  }
  const action = pageInfo.action;
  if (action === "split" && outputPages.length >= 2) {
    const p0 = outputPages[0].outputPageNumber;
    const p1 = outputPages[1].outputPageNumber;
    if (effectiveRtl) {
      return {
        layout: "row",
        slots: [
          { outputPageNumber: p1, side: "left", label: `出力 ${p1}・左` },
          { outputPageNumber: p0, side: "right", label: `出力 ${p0}・右` },
        ],
      };
    }
    return {
      layout: "row",
      slots: [
        { outputPageNumber: p0, side: "left", label: `出力 ${p0}・左` },
        { outputPageNumber: p1, side: "right", label: `出力 ${p1}・右` },
      ],
    };
  }
  if (action === "split_tb" && outputPages.length >= 2) {
    const p0 = outputPages[0].outputPageNumber;
    const p1 = outputPages[1].outputPageNumber;
    if ((options?.verticalOrder ?? "ttb") === "btt") {
      return {
        layout: "column",
        slots: [
          { outputPageNumber: p1, side: "top", label: `出力 ${p1}・上` },
          { outputPageNumber: p0, side: "bottom", label: `出力 ${p0}・下` },
        ],
      };
    }
    return {
      layout: "column",
      slots: [
        { outputPageNumber: p0, side: "top", label: `出力 ${p0}・上` },
        { outputPageNumber: p1, side: "bottom", label: `出力 ${p1}・下` },
      ],
    };
  }
  const p0 = outputPages[0].outputPageNumber;
  const side = Object.prototype.hasOwnProperty.call(SINGLE_SIDE_LABEL, action) ? action : "single";
  const label = side === "single" ? `出力 ${p0}` : `出力 ${p0}・${SINGLE_SIDE_LABEL[side]}`;
  return {
    layout: "single",
    slots: [{ outputPageNumber: p0, side, label }],
  };
}
