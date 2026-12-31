// Single source of truth for GUI page-action vocabulary (zero-build ES module).
//
// Action codes, verdict status labels/classes, short labels, manual-override
// reasons, axis/split/half classifications, and overlay/slot labels all live
// in this one table. Other modules derive their public constants/helpers from
// it so adding or renaming an action is a one-file change on the JS side.

const ACTION_META = Object.freeze({
  split: Object.freeze({
    shortLabel: "2分割",
    statusClass: "verdict-status is-split",
    statusText: "2分割対象",
    manualReason: "手動指定により2分割",
    manualOverride: true,
    split: true,
    half: false,
    cut: true,
    axis: "lr",
    sideLabel: null,
    maskClass: null,
    overlayLabels: Object.freeze({
      first: Object.freeze(["出力 1・左", "出力 2・左"]),
      second: Object.freeze(["出力 2・右", "出力 1・右"]),
    }),
  }),
  split_tb: Object.freeze({
    shortLabel: "上下2分割",
    statusClass: "verdict-status is-split",
    statusText: "上下2分割対象",
    manualReason: "手動指定により上下2分割",
    manualOverride: true,
    split: true,
    half: false,
    cut: true,
    axis: "tb",
    sideLabel: null,
    maskClass: null,
    overlayLabels: Object.freeze({
      first: Object.freeze(["出力 1・上", "出力 2・上"]),
      second: Object.freeze(["出力 2・下", "出力 1・下"]),
    }),
  }),
  keep: Object.freeze({
    shortLabel: "単ページ",
    statusClass: null,
    statusText: null,
    manualReason: "手動指定により単ページ維持",
    manualOverride: true,
    split: false,
    half: false,
    cut: false,
    axis: "lr",
    sideLabel: null,
    maskClass: null,
    overlayLabels: null,
  }),
  left: Object.freeze({
    shortLabel: "左のみ",
    statusClass: "verdict-status is-split",
    statusText: "左のみ出力（右削除）",
    manualReason: "手動指定により左半分のみ出力（右半分を削除）",
    manualOverride: true,
    split: false,
    half: true,
    cut: true,
    axis: "lr",
    sideLabel: "左",
    maskClass: "mask-right",
    overlayLabels: Object.freeze({
      first: Object.freeze({ text: "出力・左", dropped: false }),
      second: Object.freeze({ text: "削除・右", dropped: true }),
    }),
  }),
  right: Object.freeze({
    shortLabel: "右のみ",
    statusClass: "verdict-status is-split",
    statusText: "右のみ出力（左削除）",
    manualReason: "手動指定により右半分のみ出力（左半分を削除）",
    manualOverride: true,
    split: false,
    half: true,
    cut: true,
    axis: "lr",
    sideLabel: "右",
    maskClass: "mask-left",
    overlayLabels: Object.freeze({
      first: Object.freeze({ text: "削除・左", dropped: true }),
      second: Object.freeze({ text: "出力・右", dropped: false }),
    }),
  }),
  top: Object.freeze({
    shortLabel: "上のみ",
    statusClass: "verdict-status is-split",
    statusText: "上のみ出力（下削除）",
    manualReason: "手動指定により上半分のみ出力（下半分を削除）",
    manualOverride: true,
    split: false,
    half: true,
    cut: true,
    axis: "tb",
    sideLabel: "上",
    maskClass: "mask-bottom",
    overlayLabels: Object.freeze({
      first: Object.freeze({ text: "出力・上", dropped: false }),
      second: Object.freeze({ text: "削除・下", dropped: true }),
    }),
  }),
  bottom: Object.freeze({
    shortLabel: "下のみ",
    statusClass: "verdict-status is-split",
    statusText: "下のみ出力（上削除）",
    manualReason: "手動指定により下半分のみ出力（上半分を削除）",
    manualOverride: true,
    split: false,
    half: true,
    cut: true,
    axis: "tb",
    sideLabel: "下",
    maskClass: "mask-top",
    overlayLabels: Object.freeze({
      first: Object.freeze({ text: "削除・上", dropped: true }),
      second: Object.freeze({ text: "出力・下", dropped: false }),
    }),
  }),
  drop: Object.freeze({
    shortLabel: "削除",
    statusClass: "verdict-status is-drop",
    statusText: "ページ削除",
    manualReason: "手動指定によりページ削除",
    manualOverride: true,
    split: false,
    half: false,
    cut: false,
    axis: "lr",
    sideLabel: null,
    maskClass: "mask-all",
    overlayLabels: Object.freeze({
      first: Object.freeze({ text: "このページは削除", dropped: true }),
      second: null,
    }),
  }),
});

export const PAGE_ACTION_CODES = Object.freeze([
  "split",
  "split_tb",
  "keep",
  "left",
  "right",
  "top",
  "bottom",
  "drop",
]);

export const PAGE_STATUS_ORDER = Object.freeze([
  "drop",
  "left",
  "right",
  "top",
  "bottom",
  "split_tb",
  "split",
]);

export const PAGE_ACTION_META = ACTION_META;

export const PAGE_STATUS_FALLBACK = Object.freeze({
  statusClass: "verdict-status is-keep",
  statusText: "単ページ維持",
});

export const PAGE_SHORT_LABEL_FALLBACK = "単ページ";
export const PAGE_OVERRIDE_AUTO_LABEL = "自動";

export function actionMeta(action) {
  return typeof action === "string" && Object.hasOwn(PAGE_ACTION_META, action)
    ? PAGE_ACTION_META[action]
    : null;
}
