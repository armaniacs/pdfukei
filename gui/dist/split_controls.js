// DOM-independent split-axis helpers (zero-build ES module).
//
// Axis inference, per-page override choices, overlay geometry/labels and the
// "split only" filter live here so app.js stays a thin DOM binder and the logic
// is covered by node --test.

import {
  PAGE_ACTION_CODES,
  PAGE_ACTION_META,
  PAGE_OVERRIDE_AUTO_LABEL,
  actionMeta,
} from "./page_actions.js";

const TB_ACTIONS = new Set(
  PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].axis === "tb")
);
const SPLIT_ACTIONS = new Set(
  PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].split)
);
const CUT_ACTIONS = new Set(
  PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].cut)
);

function shortLabel(action) {
  return PAGE_ACTION_META[action].shortLabel;
}

function sideText(action) {
  return PAGE_ACTION_META[action].sideLabel;
}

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
      ? ["split_tb", "top", "bottom"]
      : ["split", "left", "right"];
  const choice = (value) => ({ value, label: shortLabel(value) });
  return [
    { value: "auto", label: PAGE_OVERRIDE_AUTO_LABEL },
    choice(cut[0]),
    choice("keep"),
    ...cut.slice(1).map(choice),
    choice("drop"),
  ];
}

// "split" filter keeps every page that is cut into two pages, on either axis.
export function matchesSplitFilter(pageInfo) {
  return pageInfo?.shouldSplit ?? isSplitAction(pageInfo?.action);
}

const MASK_BY_ACTION = Object.freeze(
  Object.fromEntries(
    PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].maskClass != null).map(
      (action) => [action, PAGE_ACTION_META[action].maskClass]
    )
  )
);

function labelsFor(action, verticalOrder, effectiveRtl) {
  const spec = actionMeta(action)?.overlayLabels ?? PAGE_ACTION_META.split.overlayLabels;
  if (spec.second === null) {
    return { first: { ...spec.first }, second: null };
  }
  if (Array.isArray(spec.first)) {
    const index = action === "split_tb" ? (verticalOrder === "btt" ? 1 : 0) : effectiveRtl ? 1 : 0;
    return {
      first: { text: spec.first[index], dropped: false },
      second: { text: spec.second[index], dropped: false },
    };
  }
  return { first: { ...spec.first }, second: { ...spec.second } };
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

const SINGLE_SIDE_LABEL = Object.freeze(
  Object.fromEntries(
    PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].sideLabel != null).map(
      (action) => [action, PAGE_ACTION_META[action].sideLabel]
    )
  )
);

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
          { outputPageNumber: p1, side: "left", label: `出力 ${p1}・${sideText("left")}` },
          { outputPageNumber: p0, side: "right", label: `出力 ${p0}・${sideText("right")}` },
        ],
      };
    }
    return {
      layout: "row",
      slots: [
        { outputPageNumber: p0, side: "left", label: `出力 ${p0}・${sideText("left")}` },
        { outputPageNumber: p1, side: "right", label: `出力 ${p1}・${sideText("right")}` },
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
          { outputPageNumber: p1, side: "top", label: `出力 ${p1}・${sideText("top")}` },
          { outputPageNumber: p0, side: "bottom", label: `出力 ${p0}・${sideText("bottom")}` },
        ],
      };
    }
    return {
      layout: "column",
      slots: [
        { outputPageNumber: p0, side: "top", label: `出力 ${p0}・${sideText("top")}` },
        { outputPageNumber: p1, side: "bottom", label: `出力 ${p1}・${sideText("bottom")}` },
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
