import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  PAGE_ACTION_CODES,
  PAGE_ACTION_META,
  PAGE_OVERRIDE_AUTO_LABEL,
  PAGE_SHORT_LABEL_FALLBACK,
  PAGE_STATUS_FALLBACK,
  actionMeta,
} from "../dist/page_actions.js";
import {
  MANUAL_OVERRIDE_REASONS,
  VERDICT_STATUS,
} from "../dist/page_controls.js";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");

test("page_actions.js defines all 8 actions with complete metadata", () => {
  assert.deepEqual(PAGE_ACTION_CODES, [
    "split",
    "split_tb",
    "keep",
    "left",
    "right",
    "top",
    "bottom",
    "drop",
  ]);
  assert.deepEqual(Object.keys(PAGE_ACTION_META), [...PAGE_ACTION_CODES]);
  for (const action of PAGE_ACTION_CODES) {
    const meta = PAGE_ACTION_META[action];
    assert.equal(typeof meta.shortLabel, "string", `${action} shortLabel`);
    assert.equal(typeof meta.manualReason, "string", `${action} manualReason`);
    assert.equal(meta.manualOverride, true, `${action} manualOverride`);
    assert.equal(typeof meta.split, "boolean", `${action} split`);
    assert.equal(typeof meta.half, "boolean", `${action} half`);
    assert.equal(typeof meta.cut, "boolean", `${action} cut`);
    assert.ok(meta.axis === "lr" || meta.axis === "tb", `${action} axis`);
    if (meta.statusText != null) {
      assert.equal(typeof meta.statusClass, "string", `${action} statusClass`);
    }
  }
});

test("page_actions.js classifies split, half, axis, mask, and fallback values", () => {
  const pick = (field) =>
    Object.fromEntries(PAGE_ACTION_CODES.map((a) => [a, PAGE_ACTION_META[a][field]]));

  assert.deepEqual(
    PAGE_ACTION_CODES.filter((a) => PAGE_ACTION_META[a].split),
    ["split", "split_tb"]
  );
  assert.deepEqual(
    PAGE_ACTION_CODES.filter((a) => PAGE_ACTION_META[a].half),
    ["left", "right", "top", "bottom"]
  );
  assert.deepEqual(
    PAGE_ACTION_CODES.filter((a) => PAGE_ACTION_META[a].axis === "tb"),
    ["split_tb", "top", "bottom"]
  );
  assert.deepEqual(
    PAGE_ACTION_CODES.filter((a) => PAGE_ACTION_META[a].cut),
    ["split", "split_tb", "left", "right", "top", "bottom"]
  );
  assert.deepEqual(
    Object.fromEntries(
      PAGE_ACTION_CODES.filter((a) => PAGE_ACTION_META[a].maskClass != null).map((a) => [
        a,
        PAGE_ACTION_META[a].maskClass,
      ])
    ),
    {
      left: "mask-right",
      right: "mask-left",
      top: "mask-bottom",
      bottom: "mask-top",
      drop: "mask-all",
    }
  );
  assert.deepEqual(pick("shortLabel"), {
    split: "2分割",
    split_tb: "上下2分割",
    keep: "単ページ",
    left: "左のみ",
    right: "右のみ",
    top: "上のみ",
    bottom: "下のみ",
    drop: "削除",
  });
  assert.deepEqual(pick("manualReason"), {
    split: "手動指定により2分割",
    split_tb: "手動指定により上下2分割",
    keep: "手動指定により単ページ維持",
    left: "手動指定により左半分のみ出力（右半分を削除）",
    right: "手動指定により右半分のみ出力（左半分を削除）",
    top: "手動指定により上半分のみ出力（下半分を削除）",
    bottom: "手動指定により下半分のみ出力（上半分を削除）",
    drop: "手動指定によりページ削除",
  });
  assert.equal(PAGE_STATUS_FALLBACK.statusClass, "verdict-status is-keep");
  assert.equal(PAGE_STATUS_FALLBACK.statusText, "単ページ維持");
  assert.equal(PAGE_SHORT_LABEL_FALLBACK, "単ページ");
  assert.equal(PAGE_OVERRIDE_AUTO_LABEL, "自動");
  assert.equal(actionMeta("keep"), PAGE_ACTION_META.keep);
  assert.equal(actionMeta("unknown"), null);
  assert.equal(actionMeta(undefined), null);
  assert.equal(actionMeta("toString"), null);
});

test("page_controls exports derive from the table while preserving key order and keep fallback", () => {
  assert.equal(VERDICT_STATUS.has("keep"), false);
  assert.deepEqual(
    [...VERDICT_STATUS.keys()],
    ["drop", "left", "right", "top", "bottom", "split_tb", "split"]
  );
  assert.deepEqual(Object.keys(MANUAL_OVERRIDE_REASONS), [
    "split",
    "split_tb",
    "keep",
    "left",
    "right",
    "top",
    "bottom",
    "drop",
  ]);
});

test("page_actions.js stays a zero-build relative ES module", () => {
  const source = readFileSync(join(distDir, "page_actions.js"), "utf8");
  assert.doesNotMatch(source, /\brequire\s*\(/);
  const imports = [...source.matchAll(/from\s+"([^"]+)"/g)].map((match) => match[1]);
  for (const specifier of imports) {
    assert.ok(specifier.startsWith("./") && specifier.endsWith(".js"));
  }
  assert.match(source, /export const|export function/);
});
