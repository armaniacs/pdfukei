import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test: the experimental OCR retypeset control is visible, marked
// experimental, off by default, and wired from GUI settings to the backend.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const settingsJs = readFileSync(join(distDir, "ai_metadata.js"), "utf8");
const backendRs = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src", "main.rs"),
  "utf8"
);

test("GUI exposes off-by-default experimental OCR retypeset checkbox and note", () => {
  assert.match(html, /id="opt-ocr-retypeset"/);
  assert.match(html, /id="ocr-retypeset-row"[^>]*hidden/);
  assert.match(html, /テキストを読みやすいフォントで再描画/);
  assert.match(html, /<span class="beta-badge">実験的<\/span>/);
  assert.match(html, /id="ocr-retypeset-note"[^>]*hidden/);
  assert.match(html, /実験的機能（experimental）/);
  assert.doesNotMatch(html, /id="opt-ocr-retypeset"[^>]*checked/);
});

test("settings persist retypeset as a sanitized boolean default false", () => {
  assert.match(settingsJs, /DEFAULT_OCR_SETTINGS[\s\S]*?retypeset: false/);
  assert.match(settingsJs, /retypeset: src\.retypeset === true/);
  assert.match(settingsJs, /retypeset: ocr\.retypeset === true/);
});

test("app.js binds the experimental control and updates OCR visibility", () => {
  assert.match(appJs, /optOcrRetypeset: document\.getElementById\("opt-ocr-retypeset"\)/);
  assert.match(appJs, /ocrRetypesetRow: document\.getElementById\("ocr-retypeset-row"\)/);
  assert.match(appJs, /ocrRetypesetNote: document\.getElementById\("ocr-retypeset-note"\)/);
  assert.match(appJs, /el\.optOcrRetypeset\.checked = ocr\.retypeset === true/);
  assert.match(appJs, /retypeset: el\.optOcrRetypeset\?\.checked === true/);
  assert.match(appJs, /el\.ocrRetypesetRow\.hidden = !ocrOn/);
});

test("Tauri backend accepts and forwards retypeset in GuiOcrOptions", () => {
  assert.match(backendRs, /struct GuiOcrOptions[\s\S]*?retypeset: bool/);
  assert.match(backendRs, /retypeset: self\.retypeset/);
});
