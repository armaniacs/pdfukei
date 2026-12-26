// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use pdfukei::PdfukeiError;
use pdfukei::ai::openai_compat::{AiCommLogger, CommLogTarget, default_comm_log_dir};
use pdfukei::ai::{AiProvider, MetadataSuggestion};
use pdfukei::clean::{
    CleanMode, CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
    PageCleanOverride, PageDewarpOverride,
};
use pdfukei::cli::{build_split_options, file_name_of};
use pdfukei::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use pdfukei::geometry::Rotation;
use pdfukei::ocr::OcrOptions;
use pdfukei::ocr::engine::DEFAULT_ENGINE_ID;
use pdfukei::preview::{
    InspectResponseDto, estimate_cleaned_page_dewarp, inspect_pdf_file_with_text_layer,
};
use pdfukei::speculative::{
    ScheduleOutcome, SpeculativeKey, SpeculativeManager, SpeculativeStatus,
    run_local_speculative_stage,
};
use pdfukei::splitter::SplitOptions;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

mod ai;
mod batch;
mod ocr;
mod preview;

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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
    /// Parse optional enum strings with the legacy trimmed/empty semantics.
    fn parse_optional_enum<T: FromStr<Err = PdfukeiError>>(
        raw: Option<&str>,
    ) -> Result<Option<T>, String> {
        match raw.map(str::trim) {
            Some(s) if !s.is_empty() => Ok(Some(T::from_str(s).map_err(format_gui_error)?)),
            _ => Ok(None),
        }
    }

    fn apply_to(&self, page: usize, target: &mut PageCleanOverride) -> Result<(), String> {
        if page == 0 {
            return Err(format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "clean_page_overrides",
            }));
        }
        if let Some([x0, y0, x1, y1]) = self.content_box {
            let rect = NormalizedRect { x0, y0, x1, y1 };
            rect.validate().map_err(format_gui_error)?;
            target.content_box = Some(rect);
        }
        if self.no_clean {
            target.no_clean = true;
        }
        if let Some(mode) =
            Self::parse_optional_enum::<PageCleanModeOverride>(self.mode.as_deref())?
        {
            target.mode = Some(mode);
        }
        if let Some(dewarp_mode) =
            Self::parse_optional_enum::<PageDewarpOverride>(self.dewarp_mode.as_deref())?
        {
            target.dewarp_mode = Some(dewarp_mode);
        }
        if let Some(mesh) = &self.dewarp_mesh {
            target.dewarp_mesh = Some(mesh.to_core()?);
        }
        Ok(())
    }

    fn to_core(&self, page: usize) -> Result<PageCleanOverride, String> {
        let mut target = PageCleanOverride::default();
        self.apply_to(page, &mut target)?;
        Ok(target)
    }
}

/// Scan-cleanup settings sent from the GUI (CLI `--clean` family parity).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct GuiCleanOptions {
    enabled: bool,
    auto_rotate: bool,
    adaptive_gutter: bool,
    margin_mode: String,
    whiten: bool,
    whiten_strength: f64,
    darken_ink: bool,
    ink_strength: f64,
    enhance_text: bool,
    enhance_strength: f64,
    super_res: bool,
    super_res_model_dir: Option<PathBuf>,
    protect_figures: bool,
    despeckle: bool,
    clean_mode: String,
    clean_dpi: f32,
    dewarp: bool,
    dewarp_depth: f64,
    rotate_pages: BTreeMap<usize, i64>,
    page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
}

impl Default for GuiCleanOptions {
    fn default() -> Self {
        // Derive every default from the core `CleanOptions::default()` so the
        // Tauri DTO cannot drift from CLI/library defaults.
        let core = CleanOptions::default();
        Self {
            enabled: false,
            auto_rotate: core.auto_rotate,
            adaptive_gutter: core.adaptive_gutter,
            margin_mode: core.margin_mode.as_str().to_string(),
            whiten: core.whiten,
            whiten_strength: core.whiten_strength,
            darken_ink: core.darken_ink,
            ink_strength: core.ink_strength,
            enhance_text: core.enhance_text,
            enhance_strength: core.enhance_strength,
            super_res: core.super_res,
            super_res_model_dir: core.super_res_model_dir.clone(),
            protect_figures: core.protect_figures,
            despeckle: core.despeckle,
            clean_mode: core.mode.as_str().to_string(),
            clean_dpi: core.dpi,
            dewarp: core.dewarp,
            dewarp_depth: core.dewarp_depth,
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
            super_res: self.super_res,
            super_res_model_dir: self.super_res_model_dir.clone(),
            rotate_pages,
            page_overrides,
        };
        clean.validate().map_err(format_gui_error)?;
        Ok(clean)
    }
}

/// Per-file clean overrides (page rotations and per-output-page overrides).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GuiCleanFileOverrides {
    #[serde(default)]
    rotate_pages: BTreeMap<usize, i64>,
    #[serde(default)]
    page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
}

impl GuiCleanFileOverrides {
    fn apply_to(&self, clean: &mut CleanOptions) -> Result<(), String> {
        let mut candidate = clean.clone();
        candidate
            .rotate_pages
            .extend(parse_gui_rotate_pages(&self.rotate_pages)?);
        for (&page, ov) in &self.page_overrides {
            ov.apply_to(page, candidate.page_overrides.entry(page).or_default())?;
        }
        candidate.validate().map_err(format_gui_error)?;
        *clean = candidate;
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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

/// Shared AI provider/request settings flattened into both `GuiAiOptions` and
/// `GuiSuggestOptions` so the JSON contract stays camelCase and flat.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiAiRequestOptions {
    #[serde(default = "default_ai_provider")]
    pub(crate) provider: String,
    #[serde(default = "default_heuristic_refine")]
    pub(crate) heuristic_refine: bool,
    #[serde(default)]
    pub(crate) ai_base_url: Option<String>,
    #[serde(default)]
    pub(crate) ai_model: Option<String>,
    #[serde(default)]
    pub(crate) ai_api_key_env: Option<String>,
    /// Session-memory API key (never persisted; see `ai_metadata.js`).
    #[serde(default)]
    pub(crate) ai_key_session: Option<String>,
    #[serde(default)]
    pub(crate) ai_timeout_secs: Option<u64>,
    #[serde(default)]
    pub(crate) ai_comm_log: Option<String>,
}

/// AI metadata options for the GUI batch flow (`None` = no suggestions).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiAiOptions {
    #[serde(flatten)]
    pub(crate) ai: GuiAiRequestOptions,
    #[serde(default)]
    pub(crate) apply_rename: bool,
    #[serde(default)]
    pub(crate) rename_overrides: Option<BTreeMap<String, String>>,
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
        PdfukeiError::SuperResModel(msg) => format!(
            "超解像モデルの準備に失敗しました: {}",
            msg.replace("--super-res-model-dir", "モデルフォルダーの指定")
        ),
        PdfukeiError::SuperResInference(msg) => {
            format!("超解像処理に失敗しました: {msg}")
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

/// Resolve GUI request DTOs into core split options through one shared path.
///
/// Validation order is part of the GUI contract: page overrides -> split options -> clean overrides.
/// `no_split_from_ocr` mirrors the OCR pane's split toggle when OCR settings are present.
pub(crate) fn resolve_gui_split_options(
    options: &GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<&GuiCleanFileOverrides>,
    no_split_from_ocr: Option<bool>,
) -> Result<SplitOptions, String> {
    let overrides = parse_page_overrides(page_overrides)?;
    let mut core_opts = options.to_core(overrides)?;
    if let Some(clean_overrides) = clean_overrides {
        clean_overrides.apply_to(&mut core_opts.clean)?;
    }
    if let Some(no_split) = no_split_from_ocr {
        core_opts.no_split = no_split;
    }
    Ok(core_opts)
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

/// Shared inspection path for the Tauri command and backend tests: one file
/// read and one parse feed both the inspection DTO and the text-layer summary.
fn inspect_pdf_impl(path: String, core_opts: &SplitOptions) -> Result<InspectResponseDto, String> {
    let p = PathBuf::from(&path);
    let inspected = inspect_pdf_file_with_text_layer(&p, core_opts)
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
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
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
    tauri::async_runtime::spawn_blocking(move || inspect_pdf_impl(path, &core_opts))
        .await
        .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn render_page_preview(
    path: String,
    page_number: usize,
    max_width: Option<f32>,
) -> Result<preview::PreviewResponse, String> {
    let target_w = preview_target_width(max_width);
    tauri::async_runtime::spawn_blocking(move || {
        preview::render_page_preview_impl(Path::new(&path), page_number, target_w)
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
    let no_split_from_ocr = ocr.as_ref().map(|o| o.no_split);
    let core_opts = resolve_gui_split_options(
        &options,
        page_overrides,
        clean_overrides.as_ref(),
        no_split_from_ocr,
    )?;
    let local_ocr = match ocr {
        Some(gui_ocr) => Some(gui_ocr.to_core()?),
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
        let _ = parse_gui_ai_provider(&ai_opts.ai.provider)?;
    }
    let (core_opts, local_ocr) =
        build_speculative_inputs(options, page_overrides, clean_overrides, ocr)?;
    if core_opts.clean.super_res
        && !pdfukei::clean::super_res::is_local_super_res_backend_available(
            core_opts.clean.super_res_model_dir.as_deref(),
        )
    {
        // Keep speculative work strictly local: never download the super-resolution model here.
        return Ok("skipped".to_string());
    }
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

/// Event name for super-resolution model download/preparation progress.
const SUPER_RES_MODEL_PROGRESS_EVENT: &str = "pdfukei://super-res-model-progress";

/// Default preview width (px) shared by all preview commands.
const DEFAULT_PREVIEW_MAX_WIDTH: f32 = 960.0;

fn preview_target_width(max_width: Option<f32>) -> f32 {
    max_width.unwrap_or(DEFAULT_PREVIEW_MAX_WIDTH)
}

/// Build the super-resolution model progress callback shared by preview
/// commands so every preview path emits the same event shape.
fn super_res_progress_handler(
    app: &AppHandle,
) -> impl Fn(&pdfukei::ocr::ModelDownloadProgress) + Send + 'static {
    let app = app.clone();
    move |p| {
        let _ = app.emit(
            SUPER_RES_MODEL_PROGRESS_EVENT,
            preview::super_res_model_progress_event(p),
        );
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn render_cleaned_page_preview(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<preview::PreviewResponse, String> {
    let target_w = preview_target_width(max_width);
    let manager = Arc::clone(&speculative.manager);
    tauri::async_runtime::spawn_blocking(move || {
        let on_model = super_res_progress_handler(&app);
        preview::render_cleaned_page_preview_impl_with_progress(
            &manager,
            Path::new(&path),
            output_page_number,
            options,
            page_overrides,
            clean_overrides,
            target_w,
            Some(&on_model),
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn render_cleaned_pages_preview(
    app: AppHandle,
    speculative: State<'_, SpeculativeState>,
    path: String,
    output_page_numbers: Vec<usize>,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<Vec<preview::PreviewResponse>, String> {
    let target_w = preview_target_width(max_width);
    let manager = Arc::clone(&speculative.manager);
    tauri::async_runtime::spawn_blocking(move || {
        let on_model = super_res_progress_handler(&app);
        preview::render_cleaned_pages_preview_impl_with_progress(
            &manager,
            Path::new(&path),
            &output_page_numbers,
            options,
            page_overrides,
            clean_overrides,
            target_w,
            Some(&on_model),
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
async fn render_cleaned_comparison_preview(
    app: AppHandle,
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<preview::ComparisonPreviewResponse, String> {
    let target_w = preview_target_width(max_width);
    tauri::async_runtime::spawn_blocking(move || {
        let on_model = super_res_progress_handler(&app);
        preview::render_cleaned_comparison_preview_impl_with_progress(
            Path::new(&path),
            output_page_number,
            options,
            page_overrides,
            clean_overrides,
            target_w,
            Some(&on_model),
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// Explicitly resolve/warm up the super-resolution model, reporting download
/// progress on `pdfukei://super-res-model-progress`.
#[tauri::command]
async fn provision_super_res_model(
    app: AppHandle,
    model_dir: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let emit_progress = |event: preview::SuperResModelProgressEvent| {
            let _ = app.emit(SUPER_RES_MODEL_PROGRESS_EVENT, event);
        };
        emit_progress(preview::SuperResModelProgressEvent {
            percent: 0,
            message: "超解像モデルの準備を確認しています…".to_string(),
        });
        let on_model = super_res_progress_handler(&app);
        let result = preview::provision_super_res_model_impl(
            model_dir.as_deref().map(Path::new),
            Some(&on_model),
        );
        if result.is_ok() {
            emit_progress(preview::SuperResModelProgressEvent {
                percent: 100,
                message: "超解像モデルの準備が完了しました".to_string(),
            });
        }
        result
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
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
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
) -> Result<batch::BatchResponse, String> {
    let manager = Arc::clone(&speculative.manager);
    tauri::async_runtime::spawn_blocking(move || {
        let progress_app = app.clone();
        let emit_progress = |event: batch::ProgressEvent| {
            let _ = progress_app.emit("pdfukei://progress", event);
        };
        let progress = batch::ProgressEmitter::new(&emit_progress);
        let network_app = app.clone();
        let network_sink: ai::NetworkSink = Arc::new(move |event| {
            let _ = network_app.emit("pdfukei://ai-network-status", event);
        });
        batch::process_batch_impl(
            &progress,
            Some(&network_sink),
            &manager,
            files,
            output_dir,
            options,
            file_overrides,
            clean_file_overrides,
            force,
            ocr,
            ai,
            force_ocr_overrides,
        )
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// Options for the single-file metadata preview (`suggest_metadata`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiSuggestOptions {
    #[serde(default)]
    pub(crate) ocr: Option<GuiOcrOptions>,
    #[serde(flatten)]
    pub(crate) ai: GuiAiRequestOptions,
}

/// Preview a metadata suggestion for one file (no output is written).
#[tauri::command]
async fn suggest_metadata(
    app: AppHandle,
    path: String,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    suggest: GuiSuggestOptions,
) -> Result<MetadataSuggestion, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let progress_app = app.clone();
        let progress = move |active: bool,
                             stage: &'static str,
                             message: String,
                             page_done: Option<usize>,
                             page_total: Option<usize>| {
            emit_suggest_progress(
                Some(&progress_app),
                active,
                stage,
                message,
                page_done,
                page_total,
            );
        };
        let network_app = app.clone();
        let network_sink: ai::NetworkSink = Arc::new(move |event| {
            let _ = network_app.emit("pdfukei://ai-network-status", event);
        });
        let result = ai::suggest_metadata_impl(
            &progress,
            Some(&network_sink),
            &path,
            options,
            page_overrides,
            clean_overrides,
            &suggest,
        );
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
    batch::latest_batch_measurement_markdown()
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
            render_cleaned_comparison_preview,
            provision_super_res_model,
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
    use pdfukei::cli::{ensure_writable_output, resolve_batch_output_path};
    use pdfukei::ocr::ModelDownloadProgress;
    use pdfukei::pdf_text::TextEmbedMode;
    use pdfukei::pipeline::RenameAction;

    fn noop_suggest_progress(
        _active: bool,
        _stage: &'static str,
        _message: String,
        _page_done: Option<usize>,
        _page_total: Option<usize>,
    ) {
    }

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
        let err = batch::pre_cache_ensure_writable(&input, &output, false, false)
            .expect_err("existing output must be refused");
        assert!(format!("{err:#}").contains("--force"));
        assert_eq!(manager.status(&key), SpeculativeStatus::Ready);

        // Retry with force still reuses the cached result exactly once.
        assert!(batch::pre_cache_ensure_writable(&input, &output, true, false).is_ok());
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
    fn process_batch_impl_emits_progress_and_commits_without_app_handle() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_inspect_parity_pdf(&input, false);
        let out_dir = dir.path().join("out");
        let manager = SpeculativeManager::new();
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |event: batch::ProgressEvent| events.borrow_mut().push(event);
        let progress = batch::ProgressEmitter::new(&emit);
        batch::store_last_batch_measurement(Some(
            pdfukei::ocr::measurement::OcrMeasurement::default(),
        ));
        let response = batch::process_batch_impl(
            &progress,
            None,
            &manager,
            vec![input.to_string_lossy().to_string()],
            Some(out_dir.to_string_lossy().to_string()),
            default_gui_options(),
            None,
            None,
            Some(false),
            None,
            None,
            None,
        )
        .expect("batch service works without AppHandle");
        assert_eq!(response.total_files, 1);
        assert_eq!(response.succeeded, 1);
        assert_eq!(response.failed, 0);
        let output = response.results[0]
            .output_path
            .as_ref()
            .expect("output path");
        assert!(Path::new(output).is_file(), "output PDF must be saved");
        let events = events.into_inner();
        assert!(events.iter().any(|e| e.stage == "processing"));
        let done = events
            .iter()
            .find(|e| e.stage == "done")
            .expect("done event");
        assert_eq!(done.percent, 100);
        assert!(done.message.starts_with("完了: scan.pdf"));
        // A batch without OCR clears the previous latest-batch measurement.
        assert!(get_ocr_measurement_report().is_none());
    }

    #[test]
    fn suggest_metadata_preview_does_not_touch_latest_batch_measurement() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_text_pdf(&input, &["Seikyu-sho"]);
        batch::store_last_batch_measurement(Some(
            pdfukei::ocr::measurement::OcrMeasurement::default(),
        ));
        let before = batch::latest_batch_measurement_markdown();
        let dto = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            None,
            &GuiSuggestOptions {
                ocr: None,
                ai: GuiAiRequestOptions {
                    provider: "heuristic".to_string(),
                    heuristic_refine: true,
                    ai_base_url: None,
                    ai_model: None,
                    ai_api_key_env: None,
                    ai_key_session: None,
                    ai_timeout_secs: None,
                    ai_comm_log: None,
                },
            },
        )
        .expect("heuristic suggestion");
        assert_eq!(dto.provider_used, "heuristic");
        assert_eq!(batch::latest_batch_measurement_markdown(), before);
        batch::store_last_batch_measurement(None);
    }

    #[test]
    fn suggest_metadata_impl_returns_heuristic_proposal_without_app() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
        let dto = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            None,
            &GuiSuggestOptions {
                ocr: None,
                ai: GuiAiRequestOptions {
                    provider: "heuristic".to_string(),
                    heuristic_refine: true,
                    ai_base_url: None,
                    ai_model: None,
                    ai_api_key_env: None,
                    ai_key_session: None,
                    ai_timeout_secs: None,
                    ai_comm_log: None,
                },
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
        let err = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            None,
            &GuiSuggestOptions {
                ocr: None,
                ai: GuiAiRequestOptions {
                    provider: "gpt".to_string(),
                    heuristic_refine: true,
                    ai_base_url: None,
                    ai_model: None,
                    ai_api_key_env: None,
                    ai_key_session: None,
                    ai_timeout_secs: None,
                    ai_comm_log: None,
                },
            },
        )
        .expect_err("unknown provider must fail");
        assert!(err.contains("AIプロバイダ名が不正"), "unexpected: {err}");
    }

    #[test]
    fn gui_ai_option_dtos_keep_flat_camel_case_json_contract() {
        let suggest: GuiSuggestOptions = serde_json::from_value(serde_json::json!({
            "ocr": null,
            "provider": "openai-compat",
            "heuristicRefine": false,
            "aiBaseUrl": "https://x/v1",
            "aiModel": "m",
            "aiApiKeyEnv": "K",
            "aiKeySession": "sk",
            "aiTimeoutSecs": 45,
            "aiCommLog": "/tmp/log"
        }))
        .expect("legacy flat suggest payload");
        assert_eq!(suggest.ai.provider, "openai-compat");
        assert!(!suggest.ai.heuristic_refine);
        assert_eq!(suggest.ai.ai_base_url.as_deref(), Some("https://x/v1"));
        assert_eq!(suggest.ai.ai_model.as_deref(), Some("m"));
        assert_eq!(suggest.ai.ai_api_key_env.as_deref(), Some("K"));
        assert_eq!(suggest.ai.ai_key_session.as_deref(), Some("sk"));
        assert_eq!(suggest.ai.ai_timeout_secs, Some(45));
        assert_eq!(suggest.ai.ai_comm_log.as_deref(), Some("/tmp/log"));

        let batch: GuiAiOptions = serde_json::from_value(serde_json::json!({
            "provider": "heuristic",
            "applyRename": true,
            "renameOverrides": { "/a.pdf": "x" },
            "aiModel": "m2"
        }))
        .expect("legacy flat batch payload");
        assert_eq!(batch.ai.provider, "heuristic");
        assert!(batch.ai.heuristic_refine);
        assert!(batch.apply_rename);
        assert_eq!(batch.rename_overrides.as_ref().unwrap()["/a.pdf"], "x");
        assert_eq!(batch.ai.ai_model.as_deref(), Some("m2"));

        let defaults: GuiSuggestOptions =
            serde_json::from_value(serde_json::json!({})).expect("defaults for empty payload");
        assert_eq!(defaults.ai.provider, "auto");
        assert!(defaults.ai.heuristic_refine);
        assert!(defaults.ocr.is_none());
    }

    #[test]
    fn gui_suggestion_request_builder_is_shared_by_single_and_batch_inputs() {
        let openai = GuiAiRequestOptions {
            provider: "openai-compat".to_string(),
            heuristic_refine: false,
            ai_base_url: Some("https://example.test/v1".to_string()),
            ai_model: Some("m".to_string()),
            ai_api_key_env: Some("MY_KEY".to_string()),
            ai_key_session: Some("sk".to_string()),
            ai_timeout_secs: Some(42),
            ai_comm_log: Some("/tmp/ai.log".to_string()),
        };
        let sink: ai::NetworkSink = Arc::new(|_| {});
        let request = ai::build_suggestion_request(&openai, Some(&sink), "a.pdf").unwrap();
        assert_eq!(request.provider, AiProvider::OpenAiCompat);
        assert!(!request.heuristic_refine);
        let built = request.openai.as_ref().expect("openai request");
        assert_eq!(built.base_url.as_deref(), Some("https://example.test/v1"));
        assert_eq!(built.model.as_deref(), Some("m"));
        assert_eq!(built.api_key_env, "MY_KEY");
        assert_eq!(built.api_key_session.as_deref(), Some("sk"));
        assert_eq!(built.timeout_secs, 42);
        assert_eq!(built.comm_log.as_deref(), Some(Path::new("/tmp/ai.log")));
        assert_eq!(built.file_name.as_deref(), Some("a.pdf"));

        let heuristic = GuiAiRequestOptions {
            provider: "heuristic".to_string(),
            heuristic_refine: true,
            ai_base_url: None,
            ai_model: None,
            ai_api_key_env: None,
            ai_key_session: None,
            ai_timeout_secs: None,
            ai_comm_log: None,
        };
        let request = ai::build_suggestion_request(&heuristic, None, "b.pdf").unwrap();
        assert_eq!(request.provider, AiProvider::Heuristic);
        assert!(request.heuristic_refine);
        assert!(request.openai.is_none());

        let missing_sink = ai::build_suggestion_request(&openai, None, "a.pdf")
            .err()
            .expect("missing network sink must fail");
        assert!(missing_sink.contains("アプリ本体が必要"), "{missing_sink}");
        let bad = GuiAiRequestOptions {
            provider: "gpt".to_string(),
            ..openai
        };
        let err = ai::build_suggestion_request(&bad, Some(&sink), "a.pdf")
            .err()
            .expect("unknown provider must fail");
        assert!(err.contains("AIプロバイダ名が不正"), "{err}");
    }

    #[test]
    fn suggest_metadata_impl_applies_clean_overrides_and_keeps_legacy_default() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        write_text_pdf(&input, &["Seikyu-sho"]);
        let suggest: GuiSuggestOptions =
            serde_json::from_value(serde_json::json!({ "provider": "heuristic" })).unwrap();
        let bad_clean: GuiCleanFileOverrides =
            serde_json::from_value(serde_json::json!({ "rotatePages": { "1": 30 } })).unwrap();
        let err = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            Some(bad_clean),
            &suggest,
        )
        .expect_err("invalid clean overrides must flow into split option resolution");
        assert!(err.contains("回転"), "{err}");

        let good_clean: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
            "rotatePages": { "1": 90 },
            "pageOverrides": { "1": { "noClean": true } }
        }))
        .unwrap();
        let with_clean = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            Some(good_clean),
            &suggest,
        )
        .expect("valid clean overrides still produce a suggestion");
        assert_eq!(with_clean.provider_used, "heuristic");
        let baseline = ai::suggest_metadata_impl(
            &noop_suggest_progress,
            None,
            input.to_str().unwrap(),
            default_gui_options(),
            None,
            None,
            &suggest,
        )
        .expect("legacy payload without cleanOverrides still works");
        assert_eq!(with_clean.suggested_filename, baseline.suggested_filename);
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
            batch::gui_sidecar_output_dir(input, Some(Path::new("/tmp/out")), Some(&ocr_on)),
            Some(PathBuf::from("/tmp/out"))
        );
        assert_eq!(
            batch::gui_sidecar_output_dir(input, None, Some(&ocr_on)),
            Some(PathBuf::from("/tmp/books"))
        );
        assert_eq!(
            batch::gui_sidecar_output_dir(Path::new("scan.pdf"), None, Some(&ocr_on)),
            Some(PathBuf::from("."))
        );
        assert_eq!(
            batch::gui_sidecar_output_dir(input, None, Some(&ocr_off)),
            None
        );
        assert_eq!(batch::gui_sidecar_output_dir(input, None, None), None);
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
            batch::resolve_batch_name(Some("  見積_2026  "), Some("請求書"), true),
            Rename("見積_2026".to_string())
        );
        // Explicit empty override keeps the default even with apply_rename.
        assert_eq!(
            batch::resolve_batch_name(Some("   "), Some("請求書"), true),
            KeepDefault
        );
        assert_eq!(
            batch::resolve_batch_name(None, Some("請求書"), true),
            Rename("請求書".to_string())
        );
        assert_eq!(
            batch::resolve_batch_name(None, Some("請求書"), false),
            KeepDefault
        );
        assert_eq!(batch::resolve_batch_name(None, None, true), KeepDefault);
        // Path traversal in a custom name is neutralized.
        assert_eq!(
            batch::resolve_batch_name(Some("../etc"), Some("請求書"), true),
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
            (
                PdfukeiError::SuperResModel("missing --super-res-model-dir test".to_string()),
                "超解像モデルの準備",
            ),
            (
                PdfukeiError::SuperResInference("boom".to_string()),
                "超解像処理",
            ),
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
            batch::resolve_text_mode(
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
            batch::resolve_text_mode(Some(true), None, "/a.pdf"),
            TextEmbedMode::ReplaceExisting
        );
        assert_eq!(
            batch::resolve_text_mode(None, None, "/a.pdf"),
            TextEmbedMode::KeepExisting
        );
        // override map without this file falls back to global
        assert_eq!(
            batch::resolve_text_mode(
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
            batch::resolve_text_mode(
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
    fn inspect_single_parse_uses_shared_gui_error_formatting() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.pdf");
        let opts = default_gui_options()
            .to_core(BTreeMap::new())
            .expect("valid GUI defaults");
        let expected = pdfukei::preview::inspect_pdf_file(&missing, &opts)
            .map_err(|e| format!("{:#}", format_gui_error(e)))
            .unwrap_err();
        let actual = inspect_pdf_impl(missing.to_string_lossy().to_string(), &opts).unwrap_err();
        assert_eq!(actual, expected);
        assert!(
            actual.contains("PDF '") && actual.contains("を読み込めませんでした"),
            "GUI boundary must return the shared Japanese error: {actual}"
        );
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
        assert_eq!(
            batch::compute_progress_percent(0, 1, "processing", None, None),
            0
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "ocr", Some(1), Some(16)),
            6
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "ocr", Some(8), Some(16)),
            50
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "ocr", Some(15), Some(16)),
            94
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "ocr", Some(16), Some(16)),
            99
        );
        assert_eq!(batch::compute_progress_percent(0, 1, "ai", None, None), 99);
        assert_eq!(
            batch::compute_progress_percent(0, 1, "save", None, None),
            99
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "done", None, None),
            100
        );

        // Two-file batch: file 1 spans 0..50%, file 2 spans 50..100%.
        assert_eq!(
            batch::compute_progress_percent(0, 2, "processing", None, None),
            0
        );
        assert_eq!(
            batch::compute_progress_percent(0, 2, "ocr", Some(8), Some(16)),
            25
        );
        assert_eq!(
            batch::compute_progress_percent(0, 2, "done", None, None),
            50
        );
        assert_eq!(
            batch::compute_progress_percent(1, 2, "processing", None, None),
            50
        );
        assert_eq!(
            batch::compute_progress_percent(1, 2, "ocr", Some(15), Some(16)),
            97
        );
        assert_eq!(
            batch::compute_progress_percent(1, 2, "ocr", Some(16), Some(16)),
            99
        );
        assert_eq!(
            batch::compute_progress_percent(1, 2, "done", None, None),
            100
        );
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
                let units = ocr::model_download_units(&p);
                let pct = batch::compute_progress_percent(0, 1, "model", Some(units), Some(1000));
                assert!(pct >= last, "{index}/{step}: {pct} < {last}");
                assert!(pct <= 99);
                last = pct;
            }
        }
        assert_eq!(last, 99);
        assert_eq!(
            ocr::model_download_units(&sample_download(0, 0, Some(10))),
            0
        );
        assert_eq!(
            ocr::model_download_units(&sample_download(1, 5, Some(10))),
            375
        );
        assert_eq!(
            ocr::model_download_units(&sample_download(3, 10, Some(10))),
            1000
        );
        assert_eq!(ocr::model_download_units(&sample_download(2, 7, None)), 500);
        assert_eq!(
            ocr::model_download_units(&sample_download(0, 99, Some(10))),
            250
        );
    }

    #[test]
    fn model_download_message_shows_file_position_and_megabytes() {
        let mb = 1024 * 1024;
        let p = sample_download(1, 12 * mb + mb / 4, Some(22 * mb));
        assert_eq!(
            ocr::format_model_download_message(0, 1, &p),
            "OCRモデルを取得中 (2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
        );
        assert_eq!(
            ocr::format_model_download_message(1, 3, &p),
            "OCRモデルを取得中 (2/3件・2/4ファイル・12.2/22.0 MB): koume_int8_light.onnx"
        );
        assert_eq!(
            ocr::format_model_download_message(0, 1, &sample_download(0, 5, None)),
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
            let msg = ai::suggest_infer_stage_message(provider);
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
        assert!(batch::validate_batch_inputs(&[a_str.clone(), a_str.clone()]).is_err());
        assert!(batch::validate_batch_inputs(&[a_str.clone(), b_str.clone()]).is_ok());

        #[cfg(unix)]
        {
            let link = dir.path().join("link.pdf");
            std::os::unix::fs::symlink(&a, &link).unwrap();
            let err = batch::validate_batch_inputs(&[a_str, link.to_string_lossy().to_string()])
                .expect_err("symlink duplicate must be rejected");
            assert!(err.contains("複数指定"), "{err}");
        }
    }

    #[test]
    fn latest_batch_measurement_report_is_scoped_to_stored_batch() {
        batch::store_last_batch_measurement(None);
        assert!(get_ocr_measurement_report().is_none());

        batch::store_last_batch_measurement(Some(
            pdfukei::ocr::measurement::OcrMeasurement::default(),
        ));
        let report = get_ocr_measurement_report().expect("stored batch report");
        assert!(report.contains("## OCR measurement"), "{report}");
        assert!(report.contains("- pages: 0"), "{report}");

        batch::store_last_batch_measurement(None);
        assert!(get_ocr_measurement_report().is_none());
    }

    #[test]
    fn preview_response_serializes_page_dimensions_in_camel_case() {
        let response = preview::PreviewResponse {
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
    fn gui_clean_options_default_matches_core_and_empty_json() {
        let defaults = GuiCleanOptions::default();
        assert_eq!(
            defaults.to_core().expect("default GUI options are valid"),
            CleanOptions::default()
        );
        let empty: GuiCleanOptions =
            serde_json::from_value(serde_json::json!({})).expect("empty JSON uses GUI defaults");
        assert_eq!(empty.to_core().unwrap(), CleanOptions::default());
        assert_eq!(empty.margin_mode, MarginMode::default().as_str());
        assert_eq!(empty.clean_mode, CleanMode::default().as_str());
        assert!(empty.protect_figures);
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
    fn resolve_gui_split_options_applies_overrides_clean_and_ocr_no_split() {
        let mut options = default_gui_options();
        options.clean.whiten = true;
        options.clean.clean_mode = "gray".to_string();
        let page_overrides =
            BTreeMap::from([(1usize, "split".to_string()), (2usize, "auto".to_string())]);
        let clean_override: GuiCleanFileOverrides = serde_json::from_value(serde_json::json!({
            "rotatePages": { "2": 90 },
            "pageOverrides": { "3": { "noClean": true } }
        }))
        .unwrap();

        let split = resolve_gui_split_options(
            &options,
            Some(page_overrides),
            Some(&clean_override),
            Some(true),
        )
        .unwrap();
        assert!(split.no_split);
        assert_eq!(
            split.page_overrides.get(&1),
            Some(&PageOverride::ForceSplit)
        );
        assert!(!split.page_overrides.contains_key(&2));
        assert_eq!(split.clean.rotate_pages.get(&2), Some(&Rotation::Deg90));
        assert!(
            split
                .clean
                .page_overrides
                .get(&3)
                .is_some_and(|ov| ov.no_clean)
        );
        assert!(split.clean.whiten);
        assert_eq!(split.clean.mode, CleanMode::Gray);

        // Validation order is page overrides -> split options -> clean overrides.
        let bad_page_overrides = BTreeMap::from([(1usize, "garbage".to_string())]);
        let bad_clean_override: GuiCleanFileOverrides =
            serde_json::from_value(serde_json::json!({ "rotatePages": { "1": 30 } })).unwrap();
        let err = resolve_gui_split_options(
            &options,
            Some(bad_page_overrides),
            Some(&bad_clean_override),
            None,
        )
        .unwrap_err();
        assert!(err.contains("不正なページ上書き指定"), "{err}");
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
            preview::render_cleaned_pages_preview_impl(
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

        let forward = preview::render_cleaned_pages_preview_impl(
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

        let reverse = preview::render_cleaned_pages_preview_impl(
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
        let cached_rev = preview::render_cleaned_pages_preview_impl(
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
    fn preview_services_validate_pages_and_propagate_errors_without_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("synthetic.pdf");
        write_inspect_parity_pdf(&input, false);
        let before = preview::render_page_preview_impl(&input, 1, 480.0).unwrap();
        assert!(before.data_url.starts_with("data:image/png;base64,"));
        assert!(before.page_width_pt > 0.0 && before.page_height_pt > 0.0);
        let expected_zero = pdfukei::preview::render_page_preview_png(&input, 0, 480.0)
            .map_err(|e| format!("{:#}", format_gui_error(e)))
            .unwrap_err();
        let actual_zero = preview::render_page_preview_impl(&input, 0, 480.0).unwrap_err();
        assert_eq!(actual_zero, expected_zero);
        assert!(
            actual_zero.contains("ページ番号は 1 以上で指定してください"),
            "preview must surface the shared Japanese error: {actual_zero}"
        );

        let manager = SpeculativeManager::new();
        let options = default_gui_options();
        assert!(
            preview::render_cleaned_pages_preview_impl(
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
        let core_opts = options.to_core(BTreeMap::new()).unwrap();
        let expected_single_zero = format!(
            "{:#}",
            format_gui_error(PdfukeiError::ZeroPageNumber {
                flag: "output_page_number"
            })
        );
        assert_eq!(
            preview::render_cleaned_page_preview_impl(
                &manager,
                &input,
                0,
                options.clone(),
                None,
                None,
                320.0
            )
            .unwrap_err(),
            expected_single_zero
        );
        let expected_clean_99 =
            pdfukei::preview::render_cleaned_pages_preview_png(&input, &[99], &core_opts, 320.0)
                .map_err(|e| format!("{:#}", format_gui_error(e)))
                .unwrap_err();
        assert_eq!(
            preview::render_cleaned_page_preview_impl(
                &manager, &input, 99, options, None, None, 320.0
            )
            .unwrap_err(),
            expected_clean_99
        );
    }

    #[test]
    fn comparison_preview_service_serializes_camel_case_and_validates_pages() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("comparison.pdf");
        write_inspect_parity_pdf(&input, false);
        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                whiten: true,
                clean_dpi: 72.0,
                ..GuiCleanOptions::default()
            },
            ..default_gui_options()
        };
        let page_overrides = Some(BTreeMap::from([(1usize, "split".to_string())]));
        let res = preview::render_cleaned_comparison_preview_impl(
            &input,
            1,
            options.clone(),
            page_overrides.clone(),
            None,
            320.0,
        )
        .unwrap();
        let json = serde_json::to_value(&res).unwrap();
        assert_eq!(json["pageNumber"], 1);
        assert_eq!(json["before"]["pageNumber"], 1);
        assert_eq!(json["after"]["pageNumber"], 1);
        assert!(
            json["before"]["dataUrl"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert!(
            json["after"]["dataUrl"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert_eq!(json["before"]["width"], json["after"]["width"]);
        assert_eq!(json["before"]["height"], json["after"]["height"]);
        assert_eq!(json["before"]["pageWidthPt"], json["after"]["pageWidthPt"]);
        assert_eq!(
            json["before"]["pageHeightPt"],
            json["after"]["pageHeightPt"]
        );
        assert_ne!(json["before"]["dataUrl"], json["after"]["dataUrl"]);

        let core_opts =
            resolve_gui_split_options(&options, page_overrides.clone(), None, None).unwrap();
        let expected_zero = pdfukei::preview::render_cleaned_comparison_page_preview_png(
            &input, 0, &core_opts, 320.0,
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))
        .unwrap_err();
        assert_eq!(
            preview::render_cleaned_comparison_preview_impl(
                &input,
                0,
                options.clone(),
                page_overrides.clone(),
                None,
                320.0
            )
            .unwrap_err(),
            expected_zero
        );
        let expected_out = pdfukei::preview::render_cleaned_comparison_page_preview_png(
            &input, 99, &core_opts, 320.0,
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))
        .unwrap_err();
        assert_eq!(
            preview::render_cleaned_comparison_preview_impl(
                &input,
                99,
                options.clone(),
                page_overrides,
                None,
                320.0
            )
            .unwrap_err(),
            expected_out
        );
        let mut bad = options;
        bad.clean.whiten_strength = 2.0;
        let err =
            preview::render_cleaned_comparison_preview_impl(&input, 1, bad, None, None, 320.0)
                .unwrap_err();
        assert!(err.contains("0.0〜1.0"), "{err}");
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
            ai: GuiAiRequestOptions {
                provider: "openai-compat".to_string(),
                heuristic_refine: true,
                ai_base_url: Some(format!("http://{addr}/v1/")),
                ai_model: Some("mock".to_string()),
                ai_api_key_env: None,
                ai_key_session: Some("dummy".to_string()),
                ai_timeout_secs: Some(2),
                ai_comm_log: None,
            },
            apply_rename: false,
            rename_overrides: None,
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

    #[test]
    fn gui_clean_options_super_res_deserializes_defaults_and_overrides() {
        let legacy: GuiCleanOptions = serde_json::from_str("{}").expect("legacy JSON");
        assert!(!legacy.super_res);
        assert!(!legacy.to_core().unwrap().super_res);

        let enabled: GuiCleanOptions =
            serde_json::from_str(r#"{"superRes": true}"#).expect("superRes JSON");
        assert!(enabled.super_res);
        assert!(enabled.to_core().unwrap().super_res);
    }

    #[test]
    fn schedule_speculative_skips_when_super_res_model_is_not_local() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("sr.pdf");
        write_inspect_parity_pdf(&input, false);
        let manager = SpeculativeManager::new();
        let path_str = input.to_string_lossy().to_string();
        let options = GuiSplitOptions {
            clean: GuiCleanOptions {
                super_res: true,
                super_res_model_dir: Some(dir.path().join("missing-super-res-model")),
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
        assert_eq!(status, "skipped");
        assert_eq!(
            speculative_status_impl(&manager, path_str, options, None, None, None).unwrap(),
            "missing"
        );
    }

    #[test]
    fn batch_progress_and_super_res_download_message() {
        assert_eq!(
            batch::compute_progress_percent(0, 1, "processing", None, None),
            0
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "processing", Some(1), Some(2)),
            50
        );
        assert_eq!(
            batch::compute_progress_percent(0, 1, "processing", Some(2), Some(2)),
            99
        );
        let msg = batch::format_super_res_download_message(
            0,
            1,
            &pdfukei::ocr::ModelDownloadProgress {
                file_name: "doc-restoration-2x-textfirst-t128-v0.1.0.onnx".to_string(),
                file_index: 0,
                file_count: 1,
                bytes_done: 567_351,
                bytes_total: Some(567_351),
            },
        );
        assert!(msg.starts_with("超解像モデルを取得中"), "{msg}");
        assert!(
            msg.contains("doc-restoration-2x-textfirst-t128-v0.1.0.onnx"),
            "{msg}"
        );
    }

    #[test]
    fn batch_super_res_missing_model_returns_japanese_error_and_leaves_no_output() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("sr.pdf");
        let out_dir = dir.path().join("out");
        let missing_model = dir.path().join("missing-sr-model");
        std::fs::create_dir_all(&out_dir).unwrap();
        write_inspect_parity_pdf(&input, false);
        let manager = SpeculativeManager::new();
        let events = std::cell::RefCell::new(Vec::<batch::ProgressEvent>::new());
        let emit = |ev| events.borrow_mut().push(ev);
        let emitter = batch::ProgressEmitter::new(&emit);
        let mut core_opts = default_gui_options().to_core(BTreeMap::new()).unwrap();
        core_opts.clean.super_res = true;
        core_opts.clean.super_res_model_dir = Some(missing_model);
        let mut used_names = std::collections::HashSet::new();
        let mut measurement = None;
        let err = batch::process_single_file(
            &emitter,
            None,
            &manager,
            &input,
            &input.to_string_lossy(),
            "sr.pdf",
            core_opts,
            Some(&out_dir),
            0,
            1,
            None,
            None,
            false,
            None,
            &mut used_names,
            &mut measurement,
        )
        .err()
        .expect("missing model dir must fail");
        assert!(err.contains("超解像モデル"), "{err}");
        assert!(std::fs::read_dir(&out_dir).unwrap().next().is_none());
    }

    #[test]
    fn super_res_model_progress_event_formats_message_and_percent() {
        let p = ModelDownloadProgress {
            file_name: "doc-restoration-2x-textfirst-t128-v0.1.0.onnx".to_string(),
            file_index: 0,
            file_count: 1,
            bytes_done: 512 * 1024,
            bytes_total: Some(1024 * 1024),
        };
        let event = preview::super_res_model_progress_event(&p);
        assert_eq!(event.percent, 50);
        assert!(
            event.message.contains("超解像モデルを取得中"),
            "{}",
            event.message
        );
        assert!(event.message.contains("0.5/1.0 MB"), "{}", event.message);
        assert!(
            event.message.contains(p.file_name.as_str()),
            "{}",
            event.message
        );

        let no_total = ModelDownloadProgress {
            bytes_total: None,
            bytes_done: 0,
            ..p.clone()
        };
        let event = preview::super_res_model_progress_event(&no_total);
        assert_eq!(event.percent, 0);
        assert!(event.message.contains("超解像モデルを取得中"));
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["percent"], 0);
        assert!(json["message"].as_str().unwrap().contains("超解像モデル"));
    }

    #[test]
    fn preview_width_default_and_super_res_progress_handler_are_single_sourced() {
        assert_eq!(preview_target_width(None), 960.0);
        assert_eq!(preview_target_width(Some(480.0)), 480.0);
        assert_eq!(
            SUPER_RES_MODEL_PROGRESS_EVENT,
            "pdfukei://super-res-model-progress"
        );

        let source = include_str!("main.rs").replace("\r\n", "\n");
        let source = source
            .split("#[cfg(test)]")
            .next()
            .expect("test module marker");
        assert_eq!(
            source
                .matches("let on_model = super_res_progress_handler(&app);")
                .count(),
            4,
            "preview/provision commands must share super_res_progress_handler"
        );
        assert!(
            !source.contains("let on_model = |p: &pdfukei::ocr::ModelDownloadProgress|"),
            "inline super-res progress closures must stay deduplicated"
        );
        assert!(
            !source.contains("max_width.unwrap_or(960.0)"),
            "preview width defaults must use preview_target_width"
        );
    }

    #[test]
    fn provision_super_res_model_reports_japanese_error_for_missing_explicit_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing-super-res");
        let err = preview::provision_super_res_model_impl(Some(&missing), None).unwrap_err();
        assert!(err.contains("超解像モデルの準備に失敗しました"), "{err}");
        assert!(err.contains("モデルフォルダーの指定"), "{err}");
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn gui_clean_dtos_reject_unknown_and_gui_only_fields() {
        let err = serde_json::from_value::<GuiCleanOptions>(serde_json::json!({
            "whiten": true,
            "speculativeBackground": false
        }))
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("unknown field") && err.contains("speculativeBackground"),
            "{err}"
        );
        let err = serde_json::from_value::<GuiCleanPageOverride>(serde_json::json!({
            "noClean": true,
            "speculativeBackground": true
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("unknown field"), "{err}");
        let err = serde_json::from_value::<GuiCleanFileOverrides>(serde_json::json!({
            "rotatePages": {},
            "pageOverrides": {},
            "guiPreferences": {}
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("unknown field"), "{err}");
        let err = serde_json::from_value::<GuiSplitOptions>(serde_json::json!({
            "ratio": 1.2,
            "overlap": 0.0,
            "noVisual": false,
            "gutterThreshold": 18.0,
            "clean": { "whiten": true, "speculativeBackground": false }
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("unknown field"), "{err}");

        // Exact frontend clean payload still deserializes after removing GUI-only keys.
        let opts: GuiSplitOptions = serde_json::from_value(serde_json::json!({
            "directionMode": "auto",
            "ratio": 1.2,
            "overlap": 0.0,
            "noVisual": false,
            "gutterThreshold": 18.0,
            "dropBlankPages": true,
            "pruneDroppedPages": false,
            "redactHidden": false,
            "splitAxis": "auto",
            "verticalOrder": "ttb",
            "clean": {
                "enabled": false,
                "autoRotate": false,
                "adaptiveGutter": false,
                "marginMode": "keep-size",
                "whiten": true,
                "whitenStrength": 0.5,
                "darkenInk": false,
                "inkStrength": 0.5,
                "enhanceText": false,
                "enhanceStrength": 0.5,
                "superRes": true,
                "protectFigures": true,
                "despeckle": false,
                "cleanMode": "auto",
                "cleanDpi": 300.0,
                "dewarp": false,
                "dewarpDepth": 2.0,
                "rotatePages": {},
                "pageOverrides": {}
            }
        }))
        .unwrap();
        assert!(opts.clean.whiten);
        assert!(opts.clean.super_res);
    }
}
