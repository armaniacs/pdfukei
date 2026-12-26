import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for the app.js workflow-module extraction:
// report dialog, dewarp overlay/editor, and preview layout/response workflows
// must live in zero-build ES modules and be wired from app.js.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const moduleNames = ["report_dialog.js", "dewarp_overlay.js", "preview_layout.js"];
const moduleSources = Object.fromEntries(
  moduleNames.map((name) => [name, readFileSync(join(distDir, name), "utf8")])
);

test("app.js delegates the three extracted workflows to module factories", () => {
  assert.match(appJs, /from "\.\/report_dialog\.js"/);
  assert.match(appJs, /from "\.\/dewarp_overlay\.js"/);
  assert.match(appJs, /from "\.\/preview_layout\.js"/);
  assert.match(appJs, /const reportDialogController = createReportDialog\(\{/);
  assert.match(appJs, /const previewLayout = createPreviewLayout\(\{/);
  assert.match(appJs, /const dewarpOverlay = createDewarpOverlay\(\{/);
  assert.match(appJs, /bindPreviewEvents\(\{ selectedCleanContext \}\);/);
  assert.match(
    appJs,
    /bindDewarpDragEvents\(\{ selectedCleanContext, refreshAfterCleanOverride \}\)/
  );
  assert.match(appJs, /wireEvents\(\);/);
  assert.match(appJs, /function wireEvents\(\) \{/);
});

test("app.js no longer defines extracted workflow bodies", () => {
  for (const forbidden of [
    /\bfunction collectReportVerdict\s*\(/,
    /\bfunction buildReportBody\s*\(/,
    /\bfunction openReportDialog\s*\(/,
    /\basync function submitReport\s*\(/,
    /\basync function copyReportToClipboard\s*\(/,
    /\bfunction dewarpHalfFor\s*\(/,
    /\bfunction dewarpEstimateKey\s*\(/,
    /\bfunction displayedDewarpMesh\s*\(/,
    /\bfunction drawDewarpOverlay\s*\(/,
    /\basync function refreshDewarpOverlay\s*\(/,
    /\bfunction applyPreviewLayout\s*\(/,
    /\bfunction updatePreviewZoomControls\s*\(/,
    /\bfunction finishPreviewPan\s*\(/,
    /\bfunction showPreviewResponse\s*\(/,
    /\bfunction showAfterSpreadResponse\s*\(/,
    /\bfunction showComparisonResponse\s*\(/,
    /\bfunction applyComparisonHighRes\s*\(/,
    /\bfunction applyHighResPreview\s*\(/,
    /\bfunction applyAfterHighResResponses\s*\(/,
  ]) {
    assert.doesNotMatch(
      appJs,
      forbidden,
      `app.js must not define extracted workflow body ${forbidden}`
    );
  }
});

test("extracted modules stay zero-build relative ES modules", () => {
  for (const [name, source] of Object.entries(moduleSources)) {
    assert.doesNotMatch(source, /\brequire\s*\(/, `${name} must not use require`);
    const imports = [...source.matchAll(/from\s+"([^"]+)"/g)].map((match) => match[1]);
    for (const specifier of imports) {
      assert.ok(
        specifier.startsWith("./") && specifier.endsWith(".js"),
        `${name} must import only relative .js modules: ${specifier}`
      );
    }
    assert.match(source, /export function|export const/, `${name} must export its API`);
  }
});
