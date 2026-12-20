#!/usr/bin/env node
// Capture documentation screenshots for pdfukei GUI (OCR engine dialog,
// OCR/AI sidebar, and OCR measurement report dialog) using headless Chromium
// over Chrome DevTools Protocol (zero external npm dependencies).

import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT_DIR = path.resolve(__dirname, "..");
const GUI_DIST_DIR = path.join(ROOT_DIR, "gui", "dist");
const OUT_DIR = path.join(ROOT_DIR, "docs", "assets");

const VIEWPORT_WIDTH = 1180;
const VIEWPORT_HEIGHT = 780;
const DEVICE_SCALE_FACTOR = 2; // 2360 x 1560 px

const ALLOWED_MEASUREMENT_KEYS = new Set([
  "pdfukei",
  "platform",
  "engine",
  "model source",
  "min score",
  "pages",
  "lines",
  "mean confidence",
  "seconds per page",
  "peak RSS (MiB, rounded to 10)",
]);

function readCrateVersion() {
  const toml = fs.readFileSync(path.join(ROOT_DIR, "Cargo.toml"), "utf8");
  const m = toml.match(/^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
  return m ? m[1] : "0.0.0";
}

function validateMeasurementMarkdown(markdown) {
  const text = String(markdown ?? "").trim();
  if (!text.startsWith("## OCR measurement")) {
    throw new Error("OCR measurement report must start with '## OCR measurement'");
  }
  const lines = text.split(/\r?\n/).filter((l) => l.trim().length > 0);
  for (let i = 1; i < lines.length; i++) {
    const line = lines[i];
    const m = line.match(/^- ([^:]+): (.+)$/);
    if (!m) {
      throw new Error(`Unexpected line in OCR measurement report: ${line}`);
    }
    const key = m[1].trim();
    const val = m[2].trim();
    if (!ALLOWED_MEASUREMENT_KEYS.has(key)) {
      throw new Error(`Disallowed key in OCR measurement report: ${key}`);
    }
    if (/\/Users\/|\/home\/|\/tmp\/|[A-Za-z]:\\|\.pdf\b/i.test(val)) {
      throw new Error(`Path or filename leaked in OCR measurement report: ${line}`);
    }
    if (/[\u3040-\u30ff\u4e00-\u9fff]/.test(val)) {
      throw new Error(`Non-ASCII/recognized text leaked in OCR measurement report: ${line}`);
    }
  }
  return text;
}

function defaultMeasurementMarkdown(version) {
  return [
    "## OCR measurement",
    "",
    `- pdfukei: ${version}`,
    `- platform: ${process.platform === "darwin" ? "macos" : process.platform} ${process.arch === "arm64" ? "aarch64" : process.arch}`,
    "- engine: orono-tiny / tiny",
    "- model source: bundled",
    "- min score: 0.45",
    "- pages: 16",
    "- lines: 384",
    "- mean confidence: 0.91",
    "- seconds per page: 0.4",
    "- peak RSS (MiB, rounded to 10): 240",
  ].join("\n");
}

function loadMeasurementMarkdown(version) {
  const reportFile = process.env.PDFUKEI_OCR_REPORT_FILE;
  if (reportFile && fs.existsSync(reportFile)) {
    const raw = fs.readFileSync(reportFile, "utf8");
    const idx = raw.indexOf("## OCR measurement");
    if (idx === -1) {
      throw new Error(`No '## OCR measurement' section found in ${reportFile}`);
    }
    return validateMeasurementMarkdown(raw.slice(idx));
  }
  return validateMeasurementMarkdown(defaultMeasurementMarkdown(version));
}

function findChromiumBinary() {
  if (process.env.PDFUKEI_CHROME_BIN && fs.existsSync(process.env.PDFUKEI_CHROME_BIN)) {
    return process.env.PDFUKEI_CHROME_BIN;
  }
  const candidates = [];
  const pwCacheDirs = [
    path.join(os.homedir(), "Library", "Caches", "ms-playwright"),
    path.join(os.homedir(), ".cache", "ms-playwright"),
  ];
  for (const dir of pwCacheDirs) {
    if (!fs.existsSync(dir)) continue;
    for (const entry of fs.readdirSync(dir).sort((a, b) => {
      const rank = (name) =>
        name.startsWith("chromium_headless_shell-") ? 0 : name.startsWith("chromium-") ? 1 : 2;
      return rank(a) - rank(b) || b.localeCompare(a);
    })) {
      if (entry.startsWith("chromium_headless_shell-")) {
        candidates.push(
          path.join(dir, entry, "chrome-headless-shell-mac-arm64", "chrome-headless-shell"),
          path.join(dir, entry, "chrome-headless-shell-mac-x64", "chrome-headless-shell"),
          path.join(dir, entry, "chrome-linux", "headless_shell")
        );
      }
      if (entry.startsWith("chromium-")) {
        candidates.push(
          path.join(dir, entry, "chrome-mac-arm64", "Google Chrome for Testing.app", "Contents", "MacOS", "Google Chrome for Testing"),
          path.join(dir, entry, "chrome-mac", "Chromium.app", "Contents", "MacOS", "Chromium"),
          path.join(dir, entry, "chrome-linux", "chrome")
        );
      }
    }
  }
  candidates.push(
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    "/Applications/Chromium.app/Contents/MacOS/Chromium"
  );
  for (const bin of candidates) {
    if (fs.existsSync(bin)) return bin;
  }
  throw new Error(
    "No Chromium/Chrome binary found. Set PDFUKEI_CHROME_BIN or install Chromium."
  );
}

function startStaticServer(rootDir) {
  const mimeTypes = {
    ".html": "text/html; charset=utf-8",
    ".js": "application/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".json": "application/json; charset=utf-8",
  };
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqPath = (req.url || "/").split("?")[0];
      const rel = reqPath === "/" ? "index.html" : reqPath.replace(/^\/+/, "");
      const fullPath = path.resolve(rootDir, rel);
      if (!fullPath.startsWith(rootDir) || !fs.existsSync(fullPath)) {
        res.writeHead(404);
        res.end("Not Found");
        return;
      }
      const ext = path.extname(fullPath);
      res.writeHead(200, { "Content-Type": mimeTypes[ext] || "application/octet-stream" });
      fs.createReadStream(fullPath).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, url: `http://127.0.0.1:${addr.port}/` });
    });
  });
}

async function launchBrowser(chromeBin, userDataDir) {
  const args = [
    "--headless",
    "--disable-gpu",
    "--no-sandbox",
    "--disable-dev-shm-usage",
    "--remote-debugging-port=0",
    "--remote-allow-origins=*",
    `--user-data-dir=${userDataDir}`,
    "about:blank",
  ];
  const proc = spawn(chromeBin, args, { stdio: ["ignore", "pipe", "pipe"] });
  const wsUrl = await new Promise((resolve, reject) => {
    let stderrBuf = "";
    const timeout = setTimeout(() => {
      reject(new Error(`Timed out waiting for DevTools WebSocket.\n${stderrBuf}`));
    }, 15000);
    proc.stderr.on("data", (chunk) => {
      stderrBuf += chunk.toString("utf8");
      const m = stderrBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) {
        clearTimeout(timeout);
        resolve(m[1]);
      }
    });
    proc.on("exit", (code) => {
      clearTimeout(timeout);
      reject(new Error(`Browser exited early with code ${code}.\n${stderrBuf}`));
    });
  });
  return { proc, wsUrl };
}

class CdpClient {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    this.eventWaiters = new Map();
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id) {
        const p = this.pending.get(msg.id);
        if (p) {
          this.pending.delete(msg.id);
          if (msg.error) p.reject(new Error(`CDP ${p.method}: ${msg.error.message}`));
          else p.resolve(msg.result);
        }
      } else if (msg.method) {
        const list = this.eventWaiters.get(msg.method);
        if (list && list.length > 0) {
          const remaining = [];
          for (const w of list) {
            if (!w.sessionId || w.sessionId === msg.sessionId) {
              w.resolve(msg.params);
            } else {
              remaining.push(w);
            }
          }
          this.eventWaiters.set(msg.method, remaining);
        }
      }
    });
  }

  static async connect(wsUrl) {
    const ws = new WebSocket(wsUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", (e) => reject(new Error(`WebSocket error: ${e.message || e}`)), { once: true });
    });
    return new CdpClient(ws);
  }

  send(method, params = {}, sessionId = undefined) {
    const id = this.nextId++;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { method, resolve, reject });
      this.ws.send(JSON.stringify(payload));
    });
  }

  waitForEvent(method, sessionId = undefined, timeoutMs = 15000) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`Timed out waiting for CDP event ${method}`));
      }, timeoutMs);
      const list = this.eventWaiters.get(method) || [];
      list.push({
        sessionId,
        resolve: (params) => {
          clearTimeout(timer);
          resolve(params);
        },
      });
      this.eventWaiters.set(method, list);
    });
  }

  close() {
    this.ws.close();
  }
}

function buildTauriStubScript({ version, measurementMarkdown }) {
  const payload = JSON.stringify({ version, measurementMarkdown });
  return `
(() => {
  const CONFIG = ${payload};

  function makeSyntheticSpreadDataUrl() {
    const canvas = document.createElement("canvas");
    canvas.width = 1600;
    canvas.height = 1128;
    const ctx = canvas.getContext("2d");

    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);

    // Subtle paper center crease
    const grad = ctx.createLinearGradient(775, 0, 825, 0);
    grad.addColorStop(0, "rgba(0,0,0,0)");
    grad.addColorStop(0.5, "rgba(0,0,0,0.035)");
    grad.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = grad;
    ctx.fillRect(775, 0, 50, canvas.height);

    function drawVerticalColumn(text, x, startY, fontSize, lineStep) {
      ctx.font = fontSize + "px 'Hiragino Mincho ProN', 'Yu Mincho', 'Noto Serif CJK JP', serif";
      ctx.fillStyle = "#18181b";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      let y = startY;
      for (const ch of text) {
        if (ch === "（" || ch === "）" || ch === "「" || ch === "」" || ch === "ー") {
          ctx.save();
          ctx.translate(x, y);
          ctx.rotate(Math.PI / 2);
          ctx.fillText(ch, 0, 0);
          ctx.restore();
        } else if (ch === "、" || ch === "。") {
          ctx.fillText(ch, x + fontSize * 0.28, y - fontSize * 0.22);
        } else {
          ctx.fillText(ch, x, y);
        }
        y += lineStep;
      }
    }

    // Right page (P.1): Japanese vertical exam sheet
    ctx.font = "600 30px 'Hiragino Mincho ProN', 'Yu Mincho', serif";
    drawVerticalColumn("2026年度　模擬入学試験　国語", 1475, 115, 30, 34);

    const rightCols = [
      "一　次の文章を読んで、後の問いに答えなさい。春の朝、校庭の桜並木を歩くと、淡",
      "い花びらが風に乗って舞い降りてくる。新年度の始業式を前に、昇降口の前には期待",
      "と少しの緊張を胸にした生徒たちが集まっていた。「今年こそは読書記録を百冊分つけ",
      "たいな」と友人が笑う。言葉を丁寧に読み解くことは、他者の視点を借りて世界を見",
      "つめ直すことでもある。問い一　傍線部「世界を見つめ直す」とはどのようなこと",
      "か、本文中の言葉を用いて四十字以内で説明しなさい。",
    ];
    rightCols.forEach((col, idx) => {
      drawVerticalColumn(col, 1375 - idx * 58, 115, 22, 26);
    });

    // Left page (P.2): Japanese vertical exam sheet
    drawVerticalColumn("2026年度 模擬入学試験 国語（第一回）", 700, 115, 16, 20);
    const leftCols = [
      "二　次の漢字の読みをひらがなで書きなさい。（１）指標　（２）静寂　（３）推敲",
      "（４）俯瞰　三　次の会話文の空欄に当てはまる最も適切な語句を選び、記号で答えな",
      "さい。　ア　なるほど　　イ　ところで　　ウ　すなわち　　エ　したがって　四　あな",
      "たの身の回りで「受け継がれている工夫」について、具体例を挙げて百二十字程度で",
      "述べなさい。",
    ];
    leftCols.forEach((col, idx) => {
      drawVerticalColumn(col, 635 - idx * 58, 115, 22, 26);
    });

    // Page numbers
    ctx.font = "18px 'Hiragino Mincho ProN', serif";
    ctx.fillStyle = "#52525b";
    ctx.textAlign = "center";
    ctx.fillText("— 1 —", 1200, 1068);
    ctx.fillText("— 2 —", 400, 1068);

    return canvas.toDataURL("image/png");
  }

  let cachedPreview = null;
  let cachedHalfPages = null;

  async function makeSyntheticHalfPageDataUrl(side) {
    const full = makeSyntheticSpreadDataUrl();
    const img = new Image();
    img.src = full;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = 800;
    canvas.height = 1128;
    const ctx = canvas.getContext("2d");
    ctx.drawImage(img, side === "right" ? 800 : 0, 0, 800, 1128, 0, 0, 800, 1128);
    return canvas.toDataURL("image/png");
  }

  async function ensureHalfPages() {
    if (!cachedHalfPages) {
      cachedHalfPages = {
        left: await makeSyntheticHalfPageDataUrl("left"),
        right: await makeSyntheticHalfPageDataUrl("right"),
      };
    }
    return cachedHalfPages;
  }

  const syntheticInspection = {
    fileName: "kokugo-2026.pdf",
    inputPages: 8,
    outputPages: 16,
    splitCount: 8,
    droppedCount: 0,
    effectiveRtl: true,
    directionReason: "縦書きテキストから右開きと判定",
    textLayer: {
      pages: Array.from({ length: 8 }, (_, i) => ({ sourceInputPage: i + 1 })),
    },
    pages: Array.from({ length: 8 }, (_, i) => ({
      pageNumber: i + 1,
      displayWidth: 1032,
      displayHeight: 728,
      aspectRatio: 1.42,
      rotationDegrees: 0,
      action: "split",
      shouldSplit: true,
      autoAction: "split",
      reasonKind: "gutter",
      reasonText: "見開き分割（ノド検出: 最小列 σ=0.4, 全体σ=34.2）",
      splitXRatio: 0.5,
    })),
  };

  window.__TAURI__ = {
    core: {
      async invoke(cmd, args) {
        switch (cmd) {
          case "list_ocr_engines":
            return [
              { id: "orono-tiny", variants: ["tiny"], defaultVariant: "tiny" },
              { id: "pp-ocrv6", variants: ["medium", "small"], defaultVariant: "medium" },
            ];
          case "inspect_pdf_file":
            return syntheticInspection;
          case "render_page_preview":
            if (!cachedPreview) cachedPreview = makeSyntheticSpreadDataUrl();
            return {
              pageNumber: args?.pageNumber ?? 1,
              width: 1600,
              height: 1128,
              pageWidthPt: 1032,
              pageHeightPt: 728,
              dataUrl: cachedPreview,
            };
          case "render_cleaned_pages_preview": {
            const pages = await ensureHalfPages();
            const requested = Array.isArray(args?.outputPageNumbers) && args.outputPageNumbers.length > 0
              ? args.outputPageNumbers
              : [1, 2];
            return requested.map((pageNumber) => ({
              pageNumber,
              width: 800,
              height: 1128,
              pageWidthPt: 515,
              pageHeightPt: 728,
              dataUrl: pageNumber % 2 === 1 ? pages.right : pages.left,
            }));
          }
          case "render_cleaned_page_preview": {
            const pages = await ensureHalfPages();
            return {
              pageNumber: args?.outputPageNumber ?? 1,
              width: 800,
              height: 1128,
              pageWidthPt: 515,
              pageHeightPt: 728,
              dataUrl: (args?.outputPageNumber ?? 1) % 2 === 1 ? pages.right : pages.left,
            };
          }
          case "suggest_metadata":
            return {
              suggestedFilename: "2026年度_模擬入学試験_国語_問題用紙",
              category: "試験・評価",
              summary: "2026年度模擬入学試験の国語問題用紙。読解問題・漢字の読み・語句選択・記述問題の全4題を収録。",
              providerUsed: "apple",
            };
          case "get_ocr_measurement_report":
            return CONFIG.measurementMarkdown;
          case "get_app_version":
            return CONFIG.version;
          case "get_system_arch":
            return "arm64";
          case "directory_exists":
            return true;
          case "open_issue_report":
            throw new Error("SAFETY GUARD: open_issue_report must never be called during screenshot capture");
          default:
            return null;
        }
      },
    },
    dialog: {
      async open() {
        return ["/synthetic/kokugo-2026.pdf"];
      },
    },
    event: {
      async listen() {
        return () => {};
      },
    },
  };
})();
`;
}

async function evalJs(cdp, sessionId, expression) {
  const res = await cdp.send(
    "Runtime.evaluate",
    { expression, awaitPromise: true, returnByValue: true },
    sessionId
  );
  if (res.exceptionDetails) {
    throw new Error(
      `Page JS error: ${res.exceptionDetails.exception?.description || res.exceptionDetails.text}`
    );
  }
  return res.result?.value;
}

async function capturePng(cdp, sessionId, outPath) {
  const { data } = await cdp.send("Page.captureScreenshot", { format: "png" }, sessionId);
  fs.writeFileSync(outPath, Buffer.from(data, "base64"));
}

async function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitForPageReady(cdp, sessionId, timeoutMs = 15000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const readyState = await evalJs(cdp, sessionId, "document.readyState");
    if (readyState === "complete") return;
    await sleep(100);
  }
  throw new Error("Timed out waiting for document.readyState === complete");
}

async function main() {
  const version = readCrateVersion();
  const measurementMarkdown = loadMeasurementMarkdown(version);
  const chromeBin = findChromiumBinary();
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pdfukei-doc-shots-"));
  const { server, url } = await startStaticServer(GUI_DIST_DIR);

  let browserProc = null;
  let cdp = null;
  try {
    const launched = await launchBrowser(chromeBin, userDataDir);
    browserProc = launched.proc;
    cdp = await CdpClient.connect(launched.wsUrl);

    const { targetId } = await cdp.send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await cdp.send("Target.attachToTarget", { targetId, flatten: true });

    await cdp.send("Page.enable", {}, sessionId);
    await cdp.send("Runtime.enable", {}, sessionId);
    await cdp.send(
      "Emulation.setDeviceMetricsOverride",
      {
        width: VIEWPORT_WIDTH,
        height: VIEWPORT_HEIGHT,
        deviceScaleFactor: DEVICE_SCALE_FACTOR,
        mobile: false,
      },
      sessionId
    );
    await cdp.send(
      "Emulation.setEmulatedMedia",
      {
        features: [{ name: "prefers-color-scheme", value: "dark" }],
      },
      sessionId
    );
    await cdp.send(
      "Emulation.setUserAgentOverride",
      {
        userAgent:
          "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
      },
      sessionId
    );
    await cdp.send(
      "Page.addScriptToEvaluateOnNewDocument",
      { source: buildTauriStubScript({ version, measurementMarkdown }) },
      sessionId
    );

    const nav = await cdp.send("Page.navigate", { url }, sessionId);
    if (nav?.errorText) throw new Error(`Navigation failed: ${nav.errorText}`);
    await waitForPageReady(cdp, sessionId);
    await sleep(400);

    // Clear saved AI settings so ocr.engineChosen is absent, then reload cleanly.
    await evalJs(
      cdp,
      sessionId,
      `localStorage.removeItem("pdfukei.ai.settings.v1"); true;`
    );
    await cdp.send("Page.reload", {}, sessionId);
    await waitForPageReady(cdp, sessionId);
    await sleep(500);

    // Add synthetic PDF via the normal Add Files button flow.
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        document.getElementById("dropzone").click();
        for (let i = 0; i < 40; i++) {
          const img = document.getElementById("preview-img");
          if (img && img.src && img.src.startsWith("data:image/png")) break;
          await new Promise(r => setTimeout(r, 50));
        }
        // Enable AI suggestion and fetch synthetic proposal card so the sidebar matches the existing shot composition.
        const optSuggest = document.getElementById("opt-suggest");
        if (optSuggest && !optSuggest.checked) optSuggest.click();
        const optApplyRename = document.getElementById("opt-apply-rename");
        if (optApplyRename && !optApplyRename.checked) optApplyRename.click();
        const btnSuggest = document.getElementById("btn-suggest");
        if (btnSuggest) btnSuggest.click();
        for (let i = 0; i < 40; i++) {
          const card = document.getElementById("proposal-card");
          if (card && !card.hidden) break;
          await new Promise(r => setTimeout(r, 50));
        }
        // Scroll sidebar down to the OCR・AI (Beta) section.
        const sidebar = document.querySelector(".sidebar");
        const aiSection = document.getElementById("opt-ocr")?.closest("section, .panel-section, .sidebar-section");
        if (sidebar && aiSection) {
          sidebar.scrollTop = Math.max(0, aiSection.offsetTop - 12);
        } else if (sidebar) {
          sidebar.scrollTop = sidebar.scrollHeight;
        }
      })()`
    );
    await sleep(300);

    // 1) First-run OCR engine selection dialog: turn on OCR when engineChosen is unset.
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        document.getElementById("opt-ocr").click();
        for (let i = 0; i < 40; i++) {
          const dlg = document.getElementById("ocr-engine-dialog");
          if (dlg && dlg.open) break;
          await new Promise(r => setTimeout(r, 50));
        }
        const dlg = document.getElementById("ocr-engine-dialog");
        if (!dlg || !dlg.open) throw new Error("First-run OCR engine dialog did not open");
        const checked = dlg.querySelector('input[name="ocr-engine-choice"]:checked')?.value;
        if (checked !== "orono-tiny") throw new Error("Expected orono-tiny selected, got " + checked);
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-ocr-engine-dialog.png"));
    console.log("Captured docs/assets/shot-ocr-engine-dialog.png");

    // 2) Confirm orono-tiny and capture OCR/AI sidebar + vertical spread preview.
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        const dlg = document.getElementById("ocr-engine-dialog");
        const confirmBtn = dlg.querySelector('button[value="confirm"]');
        confirmBtn.click();
        for (let i = 0; i < 40; i++) {
          const rb = document.getElementById("btn-ocr-report");
          if (!dlg.open && rb && !rb.closest("[hidden]")) break;
          await new Promise(r => setTimeout(r, 50));
        }
        // Re-align sidebar scroll so OCR engine, model, and measurement report button are clearly visible.
        const sidebar = document.querySelector(".sidebar");
        const heading = document.getElementById("opt-ocr")?.closest("section, .panel-section, .sidebar-section");
        if (sidebar && heading) {
          sidebar.scrollTop = Math.max(0, heading.offsetTop - 12);
        }
        const engineSel = document.getElementById("opt-ocr-engine");
        const modelSel = document.getElementById("opt-ocr-model");
        const reportBtn = document.getElementById("btn-ocr-report");
        if (!engineSel || engineSel.value !== "orono-tiny") {
          throw new Error("Expected opt-ocr-engine=orono-tiny, got " + engineSel?.value);
        }
        if (!modelSel || modelSel.value !== "tiny") {
          throw new Error("Expected opt-ocr-model=tiny, got " + modelSel?.value);
        }
        if (!reportBtn || reportBtn.closest("[hidden]")) {
          throw new Error("OCR measurement report button is not visible");
        }
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-ocr-ai.png"));
    console.log("Captured docs/assets/shot-ocr-ai.png");

    // 3) Click "OCRの計測記録を送る…" and capture the report dialog (never click Open GitHub).
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        document.getElementById("btn-ocr-report").click();
        for (let i = 0; i < 40; i++) {
          const dlg = document.getElementById("report-dialog");
          if (dlg && dlg.open) break;
          await new Promise(r => setTimeout(r, 50));
        }
        const dlg = document.getElementById("report-dialog");
        if (!dlg || !dlg.open) throw new Error("Report dialog did not open");
        const userArea = document.getElementById("report-user-text");
        const userText = userArea?.value || "";
        if (!userText.includes("## OCR measurement")) {
          throw new Error("Report dialog content is missing '## OCR measurement'");
        }
        // Scroll the content textarea to the top so "## OCR measurement" is clearly visible.
        userArea.setSelectionRange(0, 0);
        userArea.scrollTop = 0;
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-ocr-report.png"));
    console.log("Captured docs/assets/shot-ocr-report.png");

    // 4) Scan cleanup: enable cleanup options, open detailed settings, and capture
    // the sidebar next to the two-card After preview.
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        const report = document.getElementById("report-dialog");
        if (report && report.open) report.close();
        const adv = document.getElementById("clean-advanced-options");
        if (adv) adv.open = true;
        for (const id of [
          "opt-clean-enabled",
          "opt-clean-whiten",
          "opt-clean-darken-ink",
          "opt-clean-enhance-text",
        ]) {
          const box = document.getElementById(id);
          if (box && !box.checked) box.click();
          await new Promise(r => setTimeout(r, 80));
        }
        for (let i = 0; i < 80; i++) {
          const cards = document.querySelectorAll(".preview-page-card");
          const after = document.querySelector('input[name="preview-mode"][value="after"]');
          if (cards.length >= 2 && after && after.checked) break;
          await new Promise(r => setTimeout(r, 50));
        }
        const sidebar = document.querySelector(".sidebar");
        const section = document.getElementById("scan-cleanup-section");
        if (sidebar && section) {
          sidebar.scrollTop = Math.max(0, section.offsetTop - 12);
        }
      })()`
    );
    await sleep(300);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-cleanup.png"));
    console.log("Captured docs/assets/shot-cleanup.png");
  } finally {
    if (cdp) cdp.close();
    if (browserProc && !browserProc.killed) browserProc.kill("SIGTERM");
    server.close();
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    } catch {
      // Ignore cleanup race while browser shuts down.
    }
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
