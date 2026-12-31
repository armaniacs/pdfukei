import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  PAGE_ACTION_CODES,
  PAGE_ACTION_META,
} from "../dist/page_actions.js";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const decisionRs = readFileSync(join(repoRoot, "src", "detector", "decision.rs"), "utf8");

function parseRustMetaArms() {
  const fnStart = decisionRs.indexOf("pub fn meta(&self) -> DecisionMeta {");
  assert.ok(fnStart >= 0, "SplitDecision::meta() must exist in src/detector/decision.rs");
  const fnEnd = decisionRs.indexOf("\n    /// Machine-readable action code", fnStart);
  assert.ok(fnEnd > fnStart, "could not delimit the meta() table");
  const tableSource = decisionRs.slice(fnStart, fnEnd);

  const arms = [...tableSource.matchAll(/DecisionMeta \{([\s\S]*?)\n\s*\}/g)].map(
    (match) => match[1]
  );
  assert.ok(arms.length > 0, "meta() must contain DecisionMeta arms");

  const codes = new Set();
  const reasonCodes = new Map();
  const manualReasons = {};
  for (const body of arms) {
    const actionCode = body.match(/action_code:\s*"([^"]+)"/);
    assert.ok(actionCode, "every meta arm must define action_code");
    codes.add(actionCode[1]);

    const reasonCode = body.match(/reason_code:\s*"([^"]+)"/);
    assert.ok(reasonCode, "every meta arm must define reason_code");
    const reasonText = body.match(/reason_text:\s*"([^"]+)"(?:\.to_string\(\))?/);
    if (reasonText) {
      reasonCodes.set(actionCode[1], reasonCode[1]);
      if (reasonCode[1].endsWith("_manual")) {
        manualReasons[actionCode[1]] = reasonText[1];
      }
    }
  }
  return { arms, codes, reasonCodes, manualReasons };
}

test("Rust meta() and JS page_actions.js expose the identical action code set", () => {
  const { codes } = parseRustMetaArms();
  const jsCodes = Object.keys(PAGE_ACTION_META);
  assert.deepEqual([...jsCodes].sort(), [...PAGE_ACTION_CODES].sort());
  assert.deepEqual([...codes].sort(), [...PAGE_ACTION_CODES].sort());
});

test("Rust ManualOverride reason_text matches JS manual override reasons for all 8 actions", () => {
  const { arms, manualReasons } = parseRustMetaArms();
  // 8 decisions x 3 reasons = 24 exhaustive meta arms.
  assert.equal(arms.length, 24);

  const jsManualReasons = Object.fromEntries(
    PAGE_ACTION_CODES.filter((action) => PAGE_ACTION_META[action].manualOverride).map(
      (action) => [action, PAGE_ACTION_META[action].manualReason]
    )
  );
  assert.equal(Object.keys(manualReasons).length, 8);
  assert.equal(Object.keys(jsManualReasons).length, 8);
  assert.deepEqual(manualReasons, jsManualReasons);
});
