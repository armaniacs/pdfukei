import assert from "node:assert/strict";
import test from "node:test";

import {
  applyDialogScheme,
  collectReportVerdict,
  createReportDialog,
  formatReportDiagnostics,
} from "../dist/report_dialog.js";

const FILE_PATH = "/tmp/本/secret.pdf";

function createState(overrides = {}) {
  return {
    queue: [
      {
        path: FILE_PATH,
        inspection: {
          inputPages: 4,
          splitCount: 1,
          droppedCount: 0,
          outputPages: 5,
          effectiveRtl: true,
          directionReason: "縦書きフォントを検出",
          pages: [
            { reasonCode: "wide_gutter" },
            { reasonCode: "wide_gutter" },
            { reason_code: "narrow_keep" },
            { reasonCode: "blank_drop" },
          ],
        },
      },
    ],
    selectedPath: FILE_PATH,
    systemArch: "arm64",
    options: {
      directionMode: "auto",
      ratio: 1.2,
      overlap: 0,
      noVisual: false,
      gutterThreshold: 18,
      dropBlankPages: true,
      pruneDroppedPages: false,
    },
    outputDir: "/tmp/out",
    recentErrors: [`boom ${FILE_PATH}`, "second error"],
    ...overrides,
  };
}

function createEl() {
  const dialog = {
    dataset: {},
    showModalCalled: false,
    closed: false,
    showModal() {
      this.showModalCalled = true;
    },
    close() {
      this.closed = true;
    },
  };
  const userText = {
    value: "",
    focused: false,
    focus() {
      this.focused = true;
    },
  };
  return {
    appVersion: { textContent: "v0.9.5" },
    reportFallback: { hidden: true, textContent: "" },
    reportUserText: userText,
    reportDiagnostics: { textContent: "" },
    reportBodyText: { value: "" },
    reportDialog: dialog,
    ocrReportNote: { hidden: true, textContent: "" },
  };
}

function createNavigator({ clipboardFails = false } = {}) {
  const written = [];
  return {
    userAgent:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Tauri/2.0",
    platform: "MacIntel",
    written,
    clipboard: {
      async writeText(text) {
        if (clipboardFails) throw new Error("clipboard denied");
        written.push(text);
      },
    },
  };
}

function createDialog({
  state = createState(),
  el = createEl(),
  invoke,
  navigatorRef = createNavigator(),
  logs = [],
  fetchOcrMeasurementReport = async () => "",
} = {}) {
  const controller = createReportDialog({
    state,
    el,
    invoke,
    appendLog: (message, kind) => logs.push({ message, kind }),
    fetchOcrMeasurementReport,
    navigatorRef,
    applyScheme: (dialog) => {
      dialog.dataset.scheme = "test-scheme";
    },
  });
  return { controller, state, el, navigatorRef, logs };
}

test("collectReportVerdict maps camelCase/snake_case fields and reason counts", () => {
  assert.equal(collectReportVerdict({ item: null }), null);
  const verdict = collectReportVerdict({
    item: {
      inspection: {
        input_pages: 2,
        split_count: 1,
        dropped_count: 3,
        output_pages: 4,
        direction_reason: "右開き検出",
        pages: [{ reason_code: "wide_gutter" }, { reasonCode: "wide_gutter" }, {}, { reasonCode: "keep" }],
      },
    },
    directionMode: "rtl",
    getEffectiveRtl: () => true,
  });
  assert.deepEqual(verdict, {
    inputPages: 2,
    splitCount: 1,
    droppedCount: 3,
    outputPages: 4,
    effectiveRtl: true,
    directionReason: "右開き検出",
    reasonCounts: { wide_gutter: 2, unknown: 1, keep: 1 },
  });
});

test("formatReportDiagnostics keeps only the diagnostics section", () => {
  const body = "## 診断情報\n\n- x\n\n## 内容\n\n本文  ";
  assert.equal(formatReportDiagnostics(body), "## 診断情報\n\n- x");
  assert.equal(formatReportDiagnostics("no marker"), "no marker");
});

test("applyDialogScheme selects light/dark from computed background and falls back to light", () => {
  const dialog = { dataset: {} };
  applyDialogScheme(dialog, {
    getComputedStyleFn: () => ({ backgroundColor: "rgb(10, 10, 10)" }),
    documentRef: { body: {} },
  });
  assert.equal(dialog.dataset.scheme, "dark");
  applyDialogScheme(dialog, {
    getComputedStyleFn: () => ({ backgroundColor: "rgb(250, 250, 250)" }),
    documentRef: { body: {} },
  });
  assert.equal(dialog.dataset.scheme, "light");
  applyDialogScheme(dialog, {
    getComputedStyleFn: () => {
      throw new Error("boom");
    },
    documentRef: { body: {} },
  });
  assert.equal(dialog.dataset.scheme, "light");
});

test("buildReportBody includes redacted diagnostics, system arch, verdict, and output-dir presence", () => {
  const { controller, state, el } = createDialog();
  assert.equal(el.appVersion.textContent, "v0.9.5");
  const body = controller.buildReportBody("直したいこと");
  assert.ok(body.includes("アプリの版: 0.9.5"), "version should strip leading v");
  assert.ok(body.includes("OS: macOS"), "should detect macOS from UA");
  assert.ok(body.includes("CPU: arm64"), "backend systemArch should override UA arch");
  assert.ok(body.includes("指定あり"), "outputDir should be reported as presence only");
  assert.ok(body.includes("4ページ、分割 1、削除 0、出力 5（右開き）"), "verdict summary");
  assert.ok(body.includes("wide_gutter:2"), "reason counts");
  assert.ok(body.includes("縦書きフォントを検出"), "direction reason");
  assert.ok(body.includes("直したいこと"), "user content included");
  assert.ok(body.includes("boom <path>"), "known path should be redacted");
  assert.ok(!body.includes("secret.pdf"), "known path basename must not leak");
  assert.ok(!body.includes("/tmp/out"), "output dir must not leak");
  assert.equal(state.outputDir, "/tmp/out");
});

test("openReportDialog populates fields, resets fallback/manual-edit state, and focuses user text", () => {
  const { controller, el } = createDialog();
  el.reportFallback.hidden = false;
  el.reportFallback.textContent = "stale";
  controller.openReportDialog("初期内容");
  assert.equal(el.reportUserText.value, "初期内容");
  assert.equal(el.reportUserText.focused, true);
  assert.equal(el.reportDialog.showModalCalled, true);
  assert.equal(el.reportDialog.dataset.scheme, "test-scheme");
  assert.equal(el.reportFallback.hidden, true);
  assert.equal(el.reportFallback.textContent, "");
  assert.ok(el.reportBodyText.value.includes("初期内容"));
  assert.equal(
    el.reportDiagnostics.textContent,
    el.reportBodyText.value.split("## 内容")[0].trimEnd()
  );

  el.reportUserText.value = "追記";
  controller.handleUserTextInput();
  assert.ok(el.reportBodyText.value.includes("追記"));
  controller.markBodyManuallyEdited();
  el.reportUserText.value = "さらに追記";
  controller.handleUserTextInput();
  assert.ok(!el.reportBodyText.value.includes("さらに追記"), "manual edit freezes live body");
  controller.openReportDialog("再オープン");
  el.reportUserText.value = "復帰";
  controller.handleUserTextInput();
  assert.ok(el.reportBodyText.value.includes("復帰"), "reopen resets manual edit flag");
});

test("copyReportToClipboard writes text and shows Japanese guidance", async () => {
  const nav = createNavigator();
  const { controller, el } = createDialog({ navigatorRef: nav });
  await controller.copyReportToClipboard("本文");
  assert.deepEqual(nav.written, ["本文"]);
  assert.equal(el.reportFallback.hidden, false);
  assert.ok(el.reportFallback.textContent.includes("クリップボードにコピーしました"));
  assert.equal(
    el.reportFallback.textContent,
    "本文が長いかブラウザを開けないため、本文をクリップボードにコピーしました。開いた issue 画面（https://github.com/armaniacs/pdfukei/issues/new）に貼り付けてください。"
  );
});

test("copyReportToClipboard shows failure guidance when clipboard write rejects", async () => {
  const nav = createNavigator({ clipboardFails: true });
  const { controller, el } = createDialog({ navigatorRef: nav });
  await controller.copyReportToClipboard("本文");
  assert.equal(el.reportFallback.hidden, false);
  assert.equal(
    el.reportFallback.textContent,
    "ブラウザを開けませんでした。本文をコピーして https://github.com/armaniacs/pdfukei/issues/new に貼り付けてください。"
  );
});

test("submitReport falls back to clipboard without invoke and closes only when opened", async () => {
  {
    const { controller, el, navigatorRef } = createDialog({ invoke: undefined });
    el.reportBodyText.value = "本文-no-invoke";
    await controller.submitReport();
    assert.deepEqual(navigatorRef.written, ["本文-no-invoke"]);
    assert.equal(el.reportDialog.closed, false);
    assert.equal(el.reportFallback.hidden, false);
  }
  {
    const calls = [];
    const el = createEl();
    const { controller, navigatorRef } = createDialog({
      el,
      invoke: async (cmd, payload) => {
        calls.push([cmd, payload]);
        return { opened: true };
      },
    });
    el.reportBodyText.value = "本文-open";
    await controller.submitReport();
    assert.deepEqual(calls, [["open_issue_report", { body: "本文-open" }]]);
    assert.equal(el.reportDialog.closed, true);
    assert.equal(el.reportFallback.hidden, true);
    assert.deepEqual(navigatorRef.written, []);
  }
  {
    const el = createEl();
    const { controller, navigatorRef } = createDialog({
      el,
      invoke: async () => ({ opened: false }),
    });
    el.reportBodyText.value = "本文-fallback";
    await controller.submitReport();
    assert.equal(el.reportDialog.closed, false);
    assert.deepEqual(navigatorRef.written, ["本文-fallback"]);
    assert.equal(el.reportFallback.hidden, false);
  }
});

test("submitReport logs invoke failures, copies the body, and keeps the dialog open", async () => {
  const logs = [];
  const nav = createNavigator();
  const { controller, el } = createDialog({
    invoke: async () => {
      throw new Error("ipc failed");
    },
    navigatorRef: nav,
    logs,
  });
  el.reportBodyText.value = "本文-error";
  await controller.submitReport();
  assert.equal(logs.length, 1);
  assert.equal(logs[0].kind, "error");
  assert.equal(logs[0].message, "issue 画面を開けませんでした: Error: ipc failed");
  assert.deepEqual(nav.written, ["本文-error"]);
  assert.equal(el.reportDialog.closed, false);
  assert.equal(el.reportFallback.hidden, false);
});

test("openOcrMeasurementReport shows empty note or prefills the measurement body", async () => {
  {
    const { controller, el } = createDialog({
      fetchOcrMeasurementReport: async () => "   ",
    });
    await controller.openOcrMeasurementReport();
    assert.equal(el.ocrReportNote.hidden, false);
    assert.equal(
      el.ocrReportNote.textContent,
      "計測記録がありません。OCRを実行してから、もう一度お試しください。"
    );
    assert.equal(el.reportDialog.showModalCalled, false);
  }
  {
    const { controller, el } = createDialog({
      fetchOcrMeasurementReport: async () => "## OCR\n- pages: 2",
    });
    await controller.openOcrMeasurementReport();
    assert.equal(el.ocrReportNote.hidden, true);
    assert.equal(el.reportDialog.showModalCalled, true);
    assert.ok(el.reportUserText.value.startsWith("OCR の計測記録です"));
    assert.ok(el.reportBodyText.value.includes("## OCR\n- pages: 2"));
    assert.ok(el.reportBodyText.value.includes("OCR の計測記録です"));
  }
});
