import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for PBI-14: Before / 比較 / After 3-mode preview comparison slider.
// Behavioral controller tests live in `preview_controller.test.mjs` and
// `preview_view.test.mjs`; this file locks DOM/CSS/wiring contracts.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const queueViewJs = readFileSync(join(distDir, "queue_view.js"), "utf8");
const pageControlsJs = readFileSync(join(distDir, "page_controls.js"), "utf8");
const previewLayoutJs = readFileSync(join(distDir, "preview_layout.js"), "utf8");
const dewarpOverlayJs = readFileSync(join(distDir, "dewarp_overlay.js"), "utf8");
const controllerJs = readFileSync(join(distDir, "preview_controller.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "main.rs"), "utf8");
const backendPreviewRs = readFileSync(join(tauriDir, "preview.rs"), "utf8");

test("preview mode group exposes Before / 比較 / After with Before default", () => {
  const group = html.match(
    /<fieldset id="preview-mode-group"[\s\S]*?<\/fieldset>/
  );
  assert.ok(group, "missing #preview-mode-group");
  assert.match(
    group[0],
    /value="before" checked[\s\S]*?value="compare"[\s\S]*?value="after"/
  );
  assert.match(group[0], /value="compare"[\s\S]*?<span>比較<\/span>/);
});

test("comparison stage DOM, range attributes, labels, and divider exist inside the canvas", () => {
  assert.match(html, /id="comparison-wrap" class="comparison-wrap" hidden/);
  assert.match(
    html,
    /id="comparison-before" class="comparison-img comparison-img-before"[\s\S]*?draggable="false"/
  );
  assert.match(
    html,
    /id="comparison-after" class="comparison-img comparison-img-after"[\s\S]*?draggable="false"/
  );
  assert.match(html, /comparison-badge-before">Before</);
  assert.match(html, /comparison-badge-after">After</);
  assert.match(
    html,
    /id="comparison-range" class="comparison-range" min="0" max="100" step="1" value="50" aria-label="Before\/After 比較スライダー"/
  );
  assert.match(html, /id="comparison-divider" class="comparison-divider" aria-hidden="true"/);
  assert.match(html, /class="comparison-handle"/);
  const canvas = html.match(/<div id="preview-canvas-wrap"[\s\S]*?<div id="split-overlay"/);
  assert.ok(canvas, "comparison stage must live in #preview-canvas-wrap before split-overlay");
  assert.match(canvas[0], /id="comparison-wrap"/);
});

test("comparison CSS clips After on the right and styles slider, divider, handle, and focus ring", () => {
  assert.match(css, /\.comparison-wrap\s*\{[\s\S]*?position:\s*absolute;[\s\S]*?--compare-pos:\s*50%;/);
  assert.match(css, /\.comparison-wrap\[hidden\]\s*\{\s*display:\s*none;/);
  assert.match(css, /\.comparison-img\s*\{[\s\S]*?object-fit:\s*contain;[\s\S]*?pointer-events:\s*none;/);
  assert.match(
    css,
    /\.comparison-img-after\s*\{\s*clip-path:\s*inset\(0 0 0 var\(--compare-pos\)\);/
  );
  assert.match(css, /\.comparison-range\s*\{[\s\S]*?opacity:\s*0;[\s\S]*?cursor:\s*ew-resize;/);
  assert.match(css, /\.comparison-divider\s*\{[\s\S]*?left:\s*var\(--compare-pos\);/);
  assert.match(
    css,
    /\.comparison-range:focus-visible \+ \.comparison-divider \.comparison-handle\s*\{[\s\S]*?outline:/
  );
});

test("app.js wires comparison rendering, cache, high-res, auto-switch, and read-only guards", () => {
  assert.match(appJs, /import \{ createPreviewLayout \} from "\.\/preview_layout\.js"/);
  assert.match(pageControlsJs, /import \{ activeAfterCard \} from "\.\/preview_layout\.js"/);
  assert.match(appJs, /import \{ createDewarpOverlay \} from "\.\/dewarp_overlay\.js"/);
  for (const symbol of [
    "comparisonWrap",
    "comparisonBefore",
    "comparisonAfter",
    "comparisonRange",
    "comparisonDivider",
    "previewComparePos",
    "showComparisonResponse",
    "applyComparisonHighRes",
    "hideComparisonStage",
    "ensureComparisonPreviewForCleanEdit",
  ]) {
    assert.ok(appJs.includes(symbol), `app.js must reference ${symbol}`);
  }
  assert.ok(
    pageControlsJs.includes("updateComparisonPosition"),
    "page_controls.js must reference updateComparisonPosition"
  );
  for (const symbol of [
    "clampComparisonPercent",
    "showComparisonResponse",
    "applyComparisonHighRes",
    "updateComparisonPosition",
    "hideComparisonStage",
  ]) {
    assert.ok(
      previewLayoutJs.includes(symbol),
      `preview_layout.js must reference ${symbol}`
    );
  }
  assert.match(
    appJs,
    /comparisonWrap:\s*document\.getElementById\("comparison-wrap"\)/
  );
  assert.match(
    appJs,
    /comparisonRange:\s*document\.getElementById\("comparison-range"\)/
  );
  assert.match(previewLayoutJs, /--compare-pos/);
  assert.match(
    previewLayoutJs,
    /el\.comparisonWrap\.style\.setProperty\("--compare-pos"/
  );
  assert.match(
    previewLayoutJs,
    /el\.comparisonRange\?\.addEventListener\("input",[\s\S]*?updateComparisonPosition\(el\.comparisonRange\.value\)/
  );
  assert.match(
    previewLayoutJs,
    /function showComparisonResponse\([\s\S]*?res\.after\.pageWidthPt[\s\S]*?comparisonBefore\.src = res\.before\.dataUrl[\s\S]*?comparisonAfter\.src = res\.after\.dataUrl[\s\S]*?comparisonWrap\.hidden = false/
  );
  assert.match(
    previewLayoutJs,
    /function applyComparisonHighRes\([\s\S]*?shouldAcceptHighRes\(bucket, state\.previewRenderBucket\)[\s\S]*?state\.previewRenderBucket = bucket/
  );
  assert.match(
    previewLayoutJs,
    /function updatePreviewZoomControls\(\)[\s\S]*?previewZoomControlsModel\([\s\S]*?btnPreviewHandTool\.disabled = model\.handDisabled/
  );
  assert.match(
    previewLayoutJs,
    /const handActive = !compareMode && \(z\.handTool === true \|\| z\.spaceHeld === true\)/
  );
  assert.match(pageControlsJs, /value === "compare" \|\| value === "after" \? value : "before"/);
  assert.match(
    previewLayoutJs,
    /el\.previewCanvasWrap\?\.addEventListener\("pointerdown",[\s\S]*?state\.previewMode === "compare"\) return;/
  );
  assert.match(
    previewLayoutJs,
    /window\.addEventListener\("keydown",[\s\S]*?if \(state\.previewMode === "compare"\) return;[\s\S]*?spaceHeld: true/
  );
  assert.match(pageControlsJs, /function clearPreview\(\)[\s\S]*?state\.previewComparePos = 50/);
  assert.match(
    queueViewJs,
    /async function selectFile\(path\) \{[\s\S]*?state\.selectedPath !== path\) state\.previewComparePos = 50;/
  );
  assert.match(
    pageControlsJs,
    /function updateSplitOverlay\([\s\S]*?if \(state\.previewMode !== "before" \|\| view\.hidden\)/
  );
  assert.match(
    dewarpOverlayJs,
    /async function refreshDewarpOverlay\([\s\S]*?state\.previewMode === "compare"/
  );
  assert.match(
    appJs,
    /function ensureComparisonPreviewForCleanEdit\(\) \{\s*if \(state\.previewMode === "compare"\) return;\s*state\.previewMode = "compare";[\s\S]*?value="compare"/
  );
  assert.match(
    appJs,
    /onLoadingError: \(\) => \{[\s\S]*?hideComparisonStage\(\)/
  );
  assert.match(appJs, /const onCleanOptionChange = \(\) => \{[\s\S]*?ensureComparisonPreviewForCleanEdit\(\)/);
  assert.match(
    appJs,
    /el\.btnResetClean\?\.addEventListener\("click",[\s\S]*?ensureComparisonPreviewForCleanEdit\(\)/
  );
});

test("preview controller owns comparison cache keys, stale guards, and debounced high-res", () => {
  assert.match(controllerJs, /export function comparisonBaseKeyForState\(/);
  assert.match(controllerJs, /::compare::\$\{outputPageNumber\}/);
  assert.match(controllerJs, /invoke\("render_cleaned_comparison_preview"/);
  assert.match(controllerJs, /onCompareRender/);
  assert.match(controllerJs, /onCompareHighRes/);
  assert.match(
    controllerJs,
    /modeAtRequest === "compare" && compareOutputPage != null[\s\S]*?"compare"/
  );
  assert.match(
    controllerJs,
    /state\.previewMode === modeAtRequest &&[\s\S]*?selectedOutputPageForState\(state, item, pageInfo\) === compareOutputPage/
  );
  assert.match(
    controllerJs,
    /if \(ctx\.effectiveMode === "compare"\)[\s\S]*?scheduleHighResTimer\(token, async \(\) =>/
  );
  assert.match(controllerJs, /function isPreviewCurrent\(token\) \{/);
  assert.match(
    controllerJs,
    /state\.previewContext !== token\.context/
  );
  assert.match(controllerJs, /async function runPreviewRequest\(/);
});

test("Tauri backend registers comparison preview command and DTO", () => {
  assert.match(backendPreviewRs, /struct ComparisonPreviewResponse/);
  assert.match(backendPreviewRs, /rename_all = "camelCase"[\s\S]*?page_number[\s\S]*?before:\s*PreviewResponse[\s\S]*?after:\s*PreviewResponse/);
  assert.match(backendPreviewRs, /fn render_cleaned_comparison_preview_impl\(/);
  assert.match(
    backendPreviewRs,
    /render_cleaned_comparison_page_preview_png/
  );
  assert.match(backendRs, /async fn render_cleaned_comparison_preview\(/);
  assert.match(backendRs, /render_cleaned_comparison_preview,/);
  assert.match(backendRs, /spawn_blocking\(move \|\| \{[\s\S]*?render_cleaned_comparison_preview_impl/);
});
