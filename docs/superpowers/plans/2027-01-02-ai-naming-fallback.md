# AI Naming & Two-Stage Fallback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate Apple Intelligence 4,096-token context overflows on long Japanese PDFs with pre-flight budgeting, cross-SDK error classification, and progressive retry, while upgrading fallback naming quality, structured Japanese error guidance, and the multi-line filename proposal UI.

**Architecture:** Deterministic Rust preprocessing distills noisy OCR text along line boundaries into a 900-char on-device context alongside compact Apple-specific instructions (<=260 / <=100 chars). The Swift `FoundationModels` bridge checks `availability` upfront, budgets tokens (using macOS 26.4+ `tokenCount` when detected by `build.rs`, or conservative char limits otherwise), classifies errors across macOS 26/27 SDKs, and runs up to 3 progressive retries before returning one of 13 structured error codes. The GUI maps those codes to actionable Japanese guidance with collapsible raw details and displays proposal filenames in a 2-row newline-stripped textarea.

**Tech Stack:** Rust (2024 edition), Swift (`FoundationModels`), Cargo `build.rs`, Zero-build ES Modules (HTML/CSS/JS), Node.js `node:test`, GNU Make.

---

## File Structure

- Create: `src/ai/apple_sdk_flags.rs` - Pure `.swiftinterface` capability detector shared by `build.rs` (`include!`) and `src/ai/apple.rs` (`#[cfg(test)]`).
- Modify: `build.rs` - Detect `PDFUKEI_FM_SDK_26_4` and `PDFUKEI_FM_SDK_27` and pass `-D` flags to `swiftc`.
- Modify: `src/ai/heuristic.rs` - Add `APPLE_MAX_CONTEXT_CHARS`, `sample_apple_context`, `distill_apple_context`, and mid-line period deduplication + cover-part normalization.
- Modify: `src/ai/mod.rs` - Add compact Apple instructions (normal <=260 / minimal <=100 chars) and clean fallback reason formatting without double prefixes.
- Modify: `src/ai/apple_bridge.swift` - Permissive guardrails, pre-flight availability check, line-boundary shrinking, token budgeting, 3-layer cross-SDK error classifier, and 4-attempt retry loop.
- Modify: `src/ai/apple.rs` - `AppleErrorCode` (13 codes), `format_apple_error`, `parse_coded_error`, distilled context & `minimal_instructions` payload.
- Modify: `tests/e2e/e2e_ai_metadata.rs` & `Makefile` - Opt-in real Apple Intelligence regression E2E for a ~3,200-char 8-page Japanese exam PDF.
- Modify: `gui/dist/ai_metadata.js`, `gui/dist/index.html`, `gui/dist/styles.css`, `gui/dist/ocr_ai_controller.js`, `gui/dist/app.js` - `formatFallbackReason`, `normalizeFilenameInput`, collapsible raw details, 2-row filename textarea with `title` sync.
- Modify: `gui/tests/ai_metadata.test.mjs`, `gui/tests/ocr_ai_controller.test.mjs` - Unit/controller tests for all 13 fallback codes, legacy compatibility, newline stripping, and `title` sync.

---

### Task 1: SDK Capability Detection (`src/ai/apple_sdk_flags.rs`, `build.rs`)

**Files:**
- Create: `src/ai/apple_sdk_flags.rs`
- Modify: `build.rs`
- Modify: `src/ai/apple.rs` (add `#[cfg(test)] mod apple_sdk_flags;`)

- [ ] **Step 1: Create `src/ai/apple_sdk_flags.rs` with failing-ready tests**

```rust
//! Detect FoundationModels SDK capabilities from `.swiftinterface` contents.
//! Included by `build.rs` and unit-tested from `src/ai/apple.rs`.

#[allow(dead_code)]
fn detect_foundation_models_flags(swiftinterface: &str) -> Vec<&'static str> {
    let mut flags = Vec::new();
    let has_token_count = swiftinterface.contains("func tokenCount(for ")
        || swiftinterface.contains("tokenCount(for:");
    let has_context_size = swiftinterface.contains("var contextSize");
    if has_token_count && has_context_size {
        flags.push("PDFUKEI_FM_SDK_26_4");
    }
    if swiftinterface.contains("enum LanguageModelError") {
        flags.push("PDFUKEI_FM_SDK_27");
    }
    flags
}
```

Include unit tests covering macOS 26.0, macOS 26.4, macOS 27.0, and partial symbol snippets.

- [ ] **Step 2: Wire `detect_foundation_models_flags` into `build.rs`**
  - Emit `cargo:rerun-if-changed=src/ai/apple_sdk_flags.rs`.
  - Read `*.swiftinterface` under `Versions/A/Modules/FoundationModels.swiftmodule` (fallback `Modules/FoundationModels.swiftmodule`).
  - Pass `"-D", flag` to `swiftc` for each detected flag.

- [ ] **Step 3: Wire `#[cfg(test)] mod apple_sdk_flags;` into `src/ai/apple.rs` and run tests**

Run: `cargo test -p pdfukei ai::apple::apple_sdk_flags::tests`
Expected: PASS (all 4 SDK detection cases).

---

### Task 2: On-Device Context Distillation (`src/ai/heuristic.rs`)

**Files:**
- Modify: `src/ai/heuristic.rs`

- [ ] **Step 1: Add unit tests for `sample_apple_context` and `distill_apple_context`**
  - Verify noise lines (`氏名`, `受験番号`, `問1`, `16`, exam instructions) are dropped while cover title, fiscal year, subject, and tail answer-sheet header remain within `APPLE_MAX_CONTEXT_CHARS` (900).
  - Verify all-noise page falls back to raw non-empty lines.
  - Verify line-boundary truncation does not split a heading mid-word when earlier lines fit.
  - Verify output `.chars().count() <= max_chars`.

- [ ] **Step 2: Run tests to verify RED**

Run: `cargo test -p pdfukei ai::heuristic::tests::apple_context`
Expected: FAIL (missing `APPLE_MAX_CONTEXT_CHARS` / functions).

- [ ] **Step 3: Implement `APPLE_MAX_CONTEXT_CHARS`, `format_distilled_blocks`, `sample_apple_context`, and `distill_apple_context`**
  - Keep `MAX_CONTEXT_CHARS = 1500` and `sample_context` unchanged.
  - Opening/closing 65:35 split for `blocks.len() >= 4` (for `> 5`: `[0, 1, 2]` + `[n-2, n-1]`; for `4..=5`: `[0..n-2]` + `[n-2..]`).
  - Line-boundary append only (truncate only if the very first line of a block exceeds `page_cap`).

- [ ] **Step 4: Run tests to verify GREEN**

Run: `cargo test -p pdfukei ai::heuristic::tests`
Expected: PASS.

---

### Task 3: Compact Apple Instructions (`src/ai/mod.rs`)

**Files:**
- Modify: `src/ai/mod.rs`

- [ ] **Step 1: Add unit test asserting Apple instruction length caps and rules**
  - `build_apple_metadata_instructions().chars().count() <= 260`
  - `build_apple_minimal_instructions().chars().count() <= 100`
  - Both contain naming/anti-hallucination guidance; normal does not dump all 12 categories.

- [ ] **Step 2: Implement `APPLE_INSTRUCTIONS_MAX_CHARS`, `APPLE_MINIMAL_INSTRUCTIONS_MAX_CHARS`, `build_apple_metadata_instructions`, `build_apple_minimal_instructions`**
  - Leave `build_metadata_instructions()` untouched for OpenAI-compatible provider.

- [ ] **Step 3: Run tests**

Run: `cargo test -p pdfukei ai::tests::apple_instructions`
Expected: PASS.

---

### Task 4: Upgrade `src/ai/apple_bridge.swift`

**Files:**
- Modify: `src/ai/apple_bridge.swift`

- [ ] **Step 1: Implement permissive guardrails, pre-flight availability check, and structured `{"code", "error"}` JSON encoding**
- [ ] **Step 2: Implement `shrinkHeadTailLines`, `effectiveContextSize`, `inputTokenBudget`, `conservativeCharLimit`, and `fitContextToBudget`**
- [ ] **Step 3: Keep `var options = GenerationOptions(sampling: .greedy); options.maximumResponseTokens = maxResponseTokens` (never `samplingMode:`)**
- [ ] **Step 4: Implement 3-layer `classifyError` (macOS 27 `LanguageModelError`, macOS 26 `GenerationError`, cross-SDK runtime text matching + token-count extraction)**
- [ ] **Step 5: Implement 4-attempt progressive shrink retry loop (fresh `LanguageModelSession` per attempt; retry only `.contextExceeded`; switch to `minimal_instructions` on retry 2 and `includeSchemaInPrompt: false` on retry 3)**
- [ ] **Step 6: Parse optional `"minimal_instructions"` in `pdfukei_fm_suggest` (fallback to `"instructions"`)**

---

### Task 5: Structured Error Codes & Clean Fallback Prefixes (`src/ai/apple.rs`, `src/ai/mod.rs`)

**Files:**
- Modify: `src/ai/apple.rs`
- Modify: `src/ai/mod.rs`

- [ ] **Step 1: Add unit tests for all 13 `AppleErrorCode` mappings, bridge error JSON parsing, `parse_coded_error`, and clean `suggest_with_fallback` prefixes (no double prefix)**
- [ ] **Step 2: Implement `AppleErrorCode`, `format_apple_error`, `parse_coded_error`, distilled context & `minimal_instructions` payload in `src/ai/apple.rs`**
- [ ] **Step 3: Add `format_apple_fallback_reason` in `src/ai/mod.rs` and update `suggest_with_fallback`**
- [ ] **Step 4: Verify compilation, Apple tests, and guards**

Run: `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 cargo test -p pdfukei ai:: && cargo test -p pdfukei --test guards`
Expected: PASS.

---

### Task 6: Real Apple Intelligence Long Exam Regression E2E (`tests/e2e/e2e_ai_metadata.rs`, `Makefile`)

**Files:**
- Modify: `tests/e2e/e2e_ai_metadata.rs`
- Modify: `Makefile`

- [ ] **Step 1: Add `write_multipage_utf16_pdf` helper (UTF-16BE BOM hex strings) and `e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow`**
- [ ] **Step 2: Add the new test to `e2e-real-apple` in `Makefile`**
- [ ] **Step 3: Commit PBI 01 changes**

```bash
git add build.rs src/ai/apple_sdk_flags.rs src/ai/apple_bridge.swift src/ai/apple.rs src/ai/mod.rs src/ai/heuristic.rs tests/e2e/e2e_ai_metadata.rs Makefile
git commit -m "fix(ai): Apple Intelligence のトークン予算制御・クロスSDK分類・段階縮小リトライを実装する"
```

---

### Task 7: Heuristic Mid-Line Period Deduplication & Cover Normalization (`src/ai/heuristic.rs`)

**Files:**
- Modify: `src/ai/heuristic.rs`

- [ ] **Step 1: Add unit tests for mid-line western fiscal year, parenthesized year, full-width/kanji era, and duplicate cover tokens**
- [ ] **Step 2: Run tests to verify RED**
- [ ] **Step 3: Update `strip_period_from_line` and `extract_cover_parts` with `tidy_cover_part` and normalized deduplication**
- [ ] **Step 4: Run `cargo test -p pdfukei ai::heuristic::tests` to verify GREEN (all existing golden tests intact)**

---

### Task 8: GUI Fallback Messaging & 2-Line Filename Proposal UX

**Files:**
- Modify: `gui/dist/ai_metadata.js`
- Modify: `gui/dist/index.html`
- Modify: `gui/dist/styles.css`
- Modify: `gui/dist/ocr_ai_controller.js`
- Modify: `gui/dist/app.js`
- Modify: `gui/tests/ai_metadata.test.mjs`
- Modify: `gui/tests/ocr_ai_controller.test.mjs`

- [ ] **Step 1: Add JS unit tests for `formatFallbackReason` (all 13 codes, legacy `"fallback"`, empty/null), `normalizeFilenameInput`, collapsible `<details>` rendering, clearing on non-fallback, and `proposalFilename.title` sync**
- [ ] **Step 2: Implement `normalizeFilenameInput` and `formatFallbackReason` in `gui/dist/ai_metadata.js`**
- [ ] **Step 3: Update `gui/dist/index.html`, `gui/dist/styles.css`, `gui/dist/ocr_ai_controller.js`, and `gui/dist/app.js` (keeping legacy stub fallback when sub-elements are absent and using `textContent` only)**
- [ ] **Step 4: Run JS checks**

Run: `node --test gui/tests/*.test.mjs`
Expected: PASS.

- [ ] **Step 5: Commit PBI 02 changes**

```bash
git add src/ai/heuristic.rs gui/dist/ai_metadata.js gui/dist/index.html gui/dist/styles.css gui/dist/ocr_ai_controller.js gui/dist/app.js gui/tests/ai_metadata.test.mjs gui/tests/ocr_ai_controller.test.mjs
git commit -m "fix(ai): フォールバック時の年度重複除去と日本語案内・2行ファイル名入力欄を改善する"
```

---

### Task 9: Final Docs, Full CI & Real Apple Intelligence E2E

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `pbi/2027-01-02-00-backlog-ai-naming-fallback.md`, `pbi/2027-01-02-01-fix-apple-intelligence-token-budget-retry.md`, `pbi/2027-01-02-02-fix-ai-fallback-quality-and-gui-ux.md`

- [ ] **Step 1: Update `CHANGELOG.md` under `## [Unreleased]` -> `### Fixed`**
- [ ] **Step 2: Run `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 make ci`** (must pass completely)
- [ ] **Step 3: Run `make e2e-real-apple`** (verify all 3 tests pass, retrying unsandboxed if XPC daemon requires host access)
- [ ] **Step 4: Update PBI checklists & ledger statuses with verification evidence and commit**

```bash
git add CHANGELOG.md pbi/2027-01-02-00-backlog-ai-naming-fallback.md pbi/2027-01-02-01-fix-apple-intelligence-token-budget-retry.md pbi/2027-01-02-02-fix-ai-fallback-quality-and-gui-ux.md
git commit -m "docs(ai): CHANGELOG と PBI 完了記録を更新する"
```
