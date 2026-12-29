import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Guard: the first-run OCR engine dialog (#ocr-engine-dialog in
// gui/dist/index.html) must offer exactly the engines that registry()
// (src/ocr/engine.rs) compiles into this build.
//
// The settings dropdown follows registry() dynamically via list_ocr_engines,
// but the dialog radios are hand-written HTML, so a newly added engine that
// silently misses the dialog is caught by no other test. This guard extracts
// both id sets from their sources of truth and fails on any difference.
//
// The extraction is intentionally fail-closed: refactoring the Rust side so
// the patterns below no longer match makes this test fail and forces it to be
// updated together with the change. Runtime code stays untouched.

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const ENGINE_RS_SEGMENTS = ["src", "ocr", "engine.rs"];
// Children of the parent module of src/ocr/engine.rs live next to it
// (this repo's mod.rs layout), so the first `super::` from engine.rs
// resolves inside src/ocr/.
const ENGINE_RS_DIR = ENGINE_RS_SEGMENTS.slice(0, -1);

const DIALOG_ID = "ocr-engine-dialog";
const RADIO_NAME = "ocr-engine-choice";

function readRepoFile(...segments) {
  return readFileSync(join(repoRoot, ...segments), "utf8");
}

/** Returns the content of the first balanced open..close block from `start`. */
function extractBalanced(source, start, open, close) {
  let depth = 0;
  for (let i = start; i < source.length; i++) {
    if (source[i] === open) {
      depth++;
    } else if (source[i] === close) {
      depth--;
      if (depth === 0) return source.slice(start + 1, i);
    }
  }
  throw new Error(`unbalanced "${open}...${close}" block; update this guard`);
}

function extractBracedBody(source, marker) {
  const markerStart = source.indexOf(marker);
  if (markerStart === -1) {
    throw new Error(`marker "${marker}" not found; update this guard`);
  }
  const open = source.indexOf("{", markerStart);
  if (open === -1) {
    throw new Error(`no "{" after "${marker}"; update this guard`);
  }
  return extractBalanced(source, open, "{", "}");
}

/** Registry engine ids, extracted from registry()'s DESCRIPTOR references. */
function registryEngineIds() {
  const engineRs = readRepoFile(...ENGINE_RS_SEGMENTS);
  const fnBody = extractBracedBody(engineRs, "pub fn registry()");
  const vecOpen = fnBody.indexOf("vec![");
  if (vecOpen === -1) {
    throw new Error(
      "registry() no longer builds engines from a vec![...] literal; update this guard"
    );
  }
  const vecBody = extractBalanced(fnBody, vecOpen + "vec!".length, "[", "]");
  const refs = [...vecBody.matchAll(/([A-Za-z_][A-Za-z0-9_:]*)::DESCRIPTOR\b/g)].map(
    (match) => match[1]
  );
  if (refs.length === 0) {
    throw new Error("no ::DESCRIPTOR entries found in registry(); update this guard");
  }
  return refs.map((ref) => descriptorIdForModule(ref));
}

/** Resolves `super::...` / `crate::...` module refs from engine.rs to an id. */
function descriptorIdForModule(moduleRef) {
  let segments;
  if (moduleRef.startsWith("crate::")) {
    segments = [...ENGINE_RS_DIR.slice(0, -1), ...moduleRef.slice("crate::".length).split("::")];
  } else {
    const supers = moduleRef.match(/^(?:super::)+/);
    if (!supers) {
      throw new Error(
        `unsupported DESCRIPTOR module path "${moduleRef}"; update this guard`
      );
    }
    // The first `super` stays in engine.rs's directory; each further
    // `super::` steps one directory up toward the crate root.
    const up = (supers[0].match(/super::/g) ?? []).length - 1;
    let dir = [...ENGINE_RS_DIR];
    for (let i = 0; i < up; i++) dir = dir.slice(0, -1);
    segments = [...dir, ...moduleRef.slice(supers[0].length).split("::")];
  }
  const engineFile = join(...segments) + ".rs";
  return descriptorIdFromFile(engineFile);
}

/** Reads the DESCRIPTOR id from an engine file (literal or `&str` const). */
function descriptorIdFromFile(relativePath) {
  const source = readRepoFile(...relativePath.split("/"));
  const body = extractBracedBody(source, "pub const DESCRIPTOR");
  const idField = body.match(/\bid\s*:\s*(?:"([^"]*)"|([A-Za-z_][A-Za-z0-9_]*))\s*,/);
  if (!idField) {
    throw new Error(`EngineDescriptor id not found in ${relativePath}; update this guard`);
  }
  if (idField[1] !== undefined) return idField[1];
  const constName = idField[2];
  const constDecl = source.match(
    new RegExp(`\\bconst\\s+${constName}\\s*:\\s*&str\\s*=\\s*"([^"]*)"\\s*;`)
  );
  if (!constDecl) {
    throw new Error(
      `string const ${constName} for the DESCRIPTOR id not found in ${relativePath}; update this guard`
    );
  }
  return constDecl[1];
}

/** Radio values of #ocr-engine-dialog, extracted from the HTML markup. */
function firstRunDialogRadioValues() {
  const html = readRepoFile("gui", "dist", "index.html");
  const dialogStart = html.indexOf(`<dialog id="${DIALOG_ID}"`);
  if (dialogStart === -1) {
    throw new Error(`#${DIALOG_ID} not found in gui/dist/index.html; update this guard`);
  }
  const dialogEnd = html.indexOf("</dialog>", dialogStart);
  if (dialogEnd === -1) {
    throw new Error(`#${DIALOG_ID} has no closing </dialog> in gui/dist/index.html`);
  }
  const dialog = html.slice(dialogStart, dialogEnd);
  const values = [];
  for (const tag of dialog.match(/<input\b[^>]*>/g) ?? []) {
    if (!/\btype\s*=\s*"radio"/.test(tag)) continue;
    const name = tag.match(/\bname\s*=\s*"([^"]*)"/)?.[1];
    const value = tag.match(/\bvalue\s*=\s*"([^"]*)"/)?.[1];
    if (name !== RADIO_NAME || value === undefined) {
      throw new Error(
        `unexpected radio in #${DIALOG_ID} (name=${name}, value=${value}); update this guard: ${tag}`
      );
    }
    values.push(value);
  }
  return values;
}

test("first-run OCR engine dialog offers exactly the registry() engines", () => {
  const dialogRadios = firstRunDialogRadioValues();
  const registryIds = registryEngineIds();
  assert.ok(dialogRadios.length > 0, `no radios found in #${DIALOG_ID}`);

  const missingFromDialog = registryIds.filter((id) => !dialogRadios.includes(id));
  const missingFromRegistry = dialogRadios.filter((id) => !registryIds.includes(id));
  assert.deepEqual(
    [...dialogRadios].sort(),
    [...registryIds].sort(),
    `初回OCRダイアログの radio 値集合と registry() の id 集合が一致しません。\n` +
      `dialog radios (gui/dist/index.html #${DIALOG_ID}): [${dialogRadios.join(", ")}]\n` +
      `registry() ids (src/ocr/engine.rs): [${registryIds.join(", ")}]\n` +
      (missingFromDialog.length > 0
        ? `→ gui/dist/index.html の #${DIALOG_ID} に radio を追記してください: ${missingFromDialog.join(", ")}\n`
        : "") +
      (missingFromRegistry.length > 0
        ? `→ gui/dist/index.html の radio が registry() に存在しません: ${missingFromRegistry.join(", ")}\n`
        : "")
  );
});
