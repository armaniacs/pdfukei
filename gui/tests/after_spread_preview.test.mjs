import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const pageControlsJs = readFileSync(join(distDir, "page_controls.js"), "utf8");
const previewLayoutJs = readFileSync(join(distDir, "preview_layout.js"), "utf8");
const controllerJs = readFileSync(join(distDir, "preview_controller.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "main.rs"), "utf8");

test("After spread container and card styles exist without breaking zoom DOM contract", () => {
  assert.match(html, /id="after-spread-wrap" class="after-spread-wrap" hidden/);
  assert.match(css, /\.preview-canvas-wrap\.is-after-spread\s*\{/);
  assert.match(css, /\.after-spread-wrap\s*\{[\s\S]*?gap:\s*16px/);
  assert.match(css, /\.after-spread-wrap\.is-column\s*\{[\s\S]*?flex-direction:\s*column/);
  assert.match(css, /\.preview-page-card\s*\{/);
  assert.match(css, /\.preview-page-card\.is-selected\s*\{/);
  assert.match(css, /\.preview-page-card\[data-side="right"\] \.side-label\s*\{/);
});

test("app.js wires multi-card After preview, overlay reparenting, pan guard, and per-page cache", () => {
  assert.match(
    appJs,
    /import \{ createPreviewLayout \} from "\.\/preview_layout\.js"/
  );
  assert.match(
    pageControlsJs,
    /import \{ activeAfterCard \} from "\.\/preview_layout\.js"/
  );
  assert.match(appJs, /const previewLayout = createPreviewLayout\(\{/);
  assert.match(appJs, /const pageControls = createPageControls\(\{/);
  for (const symbol of [
    "attachCleanOverlaysToTarget",
    "cleanPreviewSignatureForPage",
    "showAfterSpreadResponse",
  ]) {
    assert.ok(appJs.includes(symbol), `app.js must reference ${symbol}`);
  }
  for (const symbol of [
    "afterPreviewSlots",
    "attachCleanOverlaysToTarget",
    "activeCleanBoxTargetImg",
  ]) {
    assert.ok(
      pageControlsJs.includes(symbol),
      `page_controls.js must reference ${symbol}`
    );
  }
  for (const symbol of [
    "PREVIEW_SPREAD_GAP_PX",
    "computeSpreadFitScale",
    "computeSpreadLayout",
    "showAfterSpreadResponse",
  ]) {
    assert.ok(
      previewLayoutJs.includes(symbol),
      `preview_layout.js must reference ${symbol}`
    );
  }
  for (const symbol of [
    "render_cleaned_pages_preview",
    "afterSlotBaseKeyForState",
    "cleanPreviewSignatureForState",
  ]) {
    assert.ok(controllerJs.includes(symbol), `preview_controller.js must reference ${symbol}`);
  }
  assert.match(
    controllerJs,
    /pageOverride:\s*payload\.pageOverrides\[String\(outputPageNumber\)\]\s*\?\?\s*null/
  );
  assert.match(
    previewLayoutJs,
    /el\.afterSpreadWrap\?\.addEventListener\("click",[\s\S]*?previewPanMoved[\s\S]*?handTool === true \|\| state\.previewZoom\.spaceHeld === true/
  );
  assert.match(pageControlsJs, /const targetImg = activeCleanBoxTargetImg\(\);/);
  assert.match(pageControlsJs, /if \(!alreadyDisplayed\) previewController\.loadCurrentPagePreview\(\);/);
});

test("Tauri backend registers render_cleaned_pages_preview alongside single-page fallback", () => {
  assert.match(backendRs, /async fn render_cleaned_pages_preview\(/);
  assert.match(backendRs, /render_cleaned_page_preview,/);
  assert.match(backendRs, /render_cleaned_pages_preview,/);
});
