import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Source-level guard for the shared helper refactor: settings/AI validation
// and report/AI filename extraction must use the single queue.js helpers.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const sources = Object.fromEntries(
  ["queue.js", "settings.js", "ai_metadata.js", "report.js"].map((name) => [
    name,
    readFileSync(join(distDir, name), "utf8"),
  ])
);

test("settings.js and ai_metadata.js reuse the shared isFiniteInRange", () => {
  for (const name of ["settings.js", "ai_metadata.js"]) {
    const source = sources[name];
    assert.match(
      source,
      /import\s*\{[^}]*\bisFiniteInRange\b[^}]*\}\s*from\s*"\.\/queue\.js"/,
      `${name} must import isFiniteInRange from queue.js`
    );
    assert.doesNotMatch(
      source,
      /function\s+isFiniteInRange\s*\(/,
      `${name} must not redefine isFiniteInRange`
    );
  }
});

test("ai_metadata.js and report.js reuse the shared basename", () => {
  for (const name of ["ai_metadata.js", "report.js"]) {
    const source = sources[name];
    assert.match(
      source,
      /import\s*\{[^}]*\bbasename\b[^}]*\}\s*from\s*"\.\/queue\.js"/,
      `${name} must import basename from queue.js`
    );
  }
  assert.match(sources["ai_metadata.js"], /const name = basename\(trimmed\);/);
  assert.match(sources["report.js"], /const base = basename\(p\);/);
});

test("report.js has no dead escapeRegExp helper or test-only export", () => {
  assert.doesNotMatch(sources["report.js"], /escapeRegExp/);
  assert.doesNotMatch(sources["report.js"], /_testOnlyEscapeForTest/);
});
