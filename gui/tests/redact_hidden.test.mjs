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

test("app.js wires redact-hidden from SPLIT_OPTION_FIELDS and persists it with split options", () => {
  // PBI 2026-12-30-02: the per-element binding moved into the schema-driven
  // split loop; the field's domId lives only in SPLIT_OPTION_FIELDS.
  assert.match(appJs, /for \(const field of SPLIT_OPTION_FIELDS\) \{/);
  assert.match(appJs, /document\.getElementById\(field\.domId\)/);
  assert.match(appJs, /readSplitOptionsFromDom\(\)/);
  assert.match(appJs, /redactHidden: Object\.freeze\(\{ reschedule: true \}\)/);
  assert.doesNotMatch(appJs, /["']opt-redact-hidden["']/);
  assert.match(batchJs, /options: state\.options,/);
  assert.match(batchJs, /invoke\("process_batch", payload\)/);
});

test("Tauri backend accepts redact_hidden and forwards it to core options", () => {
  assert.match(backendRs, /#\[serde\(default\)\]\s+(?:pub\(crate\)\s+)?redact_hidden: bool,/);
  assert.match(backendRs, /self\.redact_hidden,/);
});
