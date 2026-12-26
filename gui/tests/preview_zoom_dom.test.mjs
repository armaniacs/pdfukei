import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const previewLayoutJs = readFileSync(join(distDir, "preview_layout.js"), "utf8");
const controllerJs = readFileSync(join(distDir, "preview_controller.js"), "utf8");

test("preview zoom bar is a floating toolbar inside the preview stage", () => {
  const stage = html.match(/<div class="preview-stage" id="preview-stage">([\s\S]*?)<\/div>\s*<\/section>/);
  assert.ok(stage, "preview-stage block must exist");
  const inner = stage[1];
  assert.match(inner, /id="preview-zoom-bar"/);
  for (const id of [
    "btn-preview-zoom-out",
    "btn-preview-actual-size",
    "btn-preview-zoom-in",
    "btn-preview-fit",
    "btn-preview-hand-tool",
  ]) {
    assert.match(inner, new RegExp(`id="${id}"`));
  }
  assert.match(inner, /id="btn-preview-hand-tool"[^>]*aria-pressed="false"/);
  assert.match(css, /\.preview-zoom-bar\s*\{[\s\S]*?position:\s*absolute/);
  assert.match(css, /\.preview-zoom-bar\s*\{[\s\S]*?top:\s*[\d.]+(?:px|rem)/);
  assert.match(css, /\.preview-zoom-bar\s*\{[\s\S]*?right:\s*[\d.]+(?:px|rem)/);
});

test("preview image fills the explicitly sized page box without distortion", () => {
  assert.match(css, /\.preview-scroll\s*\{[\s\S]*?overflow:\s*auto/);
  assert.match(css, /\.preview-stage\s*\{[\s\S]*?overflow:\s*hidden/);
  assert.match(css, /\.preview-canvas-wrap img\s*\{[\s\S]*?width:\s*100%/);
  assert.match(css, /\.preview-canvas-wrap img\s*\{[\s\S]*?height:\s*100%/);
  assert.match(css, /user-select:\s*none/);
});

test("app.js wires pure zoom layout, wheel and hand pan; controller owns high-res caching", () => {
  const importMatch = appJs.match(/from "\.\/preview_view\.js"/);
  assert.ok(importMatch, "app.js must import preview_view.js");
  assert.match(appJs, /from "\.\/preview_layout\.js"/);
  assert.match(appJs, /const previewLayout = createPreviewLayout\(\{/);
  assert.match(appJs, /bindPreviewEvents\(\{ selectedCleanContext \}\);/);
  assert.match(previewLayoutJs, /from "\.\/preview_view\.js"/);
  for (const fn of [
    "computeFitScale",
    "pageCssSize",
    "stepPreviewZoom",
    "setActualSizeZoom",
    "setFitZoom",
    "resolvePreviewPageSize",
    "shiftWheelHorizontalDelta",
    "panScrollOffset",
    "clampComparisonPercent",
    "computeSpreadFitScale",
    "computeSpreadLayout",
  ]) {
    assert.ok(previewLayoutJs.includes(fn), `preview_layout.js must use ${fn}`);
  }
  assert.ok(
    appJs.includes("DEFAULT_PREVIEW_RENDER_WIDTH") ||
      previewLayoutJs.includes("DEFAULT_PREVIEW_RENDER_WIDTH"),
    "preview render bucket default must stay wired"
  );
  assert.match(appJs, /previewZoom:\s*\{/);
  assert.match(appJs, /previewPageSize:\s*\{\s*widthPt: 0,\s*heightPt: 0/);
  assert.match(previewLayoutJs, /pageWidthPt/);
  assert.match(previewLayoutJs, /pageHeightPt/);
  assert.match(previewLayoutJs, /ResizeObserver|window\.addEventListener\("resize"/);
  assert.match(appJs, /from "\.\/preview_controller\.js"/);
  assert.match(controllerJs, /previewResolutionBucket\(/);
  assert.match(controllerJs, /\}\s*,\s*180\)/);
  assert.match(controllerJs, /render_page_preview/);
  assert.match(controllerJs, /render_cleaned_pages_preview/);
  assert.match(previewLayoutJs, /event\.shiftKey/);
  assert.match(previewLayoutJs, /passive:\s*false/);
  assert.match(previewLayoutJs, /event\.key === " "|e\.key === " "/);
  assert.match(previewLayoutJs, /addEventListener\("blur"/);
  assert.match(previewLayoutJs, /panScrollOffset\(/);
});
