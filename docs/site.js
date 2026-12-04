// pdfukei GitHub Pages client logic: JA/EN switcher, interactive snapshot viewer, header separation

const STORAGE_KEY = "pdfukei-site-lang";

const SCENES = {
  spread: {
    src: "assets/shot-spread.png",
    captionJa: "縦書き見開き問題ページの自動分割プレビュー",
    captionEn: "Auto-detected vertical Japanese spread with right-to-left trim guide",
    noteJa: "縦書き本文の行間パターンから右開き（右 → 左）を自動判定し、中央ノドに朱色の裁断ラインを表示します。",
    noteEn: "Detects vertical Japanese text automatically (RTL: right page first) and places the trim guide on the center gutter.",
  },
  cover: {
    src: "assets/shot-cover-blank.png",
    captionJa: "表紙＋白紙裏表紙の片面自動削除プレビュー",
    captionEn: "Automatic blank-half removal on a cover spread with staple marks",
    noteJa: "ホチキスの影がある白紙の裏表紙側だけを自動で除外し、左半分の表紙だけを単ページとして出力します。",
    noteEn: "Ignores spine staple marks, flags the blank back cover for removal, and outputs only the printed cover.",
  },
  answer: {
    src: "assets/shot-answer-sheet.png",
    captionJa: "国語模擬解答用紙（原稿用紙グリッド）の単ページ維持",
    captionEn: "Answer-sheet grid kept intact as a single landscape page",
    noteJa: "原稿用紙のマス目や解答欄の縦横の罫線グリッドを検出し、見開きと誤判定せず横長1ページのまま維持します。",
    noteEn: "Recognizes ruled genkoyoshi grids and keeps landscape answer sheets whole instead of splitting them.",
  },
  overlap: {
    src: "assets/shot-overlap.png",
    captionJa: "中央ノドの重なり帯 (3.0%) とページ個別切替",
    captionEn: "3.0% center overlap band and per-page manual override",
    noteJa: "ノド際の文字切れを防ぐ重なり領域を半透明帯で確認しながら、1ページ単位で分割・維持・削除を切り替えられます。",
    noteEn: "Preview the overlap band to prevent clipped text near the spine, or override any individual page in one click.",
  },
  logs: {
    src: "assets/shot-batch-logs.png",
    captionJa: "複数PDFの一括処理と詳細判定ログ",
    captionEn: "Multi-PDF batch processing and per-page verdict log",
    noteJa: "複数のPDFをまとめて無劣化で分割し、完了後は Finder / Explorer ボタンから出力ファイルを即座に開けます。",
    noteEn: "Batch-split multiple PDFs losslessly and reveal each output file directly in macOS Finder or Windows Explorer.",
  },
};

function getInitialLang() {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === "ja" || saved === "en") return saved;
  } catch {
    // Ignore storage access errors
  }
  return "ja";
}

function applyLanguage(lang) {
  const normalized = lang === "en" ? "en" : "ja";
  document.documentElement.lang = normalized;

  const nodes = document.querySelectorAll("[data-ja][data-en]");
  for (const node of nodes) {
    node.textContent = normalized === "en" ? node.dataset.en : node.dataset.ja;
  }

  const radios = document.querySelectorAll('input[name="site-lang"]');
  for (const r of radios) {
    r.checked = r.value === normalized;
  }

  try {
    localStorage.setItem(STORAGE_KEY, normalized);
  } catch {
    // Ignore storage access errors
  }

  // Sync active scene caption/note if on the landing page
  const activeSceneRadio = document.querySelector('input[name="hero-scene"]:checked');
  if (activeSceneRadio) {
    renderScene(activeSceneRadio.value, normalized);
  }
}

function renderScene(sceneKey, lang) {
  const scene = SCENES[sceneKey];
  if (!scene) return;
  const img = document.getElementById("stage-img");
  const caption = document.getElementById("stage-caption");
  const note = document.getElementById("stage-note");
  if (img) {
    img.src = scene.src;
    img.alt = lang === "en" ? scene.captionEn : scene.captionJa;
  }
  if (caption) {
    caption.textContent = lang === "en" ? scene.captionEn : scene.captionJa;
  }
  if (note) {
    note.textContent = lang === "en" ? scene.noteEn : scene.noteJa;
  }
}

function wireHeaderScroll() {
  const header = document.querySelector(".site-header");
  if (!header || header.classList.contains("solid")) return;
  const update = () => {
    header.classList.toggle("scrolled", window.scrollY > 12);
  };
  update();
  window.addEventListener("scroll", update, { passive: true });
}

function init() {
  const lang = getInitialLang();
  applyLanguage(lang);

  const langRadios = document.querySelectorAll('input[name="site-lang"]');
  for (const r of langRadios) {
    r.addEventListener("change", () => {
      if (r.checked) applyLanguage(r.value);
    });
  }

  const sceneRadios = document.querySelectorAll('input[name="hero-scene"]');
  for (const r of sceneRadios) {
    r.addEventListener("change", () => {
      if (r.checked) renderScene(r.value, document.documentElement.lang);
    });
  }

  wireHeaderScroll();
}

init();
