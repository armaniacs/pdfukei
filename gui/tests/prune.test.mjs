import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test: the "physically remove dropped pages" option must stay wired
// across index.html <-> app.js <-> settings.js <-> Tauri backend, and default off.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const batchJs = readFileSync(join(distDir, "batch_controller.js"), "utf8");
const settingsJs = readFileSync(join(distDir, "settings.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "dto.rs"), "utf8");

test("prune checkbox exists with Japanese label and is off by default", () => {
  assert.match(html, /id="opt-prune-dropped-pages"/);
  assert.match(html, /削除対象のページを出力PDFから完全に削除/);
  assert.match(html, /<input type="checkbox" id="opt-prune-dropped-pages" \/>/);
  assert.match(
    settingsJs,
    /cleanBooleanField\("pruneDroppedPages", false, "opt-prune-dropped-pages"/
  );
});

test("app.js wires the prune checkbox from SPLIT_OPTION_FIELDS and persists it with split options", () => {
  // PBI 2026-12-30-02: the per-element binding moved into the schema-driven
  // split loop; the field's domId lives only in SPLIT_OPTION_FIELDS.
  assert.match(appJs, /for \(const field of SPLIT_OPTION_FIELDS\) \{/);
  assert.match(appJs, /document\.getElementById\(field\.domId\)/);
  assert.match(appJs, /readSplitOptionsFromDom\(\)/);
  assert.match(appJs, /pruneDroppedPages: Object\.freeze\(\{ reschedule: true \}\)/);
  assert.doesNotMatch(appJs, /["']opt-prune-dropped-pages["']/);
  assert.match(batchJs, /options: state\.options,/);
  assert.match(batchJs, /invoke\("process_batch", payload\)/);
});

test("settings.js sanitizes pruneDroppedPages as a boolean", () => {
  assert.match(
    settingsJs,
    /cleanBooleanField\("pruneDroppedPages", false, "opt-prune-dropped-pages"/
  );
  // The schema's shared boolean sanitize: non-boolean values fall back to the
  // field default instead of being coerced.
  assert.match(settingsJs, /typeof value === "boolean" \? value : field\.default/);
});

test("Tauri backend accepts prune_dropped_pages and forwards it to core options", () => {
  assert.match(backendRs, /#\[serde\(default\)\]\s+(?:pub\(crate\)\s+)?prune_dropped_pages: bool,/);
  assert.match(backendRs, /self\.prune_dropped_pages,/);
});
