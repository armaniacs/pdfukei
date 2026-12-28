import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { BATCH_STAGE, logKindForPageAction } from "../dist/batch_controller.js";

// Rust <-> JS batch stage vocabulary guard: the Rust `BatchStage` enum (via
// `as_str()`) is the source of truth for the IPC stage values, and the JS
// side branches on exactly that set. Adding a Rust variant without teaching
// the JS side fails this guard (and vice versa).

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const batchRs = readFileSync(
  join(repoRoot, "gui", "src-tauri", "src", "batch.rs"),
  "utf8"
);
const batchControllerJs = readFileSync(
  join(repoRoot, "gui", "dist", "batch_controller.js"),
  "utf8"
);

function rustBatchStageValues(source) {
  const impl = source.match(/impl BatchStage \{[\s\S]*?\n\}/);
  assert.ok(impl, "missing `impl BatchStage` in gui/src-tauri/src/batch.rs");
  assert.match(
    impl[0],
    /const fn as_str/,
    "as_str must stay the single wire-value source"
  );
  const pairs = [...impl[0].matchAll(/Self::(\w+)\s*=>\s*"(\w+)"/g)];
  assert.ok(pairs.length > 0, "no as_str() match arms found");
  const variants = pairs.map(([, variant]) => variant);
  assert.equal(
    new Set(variants).size,
    variants.length,
    "duplicate as_str() match arm"
  );
  return pairs.map(([, , value]) => value).sort();
}

test("Rust BatchStage as_str vocabulary matches the JS BATCH_STAGE map", () => {
  assert.deepEqual(rustBatchStageValues(batchRs), Object.values(BATCH_STAGE).sort());
});

test("Rust wire contract keeps stage as &'static str and adds page_actions", () => {
  // ProgressEvent.stage stays a string on the IPC boundary (enum only feeds
  // as_str()); FileProcessResult gains the structured pageActions field.
  assert.match(batchRs, /struct ProgressEvent \{[\s\S]*?stage: &'static str,/);
  assert.match(
    batchRs,
    /struct FileProcessResult \{[\s\S]*?page_actions: Vec<PageAction>,/
  );
  assert.match(
    batchRs,
    /struct PageAction \{[\s\S]*?page_number: usize,[\s\S]*?action: &'static str,[\s\S]*?log_index: usize,/
  );
});

test("JS stage branching goes through the shared vocabulary, not raw literals", () => {
  assert.doesNotMatch(
    batchControllerJs,
    /\.stage\s*===\s*"/,
    "stage comparisons must use the TERMINAL/TICKER sets"
  );
  assert.match(
    batchControllerJs,
    /TERMINAL_STAGES = new Set\(\[BATCH_STAGE\.done, BATCH_STAGE\.error\]\)/
  );
  assert.match(
    batchControllerJs,
    /TICKER_STAGES = new Set\(\[BATCH_STAGE\.ai, BATCH_STAGE\.save\]\)/
  );
  assert.match(batchControllerJs, /TERMINAL_STAGES\.has\(payload\.stage\)/);
  assert.match(batchControllerJs, /TICKER_STAGES\.has\(payload\.stage\)/);
});

test("JS log coloring covers every detector action code from the Rust source", () => {
  // SplitDecision::action_code() vocabulary (src/detector/decision.rs). The
  // mapping is safe-by-default (unknown -> keep), so the guard checks that
  // every known code resolves to a defined kind and spreads stay "split".
  const decisionRs = readFileSync(
    join(repoRoot, "src", "detector", "decision.rs"),
    "utf8"
  );
  const fn = decisionRs.match(
    /pub fn action_code\(&self\) -> &'static str \{[\s\S]*?\n    \}/
  );
  assert.ok(fn, "missing action_code in src/detector/decision.rs");
  const codes = [...fn[0].matchAll(/Self::\w+\(_\) => "(\w+)"/g)].map(
    (m) => m[1]
  );
  assert.ok(codes.length > 0, "no action_code match arms found");
  for (const code of codes) {
    assert.ok(
      logKindForPageAction(code) === "split" || logKindForPageAction(code) === "keep",
      `action code ${code} must map to a defined log kind`
    );
  }
  assert.equal(logKindForPageAction("split"), "split");
  assert.equal(logKindForPageAction("split_tb"), "split");
  for (const code of ["keep", "left", "right", "drop", "top", "bottom"]) {
    assert.equal(logKindForPageAction(code), "keep");
  }
});
