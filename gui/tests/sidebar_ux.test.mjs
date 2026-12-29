import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  CLEAN_OPTION_FIELDS,
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_GUI_PREFERENCES,
  isCleanOptionsModified,
  isGuiPreferencesModified,
} from "../dist/settings.js";

// Contract test:
// 1. Top-left brand header links to the pinned GitHub Pages homepage via `open_homepage`.
// 2. Fine-tuning sliders (ratio / overlap / gutter threshold) live inside a collapsed-by-default
//    `詳細設定` <details> section with a modified-state indicator badge.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "main.rs"), "utf8");

test("brand header links to GitHub Pages and invokes open_homepage in Tauri", () => {
  assert.match(
    html,
    /<a[\s\S]*?id="brand-link"[\s\S]*?href="https:\/\/armaniacs\.github\.io\/pdfukei\/"[\s\S]*?>[\s\S]*?<h1>pdfukei<\/h1>/
  );
  assert.match(appJs, /brandLink:\s*document\.getElementById\("brand-link"\)/);
  assert.match(appJs, /invoke\("open_homepage"\)/);
  assert.match(
    backendRs,
    /pub const HOMEPAGE_URL: &str = "https:\/\/armaniacs\.github\.io\/pdfukei\/";/
  );
  assert.match(backendRs, /async fn open_homepage\(/);
  assert.match(backendRs, /open_homepage,/);
});

test("fine-tuning sliders are collapsed by default inside 詳細設定", () => {
  const match = html.match(
    /<details id="advanced-options" class="advanced-options">([\s\S]*?)<\/details>/
  );
  assert.ok(match, "missing collapsed <details id=\"advanced-options\"> without open attribute");
  const detailsInner = match[1];
  assert.match(
    detailsInner,
    /<summary class="advanced-options-summary">[\s\S]*?詳細設定[\s\S]*?<\/summary>/
  );
  assert.match(detailsInner, /id="advanced-options-badge"/);
  assert.match(detailsInner, /id="opt-ratio"/);
  assert.match(detailsInner, /id="opt-overlap"/);
  assert.match(detailsInner, /id="opt-gutter"/);
});

test("app.js toggles advancedOptionsBadge when fine-tuning values differ from defaults", () => {
  assert.match(
    appJs,
    /advancedOptionsBadge:\s*document\.getElementById\("advanced-options-badge"\)/
  );
  assert.match(
    appJs,
    /el\.advancedOptionsBadge\.hidden\s*=\s*!modified;/
  );
});

test("clean setting edits switch the preview to Compare so sliders update visibly", () => {
  assert.match(appJs, /function ensureComparisonPreviewForCleanEdit\(\)/);
  assert.match(
    appJs,
    /function ensureComparisonPreviewForCleanEdit\(\) \{[\s\S]*?state\.previewMode = "compare";[\s\S]*?input\[name="preview-mode"\]\[value="compare"\]/
  );
  assert.match(
    appJs,
    /const onCleanOptionChange = \(\) => \{[\s\S]*?ensureComparisonPreviewForCleanEdit\(\)/
  );
  assert.match(
    appJs,
    /function bindCleanRangeSlider\(field\) \{[\s\S]*?field\.domId[\s\S]*?field\.outputId[\s\S]*?field\.outputDecimals[\s\S]*?readCleanOptionsFromDom\(\)[\s\S]*?ensureComparisonPreviewForCleanEdit\(\)[\s\S]*?persistSettings\(\)[\s\S]*?scheduleReinspect\(\)/
  );
  assert.match(
    appJs,
    /for \(const field of CLEAN_OPTION_FIELDS\) \{[\s\S]*?field\.kind === "number" && field\.outputId[\s\S]*?bindCleanRangeSlider\(field\)/
  );
  const inkField = CLEAN_OPTION_FIELDS.find((field) => field.key === "inkStrength");
  assert.equal(inkField?.domId, "opt-clean-ink-strength");
  assert.equal(inkField?.outputId, "val-clean-ink-strength");
  assert.equal(inkField?.outputDecimals, 2);
});

test("clean advanced settings include enhance text checkbox, slider, and wiring", () => {
  const cleanMatch = html.match(
    /<details id="clean-advanced-options" class="advanced-options">([\s\S]*?)<\/details>/
  );
  assert.ok(cleanMatch, "missing clean advanced settings details");
  const inner = cleanMatch[1];
  assert.match(inner, /id="opt-clean-enhance-text"/);
  assert.match(inner, /id="opt-clean-enhance-strength"/);
  assert.match(inner, /id="val-clean-enhance-strength"/);
  assert.match(inner, /id="enhance-strength-row"/);
  // Schema-driven wiring (PBI 2026-12-29-13): element lookup and event
  // registration are generated from CLEAN_OPTION_FIELDS, so the enhance pair
  // is wired through the schema loop; the per-field domId/outputId assertions
  // below pin both fields, and clean_binding.test.mjs pins the 1:1 set.
  assert.match(
    appJs,
    /for \(const field of CLEAN_OPTION_FIELDS\) \{[\s\S]*?document\.getElementById\(field\.domId\)\?\.addEventListener\("change", onCleanOptionChange\)/
  );
  const enhanceStrengthField = CLEAN_OPTION_FIELDS.find(
    (field) => field.key === "enhanceStrength"
  );
  assert.equal(enhanceStrengthField?.domId, "opt-clean-enhance-strength");
  assert.equal(enhanceStrengthField?.outputId, "val-clean-enhance-strength");
  assert.equal(enhanceStrengthField?.outputDecimals, 2);
  const enhanceField = CLEAN_OPTION_FIELDS.find((field) => field.key === "enhanceText");
  assert.equal(enhanceField?.domId, "opt-clean-enhance-text");
  assert.equal(
    isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, enhanceText: true }),
    true
  );
});

test("scan cleanup top-level exposes super-resolution toggle outside 詳細設定", () => {
  const sectionMatch = html.match(
    /<section class="sidebar-section options-section" id="scan-cleanup-section">([\s\S]*?)<details id="clean-advanced-options"/
  );
  assert.ok(sectionMatch, "missing top-level #scan-cleanup-section before #clean-advanced-options");
  assert.match(sectionMatch[1], /id="opt-clean-super-res"/);
  assert.doesNotMatch(sectionMatch[1], /id="opt-clean-super-res"[^>]*checked/);
  const srField = CLEAN_OPTION_FIELDS.find((field) => field.key === "superRes");
  assert.equal(srField?.domId, "opt-clean-super-res");
  assert.equal(srField?.default, false);
  assert.equal(srField?.kind, "boolean");
  // PBI 2026-12-29-13: super-res is a schema boolean, so the generated loop's
  // shared change handler wires it (the old `el.optCleanSuperRes` literal and
  // manual change array are gone; the 1:1 set is pinned in clean_binding).
  assert.match(
    appJs,
    /for \(const field of CLEAN_OPTION_FIELDS\) \{[\s\S]*?document\.getElementById\(field\.domId\)\?\.addEventListener\("change", onCleanOptionChange\)/
  );
  assert.equal(
    isCleanOptionsModified({ ...DEFAULT_CLEAN_OPTIONS, superRes: true }),
    true
  );
});

test("scan cleanup advertises super-resolution duration and speculative background toggle", () => {
  assert.match(
    html,
    /id="clean-super-res-note"[\s\S]*?超解像処理は時間がかかります/
  );
  const cleanMatch = html.match(
    /<details id="clean-advanced-options" class="advanced-options">([\s\S]*?)<\/details>/
  );
  assert.ok(cleanMatch, "missing clean advanced settings details");
  assert.match(cleanMatch[1], /id="opt-clean-speculative-background"/);
  assert.match(
    appJs,
    /optCleanSpeculativeBackground:\s*document\.getElementById\("opt-clean-speculative-background"\)/
  );
  const field = CLEAN_OPTION_FIELDS.find((f) => f.key === "speculativeBackground");
  assert.equal(field, undefined);
  assert.equal("speculativeBackground" in DEFAULT_CLEAN_OPTIONS, false);
  assert.equal(DEFAULT_GUI_PREFERENCES.speculativeBackground, true);
  assert.equal(isGuiPreferencesModified({ speculativeBackground: true }), false);
  assert.equal(isGuiPreferencesModified({ speculativeBackground: false }), true);
  assert.match(appJs, /guiPreferences:\s*\{\s*\.\.\.DEFAULT_GUI_PREFERENCES\s*\}/);
  assert.match(appJs, /speculativeScheduler\.setEnabled\(state\.guiPreferences\.speculativeBackground\)/);
  assert.match(appJs, /applyGuiPreferencesToDom\(\)/);
});

test("styles.css defines styles for brand-link and advanced-options", () => {
  assert.match(css, /\.brand-link \{/);
  assert.match(css, /\.advanced-options \{/);
  assert.match(css, /\.advanced-options-summary \{/);
});

test("per-page clean controls start collapsed inside a native details disclosure", () => {
  const match = html.match(
    /<details id="clean-page-controls" class="clean-page-controls" hidden>([\s\S]*?)<\/details>/
  );
  assert.ok(match, "missing collapsed <details id=\"clean-page-controls\" class=\"clean-page-controls\" hidden>");
  const detailsInner = match[1].trimStart();
  const summaryMatch = detailsInner.match(
    /^<summary class="clean-page-controls-summary">([\s\S]*?)<\/summary>/
  );
  assert.ok(summaryMatch, "<summary> must be the first child of #clean-page-controls");
  const summaryInner = summaryMatch[1];
  assert.match(summaryInner, /このページの個別設定/);
  assert.match(summaryInner, /id="clean-page-controls-output-hint"/);
  assert.match(summaryInner, /id="clean-page-controls-badge"/);
  assert.doesNotMatch(summaryInner, /<(button|select|input|a|h[1-6])\b/i);
  assert.match(detailsInner, /<div class="clean-page-controls-body">[\s\S]*?id="btn-clean-rotate-left"[\s\S]*?id="output-page-select"[\s\S]*?<\/div>/);
  assert.match(
    appJs,
    /cleanPageControlsBadge:\s*document\.getElementById\("clean-page-controls-badge"\)/
  );
  assert.match(
    appJs,
    /cleanPageControlsOutputHint:\s*document\.getElementById\("clean-page-controls-output-hint"\)/
  );
  assert.match(css, /\.clean-page-controls-summary\s*\{/);
  assert.match(css, /\.clean-page-controls\[open\]\s*>\s*\.clean-page-controls-summary::before\s*\{/);
  assert.match(css, /\.clean-page-controls-body\s*\{/);
  assert.match(css, /@media \(prefers-reduced-motion: no-preference\)\s*\{[\s\S]*?\.clean-page-controls-summary/);
});

test("app.js defines openPdfDialog and chooseOutputDir wired to dialog.open", () => {
  assert.match(
    appJs,
    /async function openPdfDialog\(\)\s*\{[\s\S]*?dialog\.open\(\{[\s\S]*?extensions:\s*\["pdf"\][\s\S]*?await addFiles\(paths\);/
  );
  assert.match(
    appJs,
    /async function chooseOutputDir\(\)\s*\{[\s\S]*?dialog\.open\(\{[\s\S]*?directory:\s*true[\s\S]*?applyOutputDirToDom\(\);[\s\S]*?persistSettings\(\);/
  );
  assert.match(appJs, /el\.dropzone\.addEventListener\("click",\s*\(\)\s*=>\s*openPdfDialog\(\)\);/);
  assert.match(appJs, /el\.btnChooseOutput\.addEventListener\("click",\s*\(\)\s*=>\s*chooseOutputDir\(\)\);/);
});
