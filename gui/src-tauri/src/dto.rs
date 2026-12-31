//! GUI request DTOs and conversions into core library option types.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use pdfukei::PdfukeiError;
use pdfukei::ai::AiProvider;
use pdfukei::clean::{
    CleanMode, CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
    PageCleanOverride, PageDewarpOverride,
};
use pdfukei::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use pdfukei::geometry::Rotation;
use pdfukei::ocr::engine::DEFAULT_ENGINE_ID;
use pdfukei::ocr::{DEFAULT_OCR_DPI, DEFAULT_OCR_MIN_SCORE, OcrOptions};
use pdfukei::output_policy::{SplitSettings, build_split_options};
use pdfukei::splitter::SplitOptions;
use serde::{Deserialize, Serialize};

use super::error_format::format_gui_error;

/// Manual dewarp mesh sent from the GUI (`--dewarp-mesh` equivalent).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiDewarpMesh {
    #[serde(default)]
    pub(crate) top_pts: Vec<[f64; 2]>,
    #[serde(default)]
    pub(crate) bottom_pts: Vec<[f64; 2]>,
    #[serde(default = "default_dewarp_depth")]
    pub(crate) depth_perception: f64,
}

fn default_dewarp_depth() -> f64 {
    pdfukei::clean::DEFAULT_DEWARP_DEPTH
}

impl GuiDewarpMesh {
    pub(crate) fn to_core(&self) -> Result<DewarpMesh, String> {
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
pub(crate) struct GuiCleanPageOverride {
    #[serde(default)]
    pub(crate) content_box: Option<[f64; 4]>,
    #[serde(default)]
    pub(crate) no_clean: bool,
    #[serde(default)]
    pub(crate) mode: Option<String>,
    #[serde(default)]
    pub(crate) dewarp_mode: Option<String>,
    #[serde(default)]
    pub(crate) dewarp_mesh: Option<GuiDewarpMesh>,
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

    pub(crate) fn apply_to(
        &self,
        page: usize,
        target: &mut PageCleanOverride,
    ) -> Result<(), String> {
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

    pub(crate) fn to_core(&self, page: usize) -> Result<PageCleanOverride, String> {
        let mut target = PageCleanOverride::default();
        self.apply_to(page, &mut target)?;
        Ok(target)
    }
}

/// Scan-cleanup settings sent from the GUI (CLI `--clean` family parity).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GuiCleanOptions {
    pub(crate) enabled: bool,
    pub(crate) auto_rotate: bool,
    pub(crate) adaptive_gutter: bool,
    pub(crate) margin_mode: String,
    pub(crate) whiten: bool,
    pub(crate) whiten_strength: f64,
    pub(crate) darken_ink: bool,
    pub(crate) ink_strength: f64,
    pub(crate) enhance_text: bool,
    pub(crate) enhance_strength: f64,
    pub(crate) super_res: bool,
    pub(crate) super_res_model_dir: Option<PathBuf>,
    pub(crate) protect_figures: bool,
    pub(crate) despeckle: bool,
    pub(crate) clean_mode: String,
    pub(crate) clean_dpi: f32,
    pub(crate) dewarp: bool,
    pub(crate) dewarp_depth: f64,
    pub(crate) rotate_pages: BTreeMap<usize, i64>,
    pub(crate) page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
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
    pub(crate) fn to_core(&self) -> Result<CleanOptions, String> {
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
pub(crate) struct GuiCleanFileOverrides {
    #[serde(default)]
    pub(crate) rotate_pages: BTreeMap<usize, i64>,
    #[serde(default)]
    pub(crate) page_overrides: BTreeMap<usize, GuiCleanPageOverride>,
}

impl GuiCleanFileOverrides {
    pub(crate) fn apply_to(&self, clean: &mut CleanOptions) -> Result<(), String> {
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
pub(crate) struct GuiSplitOptions {
    #[serde(default = "default_direction_mode")]
    pub(crate) direction_mode: String,
    pub(crate) ratio: f64,
    pub(crate) overlap: f64,
    pub(crate) no_visual: bool,
    pub(crate) gutter_threshold: f64,
    #[serde(default)]
    pub(crate) drop_blank_pages: bool,
    #[serde(default)]
    pub(crate) prune_dropped_pages: bool,
    #[serde(default)]
    pub(crate) redact_hidden: bool,
    #[serde(default = "default_split_axis")]
    pub(crate) split_axis: String,
    #[serde(default = "default_vertical_order")]
    pub(crate) vertical_order: String,
    #[serde(default)]
    pub(crate) clean: GuiCleanOptions,
}

pub(crate) fn default_direction_mode() -> String {
    "auto".to_string()
}

pub(crate) fn default_split_axis() -> String {
    "auto".to_string()
}

pub(crate) fn default_vertical_order() -> String {
    "ttb".to_string()
}

/// OCR options for the GUI batch flow (`None` = OCR disabled).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiOcrOptions {
    #[serde(default = "default_ocr_engine")]
    pub(crate) engine: String,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default = "default_ocr_min_score")]
    pub(crate) min_score: f64,
    #[serde(default)]
    pub(crate) no_split: bool,
    #[serde(default)]
    pub(crate) force_ocr: bool,
    /// Write structured Markdown/HTML OCR sidecars into the output directory.
    #[serde(default)]
    pub(crate) sidecar: bool,
}

fn default_ocr_engine() -> String {
    DEFAULT_ENGINE_ID.to_string()
}

fn default_ocr_min_score() -> f64 {
    DEFAULT_OCR_MIN_SCORE
}

impl GuiOcrOptions {
    pub(crate) fn to_core(&self) -> Result<OcrOptions, String> {
        // Explicit full literal: adding a field to `OcrOptions` must fail to
        // compile here rather than silently taking `OcrOptions::default()`.
        let opts = OcrOptions {
            engine: self.engine.clone(),
            model: self.model.clone(),
            model_dir: None,
            min_score: self.min_score,
            dpi: DEFAULT_OCR_DPI,
        };
        opts.validate().map_err(format_gui_error)?;
        Ok(opts)
    }
}

/// One OCR engine offered to the GUI dropdowns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OcrEngineInfo {
    pub(crate) id: String,
    pub(crate) variants: Vec<String>,
    pub(crate) default_variant: String,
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

pub(crate) fn parse_gui_ai_provider(raw: &str) -> Result<AiProvider, String> {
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

pub(crate) fn parse_page_overrides(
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
    pub(crate) fn to_core(
        &self,
        page_overrides: BTreeMap<usize, PageOverride>,
    ) -> Result<SplitOptions, String> {
        let direction_mode =
            DirectionMode::from_str(&self.direction_mode).map_err(format_gui_error)?;
        let mut options = build_split_options(SplitSettings {
            direction_mode,
            ratio: self.ratio,
            overlap: self.overlap,
            no_visual: self.no_visual,
            gutter_threshold: self.gutter_threshold,
            drop_blank_pages: self.drop_blank_pages,
            prune_dropped_pages: self.prune_dropped_pages,
            redact_hidden: self.redact_hidden,
            page_overrides,
        })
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

/// Options for the single-file metadata preview (`suggest_metadata`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuiSuggestOptions {
    #[serde(default)]
    pub(crate) ocr: Option<GuiOcrOptions>,
    #[serde(flatten)]
    pub(crate) ai: GuiAiRequestOptions,
}
