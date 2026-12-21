import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test (PBI 06): the overwrite safety switch must stay wired
// across index.html <-> app.js <-> Tauri backend, and must never leak
// into persisted settings. Catches id typos (null element crashes app.js
// init) and persistence-scope creep.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(
  dirname(fileURLToPath(import.meta.url)),
  "..",
  "src-tauri",
  "src"
);
const html = readFileSync(join(distDir, "index.html"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
const settingsJs = readFileSync(join(distDir, "settings.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "main.rs"), "utf8");

test("overwrite checkbox exists with Japanese label", () => {
  assert.match(html, /id="opt-overwrite"/);
  assert.match(html, /既存の出力ファイルを上書きする/);
});

test("app.js binds the checkbox and forwards force to process_batch", () => {
  assert.match(appJs, /optOverwrite: document\.getElementById\("opt-overwrite"\)/);
  assert.match(appJs, /state\.allowOverwrite = el\.optOverwrite\.checked/);
  assert.match(batchJs, /force: state\.allowOverwrite === true/);
  assert.match(batchJs, /invoke\("process_batch", payload\)/);
});

test("overwrite switch defaults to refuse and resets with options", () => {
  assert.match(appJs, /allowOverwrite: false,/);
  assert.match(appJs, /state\.allowOverwrite = false;/);
});

test("overwrite switch is never persisted", () => {
  // settings.js knows no overwrite key at all.
  assert.doesNotMatch(settingsJs, /[Oo]verwrite/);
  // state.options literal carries no overwrite key ...
  assert.doesNotMatch(appJs, /options: \{[^}]*[Oo]verwrite/);
  // ... and persistSettings only saves options + outputDir.
  assert.match(appJs, /options: state\.options,\s+outputDir: state\.outputDir,/);
});

test("backend accepts the force parameter process_batch forwards", () => {
  assert.match(backendRs, /async fn process_batch\(/);
  assert.match(backendRs, /force: Option<bool>,/);
});
