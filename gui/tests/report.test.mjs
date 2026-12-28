import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  ISSUE_NEW_URL,
  MAX_ENCODED_BODY_LENGTH,
  buildIssueBody,
  buildIssueUrl,
  buildMeasurementContent,
  detectOsInfo,
  needsClipboardFallback,
  redactText,
} from "../dist/report.js";

const SAMPLE_OPTIONS = {
  directionMode: "auto",
  ratio: 1.2,
  overlap: 0.0,
  noVisual: false,
  gutterThreshold: 18.0,
  dropBlankPages: true,
  pruneDroppedPages: false,
};

const SAMPLE_VERDICT = {
  inputPages: 10,
  splitCount: 3,
  droppedCount: 1,
  outputPages: 12,
  effectiveRtl: true,
  directionReason: "縦書きフォントを検出",
  reasonCounts: { wide_gutter: 3, narrow_keep: 6, blank_drop: 1 },
};

test("redacts POSIX paths, home dirs and bare pdf filenames", () => {
  const raw =
    "failed /Users/yamada/Documents/秘密/sc an.pdf and /tmp/work/out.pdf";
  const out = redactText(raw, []);
  assert.ok(!out.includes("/Users/yamada"), `leaked home path: ${out}`);
  assert.ok(!out.includes("/tmp/work/out.pdf"), `leaked path: ${out}`);
  assert.ok(!out.includes("sc an.pdf"), `leaked filename: ${out}`);
});

test("redacts Windows paths with spaces and Japanese", () => {
  const raw =
    "error C:\\Users\\山田 太郎\\Documents\\請求 明細.pdf and tail \\\\SERVER\\共有\\file.pdf";
  const out = redactText(raw, []);
  assert.ok(!out.includes("山田"), `leaked user name: ${out}`);
  assert.ok(!out.includes("C:\\Users"), `leaked win path: ${out}`);
  assert.ok(!out.includes("SERVER"), `leaked unc path: ${out}`);
});

test("redacts known input paths and their basenames", () => {
  const known = ["/tmp/books/manga vol1.pdf"];
  const out = redactText("cannot read /tmp/books/manga vol1.pdf", known);
  assert.ok(!out.includes("manga vol1.pdf"), `leaked basename: ${out}`);
});

test("redacts known Windows path basenames too", () => {
  const known = ["C:\\Users\\user\\Books\\資料 1.pdf"];
  const out = redactText(
    "cannot read C:\\Users\\user\\Books\\資料 1.pdf (資料 1.pdf)",
    known
  );
  assert.ok(!out.includes("資料 1.pdf"), `leaked Windows basename: ${out}`);
});

test("keeps option values and japanese sentences intact", () => {
  const out = redactText("比率 1.20 で分割しました。エラーはありません。", []);
  assert.ok(out.includes("1.20"));
  assert.ok(out.includes("分割しました"));
});

test("buildIssueBody contains diagnostics, redacts errors, caps at 5, and has content field", () => {
  const body = buildIssueBody({
    appVersion: "0.9.2",
    os: "macOS",
    osVersion: "15.6",
    arch: "arm64",
    userAgent: "Mozilla/5.0",
    options: SAMPLE_OPTIONS,
    outputDirSet: false,
    verdict: SAMPLE_VERDICT,
    errors: [
      "e1 /tmp/a.pdf",
      "e2",
      "e3",
      "e4",
      "e5",
      "e6 should be dropped",
    ],
    userContent: "",
  });
  assert.ok(body.includes("0.9.2"));
  assert.ok(body.includes("macOS"));
  assert.ok(body.includes("出力先"));
  assert.ok(!body.includes("/tmp/a.pdf"), `leaked error path: ${body}`);
  assert.ok(!body.includes("e6 should be dropped"));
  assert.ok(body.includes("e1"));
  assert.ok(body.includes("e5"));
  assert.ok(body.includes("内容"));
});

test("buildIssueBody never includes output dir path, only presence", () => {
  const body = buildIssueBody({
    appVersion: "1",
    os: "Windows",
    osVersion: "11",
    arch: "x64",
    userAgent: "ua",
    options: SAMPLE_OPTIONS,
    outputDirSet: true,
    verdict: null,
    errors: [],
    userContent: "してほしいこと",
  });
  assert.ok(body.includes("指定あり"));
  assert.ok(body.includes("してほしいこと"));
});

test("buildIssueUrl pins destination and round-trips multibyte and reserved chars", () => {
  const body = "改行\nあり & # シャープ 日本語";
  const url = buildIssueUrl(body);
  assert.ok(url.startsWith(`${ISSUE_NEW_URL}?body=`));
  const encoded = url.slice(url.indexOf("?body=") + 6);
  assert.ok(!encoded.includes("\n"));
  assert.ok(!encoded.includes("&"), "raw & must be encoded");
  assert.ok(!encoded.includes("#"), "raw # must be encoded");
  assert.equal(decodeURIComponent(encoded), body);
});

test("needsClipboardFallback triggers on encoded length, not char count", () => {
  assert.equal(needsClipboardFallback("あ".repeat(10)), false);
  const over = "あ".repeat(MAX_ENCODED_BODY_LENGTH);
  assert.equal(needsClipboardFallback(over), true);
});

test("detectOsInfo parses macOS and Windows user agents", () => {
  const mac = detectOsInfo({
    userAgent:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Tauri/2.0",
    platform: "MacIntel",
  });
  assert.equal(mac.os, "macOS");

  const win = detectOsInfo({
    userAgent:
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Tauri/2.0",
    platform: "Win32",
  });
  assert.equal(win.os, "Windows");
  assert.ok(typeof win.arch === "string" && win.arch.length > 0);
});

const MEASUREMENT = [
  "## OCR measurement",
  "",
  "- pdfukei: 0.9.5",
  "- platform: macos aarch64",
  "- engine: orono-tiny / tiny",
  "- pages: 2",
  "- seconds per page: 2.6",
].join("\n");

test("buildMeasurementContent wraps the backend report and leaves it intact", () => {
  const content = buildMeasurementContent(`\n${MEASUREMENT}\n`);
  assert.ok(content.includes(MEASUREMENT));
  assert.ok(content.startsWith("OCR の計測記録です"));
});

test("buildMeasurementContent is empty when there is nothing to report", () => {
  assert.equal(buildMeasurementContent(null), "");
  assert.equal(buildMeasurementContent(undefined), "");
  assert.equal(buildMeasurementContent("   \n"), "");
});

test("a measurement report survives issue body redaction without losing its numbers", () => {
  const body = buildIssueBody({
    userContent: buildMeasurementContent(MEASUREMENT),
    knownPaths: ["/Users/yamada/docs/secret.pdf"],
  });
  for (const line of ["- engine: orono-tiny / tiny", "- pages: 2", "- seconds per page: 2.6"]) {
    assert.ok(body.includes(line), line);
  }
  assert.ok(!body.includes("secret"));
});

test("a path that slips into the content is still redacted", () => {
  const body = buildIssueBody({
    userContent: buildMeasurementContent(`${MEASUREMENT}\n- note: /Users/yamada/docs/secret.pdf`),
    knownPaths: [],
  });
  assert.ok(!body.includes("yamada"));
  assert.ok(!body.includes("secret"));
});

test("issue report constants match the Rust backend", () => {
  const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const rust = readFileSync(
    join(repoRoot, "gui", "src-tauri", "src", "main.rs"),
    "utf8"
  );
  const url = rust.match(/pub const ISSUE_NEW_URL: &str = "([^"]+)";/);
  const maxLen = rust.match(/pub const MAX_ENCODED_BODY_LEN: usize = (\d+);/);
  assert.ok(url, "ISSUE_NEW_URL must exist in the Rust backend");
  assert.ok(maxLen, "MAX_ENCODED_BODY_LEN must exist in the Rust backend");
  assert.equal(url[1], ISSUE_NEW_URL);
  assert.equal(Number(maxLen[1]), MAX_ENCODED_BODY_LENGTH);
});
