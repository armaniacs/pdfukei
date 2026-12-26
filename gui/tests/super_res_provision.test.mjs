import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for C2: explicit super-resolution model provisioning UI and
// progress-reporting automatic acquisition during preview rendering.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "main.rs"), "utf8");
const backendPreviewRs = readFileSync(join(tauriDir, "preview.rs"), "utf8");

test("sidebar exposes explicit super-resolution model provisioning controls", () => {
  assert.match(html, /id="clean-super-res-note"[\s\S]*?超解像処理は時間がかかります/);
  assert.match(
    html,
    /id="btn-provision-super-res"[^>]*>超解像モデルを取得<\/button>/
  );
  assert.match(
    html,
    /id="super-res-model-status" class="option-status" role="status" aria-live="polite"/
  );
  assert.match(
    html,
    /id="super-res-model-progress" class="inline-progress" max="100" value="0" hidden/
  );
  assert.match(css, /\.super-res-model-row\s*\{/);
  assert.match(css, /\.option-status\.is-error\s*\{[\s\S]*?var\(--err-text\)/);
  assert.match(css, /\.option-status\.is-ready\s*\{[\s\S]*?var\(--ok-text\)/);
  assert.match(css, /\.inline-progress\[hidden\]\s*\{\s*display:\s*none;/);
});

test("app.js wires provisioning button, progress event listener, and Japanese status", () => {
  for (const symbol of [
    "btnProvisionSuperRes",
    "superResModelStatus",
    "superResModelProgress",
    "provisionSuperResModel",
    "applySuperResModelProgressEvent",
    "setSuperResModelStatus",
  ]) {
    assert.ok(appJs.includes(symbol), `app.js must reference ${symbol}`);
  }
  assert.match(
    appJs,
    /btnProvisionSuperRes:\s*document\.getElementById\("btn-provision-super-res"\)/
  );
  assert.match(
    appJs,
    /el\.btnProvisionSuperRes\?\.addEventListener\("click",[\s\S]*?provisionSuperResModel\(\)/
  );
  assert.match(
    appJs,
    /async function provisionSuperResModel\(\)[\s\S]*?await invoke\("provision_super_res_model"[\s\S]*?modelDir:/
  );
  assert.match(appJs, /超解像モデルの準備が完了しました/);
  assert.match(appJs, /超解像モデルを取得できませんでした: \$\{err\}/);
  assert.match(appJs, /\[超解像モデル取得失敗\]/);
  assert.match(
    appJs,
    /listen\("pdfukei:\/\/super-res-model-progress", \(event\) => \{[\s\S]*?applySuperResModelProgressEvent\(event\.payload\)/
  );
  assert.match(
    appJs,
    /function applySuperResModelProgressEvent\(payload\)[\s\S]*?payload\.percent[\s\S]*?payload\.message/
  );
});

test("preview and provisioning commands report super-resolution model progress", () => {
  assert.match(backendRs, /const SUPER_RES_MODEL_PROGRESS_EVENT: &str = "pdfukei:\/\/super-res-model-progress"/);
  assert.match(backendRs, /async fn provision_super_res_model\(\s*app: AppHandle,\s*model_dir: Option<String>/);
  assert.match(backendRs, /provision_super_res_model,/);
  assert.match(backendPreviewRs, /pub\(crate\) struct SuperResModelProgressEvent/);
  assert.match(backendPreviewRs, /fn super_res_model_progress_event\(/);
  assert.match(backendPreviewRs, /fn provision_super_res_model_impl\(/);
  assert.match(backendPreviewRs, /resolve_cached_backend\(model_dir, on_model\)/);
  // Every preview rendering command and provisioning share one progress emitter.
  assert.match(
    backendRs,
    /fn super_res_progress_handler\([\s\S]*?app\.emit\(\s*SUPER_RES_MODEL_PROGRESS_EVENT/
  );
  const handlerUses = (
    backendRs.match(/super_res_progress_handler\(&app\)/g) || []
  ).length;
  assert.ok(
    handlerUses >= 4,
    `expected shared progress handler in 3 preview + provision commands, got ${handlerUses}`
  );
  for (const call of [
    "render_cleaned_page_preview_impl_with_progress",
    "render_cleaned_pages_preview_impl_with_progress",
    "render_cleaned_comparison_preview_impl_with_progress",
  ]) {
    assert.ok(backendRs.includes(call), `command must call ${call}`);
  }
  assert.match(backendPreviewRs, /render_cleaned_pages_preview_png_with_progress/);
  assert.match(backendPreviewRs, /render_cleaned_comparison_page_preview_png_with_progress/);
});
