import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  CLEAN_OPTION_FIELDS,
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_OPTIONS,
  SPLIT_OPTION_FIELDS,
} from "../dist/settings.js";
import { createCleanState, toCleanBackendPayload } from "../dist/clean_controls.js";

// JS <-> Rust option boundary guard (C3): GUI-only settings never leak into
// the core clean schema, and the Tauri DTO field sets match what the frontend
// actually sends (so `deny_unknown_fields` cannot silently break payloads).

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "dto.rs"), "utf8");

// Fixed expected-value snapshot shared with the Rust guard
// (tests/guards/option_bounds_parity.rs). It is not a live SSOT: core
// (`src/clean/mod.rs`) stays the authority, and an intentional core change
// must update the snapshot in the same commit. `cliFlag` strings are out of
// scope (revisit trigger: CLI flag mapping changes).
const optionBoundsSnapshot = JSON.parse(
  readFileSync(
    join(dirname(fileURLToPath(import.meta.url)), "..", "..", "tests", "fixtures", "option_bounds.json"),
    "utf8"
  )
);

function snakeToCamel(name) {
  return name.replace(/_([a-z0-9])/g, (_, ch) => ch.toUpperCase());
}

function rustStructFields(source, structName) {
  const match = source.match(new RegExp(`struct ${structName} \\{([\\s\\S]*?)\\n\\}`));
  assert.ok(match, `missing struct ${structName}`);
  return [...match[1].matchAll(/^\s*(?:pub\(crate\)\s+)?([a-z_][a-z0-9_]*):/gm)].map((m) =>
    snakeToCamel(m[1])
  );
}

test("Rust GuiSplitOptions fields match DEFAULT_OPTIONS and clean excludes GUI preferences", () => {
  const rustFields = rustStructFields(backendRs, "GuiSplitOptions").sort();
  const jsFields = Object.keys(DEFAULT_OPTIONS).sort();
  assert.deepEqual(rustFields, jsFields);
  assert.equal("speculativeBackground" in DEFAULT_CLEAN_OPTIONS, false);
  assert.equal("speculativeBackground" in DEFAULT_OPTIONS.clean, false);
  assert.equal(
    CLEAN_OPTION_FIELDS.some((field) => field.key === "speculativeBackground"),
    false
  );
  assert.doesNotMatch(appJs, /state\.options\.clean\??\.speculativeBackground/);
  assert.match(appJs, /state\.guiPreferences\.speculativeBackground/);
});

test("Rust GuiCleanOptions fields match frontend clean fields plus file override DTO fields", () => {
  const rustFields = rustStructFields(backendRs, "GuiCleanOptions").sort();
  const jsFields = [
    ...CLEAN_OPTION_FIELDS.map((field) => field.key),
    "superResModelDir",
    "rotatePages",
    "pageOverrides",
  ].sort();
  assert.deepEqual(rustFields, jsFields);
  assert.equal(rustFields.includes("speculativeBackground"), false);
  assert.match(backendRs, /#\[serde\(default, rename_all = "camelCase", deny_unknown_fields\)\]\s*(?:pub\(crate\)\s+)?struct GuiCleanOptions/);
});

test("Rust GuiCleanPageOverride and file override fields match backend payload keys", () => {
  const state = createCleanState();
  const path = "/tmp/boundary.pdf";
  state.rotatePages[path] = { 2: 90 };
  state.contentBoxes[path] = { 1: { x0: 0.1, y0: 0.1, x1: 0.9, y1: 0.9 } };
  state.cleanModePages[path] = { 1: "gray" };
  state.noCleanPages[path] = [1];
  state.dewarpModePages[path] = { 1: "auto" };
  state.dewarpMeshes[path] = {
    1: {
      top: [
        [0.25, 0.1],
        [0.75, 0.1],
      ],
      bottom: [
        [0.25, 0.9],
        [0.75, 0.9],
      ],
      depth: 2,
    },
  };
  const payload = toCleanBackendPayload(state, path);
  assert.deepEqual(Object.keys(payload).sort(), ["pageOverrides", "rotatePages"]);
  assert.deepEqual(Object.keys(payload.pageOverrides["1"]).sort(), [
    "contentBox",
    "dewarpMesh",
    "dewarpMode",
    "mode",
    "noClean",
  ]);
  assert.deepEqual(
    Object.keys(payload.pageOverrides["1"].dewarpMesh).sort(),
    ["bottomPts", "depthPerception", "topPts"]
  );

  assert.deepEqual(
    rustStructFields(backendRs, "GuiCleanPageOverride").sort(),
    Object.keys(payload.pageOverrides["1"]).sort()
  );
  assert.deepEqual(
    rustStructFields(backendRs, "GuiCleanFileOverrides").sort(),
    Object.keys(payload).sort()
  );
  assert.deepEqual(rustStructFields(backendRs, "GuiDewarpMesh").sort(), [
    "bottomPts",
    "depthPerception",
    "topPts",
  ]);
  assert.match(
    backendRs,
    /#\[serde\(rename_all = "camelCase", deny_unknown_fields\)\]\s*(?:pub\(crate\)\s+)?struct GuiCleanPageOverride/
  );
  assert.match(
    backendRs,
    /#\[serde\(rename_all = "camelCase", deny_unknown_fields\)\]\s*(?:pub\(crate\)\s+)?struct GuiCleanFileOverrides/
  );
});

test("Numeric clean and split option defaults and bounds match the shared option bounds snapshot", () => {
  const cleanNumericFields = CLEAN_OPTION_FIELDS.filter((field) => field.kind === "number");
  const splitNumericFields = SPLIT_OPTION_FIELDS.filter((field) => field.kind === "number");
  assert.deepEqual(
    [...cleanNumericFields, ...splitNumericFields].map((field) => field.key).sort(),
    Object.keys(optionBoundsSnapshot.fields).sort()
  );
  for (const field of [...cleanNumericFields, ...splitNumericFields]) {
    const expected = optionBoundsSnapshot.fields[field.key];
    assert.ok(expected, `missing snapshot entry for ${field.key}`);
    assert.equal(field.default, expected.default, `default drift for ${field.key}`);
    assert.equal(field.min, expected.min, `min drift for ${field.key}`);
    assert.equal(field.max, expected.max, `max drift for ${field.key}`);
  }
});

test("Split numeric slider bounds in index.html match SPLIT_OPTION_FIELDS", () => {
  // The GUI slider min/max are the snapshot-pinned bounds rendered into the
  // DOM; this keeps the hand-written range attributes from drifting away from
  // the schema (the third place the split bounds used to be hand-written).
  const html = readFileSync(join(distDir, "index.html"), "utf8");
  for (const field of SPLIT_OPTION_FIELDS) {
    if (field.domId) assert.ok(html.includes(`id="${field.domId}"`), field.domId);
    if (field.outputId) assert.ok(html.includes(`id="${field.outputId}"`), field.outputId);
    if (field.rowId) assert.ok(html.includes(`id="${field.rowId}"`), field.rowId);
    if (field.kind !== "number") continue;
    const input = html.match(new RegExp(`<input type="range" id="${field.domId}"[^>]*>`));
    assert.ok(input, `range input for ${field.key}`);
    const min = input[0].match(/ min="([^"]+)"/);
    const max = input[0].match(/ max="([^"]+)"/);
    assert.ok(min && max, `min/max attributes for ${field.key}`);
    assert.equal(Number(min[1]), field.min, `slider min drift for ${field.key}`);
    assert.equal(Number(max[1]), field.max, `slider max drift for ${field.key}`);
  }
});

test("Split option cliFlag strings match the README option table", () => {
  // The README table is pinned to the real clap parser by
  // tests/guards/cli_help_parity.rs, so matching it transitively pins the
  // schema's cliFlag metadata to the actual CLI flags.
  const readme = readFileSync(
    join(dirname(fileURLToPath(import.meta.url)), "..", "..", "README.md"),
    "utf8"
  );
  for (const field of SPLIT_OPTION_FIELDS) {
    // The table writes value-taking flags as `--ratio <FLOAT>`.
    const listed =
      readme.includes(`\`${field.cliFlag}\``) || readme.includes(`\`${field.cliFlag} <`);
    assert.ok(listed, `${field.key}: ${field.cliFlag}`);
  }
});

test("Clean option cliFlag strings match the README option table", () => {
  // The README table is pinned to the real clap parser by
  // tests/guards/cli_help_parity.rs, so matching it transitively pins the
  // schema's cliFlag/cliFalseFlag metadata to the actual CLI flags.
  const readme = readFileSync(
    join(dirname(fileURLToPath(import.meta.url)), "..", "..", "README.md"),
    "utf8"
  );
  for (const field of CLEAN_OPTION_FIELDS) {
    const flag = field.cliFlag ?? field.cliFalseFlag;
    assert.ok(flag, `${field.key}: missing cliFlag/cliFalseFlag`);
    // The table writes value-taking flags as `--ratio <FLOAT>`.
    const listed = readme.includes(`\`${flag}\``) || readme.includes(`\`${flag} <`);
    assert.ok(listed, `${field.key}: ${flag}`);
  }
});

test("DEFAULT_CLEAN_OPTIONS matches the snapshot and DEFAULT_OPTIONS.clean is that same object", () => {
  // DEFAULT_CLEAN_OPTIONS is *derived* in gui/dist/settings.js via
  // Object.fromEntries(CLEAN_OPTION_FIELDS...), so this loop detects a broken
  // derivation (wrong keys or values feeding the defaults map). It is not a
  // second copy of the per-field table check in the test above, which pins
  // CLEAN_OPTION_FIELDS itself. Split snapshot keys are derived the same way
  // into DEFAULT_OPTIONS via SPLIT_OPTION_FIELDS.
  for (const [key, expected] of Object.entries(optionBoundsSnapshot.fields)) {
    if (!CLEAN_OPTION_FIELDS.some((field) => field.key === key)) continue;
    assert.equal(DEFAULT_CLEAN_OPTIONS[key], expected.default, `derived default drift for ${key}`);
  }
  for (const field of SPLIT_OPTION_FIELDS) {
    const expected = optionBoundsSnapshot.fields[field.key];
    if (!expected) continue;
    assert.equal(
      DEFAULT_OPTIONS[field.key],
      expected.default,
      `derived split default drift for ${field.key}`
    );
  }
  // DEFAULT_OPTIONS.clean must be the same object reference as
  // DEFAULT_CLEAN_OPTIONS (settings.js wires `clean: DEFAULT_CLEAN_OPTIONS`),
  // so one reference assert replaces the former per-key loop over
  // DEFAULT_OPTIONS.clean, which re-asserted the very same data. A copied or
  // re-created `clean` object (even with identical values), or a missing
  // `clean` key, all fail here.
  assert.equal(DEFAULT_OPTIONS.clean, DEFAULT_CLEAN_OPTIONS);
});

test("protectFigures.enabledWhen freezes the Layer 2 gate vocabulary minus despeckle", () => {
  // Rust side (`layer2_feature_flags` in src/clean/mod.rs) classifies the
  // document-level Layer 2 gate as whiten || darken_ink ||
  // (enhance_text && enhance_strength > 0) || despeckle || super_res.
  // The protectFigures row enables on that vocabulary minus `despeckle`,
  // written in camelCase. Pinning the exact field set detects accidental
  // additions/drops in settings.js; intentional divergence (like the missing
  // `despeckle`) must update this list in the same commit.
  const protectFigures = CLEAN_OPTION_FIELDS.find((field) => field.key === "protectFigures");
  assert.ok(protectFigures, "missing protectFigures field");
  assert.ok(protectFigures.enabledWhen, "protectFigures must keep an enabledWhen predicate");
  const source = protectFigures.enabledWhen.toString();
  const referenced = [
    ...new Set([...source.matchAll(/\bc\.([A-Za-z][A-Za-z0-9_]*)/g)].map((m) => m[1])),
  ].sort();
  assert.deepEqual(referenced, [
    "darkenInk",
    "enhanceStrength",
    "enhanceText",
    "superRes",
    "whiten",
  ]);
  // Keep the strength pair guarded like Rust's `enhance_strength > 0.0`.
  assert.match(source.replace(/\s+/g, ""), /enhanceText&&c\.enhanceStrength>0/);
});
