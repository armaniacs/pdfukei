// Report / issue-report dialog workflow (zero-build ES module).
//
// Pure body/verdict helpers plus a DOM-bound controller whose dependencies
// (state, elements, invoke, clipboard/navigator) are injected so the workflow
// can be exercised from Node tests without a browser.

import {
  buildIssueBody,
  buildMeasurementContent,
  detectOsInfo,
} from "./report.js";
import { getEffectiveRtl } from "./queue.js";

/** Collect a compact, redaction-ready verdict summary for the selected file. */
export function collectReportVerdict({
  item,
  directionMode = "auto",
  getEffectiveRtl: rtlFor = getEffectiveRtl,
} = {}) {
  const ins = item?.inspection;
  if (!ins) return null;
  const reasonCounts = {};
  for (const pg of ins.pages ?? []) {
    const code = pg.reasonCode ?? pg.reason_code ?? "unknown";
    reasonCounts[code] = (reasonCounts[code] ?? 0) + 1;
  }
  return {
    inputPages: ins.inputPages ?? ins.input_pages ?? 0,
    splitCount: ins.splitCount ?? ins.split_count ?? 0,
    droppedCount: ins.droppedCount ?? ins.dropped_count ?? 0,
    outputPages: ins.outputPages ?? ins.output_pages ?? 0,
    effectiveRtl: rtlFor(item, directionMode),
    directionReason: ins.directionReason ?? ins.direction_reason ?? "",
    reasonCounts,
  };
}

/** Diagnostics section of an issue body (everything before `## 内容`). */
export function formatReportDiagnostics(body) {
  return String(body ?? "").split("## 内容")[0].trimEnd();
}

// Top-layer dialogs pin color resolution to light; pick the theme from the body's background.
export function applyDialogScheme(
  dialog,
  {
    getComputedStyleFn = typeof getComputedStyle === "function" ? getComputedStyle : null,
    documentRef = typeof document !== "undefined" ? document : null,
  } = {}
) {
  try {
    if (!getComputedStyleFn || !documentRef) throw new Error("DOM style unavailable");
    const bg = getComputedStyleFn(documentRef.body).backgroundColor;
    const rgb = bg.match(/[\d.]+/g)?.map(Number) ?? [255, 255, 255];
    const lum = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255;
    dialog.dataset.scheme = lum < 0.5 ? "dark" : "light";
  } catch {
    dialog.dataset.scheme = "light";
  }
}

export function createReportDialog({
  state,
  el,
  invoke,
  appendLog,
  fetchOcrMeasurementReport,
  navigatorRef = typeof navigator !== "undefined" ? navigator : undefined,
  applyScheme = (dialog) => applyDialogScheme(dialog),
} = {}) {
  let reportBodyManuallyEdited = false;

  function collectVerdict() {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    return collectReportVerdict({
      item,
      directionMode: state.options.directionMode,
    });
  }

  function buildReportBody(userContent) {
    const platform = navigatorRef ? (navigatorRef.platform ?? "") : "";
    const userAgent = navigatorRef ? (navigatorRef.userAgent ?? "") : "";
    const info = detectOsInfo({ userAgent, platform });
    // The UA compat string hides Apple Silicon; prefer the backend value.
    const arch =
      typeof state.systemArch === "string" && state.systemArch.length > 0
        ? state.systemArch
        : info.arch;
    const versionText = (el.appVersion?.textContent ?? "").replace(/^v/, "").trim() || "?";
    return buildIssueBody({
      appVersion: versionText,
      os: info.os,
      osVersion: "",
      arch,
      userAgent,
      options: state.options,
      outputDirSet: typeof state.outputDir === "string" && state.outputDir.length > 0,
      verdict: collectVerdict(),
      errors: state.recentErrors.slice(-5),
      userContent: userContent ?? "",
      knownPaths: state.queue.map((q) => q.path),
    });
  }

  function openReportDialog(prefill = "") {
    reportBodyManuallyEdited = false;
    el.reportFallback.hidden = true;
    el.reportFallback.textContent = "";
    el.reportUserText.value = prefill;
    applyScheme(el.reportDialog);
    const body = buildReportBody(prefill);
    el.reportDiagnostics.textContent = formatReportDiagnostics(body);
    el.reportBodyText.value = body;
    if (typeof el.reportDialog.showModal === "function") {
      el.reportDialog.showModal();
    }
    el.reportUserText.focus();
  }

  async function copyReportToClipboard(body) {
    try {
      await navigatorRef.clipboard.writeText(body);
      el.reportFallback.textContent =
        "本文が長いかブラウザを開けないため、本文をクリップボードにコピーしました。開いた issue 画面（https://github.com/armaniacs/pdfukei/issues/new）に貼り付けてください。";
    } catch {
      el.reportFallback.textContent =
        "ブラウザを開けませんでした。本文をコピーして https://github.com/armaniacs/pdfukei/issues/new に貼り付けてください。";
    }
    el.reportFallback.hidden = false;
    // Keep the dialog open so the user can review the copied body.
  }

  async function submitReport() {
    const body = el.reportBodyText.value;
    el.reportFallback.hidden = true;
    if (!invoke) {
      await copyReportToClipboard(body);
      return;
    }
    try {
      const res = await invoke("open_issue_report", { body });
      if (res && res.opened) {
        el.reportDialog.close();
      } else {
        await copyReportToClipboard(body);
      }
    } catch (err) {
      appendLog(`issue 画面を開けませんでした: ${err}`, "error");
      await copyReportToClipboard(body);
    }
  }

  async function openOcrMeasurementReport() {
    const markdown = await fetchOcrMeasurementReport();
    const content = buildMeasurementContent(markdown);
    if (content.length === 0) {
      el.ocrReportNote.textContent =
        "計測記録がありません。OCRを実行してから、もう一度お試しください。";
      el.ocrReportNote.hidden = false;
      return;
    }
    el.ocrReportNote.hidden = true;
    openReportDialog(content);
  }

  function handleUserTextInput() {
    if (reportBodyManuallyEdited) return;
    el.reportBodyText.value = buildReportBody(el.reportUserText.value);
  }

  function markBodyManuallyEdited() {
    reportBodyManuallyEdited = true;
  }

  return {
    collectReportVerdict: collectVerdict,
    buildReportBody,
    openReportDialog,
    submitReport,
    copyReportToClipboard,
    openOcrMeasurementReport,
    handleUserTextInput,
    markBodyManuallyEdited,
  };
}
