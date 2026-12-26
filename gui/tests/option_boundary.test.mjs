import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  CLEAN_OPTION_FIELDS,
  DEFAULT_CLEAN_OPTIONS,
  DEFAULT_OPTIONS,
} from "../dist/settings.js";
import { createCleanState, toCleanBackendPayload } from "../dist/clean_controls.js";

// JS <-> Rust option boundary guard (C3): GUI-only settings never leak into
// the core clean schema, and the Tauri DTO field sets match what the frontend
// actually sends (so `deny_unknown_fields` cannot silently break payloads).

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const backendRs = readFileSync(join(tauriDir, "dto.rs"), "utf8");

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
