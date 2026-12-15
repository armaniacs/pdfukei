// pdfukei issue report helpers (zero-build ES module, DOM-independent).
//
// Pure functions only: body generation, path redaction, URL assembly.
// The Tauri backend pins the destination URL; this module never opens anything.

export const ISSUE_NEW_URL = "https://github.com/armaniacs/pdfukei/issues/new";

// Encoded-length threshold for falling back to clipboard copy.
// Compared against encodeURIComponent(body).length, not body.length,
// because Japanese expands ~9x after encoding. Value is empirically
// adjustable; integration tests on macOS/Windows decide the final number.
export const MAX_ENCODED_BODY_LENGTH = 8000;

const REDACTED_PATH = "<path>";
const REDACTED_FILE = "<file>";
const REDACTED_USER = "<user>";

function escapeRegExp(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function replaceKnownPaths(text, knownPaths) {
  let out = String(text ?? "");
  const paths = Array.isArray(knownPaths) ? knownPaths : [];
  const needles = [];
  for (const p of paths) {
    if (typeof p !== "string" || p.length === 0) continue;
    needles.push(p);
    const base = p.split(/[\\/]/).pop();
    if (base && base.length > 0 && !needles.includes(base)) needles.push(base);
  }
  // Longest first so a full path wins over its basename.
  needles.sort((a, b) => b.length - a.length);
  for (const n of needles) {
    out = out.split(n).join(n.includes("/") || n.includes("\\") ? REDACTED_PATH : REDACTED_FILE);
  }
  return out;
}

// Generic path-like redaction for strings the caller did not list
// (e.g. error messages containing temp dirs or watched folders).
function replaceGenericPaths(text) {
  let out = String(text ?? "");
  // User home with name: /Users/<name>, /home/<name>, C:\Users\<name>
  out = out.replace(/\/(Users|home)\/[^\s"'<>/\\|]+/g, "/$1/" + REDACTED_USER);
  out = out.replace(/~\/[^\s"'<>]*/g, REDACTED_PATH);
  out = out.replace(/[A-Za-z]:\\Users\\[^\s"'<>\\|]+/g, "C:\\Users\\" + REDACTED_USER);
  // Windows absolute + UNC
  out = out.replace(/[A-Za-z]:[\\/][^\s"'<>|]*/g, REDACTED_PATH);
  out = out.replace(/\\\\[^\s"'<>|]+/g, REDACTED_PATH);
  // POSIX absolute with at least one nested segment (avoids bare "/")
  out = out.replace(/(?<![A-Za-z0-9_.-])\/(?:[^/\s"'<>|]+\/)+[^/\s"'<>|]*/g, REDACTED_PATH);
  // Bare filenames that look like leaked files (e.g. "secret.pdf")
  out = out.replace(/\b[^\s"'<>/\\|]+\.pdf\b/gi, REDACTED_FILE);
  return out;
}

export function redactText(text, knownPaths = []) {
  return replaceGenericPaths(replaceKnownPaths(text, knownPaths));
}

function formatOptions(options) {
  const o = options && typeof options === "object" ? options : {};
  const direction =
    o.directionMode === "rtl" ? "右開き" : o.directionMode === "ltr" ? "左開き" : "自動";
  const visual = o.noVisual ? "オフ" : "オン";
  const dropBlank = o.dropBlankPages ? "オン" : "オフ";
  const pruneDropped = o.pruneDroppedPages ? "オン" : "オフ";
  const ratio = typeof o.ratio === "number" ? o.ratio : "?";
  const overlap =
    typeof o.overlap === "number" ? `${(o.overlap * 100).toFixed(1)}%` : "?";
  const gutter = typeof o.gutterThreshold === "number" ? o.gutterThreshold : "?";
  return (
    `出力順 ${direction}、画像認識 ${visual}、白紙削除 ${dropBlank}、` +
    `削除ページ完全除去 ${pruneDropped}、比率 ${ratio}、重なり ${overlap}、ノドしきい値 ${gutter}`
  );
}

function formatVerdict(verdict) {
  if (!verdict || typeof verdict !== "object") return "まだ判定していません";
  const parts = [];
  if (typeof verdict.inputPages === "number") parts.push(`${verdict.inputPages}ページ`);
  if (typeof verdict.splitCount === "number") parts.push(`分割 ${verdict.splitCount}`);
  if (typeof verdict.droppedCount === "number") parts.push(`削除 ${verdict.droppedCount}`);
  if (typeof verdict.outputPages === "number") parts.push(`出力 ${verdict.outputPages}`);
  const dir = verdict.effectiveRtl ? "右開き" : "左開き";
  let s = parts.length > 0 ? `${parts.join("、")}（${dir}）` : dir;
  if (verdict.reasonCounts && typeof verdict.reasonCounts === "object") {
    const entries = Object.entries(verdict.reasonCounts);
    if (entries.length > 0) {
      s += `［${entries.map(([k, v]) => `${k}:${v}`).join("、")}］`;
    }
  }
  if (typeof verdict.directionReason === "string" && verdict.directionReason.length > 0) {
    s += ` / ${verdict.directionReason}`;
  }
  return s;
}

export function buildIssueBody({
  appVersion = "?",
  os = "?",
  osVersion = "?",
  arch = "?",
  userAgent = "?",
  options = {},
  outputDirSet = false,
  verdict = null,
  errors = [],
  userContent = "",
  knownPaths = [],
} = {}) {
  const redactedAgent = redactText(String(userAgent ?? "?"), knownPaths);
  const lines = [];
  lines.push("## 診断情報");
  lines.push("");
  lines.push(`- アプリの版: ${redactText(String(appVersion ?? "?"), knownPaths)}`);
  lines.push(`- OS: ${redactText(String(os ?? "?"), knownPaths)} ${redactText(String(osVersion ?? ""), knownPaths)} / CPU: ${redactText(String(arch ?? "?"), knownPaths)}`.trimEnd());
  lines.push(`- WebView: ${redactedAgent}`);
  lines.push(`- 分割設定: ${redactText(formatOptions(options), knownPaths)}`);
  lines.push(`- 出力先: ${outputDirSet ? "指定あり（パスは含めない）" : "元PDFと同じフォルダ"}`);
  lines.push(`- 直近の判定: ${redactText(formatVerdict(verdict), knownPaths)}`);
  const errList = Array.isArray(errors) ? errors.slice(0, 5) : [];
  if (errList.length === 0) {
    lines.push("- 直近のエラー: なし");
  } else {
    lines.push("- 直近のエラー:");
    for (const e of errList) {
      lines.push(`  - ${redactText(String(e), knownPaths)}`);
    }
  }
  lines.push("");
  lines.push("## 内容");
  lines.push("");
  const content = typeof userContent === "string" && userContent.trim().length > 0
    ? userContent.trim()
    : "（不具合なら起きたことと期待した結果を、要望ならしたいことを書いてください）";
  lines.push(redactText(content, knownPaths));
  lines.push("");
  lines.push("※ PDF の中身・ページ画像・ファイル名は含めていません。個人情報は自動で伏せていますが、送信前に確認してください。");
  return lines.join("\n");
}

// Pre-filled "内容" for an OCR measurement issue. The Markdown comes from the backend allowlist
// (counts, rounded timings, engine ids); the user still previews and edits it before anything opens.
export function buildMeasurementContent(markdown) {
  const text = typeof markdown === "string" ? markdown.trim() : "";
  if (text.length === 0) return "";
  return `OCR の計測記録です（自動生成）。\n\n${text}\n\n気づいた点があれば、ここに追記してください。`;
}

export function buildIssueUrl(body) {
  return `${ISSUE_NEW_URL}?body=${encodeURIComponent(String(body ?? ""))}`;
}

export function needsClipboardFallback(body) {
  return encodeURIComponent(String(body ?? "")).length > MAX_ENCODED_BODY_LENGTH;
}

export function detectOsInfo({ userAgent = "", platform = "" } = {}) {
  const ua = String(userAgent ?? "");
  const pf = String(platform ?? "");
  let os = "不明";
  if (/Windows NT/i.test(ua) || /^Win/i.test(pf)) os = "Windows";
  else if (/Macintosh|Mac OS X/i.test(ua) || /^Mac/i.test(pf)) os = "macOS";
  else if (/Linux/i.test(ua) || /Linux/i.test(pf)) os = "Linux";
  let arch = "不明";
  if (/arm64|aarch64|Apple Silicon/i.test(ua + " " + pf)) arch = "arm64";
  else if (/x86_64|Win64|x64|Intel/i.test(ua + " " + pf)) arch = "x64";
  else if (/i386|i686|32/i.test(ua)) arch = "x86";
  return { os, arch };
}

// Used only to keep escapeRegExp covered: callers may pass extra needles.
export function _testOnlyEscapeForTest(s) {
  return escapeRegExp(s);
}
