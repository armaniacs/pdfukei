import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { BATCH_STAGE, logKindForPageAction } from "../dist/batch_controller.js";

// Rust <-> JS batch stage vocabulary guard: the Rust `BatchStage` enum (via
// `as_str()`) is the source of truth for the IPC stage values, and the JS
// side branches on exactly that set. The guard is structural on purpose:
// - extractions read the as_str() function BODY with Rust comments stripped,
//   so a doc comment can never fake or duplicate a match arm;
// - every `enum BatchStage` variant must have its own explicit literal arm
//   (a `_ =>` wildcard hiding a new variant fails the guard);
// - every BATCH_STAGE value must be recorded once as terminal / ticker /
//   inFlight, and the dist TERMINAL/TICKER sets must match that record;
// - every detector action code must have a recorded log kind, and unknown
//   codes must stay safe-by-default ("keep").
// Adding a Rust variant, a stage value, or an action code without teaching
// the JS side fails this guard (and vice versa); harmless changes (doc
// comments, Set element order or line wrapping) do not.

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const batchRs = readFileSync(
  join(repoRoot, "gui", "src-tauri", "src", "batch.rs"),
  "utf8"
);
const batchControllerJs = readFileSync(
  join(repoRoot, "gui", "dist", "batch_controller.js"),
  "utf8"
);
const decisionRs = readFileSync(
  join(repoRoot, "src", "detector", "decision.rs"),
  "utf8"
);

/**
 * Remove Rust line (`//`, `///`) and block comment spans while keeping
 * string/char literal contents and the line structure intact, so a comment
 * can never inject a fake `Self::X => "y"` arm into the extractions below
 * (and a wire value inside a string literal is never mangled).
 */
function stripRustComments(source) {
  let out = "";
  let i = 0;
  while (i < source.length) {
    const c = source[i];
    const d = source[i + 1];
    if (c === "/" && d === "/") {
      while (i < source.length && source[i] !== "\n") i += 1;
      continue; // the newline itself is emitted on the next iteration
    }
    if (c === "/" && d === "*") {
      i += 2;
      while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) {
        if (source[i] === "\n") out += "\n";
        i += 1;
      }
      i += 2; // skip the closing `*/`
      out += " ";
      continue;
    }
    if (c === '"') {
      out += c;
      i += 1;
      while (i < source.length) {
        if (source[i] === "\\") {
          out += source.slice(i, i + 2);
          i += 2;
          continue;
        }
        out += source[i];
        const isClose = source[i] === '"';
        i += 1;
        if (isClose) break;
      }
      continue;
    }
    if (c === "'") {
      // A char literal ('x', '\n') closes within the next two characters; a
      // lifetime (`&'static str`) does not and is emitted as plain code.
      const isCharLiteral = d === "\\" || source[i + 2] === "'";
      if (isCharLiteral) {
        out += c;
        i += 1;
        while (i < source.length) {
          out += source[i];
          const isClose = source[i] === "'";
          i += 1;
          if (isClose) break;
        }
        continue;
      }
      out += c;
      i += 1;
      continue;
    }
    out += c;
    i += 1;
  }
  return out;
}

/**
 * Extract ONLY the body of `const fn as_str` (the single wire-value source).
 * The lazy `\n    \}` terminator matches the fn's own 4-space-indented close;
 * inner match-arm closes are 8-space indented. Extraction failure is loud
 * (assert) so a formatting change fails the guard instead of skipping it.
 */
function rustAsStrBody(source) {
  const fn = stripRustComments(source).match(
    /const fn as_str\([^)]*\)[^{]*\{([\s\S]*?)\n    \}/
  );
  assert.ok(fn, "missing `const fn as_str` in gui/src-tauri/src/batch.rs");
  const body = fn[1];
  assert.match(
    body,
    /Self::\w+\s*=>/,
    "as_str() body extraction came up empty; adjust the extraction, never weaken it"
  );
  return body;
}

/** Extract the `enum BatchStage` variant names from the declaration body. */
function rustBatchStageVariants(source) {
  const decl = stripRustComments(source).match(/enum BatchStage \{([\s\S]*?)\n\}/);
  assert.ok(decl, "missing `enum BatchStage` in gui/src-tauri/src/batch.rs");
  const variants = [...decl[1].matchAll(/^\s*([A-Z]\w+)\s*(?:\([^)]*\))?\s*,?\s*$/gm)].map(
    (m) => m[1]
  );
  assert.ok(
    variants.length > 0,
    "no BatchStage variants found; adjust the extraction, never weaken it"
  );
  assert.equal(
    new Set(variants).size,
    variants.length,
    "duplicate BatchStage variant declaration"
  );
  return variants;
}

/**
 * Extract every `Self::X => "y"` arm of a match body and prove the extraction
 * is complete: every `Self::` reference in the body must be consumed by a
 * captured arm, so an or-pattern or guard (which the arm regex cannot read)
 * fails the guard instead of silently dropping a code.
 */
function rustMatchArms(body, label) {
  const arms = [...body.matchAll(/Self::(\w+)\s*(?:\([^)]*\))?\s*=>\s*"(\w+)"/g)];
  assert.ok(arms.length > 0, `no ${label} match arms found`);
  const references = body.match(/Self::\w+/g) ?? [];
  assert.equal(
    references.length,
    arms.length,
    `${label} has Self:: references not captured as literal arms (or-pattern or guard?); extraction must stay complete, never weakened`
  );
  return arms;
}

test("Rust BatchStage as_str vocabulary matches the JS BATCH_STAGE map", () => {
  const body = rustAsStrBody(batchRs);
  const arms = rustMatchArms(body, "as_str()");
  const wireValues = arms.map(([, , value]) => value).sort();
  assert.deepEqual(wireValues, Object.values(BATCH_STAGE).sort());
});

test("every BatchStage variant has its own explicit as_str arm (no wildcard fallback)", () => {
  const variants = rustBatchStageVariants(batchRs);
  const body = rustAsStrBody(batchRs);
  assert.doesNotMatch(
    body,
    /_\s*=>/,
    "as_str() must not hide variants behind a `_ =>` wildcard arm; give every variant an explicit literal arm so a new variant fails this guard until it gets a wire value"
  );
  const arms = rustMatchArms(body, "as_str()").map(([, variant]) => variant);
  assert.deepEqual(
    arms.slice().sort(),
    variants.slice().sort(),
    "as_str() arms and enum BatchStage variants must correspond one-to-one; a variant without an explicit arm has an undefined wire value"
  );
});

test("Rust wire contract carries the structured pageActions the JS log coloring needs", () => {
  // ProgressEvent.stage's Rust FIELD TYPE is deliberately not pinned: the
  // wire contract is the string VALUE (pinned one-to-one by the as_str
  // parity test above), and `&'static str` vs `String` serialize
  // identically, so a wire-neutral Rust refactor must not fail this guard.
  // What the JS side structurally depends on is the structured pageActions
  // field: losing it would silently drop the GUI back to legacy substring
  // coloring, so those fields stay pinned.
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
  assert.match(batchControllerJs, /TERMINAL_STAGES\.has\(payload\.stage\)/);
  assert.match(batchControllerJs, /TICKER_STAGES\.has\(payload\.stage\)/);
});

// The classification of every stage value on the JS side, recorded here as
// the single place where "what does each stage do to the progress UI" is
// decided. A new BATCH_STAGE value must be classified here AND taught to
// gui/dist/batch_controller.js (TERMINAL_STAGES / TICKER_STAGES); a missing
// record fails the guard before progress computation can go off the rails.
const STAGE_CLASSIFICATION = {
  processing: "inFlight",
  ocr: "inFlight",
  model: "inFlight",
  ai: "ticker",
  save: "ticker",
  done: "terminal",
  error: "terminal",
};

/**
 * Resolve a stage Set literal from the dist source into wire values. Elements
 * must be `BATCH_STAGE.<key>` members (never raw literals), but element
 * order, line wrapping, and trailing commas are free — the guard compares
 * resolved sets, not the expression's exact text.
 */
function parseStageSet(source, constName) {
  const decl = source.match(
    new RegExp(`${constName}\\s*=\\s*new Set\\(\\[([^\\]]*)\\]\\)`)
  );
  assert.ok(
    decl,
    `missing \`${constName} = new Set([...])\` in gui/dist/batch_controller.js; keep the stage sets declared as Set literals of BATCH_STAGE members so the guard can resolve them`
  );
  const elements = decl[1]
    .split(",")
    .map((element) => element.trim())
    .filter(Boolean);
  assert.ok(elements.length > 0, `\`${constName}\` Set literal has no elements`);
  return elements.map((element) => {
    const member = element.match(/^BATCH_STAGE\.(\w+)$/);
    assert.ok(
      member,
      `\`${constName}\` must be built from BATCH_STAGE members (got \`${element}\`)`
    );
    const key = member[1];
    assert.ok(
      key in BATCH_STAGE,
      `\`${constName}\` references BATCH_STAGE.${key}, which does not exist`
    );
    return BATCH_STAGE[key];
  });
}

test("every BATCH_STAGE value has a recorded terminal/ticker/inFlight classification", () => {
  assert.deepEqual(
    Object.values(BATCH_STAGE).sort(),
    Object.keys(STAGE_CLASSIFICATION).sort(),
    "a BATCH_STAGE value is missing from (or extra in) STAGE_CLASSIFICATION in batch_stage_boundary.test.mjs; classify every stage value exactly once — terminal (file finished), ticker (elapsed-time ticker), or inFlight (plain progress)"
  );
});

test("dist TERMINAL/TICKER stage sets cover every BATCH_STAGE value exactly as classified", () => {
  const terminal = new Set(parseStageSet(batchControllerJs, "TERMINAL_STAGES"));
  const ticker = new Set(parseStageSet(batchControllerJs, "TICKER_STAGES"));
  const actual = {};
  for (const value of Object.values(BATCH_STAGE)) {
    const inTerminal = terminal.has(value);
    const inTicker = ticker.has(value);
    assert.ok(
      !(inTerminal && inTicker),
      `stage "${value}" is in both TERMINAL_STAGES and TICKER_STAGES`
    );
    actual[value] = inTerminal ? "terminal" : inTicker ? "ticker" : "inFlight";
  }
  assert.deepEqual(
    actual,
    STAGE_CLASSIFICATION,
    "the dist TERMINAL/TICKER sets must match the recorded STAGE_CLASSIFICATION; reclassify the stage (in both places) or fix the dist set"
  );
});

// The expected log kind for every detector action code
// (`SplitDecision::action_code()` in src/detector/decision.rs). This table is
// the single record of "which action colors the log line how": a new code
// must be added here with an explicit decision (spreads color "split",
// everything else "keep"), and the safe-by-default fallback must stay "keep".
const EXPECTED_LOG_KINDS = {
  split: "split",
  split_tb: "split",
  keep: "keep",
  left: "keep",
  right: "keep",
  drop: "keep",
  top: "keep",
  bottom: "keep",
};

/**
 * Extract every action code from `SplitDecision::action_code()`. The variant
 * coverage itself is enforced by the Rust compiler (the match has no
 * wildcard arm — the check below keeps it that way), so extracting the arms
 * textually is complete.
 */
function rustActionCodes(source) {
  const fn = stripRustComments(source).match(
    /pub fn meta\(&self\) -> DecisionMeta \{([\s\S]*?)\n    \}/
  );
  assert.ok(fn, "missing meta() in src/detector/decision.rs");
  assert.doesNotMatch(
    fn[1],
    /_\s*=>/,
    "meta() must not use a `_ =>` wildcard arm; Rust exhaustiveness then guarantees every SplitDecision variant has an explicit code"
  );
  const codes = [
    ...fn[1].matchAll(/action_code:\s*"(\w+)"/g),
  ].map((match) => match[1]);
  assert.ok(codes.length > 0, "no action_code fields found in meta()");
  return codes;
}

test("JS log coloring covers every detector action code from the Rust source", () => {
  for (const code of rustActionCodes(decisionRs)) {
    assert.ok(
      code in EXPECTED_LOG_KINDS,
      `unknown action code "${code}" from src/detector/decision.rs — add it to EXPECTED_LOG_KINDS in batch_stage_boundary.test.mjs and decide its log kind (spreads color "split", everything else "keep")`
    );
    assert.equal(
      logKindForPageAction(code),
      EXPECTED_LOG_KINDS[code],
      `action code "${code}" must map to the recorded log kind "${EXPECTED_LOG_KINDS[code]}"`
    );
  }
  // Safe-by-default: an unknown code must fall through to "keep" so a future
  // action can never crash the log pipeline or mis-color as a split.
  assert.equal(logKindForPageAction("__unknown_action__"), "keep");
});
