#!/usr/bin/env node
// Capture documentation screenshots for pdfukei GUI (spread split, blank cover,
// answer sheet, Before/Compare/After slider, scan cleanup, OCR engine dialog,
// OCR/AI sidebar, and OCR measurement report dialog) in light mode using
// headless Chromium over Chrome DevTools Protocol (zero external npm dependencies).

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
        if (msg.method === "Runtime.exceptionThrown") {
          const desc = msg.params?.exceptionDetails?.exception?.description || msg.params?.exceptionDetails?.text;
          console.error("[page exception]", desc);
        }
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

  close() {
    this.ws.close();
  }
}

function buildTauriStubScript({ version, measurementMarkdown }) {
  const payload = JSON.stringify({ version, measurementMarkdown });
  return `
(() => {
  const CONFIG = ${payload};
  window.__PDFUKEI_SHOT_STATE__ = {
    nextFiles: ["/synthetic/kokugo-2026.pdf"],
    includeTextLayer: false,
  };

  const FONT_MINCHO = "'Hiragino Mincho ProN', 'Yu Mincho', 'Noto Serif CJK JP', serif";
  const FONT_GOTHIC = "'Hiragino Sans', 'Hiragino Kaku Gothic ProN', 'Noto Sans JP', sans-serif";

  function drawVerticalColumn(ctx, text, x, startY, fontSize, lineStep, color = "#18181b", weight = "400") {
    ctx.font = weight + " " + fontSize + "px " + FONT_MINCHO;
    ctx.fillStyle = color;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    let y = startY;
    for (const ch of text) {
      if (ch === "（" || ch === "）" || ch === "「" || ch === "」" || ch === "ー" || ch === "―") {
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

  function drawExamRightPageText(ctx, width, height, { color = "#141418", subColor = "#4b5563" } = {}) {
    const sx = width / 800;
    const sy = height / 1128;
    ctx.save();
    ctx.scale(sx, sy);

    drawVerticalColumn(ctx, "2026年度　模擬入学試験　国語", 688, 152, 30, 34, color, "600");

    const cols = [
      "一　次の文章を読んで、後の問いに答えなさい。春の朝、校庭の桜並木を歩くと、淡",
      "い花びらが風に乗って舞い降りてくる。新年度の始業式を前に、昇降口の前には期待",
      "と少しの緊張を胸にした生徒たちが集まっていた。「今年こそは読書記録を百冊分つけ",
      "たいな」と友人が笑う。言葉を丁寧に読み解くことは、他者の視点を借りて世界を見",
      "つめ直すことでもある。問い一　傍線部「世界を見つめ直す」とはどのようなこと",
      "か、本文中の言葉を用いて四十字以内で説明しなさい。　問い二　筆者が「昇降口の",
      "前」の情景を最初に描写した理由として最も適切なものを、次から一つ選びなさい。",
    ];
    cols.forEach((col, idx) => {
      drawVerticalColumn(ctx, col, 594 - idx * 68, 152, 22, 24.5, color, "400");
    });

    // Subtle vertical underline beside a phrase in column 5 to make sharpness stand out.
    ctx.strokeStyle = color;
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(594 - 4 * 68 + 15, 322);
    ctx.lineTo(594 - 4 * 68 + 15, 548);
    ctx.stroke();

    // Small footer note and page number
    drawVerticalColumn(ctx, "※解答はすべて別紙の解答用紙に記入すること。", 96, 156, 15, 18.5, subColor, "400");
    ctx.font = "18px " + FONT_MINCHO;
    ctx.fillStyle = subColor;
    ctx.textAlign = "center";
    ctx.textBaseline = "alphabetic";
    ctx.fillText("— 1 —", 400, 1068);
    ctx.restore();
  }

  function makeSyntheticSpreadDataUrl() {
    const canvas = document.createElement("canvas");
    canvas.width = 1600;
    canvas.height = 1128;
    const ctx = canvas.getContext("2d");

    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);

    // Subtle paper center crease
    const grad = ctx.createLinearGradient(772, 0, 828, 0);
    grad.addColorStop(0, "rgba(0,0,0,0)");
    grad.addColorStop(0.5, "rgba(0,0,0,0.04)");
    grad.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = grad;
    ctx.fillRect(772, 0, 56, canvas.height);

    // Right page (P.1)
    ctx.save();
    ctx.translate(800, 0);
    drawExamRightPageText(ctx, 800, 1128, { color: "#18181b", subColor: "#52525b" });
    ctx.restore();

    // Left page (P.2)
    drawVerticalColumn(ctx, "2026年度 模擬入学試験 国語（第一回）", 700, 112, 16, 20, "#3f3f46", "400");
    const leftCols = [
      "二　次の漢字の読みをひらがなで書きなさい。（１）指標　（２）静寂　（３）推敲",
      "（４）俯瞰　三　次の会話文の空欄に当てはまる最も適切な語句を選び、記号で答えな",
      "さい。　ア　なるほど　　イ　ところで　　ウ　すなわち　　エ　したがって　四　あな",
      "たの身の回りで「受け継がれている工夫」について、具体例を挙げて百二十字程度で",
      "述べなさい。",
    ];
    leftCols.forEach((col, idx) => {
      drawVerticalColumn(ctx, col, 632 - idx * 60, 112, 22, 26.5, "#18181b", "400");
    });

    ctx.font = "18px " + FONT_MINCHO;
    ctx.fillStyle = "#52525b";
    ctx.textAlign = "center";
    ctx.textBaseline = "alphabetic";
    ctx.fillText("— 2 —", 400, 1068);

    return canvas.toDataURL("image/png");
  }

  function makeSyntheticCoverBlankDataUrl() {
    const canvas = document.createElement("canvas");
    canvas.width = 1600;
    canvas.height = 1128;
    const ctx = canvas.getContext("2d");

    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);

    // Subtle crease near the middle
    const grad = ctx.createLinearGradient(775, 0, 825, 0);
    grad.addColorStop(0, "rgba(0,0,0,0)");
    grad.addColorStop(0.5, "rgba(0,0,0,0.035)");
    grad.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = grad;
    ctx.fillRect(775, 0, 50, canvas.height);

    // Left cover page
    ctx.fillStyle = "#18181b";
    ctx.font = "700 44px " + FONT_MINCHO;
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    ctx.fillText("読書感想文", 132, 200);

    ctx.strokeStyle = "#d4d4d8";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(132, 226);
    ctx.lineTo(668, 226);
    ctx.stroke();

    const lines = [
      "本を読むことは、心の旅である。朝の光の中でページを繰るた",
      "びに、新しい世界が開ける。物語の主人公と共に笑い、共に泣",
      "く。そうした時間の積み重ねが私たちを豊かにする。古典と呼",
      "ばれる作品には時代を超えた知恵が詰まっている。若い日に出",
      "会った一冊が人生の道標になることもある。図書館の静けさの",
      "中で自分の内側と向き合う贅沢を大切にしたい。読書感想文を",
      "書くことは考えを整理する良い機会である。感じたこと、疑問",
      "に思ったこと、共感した場面を言葉にしてみる。文章にするこ",
      "とで理解は深まる。友人と感想を語り合えば新しい発見がある。",
      "来週の読書会が楽しみである。今夜も机の上のランプの下で本",
      "を開く。雨の音を聞きながら物語の世界へ出かけよう。登場人",
      "物の台詞を書き写すノートも用意した。お気に入りの一節には",
      "付箋を貼る。読み終えた本は書棚に戻す。本棚を眺めるだけで",
      "幸せな気持ちになる。次はどの本を読もうか。古典の名作か、",
      "新しい小説か。迷う時間もまた楽しい。物語は私たちを待って",
      "いる。頁の向こう側へ出発しよう。",
    ];
    ctx.font = "21px " + FONT_MINCHO;
    ctx.fillStyle = "#27272a";
    lines.forEach((line, idx) => {
      ctx.fillText(line, 132, 286 + idx * 41);
    });

    ctx.font = "18px " + FONT_MINCHO;
    ctx.fillStyle = "#52525b";
    ctx.textAlign = "center";
    ctx.fillText("— 1 —", 400, 1068);

    // Right side intentionally left blank (representing blank back cover)
    return canvas.toDataURL("image/png");
  }

  function makeSyntheticAnswerSheetDataUrl() {
    const canvas = document.createElement("canvas");
    canvas.width = 1600;
    canvas.height = 1128;
    const ctx = canvas.getContext("2d");

    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);

    // Header bar
    ctx.fillStyle = "#18181b";
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    ctx.font = "700 28px " + FONT_GOTHIC;
    ctx.fillText("国語 解答用紙", 96, 118);

    ctx.font = "19px " + FONT_GOTHIC;
    ctx.fillStyle = "#3f3f46";
    ctx.textAlign = "right";
    ctx.fillText("2026年度 模擬入学試験　受験番号 [　　　　]　氏名 [　　　　　　]", 1504, 116);

    // Grid (25 columns x 15 rows crossing the center)
    const gx = 96;
    const gy = 164;
    const gw = 1408;
    const gh = 860;
    const cols = 25;
    const rows = 15;

    ctx.strokeStyle = "#52525b";
    ctx.lineWidth = 1.4;
    for (let c = 0; c <= cols; c++) {
      const x = gx + (gw * c) / cols;
      ctx.beginPath();
      ctx.moveTo(x, gy);
      ctx.lineTo(x, gy + gh);
      ctx.stroke();
    }
    for (let r = 0; r <= rows; r++) {
      const y = gy + (gh * r) / rows;
      ctx.beginPath();
      ctx.moveTo(gx, y);
      ctx.lineTo(gx + gw, y);
      ctx.stroke();
    }

    ctx.strokeStyle = "#18181b";
    ctx.lineWidth = 3;
    ctx.strokeRect(gx, gy, gw, gh);

    return canvas.toDataURL("image/png");
  }

  function makeComparisonPairDataUrls() {
    const width = 1200;
    const height = 1692;

    // After: pure white paper, sharp dark ink (2x super-resolution + whitened)
    const afterCanvas = document.createElement("canvas");
    afterCanvas.width = width;
    afterCanvas.height = height;
    const afterCtx = afterCanvas.getContext("2d");
    afterCtx.fillStyle = "#ffffff";
    afterCtx.fillRect(0, 0, width, height);
    drawExamRightPageText(afterCtx, width, height, { color: "#141418", subColor: "#4b5563" });

    // Before: warm dim paper, gutter shadow, vignette, subtle bleed-through,
    // and low-res soft text rendered at exact matching coordinates (zero shift).
    const beforeCanvas = document.createElement("canvas");
    beforeCanvas.width = width;
    beforeCanvas.height = height;
    const bCtx = beforeCanvas.getContext("2d");

    // Yellowed/grayish scanned paper base
    bCtx.fillStyle = "#e0ddd2";
    bCtx.fillRect(0, 0, width, height);

    // Subtle bleed-through ghost shapes from reverse side
    bCtx.save();
    bCtx.globalAlpha = 0.055;
    bCtx.scale(-1, 1);
    bCtx.translate(-width, 0);
    drawExamRightPageText(bCtx, width, height, { color: "#524c40", subColor: "#635c4e" });
    bCtx.restore();

    // Left spine/gutter shadow
    const spine = bCtx.createLinearGradient(0, 0, 220, 0);
    spine.addColorStop(0, "rgba(40, 34, 24, 0.34)");
    spine.addColorStop(0.35, "rgba(40, 34, 24, 0.14)");
    spine.addColorStop(1, "rgba(40, 34, 24, 0)");
    bCtx.fillStyle = spine;
    bCtx.fillRect(0, 0, 220, height);

    // Outer edge scanner vignetting
    const vignette = bCtx.createRadialGradient(
      width * 0.54,
      height * 0.48,
      width * 0.25,
      width * 0.5,
      height * 0.5,
      height * 0.68
    );
    vignette.addColorStop(0, "rgba(255, 255, 255, 0.08)");
    vignette.addColorStop(0.7, "rgba(62, 54, 42, 0.05)");
    vignette.addColorStop(1, "rgba(44, 38, 28, 0.24)");
    bCtx.fillStyle = vignette;
    bCtx.fillRect(0, 0, width, height);

    // Slight paper grain specks
    bCtx.fillStyle = "rgba(58, 52, 42, 0.08)";
    for (let i = 0; i < 160; i++) {
      const px = ((i * 733) % width);
      const py = ((i * 1291) % height);
      const sz = (i % 3 === 0) ? 2.5 : 1.5;
      bCtx.fillRect(px, py, sz, sz);
    }

    // Low-resolution faint text layer (0.42x offscreen canvas upscaled + slight blur)
    const lowScale = 0.42;
    const lowCanvas = document.createElement("canvas");
    lowCanvas.width = Math.round(width * lowScale);
    lowCanvas.height = Math.round(height * lowScale);
    const lCtx = lowCanvas.getContext("2d");
    lCtx.scale(lowCanvas.width / width, lowCanvas.height / height);
    drawExamRightPageText(lCtx, width, height, { color: "#5c5952", subColor: "#78736a" });

    bCtx.save();
    bCtx.imageSmoothingEnabled = true;
    bCtx.imageSmoothingQuality = "low";
    bCtx.filter = "blur(0.9px)";
    bCtx.drawImage(lowCanvas, 0, 0, width, height);
    bCtx.restore();

    return {
      before: beforeCanvas.toDataURL("image/png"),
      after: afterCanvas.toDataURL("image/png"),
    };
  }

  let cachedSpread = null;
  let cachedCoverBlank = null;
  let cachedAnswerSheet = null;
  let cachedHalfPages = null;
  let cachedCompare = null;

  async function ensureHalfPages() {
    if (!cachedHalfPages) {
      if (!cachedSpread) cachedSpread = makeSyntheticSpreadDataUrl();
      const img = new Image();
      img.src = cachedSpread;
      await img.decode();
      const crop = (sx) => {
        const canvas = document.createElement("canvas");
        canvas.width = 800;
        canvas.height = 1128;
        const ctx = canvas.getContext("2d");
        ctx.drawImage(img, sx, 0, 800, 1128, 0, 0, 800, 1128);
        return canvas.toDataURL("image/png");
      };
      cachedHalfPages = { left: crop(0), right: crop(800) };
    }
    return cachedHalfPages;
  }

  function makeInspection(filePath) {
    if (filePath.includes("bunshu-hyoshi")) {
      return {
        fileName: "bunshu-hyoshi.pdf",
        inputPages: 1,
        outputPages: 1,
        splitCount: 0,
        droppedCount: 1,
        effectiveRtl: false,
        directionReason: "横書き検出（左開き: 左 → 右 / 横スコア=0.3, 縦スコア=0.1）",
        textLayer: null,
        pages: [
          {
            pageNumber: 1,
            displayWidth: 1032,
            displayHeight: 728,
            aspectRatio: 1.42,
            rotationDegrees: 0,
            action: "left",
            shouldSplit: false,
            autoAction: "left",
            reasonCode: "blank_half",
            reasonKind: "blank_half",
            reasonText: "左ページのみ出力（右半分がほぼ白紙: σ=0.0）",
            splitFrac: 0.5,
            splitXRatio: 0.5,
            rightHalfBlank: true,
          },
        ],
      };
    }

    if (filePath.includes("kaito-yoshi")) {
      return {
        fileName: "kaito-yoshi.pdf",
        inputPages: 1,
        outputPages: 1,
        splitCount: 0,
        droppedCount: 0,
        effectiveRtl: false,
        directionReason: "自動判定対象なし（標準: 左開き）",
        textLayer: null,
        pages: [
          {
            pageNumber: 1,
            displayWidth: 1032,
            displayHeight: 728,
            aspectRatio: 1.42,
            rotationDegrees: 0,
            action: "keep",
            shouldSplit: false,
            autoAction: "keep",
            reasonCode: "grid",
            reasonKind: "grid",
            reasonText: "解答用紙・グリッド構造を検出（縦罫=25, 横罫=15, 中央横断=15）",
          },
        ],
      };
    }

    const includeTextLayer = window.__PDFUKEI_SHOT_STATE__.includeTextLayer === true;
    return {
      fileName: "kokugo-2026.pdf",
      inputPages: 8,
      outputPages: 16,
      splitCount: 8,
      droppedCount: 0,
      effectiveRtl: true,
      directionReason: "縦書きテキストから右開きと判定",
      textLayer: includeTextLayer
        ? { pages: Array.from({ length: 8 }, (_, i) => ({ sourceInputPage: i + 1 })) }
        : null,
      pages: Array.from({ length: 8 }, (_, i) => ({
        pageNumber: i + 1,
        displayWidth: 1032,
        displayHeight: 728,
        aspectRatio: 1.42,
        rotationDegrees: 0,
        action: "split",
        shouldSplit: true,
        autoAction: "split",
        reasonCode: "gutter",
        reasonKind: "gutter",
        reasonText: "見開き分割（ノド検出: 最小列 σ=0.4, 全体σ=34.2）",
        splitFrac: 0.5,
        splitXRatio: 0.5,
      })),
    };
  }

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
            return makeInspection(String(args?.path ?? ""));
          case "render_page_preview": {
            const p = String(args?.path ?? "");
            let dataUrl;
            if (p.includes("bunshu-hyoshi")) {
              if (!cachedCoverBlank) cachedCoverBlank = makeSyntheticCoverBlankDataUrl();
              dataUrl = cachedCoverBlank;
            } else if (p.includes("kaito-yoshi")) {
              if (!cachedAnswerSheet) cachedAnswerSheet = makeSyntheticAnswerSheetDataUrl();
              dataUrl = cachedAnswerSheet;
            } else {
              if (!cachedSpread) cachedSpread = makeSyntheticSpreadDataUrl();
              dataUrl = cachedSpread;
            }
            return {
              pageNumber: args?.pageNumber ?? 1,
              width: 1600,
              height: 1128,
              pageWidthPt: 1032,
              pageHeightPt: 728,
              dataUrl,
            };
          }
          case "render_cleaned_comparison_preview": {
            if (!cachedCompare) cachedCompare = makeComparisonPairDataUrls();
            const pageNumber = args?.outputPageNumber ?? 1;
            return {
              pageNumber,
              before: {
                pageNumber,
                width: 1200,
                height: 1692,
                pageWidthPt: 515,
                pageHeightPt: 728,
                dataUrl: cachedCompare.before,
              },
              after: {
                pageNumber,
                width: 1200,
                height: 1692,
                pageWidthPt: 515,
                pageHeightPt: 728,
                dataUrl: cachedCompare.after,
              },
            };
          }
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
            const pageNumber = args?.outputPageNumber ?? 1;
            return {
              pageNumber,
              width: 800,
              height: 1128,
              pageWidthPt: 515,
              pageHeightPt: 728,
              dataUrl: pageNumber % 2 === 1 ? pages.right : pages.left,
            };
          }
          case "provision_super_res_model":
            return "超解像モデルの準備が完了しました";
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
        return [...window.__PDFUKEI_SHOT_STATE__.nextFiles];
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

async function loadSyntheticFile(cdp, sessionId, filePath, { includeTextLayer = false } = {}) {
  const expr = `(async () => {
    const clearBtn = document.getElementById("btn-clear-queue");
    if (clearBtn && !clearBtn.disabled) clearBtn.click();
    await new Promise(r => setTimeout(r, 80));
    window.__PDFUKEI_SHOT_STATE__.nextFiles = [${JSON.stringify(filePath)}];
    window.__PDFUKEI_SHOT_STATE__.includeTextLayer = ${includeTextLayer ? "true" : "false"};
    document.getElementById("dropzone").click();
    for (let i = 0; i < 60; i++) {
      const img = document.getElementById("preview-img");
      const fileLabel = document.getElementById("summary-file")?.textContent || "";
      if (fileLabel && img && img.src && img.src.startsWith("data:image/png") && img.complete) break;
      await new Promise(r => setTimeout(r, 50));
    }
    const img = document.getElementById("preview-img");
    if (!img || !img.src.startsWith("data:image/png")) {
      const logs = document.getElementById("log-container")?.textContent?.slice(-600) || "";
      const summary = document.getElementById("summary-file")?.textContent || "";
      const queueText = document.getElementById("file-queue")?.textContent?.trim() || "";
      throw new Error(
        "Preview image did not load for " + ${JSON.stringify(filePath)} +
        " | summary=" + summary + " | queue=" + queueText + " | src=" + (img?.src || "") +
        " | logs=" + logs
      );
    }
    const sidebar = document.querySelector(".sidebar");
    if (sidebar) sidebar.scrollTop = 0;
  })()`;
  await evalJs(cdp, sessionId, expr);
  await sleep(250);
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
        features: [{ name: "prefers-color-scheme", value: "light" }],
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

    // 1) Spread split preview (v0.10.0, light mode).
    await loadSyntheticFile(cdp, sessionId, "/synthetic/kokugo-2026.pdf", {
      includeTextLayer: false,
    });
    await evalJs(
      cdp,
      sessionId,
      `(() => {
        const ver = document.getElementById("app-version")?.textContent?.trim();
        if (ver !== "v" + ${JSON.stringify(version)}) {
          throw new Error("Expected app version v" + ${JSON.stringify(version)} + ", got " + ver);
        }
        const before = document.querySelector('input[name="preview-mode"][value="before"]');
        if (before && !before.checked) before.click();
        const adv = document.getElementById("advanced-options");
        if (adv) adv.open = false;
        const sidebar = document.querySelector(".sidebar");
        if (sidebar) sidebar.scrollTop = 0;
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-spread.png"));
    console.log("Captured docs/assets/shot-spread.png");

    // 2) Cover spread with blank right half marked for removal.
    await loadSyntheticFile(cdp, sessionId, "/synthetic/bunshu-hyoshi.pdf", {
      includeTextLayer: false,
    });
    await evalJs(
      cdp,
      sessionId,
      `(() => {
        const overlay = document.getElementById("split-overlay");
        if (!overlay || overlay.hidden) throw new Error("Expected split overlay visible for blank half");
        const leftBadge = document.getElementById("badge-left")?.textContent?.trim();
        const rightBadge = document.getElementById("badge-right")?.textContent?.trim();
        if (!leftBadge?.includes("出力・左") || !rightBadge?.includes("削除・右")) {
          throw new Error("Unexpected badges for cover-blank: " + leftBadge + " / " + rightBadge);
        }
        const sidebar = document.querySelector(".sidebar");
        if (sidebar) sidebar.scrollTop = 0;
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-cover-blank.png"));
    console.log("Captured docs/assets/shot-cover-blank.png");

    // 3) Answer sheet kept as a single page.
    await loadSyntheticFile(cdp, sessionId, "/synthetic/kaito-yoshi.pdf", {
      includeTextLayer: false,
    });
    await evalJs(
      cdp,
      sessionId,
      `(() => {
        const status = document.getElementById("verdict-status")?.textContent?.trim();
        if (status !== "単ページ維持") {
          throw new Error("Expected 単ページ維持, got " + status);
        }
        const overlay = document.getElementById("split-overlay");
        if (overlay && !overlay.hidden) {
          throw new Error("Expected split overlay hidden for answer sheet");
        }
        const sidebar = document.querySelector(".sidebar");
        if (sidebar) sidebar.scrollTop = 0;
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-answer-sheet.png"));
    console.log("Captured docs/assets/shot-answer-sheet.png");

    // 4) Hero shot: Before / Compare / After slider with 2x super-resolution ready.
    await loadSyntheticFile(cdp, sessionId, "/synthetic/kokugo-2026.pdf", {
      includeTextLayer: false,
    });
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        const adv = document.getElementById("clean-advanced-options");
        if (adv) adv.open = false;
        for (const id of [
          "opt-clean-enabled",
          "opt-clean-whiten",
          "opt-clean-super-res",
        ]) {
          const box = document.getElementById(id);
          if (box && !box.checked) box.click();
          await new Promise(r => setTimeout(r, 80));
        }
        const provBtn = document.getElementById("btn-provision-super-res");
        if (provBtn) provBtn.click();
        for (let i = 0; i < 60; i++) {
          const msg = document.getElementById("super-res-model-status")?.textContent?.trim();
          const wrap = document.getElementById("comparison-wrap");
          const beforeImg = document.getElementById("comparison-before");
          const afterImg = document.getElementById("comparison-after");
          const compareRadio = document.querySelector('input[name="preview-mode"][value="compare"]');
          if (
            msg === "超解像モデルの準備が完了しました" &&
            compareRadio?.checked &&
            wrap && !wrap.hidden &&
            beforeImg?.src?.startsWith("data:image/png") &&
            afterImg?.src?.startsWith("data:image/png")
          ) break;
          await new Promise(r => setTimeout(r, 50));
        }
        const msg = document.getElementById("super-res-model-status")?.textContent?.trim();
        if (msg !== "超解像モデルの準備が完了しました") {
          throw new Error("Super-res provisioning status did not complete: " + msg);
        }
        const compareRadio = document.querySelector('input[name="preview-mode"][value="compare"]');
        if (!compareRadio?.checked) throw new Error("Compare preview mode is not checked");
        const wrap = document.getElementById("comparison-wrap");
        if (!wrap || wrap.hidden) throw new Error("Comparison stage is hidden");
        const range = document.getElementById("comparison-range");
        if (!range || range.value !== "50") {
          throw new Error("Expected comparison slider at 50, got " + range?.value);
        }
        const sidebar = document.querySelector(".sidebar");
        const section = document.getElementById("scan-cleanup-section");
        if (sidebar && section) {
          sidebar.scrollTop = Math.max(0, section.offsetTop - 12);
        }
      })()`
    );
    await sleep(300);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-compare.png"));
    console.log("Captured docs/assets/shot-compare.png");

    // 5) Scan cleanup detailed settings + two-card After preview.
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
        const superRes = document.getElementById("opt-clean-super-res");
        if (superRes && superRes.checked) superRes.click();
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
        const afterRadio = document.querySelector('input[name="preview-mode"][value="after"]');
        if (afterRadio) afterRadio.click();
        for (let i = 0; i < 80; i++) {
          const cards = document.querySelectorAll(".preview-page-card");
          const after = document.querySelector('input[name="preview-mode"][value="after"]');
          if (cards.length >= 2 && after && after.checked) break;
          await new Promise(r => setTimeout(r, 50));
        }
        const cards = document.querySelectorAll(".preview-page-card");
        const after = document.querySelector('input[name="preview-mode"][value="after"]');
        if (cards.length < 2 || !after?.checked) {
          throw new Error("Expected After mode with 2 preview page cards, got " + cards.length);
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

    // 6) Reload with clean AI settings for OCR engine dialog, OCR/AI sidebar, and report dialog.
    await evalJs(
      cdp,
      sessionId,
      `localStorage.removeItem("pdfukei.ai.settings.v1"); true;`
    );
    await cdp.send("Page.reload", {}, sessionId);
    await waitForPageReady(cdp, sessionId);
    await sleep(500);

    await loadSyntheticFile(cdp, sessionId, "/synthetic/kokugo-2026.pdf", {
      includeTextLayer: true,
    });
    await evalJs(
      cdp,
      sessionId,
      `(async () => {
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
        const before = document.querySelector('input[name="preview-mode"][value="before"]');
        if (before && !before.checked) before.click();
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

    // 6) First-run OCR engine selection dialog: turn on OCR when engineChosen is unset.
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

    // 7) Confirm orono-tiny and capture OCR/AI sidebar + vertical spread preview.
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

    // 8) Click "OCRの計測記録を送る…" and capture the report dialog (never click Open GitHub).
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
        userArea.setSelectionRange(0, 0);
        userArea.scrollTop = 0;
      })()`
    );
    await sleep(250);
    await capturePng(cdp, sessionId, path.join(OUT_DIR, "shot-ocr-report.png"));
    console.log("Captured docs/assets/shot-ocr-report.png");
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
