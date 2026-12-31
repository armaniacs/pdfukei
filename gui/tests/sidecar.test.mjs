import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  DEFAULT_OCR_SETTINGS,
  buildBatchOcrParams,
  sanitizeAiSettings,
} from "../dist/ai_metadata.js";

// Contract test: OCR structured Markdown/HTML sidecar stays wired across
// index.html <-> app.js <-> ai_metadata.js <-> Tauri backend, defaulting off.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const aiControllerJs = readFileSync(join(distDir, "ocr_ai_controller.js"), "utf8");
const batchRs = readFileSync(join(tauriDir, "batch.rs"), "utf8");
const backendRs = readFileSync(join(tauriDir, "dto.rs"), "utf8");

test("OCR sidecar checkbox exists with Japanese label and defaults off", () => {
  assert.match(html, /id="opt-ocr-sidecar"/);
  assert.match(html, /id="ocr-sidecar-row"/);
  assert.match(html, /OCR結果をMarkdown \/ HTMLでも保存/);
  assert.match(html, /<input type="checkbox" id="opt-ocr-sidecar" \/>/);
  assert.equal(DEFAULT_OCR_SETTINGS.sidecar, false);
});

test("app.js binds the sidecar checkbox and persists it with OCR settings", () => {
  assert.match(appJs, /optOcrSidecar: document\.getElementById\("opt-ocr-sidecar"\)/);
  assert.match(appJs, /ocrSidecarRow: document\.getElementById\("ocr-sidecar-row"\)/);
  assert.match(aiControllerJs, /el\.optOcrSidecar\.checked = ocr\.sidecar === true/);
  assert.match(aiControllerJs, /sidecar: el\.optOcrSidecar\?\.checked === true/);
  assert.match(appJs, /el\.optOcrSidecar\?\.addEventListener\("change", \(\) => \{[\s\S]*?readAiSettingsFromDom\(\);[\s\S]*?persistAiSettings\(\);/);
  assert.match(aiControllerJs, /el\.ocrSidecarRow\.hidden = !ocrOn/);
});

test("sanitize keeps only boolean sidecar values", () => {
  assert.equal(sanitizeAiSettings({ ocr: { sidecar: true } }).ocr.sidecar, true);
  assert.equal(sanitizeAiSettings({ ocr: { sidecar: "yes" } }).ocr.sidecar, false);
  assert.equal(sanitizeAiSettings({ ocr: { sidecar: 1 } }).ocr.sidecar, false);
});

test("buildBatchOcrParams forwards sidecar only when OCR is enabled", () => {
  assert.equal(buildBatchOcrParams({ enabled: false, sidecar: true }), null);
  assert.equal(
    buildBatchOcrParams({ enabled: true, sidecar: true }).sidecar,
    true
  );
});

test("backend accepts sidecar on OCR options and shares core commit path", () => {
  assert.match(backendRs, /struct GuiOcrOptions \{[\s\S]*?sidecar: bool,/);
  assert.match(batchRs, /finalize_output_with_reservation\(/);
  assert.match(batchRs, /gui_sidecar_output_dir\(/);
  assert.match(batchRs, /validate_sidecar_output\(/);
});
