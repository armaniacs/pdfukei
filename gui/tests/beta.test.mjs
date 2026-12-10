import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test: OCR・AI features are beta, and the GUI must say so visibly.
// Catches accidental removal of the beta badge/note from the sidebar.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const html = readFileSync(join(distDir, "index.html"), "utf8");
const css = readFileSync(join(distDir, "styles.css"), "utf8");

test("OCR・AI section header carries a visible beta badge", () => {
  assert.match(html, /<h2>OCR・AI <span class="beta-badge">ベータ<\/span><\/h2>/);
});

test("beta note explains experimental status in Japanese", () => {
  assert.match(html, /class="beta-note"/);
  assert.match(html, /ベータ版/);
});

test("beta badge style exists in styles.css", () => {
  assert.match(css, /\.beta-badge \{/);
  assert.match(css, /\.beta-note \{/);
});
