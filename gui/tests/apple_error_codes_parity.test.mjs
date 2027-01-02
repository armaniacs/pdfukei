import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { FALLBACK_REASON_MESSAGES, formatFallbackReason } from "../dist/ai_metadata.js";

// Guard: AppleErrorCode (Rust SSOT), apple_bridge.swift (emitter), and
// FALLBACK_REASON_MESSAGES (GUI JS) must stay in strict parity.
//
// Extraction is fail-closed: if declarations in src/ai/apple.rs or
// src/ai/apple_bridge.swift are refactored so the patterns no longer match,
// this test fails instead of silently passing.

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

function readRepoFile(...segments) {
  return readFileSync(join(repoRoot, ...segments), "utf8");
}

function stripLineComments(source) {
  return source
    .split(/\r?\n/)
    .filter((line) => !line.trimStart().startsWith("//"))
    .join("\n");
}

function extractRustAppleErrorCodes(source) {
  const allMatch = source.match(
    /\bpub\(crate\)\s+const\s+ALL\s*:\s*\[Self;\s*(\d+)\]\s*=/
  );
  if (!allMatch) {
    throw new Error(
      "AppleErrorCode::ALL count not found in src/ai/apple.rs; update apple_error_codes_parity guard"
    );
  }
  const declaredCount = Number(allMatch[1]);

  const asStrStart = source.search(
    /\bpub\(crate\)\s+fn\s+as_str\(self\)\s*->\s*&'static\s+str\s*\{/
  );
  if (asStrStart < 0) {
    throw new Error(
      "AppleErrorCode::as_str not found in src/ai/apple.rs; update apple_error_codes_parity guard"
    );
  }
  const tail = source.slice(asStrStart);
  const blockEnd = tail.indexOf("\n    }");
  if (blockEnd < 0) {
    throw new Error(
      "AppleErrorCode::as_str closing brace not found in src/ai/apple.rs; update apple_error_codes_parity guard"
    );
  }
  const body = stripLineComments(tail.slice(0, blockEnd));
  const codes = [...body.matchAll(/=>\s*"([a-z0-9_]+)"/g)].map((m) => m[1]);
  assert.equal(
    codes.length,
    declaredCount,
    `AppleErrorCode::as_str returned ${codes.length} codes but ALL declares ${declaredCount}`
  );
  const unique = new Set(codes);
  assert.equal(
    unique.size,
    codes.length,
    `AppleErrorCode::as_str contains duplicate codes: ${JSON.stringify(codes)}`
  );
  for (const code of codes) {
    assert.ok(code.length > 0, "AppleErrorCode::as_str must not emit empty codes");
  }
  return codes;
}

function extractSwiftEmittedCodes(source) {
  const codeOnly = stripLineComments(source);
  const codes = new Set();

  const labeledMatches = [...codeOnly.matchAll(/\bcode:\s*"([a-z0-9_]+)"/g)];
  if (labeledMatches.length === 0) {
    throw new Error(
      "No `code: \"...\"` literals found in src/ai/apple_bridge.swift; update apple_error_codes_parity guard"
    );
  }
  for (const m of labeledMatches) {
    codes.add(m[1]);
  }

  const availStart = codeOnly.search(/\bfunc\s+availabilityError\b/);
  if (availStart < 0) {
    throw new Error(
      "availabilityError function not found in src/ai/apple_bridge.swift; update apple_error_codes_parity guard"
    );
  }
  const availTail = codeOnly.slice(availStart);
  const availEnd = availTail.indexOf("\n    }");
  if (availEnd < 0) {
    throw new Error(
      "availabilityError closing brace not found in src/ai/apple_bridge.swift; update apple_error_codes_parity guard"
    );
  }
  const availBody = availTail.slice(0, availEnd);
  const tupleMatches = [...availBody.matchAll(/\breturn\s*\(\s*"([a-z0-9_]+)"\s*,/g)];
  if (tupleMatches.length === 0) {
    throw new Error(
      "No availabilityError tuple codes found in src/ai/apple_bridge.swift; update apple_error_codes_parity guard"
    );
  }
  for (const m of tupleMatches) {
    codes.add(m[1]);
  }
  return [...codes].sort();
}

const REQUIRED_SWIFT_CODES = [
  "not_enabled",
  "model_not_ready",
  "device_not_eligible",
  "unavailable",
  "context_exceeded",
  "guardrail",
  "refusal",
  "rate_limited",
  "timeout",
  "unsupported_locale",
  "inference_error",
];

test("GUI FALLBACK_REASON_MESSAGES matches Rust AppleErrorCode 1:1", () => {
  const rustCodes = extractRustAppleErrorCodes(readRepoFile("src", "ai", "apple.rs")).sort();
  const jsCodes = Object.keys(FALLBACK_REASON_MESSAGES).sort();
  assert.deepEqual(
    jsCodes,
    rustCodes,
    "FALLBACK_REASON_MESSAGES keys drifted from src/ai/apple.rs AppleErrorCode"
  );
  for (const code of rustCodes) {
    const msg = FALLBACK_REASON_MESSAGES[code];
    assert.equal(typeof msg, "string", `FALLBACK_REASON_MESSAGES.${code} must be a string`);
    assert.ok(msg.trim().length > 0, `FALLBACK_REASON_MESSAGES.${code} must be non-empty`);
    assert.match(msg, /[\u3040-\u30ff\u4e00-\u9faf]/, `FALLBACK_REASON_MESSAGES.${code} must be Japanese`);
  }
});

test("Swift bridge error codes are a valid subset covering all runtime categories", () => {
  const rustSet = new Set(extractRustAppleErrorCodes(readRepoFile("src", "ai", "apple.rs")));
  const swiftCodes = extractSwiftEmittedCodes(readRepoFile("src", "ai", "apple_bridge.swift"));
  for (const code of swiftCodes) {
    assert.ok(
      rustSet.has(code),
      `src/ai/apple_bridge.swift emits unknown code "${code}" missing from Rust AppleErrorCode`
    );
  }
  for (const required of REQUIRED_SWIFT_CODES) {
    assert.ok(
      swiftCodes.includes(required),
      `src/ai/apple_bridge.swift no longer emits required code "${required}"`
    );
  }
});

test("formatFallbackReason formats every Rust AppleErrorCode for both prefixes", () => {
  const rustCodes = extractRustAppleErrorCodes(readRepoFile("src", "ai", "apple.rs"));
  for (const code of rustCodes) {
    for (const prefix of ["apple_failed", "apple_unavailable"]) {
      const raw = `${prefix}: [${code}] detail`;
      assert.deepEqual(formatFallbackReason(raw), {
        summary: FALLBACK_REASON_MESSAGES[code],
        detail: raw,
      });
    }
  }
});
