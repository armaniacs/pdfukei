// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pdfukei::PdfukeiError;
use pdfukei::ai::openai_compat::{
    AiCommLogger, AiNetworkEvent, CommLogTarget, NetworkReporter, default_comm_log_dir,
};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::clean::{
    CleanMode, CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
    PageCleanOverride, PageDewarpOverride,
};
use pdfukei::cli::{
    build_split_options, ensure_writable_output, file_name_of, find_duplicate_input,
    resolve_batch_output_path,
};
use pdfukei::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use pdfukei::geometry::Rotation;
use pdfukei::ocr::engine::DEFAULT_ENGINE_ID;
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::{ModelDownloadProgress, OcrOptions, build_backend_with_progress};
use pdfukei::pdf_text::{TextEmbedMode, extract_document_text};
use pdfukei::pipeline::{
    RenameAction, commit_document_with_sidecar, extract_ocr_after_split, metadata_pages,
    resolve_output_path, resolve_rename_decision, suggest_metadata_for_pages,
};
use pdfukei::preview::{
    InspectResponseDto, estimate_cleaned_page_dewarp, inspect_pdf_file_with_text_layer,
    render_page_preview_png,
};
use pdfukei::speculative::{
    ScheduleOutcome, SpeculativeKey, SpeculativeManager, SpeculativeResult, SpeculativeStatus,
    run_local_speculative_stage,
};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

/// Fixed destination for issue reports. The frontend cannot override this:
/// `open_issue_report` only accepts a body and always uses this base URL.
pub const ISSUE_NEW_URL: &str = "https://github.com/armaniacs/pdfukei/issues/new";

/// Fixed destination for the official documentation site (GitHub Pages).
/// The frontend cannot override this: `open_homepage` always opens this URL.
pub const HOMEPAGE_URL: &str = "https://armaniacs.github.io/pdfukei/";

/// Encoded-length threshold (bytes of percent-encoded body) for falling back
/// to clipboard copy. Must stay in sync with `MAX_ENCODED_BODY_LENGTH` in
/// `gui/dist/report.js`.
pub const MAX_ENCODED_BODY_LEN: usize = 8000;

/// Measurement of the latest `process_batch` run only. Suggestion previews
/// and other OCR paths never touch it, so the report dialog shows exactly
/// what the last batch processed.
static LAST_BATCH_MEASUREMENT: std::sync::Mutex<Option<pdfukei::ocr::measurement::OcrMeasurement>> =
    std::sync::Mutex::new(None);

/// `encodeURIComponent`-compatible percent-encoding for the issue body.
/// Unescaped set matches JavaScript `encodeURIComponent`:
/// `A-Za-z0-9` plus `- _ . ! ~ * ' ( )`. Everything else (including `&`, `#`,
/// newlines, and multibyte UTF-8) is `%XX`-encoded byte by byte.
pub fn percent_encode_issue_body(input: &str) -> String {
    const UNRESERVED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        if UNRESERVED.contains(b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn build_issue_url(body: &str) -> String {
    format!("{}?body={}", ISSUE_NEW_URL, percent_encode_issue_body(body))
}

pub fn issue_body_too_long(body: &str) -> bool {
    percent_encode_issue_body(body).len() > MAX_ENCODED_BODY_LEN
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenIssueResult {
    opened: bool,
    fallback: bool,
    reason: Option<String>,
}

/// Manual dewarp mesh sent from the GUI (`--dewarp-mesh` equivalent).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiDewarpMesh {
    #[serde(default)]
    top_pts: Vec<[f64; 2]>,
    #[serde(default)]
    bottom_pts: Vec<[f64; 2]>,
    #[serde(default = "default_dewarp_depth")]
    depth_perception: f64,
}

fn default_dewarp_depth() -> f64 {
    pdfukei::clean::DEFAULT_DEWARP_DEPTH
}

impl GuiDewarpMesh {
    fn to_core(&self) -> Result<DewarpMesh, String> {
        let mesh = DewarpMesh {
            top_pts: self.top_pts.clone(),
            bottom_pts: self.bottom_pts.clone(),
            depth_perception: self.depth_perception,
        };
        mesh.validate().map_err(format_gui_error)?;
        Ok(mesh)
    }
}

/// Per-output-page clean override sent from the GUI (`--content-box`,
/// `--no-clean-pages`, `--clean-mode-pages`, `--dewarp-pages`, and
/// `--dewarp-mesh` equivalents).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiCleanPageOverride {
    #[serde(default)]
    content_box: Option<[f64; 4]>,
    #[serde(default)]
    no_clean: bool,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    dewarp_mode: Option<String>,
    #[serde(default)]
    dewarp_mesh: Option<GuiDewarpMesh>,
}

impl GuiCleanPageOverride {
    fn to_core(&self, page: usize) -> Result<PageCleanOverride, String> {
        if page == 0 {
            return Err(format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "clean_page_overrides",
            }));
        }
        let content_box = match self.content_box {
            Some([x0, y0, x1, y1]) => {
                let rect = NormalizedRect { x0, y0, x1, y1 };
                rect.validate().map_err(format_gui_error)?;
                Some(rect)
            }
            None => None,
        };
        let mode = match self.mode.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {
                Some(PageCleanModeOverride::from_str(s).map_err(format_gui_error)?)
            }
            _ => None,
        };
        let dewarp_mode = match self.dewarp_mode.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {
                Some(PageDewarpOverride::from_str(s).map_err(format_gui_error)?)
            }
            _ => None,
        };
        let dewarp_mesh = match &self.dewarp_mesh {
            Some(mesh) => Some(mesh.to_core()?),
            None => None,
        };
        Ok(PageCleanOverride {
            content_box,
            no_clean: self.no_clean,
            mode,
            dewarp_mesh,
            dewarp_mode,
        })
    }
}

/// Scan-cleanup settings sent from the GUI (CLI `--clean` family parity).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiCleanOptions {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    auto_rotate: bool,
    #[serde(default)]
    adaptive_gutter: bool,
    #[serde(default = "default_margin_mode")]
    margin_mode: String,
    #[serde(default)]
    whiten: bool,
    #[serde(default = "default_whiten_strength")]
    whiten_strength: f64,
    #[serde(default)]
    darken_ink: bool,
    #[serde(default = "default_ink_strength")]
    ink_strength: f64,
    #[serde(default)]
    enhance_text: bool,
    #[serde(default = "default_enhance_strength")]
    enhance_strength: f64,
    #[serde(default = "default_true")]
    protect_figures: bool,
    #[serde(default)]
    despeckle: bool,
    #[serde(default = "default_clean_mode")]
    clean_mode: String,
    #[serde(default = "default_clean_dpi")]
    clean_dpi: f32,
    #[serde(default)]
    dewarp: bool,
    #[serde(default = "default_dewarp_depth")]
    dewarp_depth: f64,
    #[serde(default)]
    rotate_pages: BTreeMap<usize, i64>,
    #[serde(default)]
    page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
}

fn default_true() -> bool {
    true
}

fn default_margin_mode() -> String {
    "keep-size".to_string()
}

fn default_whiten_strength() -> f64 {
    0.5
}

fn default_ink_strength() -> f64 {
    pdfukei::clean::DEFAULT_INK_STRENGTH
}

fn default_enhance_strength() -> f64 {
    pdfukei::clean::DEFAULT_ENHANCE_STRENGTH
}

fn default_clean_mode() -> String {
    "auto".to_string()
}

fn default_clean_dpi() -> f32 {
    300.0
}

impl Default for GuiCleanOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_rotate: false,
            adaptive_gutter: false,
            margin_mode: default_margin_mode(),
            whiten: false,
            whiten_strength: default_whiten_strength(),
            darken_ink: false,
            ink_strength: default_ink_strength(),
            enhance_text: false,
            enhance_strength: default_enhance_strength(),
            protect_figures: true,
            despeckle: false,
            clean_mode: default_clean_mode(),
            clean_dpi: default_clean_dpi(),
            dewarp: false,
            dewarp_depth: default_dewarp_depth(),
            rotate_pages: BTreeMap::new(),
            page_overrides: BTreeMap::new(),
        }
    }
}

fn parse_gui_rotate_pages(
    rotate_pages: &BTreeMap<usize, i64>,
) -> Result<BTreeMap<usize, Rotation>, String> {
    let mut parsed = BTreeMap::new();
    for (&page, &deg) in rotate_pages {
        if page == 0 {
            return Err(format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages",
            }));
        }
        if deg.rem_euclid(90) != 0 {
            return Err(format_gui_error(PdfukeiError::InvalidRotatePageSpec(
                format!("{page}:{deg}"),
            )));
        }
        parsed.insert(page, Rotation::from_degrees(deg));
    }
    Ok(parsed)
}

fn parse_gui_page_overrides(
    overrides: &BTreeMap<usize, GuiCleanPageOverride>,
) -> Result<BTreeMap<usize, PageCleanOverride>, String> {
    let mut parsed = BTreeMap::new();
    for (&page, ov) in overrides {
        parsed.insert(page, ov.to_core(page)?);
    }
    Ok(parsed)
}

impl GuiCleanOptions {
    fn to_core(&self) -> Result<CleanOptions, String> {
        let margin_mode =
            MarginMode::from_str(self.margin_mode.trim()).map_err(format_gui_error)?;
        let mode = CleanMode::from_str(self.clean_mode.trim()).map_err(format_gui_error)?;
        let rotate_pages = parse_gui_rotate_pages(&self.rotate_pages)?;
        let page_overrides = parse_gui_page_overrides(&self.page_overrides)?;
        let clean = CleanOptions {
            auto_rotate: self.auto_rotate,
            adaptive_gutter: self.adaptive_gutter,
            // GUI `enabled` mirrors the CLI `--clean` shorthand.
            deskew: self.enabled,
            crop_border: self.enabled,
            unify_margins: self.enabled,
            margin_mode,
            whiten: self.whiten,
            whiten_strength: self.whiten_strength,
            darken_ink: self.darken_ink,
            ink_strength: self.ink_strength,
            enhance_text: self.enhance_text,
            enhance_strength: self.enhance_strength,
            protect_figures: self.protect_figures,
            despeckle: self.despeckle,
            mode,
            dpi: self.clean_dpi,
            dewarp: self.dewarp,
            dewarp_depth: self.dewarp_depth,
            rotate_pages,
            page_overrides,
        };
        clean.validate().map_err(format_gui_error)?;
        Ok(clean)
    }
}

/// Per-file clean overrides (page rotations and per-output-page overrides).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiCleanFileOverrides {
    #[serde(default)]
    rotate_pages: BTreeMap<usize, i64>,
    #[serde(default)]
    page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
}

impl GuiCleanFileOverrides {
    fn apply_to(&self, clean: &mut CleanOptions) -> Result<(), String> {
        clean
            .rotate_pages
            .extend(parse_gui_rotate_pages(&self.rotate_pages)?);
        for (page, core) in parse_gui_page_overrides(&self.page_overrides)? {
            let entry = clean.page_overrides.entry(page).or_default();
            if core.content_box.is_some() {
                entry.content_box = core.content_box;
            }
            if core.no_clean {
                entry.no_clean = true;
            }
            if core.mode.is_some() {
                entry.mode = core.mode;
            }
            if core.dewarp_mode.is_some() {
                entry.dewarp_mode = core.dewarp_mode;
            }
            if core.dewarp_mesh.is_some() {
                entry.dewarp_mesh = core.dewarp_mesh;
            }
        }
        clean.validate().map_err(format_gui_error)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiSplitOptions {
    #[serde(default = "default_direction_mode")]
    direction_mode: String,
    ratio: f64,
    overlap: f64,
    no_visual: bool,
    gutter_threshold: f64,
    #[serde(default)]
    drop_blank_pages: bool,
    #[serde(default)]
    prune_dropped_pages: bool,
    #[serde(default)]
    redact_hidden: bool,
    #[serde(default = "default_split_axis")]
    split_axis: String,
    #[serde(default = "default_vertical_order")]
    vertical_order: String,
    #[serde(default)]
    clean: GuiCleanOptions,
}

fn default_direction_mode() -> String {
    "auto".to_string()
}

fn default_split_axis() -> String {
    "auto".to_string()
}

fn default_vertical_order() -> String {
    "ttb".to_string()
}

/// OCR options for the GUI batch flow (`None` = OCR disabled).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiOcrOptions {
    #[serde(default = "default_ocr_engine")]
    engine: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default = "default_ocr_min_score")]
    min_score: f64,
    #[serde(default)]
    no_split: bool,
    #[serde(default)]
    force_ocr: bool,
    /// Write structured Markdown/HTML OCR sidecars into the output directory.
    #[serde(default)]
    sidecar: bool,
}

fn default_ocr_engine() -> String {
    DEFAULT_ENGINE_ID.to_string()
}

fn default_ocr_min_score() -> f64 {
    0.5
}

impl GuiOcrOptions {
    fn to_core(&self) -> Result<OcrOptions, String> {
        let opts = OcrOptions {
            engine: self.engine.clone(),
            model: self.model.clone(),
            min_score: self.min_score,
            ..OcrOptions::default()
        };
        opts.validate().map_err(format_gui_error)?;
        Ok(opts)
    }
}

/// One OCR engine offered to the GUI dropdowns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcrEngineInfo {
    id: String,
    variants: Vec<String>,
    default_variant: String,
}

#[tauri::command]
fn list_ocr_engines() -> Vec<OcrEngineInfo> {
    pdfukei::ocr::engine::registry()
        .iter()
        .map(|d| OcrEngineInfo {
            id: d.id.to_string(),
            variants: d.variants.iter().map(|v| (*v).to_string()).collect(),
            default_variant: d.default_variant.to_string(),
        })
        .collect()
}

/// AI metadata options for the GUI batch flow (`None` = no suggestions).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiAiOptions {
    #[serde(default = "default_ai_provider")]
    provider: String,
    #[serde(default = "default_heuristic_refine")]
    heuristic_refine: bool,
    #[serde(default)]
    apply_rename: bool,
    #[serde(default)]
    rename_overrides: Option<BTreeMap<String, String>>,
    #[serde(default)]
    ai_base_url: Option<String>,
    #[serde(default)]
    ai_model: Option<String>,
    #[serde(default)]
    ai_api_key_env: Option<String>,
    /// Session-memory API key (never persisted; see `ai_metadata.js`).
    #[serde(default)]
    ai_key_session: Option<String>,
    #[serde(default)]
    ai_timeout_secs: Option<u64>,
    #[serde(default)]
    ai_comm_log: Option<String>,
}

fn default_ai_provider() -> String {
    "auto".to_string()
}

fn default_heuristic_refine() -> bool {
    true
}

fn parse_gui_ai_provider(raw: &str) -> Result<AiProvider, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(AiProvider::Auto),
        "apple" => Ok(AiProvider::Apple),
        "openai-compat" | "openai_compat" | "openai" => Ok(AiProvider::OpenAiCompat),
        "heuristic" => Ok(AiProvider::Heuristic),
        other => Err(format!(
            "AIプロバイダ名が不正です: {other}（auto / apple / heuristic / openai-compat を指定してください）"
        )),
    }
}

/// Live AI-network indicator event (`pdfukei://ai-network-status`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AiNetworkStatusEvent {
    active: bool,
    host: String,
    model: String,
    status: Option<u16>,
}

/// Live progress event for single-file metadata suggestion (`pdfukei://ai-suggest-progress`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AiSuggestProgressEvent {
    active: bool,
    stage: &'static str,
    message: String,
    page_done: Option<usize>,
    page_total: Option<usize>,
}

fn emit_suggest_progress(
    app: Option<&AppHandle>,
    active: bool,
    stage: &'static str,
    message: impl Into<String>,
    page_done: Option<usize>,
    page_total: Option<usize>,
) {
    if let Some(app_handle) = app {
        let _ = app_handle.emit(
            "pdfukei://ai-suggest-progress",
            AiSuggestProgressEvent {
                active,
                stage,
                message: message.into(),
                page_done,
                page_total,
            },
        );
    }
}

fn suggest_infer_stage_message(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::Auto => "AI（オンデバイス）で提案を生成しています…",
        AiProvider::Apple => "Apple Intelligenceで提案を生成しています…",
        AiProvider::OpenAiCompat => "AI（OpenAI互換）で提案を生成しています…",
        AiProvider::Heuristic => "ルールベースで提案を生成しています…",
    }
}

fn format_gui_error(err: PdfukeiError) -> String {
    // Exhaustive on purpose: adding a new PdfukeiError variant must fail to
    // compile here so no GUI error can silently fall through in English.
    match err {
        PdfukeiError::InvalidDirectionMode(raw) => format!("不正な出力順モードです: {raw}"),
        PdfukeiError::InvalidRatio(v) => {
            format!("アスペクト比しきい値は正の数値にしてください ({v})")
        }
        PdfukeiError::InvalidOverlap(v) => {
            format!("重なり割合は 0.0 以上 0.5 未満にしてください ({v})")
        }
        PdfukeiError::InvalidGutterThreshold(v) => {
            format!("ノド判定しきい値は 0 以上の数値にしてください ({v})")
        }
        PdfukeiError::ZeroPageNumber { .. } => "ページ番号は 1 以上で指定してください".to_string(),
        PdfukeiError::ConflictingPageOverride(page) => {
            format!("ページ {page} に複数のページ指定が重複しています")
        }
        PdfukeiError::InvalidPageOverride { page, value } => {
            format!("不正なページ上書き指定です (P.{page}): {value}")
        }
        PdfukeiError::OutputExists { path } => format!(
            "出力ファイル '{}' は既にあります。上書きするには「既存の出力ファイルを上書きする」を有効にしてから実行してください",
            path.display()
        ),
        PdfukeiError::OutputSameAsInput { path } => format!(
            "入力ファイル '{}' と同じ場所には出力できません（原本を保護するため処理を中止しました）",
            path.display()
        ),
        PdfukeiError::DuplicateInput { path } => format!(
            "同じ入力ファイルが複数指定されています: '{}'（各ファイルは1回だけ指定してください）",
            path.display()
        ),
        PdfukeiError::Io { path, source } => {
            format!("PDF '{}' を読み込めませんでした: {source}", path.display())
        }
        PdfukeiError::PdfParse(source) => {
            format!("入力PDFを解析できませんでした: {source}")
        }
        PdfukeiError::PdfSave { path, source } => {
            format!(
                "出力PDF '{}' を保存できませんでした: {source}",
                path.display()
            )
        }
        PdfukeiError::PdfStructure(msg) => format!("PDFの構造が不正です: {msg}"),
        PdfukeiError::EmptyPdf => "入力PDFにはページがありません".to_string(),
        PdfukeiError::AllPagesDropped => {
            "すべてのページが削除され、出力するページがありません".to_string()
        }
        PdfukeiError::MultipleInputsWithSingleOutput => {
            "複数の入力ファイルには単一の出力先を指定できません（出力フォルダーを指定してください）"
                .to_string()
        }
        PdfukeiError::ApplyRenameWithoutSuggest => {
            "ファイル名の自動変更を使うには、メタデータ提案を有効にしてください".to_string()
        }
        PdfukeiError::PageOutOfRange { page, total } => {
            format!("ページ {page} は存在しません（全 {total} ページ）")
        }
        PdfukeiError::VisualRender(msg) => format!("プレビューの描画に失敗しました: {msg}"),
        PdfukeiError::InvalidOcrModel(v) => {
            format!("OCRモデル名が不正です: {v}（small / medium を指定してください）")
        }
        PdfukeiError::InvalidOcrMinScore(v) => {
            format!("OCR信頼度のしきい値は 0.0〜1.0 の範囲で指定してください（{v}）")
        }
        PdfukeiError::UnknownOcrEngine { id, available } => {
            format!("このビルドではOCRエンジン「{id}」を利用できません（利用可能: {available}）")
        }
        PdfukeiError::UnsupportedOcrModel {
            engine,
            variant,
            supported,
        } => format!(
            "OCRエンジン「{engine}」はモデル「{variant}」に対応していません（対応モデル: {supported}）"
        ),
        PdfukeiError::OcrModel(msg) => format!(
            "OCRモデルの準備に失敗しました: {}",
            msg.replace("--ocr-model-dir", "モデルフォルダーの指定")
        ),
        PdfukeiError::OcrInference(msg) => {
            format!("OCR処理に失敗しました: {msg}")
        }
        PdfukeiError::TransparentText(msg) => {
            format!("透明テキストの埋め込みに失敗しました: {msg}")
        }
        PdfukeiError::AiMetadata(msg) => {
            format!("AIメタデータの生成に失敗しました: {msg}")
        }
        PdfukeiError::Redact(msg) => format!("非表示側のデータを除去できません: {msg}"),
        PdfukeiError::InvalidWhitenStrength(v) => {
            format!("背景白地化の強さは 0.0〜1.0 の範囲で指定してください ({v})")
        }
        PdfukeiError::InvalidInkStrength(v) => {
            format!("文字濃度補正の強さは 0.0〜1.0 の範囲で指定してください ({v})")
        }
        PdfukeiError::InvalidEnhanceStrength(v) => {
            format!("文字の明瞭化の強さは 0.0〜1.0 の範囲で指定してください ({v})")
        }
        PdfukeiError::InvalidCleanDpi(v) => {
            format!("清書の解像度は 72〜600 DPI の範囲で指定してください ({v})")
        }
        PdfukeiError::InvalidMarginMode(raw) => format!("不正な余白モードです: {raw}"),
        PdfukeiError::InvalidCleanMode(raw) => format!("不正な清書モードです: {raw}"),
        PdfukeiError::InvalidRotatePageSpec(raw) => format!("不正なページ回転指定です: {raw}"),
        PdfukeiError::InvalidContentBoxSpec(raw) => format!("不正な版面範囲の指定です: {raw}"),
        PdfukeiError::InvalidCleanModePageSpec(raw) => {
            format!("不正なページ別清書モード指定です: {raw}")
        }
        PdfukeiError::InvalidDewarpMeshSpec(raw) => {
            format!("不正な湾曲補正メッシュの指定です: {raw}")
        }
        PdfukeiError::InvalidDewarpDepth(v) => {
            format!("湾曲補正の奥行き係数は 0.5〜5.0 の範囲で指定してください ({v})")
        }
        PdfukeiError::InvalidDewarpPageSpec(raw) => {
            format!("不正なページ別湾曲補正の指定です: {raw}")
        }
        PdfukeiError::CleanCancelled => "清書処理がキャンセルされました".to_string(),
        PdfukeiError::CleanEncode(msg) => {
            format!("清書画像の出力エンコードに失敗しました: {msg}")
        }
        PdfukeiError::Sidecar(msg) => {
            format!("OCR補助テキストの出力に失敗しました: {msg}")
        }
        PdfukeiError::Speculative(msg) => {
            format!("バックグラウンド処理に失敗しました: {msg}")
        }
    }
}

fn parse_page_overrides(
    raw: Option<BTreeMap<usize, String>>,
) -> Result<BTreeMap<usize, PageOverride>, String> {
    let mut out = BTreeMap::new();
    let Some(map) = raw else {
        return Ok(out);
    };
    for (page, val) in map {
        if page == 0 {
            return Err(format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "page_overrides",
            }));
        }
        if val == "auto" {
            continue;
        }
        let parsed = PageOverride::from_str(&val).map_err(|()| {
            format_gui_error(PdfukeiError::InvalidPageOverride {
                page,
                value: val.clone(),
            })
        })?;
        out.insert(page, parsed);
    }
    Ok(out)
}

impl GuiSplitOptions {
    fn to_core(
        &self,
        page_overrides: BTreeMap<usize, PageOverride>,
    ) -> Result<SplitOptions, String> {
        let direction_mode =
            DirectionMode::from_str(&self.direction_mode).map_err(format_gui_error)?;
        let mut options = build_split_options(
            direction_mode,
            self.ratio,
            self.overlap,
            self.no_visual,
            self.gutter_threshold,
            self.drop_blank_pages,
            self.prune_dropped_pages,
            self.redact_hidden,
            page_overrides,
        )
        .map_err(format_gui_error)?;
        options.split_axis = SplitAxisMode::from_str(&self.split_axis)
            .map_err(|()| format!("invalid splitAxis: {}", self.split_axis))?;
        options.vertical_order = VerticalOrder::from_str(&self.vertical_order)
            .map_err(|()| format!("invalid verticalOrder: {}", self.vertical_order))?;
        options.clean = self.clean.to_core()?;
        options.validate().map_err(format_gui_error)?;
        Ok(options)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewResponse {
    page_number: usize,
    width: u32,
    height: u32,
    page_width_pt: f64,
    page_height_pt: f64,
    data_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    file_index: usize,
    total_files: usize,
    page_done: Option<usize>,
    page_total: Option<usize>,
    percent: u8,
    file_path: String,
    file_name: String,
    stage: &'static str,
    message: String,
}

/// Compute overall batch progress percentage (`0..=100`) accounting for both
/// completed files (`idx`) and intra-file stage/page progress.
///
/// Only terminal stages (`"done"`, `"error"`) may reach `100%`; in-flight
/// stages (`"processing"`, `"ocr"`, `"ai"`) are capped at `99%` so a single-file
/// job never falsely displays `100%` while pages are still being OCR'd.
fn compute_progress_percent(
    idx: usize,
    total_files: usize,
    stage: &str,
    page_done: Option<usize>,
    page_total: Option<usize>,
) -> u8 {
    if total_files == 0 {
        return 0;
    }
    let (in_file, cap): (f64, u8) = match stage {
        "done" | "error" => (1.0, 100),
        "ocr" | "model" => {
            let frac = match (page_done, page_total) {
                (Some(done), Some(total)) if total > 0 => (done.min(total) as f64) / (total as f64),
                _ => 0.0,
            };
            (frac, 99)
        }
        "ai" | "save" => (1.0, 99),
        _ => (0.0, 99),
    };
    let ratio = ((idx as f64) + in_file) / (total_files as f64);
    let pct = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
    pct.min(cap)
}

/// Denominator of the `page_done`/`page_total` pair that encodes model download progress.
const MODEL_PROGRESS_UNITS: usize = 1000;

/// Overall model download fraction over all pinned files, as `0..=MODEL_PROGRESS_UNITS`.
fn model_download_units(p: &ModelDownloadProgress) -> usize {
    let within_file = match p.bytes_total {
        Some(total) if total > 0 => (p.bytes_done as f64 / total as f64).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let fraction = if p.file_count == 0 {
        0.0
    } else {
        ((p.file_index as f64 + within_file) / p.file_count as f64).clamp(0.0, 1.0)
    };
    (fraction * MODEL_PROGRESS_UNITS as f64).round() as usize
}

fn format_model_download_message(
    idx: usize,
    total_files: usize,
    p: &ModelDownloadProgress,
) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mut detail = format!("{}/{}ファイル", p.file_index + 1, p.file_count);
    if let Some(total) = p.bytes_total {
        detail.push_str(&format!(
            "・{:.1}/{:.1} MB",
            p.bytes_done as f64 / MIB,
            total as f64 / MIB
        ));
    }
    if total_files > 1 {
        format!(
            "OCRモデルを取得中 ({}/{total_files}件・{detail}): {}",
            idx + 1,
            p.file_name
        )
    } else {
        format!("OCRモデルを取得中 ({detail}): {}", p.file_name)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileProcessResult {
    input_path: String,
    output_path: Option<String>,
    file_name: String,
    ok: bool,
    error: Option<String>,
    input_pages: usize,
    output_pages: usize,
    split_count: usize,
    effective_rtl: bool,
    direction_reason: String,
    logs: Vec<String>,
    metadata: Option<MetadataSuggestion>,
}

impl FileProcessResult {
    fn failed(input_path: String, file_name: String, error: String) -> Self {
        Self {
            input_path,
            output_path: None,
            file_name,
            ok: false,
            error: Some(error),
            input_pages: 0,
            output_pages: 0,
            split_count: 0,
            effective_rtl: false,
            direction_reason: String::new(),
            logs: Vec::new(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchResponse {
    total_files: usize,
    succeeded: usize,
    failed: usize,
    results: Vec<FileProcessResult>,
}

/// Shared inspection path for the Tauri command and backend tests: one file
/// read and one parse feed both the inspection DTO and the text-layer summary.
fn inspect_pdf_impl(path: String, core_opts: &SplitOptions) -> Result<InspectResponseDto, String> {
    let p = PathBuf::from(&path);
    let inspected =
        inspect_pdf_file_with_text_layer(&p, core_opts).map_err(|e| format!("{e:#}"))?;
    Ok(InspectResponseDto::new(
        path,
        file_name_of(&p),
        &inspected.inspection,
        inspected.text_layer,
    ))
}

#[tauri::command]
async fn inspect_pdf_file(
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<InspectResponseDto, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(clean_overrides) = clean_overrides {
        clean_overrides.apply_to(&mut core_opts.clean)?;
    }
    tauri::async_runtime::spawn_blocking(move || inspect_pdf_impl(path, &core_opts))
        .await
        .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn render_page_preview(
    path: String,
    page_number: usize,
    max_width: Option<f32>,
) -> Result<PreviewResponse, String> {
    let target_w = max_width.unwrap_or(960.0);
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let rendered =
            render_page_preview_png(&p, page_number, target_w).map_err(|e| format!("{e:#}"))?;
        let b64 = BASE64.encode(&rendered.png_bytes);
        Ok(PreviewResponse {
            page_number,
            width: rendered.width,
            height: rendered.height,
            page_width_pt: rendered.width_pt,
            page_height_pt: rendered.height_pt,
            data_url: format!("data:image/png;base64,{b64}"),
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[derive(Clone)]
struct SpeculativeState {
    manager: Arc<SpeculativeManager>,
}

fn build_speculative_inputs(
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<(SplitOptions, Option<OcrOptions>), String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(clean_overrides) = clean_overrides {
        clean_overrides.apply_to(&mut core_opts.clean)?;
    }
    let local_ocr = match ocr {
        Some(gui_ocr) => {
            let core = gui_ocr.to_core()?;
            core_opts.no_split = gui_ocr.no_split;
            Some(core)
        }
        None => None,
    };
    Ok((core_opts, local_ocr))
}

fn schedule_speculative_impl(
    manager: &SpeculativeManager,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
) -> Result<String, String> {
    // AI provider settings are validated for parity but never used here:
    // speculative work is strictly local (no network / no model downloads).
    if let Some(ai_opts) = ai {
        let _ = parse_gui_ai_provider(&ai_opts.provider)?;
    }
    let (core_opts, local_ocr) =
        build_speculative_inputs(options, page_overrides, clean_overrides, ocr)?;
    let path_buf = PathBuf::from(&path);
    let key =
        SpeculativeKey::new(&path_buf, &core_opts, local_ocr.as_ref()).map_err(format_gui_error)?;
    let outcome = manager.schedule(key, move |cancel| {
        let raw = std::fs::read(&path_buf).map_err(|source| PdfukeiError::Io {
            path: path_buf.clone(),
            source,
        })?;
        run_local_speculative_stage(raw, &core_opts, local_ocr.as_ref(), cancel)
    });
    Ok(match outcome {
        ScheduleOutcome::Started => "started",
        ScheduleOutcome::AlreadyRunning => "running",
        ScheduleOutcome::AlreadyCached => "ready",
    }
    .to_string())
}

fn speculative_status_impl(
    manager: &SpeculativeManager,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<String, String> {
    let (core_opts, local_ocr) =
        build_speculative_inputs(options, page_overrides, clean_overrides, ocr)?;
    let path_buf = PathBuf::from(&path);
    let key =
        SpeculativeKey::new(&path_buf, &core_opts, local_ocr.as_ref()).map_err(format_gui_error)?;
    Ok(match manager.status(&key) {
        SpeculativeStatus::Missing => "missing",
        SpeculativeStatus::Running => "running",
        SpeculativeStatus::Ready => "ready",
    }
    .to_string())
}

#[tauri::command]
fn schedule_speculative_job(
    speculative: State<'_, SpeculativeState>,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
) -> Result<String, String> {
    schedule_speculative_impl(
        &speculative.manager,
        path,
        options,
        page_overrides,
        clean_overrides,
        ocr,
        ai,
    )
}

#[tauri::command]
fn get_speculative_status(
    speculative: State<'_, SpeculativeState>,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    ocr: Option<GuiOcrOptions>,
) -> Result<String, String> {
    speculative_status_impl(
        &speculative.manager,
        path,
        options,
        page_overrides,
        clean_overrides,
        ocr,
    )
}

#[tauri::command]
fn cancel_speculative_job(speculative: State<'_, SpeculativeState>, path: String) -> usize {
    speculative.manager.cancel_and_remove_file(Path::new(&path))
}

#[tauri::command]
fn cancel_speculative_job_all(speculative: State<'_, SpeculativeState>) {
    speculative.manager.cancel_all_and_clear();
}

fn render_cleaned_pages_preview_impl(
    manager: &SpeculativeManager,
    path: &Path,
    output_page_numbers: &[usize],
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: f32,
) -> Result<Vec<PreviewResponse>, String> {
    if output_page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(clean_overrides) = clean_overrides {
        clean_overrides.apply_to(&mut core_opts.clean)?;
    }
    let key = SpeculativeKey::new(path, &core_opts, None).ok();
    let mut slots: Vec<Option<PreviewResponse>> = vec![None; output_page_numbers.len()];
    let mut missing: Vec<(usize, usize)> = Vec::new();
    for (pos, &output_page_number) in output_page_numbers.iter().enumerate() {
        if let Some(ref k) = key
            && let Some(cached) = manager.render_cached_preview(k, output_page_number, max_width)
        {
            let rendered = cached.map_err(|e| format!("{:#}", format_gui_error(e)))?;
            slots[pos] = Some(preview_response_from_rendered(output_page_number, rendered));
        } else {
            missing.push((pos, output_page_number));
        }
    }
    if !missing.is_empty() {
        let missing_nums: Vec<usize> = missing.iter().map(|&(_, num)| num).collect();
        let rendered_list = pdfukei::preview::render_cleaned_pages_preview_png(
            path,
            &missing_nums,
            &core_opts,
            max_width,
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
        for ((pos, output_page_number), rendered) in missing.into_iter().zip(rendered_list) {
            slots[pos] = Some(preview_response_from_rendered(output_page_number, rendered));
        }
    }
    Ok(slots.into_iter().flatten().collect())
}

fn preview_response_from_rendered(
    output_page_number: usize,
    rendered: pdfukei::preview::RenderedPreview,
) -> PreviewResponse {
    let b64 = BASE64.encode(&rendered.png_bytes);
    PreviewResponse {
        page_number: output_page_number,
        width: rendered.width,
        height: rendered.height,
        page_width_pt: rendered.width_pt,
        page_height_pt: rendered.height_pt,
        data_url: format!("data:image/png;base64,{b64}"),
    }
}

#[tauri::command]
async fn render_cleaned_page_preview(
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<PreviewResponse, String> {
    let target_w = max_width.unwrap_or(960.0);
    let manager = Arc::clone(&speculative.manager);
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let mut responses = render_cleaned_pages_preview_impl(
            &manager,
            &p,
            &[output_page_number],
            options,
            page_overrides,
            clean_overrides,
            target_w,
        )?;
        responses
            .pop()
            .ok_or_else(|| "Preview rendering returned no page".to_string())
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn render_cleaned_pages_preview(
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_numbers: Vec<usize>,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<Vec<PreviewResponse>, String> {
    let target_w = max_width.unwrap_or(960.0);
    let manager = Arc::clone(&speculative.manager);
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        render_cleaned_pages_preview_impl(
            &manager,
            &p,
            &output_page_numbers,
            options,
            page_overrides,
            clean_overrides,
            target_w,
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// One-page dewarp mesh/curvature estimate for the GUI mesh editor.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DewarpMeshOut {
    top_pts: Vec<[f64; 2]>,
    bottom_pts: Vec<[f64; 2]>,
    depth_perception: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DewarpEstimateResponse {
    status: pdfukei::clean::DewarpStatus,
    curvature: Option<f64>,
    mesh: Option<DewarpMeshOut>,
}

#[tauri::command]
async fn estimate_dewarp_mesh(
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<DewarpEstimateResponse, String> {
    tauri::async_runtime::spawn_blocking(move || {
        estimate_dewarp_mesh_impl(
            path,
            output_page_number,
            options,
            page_overrides,
            clean_overrides,
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

fn estimate_dewarp_mesh_impl(
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
) -> Result<DewarpEstimateResponse, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(clean_overrides) = clean_overrides {
        clean_overrides.apply_to(&mut core_opts.clean)?;
    }
    let info = estimate_cleaned_page_dewarp(Path::new(&path), output_page_number, &core_opts)
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    Ok(DewarpEstimateResponse {
        status: info.status,
        curvature: info.curvature,
        mesh: info.mesh.map(|mesh| DewarpMeshOut {
            top_pts: mesh.top_pts,
            bottom_pts: mesh.bottom_pts,
            depth_perception: mesh.depth_perception,
        }),
    })
}

/// Reject duplicate batch inputs with the same identity rule as the CLI
/// (exact, relative/absolute, and symlink duplicates).
fn validate_batch_inputs(files: &[String]) -> Result<(), String> {
    let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    match find_duplicate_input(&paths) {
        Some(path) => Err(format_gui_error(PdfukeiError::DuplicateInput { path })),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn process_batch(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    files: Vec<String>,
    output_dir: Option<String>,
    options: GuiSplitOptions,
    file_overrides: Option<BTreeMap<String, BTreeMap<usize, String>>>,
    clean_file_overrides: Option<BTreeMap<String, GuiCleanFileOverrides>>,
    force: Option<bool>,
    ocr: Option<GuiOcrOptions>,
    ai: Option<GuiAiOptions>,
    force_ocr_overrides: Option<BTreeMap<String, bool>>,
) -> Result<BatchResponse, String> {
    // Validate base options upfront.
    let _ = options.to_core(BTreeMap::new())?;
    if let Some(ref ocr_opts) = ocr {
        let _ = ocr_opts.to_core()?;
    }
    if let Some(ref ai_opts) = ai {
        let _ = parse_gui_ai_provider(&ai_opts.provider)?;
    }
    validate_batch_inputs(&files)?;
    let force = force.unwrap_or(false);
    let out_dir_path = output_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let all_overrides = file_overrides.unwrap_or_default();
    let all_clean_overrides = clean_file_overrides.unwrap_or_default();
    let speculative_manager = Arc::clone(&speculative.manager);

    tauri::async_runtime::spawn_blocking(move || {
        let total_files = files.len();
        let mut results = Vec::with_capacity(total_files);
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut used_names = std::collections::HashSet::new();
        let mut measurement: Option<pdfukei::ocr::measurement::OcrMeasurement> = None;

        for (idx, file_str) in files.into_iter().enumerate() {
            let input_path = PathBuf::from(&file_str);
            let file_name = file_name_of(&input_path);

            let per_file_ov = match parse_page_overrides(all_overrides.get(&file_str).cloned()) {
                Ok(ov) => ov,
                Err(err_msg) => {
                    failed += 1;
                    emit_progress(
                        &app,
                        idx,
                        total_files,
                        &file_str,
                        &file_name,
                        "error",
                        format!("失敗: {file_name}: {err_msg}"),
                    );
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                    continue;
                }
            };

            let mut core_opts = match options.to_core(per_file_ov) {
                Ok(o) => o,
                Err(err_msg) => {
                    failed += 1;
                    emit_progress(
                        &app,
                        idx,
                        total_files,
                        &file_str,
                        &file_name,
                        "error",
                        format!("失敗: {file_name}: {err_msg}"),
                    );
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                    continue;
                }
            };
            if let Some(clean_ov) = all_clean_overrides.get(&file_str)
                && let Err(err_msg) = clean_ov.apply_to(&mut core_opts.clean)
            {
                failed += 1;
                emit_progress(
                    &app,
                    idx,
                    total_files,
                    &file_str,
                    &file_name,
                    "error",
                    format!("失敗: {file_name}: {err_msg}"),
                );
                results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                continue;
            }

            match process_single_file(
                &app,
                &speculative_manager,
                &input_path,
                &file_str,
                &file_name,
                core_opts,
                out_dir_path.as_deref(),
                idx,
                total_files,
                ocr.as_ref(),
                ai.as_ref(),
                force,
                force_ocr_overrides.as_ref(),
                &mut used_names,
                &mut measurement,
            ) {
                Ok(FileSuccess {
                    output_path,
                    report,
                    metadata,
                    mut logs,
                }) => {
                    succeeded += 1;
                    if let Some(ref meta) = metadata {
                        logs.push(format!(
                            "AI提案: {} [{}] ({})",
                            meta.suggestion.suggested_filename,
                            meta.suggestion.category,
                            meta.suggestion.provider_used
                        ));
                    }
                    let mut message = format!(
                        "完了: {} ({}p -> {}p, {}見開き分割)",
                        file_name, report.input_pages, report.output_pages, report.split_count
                    );
                    if let Some(ref meta) = metadata
                        && meta.renamed
                    {
                        message.push_str(&format!(" -> {}", meta.output_path));
                    }
                    emit_progress(
                        &app,
                        idx,
                        total_files,
                        &file_str,
                        &file_name,
                        "done",
                        message,
                    );
                    results.push(FileProcessResult {
                        input_path: file_str,
                        output_path: Some(output_path),
                        file_name,
                        ok: true,
                        error: None,
                        input_pages: report.input_pages,
                        output_pages: report.output_pages,
                        split_count: report.split_count,
                        effective_rtl: report.effective_rtl,
                        direction_reason: report.direction_reason,
                        logs,
                        metadata: metadata.map(|m| m.suggestion),
                    });
                }
                Err(err_msg) => {
                    failed += 1;
                    emit_progress(
                        &app,
                        idx,
                        total_files,
                        &file_str,
                        &file_name,
                        "error",
                        format!("失敗: {file_name}: {err_msg}"),
                    );
                    results.push(FileProcessResult::failed(file_str, file_name, err_msg));
                }
            }
        }

        *LAST_BATCH_MEASUREMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = measurement;
        Ok(BatchResponse {
            total_files,
            succeeded,
            failed,
            results,
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// Outcome of one successfully processed file (internal).
struct FileSuccess {
    output_path: String,
    report: pdfukei::splitter::SplitReport,
    metadata: Option<FileMetadata>,
    logs: Vec<String>,
}

/// Suggestion attached to a processed file (internal).
struct FileMetadata {
    suggestion: MetadataSuggestion,
    output_path: String,
    renamed: bool,
}

fn emit_progress(
    app: &AppHandle,
    idx: usize,
    total_files: usize,
    file_str: &str,
    file_name: &str,
    stage: &'static str,
    message: String,
) {
    emit_progress_with_pages(
        app,
        idx,
        total_files,
        None,
        None,
        file_str,
        file_name,
        stage,
        message,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_progress_with_pages(
    app: &AppHandle,
    idx: usize,
    total_files: usize,
    page_done: Option<usize>,
    page_total: Option<usize>,
    file_str: &str,
    file_name: &str,
    stage: &'static str,
    message: String,
) {
    let percent = compute_progress_percent(idx, total_files, stage, page_done, page_total);
    let _ = app.emit(
        "pdfukei://progress",
        ProgressEvent {
            file_index: idx + 1,
            total_files,
            page_done,
            page_total,
            percent,
            file_path: file_str.to_string(),
            file_name: file_name.to_string(),
            stage,
            message,
        },
    );
}

/// Effective embed mode for one file: per-file override wins, else global flag.
fn resolve_text_mode(
    global_force_ocr: Option<bool>,
    overrides: Option<&BTreeMap<String, bool>>,
    file_str: &str,
) -> TextEmbedMode {
    let force = overrides
        .and_then(|m| m.get(file_str))
        .copied()
        .unwrap_or(global_force_ocr.unwrap_or(false));
    TextEmbedMode::from(force)
}

/// Destination directory for GUI OCR sidecars (output dir when chosen, else
/// the input's own directory, matching the default output PDF location).
fn gui_sidecar_output_dir(
    input_path: &Path,
    out_dir: Option<&Path>,
    ocr: Option<&GuiOcrOptions>,
) -> Option<PathBuf> {
    let ocr = ocr?;
    if !ocr.sidecar {
        return None;
    }
    if let Some(dir) = out_dir {
        return Some(dir.to_path_buf());
    }
    match input_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => Some(parent.to_path_buf()),
        _ => Some(PathBuf::from(".")),
    }
}

/// Validate the default output path before consuming a speculative cache entry.
/// AI rename can change the destination later, so that path defers the check.
fn pre_cache_ensure_writable(
    input_path: &Path,
    default_output: &Path,
    force: bool,
    ai_present: bool,
) -> std::result::Result<(), PdfukeiError> {
    if ai_present {
        Ok(())
    } else {
        ensure_writable_output(input_path, default_output, force)
    }
}

#[allow(clippy::too_many_arguments)]
fn process_single_file(
    app: &AppHandle,
    speculative: &SpeculativeManager,
    input_path: &Path,
    file_str: &str,
    file_name: &str,
    core_opts: SplitOptions,
    out_dir: Option<&Path>,
    idx: usize,
    total_files: usize,
    ocr: Option<&GuiOcrOptions>,
    ai: Option<&GuiAiOptions>,
    force: bool,
    force_ocr_overrides: Option<&BTreeMap<String, bool>>,
    used_names: &mut std::collections::HashSet<String>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<FileSuccess, String> {
    let mut core_opts = core_opts;
    let local_ocr_options = match ocr {
        Some(ocr_opts_gui) => {
            core_opts.no_split = ocr_opts_gui.no_split;
            Some(ocr_opts_gui.to_core()?)
        }
        None => None,
    };
    let default_output = resolve_batch_output_path(input_path, out_dir);
    let sidecar_dir = gui_sidecar_output_dir(input_path, out_dir, ocr);
    if let Some(ref dir) = sidecar_dir {
        pdfukei::ocr::sidecar::validate_sidecar_output(input_path, dir, force)
            .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    }
    // Check the default output guard before consuming a speculative result
    // when no AI rename can change the final destination.
    pre_cache_ensure_writable(input_path, &default_output, force, ai.is_some())
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;

    emit_progress(
        app,
        idx,
        total_files,
        file_str,
        file_name,
        "processing",
        format!("処理中 ({}/{}): {}", idx + 1, total_files, file_name),
    );

    // Reuse a ready speculative result or join an in-progress job for the
    // same fingerprint; otherwise run the normal in-memory split.
    let mut precomputed_ocr = None;
    let mut consumed_cache: Option<(SpeculativeKey, usize)> = None;
    let (mut doc, report) =
        match SpeculativeKey::new(input_path, &core_opts, local_ocr_options.as_ref())
            .ok()
            .and_then(|key| speculative.take_or_join(&key).map(|res| (key, res)))
        {
            Some((key, Ok(result))) => {
                let SpeculativeResult {
                    document,
                    report,
                    ocr,
                    approx_bytes,
                } = result;
                precomputed_ocr = ocr;
                consumed_cache = Some((key, approx_bytes));
                (document, report)
            }
            _ => {
                let raw = std::fs::read(input_path)
                    .map_err(|e| format!("入力ファイルを読み込めませんでした: {e}"))?;
                split_pdf_bytes(raw, &core_opts)
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?
            }
        };

    // OCR extraction + transparent-text embedding.
    let mut ocr_result = None;
    if ocr.is_some() {
        let ocr_options = local_ocr_options
            .as_ref()
            .cloned()
            .ok_or_else(|| "OCR options were not initialized".to_string())?;
        let extracted_result: Result<_, String> = if let Some(precomputed) = precomputed_ocr.take()
        {
            Ok(precomputed)
        } else {
            (|| {
                let app_handle = app.clone();
                let file_label = file_name.to_string();
                let mut backend = build_backend_with_progress(
                    &ocr_options,
                    Some(&|p: &ModelDownloadProgress| {
                        emit_progress_with_pages(
                            &app_handle,
                            idx,
                            total_files,
                            Some(model_download_units(p)),
                            Some(MODEL_PROGRESS_UNITS),
                            file_str,
                            &file_label,
                            "model",
                            format_model_download_message(idx, total_files, p),
                        );
                    }),
                )
                .map_err(format_gui_error)?;
                let progress = |done: usize, total: usize| {
                    let message = if total_files > 1 {
                        format!(
                            "OCR処理中 ({}/{total_files}件・{done}/{total}ページ): {file_label}",
                            idx + 1
                        )
                    } else {
                        format!("OCR処理中 ({done}/{total}ページ): {file_label}")
                    };
                    emit_progress_with_pages(
                        &app_handle,
                        idx,
                        total_files,
                        Some(done),
                        Some(total),
                        file_str,
                        &file_label,
                        "ocr",
                        message,
                    );
                };
                extract_ocr_after_split(
                    &mut doc,
                    &report.output_layout,
                    &ocr_options,
                    &mut *backend,
                    Some(&progress),
                    ocr_measurement,
                )
                .map_err(|e| format!("{:#}", format_gui_error(e)))
            })()
        };
        let extracted = match extracted_result {
            Ok(extracted) => extracted,
            Err(msg) => {
                if let Some((key, approx_bytes)) = consumed_cache.take() {
                    speculative.restore_cached(
                        key,
                        SpeculativeResult::with_approx_bytes(
                            doc,
                            report,
                            ocr_result.take().or(precomputed_ocr.take()),
                            approx_bytes,
                        ),
                    );
                }
                return Err(msg);
            }
        };
        ocr_result = Some(extracted);
    }
    // Metadata suggestion (optional). Validation/rename/AI failures restore
    // the consumed speculative result so a retry can reuse it.
    let mut metadata: Option<FileMetadata> = None;
    if let Some(ai_opts) = ai {
        let ai_result: Result<FileMetadata, String> = (|| {
            let provider = parse_gui_ai_provider(&ai_opts.provider)?;
            let pages = metadata_pages(ocr_result.as_ref(), &doc);
            emit_progress(
                app,
                idx,
                total_files,
                file_str,
                file_name,
                "ai",
                format!("AI提案を生成中: {file_name}"),
            );
            let request = SuggestionRequest {
                provider,
                heuristic_refine: ai_opts.heuristic_refine,
                openai: matches!(provider, AiProvider::OpenAiCompat).then(|| {
                    build_openai_request(
                        app,
                        ai_opts.ai_base_url.clone(),
                        ai_opts.ai_model.clone(),
                        ai_opts.ai_api_key_env.clone(),
                        ai_opts.ai_key_session.clone(),
                        ai_opts.ai_timeout_secs,
                        ai_opts.ai_comm_log.clone(),
                        file_name,
                    )
                }),
            };
            let suggestion =
                suggest_metadata_for_pages(&pages, &request).map_err(format_gui_error)?;
            let rename_override = ai_opts
                .rename_overrides
                .as_ref()
                .and_then(|m| m.get(file_str))
                .map(String::as_str);
            let action = resolve_batch_name(
                rename_override,
                Some(suggestion.suggested_filename.as_str()),
                ai_opts.apply_rename,
            );
            let (resolved_output, renamed) =
                resolve_output_path(input_path, &default_output, action, used_names, force)
                    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
            let output_path = resolved_output.to_string_lossy().to_string();
            Ok(FileMetadata {
                suggestion,
                output_path,
                renamed,
            })
        })();
        match ai_result {
            Ok(meta) => metadata = Some(meta),
            Err(msg) => {
                if let Some((key, approx_bytes)) = consumed_cache.take() {
                    speculative.restore_cached(
                        key,
                        SpeculativeResult::with_approx_bytes(
                            doc,
                            report,
                            ocr_result.take().or(precomputed_ocr.take()),
                            approx_bytes,
                        ),
                    );
                }
                return Err(msg);
            }
        }
    }

    let final_output = match metadata.as_ref() {
        Some(meta) if meta.renamed => PathBuf::from(&meta.output_path),
        _ => default_output,
    };
    if let Err(err) = ensure_writable_output(input_path, &final_output, force) {
        if let Some((key, approx_bytes)) = consumed_cache.take() {
            speculative.restore_cached(
                key,
                SpeculativeResult::with_approx_bytes(
                    doc,
                    report,
                    ocr_result.take().or(precomputed_ocr.take()),
                    approx_bytes,
                ),
            );
        }
        return Err(format!("{:#}", format_gui_error(err)));
    }
    emit_progress(
        app,
        idx,
        total_files,
        file_str,
        file_name,
        "save",
        format!("出力PDFを保存しています: {file_name}"),
    );
    let sidecar_paths = commit_document_with_sidecar(
        input_path,
        &final_output,
        &mut doc,
        &report,
        ocr_result.as_ref(),
        metadata.as_ref().map(|m| &m.suggestion),
        resolve_text_mode(
            ocr.as_ref().map(|o| o.force_ocr),
            force_ocr_overrides,
            file_str,
        ),
        sidecar_dir.as_deref(),
        force,
    )
    .map_err(|e| format!("{:#}", format_gui_error(e)))?;

    let mut logs = Vec::with_capacity(report.detections.len() + 3);
    logs.push(format!("Direction: {}", report.direction_reason));
    logs.extend(report.detections.iter().map(|d| d.format_log()));
    if let Some(ref ocr) = ocr_result {
        logs.push(format!(
            "OCR: {}行を抽出 (モデル={}, 信頼度しきい値={})",
            ocr.total_lines, ocr.model, ocr.min_score
        ));
    }
    if let Some(ref sidecar) = sidecar_paths {
        logs.push(format!(
            "OCR sidecar: {} , {}",
            sidecar.markdown.display(),
            sidecar.html.display()
        ));
    }

    Ok(FileSuccess {
        output_path: final_output.to_string_lossy().to_string(),
        report,
        metadata,
        logs,
    })
}

/// Adapter over the shared core rename decision (kept for local tests/callers).
fn resolve_batch_name(
    override_name: Option<&str>,
    suggested: Option<&str>,
    apply_rename: bool,
) -> RenameAction {
    resolve_rename_decision(override_name, suggested, apply_rename)
}

/// Build the user-selected OpenAI-compatible advisor for GUI-initiated runs.
///
/// The API key comes from the session-memory input when non-empty, otherwise
/// from the named environment variable. It is never written to disk.
#[allow(clippy::too_many_arguments)]
fn build_openai_request(
    app: &AppHandle,
    ai_base_url: Option<String>,
    ai_model: Option<String>,
    ai_api_key_env: Option<String>,
    ai_key_session: Option<String>,
    ai_timeout_secs: Option<u64>,
    ai_comm_log: Option<String>,
    file_name: &str,
) -> OpenAiCompatRequest {
    let key_env = ai_api_key_env
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "PDFUKEI_AI_API_KEY".to_string());
    let app_handle = app.clone();
    let last: std::sync::Arc<std::sync::Mutex<(String, String)>> =
        std::sync::Arc::new(std::sync::Mutex::new((String::new(), String::new())));
    let reporter: NetworkReporter = std::sync::Arc::new(move |event| {
        let (active, host, model, status) = match &event {
            AiNetworkEvent::Started { host, model, .. } => {
                *last.lock().unwrap_or_else(|e| e.into_inner()) = (host.clone(), model.clone());
                (true, host.clone(), model.clone(), None)
            }
            AiNetworkEvent::Finished { status_code, .. } => {
                let (host, model) = last.lock().unwrap_or_else(|e| e.into_inner()).clone();
                (false, host, model, *status_code)
            }
        };
        let _ = app_handle.emit(
            "pdfukei://ai-network-status",
            AiNetworkStatusEvent {
                active,
                host,
                model,
                status,
            },
        );
    });
    OpenAiCompatRequest {
        base_url: ai_base_url,
        model: ai_model,
        api_key_env: key_env,
        api_key_session: ai_key_session,
        timeout_secs: ai_timeout_secs.unwrap_or(30),
        comm_log: ai_comm_log.map(PathBuf::from),
        file_name: Some(file_name.to_string()),
        reporter,
    }
}

/// Options for the single-file metadata preview (`suggest_metadata`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiSuggestOptions {
    #[serde(default)]
    ocr: Option<GuiOcrOptions>,
    #[serde(default = "default_ai_provider")]
    provider: String,
    #[serde(default = "default_heuristic_refine")]
    heuristic_refine: bool,
    #[serde(default)]
    ai_base_url: Option<String>,
    #[serde(default)]
    ai_model: Option<String>,
    #[serde(default)]
    ai_api_key_env: Option<String>,
    #[serde(default)]
    ai_key_session: Option<String>,
    #[serde(default)]
    ai_timeout_secs: Option<u64>,
    #[serde(default)]
    ai_comm_log: Option<String>,
}

/// Metadata suggestion for one file (no output is written).
///
/// `app` is required only for the OpenAI-compatible backend (live network
/// indicator); heuristic/Apple paths work with `None`, which keeps this
/// helper unit-testable without a Tauri runtime.
fn suggest_metadata_impl(
    app: Option<&AppHandle>,
    path: &str,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    suggest: &GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(ref ocr_opts_gui) = suggest.ocr {
        core_opts.no_split = ocr_opts_gui.no_split;
    }
    let input_path = PathBuf::from(path);
    let file_name = file_name_of(&input_path);
    emit_suggest_progress(
        app,
        true,
        "prepare",
        format!("PDFを解析しています: {file_name}"),
        None,
        None,
    );
    let raw = std::fs::read(&input_path)
        .map_err(|e| format!("入力ファイルを読み込めませんでした: {e}"))?;
    let (mut doc, report) =
        split_pdf_bytes(raw, &core_opts).map_err(|e| format!("{:#}", format_gui_error(e)))?;

    let pages: Vec<String> = if let Some(ref ocr_opts_gui) = suggest.ocr {
        let ocr_options = ocr_opts_gui.to_core()?;
        emit_suggest_progress(
            app,
            true,
            "ocr_model",
            format!(
                "OCRモデル（{} / {}）を準備しています…",
                ocr_opts_gui.engine,
                ocr_opts_gui.model.as_deref().unwrap_or("既定")
            ),
            None,
            None,
        );
        let mut backend = build_backend_with_progress(
            &ocr_options,
            Some(&|p: &ModelDownloadProgress| {
                emit_suggest_progress(
                    app,
                    true,
                    "ocr_model",
                    format_model_download_message(0, 1, p),
                    Some(model_download_units(p)),
                    Some(MODEL_PROGRESS_UNITS),
                );
            }),
        )
        .map_err(format_gui_error)?;
        let progress = |done: usize, total: usize| {
            emit_suggest_progress(
                app,
                true,
                "ocr",
                format!("OCRでテキストを抽出しています… ({done}/{total}ページ)"),
                Some(done),
                Some(total),
            );
        };
        // A preview writes no PDF and must not affect the latest-batch
        // OCR measurement report.
        let mut preview_measurement = None;
        let extracted = extract_ocr_after_split(
            &mut doc,
            &report.output_layout,
            &ocr_options,
            &mut *backend,
            Some(&progress),
            &mut preview_measurement,
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
        extracted.pages.iter().map(|p| p.full_text()).collect()
    } else {
        emit_suggest_progress(
            app,
            true,
            "extract_text",
            "PDF内の埋め込みテキストを抽出しています…",
            None,
            None,
        );
        extract_document_text(&doc)
    };

    let provider = parse_gui_ai_provider(&suggest.provider)?;
    emit_suggest_progress(
        app,
        true,
        "infer",
        suggest_infer_stage_message(provider),
        None,
        None,
    );
    let openai = if matches!(provider, AiProvider::OpenAiCompat) {
        let app_handle = app
            .cloned()
            .ok_or_else(|| "AIプロバイダの通信にはアプリ本体が必要です".to_string())?;
        Some(build_openai_request(
            &app_handle,
            suggest.ai_base_url.clone(),
            suggest.ai_model.clone(),
            suggest.ai_api_key_env.clone(),
            suggest.ai_key_session.clone(),
            suggest.ai_timeout_secs,
            suggest.ai_comm_log.clone(),
            &file_name,
        ))
    } else {
        None
    };
    let request = SuggestionRequest {
        provider,
        heuristic_refine: suggest.heuristic_refine,
        openai,
    };
    let suggestion = suggest_metadata_for_pages(&pages, &request).map_err(format_gui_error)?;
    Ok(suggestion)
}

/// Preview a metadata suggestion for one file (no output is written).
#[tauri::command]
async fn suggest_metadata(
    app: AppHandle,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    suggest: GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = suggest_metadata_impl(Some(&app), &path, options, page_overrides, &suggest);
        let stage = if result.is_ok() { "done" } else { "error" };
        emit_suggest_progress(Some(&app), false, stage, "", None, None);
        result
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// Reveal the 7-day communication-log folder after purging expired logs.
#[tauri::command]
fn get_ai_comm_log_dir() -> Result<String, String> {
    let dir = default_comm_log_dir().ok_or_else(|| {
        "通信ログフォルダを特定できませんでした（OSのデータフォルダが見つかりません）".to_string()
    })?;
    AiCommLogger::new(
        CommLogTarget::DailyDir(dir.clone()),
        std::time::SystemTime::now,
    )
    .purge()
    .map_err(|e| format!("通信ログの整理に失敗しました: {e:#}"))?;
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command]
async fn open_issue_report(app: AppHandle, body: String) -> Result<OpenIssueResult, String> {
    if issue_body_too_long(&body) {
        return Ok(OpenIssueResult {
            opened: false,
            fallback: true,
            reason: Some("too_long".to_string()),
        });
    }
    let url = build_issue_url(&body);
    match app.opener().open_url(url, None::<&str>) {
        Ok(()) => Ok(OpenIssueResult {
            opened: true,
            fallback: false,
            reason: None,
        }),
        Err(err) => Ok(OpenIssueResult {
            opened: false,
            fallback: true,
            reason: Some(format!("open_failed: {err}")),
        }),
    }
}

#[tauri::command]
async fn open_homepage(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(HOMEPAGE_URL, None::<&str>)
        .map_err(|e| format!("Web ページを開けませんでした: {e}"))
}

/// Anonymous OCR measurement of the latest batch as Markdown (`None` before any OCR ran).
#[tauri::command]
fn get_ocr_measurement_report() -> Option<String> {
    LAST_BATCH_MEASUREMENT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|m| m.to_markdown(pdfukei::ocr::measurement::peak_rss_bytes()))
}

#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_system_arch() -> String {
    std::env::consts::ARCH.to_string()
}

fn is_existing_directory(path: &str) -> bool {
    !path.trim().is_empty() && Path::new(path).is_dir()
}

#[tauri::command]
fn directory_exists(path: &str) -> bool {
    is_existing_directory(path)
}

#[tauri::command]
fn reveal_in_finder(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", path])
            .spawn()
            .map_err(|e| format!("Finder を開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .args(["/select,", path])
            .spawn()
            .map_err(|e| format!("エクスプローラーを開けませんでした: {e}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = path;
        Err("reveal_in_finder is only supported on macOS and Windows".to_string())
    }
}

fn main() {
    tauri::Builder::default()
        .manage(SpeculativeState {
            manager: Arc::new(SpeculativeManager::new()),
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            get_system_arch,
            directory_exists,
            inspect_pdf_file,
            render_page_preview,
            render_cleaned_page_preview,
            render_cleaned_pages_preview,
            estimate_dewarp_mesh,
            schedule_speculative_job,
            get_speculative_status,
            cancel_speculative_job,
            cancel_speculative_job_all,
            process_batch,
            list_ocr_engines,
            suggest_metadata,
            get_ai_comm_log_dir,
            reveal_in_finder,
            open_issue_report,
            open_homepage,
            get_ocr_measurement_report,
        ])
        .run(tauri::generate_context!())
        .expect("error while running pdfukei GUI application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_options_validation_accepts_defaults_and_rejects_out_of_range() {
        let valid = GuiSplitOptions {
            direction_mode: "auto".to_string(),
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: true,
            prune_dropped_pages: false,
            redact_hidden: false,
            split_axis: default_split_axis(),
            vertical_order: default_vertical_order(),
            clean: GuiCleanOptions::default(),
        };
        let core = valid
            .to_core(BTreeMap::new())
            .expect("valid options should convert");
        assert_eq!(core.direction_mode, DirectionMode::Auto);
        assert!((core.overlap - 0.02).abs() < 1e-9);
        assert!(!core.prune_dropped_pages);

        let bad_dir = GuiSplitOptions {
            direction_mode: "invalid".to_string(),
            ..valid.clone()
        };
        assert!(bad_dir.to_core(BTreeMap::new()).is_err());

        let bad_ratio = GuiSplitOptions {
            ratio: 0.0,
            ..valid.clone()
        };
        assert!(bad_ratio.to_core(BTreeMap::new()).is_err());

        let bad_overlap = GuiSplitOptions {
            overlap: 0.5,
            ..valid.clone()
        };
        assert!(bad_overlap.to_core(BTreeMap::new()).is_err());

        let bad_gutter = GuiSplitOptions {
            gutter_threshold: -1.0,
            ..valid
        };
        assert!(bad_gutter.to_core(BTreeMap::new()).is_err());
    }

    #[test]
    fn resolve_batch_output_path_uses_shared_core_policy() {
        // Parity pin: the GUI must resolve through the core
        // `pdfukei::cli::resolve_batch_output_path` (no local duplicate), so
        // CLI and GUI agree on default and `--output-dir` naming.
        let input = Path::new("/tmp/books/vol01.pdf");
        assert_eq!(
            resolve_batch_output_path(input, None),
            PathBuf::from("/tmp/books/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, Some(Path::new("/tmp/out"))),
            PathBuf::from("/tmp/out/vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(input, None),
            pdfukei::cli::resolve_batch_output_path(input, None),
        );
        assert_eq!(file_name_of(input), "vol01.pdf");
    }

    #[test]
    fn gui_split_options_match_shared_core_construction() {
        // `GuiSplitOptions::to_core` must delegate to the shared
        // `build_split_options`, so GUI/CLI option assembly cannot drift.
        let gui = GuiSplitOptions {
            direction_mode: "rtl".to_string(),
            ratio: 1.2,
            overlap: 0.02,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: true,
            prune_dropped_pages: true,
            redact_hidden: true,
            split_axis: default_split_axis(),
            vertical_order: default_vertical_order(),
            clean: GuiCleanOptions::default(),
        };
        let via_gui = gui.to_core(BTreeMap::new()).expect("valid options");
        let via_core = build_split_options(
            DirectionMode::Rtl,
            1.2,
            0.02,
            false,
            18.0,
            true,
            true,
            true,
            BTreeMap::new(),
        )
        .expect("valid options");
        assert_eq!(via_gui.rtl, via_core.rtl);
        assert_eq!(via_gui.direction_mode, via_core.direction_mode);
        assert!((via_gui.ratio - via_core.ratio).abs() < 1e-12);
        assert!((via_gui.overlap - via_core.overlap).abs() < 1e-12);
        assert_eq!(via_gui.no_visual, via_core.no_visual);
        assert!((via_gui.gutter_threshold - via_core.gutter_threshold).abs() < 1e-12);
        assert_eq!(via_gui.drop_blank_pages, via_core.drop_blank_pages);
        assert_eq!(via_gui.prune_dropped_pages, via_core.prune_dropped_pages);
        assert_eq!(via_gui.redact_hidden, via_core.redact_hidden);
    }

    #[test]
    fn pre_cache_guard_preserves_speculative_cache_for_retry() {
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("vol01.pdf");
        write_inspect_parity_pdf(&input, false);
        let options = default_gui_options();
        let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
        let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
        let raw = std::fs::read(&input).unwrap();
        let result =
            run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
        let manager = SpeculativeManager::new();
        manager.insert_cached(key.clone(), result);

        let output = resolve_batch_output_path(&input, None);
        std::fs::write(&output, b"existing").unwrap();
        let err = pre_cache_ensure_writable(&input, &output, false, false)
            .expect_err("existing output must be refused");
        assert!(format!("{err:#}").contains("--force"));
        assert_eq!(manager.status(&key), SpeculativeStatus::Ready);

        // Retry with force still reuses the cached result exactly once.
        assert!(pre_cache_ensure_writable(&input, &output, true, false).is_ok());
        assert!(manager.take_or_join(&key).unwrap().is_ok());
        assert_eq!(manager.status(&key), SpeculativeStatus::Missing);
        assert!(manager.take_or_join(&key).is_none());
    }

    #[test]
    fn restored_speculative_result_is_reusable_after_ai_failure() {
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("ai.pdf");
        write_inspect_parity_pdf(&input, false);
        let options = default_gui_options();
        let (core_opts, _) = build_speculative_inputs(options, None, None, None).unwrap();
        let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
        let raw = std::fs::read(&input).unwrap();
        let result =
            run_local_speculative_stage(raw, &core_opts, None, &AtomicBool::new(false)).unwrap();
        let manager = SpeculativeManager::new();
        manager.insert_cached(key.clone(), result);

        // Simulate consuming the cache and failing in AI suggestion.
        let consumed = manager.take_or_join(&key).unwrap().unwrap();
        assert_eq!(manager.status(&key), SpeculativeStatus::Missing);
        manager.restore_cached(key.clone(), consumed);
        assert_eq!(manager.status(&key), SpeculativeStatus::Ready);
        assert!(manager.take_or_join(&key).unwrap().is_ok());
    }

    #[test]
    fn batch_output_guard_rejects_existing_and_same_path() {
        // `process_batch` applies `ensure_writable_output` before writing:
        // existing outputs require `force`, and same-path outputs are always
        // refused — identical to the CLI batch policy.
        let base = std::env::temp_dir().join(format!("pdfukei-gui-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create temp test dir");
        let input = base.join("vol01.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let output = resolve_batch_output_path(&input, None);

        // Fresh output passes.
        assert!(ensure_writable_output(&input, &output, false).is_ok());

        // Existing output is refused without `force`, allowed with it.
        std::fs::write(&output, b"existing").expect("write existing output");
        let err = ensure_writable_output(&input, &output, false).expect_err("must refuse");
        assert!(
            format!("{err:#}").contains("--force"),
            "unexpected: {err:#}"
        );
        assert!(ensure_writable_output(&input, &output, true).is_ok());

        // Same absolute path is always refused, even with `force`.
        assert!(ensure_writable_output(&input, &input, false).is_err());
        assert!(ensure_writable_output(&input, &input, true).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn gui_error_maps_overwrite_guard_to_japanese_without_cli_terms() {
        // RED-first: `format_gui_error` must cover the two guard errors with
        // user-facing Japanese that never mentions CLI-only flags.
        for err in [
            PdfukeiError::OutputExists {
                path: PathBuf::from("/tmp/out_single.pdf"),
            },
            PdfukeiError::OutputSameAsInput {
                path: PathBuf::from("/tmp/in.pdf"),
            },
        ] {
            let msg = format_gui_error(err);
            assert!(
                !msg.contains("--force") && !msg.contains("-o "),
                "GUI message must not leak CLI terms: {msg}"
            );
            assert!(
                msg.chars().any(|c| ('\u{3040}'..='\u{309F}').contains(&c)),
                "GUI message must be Japanese: {msg}"
            );
        }
    }

    #[test]
    fn parse_page_overrides_handles_split_keep_auto() {
        let mut raw = BTreeMap::new();
        raw.insert(9, "keep".to_string());
        raw.insert(3, "split".to_string());
        raw.insert(2, "auto".to_string());
        let parsed = parse_page_overrides(Some(raw)).expect("valid overrides should parse");
        assert_eq!(parsed.get(&9), Some(&PageOverride::ForceKeep));
        assert_eq!(parsed.get(&3), Some(&PageOverride::ForceSplit));
        assert!(!parsed.contains_key(&2));
    }

    #[test]
    fn parse_page_overrides_accepts_top_bottom_codes_and_rejects_garbage() {
        let raw = BTreeMap::from([
            (1, "split_tb".to_string()),
            (2, "top".to_string()),
            (3, "bottom".to_string()),
        ]);
        let parsed = parse_page_overrides(Some(raw)).expect("top/bottom codes parse");
        assert_eq!(parsed.get(&1), Some(&PageOverride::ForceSplitTopBottom));
        assert_eq!(parsed.get(&2), Some(&PageOverride::ForceTopOnly));
        assert_eq!(parsed.get(&3), Some(&PageOverride::ForceBottomOnly));
        assert!(parse_page_overrides(Some(BTreeMap::from([(1, "middle".to_string())]))).is_err());
        assert!(parse_page_overrides(Some(BTreeMap::from([(0, "top".to_string())]))).is_err());
    }

    #[test]
    fn gui_split_axis_and_vertical_order_reach_core_and_reject_invalid() {
        let mut gui = default_gui_options();
        gui.split_axis = "tb".to_string();
        gui.vertical_order = "btt".to_string();
        let core = gui.to_core(BTreeMap::new()).expect("valid options");
        assert_eq!(core.split_axis, SplitAxisMode::TopBottom);
        assert_eq!(core.vertical_order, VerticalOrder::BottomToTop);

        let mut bad_axis = default_gui_options();
        bad_axis.split_axis = "diagonal".to_string();
        assert!(bad_axis.to_core(BTreeMap::new()).is_err());
        let mut bad_order = default_gui_options();
        bad_order.vertical_order = "up".to_string();
        assert!(bad_order.to_core(BTreeMap::new()).is_err());

        // Settings saved before these fields existed must still deserialize.
        let legacy: GuiSplitOptions = serde_json::from_str(
            r#"{"ratio":1.2,"overlap":0.0,"noVisual":false,"gutterThreshold":18.0}"#,
        )
        .expect("legacy JSON deserializes");
        assert_eq!(legacy.split_axis, "auto");
        assert_eq!(legacy.vertical_order, "ttb");
    }

    #[test]
    fn directory_exists_checks_directory_file_and_missing_paths() {
        let base =
            std::env::temp_dir().join(format!("pdfukei-gui-dir-test-{}", std::process::id()));
        let sub_dir = base.join("out");
        let file_path = base.join("sample.txt");
        let missing = base.join("missing");

        std::fs::create_dir_all(&sub_dir).expect("create temp test dir");
        std::fs::write(&file_path, b"x").expect("create temp test file");

        assert!(is_existing_directory(sub_dir.to_str().unwrap()));
        assert!(!is_existing_directory(file_path.to_str().unwrap()));
        assert!(!is_existing_directory(missing.to_str().unwrap()));
        assert!(!is_existing_directory("   "));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn system_arch_is_non_empty() {
        assert!(!get_system_arch().is_empty());
    }

    #[test]
    fn issue_url_pins_destination_and_encodes_reserved_and_multibyte() {
        let body = "改行\nあり & # シャープ 日本語";
        let url = build_issue_url(body);
        assert!(
            url.starts_with("https://github.com/armaniacs/pdfukei/issues/new?body="),
            "destination must be pinned: {url}"
        );
        let encoded = url.split("?body=").nth(1).expect("body param");
        assert!(!encoded.contains('\n'), "newline must be encoded");
        assert!(!encoded.contains("&"), "raw & must be encoded");
        assert!(!encoded.contains("#"), "raw # must be encoded");
        // Unreserved marks stay readable (encodeURIComponent-compatible).
        assert!(percent_encode_issue_body("abc-_.!~*'()").contains("abc-_.!~*'()"));
        // Short bodies stay inline; huge encoded bodies fall back to clipboard.
        assert!(!issue_body_too_long("あ".repeat(10).as_str()));
        assert!(issue_body_too_long(
            "あ".repeat(MAX_ENCODED_BODY_LEN).as_str()
        ));
    }

    fn write_text_pdf(path: &std::path::Path, lines: &[&str]) {
        use lopdf::content::{Content, Operation};
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let mut ops = vec![Operation::new("BT", vec![])];
        for line in lines {
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(
                    line.as_bytes().to_vec(),
                    lopdf::StringFormat::Literal,
                )],
            ));
        }
        ops.push(Operation::new("ET", vec![]));
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        std::fs::write(path, buf).unwrap();
    }

    fn default_gui_options() -> GuiSplitOptions {
        GuiSplitOptions {
            direction_mode: "auto".to_string(),
            ratio: 1.2,
            overlap: 0.0,
            no_visual: true,
            gutter_threshold: 18.0,
            drop_blank_pages: true,
            prune_dropped_pages: false,
            redact_hidden: false,
            split_axis: default_split_axis(),
            vertical_order: default_vertical_order(),
            clean: GuiCleanOptions::default(),
        }
    }

    #[test]
    fn suggest_metadata_impl_returns_heuristic_proposal_without_app() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
        let dto = suggest_metadata_impl(
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            &GuiSuggestOptions {
                ocr: None,
                provider: "heuristic".to_string(),
                heuristic_refine: true,
                ai_base_url: None,
                ai_model: None,
                ai_api_key_env: None,
                ai_key_session: None,
                ai_timeout_secs: None,
                ai_comm_log: None,
            },
        )
        .expect("heuristic suggestion works without Tauri runtime");
        assert_eq!(dto.category, "その他・一時保管");
        assert_eq!(dto.suggested_filename, "2026-12-09_Seikyu-sho");
        assert_eq!(dto.provider_used, "heuristic");
    }

    #[test]
    fn suggest_metadata_impl_rejects_unknown_provider() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_text_pdf(&input, &["hello"]);
        let err = suggest_metadata_impl(
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            &GuiSuggestOptions {
                ocr: None,
                provider: "gpt".to_string(),
                heuristic_refine: true,
                ai_base_url: None,
                ai_model: None,
                ai_api_key_env: None,
                ai_key_session: None,
                ai_timeout_secs: None,
                ai_comm_log: None,
            },
        )
        .expect_err("unknown provider must fail");
        assert!(err.contains("AIプロバイダ名が不正"), "unexpected: {err}");
    }

    #[test]
    fn comm_log_dir_resolves_and_purges_under_temp_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: only this test in the binary touches these variables, and
        // it restores them. Windows resolves via LOCALAPPDATA/APPDATA, Unix
        // via HOME, so all three must point at the temp dir for hermeticity.
        let old_home = std::env::var_os("HOME");
        let old_localappdata = std::env::var_os("LOCALAPPDATA");
        let old_appdata = std::env::var_os("APPDATA");
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("LOCALAPPDATA", &home);
            std::env::set_var("APPDATA", &home);
        }
        let result = get_ai_comm_log_dir();
        match old_home {
            Some(v) => unsafe { std::env::set_var("HOME", v) },
            None => unsafe { std::env::remove_var("HOME") },
        }
        match old_localappdata {
            Some(v) => unsafe { std::env::set_var("LOCALAPPDATA", v) },
            None => unsafe { std::env::remove_var("LOCALAPPDATA") },
        }
        match old_appdata {
            Some(v) => unsafe { std::env::set_var("APPDATA", v) },
            None => unsafe { std::env::remove_var("APPDATA") },
        }
        let path = result.expect("log dir resolves under temp HOME");
        assert!(
            PathBuf::from(&path).starts_with(&home),
            "must live under the OS data dir: {path}"
        );
        assert!(PathBuf::from(&path).is_dir());
    }

    #[test]
    fn gui_ocr_options_convert_and_validate() {
        let opts = GuiOcrOptions {
            engine: "pp-ocrv6".to_string(),
            model: Some("medium".to_string()),
            min_score: 0.7,
            no_split: true,
            force_ocr: true,
            sidecar: true,
        };
        let core = opts.to_core().expect("valid OCR options");
        assert_eq!(core.engine, "pp-ocrv6");
        assert_eq!(core.model.as_deref(), Some("medium"));
        assert!((core.min_score - 0.7).abs() < 1e-12);
        assert!((core.dpi - pdfukei::ocr::DEFAULT_OCR_DPI).abs() < f32::EPSILON);
        assert!(
            core.model_dir.is_none(),
            "GUI always uses bundled/cache models"
        );

        let bad_model = GuiOcrOptions {
            model: Some("xl".to_string()),
            ..opts.clone()
        };
        assert!(bad_model.to_core().is_err());

        let bad_engine = GuiOcrOptions {
            engine: "nope".to_string(),
            ..opts.clone()
        };
        assert!(bad_engine.to_core().is_err());

        let bad_score = GuiOcrOptions {
            min_score: 1.5,
            ..opts.clone()
        };
        assert!(bad_score.to_core().is_err());
    }

    #[test]
    fn gui_ocr_options_default_engine_when_ipc_omits_it() {
        let parsed: GuiOcrOptions =
            serde_json::from_str(r#"{"model":"tiny","minScore":0.5}"#).unwrap();
        assert_eq!(parsed.engine, "orono-tiny");
        assert_eq!(parsed.model.as_deref(), Some("tiny"));

        let minimal: GuiOcrOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(minimal.model, None);
        assert!(
            !minimal.sidecar,
            "sidecar must default off for old settings"
        );
        assert!(minimal.to_core().is_ok());

        let with_sidecar: GuiOcrOptions =
            serde_json::from_str(r#"{"enabled":true,"sidecar":true}"#).unwrap();
        assert!(with_sidecar.sidecar);
    }

    #[test]
    fn gui_sidecar_output_dir_uses_output_dir_or_input_parent() {
        let ocr_on = GuiOcrOptions {
            engine: "orono-tiny".to_string(),
            model: None,
            min_score: 0.5,
            no_split: false,
            force_ocr: false,
            sidecar: true,
        };
        let ocr_off = GuiOcrOptions {
            sidecar: false,
            ..ocr_on.clone()
        };
        let input = Path::new("/tmp/books/scan.pdf");
        assert_eq!(
            gui_sidecar_output_dir(input, Some(Path::new("/tmp/out")), Some(&ocr_on)),
            Some(PathBuf::from("/tmp/out"))
        );
        assert_eq!(
            gui_sidecar_output_dir(input, None, Some(&ocr_on)),
            Some(PathBuf::from("/tmp/books"))
        );
        assert_eq!(
            gui_sidecar_output_dir(Path::new("scan.pdf"), None, Some(&ocr_on)),
            Some(PathBuf::from("."))
        );
        assert_eq!(gui_sidecar_output_dir(input, None, Some(&ocr_off)), None);
        assert_eq!(gui_sidecar_output_dir(input, None, None), None);
    }

    #[test]
    fn list_ocr_engines_exposes_builtin_engine() {
        let engines = list_ocr_engines();
        let pp = engines
            .iter()
            .find(|e| e.id == "pp-ocrv6")
            .expect("pp-ocrv6");
        assert_eq!(pp.variants, vec!["small", "medium"]);
        assert_eq!(pp.default_variant, "medium");
    }

    #[test]
    fn unsupported_variant_message_lists_the_engines_own_variants() {
        let msg = format_gui_error(PdfukeiError::UnsupportedOcrModel {
            engine: "orono-tiny".to_string(),
            variant: "large".to_string(),
            supported: "tiny".to_string(),
        });
        assert!(msg.contains("orono-tiny"), "{msg}");
        assert!(msg.contains("対応モデル: tiny"), "{msg}");
        assert!(!msg.contains("small / medium"), "{msg}");
    }

    #[test]
    fn gui_lists_orono_tiny_first_then_pp_ocrv6() {
        let ids: Vec<String> = list_ocr_engines().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["orono-tiny", "pp-ocrv6"]);
    }

    #[test]
    fn gui_ai_provider_parses_four_backends() {
        assert_eq!(parse_gui_ai_provider("auto").unwrap(), AiProvider::Auto);
        assert_eq!(parse_gui_ai_provider("apple").unwrap(), AiProvider::Apple);
        assert_eq!(
            parse_gui_ai_provider("openai-compat").unwrap(),
            AiProvider::OpenAiCompat
        );
        assert_eq!(
            parse_gui_ai_provider("heuristic").unwrap(),
            AiProvider::Heuristic
        );
        assert_eq!(
            parse_gui_ai_provider("openai").unwrap(),
            AiProvider::OpenAiCompat
        );
        assert!(parse_gui_ai_provider("").is_err());
        assert!(parse_gui_ai_provider("gpt").is_err());
    }

    #[test]
    fn rename_action_covers_approve_reject_and_fallback() {
        use RenameAction::*;
        assert_eq!(
            resolve_batch_name(Some("  見積_2026  "), Some("請求書"), true),
            Rename("見積_2026".to_string())
        );
        // Explicit empty override keeps the default even with apply_rename.
        assert_eq!(
            resolve_batch_name(Some("   "), Some("請求書"), true),
            KeepDefault
        );
        assert_eq!(
            resolve_batch_name(None, Some("請求書"), true),
            Rename("請求書".to_string())
        );
        assert_eq!(resolve_batch_name(None, Some("請求書"), false), KeepDefault);
        assert_eq!(resolve_batch_name(None, None, true), KeepDefault);
        // Path traversal in a custom name is neutralized.
        assert_eq!(
            resolve_batch_name(Some("../etc"), Some("請求書"), true),
            Rename("___etc".to_string())
        );
    }

    #[test]
    fn format_gui_error_covers_every_variant_with_japanese() {
        let sample = PathBuf::from("/tmp/sample.pdf");
        let cases: Vec<(PdfukeiError, &str)> = vec![
            (PdfukeiError::InvalidRatio(0.0), "アスペクト比"),
            (PdfukeiError::InvalidOverlap(0.5), "重なり割合"),
            (PdfukeiError::InvalidGutterThreshold(-1.0), "ノド判定"),
            (PdfukeiError::InvalidOcrMinScore(2.0), "OCR信頼度"),
            (
                PdfukeiError::InvalidOcrModel("xl".to_string()),
                "OCRモデル名",
            ),
            (
                PdfukeiError::UnknownOcrEngine {
                    id: "missing".to_string(),
                    available: "orono-tiny, pp-ocrv6".to_string(),
                },
                "OCRエンジン",
            ),
            (
                PdfukeiError::UnsupportedOcrModel {
                    engine: "pp-ocrv6".to_string(),
                    variant: "tiny".to_string(),
                    supported: "small, medium".to_string(),
                },
                "対応していません",
            ),
            (PdfukeiError::ZeroPageNumber { flag: "page" }, "ページ番号"),
            (PdfukeiError::ConflictingPageOverride(2), "重複"),
            (
                PdfukeiError::InvalidDirectionMode("x".to_string()),
                "出力順モード",
            ),
            (
                PdfukeiError::InvalidPageOverride {
                    page: 3,
                    value: "bad".to_string(),
                },
                "ページ上書き",
            ),
            (
                PdfukeiError::Io {
                    path: sample.clone(),
                    source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
                },
                "読み込めませんでした",
            ),
            (
                PdfukeiError::PdfParse(lopdf::Error::AlreadyEncrypted),
                "解析できませんでした",
            ),
            (
                PdfukeiError::PdfSave {
                    path: sample.clone(),
                    source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"),
                },
                "保存できませんでした",
            ),
            (
                PdfukeiError::PdfStructure("bad tree".to_string()),
                "PDFの構造",
            ),
            (PdfukeiError::EmptyPdf, "ページがありません"),
            (PdfukeiError::AllPagesDropped, "出力するページがありません"),
            (
                PdfukeiError::OutputSameAsInput {
                    path: sample.clone(),
                },
                "同じ場所には出力できません",
            ),
            (
                PdfukeiError::OutputExists {
                    path: sample.clone(),
                },
                "既にあります",
            ),
            (
                PdfukeiError::MultipleInputsWithSingleOutput,
                "出力フォルダー",
            ),
            (PdfukeiError::ApplyRenameWithoutSuggest, "メタデータ提案"),
            (
                PdfukeiError::DuplicateInput {
                    path: sample.clone(),
                },
                "複数指定",
            ),
            (
                PdfukeiError::PageOutOfRange { page: 9, total: 2 },
                "存在しません",
            ),
            (
                PdfukeiError::VisualRender("boom".to_string()),
                "プレビューの描画",
            ),
            (
                PdfukeiError::OcrModel("missing --ocr-model-dir test".to_string()),
                "OCRモデルの準備",
            ),
            (PdfukeiError::OcrInference("boom".to_string()), "OCR処理"),
            (PdfukeiError::AiMetadata("boom".to_string()), "AIメタデータ"),
            (
                PdfukeiError::TransparentText("boom".to_string()),
                "透明テキスト",
            ),
            (
                PdfukeiError::Redact("page 1: unsupported image".to_string()),
                "非表示側",
            ),
            (PdfukeiError::InvalidWhitenStrength(1.5), "背景白地化の強さ"),
            (PdfukeiError::InvalidInkStrength(1.5), "文字濃度補正の強さ"),
            (
                PdfukeiError::InvalidEnhanceStrength(1.5),
                "文字の明瞭化の強さ",
            ),
            (PdfukeiError::InvalidCleanDpi(36.0), "清書の解像度"),
            (
                PdfukeiError::InvalidMarginMode("letter".to_string()),
                "余白モード",
            ),
            (
                PdfukeiError::InvalidCleanMode("sepia".to_string()),
                "清書モード",
            ),
            (
                PdfukeiError::InvalidRotatePageSpec("1:45".to_string()),
                "ページ回転指定",
            ),
            (
                PdfukeiError::InvalidContentBoxSpec("1:bad".to_string()),
                "版面範囲",
            ),
            (
                PdfukeiError::InvalidCleanModePageSpec("1:bad".to_string()),
                "ページ別清書モード",
            ),
            (
                PdfukeiError::InvalidDewarpMeshSpec("1:bad".to_string()),
                "湾曲補正メッシュ",
            ),
            (PdfukeiError::InvalidDewarpDepth(9.0), "奥行き係数"),
            (
                PdfukeiError::InvalidDewarpPageSpec("1:bad".to_string()),
                "ページ別湾曲補正",
            ),
            (PdfukeiError::CleanCancelled, "キャンセル"),
            (
                PdfukeiError::CleanEncode("jpeg failure".to_string()),
                "エンコード",
            ),
            (
                PdfukeiError::Sidecar("directory is not writable".to_string()),
                "OCR補助テキスト",
            ),
        ];
        for (err, expected) in cases {
            let msg = format_gui_error(err);
            assert!(
                msg.contains(expected),
                "expected `{expected}` in GUI error message, got: {msg}"
            );
            assert!(
                msg.chars().any(|c| ('\u{3040}'..='\u{309F}').contains(&c)),
                "GUI message must be Japanese: {msg}"
            );
            assert!(
                !msg.contains("--") && !msg.contains("-o "),
                "GUI message must not leak CLI terms: {msg}"
            );
        }
    }

    #[test]
    fn gui_ai_error_messages_stay_japanese_without_cli_terms() {
        for err in [
            PdfukeiError::InvalidOcrModel("xl".to_string()),
            PdfukeiError::InvalidOcrMinScore(2.0),
            PdfukeiError::OcrModel("missing --ocr-model-dir test".to_string()),
            PdfukeiError::OcrInference("boom".to_string()),
            PdfukeiError::TransparentText("boom".to_string()),
            PdfukeiError::AiMetadata("boom".to_string()),
        ] {
            let msg = format_gui_error(err);
            assert!(
                !msg.contains("--") && !msg.contains("-o "),
                "GUI message must not leak CLI terms: {msg}"
            );
            assert!(
                msg.chars().any(|c| ('\u{3040}'..='\u{309F}').contains(&c)),
                "GUI message must be Japanese: {msg}"
            );
        }
    }

    #[test]
    fn text_decision_resolves_per_file_over_global() {
        use std::collections::BTreeMap;
        // override wins
        assert_eq!(
            resolve_text_mode(
                Some(true),
                Some(&{
                    let mut m = BTreeMap::new();
                    m.insert("/a.pdf".to_string(), false);
                    m
                }),
                "/a.pdf"
            ),
            TextEmbedMode::KeepExisting
        );
        // no override falls back to global
        assert_eq!(
            resolve_text_mode(Some(true), None, "/a.pdf"),
            TextEmbedMode::ReplaceExisting
        );
        assert_eq!(
            resolve_text_mode(None, None, "/a.pdf"),
            TextEmbedMode::KeepExisting
        );
        // override map without this file falls back to global
        assert_eq!(
            resolve_text_mode(
                Some(true),
                Some(&{
                    let mut m = BTreeMap::new();
                    m.insert("/other.pdf".to_string(), false);
                    m
                }),
                "/a.pdf"
            ),
            TextEmbedMode::ReplaceExisting
        );
        // override for this file wins over global
        assert_eq!(
            resolve_text_mode(
                Some(false),
                Some(&{
                    let mut m = BTreeMap::new();
                    m.insert("/a.pdf".to_string(), true);
                    m
                }),
                "/a.pdf"
            ),
            TextEmbedMode::ReplaceExisting
        );
    }

    fn write_inspect_parity_pdf(path: &std::path::Path, with_text: bool) {
        use lopdf::content::{Content, Operation};
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        let mut add_page = |w: i64, h: i64, mut ops: Vec<Operation>| {
            if with_text {
                ops.insert(0, Operation::new("BT", vec![]));
                ops.push(Operation::new(
                    "Tj",
                    vec![Object::String(
                        b"sample".to_vec(),
                        lopdf::StringFormat::Literal,
                    )],
                ));
                ops.push(Operation::new("ET", vec![]));
            }
            let content_id = doc.add_object(Stream::new(
                dictionary! {},
                Content { operations: ops }.encode().unwrap(),
            ));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
                "Contents" => content_id,
                "Resources" => dictionary! {},
            });
            kids.push(Object::Reference(page_id));
        };

        // Page 1: portrait single page.
        add_page(
            400,
            600,
            vec![
                Operation::new("g", vec![Object::Real(0.1)]),
                Operation::new(
                    "re",
                    vec![
                        Object::Real(40.0),
                        Object::Real(100.0),
                        Object::Real(320.0),
                        Object::Real(400.0),
                    ],
                ),
                Operation::new("f", vec![]),
            ],
        );
        // Page 2: landscape spread split into two output pages.
        add_page(
            1000,
            600,
            vec![
                Operation::new("g", vec![Object::Real(0.1)]),
                Operation::new(
                    "re",
                    vec![
                        Object::Real(50.0),
                        Object::Real(100.0),
                        Object::Real(900.0),
                        Object::Real(400.0),
                    ],
                ),
                Operation::new("f", vec![]),
            ],
        );

        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids.clone(),
                "Count" => kids.len() as i64,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        std::fs::write(path, buf).unwrap();
    }

    fn legacy_inspect_response(
        path: &std::path::Path,
        core_opts: &SplitOptions,
    ) -> InspectResponseDto {
        let p = PathBuf::from(path);
        let inspection = pdfukei::preview::inspect_pdf_file(&p, core_opts).unwrap();
        let text_layer = std::fs::read(&p)
            .ok()
            .and_then(|raw| pdfukei::splitter::split_pdf_bytes(raw, core_opts).ok())
            .map(|(doc, report)| {
                let pages = pdfukei::pdf_text::page_text_presence(&doc, &report.output_layout)
                    .unwrap_or_default();
                pdfukei::preview::TextLayerSummaryDto::from_pages(&pages)
            });
        InspectResponseDto::new(
            path.to_string_lossy().to_string(),
            file_name_of(&p),
            &inspection,
            text_layer,
        )
    }

    #[test]
    fn inspect_single_parse_matches_legacy_for_text_and_scanned_pdfs() {
        let dir = tempfile::tempdir().unwrap();
        let opts = default_gui_options()
            .to_core(BTreeMap::new())
            .expect("valid GUI defaults");

        for (name, with_text) in [("text.pdf", true), ("scan.pdf", false)] {
            let input = dir.path().join(name);
            write_inspect_parity_pdf(&input, with_text);

            let expected = legacy_inspect_response(&input, &opts);
            let actual = inspect_pdf_impl(input.to_string_lossy().to_string(), &opts)
                .expect("combined inspection must succeed");

            assert_eq!(
                serde_json::to_value(&actual).unwrap(),
                serde_json::to_value(&expected).unwrap(),
                "combined path must match legacy inspect + split parity for {name}"
            );

            let json = serde_json::to_value(&actual).unwrap();
            assert_eq!(json["inputPages"], 2);
            assert_eq!(json["outputPages"], 3);
            assert_eq!(json["splitCount"], 1);
            if with_text {
                assert_eq!(json["textLayer"]["pagesWithText"], 3);
                assert_eq!(json["textLayer"]["totalOutputPages"], 3);
            } else {
                assert_eq!(json["textLayer"]["pagesWithText"], 0);
                assert_eq!(json["textLayer"]["totalOutputPages"], 3);
                assert!(json["textLayer"]["pages"].as_array().unwrap().is_empty());
            }
        }
    }

    #[test]
    fn inspect_single_parse_keeps_legacy_error_formatting() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.pdf");
        let opts = default_gui_options()
            .to_core(BTreeMap::new())
            .expect("valid GUI defaults");
        let expected = pdfukei::preview::inspect_pdf_file(&missing, &opts)
            .map_err(|e| format!("{e:#}"))
            .unwrap_err();
        let actual = inspect_pdf_impl(missing.to_string_lossy().to_string(), &opts).unwrap_err();
        assert_eq!(actual, expected);
        assert!(actual.contains("missing.pdf"), "{actual}");
    }

    #[test]
    fn inspect_command_does_not_repeat_file_read_or_split_parse() {
        // Normalize CRLF so the region markers also match Windows checkouts.
        let source = include_str!("main.rs").replace("\r\n", "\n");
        let start = source
            .find("fn inspect_pdf_impl(")
            .expect("inspect_pdf_impl must exist");
        let end = source[start..]
            .find("#[tauri::command]\nasync fn render_page_preview")
            .expect("render_page_preview must follow inspect_pdf_file")
            + start;
        let region = &source[start..end];
        assert!(
            region.contains("inspect_pdf_file_with_text_layer"),
            "inspect command must use the single-parse core API"
        );
        assert!(
            !region.contains("std::fs::read"),
            "inspect command must not re-read the PDF file"
        );
        assert!(
            !region.contains("split_pdf_bytes"),
            "inspect command must not re-parse via split_pdf_bytes"
        );
    }

    #[test]
    fn inspect_response_carries_text_layer_summary() {
        let dto = pdfukei::preview::TextLayerSummaryDto {
            pages_with_text: 2,
            total_output_pages: 4,
            pages: vec![pdfukei::preview::TextLayerPageDto {
                output_page_number: 1,
                source_input_page: 1,
                has_text_layer: true,
            }],
        };
        let json = serde_json::to_value(&dto).unwrap();
        // DTOs are camelCase (like every other GUI DTO): pagesWithText, hasTextLayer.
        assert_eq!(json["pagesWithText"], 2);
        assert_eq!(json["totalOutputPages"], 4);
        assert_eq!(json["pages"][0]["hasTextLayer"], true);
        assert_eq!(json["pages"][0]["outputPageNumber"], 1);
    }

    #[test]
    fn progress_percent_tracks_pages_and_never_hits_100_while_in_flight() {
        // Single-file job: 0% at start, tracks OCR pages, caps at 99% until done.
        assert_eq!(compute_progress_percent(0, 1, "processing", None, None), 0);
        assert_eq!(compute_progress_percent(0, 1, "ocr", Some(1), Some(16)), 6);
        assert_eq!(compute_progress_percent(0, 1, "ocr", Some(8), Some(16)), 50);
        assert_eq!(
            compute_progress_percent(0, 1, "ocr", Some(15), Some(16)),
            94
        );
        assert_eq!(
            compute_progress_percent(0, 1, "ocr", Some(16), Some(16)),
            99
        );
        assert_eq!(compute_progress_percent(0, 1, "ai", None, None), 99);
        assert_eq!(compute_progress_percent(0, 1, "save", None, None), 99);
        assert_eq!(compute_progress_percent(0, 1, "done", None, None), 100);

        // Two-file batch: file 1 spans 0..50%, file 2 spans 50..100%.
        assert_eq!(compute_progress_percent(0, 2, "processing", None, None), 0);
        assert_eq!(compute_progress_percent(0, 2, "ocr", Some(8), Some(16)), 25);
        assert_eq!(compute_progress_percent(0, 2, "done", None, None), 50);
        assert_eq!(compute_progress_percent(1, 2, "processing", None, None), 50);
        assert_eq!(
            compute_progress_percent(1, 2, "ocr", Some(15), Some(16)),
            97
        );
        assert_eq!(
            compute_progress_percent(1, 2, "ocr", Some(16), Some(16)),
            99
        );
        assert_eq!(compute_progress_percent(1, 2, "done", None, None), 100);
    }

    fn sample_download(index: usize, done: u64, total: Option<u64>) -> ModelDownloadProgress {
        ModelDownloadProgress {
            file_name: "koume_int8_light.onnx".to_string(),
            file_index: index,
            file_count: 4,
            bytes_done: done,
            bytes_total: total,
        }
    }

    #[test]
    fn model_stage_progress_is_monotonic_and_capped_at_99() {
        let mb = 1024 * 1024;
        let mut last = 0u8;
        for index in 0..4 {
            for step in 0..=4u64 {
                let p = sample_download(index, step * mb, Some(4 * mb));
                let units = model_download_units(&p);
                let pct = compute_progress_percent(0, 1, "model", Some(units), Some(1000));
                assert!(pct >= last, "{index}/{step}: {pct} < {last}");
                assert!(pct <= 99);
                last = pct;
            }
        }
        assert_eq!(last, 99);
        assert_eq!(model_download_units(&sample_download(0, 0, Some(10))), 0);
        assert_eq!(model_download_units(&sample_download(1, 5, Some(10))), 375);
        assert_eq!(
            model_download_units(&sample_download(3, 10, Some(10))),
            1000
        );
        assert_eq!(model_download_units(&sample_download(2, 7, None)), 500);
        assert_eq!(model_download_units(&sample_download(0, 99, Some(10))), 250);
    }

    #[test]
    fn model_download_message_shows_file_position_and_megabytes() {
        let mb = 1024 * 1024;
        let p = sample_download(1, 12 * mb + mb / 4, Some(22 * mb));
        assert_eq!(
            format_model_download_message(0, 1, &p),
            "OCRモデルを取得中 (2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
        );
        assert_eq!(
            format_model_download_message(1, 3, &p),
            "OCRモデルを取得中 (2/3件・2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
        );
        assert_eq!(
            format_model_download_message(0, 1, &sample_download(0, 5, None)),
            "OCRモデルを取得中 (1/4ファイル): koume_int8_light.onnx"
        );
    }

    #[test]
    fn suggest_infer_stage_message_covers_all_providers() {
        for provider in [
            AiProvider::Auto,
            AiProvider::Apple,
            AiProvider::OpenAiCompat,
            AiProvider::Heuristic,
        ] {
            let msg = suggest_infer_stage_message(provider);
            assert!(
                msg.contains("提案を生成"),
                "unexpected message for {provider:?}: {msg}"
            );
        }
    }

    #[test]
    fn validate_batch_inputs_rejects_exact_and_symlink_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let a_str = a.to_string_lossy().to_string();
        let b_str = b.to_string_lossy().to_string();
        assert!(validate_batch_inputs(&[a_str.clone(), a_str.clone()]).is_err());
        assert!(validate_batch_inputs(&[a_str.clone(), b_str.clone()]).is_ok());

        #[cfg(unix)]
        {
            let link = dir.path().join("link.pdf");
            std::os::unix::fs::symlink(&a, &link).unwrap();
            let err = validate_batch_inputs(&[a_str, link.to_string_lossy().to_string()])
                .expect_err("symlink duplicate must be rejected");
            assert!(err.contains("複数指定"), "{err}");
        }
    }

    #[test]
    fn latest_batch_measurement_report_is_scoped_to_stored_batch() {
        *LAST_BATCH_MEASUREMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        assert!(get_ocr_measurement_report().is_none());

        *LAST_BATCH_MEASUREMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            Some(pdfukei::ocr::measurement::OcrMeasurement::default());
        let report = get_ocr_measurement_report().expect("stored batch report");
        assert!(report.contains("## OCR measurement"), "{report}");
        assert!(report.contains("- pages: 0"), "{report}");

        *LAST_BATCH_MEASUREMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        assert!(get_ocr_measurement_report().is_none());
    }

    #[test]
    fn preview_response_serializes_page_dimensions_in_camel_case() {
        let response = PreviewResponse {
            page_number: 1,
            width: 960,
            height: 1280,
            page_width_pt: 612.0,
            page_height_pt: 792.0,
            data_url: "data:image/png;base64,".to_string(),
        };
        let value = serde_json::to_value(response).unwrap();
        assert_eq!(value["pageNumber"], 1);
        assert_eq!(value["width"], 960);
        assert_eq!(value["height"], 1280);
        assert_eq!(value["pageWidthPt"], 612.0);
        assert_eq!(value["pageHeightPt"], 792.0);
        assert_eq!(value["dataUrl"], "data:image/png;base64,");
    }

    #[test]
    fn homepage_url_pins_github_pages_destination() {
        assert_eq!(HOMEPAGE_URL, "https://armaniacs.github.io/pdfukei/");
    }

    #[test]
    fn gui_clean_options_convert_to_core_clean_options_parity() {
        let gui: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "autoRotate": true,
            "adaptiveGutter": true,
            "marginMode": "a4",
            "whiten": true,
            "whitenStrength": 0.7,
            "darkenInk": true,
            "inkStrength": 0.8,
            "enhanceText": true,
            "enhanceStrength": 0.6,
            "despeckle": true,
            "cleanMode": "mono",
            "cleanDpi": 200,
            "dewarp": true,
            "dewarpDepth": 3.0,
            "rotatePages": { "1": 90, "3": -90 },
            "pageOverrides": {
                "2": {
                    "contentBox": [0.1, 0.2, 0.9, 0.8],
                    "noClean": false,
                    "mode": "off",
                    "dewarpMode": "auto",
                    "dewarpMesh": {
                        "topPts": [[0.0, 0.01], [1.0, 0.0]],
                        "bottomPts": [[0.0, 0.99], [1.0, 1.0]],
                        "depthPerception": 2.5
                    }
                }
            }
        }))
        .expect("valid camelCase GuiCleanOptions");
        let core = gui.to_core().expect("valid GUI clean options");
        assert!(core.deskew && core.crop_border && core.unify_margins);
        assert!(core.auto_rotate && core.adaptive_gutter);
        assert_eq!(core.margin_mode, MarginMode::A4);
        assert!(core.whiten && core.despeckle);
        assert!((core.whiten_strength - 0.7).abs() < 1e-12);
        assert!(core.darken_ink);
        assert!((core.ink_strength - 0.8).abs() < 1e-12);
        assert!(core.enhance_text);
        assert!((core.enhance_strength - 0.6).abs() < 1e-12);
        assert_eq!(core.mode, CleanMode::Mono);
        assert_eq!(core.dpi, 200.0);
        assert!(core.dewarp);
        assert!((core.dewarp_depth - 3.0).abs() < 1e-12);
        assert_eq!(core.rotate_pages.get(&1), Some(&Rotation::Deg90));
        assert_eq!(core.rotate_pages.get(&3), Some(&Rotation::Deg270));
        let ov = core.page_overrides.get(&2).expect("page 2 override");
        assert_eq!(
            ov.content_box,
            Some(NormalizedRect {
                x0: 0.1,
                y0: 0.2,
                x1: 0.9,
                y1: 0.8
            })
        );
        assert!(!ov.no_clean);
        assert_eq!(ov.mode, Some(PageCleanModeOverride::Off));
        assert_eq!(ov.dewarp_mode, Some(PageDewarpOverride::Auto));
        let mesh = ov.dewarp_mesh.as_ref().expect("manual mesh");
        assert_eq!(mesh.top_pts.len(), 2);
        assert!((mesh.depth_perception - 2.5).abs() < 1e-12);
    }

    #[test]
    fn gui_clean_options_reject_invalid_parameters() {
        let base = GuiCleanOptions::default();
        for bad in [
            GuiCleanOptions {
                whiten_strength: 1.5,
                ..base.clone()
            },
            GuiCleanOptions {
                whiten_strength: f64::NAN,
                ..base.clone()
            },
            GuiCleanOptions {
                ink_strength: -0.1,
                ..base.clone()
            },
            GuiCleanOptions {
                ink_strength: 1.5,
                ..base.clone()
            },
            GuiCleanOptions {
                ink_strength: f64::NAN,
                ..base.clone()
            },
            GuiCleanOptions {
                enhance_strength: -0.1,
                ..base.clone()
            },
            GuiCleanOptions {
                enhance_strength: 1.5,
                ..base.clone()
            },
            GuiCleanOptions {
                enhance_strength: f64::NAN,
                ..base.clone()
            },
            GuiCleanOptions {
                clean_dpi: 20.0,
                ..base.clone()
            },
            GuiCleanOptions {
                clean_dpi: 700.0,
                ..base.clone()
            },
            GuiCleanOptions {
                margin_mode: "letter".to_string(),
                ..base.clone()
            },
            GuiCleanOptions {
                clean_mode: "color".to_string(),
                ..base.clone()
            },
        ] {
            assert!(bad.to_core().is_err());
        }

        let mut bad_rot = base.clone();
        bad_rot.rotate_pages.insert(1, 45);
        assert!(bad_rot.to_core().is_err());

        let mut zero_rot = base.clone();
        zero_rot.rotate_pages.insert(0, 90);
        assert!(zero_rot.to_core().is_err());

        let mut bad_box = base.clone();
        bad_box.page_overrides.insert(
            1,
            GuiCleanPageOverride {
                content_box: Some([0.8, 0.1, 0.2, 0.9]),
                no_clean: false,
                mode: None,
                ..Default::default()
            },
        );
        assert!(bad_box.to_core().is_err());

        // Dewarp-specific validation: depth range, mode enum, and mesh bounds.
        for bad in [
            GuiCleanOptions {
                dewarp_depth: 0.1,
                ..base.clone()
            },
            GuiCleanOptions {
                dewarp_depth: 6.0,
                ..base.clone()
            },
            GuiCleanOptions {
                dewarp_depth: f64::NAN,
                ..base.clone()
            },
        ] {
            assert!(bad.to_core().is_err());
        }
        let mut bad_dewarp_mode = base.clone();
        bad_dewarp_mode.page_overrides.insert(
            1,
            GuiCleanPageOverride {
                dewarp_mode: Some("manual".to_string()),
                ..Default::default()
            },
        );
        assert!(bad_dewarp_mode.to_core().is_err());
        let mut zero_page = base.clone();
        zero_page
            .page_overrides
            .insert(0, GuiCleanPageOverride::default());
        assert!(zero_page.to_core().is_err());
        let mut bad_mesh = base;
        bad_mesh.page_overrides.insert(
            1,
            GuiCleanPageOverride {
                dewarp_mesh: Some(GuiDewarpMesh {
                    top_pts: vec![[0.0, 0.9], [1.0, 0.9]],
                    bottom_pts: vec![[0.0, 0.1], [1.0, 0.1]],
                    depth_perception: 2.0,
                }),
                ..Default::default()
            },
        );
        assert!(bad_mesh.to_core().is_err());
    }

    #[test]
    fn gui_clean_options_ink_contrast_deserializes_defaults_and_overrides() {
        let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "whiten": true,
            "whitenStrength": 0.6
        }))
        .expect("legacy JSON without ink contrast fields");
        assert!(!legacy.darken_ink);
        assert!((legacy.ink_strength - pdfukei::clean::DEFAULT_INK_STRENGTH).abs() < 1e-12);
        assert!(legacy.whiten);
        assert!((legacy.whiten_strength - 0.6).abs() < 1e-12);

        let configured: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "darkenInk": true,
            "inkStrength": 0.25
        }))
        .expect("configured ink contrast fields");
        let core = configured.to_core().expect("valid ink contrast options");
        assert!(core.darken_ink);
        assert!((core.ink_strength - 0.25).abs() < 1e-12);
    }

    #[test]
    fn gui_clean_options_protect_figures_deserializes_default_true_and_overrides() {
        let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "darkenInk": true,
            "inkStrength": 0.8
        }))
        .expect("legacy JSON without protectFigures");
        assert!(legacy.protect_figures);
        assert!(legacy.to_core().unwrap().protect_figures);

        let enabled: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "darkenInk": true,
            "protectFigures": true
        }))
        .expect("protectFigures true");
        assert!(enabled.to_core().unwrap().protect_figures);

        let disabled: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "darkenInk": true,
            "protectFigures": false
        }))
        .expect("protectFigures false");
        assert!(!disabled.protect_figures);
        assert!(!disabled.to_core().unwrap().protect_figures);
    }

    #[test]
    fn gui_clean_options_enhance_text_deserializes_defaults_and_overrides() {
        let legacy: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "whiten": true,
            "whitenStrength": 0.6
        }))
        .expect("legacy JSON without enhance text fields");
        assert!(!legacy.enhance_text);
        assert!((legacy.enhance_strength - pdfukei::clean::DEFAULT_ENHANCE_STRENGTH).abs() < 1e-12);
        let core = legacy.to_core().expect("legacy defaults valid");
        assert!(!core.enhance_text);
        assert!((core.enhance_strength - 0.5).abs() < 1e-12);
        assert!(!core.is_layer2_enabled() || core.whiten);

        let configured: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enhanceText": true,
            "enhanceStrength": 0.25
        }))
        .expect("configured enhance text fields");
        let core = configured.to_core().expect("valid enhance text options");
        assert!(core.enhance_text);
        assert!((core.enhance_strength - 0.25).abs() < 1e-12);
        assert!(core.is_layer2_enabled());

        let zero: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enhanceText": true,
            "enhanceStrength": 0.0
        }))
        .expect("zero enhance strength");
        let core = zero.to_core().unwrap();
        assert!(core.enhance_text);
        assert!(
            !core.is_layer2_enabled(),
            "standalone strength 0 must not enable Layer 2"
        );

        let invalid: GuiCleanOptions = serde_json::from_value(serde_json::json!({
            "enhanceText": true,
            "enhanceStrength": 1.5
        }))
        .expect("serde accepts range; validation rejects");
        let err = invalid.to_core().unwrap_err();
        assert!(err.contains("文字の明瞭化の強さ"), "err={err}");
        assert!(
            !err.contains("--enhance-strength"),
            "GUI error must be Japanese"
        );
    }

    #[test]
    fn gui_clean_file_overrides_apply_rotations_and_page_overrides() {
        let mut core = GuiCleanOptions::default().to_core().unwrap();
        let file_ov: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
            "rotatePages": { "2": 90 },
            "pageOverrides": {
                "1": { "noClean": true, "mode": "mono" },
                "3": { "contentBox": [0.05, 0.05, 0.95, 0.95] },
                "4": {
                    "dewarpMode": "off",
                    "dewarpMesh": {
                        "topPts": [[0.0, 0.02], [1.0, 0.01]],
                        "bottomPts": [[0.0, 0.98], [1.0, 0.99]],
                        "depthPerception": 3.0
                    }
                }
            }
        }))
        .unwrap();
        file_ov.apply_to(&mut core).unwrap();
        assert_eq!(core.rotate_pages.get(&2), Some(&Rotation::Deg90));
        let p1 = core.page_overrides.get(&1).unwrap();
        assert!(p1.no_clean);
        assert_eq!(p1.mode, Some(PageCleanModeOverride::Mono));
        let p3 = core.page_overrides.get(&3).unwrap();
        assert!(p3.content_box.is_some());
        let p4 = core.page_overrides.get(&4).unwrap();
        assert_eq!(p4.dewarp_mode, Some(PageDewarpOverride::Off));
        assert!((p4.dewarp_mesh.as_ref().unwrap().depth_perception - 3.0).abs() < 1e-12);

        let invalid: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
            "rotatePages": { "1": 30 }
        }))
        .unwrap();
        assert!(invalid.apply_to(&mut core).is_err());
    }

    #[test]
    fn render_cleaned_page_preview_returns_after_png_for_synthetic_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("synthetic.pdf");
        write_inspect_parity_pdf(&input, false);

        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                enabled: true,
                whiten: false,
                despeckle: false,
                clean_dpi: 72.0,
                ..GuiCleanOptions::default()
            },
            ..default_gui_options()
        };
        let mut core = options.to_core(BTreeMap::new()).unwrap();
        let before = pdfukei::preview::render_page_preview_png(&input, 1, 480.0).unwrap();
        assert!((before.width_pt - 400.0).abs() < 0.01);
        assert!((before.height_pt - 600.0).abs() < 0.01);
        let after =
            pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 480.0).unwrap();
        assert!(after.width_pt > 0.0 && after.height_pt > 0.0);
        assert!(after.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(after.width > 0 && after.height > 0);
        assert!(after.width <= 480);
        assert_ne!(
            before.png_bytes, after.png_bytes,
            "After preview must reflect Layer 1 cleanup"
        );

        // Output page 2 (from split spread) is renderable too; out-of-range errors.
        let out2 =
            pdfukei::preview::render_cleaned_page_preview_png(&input, 2, &core, 480.0).unwrap();
        assert!(out2.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(matches!(
            pdfukei::preview::render_cleaned_page_preview_png(&input, 0, &core, 480.0),
            Err(PdfukeiError::ZeroPageNumber { .. })
        ));
        assert!(matches!(
            pdfukei::preview::render_cleaned_page_preview_png(&input, 99, &core, 480.0),
            Err(PdfukeiError::PageOutOfRange { .. })
        ));

        // Layer 2 whitening + per-file page override also flows through.
        core.clean.whiten = true;
        core.clean.mode = CleanMode::Gray;
        let file_ov = GuiCleanFileOverrides {
            rotate_pages: BTreeMap::new(),
            page_overrides: BTreeMap::from([(
                2,
                GuiCleanPageOverride {
                    mode: Some("off".to_string()),
                    ..Default::default()
                },
            )]),
        };
        file_ov.apply_to(&mut core.clean).unwrap();
        let preview2 =
            pdfukei::preview::render_cleaned_page_preview_png(&input, 2, &core, 320.0).unwrap();
        assert!(preview2.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn estimate_dewarp_mesh_ipc_returns_auto_and_manual_meshes_and_preview_dewarps() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("dewarp.pdf");
        write_inspect_parity_pdf(&input, false);
        let path = input.to_string_lossy().to_string();
        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                dewarp: true,
                clean_dpi: 72.0,
                ..GuiCleanOptions::default()
            },
            ..default_gui_options()
        };

        // Auto estimate always returns a mesh (flat pages keep the identity-ish curve).
        let estimate =
            estimate_dewarp_mesh_impl(path.clone(), 1, options.clone(), None, None).unwrap();
        let auto_mesh = estimate.mesh.expect("auto estimate returns a mesh");
        assert!((0.5..=5.0).contains(&auto_mesh.depth_perception));

        // Manual mesh override is returned verbatim (and wins over auto).
        let manual = GuiDewarpMesh {
            top_pts: vec![[0.0, 0.02], [0.5, 0.0], [1.0, 0.01]],
            bottom_pts: vec![[0.0, 0.98], [0.5, 1.0], [1.0, 0.99]],
            depth_perception: 2.5,
        };
        let clean_overrides = GuiCleanFileOverrides {
            page_overrides: BTreeMap::from([(
                1,
                GuiCleanPageOverride {
                    dewarp_mesh: Some(manual.clone()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let manual_estimate = estimate_dewarp_mesh_impl(
            path.clone(),
            1,
            options.clone(),
            None,
            Some(clean_overrides.clone()),
        )
        .unwrap();
        let manual_mesh = manual_estimate.mesh.expect("manual mesh");
        assert!((manual_mesh.depth_perception - 2.5).abs() < 1e-12);

        // After preview applies the dewarp and differs from the plain cleaned preview.
        let mut core = options.to_core(BTreeMap::new()).unwrap();
        let plain =
            pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 320.0).unwrap();
        clean_overrides.apply_to(&mut core.clean).unwrap();
        let dearped =
            pdfukei::preview::render_cleaned_page_preview_png(&input, 1, &core, 320.0).unwrap();
        assert!(dearped.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_ne!(plain.png_bytes, dearped.png_bytes);

        // Out-of-range output pages surface as GUI Japanese errors.
        let err = estimate_dewarp_mesh_impl(path, 99, options, None, None).unwrap_err();
        assert!(!err.contains("--"), "no CLI terms in GUI errors: {err}");
    }

    #[test]
    fn speculative_schedule_runs_locally_and_reuses_cache_for_preview() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("spec.pdf");
        write_inspect_parity_pdf(&input, false);
        let manager = SpeculativeManager::new();
        let path_str = input.to_string_lossy().to_string();
        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                whiten: true,
                clean_dpi: 72.0,
                ..GuiCleanOptions::default()
            },
            ..default_gui_options()
        };
        let status = schedule_speculative_impl(
            &manager,
            path_str.clone(),
            options.clone(),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(status == "started" || status == "ready", "status={status}");

        let mut ready = false;
        for _ in 0..400 {
            let st = speculative_status_impl(
                &manager,
                path_str.clone(),
                options.clone(),
                None,
                None,
                None,
            )
            .unwrap();
            if st == "ready" {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(ready, "speculative job must become ready");

        // Cache hit returns ready immediately on re-schedule.
        let again = schedule_speculative_impl(
            &manager,
            path_str.clone(),
            options.clone(),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(again, "ready");

        // Cleaned preview path uses the cached speculative result.
        let (core_opts, _) = build_speculative_inputs(options.clone(), None, None, None).unwrap();
        let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
        let preview = manager
            .render_cached_preview(&key, 1, 400.0)
            .expect("cached preview available")
            .expect("png rendered");
        assert!(preview.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let zero = manager
            .render_cached_preview(&key, 0, 400.0)
            .expect("zero page returns error result");
        assert!(matches!(
            zero,
            Err(PdfukeiError::ZeroPageNumber {
                flag: "output_page_number"
            })
        ));

        // Queue deletion / window close releases cached entries.
        manager.cancel_and_remove_file(&input);
        let st = speculative_status_impl(&manager, path_str, options, None, None, None).unwrap();
        assert_eq!(st, "missing");
    }

    #[test]
    fn render_cleaned_pages_preview_impl_batches_misses_and_preserves_order() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("spread.pdf");
        write_inspect_parity_pdf(&input, false);
        let manager = SpeculativeManager::new();
        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                whiten: true,
                clean_dpi: 72.0,
                ..GuiCleanOptions::default()
            },
            ..default_gui_options()
        };

        assert!(
            render_cleaned_pages_preview_impl(
                &manager,
                &input,
                &[],
                options.clone(),
                None,
                None,
                320.0
            )
            .unwrap()
            .is_empty()
        );

        let forward = render_cleaned_pages_preview_impl(
            &manager,
            &input,
            &[1, 2],
            options.clone(),
            None,
            None,
            320.0,
        )
        .unwrap();
        assert_eq!(forward.len(), 2);
        assert_eq!(forward[0].page_number, 1);
        assert_eq!(forward[1].page_number, 2);
        assert!(forward[0].data_url.starts_with("data:image/png;base64,"));
        assert!(forward[1].data_url.starts_with("data:image/png;base64,"));

        let reverse = render_cleaned_pages_preview_impl(
            &manager,
            &input,
            &[2, 1],
            options.clone(),
            None,
            None,
            320.0,
        )
        .unwrap();
        assert_eq!(reverse[0].page_number, 2);
        assert_eq!(reverse[1].page_number, 1);
        assert_eq!(reverse[0].data_url, forward[1].data_url);
        assert_eq!(reverse[1].data_url, forward[0].data_url);

        // Populate speculative cache and confirm batch path returns cached entries identically.
        let path_str = input.to_string_lossy().to_string();
        schedule_speculative_impl(&manager, path_str, options.clone(), None, None, None, None)
            .unwrap();
        let (core_opts, _) = build_speculative_inputs(options.clone(), None, None, None).unwrap();
        let key = SpeculativeKey::new(&input, &core_opts, None).unwrap();
        let mut ready = false;
        for _ in 0..400 {
            if manager.status(&key) == pdfukei::speculative::SpeculativeStatus::Ready {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(ready, "speculative cache must become ready");
        let cached_rev = render_cleaned_pages_preview_impl(
            &manager,
            &input,
            &[2, 1],
            options,
            None,
            None,
            320.0,
        )
        .unwrap();
        assert_eq!(cached_rev[0].page_number, 2);
        assert_eq!(cached_rev[1].page_number, 1);
        assert!(cached_rev[0].data_url.starts_with("data:image/png;base64,"));
        assert!(cached_rev[1].data_url.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn speculative_schedule_never_connects_with_openai_compat_or_missing_ocr_model() {
        use std::io::ErrorKind;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("local.pdf");
        write_inspect_parity_pdf(&input, false);
        let manager = SpeculativeManager::new();
        let options = default_gui_options();
        let ocr = GuiOcrOptions {
            engine: "orono-tiny".to_string(),
            model: None,
            min_score: 0.5,
            no_split: false,
            force_ocr: false,
            sidecar: false,
        };
        // Point the model directory at a missing path so a download attempt
        // would be required if the speculative job tried to fetch models.
        let missing_dir = dir.path().join("missing-ocr-models");
        let mut ocr_with_missing = ocr;
        // `GuiOcrOptions` intentionally has no model_dir field (CLI-only), so
        // verify the local readiness helper also returns false for an absent dir.
        assert!(!pdfukei::speculative::ocr_model_ready_locally(
            &OcrOptions {
                engine: "orono-tiny".to_string(),
                model_dir: Some(missing_dir),
                ..Default::default()
            }
        ));

        let ai = GuiAiOptions {
            provider: "openai-compat".to_string(),
            heuristic_refine: true,
            apply_rename: false,
            rename_overrides: None,
            ai_base_url: Some(format!("http://{addr}/v1/")),
            ai_model: Some("mock".to_string()),
            ai_api_key_env: None,
            ai_key_session: Some("dummy".to_string()),
            ai_timeout_secs: Some(2),
            ai_comm_log: None,
        };
        ocr_with_missing.no_split = false;
        let path_str = input.to_string_lossy().to_string();
        let status = schedule_speculative_impl(
            &manager,
            path_str.clone(),
            options.clone(),
            None,
            None,
            Some(ocr_with_missing),
            Some(ai),
        )
        .unwrap();
        assert!(status == "started" || status == "ready", "status={status}");
        for _ in 0..400 {
            if speculative_status_impl(
                &manager,
                path_str.clone(),
                options.clone(),
                None,
                None,
                None,
            )
            .unwrap()
                == "ready"
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        match listener.accept() {
            Err(err) if err.kind() == ErrorKind::WouldBlock => {}
            Ok((_stream, peer)) => panic!("unexpected connection from speculative job: {peer}"),
            Err(other) => panic!("unexpected listener error: {other}"),
        }
    }
}
