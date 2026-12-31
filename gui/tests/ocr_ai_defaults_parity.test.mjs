import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { DEFAULT_AI_SETTINGS, DEFAULT_OCR_SETTINGS } from "../dist/ai_metadata.js";

// Guard: the GUI JS defaults for OCR/AI must stay in parity with the core
// Rust constants (the SSOT). JS cannot import Rust constants at runtime, so
// `gui/dist/ai_metadata.js` keeps the JS-side copy; this test extracts the
// Rust definitions from their source files and fails on any drift.
//
// Extraction is fail-closed: if the Rust declarations are refactored so the
// patterns below no longer match, this test fails instead of silently
// skipping and forces the guard to be updated together with the change.

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

function readRepoFile(...segments) {
  return readFileSync(join(repoRoot, ...segments), "utf8");
}

/**
 * Extracts the literal value of `pub const NAME: TYPE = VALUE;` from `source`.
 * Fails on missing, duplicated, or non-literal declarations.
 */
function extractRustConst(source, constName, { file, type, kind }) {
  const pattern = new RegExp(
    `\\bpub\\s+const\\s+${constName}\\s*:\\s*([^=;]+?)\\s*=\\s*([^;]+);`,
    "g"
  );
  const matches = [...source.matchAll(pattern)];
  if (matches.length === 0) {
    throw new Error(
      `Rust const ${constName} not found in ${file}; update ocr_ai_defaults_parity guard`
    );
  }
  if (matches.length > 1) {
    throw new Error(
      `Rust const ${constName} defined ${matches.length} times in ${file}; update ocr_ai_defaults_parity guard`
    );
  }
  const declaredType = matches[0][1].trim();
  if (declaredType !== type) {
    throw new Error(
      `Rust const ${constName} in ${file} has type "${declaredType}" (expected "${type}"); update ocr_ai_defaults_parity guard`
    );
  }
  const rawValue = matches[0][2].trim();
  if (kind === "string") {
    const literal = rawValue.match(/^"([^"]*)"$/);
    if (!literal) {
      throw new Error(
        `Rust const ${constName} in ${file} is not a plain string literal (got "${rawValue}"); update ocr_ai_defaults_parity guard`
      );
    }
    return literal[1];
  }
  const literal = rawValue.match(/^(\d+(?:\.\d+)?)$/);
  if (!literal) {
    throw new Error(
      `Rust const ${constName} in ${file} is not a plain numeric literal (got "${rawValue}"); update ocr_ai_defaults_parity guard`
    );
  }
  return Number(literal[1]);
}

function rustDefaults() {
  const engineRs = readRepoFile("src", "ocr", "engine.rs");
  const ocrModRs = readRepoFile("src", "ocr", "mod.rs");
  const openaiRs = readRepoFile("src", "ai", "openai_compat.rs");
  return {
    DEFAULT_ENGINE_ID: extractRustConst(engineRs, "DEFAULT_ENGINE_ID", {
      file: "src/ocr/engine.rs",
      type: "&str",
      kind: "string",
    }),
    DEFAULT_OCR_MIN_SCORE: extractRustConst(ocrModRs, "DEFAULT_OCR_MIN_SCORE", {
      file: "src/ocr/mod.rs",
      type: "f64",
      kind: "number",
    }),
    DEFAULT_API_KEY_ENV: extractRustConst(openaiRs, "DEFAULT_API_KEY_ENV", {
      file: "src/ai/openai_compat.rs",
      type: "&str",
      kind: "string",
    }),
    DEFAULT_TIMEOUT_SECS: extractRustConst(openaiRs, "DEFAULT_TIMEOUT_SECS", {
      file: "src/ai/openai_compat.rs",
      type: "u64",
      kind: "number",
    }),
  };
}

test("GUI OCR defaults match the core Rust constants", () => {
  const rust = rustDefaults();
  assert.equal(
    DEFAULT_OCR_SETTINGS.engine,
    rust.DEFAULT_ENGINE_ID,
    `DEFAULT_OCR_SETTINGS.engine drifted from src/ocr/engine.rs DEFAULT_ENGINE_ID`
  );
  assert.equal(
    DEFAULT_OCR_SETTINGS.minScore,
    rust.DEFAULT_OCR_MIN_SCORE,
    `DEFAULT_OCR_SETTINGS.minScore drifted from src/ocr/mod.rs DEFAULT_OCR_MIN_SCORE`
  );
});

test("GUI AI defaults match the core Rust constants", () => {
  const rust = rustDefaults();
  assert.equal(
    DEFAULT_AI_SETTINGS.keyEnv,
    rust.DEFAULT_API_KEY_ENV,
    `DEFAULT_AI_SETTINGS.keyEnv drifted from src/ai/openai_compat.rs DEFAULT_API_KEY_ENV`
  );
  assert.equal(
    DEFAULT_AI_SETTINGS.timeoutSecs,
    rust.DEFAULT_TIMEOUT_SECS,
    `DEFAULT_AI_SETTINGS.timeoutSecs drifted from src/ai/openai_compat.rs DEFAULT_TIMEOUT_SECS`
  );
});

test("OCR/AI controller fallback reuses DEFAULT_AI_SETTINGS.keyEnv without re-hardcoding", () => {
  const controllerJs = readRepoFile("gui", "dist", "ocr_ai_controller.js");
  const rust = rustDefaults();
  assert.ok(
    !controllerJs.includes(`"${rust.DEFAULT_API_KEY_ENV}"`) &&
      !controllerJs.includes(`'${rust.DEFAULT_API_KEY_ENV}'`),
    "gui/dist/ocr_ai_controller.js must not re-hardcode the API key env default; use DEFAULT_AI_SETTINGS.keyEnv"
  );
  assert.match(
    controllerJs,
    /\bDEFAULT_AI_SETTINGS\.keyEnv\b/,
    "gui/dist/ocr_ai_controller.js must fall back to DEFAULT_AI_SETTINGS.keyEnv"
  );
});
