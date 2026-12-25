import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for PBI-07 GUI speculative execution wiring:
// - 10s debounce before invoking schedule_speculative_job when enabled
// - 清書詳細設定 toggle controls speculative background processing
// - cancel_speculative_job on content-setting/page-override changes and file removal
// - cancel_speculative_job_all on queue clear, option disable, and window close
// - output-dir/overwrite changes never cancel/trigger speculative work

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const tauriSrcDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "src");
const backendRs = readFileSync(join(tauriSrcDir, "main.rs"), "utf8");
const previewRs = readFileSync(join(tauriSrcDir, "preview.rs"), "utf8");
const batchRs = readFileSync(join(tauriSrcDir, "batch.rs"), "utf8");

test("app.js debounces speculative scheduling by 10s and honors the option", () => {
  assert.match(appJs, /function scheduleSpeculativeJob\(\)/);
  const fnMatch = appJs.match(/function scheduleSpeculativeJob\(\)[\s\S]*?\n}/);
  assert.ok(fnMatch, "scheduleSpeculativeJob function must exist");
  assert.match(fnMatch[0], /setTimeout\(/);
  assert.match(fnMatch[0], /speculativeBackground === false/);
  assert.match(fnMatch[0], /\},\s*10000\);/);
  assert.match(fnMatch[0], /invoke\("schedule_speculative_job"/);
  assert.match(fnMatch[0], /cleanOverrides:/);
  assert.match(fnMatch[0], /ocr: buildBatchOcrParams/);
  assert.match(
    appJs,
    /optCleanSpeculativeBackground:\s*document\.getElementById\("opt-clean-speculative-background"\)/
  );
  assert.match(
    appJs,
    /el\.optCleanSpeculativeBackground\?\.addEventListener\("change",[\s\S]*?cancelAllSpeculativeJobs\(\)/
  );
  assert.match(
    appJs,
    /function scheduleReinspect\(\) \{[\s\S]*?clearTimeout\(speculativeTimer\)[\s\S]*?cancelSpeculativeJob\(\)/
  );
});

test("app.js cancels speculative jobs on changes, removal, clear, and window close", () => {
  assert.match(appJs, /function cancelSpeculativeJob\(/);
  assert.match(appJs, /invoke\("cancel_speculative_job",\s*\{\s*path\s*\}\)/);
  assert.match(appJs, /function cancelAllSpeculativeJobs\(\)/);
  assert.match(appJs, /invoke\("cancel_speculative_job_all"\)/);
  assert.match(appJs, /window\.addEventListener\("beforeunload"/);
  assert.match(appJs, /function removeFile\(path\) \{[\s\S]*?cancelSpeculativeJob\(path\)/);
  assert.match(appJs, /function scheduleReinspect\(\) \{[\s\S]*?cancelSpeculativeJob\(\)/);
});

test("backend wires Tauri state, join on run, cache-backed After preview, and cancel commands", () => {
  assert.match(backendRs, /struct SpeculativeState/);
  assert.match(backendRs, /SpeculativeManager::new\(\)/);
  assert.match(backendRs, /fn schedule_speculative_job\(/);
  assert.match(backendRs, /fn get_speculative_status\(/);
  assert.match(backendRs, /fn cancel_speculative_job\(/);
  assert.match(backendRs, /fn cancel_speculative_job_all\(/);
  assert.match(batchRs, /speculative\.take_or_join\(&key\)/);
  assert.match(previewRs, /manager\.render_cached_preview\(/);
  assert.match(backendRs, /preview::render_cleaned_pages_preview_impl\(/);
  for (const command of [
    "schedule_speculative_job,",
    "get_speculative_status,",
    "cancel_speculative_job,",
    "cancel_speculative_job_all,",
  ]) {
    assert.ok(backendRs.includes(command), `invoke_handler must register ${command}`);
  }
});

test("dewarp mesh edits redraw at 60fps and only reschedule IPC on pointerup", () => {
  const start = appJs.indexOf('el.dewarpHandles?.addEventListener("pointerdown"');
  assert.ok(start >= 0, "dewarp handle drag handler must exist");
  const end = appJs.indexOf('window.addEventListener("pointerup", onUp);', start);
  assert.ok(end > start, "drag handler must register a pointerup listener");
  const dragBlock = appJs.slice(start, end);
  assert.match(dragBlock, /requestAnimationFrame\(/, "pointermove redraws via rAF");
  assert.match(dragBlock, /drawDewarpOverlay\(/, "pointermove only redraws the SVG grid");
  assert.doesNotMatch(dragBlock, /invoke\(/, "no IPC during pointermove");
  assert.match(dragBlock, /setPageDewarpMesh\(/, "pointerup commits the draft mesh");
  assert.match(dragBlock, /refreshAfterCleanOverride\(\)/, "pointerup reschedules once");
  // Dewarp state flows into the speculative fingerprint payload.
  assert.match(appJs, /cleanOverrides: toCleanBackendPayload\(state\.cleanControls, item\.path\)/);
  assert.match(backendRs, /fn estimate_dewarp_mesh\(/);
  assert.ok(backendRs.includes("estimate_dewarp_mesh,"), "invoke_handler registers estimate_dewarp_mesh");
});
