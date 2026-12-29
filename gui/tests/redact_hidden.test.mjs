import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test: --redact-hidden must stay wired across index.html <->
// app.js <-> settings.js <-> Tauri backend, default off with a warning/help.
const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
const settingsJs = readFileSync(join(distDir, "settings.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "dto.rs"), "utf8");

test("redact-hidden checkbox exists with warning and is off by default", () => {
  assert.match(html, /id="opt-redact-hidden"/);
  assert.match(html, /<input type="checkbox" id="opt-redact-hidden" \/>/);
  assert.match(html, /外した側の画像データを除去/);
  assert.match(html, /再符号化/);
  assert.match(html, /未対応/);
  assert.match(
    settingsJs,
    /cleanBooleanField\("redactHidden", false, "opt-redact-hidden"/
  );
});

test("app.js binds redact-hidden and persists it with split options", () => {
  assert.match(appJs, /optRedactHidden: document\.getElementById\("opt-redact-hidden"\)/);
  assert.match(appJs, /el\.optRedactHidden\.checked = Boolean\(state\.options\.redactHidden\)/);
  assert.match(
    appJs,
    /el\.optRedactHidden\.addEventListener\("change", \(\) => \{[\s\S]*?state\.options\.redactHidden = el\.optRedactHidden\.checked;[\s\S]*?persistSettings\(\);/
  );
  assert.match(batchJs, /options: state\.options,/);
  assert.match(batchJs, /invoke\("process_batch", payload\)/);
});

test("Tauri backend accepts redact_hidden and forwards it to core options", () => {
  assert.match(backendRs, /#\[serde\(default\)\]\s+(?:pub\(crate\)\s+)?redact_hidden: bool,/);
  assert.match(backendRs, /self\.redact_hidden,/);
});
