import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for the app.js workflow-module extraction:
// report dialog, dewarp overlay/editor, preview layout/response, queue view,
// and page controls workflows must live in zero-build ES modules and be wired
// from app.js through domain-scoped registration functions.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const appJs = readFileSync(join(distDir, "app.js"), "utf8");
const moduleNames = [
  "report_dialog.js",
  "dewarp_overlay.js",
  "preview_layout.js",
  "queue_view.js",
  "page_controls.js",
];
const moduleSources = Object.fromEntries(
  moduleNames.map((name) => [name, readFileSync(join(distDir, name), "utf8")])
);

test("app.js delegates extracted workflows to module factories", () => {
  assert.match(appJs, /from "\.\/report_dialog\.js"/);
  assert.match(appJs, /from "\.\/dewarp_overlay\.js"/);
  assert.match(appJs, /from "\.\/preview_layout\.js"/);
  assert.match(appJs, /from "\.\/queue_view\.js"/);
  assert.match(appJs, /from "\.\/page_controls\.js"/);
  assert.match(appJs, /const reportDialogController = createReportDialog\(\{/);
  assert.match(appJs, /const previewLayout = createPreviewLayout\(\{/);
  assert.match(appJs, /const dewarpOverlay = createDewarpOverlay\(\{/);
  assert.match(appJs, /const queueView = createQueueView\(\{/);
  assert.match(appJs, /const pageControls = createPageControls\(\{/);
  assert.match(appJs, /bindPreviewEvents\(\{ selectedCleanContext \}\);/);
  assert.match(
    appJs,
    /bindDewarpDragEvents\(\{ selectedCleanContext, refreshAfterCleanOverride \}\)/
  );
  assert.match(appJs, /queueView\.bindEvents\(\);/);
  assert.match(appJs, /pageControls\.bindVerdictEvents\(\);/);
  assert.match(appJs, /pageControls\.bindNavigationEvents\(\);/);
  assert.match(appJs, /pageControls\.bindCleanPageEvents\(\);/);
  assert.match(appJs, /pageControls\.bindCleanBoxDragEvents\(\);/);
  assert.match(appJs, /pageControls\.bindPagerEvents\(\);/);
  assert.match(appJs, /wireEvents\(\);/);
  assert.match(appJs, /function wireEvents\(\) \{/);
  for (const fn of [
    "registerAppChromeEvents",
    "registerSplitOptionEvents",
    "registerCleanOptionEvents",
    "registerAiEvents",
    "registerPageAndPreviewEvents",
    "registerReportEvents",
    "registerTauriEvents",
  ]) {
    assert.match(appJs, new RegExp(`function ${fn}\\(\\) \\{`));
    assert.match(appJs, new RegExp(`\\b${fn}\\(\\);`));
  }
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
    /\bfunction renderQueue\s*\(/,
    /\basync function addFiles\s*\(/,
    /\bfunction removeFile\s*\(/,
    /\bfunction clearQueue\s*\(/,
    /\basync function selectFile\s*\(/,
    /\bfunction updateDirectionStatus\s*\(/,
    /\bfunction clearPreview\s*\(/,
    /\bfunction updatePreviewControls\s*\(/,
    /\bfunction updateTextBadge\s*\(/,
    /\bconst VERDICT_STATUS\b/,
    /\bfunction updateVerdictBanner\s*\(/,
    /\bfunction renderOverrideChoices\s*\(/,
    /\bfunction updateSplitOverlay\s*\(/,
    /\bfunction attachCleanOverlaysToTarget\s*\(/,
    /\bfunction activeCleanBoxTargetImg\s*\(/,
    /\bfunction syncAfterCardSelection\s*\(/,
    /\bfunction updateCleanBoxOverlay\s*\(/,
    /\bfunction selectedOutputPageFor\s*\(/,
    /\bfunction selectedCleanContext\s*\(/,
    /\bfunction updateCleanPageControls\s*\(/,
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
