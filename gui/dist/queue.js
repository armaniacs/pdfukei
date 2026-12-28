// DOM-independent GUI queue and inspection helpers (zero-build ES module).
//
// Pure page-override, filtering, direction and path helpers extracted from
// app.js so they can be tested directly under Node without window/document.

import { isSplitAction, matchesSplitFilter } from "./split_controls.js";

const MANUAL_OVERRIDES = new Set([
  "split",
  "keep",
  "left",
  "right",
  "drop",
  "split_tb",
  "top",
  "bottom",
]);
const HALF_ACTIONS = new Set(["left", "right", "top", "bottom"]);

export function isFiniteInRange(value, min, max) {
  return typeof value === "number" && Number.isFinite(value) && value >= min && value <= max;
}

export function basename(path) {
  return path.split(/[\\/]/).pop() || path;
}

export function getEffectiveRtl(item, directionMode = "auto") {
  if (directionMode === "rtl") return true;
  if (directionMode === "ltr") return false;
  return Boolean(item?.inspection?.effectiveRtl);
}

export function isManualOverride(action) {
  return MANUAL_OVERRIDES.has(action);
}

export function recalcInspectionCounts(item) {
  if (!item?.inspection) return;
  let splitCount = 0;
  let droppedCount = 0;
  let outputPages = 0;
  for (const pg of item.inspection.pages) {
    const ov = item.overrides[pg.pageNumber];
    if (MANUAL_OVERRIDES.has(ov)) {
      pg.action = ov;
      pg.manualOverride = ov;
    } else {
      pg.action = pg.autoAction;
      pg.manualOverride = null;
    }
    pg.shouldSplit = isSplitAction(pg.action);
    if (pg.shouldSplit) {
      splitCount += 1;
      outputPages += 2;
    } else if (HALF_ACTIONS.has(pg.action)) {
      droppedCount += 1;
      outputPages += 1;
    } else if (pg.action === "drop") {
      droppedCount += 1;
    } else {
      outputPages += 1;
    }
  }
  item.inspection.splitCount = splitCount;
  item.inspection.droppedCount = droppedCount;
  item.inspection.outputPages = outputPages;
}

export function getFilteredPages(inspection, filter = "all") {
  if (!inspection) return [];
  if (filter === "split") {
    return inspection.pages.filter((p) => matchesSplitFilter(p));
  }
  if (filter === "keep") {
    return inspection.pages.filter((p) => !matchesSplitFilter(p));
  }
  return inspection.pages;
}

export function actionShortLabel(action) {
  switch (action) {
    case "split":
      return "2分割";
    case "split_tb":
      return "上下2分割";
    case "left":
      return "左のみ";
    case "right":
      return "右のみ";
    case "top":
      return "上のみ";
    case "bottom":
      return "下のみ";
    case "drop":
      return "削除";
    default:
      return "単ページ";
  }
}
