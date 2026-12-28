//! Command-line argument definitions and validation for the `pdfukei` binary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clap::{Parser, ValueEnum};

use crate::clean::{
    CleanOptions, MarginMode, PageCleanOverride, parse_clean_mode_pages, parse_content_boxes,
    parse_rotate_pages,
};
use crate::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use crate::ocr::{DEFAULT_ENGINE_ID, DEFAULT_OCR_DPI, DEFAULT_OCR_MIN_SCORE, OcrOptions};
use crate::splitter::SplitOptions;
use crate::{PdfukeiError, Result};

/// CLI reading direction option (`auto` detects vertical vs horizontal layout automatically).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliDirection {
    /// Auto-detect vertical (RTL) vs horizontal (LTR) writing direction
    #[default]
    Auto,
    /// Left-to-right (horizontal text: left page -> right page)
    Ltr,
    /// Right-to-left (vertical Japanese text / manga: right page -> left page)
    Rtl,
}

impl From<CliDirection> for DirectionMode {
    fn from(value: CliDirection) -> Self {
        match value {
            CliDirection::Auto => Self::Auto,
            CliDirection::Ltr => Self::Ltr,
            CliDirection::Rtl => Self::Rtl,
        }
    }
}

/// CLI axis for automatic spread detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliSplitAxis {
    /// Left/right for wide pages; top/bottom only for pages passing the portrait safety checks
    #[default]
    Auto,
    /// Left/right only (portrait auto-detection disabled)
    Lr,
    /// Top/bottom for every page that is not overridden
    Tb,
}

impl From<CliSplitAxis> for SplitAxisMode {
    fn from(value: CliSplitAxis) -> Self {
        match value {
            CliSplitAxis::Auto => Self::Auto,
            CliSplitAxis::Lr => Self::LeftRight,
            CliSplitAxis::Tb => Self::TopBottom,
        }
    }
}

/// CLI output order for top/bottom split pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliVerticalOrder {
    /// Top half first, then bottom half
    #[default]
    Ttb,
    /// Bottom half first, then top half
    Btt,
}

impl From<CliVerticalOrder> for VerticalOrder {
    fn from(value: CliVerticalOrder) -> Self {
        match value {
            CliVerticalOrder::Ttb => Self::TopToBottom,
            CliVerticalOrder::Btt => Self::BottomToTop,
        }
    }
}

/// Machine-readable output format for inspection reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum OutputFormat {
    /// Human-readable per-page logs (default, backward compatible).
    #[default]
    Text,
    /// Single JSON document for agents and scripts.
    Json,
}

/// Split two-page spreads in scanned PDFs into single pages without quality loss.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "pdfukei",
    version,
    about = "Automatically detect and split two-page spreads in scanned PDFs without quality loss"
)]
pub struct Cli {
    /// Input PDF file path(s); more than one runs a batch (use --output-dir)
    #[arg(value_name = "INPUT", required_unless_present = "list_ocr_engines", num_args = 1..)]
    pub inputs: Vec<PathBuf>,

    /// Output PDF file path for a single input (defaults to <input>_single.pdf).
    /// Refused with multiple inputs: use --output-dir instead.
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Output directory for batch runs (defaults to each input's own directory)
    #[arg(long)]
    pub output_dir: Option<PathBuf>,

    /// Right-to-left page order (shorthand for --direction rtl)
    #[arg(long)]
    pub rtl: bool,

    /// Page reading order: auto (detect vertical/horizontal), ltr, or rtl
    #[arg(long, value_enum, default_value_t = CliDirection::Auto)]
    pub direction: CliDirection,

    /// Aspect ratio threshold (width / height) to treat a page as a spread candidate
    #[arg(long, default_value_t = 1.2)]
    pub ratio: f64,

    /// Center gutter overlap ratio (e.g. 0.02 keeps 2% of total width on both sides)
    #[arg(long, default_value_t = 0.0)]
    pub overlap: f64,

    /// Skip visual gutter detection and decide solely by aspect ratio
    #[arg(long)]
    pub no_visual: bool,

    /// Disable automatic spread splitting and keep pages single (useful for OCR on single-page scans)
    #[arg(long)]
    pub no_split: bool,

    /// Maximum vertical column luminance std-dev to classify the center band as a gutter
    #[arg(long, default_value_t = 18.0)]
    pub gutter_threshold: f64,

    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads
    #[arg(long)]
    pub drop_blank: bool,

    /// Comma-separated 1-based page numbers to force-keep as single pages (e.g. 1,9)
    #[arg(long, value_delimiter = ',')]
    pub keep_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to force-split into two pages (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub split_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the left half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub left_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the right half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub right_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to force-split into top and bottom pages (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub split_tb_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the top half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub top_pages: Vec<usize>,

    /// Comma-separated 1-based page numbers to keep only the bottom half of (e.g. 2,5)
    #[arg(long, value_delimiter = ',')]
    pub bottom_pages: Vec<usize>,

    /// Axis for automatic spread detection: auto (left/right, plus safe top/bottom for tall pages), lr, or tb
    #[arg(long, value_enum, default_value_t = CliSplitAxis::Auto)]
    pub split_axis: CliSplitAxis,

    /// Output order of top/bottom split pages: ttb (top first) or btt (bottom first)
    #[arg(long, value_enum, default_value_t = CliVerticalOrder::Ttb)]
    pub vertical_order: CliVerticalOrder,

    /// Comma-separated 1-based page numbers to force-drop from the output PDF (e.g. 1,10)
    #[arg(long, value_delimiter = ',')]
    pub drop_pages: Vec<usize>,

    /// Physically remove dropped pages (--drop-pages / --drop-blank) and unreferenced objects from the output PDF
    #[arg(long)]
    pub prune_dropped_pages: bool,

    /// Remove hidden-side image data from left-only/right-only pages (re-encodes images; unsupported images fail)
    #[arg(long)]
    pub redact_hidden: bool,

    /// Auto-align 90/270-degree sideways pages to the majority page orientation before spread detection
    #[arg(long)]
    pub auto_rotate: bool,

    /// Comma-separated 1-based input page clockwise rotations (e.g. 1:90,3:-90)
    #[arg(long, value_name = "P:DEG", value_delimiter = ',')]
    pub rotate_pages: Vec<String>,

    /// Adaptively detect the center gutter within ±5% around midpoint instead of fixing at 50%
    #[arg(long)]
    pub adaptive_gutter: bool,

    /// Lossless Layer 1 scan cleanup (shorthand for --deskew --crop-border --unify-margins)
    #[arg(long)]
    pub clean: bool,

    /// Auto-detect and straighten page skew losslessly via PDF CTM
    #[arg(long)]
    pub deskew: bool,

    /// Automatically crop outer black borders and gutter streaks while protecting answer-sheet grids
    #[arg(long)]
    pub crop_border: bool,

    /// Unify output page sizes and center content (sizing policy: --margin-mode)
    #[arg(long)]
    pub unify_margins: bool,

    /// Margin/page-size mode for Layer 1 composition (`keep-size`, `trim`, `a4`, `b5`)
    #[arg(long, value_enum, default_value_t = CliMarginMode::KeepSize)]
    pub margin_mode: CliMarginMode,

    /// Manual normalized content box for 1-based output pages (`<P:X0,Y0,X1,Y1>`; repeatable or `;`-separated)
    #[arg(long, value_name = "P:X0,Y0,X1,Y1", action = clap::ArgAction::Append)]
    pub content_box: Vec<String>,

    /// Comma-separated 1-based output page numbers to skip Layer 1/2 clean composition (e.g. 1,3)
    #[arg(long, value_delimiter = ',')]
    pub no_clean_pages: Vec<usize>,

    /// Opt-in Layer 2 background whitening (flattens vignette and gray paper to white; re-encodes pages)
    #[arg(long)]
    pub whiten: bool,

    /// Soft whitening strength in [0.0, 1.0] (higher pushes paper background to pure white)
    #[arg(long, default_value_t = 0.5, allow_hyphen_values = true)]
    pub whiten_strength: f64,

    /// Opt-in Layer 2 ink darkening for faint scanned text (re-encodes pages)
    #[arg(long)]
    pub darken_ink: bool,

    /// Ink darkening strength in [0.0, 1.0] (0.0 is identity; higher pushes faint ink toward black)
    #[arg(
        long,
        default_value_t = crate::clean::DEFAULT_INK_STRENGTH,
        allow_hyphen_values = true
    )]
    pub ink_strength: f64,

    /// Opt-in Layer 2 text readability enhancement for blurred/faint scans (re-encodes pages)
    #[arg(long)]
    pub enhance_text: bool,

    /// Text enhancement strength in [0.0, 1.0] (0.0 is identity; higher sharpens blurred strokes)
    #[arg(
        long,
        default_value_t = crate::clean::DEFAULT_ENHANCE_STRENGTH,
        allow_hyphen_values = true
    )]
    pub enhance_strength: f64,

    /// Opt-in Layer 2 2x neural super-resolution with printer-friendly paper whitening (doc-restoration text-first-2x-t128-v0.1.0; keeps physical page size; re-encodes pages)
    #[arg(long)]
    pub super_res: bool,

    /// Explicit directory containing doc-restoration-2x-textfirst-t128-v0.1.0.onnx (overrides PDFUKEI_SUPER_RES_MODEL_DIR, bundled model, and cache)
    #[arg(long, value_name = "DIR")]
    pub super_res_model_dir: Option<PathBuf>,

    /// Disable automatic photo/figure protection during Layer 2 whitening, ink darkening, text enhancement (`--enhance-text`), and super-resolution (`--super-res`)
    #[arg(long)]
    pub no_protect_figures: bool,

    /// Layer 2 output mode (`auto` preserves detected color pages and grayscales, `gray` forces grayscale)
    #[arg(long, value_enum, default_value_t = CliCleanMode::Auto)]
    pub clean_mode: CliCleanMode,

    /// Maximum rasterization DPI for Layer 2 whitening (72..=600)
    #[arg(long, default_value_t = 300.0)]
    pub clean_dpi: f32,

    /// Conservative isolated-dust removal that protects punctuation, dakuten, and ruby dots
    #[arg(long)]
    pub despeckle: bool,

    /// Comma-separated 1-based output page Layer 2 mode overrides (`<P:auto|gray|mono|off,...>`; `off` skips Layer 2 on that page)
    #[arg(long, value_name = "P:MODE", value_delimiter = ',')]
    pub clean_mode_pages: Vec<String>,

    /// Automatically estimate and flatten cylindrical book curl and camera perspective per page (flat pages stay lossless)
    #[arg(long)]
    pub dewarp: bool,

    /// Comma-separated 1-based output page automatic dewarp overrides (`<P:auto|off,...>`)
    #[arg(long, value_name = "P:MODE", value_delimiter = ',')]
    pub dewarp_pages: Vec<String>,

    /// Per-page cylindrical dewarp mesh (`<P:top x0,y0,...|bot x0,y0,...[|depth]>`; normalized top-left coords)
    #[arg(long, value_name = "P:SPEC", action = clap::ArgAction::Append)]
    pub dewarp_mesh: Vec<String>,

    /// Default cylindrical depth perception factor for `--dewarp` and `--dewarp-mesh` (`0.5..=5.0`)
    #[arg(
        long,
        value_name = "FLOAT",
        default_value_t = crate::clean::DEFAULT_DEWARP_DEPTH,
        allow_hyphen_values = true
    )]
    pub dewarp_depth: f64,

    /// Run on-device Japanese OCR on each output page (engine: --ocr-engine)
    #[arg(long)]
    pub ocr: bool,

    /// Write structured Markdown/HTML OCR sidecars into DIR (requires --ocr; emits <DIR>/<input-stem>.md and .html)
    #[arg(long, value_name = "DIR", requires = "ocr")]
    pub ocr_sidecar: Option<PathBuf>,

    /// OCR engine id (default and recommended: `orono-tiny`, suited to mixed vertical and horizontal text; also settable via PDFUKEI_OCR_ENGINE)
    #[arg(long, value_name = "ID")]
    pub ocr_engine: Option<String>,

    /// Model variant within the selected OCR engine (engine default when omitted)
    #[arg(long, value_name = "VARIANT")]
    pub ocr_model: Option<String>,

    /// After OCR, print an anonymous measurement report (timings, memory, line counts; never text or paths) to stderr for pasting into an issue
    #[arg(long, requires = "ocr")]
    pub ocr_report: bool,

    /// List OCR engines compiled into this build and exit
    #[arg(long)]
    pub list_ocr_engines: bool,

    /// Explicit directory containing the selected engine's ONNX models (PP-OCRv6: `det/` and `rec/`; orono-tiny: the four model files)
    #[arg(long, value_name = "DIR")]
    pub ocr_model_dir: Option<PathBuf>,

    /// Minimum confidence threshold in `[0.0, 1.0]` for retaining OCR text lines
    #[arg(long, default_value_t = DEFAULT_OCR_MIN_SCORE, allow_hyphen_values = true)]
    pub ocr_min_score: f64,

    /// Replace embedded text with fresh OCR transparent text
    #[arg(long)]
    pub force_ocr: bool,

    /// Suggest AI metadata (filename, category, summary) and embed category/summary into output PDF XMP (`dc:subject`/`dc:description`) and `/Info` (`/Keywords`/`/Subject`)
    #[arg(long)]
    pub suggest_metadata: bool,

    /// Rename the output file to the suggested filename (input is never renamed)
    #[arg(long)]
    pub apply_rename: bool,

    /// Metadata backend (`auto`: Apple Intelligence when available, else heuristic)
    #[arg(long, value_enum, default_value_t = CliAiProvider::Auto)]
    pub ai_provider: CliAiProvider,

    /// Disable heuristic post-processing (kanji-era normalization and cover-period complement) on AI provider suggestions
    #[arg(long)]
    pub no_ai_heuristic: bool,

    /// OpenAI-compatible endpoint base URL (or `PDFUKEI_AI_BASE_URL`)
    #[arg(long, value_name = "URL")]
    pub ai_base_url: Option<String>,

    /// OpenAI-compatible model name (or `PDFUKEI_AI_MODEL`)
    #[arg(long, value_name = "MODEL")]
    pub ai_model: Option<String>,

    /// Environment variable holding the API key (never a CLI flag)
    #[arg(long, value_name = "ENV_VAR", default_value = "PDFUKEI_AI_API_KEY")]
    pub ai_api_key_env: String,

    /// Single-file communication log path (default: OS data dir, daily files)
    #[arg(long, value_name = "PATH")]
    pub ai_comm_log: Option<PathBuf>,

    /// OpenAI-compatible request timeout in seconds
    #[arg(long, default_value_t = 30)]
    pub ai_timeout_secs: u64,

    /// Allow overwriting an existing output file (refused by default)
    #[arg(long)]
    pub force: bool,

    /// Suppress per-page detection logs
    #[arg(short, long)]
    pub quiet: bool,

    /// Inspect and report page decisions without writing any output file
    /// (dry run for agents and humans; safe to run before splitting)
    #[arg(long)]
    pub dry_run: bool,

    /// Inspection report format for `--dry-run` (`text` or `json`;
    /// `json` is always printed even with `--quiet`)
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

/// Margin sizing mode selector for `--margin-mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliMarginMode {
    /// Keep median post-split page dimensions; center 1:1 (shrink only on overflow)
    #[default]
    KeepSize,
    /// Trim tightly around content box
    Trim,
    /// Fit onto A4 canvas
    A4,
    /// Fit onto JIS B5 canvas
    B5,
}

/// Layer 2 output mode selector for `--clean-mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliCleanMode {
    /// Preserve detected color pages and encode grayscale pages as 1-channel gray
    #[default]
    Auto,
    /// Force 1-channel grayscale output for every page
    Gray,
    /// Binarize with adaptive Sauvola threshold and encode as CCITT Group 4
    Mono,
}

impl From<CliCleanMode> for crate::clean::CleanMode {
    fn from(value: CliCleanMode) -> Self {
        match value {
            CliCleanMode::Auto => crate::clean::CleanMode::Auto,
            CliCleanMode::Gray => crate::clean::CleanMode::Gray,
            CliCleanMode::Mono => crate::clean::CleanMode::Mono,
        }
    }
}

impl From<CliMarginMode> for MarginMode {
    fn from(value: CliMarginMode) -> Self {
        match value {
            CliMarginMode::KeepSize => Self::KeepSize,
            CliMarginMode::Trim => Self::Trim,
            CliMarginMode::A4 => Self::A4,
            CliMarginMode::B5 => Self::B5,
        }
    }
}

/// Metadata backend selector for `--ai-provider`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliAiProvider {
    /// Apple Intelligence when available, otherwise the heuristic engine
    #[default]
    Auto,
    /// Apple Intelligence only (fails when unavailable)
    Apple,
    /// Explicit user-selected OpenAI-compatible endpoint (class `openai-compat`)
    #[value(name = "openai-compat")]
    OpenAiCompat,
    /// Rule-based engine only (zero network, all platforms)
    Heuristic,
}

/// What the CLI was asked to do about AI metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRequest {
    /// Only propose metadata (`--suggest-metadata`).
    Suggest(CliAiProvider),
    /// Propose and rename the output file (`--suggest-metadata --apply-rename`).
    SuggestAndRename(CliAiProvider),
}

impl Cli {
    /// The single input path, or an error when zero/multiple inputs were given.
    pub fn single_input(&self) -> Result<&Path> {
        if self.inputs.len() != 1 {
            return Err(PdfukeiError::MultipleInputsWithSingleOutput);
        }
        Ok(&self.inputs[0])
    }

    /// Find the first duplicated batch input, if any.
    ///
    /// Compares the same file identity used by `ensure_writable_output`,
    /// so a symlink to an already-listed input counts as a duplicate.
    /// Pure check: writes nothing.
    pub fn find_duplicate_input(&self) -> Option<PathBuf> {
        find_duplicate_input(&self.inputs)
    }

    /// Validate `--ocr-sidecar` destinations for every input before processing.
    ///
    /// Pure check: creates no directories or files (safe for `--dry-run`).
    pub fn validate_ocr_sidecar_outputs(&self) -> Result<()> {
        let Some(ref dir) = self.ocr_sidecar else {
            return Ok(());
        };
        if !self.ocr {
            return Err(PdfukeiError::Sidecar(
                "--ocr-sidecar requires --ocr".to_string(),
            ));
        }
        for input in &self.inputs {
            // Dry-run never writes files, so existing sidecars are not an
            // overwrite conflict there; path shape is still validated.
            let allow_existing = self.force || self.dry_run;
            crate::ocr::sidecar::validate_sidecar_output(input, dir, allow_existing)?;
        }
        Ok(())
    }

    /// Resolve the output PDF path for a single input.
    ///
    /// Explicit `-o/--output` wins; otherwise `<stem>_single.pdf` beside the
    /// input (or inside `--output-dir` when set). Refused with multiple inputs.
    pub fn resolved_output_path(&self) -> Result<PathBuf> {
        let input = self.single_input()?;
        if let Some(ref out) = self.output {
            return Ok(out.clone());
        }
        Ok(resolve_batch_output_path(input, self.output_dir.as_deref()))
    }

    /// Resolve the output path and enforce the overwrite guard.
    ///
    /// - Input and output resolving to the same file identity
    ///   (`resolved_identity`: symlink-aware, see below) is always
    ///   refused (even with `--force`): it would destroy the source document.
    /// - An existing output file is refused unless `--force` is given.
    pub fn resolve_output_path_for_write(&self) -> Result<PathBuf> {
        let input = self.single_input()?;
        let output = self.resolved_output_path()?;
        ensure_writable_output(input, &output, self.force)?;
        Ok(output)
    }

    /// Resolve effective direction mode (`--rtl` overrides `--direction`).
    pub fn resolved_direction_mode(&self) -> DirectionMode {
        if self.rtl {
            DirectionMode::Rtl
        } else {
            self.direction.into()
        }
    }

    /// Build the per-page override map from `--keep-pages`, `--split-pages`, and `--drop-pages`.
    pub fn page_overrides(&self) -> Result<BTreeMap<usize, PageOverride>> {
        let mut map = BTreeMap::new();
        let groups: [(&str, &[usize], PageOverride); 8] = [
            ("--keep-pages", &self.keep_pages, PageOverride::ForceKeep),
            ("--split-pages", &self.split_pages, PageOverride::ForceSplit),
            (
                "--left-pages",
                &self.left_pages,
                PageOverride::ForceLeftOnly,
            ),
            (
                "--right-pages",
                &self.right_pages,
                PageOverride::ForceRightOnly,
            ),
            ("--drop-pages", &self.drop_pages, PageOverride::ForceDrop),
            (
                "--split-tb-pages",
                &self.split_tb_pages,
                PageOverride::ForceSplitTopBottom,
            ),
            ("--top-pages", &self.top_pages, PageOverride::ForceTopOnly),
            (
                "--bottom-pages",
                &self.bottom_pages,
                PageOverride::ForceBottomOnly,
            ),
        ];
        for (flag, pages, action) in groups {
            for &p in pages {
                if p == 0 {
                    return Err(PdfukeiError::ZeroPageNumber { flag });
                }
                if let Some(prev) = map.insert(p, action)
                    && prev != action
                {
                    return Err(PdfukeiError::ConflictingPageOverride(p));
                }
            }
        }
        Ok(map)
    }

    /// Build and validate core [`SplitOptions`] from parsed CLI arguments.
    ///
    /// Delegates to the shared [`build_split_options`] constructor so the CLI
    /// and the GUI produce identical options from identical settings.
    pub fn to_split_options(&self) -> Result<SplitOptions> {
        let mut opts = build_split_options(
            self.resolved_direction_mode(),
            self.ratio,
            self.overlap,
            self.no_visual,
            self.gutter_threshold,
            self.drop_blank,
            self.prune_dropped_pages,
            self.redact_hidden,
            self.page_overrides()?,
        )?;
        opts.no_split = self.no_split;
        opts.vertical_order = self.vertical_order.into();
        opts.split_axis = self.split_axis.into();
        self.apply_clean_settings(&mut opts)?;
        self.register_clean_page_overrides(&mut opts)?;
        opts.validate()?;
        Ok(opts)
    }

    /// Apply document-level clean settings to `opts`.
    fn apply_clean_settings(&self, opts: &mut SplitOptions) -> Result<()> {
        opts.clean.auto_rotate = self.auto_rotate;
        opts.clean.adaptive_gutter = self.adaptive_gutter;
        opts.clean.rotate_pages = parse_rotate_pages(&self.rotate_pages)?;
        opts.clean.deskew = self.clean || self.deskew;
        opts.clean.crop_border = self.clean || self.crop_border;
        opts.clean.unify_margins = self.clean || self.unify_margins;
        opts.clean.margin_mode = self.margin_mode.into();
        opts.clean.whiten = self.whiten;
        opts.clean.whiten_strength = self.whiten_strength;
        opts.clean.darken_ink = self.darken_ink;
        opts.clean.ink_strength = self.ink_strength;
        opts.clean.enhance_text = self.enhance_text;
        opts.clean.enhance_strength = self.enhance_strength;
        opts.clean.super_res = self.super_res;
        opts.clean.super_res_model_dir = self.super_res_model_dir.clone();
        opts.clean.protect_figures = !self.no_protect_figures;
        opts.clean.mode = self.clean_mode.into();
        opts.clean.dpi = self.clean_dpi;
        opts.clean.despeckle = self.despeckle;
        opts.clean.dewarp = self.dewarp;
        opts.clean.dewarp_depth = self.dewarp_depth;
        Ok(())
    }

    /// Parse per-page CLI overrides and register them on `opts.clean.page_overrides`,
    /// merging multiple override flags targeting the same page.
    fn register_clean_page_overrides(&self, opts: &mut SplitOptions) -> Result<()> {
        for (page, rect) in parse_content_boxes(&self.content_box)? {
            clean_override_mut(opts, page).content_box = Some(rect);
        }
        for &p in &self.no_clean_pages {
            if p == 0 {
                return Err(PdfukeiError::ZeroPageNumber {
                    flag: "--no-clean-pages",
                });
            }
            clean_override_mut(opts, p).no_clean = true;
        }
        for (page, mode) in parse_clean_mode_pages(&self.clean_mode_pages)? {
            clean_override_mut(opts, page).mode = Some(mode);
        }
        for (page, mode) in crate::clean::parse_dewarp_pages(&self.dewarp_pages)? {
            clean_override_mut(opts, page).dewarp_mode = Some(mode);
        }
        for (page, mesh) in crate::clean::parse_dewarp_meshes(&self.dewarp_mesh, self.dewarp_depth)?
        {
            clean_override_mut(opts, page).dewarp_mesh = Some(mesh);
        }
        Ok(())
    }

    /// Build and validate [`OcrOptions`] from parsed CLI arguments.
    pub fn to_ocr_options(&self) -> Result<OcrOptions> {
        // A stale exported value must not break runs that never use OCR.
        let env_engine = if self.ocr {
            std::env::var(crate::ocr::engine::ENV_OCR_ENGINE).ok()
        } else {
            None
        };
        self.to_ocr_options_with_env(env_engine.as_deref())
    }

    fn to_ocr_options_with_env(&self, env_engine: Option<&str>) -> Result<OcrOptions> {
        let opts = OcrOptions {
            engine: effective_ocr_engine(self.ocr_engine.as_deref(), env_engine),
            model: self.ocr_model.clone(),
            model_dir: self.ocr_model_dir.clone(),
            min_score: self.ocr_min_score,
            dpi: DEFAULT_OCR_DPI,
        };
        opts.validate()?;
        Ok(opts)
    }

    /// What AI metadata work was requested, if any.
    ///
    /// `--apply-rename` without `--suggest-metadata` is rejected: renaming
    /// without a proposal source is meaningless.
    pub fn ai_request(&self) -> Result<Option<AiRequest>> {
        if self.apply_rename && !self.suggest_metadata {
            return Err(PdfukeiError::ApplyRenameWithoutSuggest);
        }
        if !self.suggest_metadata {
            return Ok(None);
        }
        if self.apply_rename {
            Ok(Some(AiRequest::SuggestAndRename(self.ai_provider)))
        } else {
            Ok(Some(AiRequest::Suggest(self.ai_provider)))
        }
    }
}

/// Mutable per-page clean override slot, creating the default entry on first use.
fn clean_override_mut(opts: &mut SplitOptions, page: usize) -> &mut PageCleanOverride {
    opts.clean.page_overrides.entry(page).or_default()
}

/// Engine id from `--ocr-engine`, else `PDFUKEI_OCR_ENGINE`, else the default engine.
pub fn effective_ocr_engine(flag: Option<&str>, env: Option<&str>) -> String {
    flag.or(env)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ENGINE_ID)
        .to_string()
}

/// Build validated core [`SplitOptions`] from resolved parameters.
///
/// Single construction rule shared by the CLI ([`Cli::to_split_options`])
/// and the GUI (`GuiSplitOptions::to_core`): `rtl` is derived from the
/// resolved [`DirectionMode`] (`Rtl` implies `rtl: true`), so both frontends
/// produce identical options from identical logical settings. The resolved
/// direction is unchanged relative to the previous CLI behavior (`--rtl`
/// forces `Rtl`), therefore existing outputs are byte-identical.
#[allow(clippy::too_many_arguments)]
pub fn build_split_options(
    direction_mode: DirectionMode,
    ratio: f64,
    overlap: f64,
    no_visual: bool,
    gutter_threshold: f64,
    drop_blank_pages: bool,
    prune_dropped_pages: bool,
    redact_hidden: bool,
    page_overrides: BTreeMap<usize, PageOverride>,
) -> Result<SplitOptions> {
    let options = SplitOptions {
        rtl: direction_mode == DirectionMode::Rtl,
        direction_mode,
        ratio,
        overlap,
        no_visual,
        no_split: false,
        gutter_threshold,
        drop_blank_pages,
        prune_dropped_pages,
        redact_hidden,
        page_overrides,
        split_axis: SplitAxisMode::Auto,
        vertical_order: VerticalOrder::TopToBottom,
        clean: CleanOptions::default(),
    };
    options.validate()?;
    Ok(options)
}

/// File name portion of a path for user-facing messages (`"unknown.pdf"` fallback).
pub fn file_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown.pdf")
        .to_string()
}

/// Derive `<input_stem>_single.pdf` (`"output_single.pdf"` fallback).
fn default_output_file_name(input: &Path) -> String {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    format!("{stem}_single.pdf")
}

/// Build the default output path `<input_stem>_single.pdf` alongside `input`.
///
/// ```
/// use std::path::{Path, PathBuf};
/// use pdfukei::cli::default_output_path;
///
/// assert_eq!(
///     default_output_path(Path::new("/tmp/book.pdf")),
///     PathBuf::from("/tmp/book_single.pdf")
/// );
/// assert_eq!(
///     default_output_path(Path::new("scan.pdf")),
///     PathBuf::from("scan_single.pdf")
/// );
/// ```
pub fn default_output_path(input: &Path) -> PathBuf {
    let file_name = default_output_file_name(input);
    match input.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

/// Resolve one batch output path: `<stem>_single.pdf` inside `output_dir`
/// when set, otherwise the input's own default output path.
pub fn resolve_batch_output_path(input: &Path, output_dir: Option<&Path>) -> PathBuf {
    match output_dir {
        Some(dir) => dir.join(default_output_file_name(input)),
        None => default_output_path(input),
    }
}

/// Find the first path whose resolved identity repeats an earlier entry.
///
/// Shared by the CLI batch and the GUI batch so both reject the same
/// (including symlink-resolved) duplicate inputs.
pub fn find_duplicate_input(inputs: &[PathBuf]) -> Option<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    for input in inputs {
        if !seen.insert(resolved_identity(input)) {
            return Some(input.clone());
        }
    }
    None
}

/// Resolve the file identity used for same-file and duplicate detection.
///
/// `canonicalize` (symlink-aware) when the path exists, otherwise the
/// lexical `absolute` path. Both sides of every comparison in this module
/// go through this function, so mixed existing/missing paths stay comparable.
/// Pure check: reads nothing except resolving the path itself.
fn resolved_identity(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// Enforce the overwrite guard for a single input/output pair.
///
/// Same-identity pairs (symlink-aware, see `resolved_identity`) are always
/// refused; existing outputs require `force`. Pure check: writes nothing.
pub fn ensure_writable_output(input: &Path, output: &Path, force: bool) -> Result<()> {
    if resolved_identity(input) == resolved_identity(output) {
        return Err(PdfukeiError::OutputSameAsInput {
            path: output.to_path_buf(),
        });
    }
    if !force && output.exists() {
        return Err(PdfukeiError::OutputExists {
            path: output.to_path_buf(),
        });
    }
    Ok(())
}

/// Resolve the output path for `--apply-rename`: the directory of
/// `base_output` with file name `<suggested>.pdf`, suffixed (`_2`, `_3`, …)
/// while the name is taken by this batch or by an existing file.
///
/// `used_names` tracks lowercase file names already assigned in this batch so
/// two similar documents never claim the same name. A candidate resolving to
/// the input itself is refused outright (never suffixed): renaming onto the
/// source would destroy it.
pub fn resolve_renamed_output(
    input: &Path,
    base_output: &Path,
    suggested: &str,
    used_names: &mut std::collections::HashSet<String>,
    force: bool,
) -> Result<PathBuf> {
    let parent = base_output.parent().filter(|p| !p.as_os_str().is_empty());
    let mut counter = 1u32;
    loop {
        let stem = if counter == 1 {
            suggested.to_string()
        } else {
            format!("{suggested}_{counter}")
        };
        let file_name = format!("{stem}.pdf");
        let candidate = match parent {
            Some(dir) => dir.join(&file_name),
            None => PathBuf::from(&file_name),
        };
        if counter > 9999 {
            return Err(PdfukeiError::OutputExists { path: candidate });
        }
        match ensure_writable_output(input, &candidate, force) {
            Ok(()) => {
                if !used_names.insert(file_name.to_lowercase()) {
                    counter += 1;
                    continue;
                }
                return Ok(candidate);
            }
            Err(PdfukeiError::OutputExists { .. }) => {
                counter += 1;
            }
            Err(other) => return Err(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn default_output_path_preserves_directory() {
        let p = default_output_path(Path::new("/tmp/books/sample.pdf"));
        assert_eq!(p, PathBuf::from("/tmp/books/sample_single.pdf"));
    }

    #[test]
    fn default_output_path_handles_bare_filename() {
        let p = default_output_path(Path::new("scan.pdf"));
        assert_eq!(p, PathBuf::from("scan_single.pdf"));
    }

    #[test]
    fn cli_validation_rejects_invalid_values() {
        let mut cli = Cli::parse_from(["pdfukei", "in.pdf"]);
        assert!(cli.to_split_options().is_ok());
        assert!(cli.to_ocr_options().is_ok());

        cli.overlap = 0.5;
        assert!(matches!(
            cli.to_split_options(),
            Err(PdfukeiError::InvalidOverlap(_))
        ));

        cli.overlap = -0.01;
        assert!(matches!(
            cli.to_split_options(),
            Err(PdfukeiError::InvalidOverlap(_))
        ));

        cli.overlap = 0.02;
        cli.ratio = 0.0;
        assert!(matches!(
            cli.to_split_options(),
            Err(PdfukeiError::InvalidRatio(_))
        ));

        cli.ratio = 1.2;
        cli.gutter_threshold = -1.0;
        assert!(matches!(
            cli.to_split_options(),
            Err(PdfukeiError::InvalidGutterThreshold(_))
        ));

        cli.gutter_threshold = 18.0;
        cli.ocr_min_score = -0.1;
        assert!(matches!(
            cli.to_ocr_options(),
            Err(PdfukeiError::InvalidOcrMinScore(_))
        ));
        cli.ocr_min_score = 1.1;
        assert!(matches!(
            cli.to_ocr_options(),
            Err(PdfukeiError::InvalidOcrMinScore(_))
        ));
    }

    #[test]
    fn cli_parses_ocr_and_no_split_flags() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--no-split",
            "--ocr",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "medium",
            "--ocr-model-dir",
            "/tmp/models",
            "--ocr-min-score",
            "0.75",
            "--force-ocr",
            "scan.pdf",
        ]);
        let split_opts = cli.to_split_options().unwrap();
        assert!(split_opts.no_split);
        let ocr_opts = cli.to_ocr_options().unwrap();
        assert!(cli.ocr);
        assert!(cli.force_ocr);
        assert_eq!(ocr_opts.model.as_deref(), Some("medium"));
        assert_eq!(ocr_opts.model_dir, Some(PathBuf::from("/tmp/models")));
        assert_eq!(ocr_opts.min_score, 0.75);
    }

    #[test]
    fn effective_ocr_engine_prefers_flag_then_env_then_default() {
        assert_eq!(effective_ocr_engine(Some("a"), Some("b")), "a");
        assert_eq!(effective_ocr_engine(None, Some(" b ")), "b");
        assert_eq!(effective_ocr_engine(None, None), "orono-tiny");
        assert_eq!(effective_ocr_engine(Some(""), None), "orono-tiny");
    }

    #[test]
    fn cli_parses_ocr_sidecar_and_requires_ocr() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--ocr",
            "--ocr-sidecar",
            "/tmp/sidecars",
            "scan.pdf",
        ]);
        assert_eq!(cli.ocr_sidecar, Some(PathBuf::from("/tmp/sidecars")));
        assert!(cli.validate_ocr_sidecar_outputs().is_ok());

        let rejected =
            Cli::try_parse_from(["pdfukei", "--ocr-sidecar", "/tmp/sidecars", "scan.pdf"]);
        assert!(
            rejected.is_err(),
            "--ocr-sidecar must require --ocr at parse time"
        );
    }

    #[test]
    fn cli_parses_ocr_engine_and_model_strings() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "scan.pdf",
        ]);
        let opts = cli.to_ocr_options().unwrap();
        assert_eq!(opts.engine, "pp-ocrv6");
        assert_eq!(opts.model.as_deref(), Some("small"));

        let default_cli = Cli::parse_from(["pdfukei", "scan.pdf"]);
        let opts = default_cli.to_ocr_options().unwrap();
        assert_eq!(
            opts.model, None,
            "engine default variant applies when omitted"
        );
    }

    #[test]
    fn env_engine_feeds_options_and_flag_wins() {
        let cli = Cli::parse_from(["pdfukei", "--ocr", "scan.pdf"]);
        assert!(matches!(
            cli.to_ocr_options_with_env(Some("from-env")),
            Err(PdfukeiError::UnknownOcrEngine { .. })
        ));
        assert_eq!(
            cli.to_ocr_options_with_env(None).unwrap().engine,
            "orono-tiny"
        );
        let cli = Cli::parse_from(["pdfukei", "--ocr", "--ocr-engine", "pp-ocrv6", "scan.pdf"]);
        let opts = cli.to_ocr_options_with_env(Some("from-env")).unwrap();
        assert_eq!(opts.engine, "pp-ocrv6");
    }

    #[test]
    fn cli_allows_list_flag_without_inputs() {
        let cli = Cli::parse_from(["pdfukei", "--list-ocr-engines"]);
        assert!(cli.list_ocr_engines);
        assert!(cli.inputs.is_empty());
    }

    #[test]
    fn cli_parses_direction_and_page_overrides() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--direction",
            "rtl",
            "--keep-pages",
            "1,9",
            "--split-pages",
            "3",
            "exam.pdf",
        ]);
        assert!(cli.to_split_options().is_ok());
        assert_eq!(cli.resolved_direction_mode(), DirectionMode::Rtl);
        let overrides = cli.page_overrides().expect("valid overrides should parse");
        assert_eq!(overrides.get(&1), Some(&PageOverride::ForceKeep));
        assert_eq!(overrides.get(&9), Some(&PageOverride::ForceKeep));
        assert_eq!(overrides.get(&3), Some(&PageOverride::ForceSplit));

        let conflicting = Cli::parse_from([
            "pdfukei",
            "--keep-pages",
            "2",
            "--split-pages",
            "2",
            "a.pdf",
        ]);
        assert!(matches!(
            conflicting.to_split_options(),
            Err(PdfukeiError::ConflictingPageOverride(2))
        ));

        let zero_page = Cli::parse_from(["pdfukei", "--drop-pages", "0", "a.pdf"]);
        assert!(matches!(
            zero_page.to_split_options(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--drop-pages"
            })
        ));
    }

    #[test]
    fn cli_left_right_pages_map_and_conflict() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--left-pages",
            "2",
            "--right-pages",
            "3",
            "exam.pdf",
        ]);
        assert!(cli.to_split_options().is_ok());
        let overrides = cli.page_overrides().expect("valid overrides should parse");
        assert_eq!(overrides.get(&2), Some(&PageOverride::ForceLeftOnly));
        assert_eq!(overrides.get(&3), Some(&PageOverride::ForceRightOnly));

        let conflicting =
            Cli::parse_from(["pdfukei", "--keep-pages", "2", "--left-pages", "2", "a.pdf"]);
        assert!(matches!(
            conflicting.to_split_options(),
            Err(PdfukeiError::ConflictingPageOverride(2))
        ));

        let zero = Cli::parse_from(["pdfukei", "--right-pages", "0", "a.pdf"]);
        assert!(matches!(
            zero.to_split_options(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--right-pages"
            })
        ));
    }

    #[test]
    fn cli_overwrite_guard_rejects_same_path_and_existing_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("in.pdf");
        std::fs::write(&input, b"dummy").expect("write input");

        // Same input and output path is always refused, even with --force.
        for force in [false, true] {
            let cli = Cli {
                force,
                ..Cli::parse_from(["pdfukei", input.to_str().unwrap()])
            };
            // Default output differs, so override explicitly via -o.
            let cli = Cli {
                output: Some(input.clone()),
                ..cli
            };
            assert!(matches!(
                cli.resolve_output_path_for_write(),
                Err(PdfukeiError::OutputSameAsInput { .. })
            ));
        }

        // Existing output without --force is refused; with --force it passes.
        let output = dir.path().join("out.pdf");
        std::fs::write(&output, b"existing").expect("write output");
        let cli = Cli::parse_from([
            "pdfukei",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(matches!(
            cli.resolve_output_path_for_write(),
            Err(PdfukeiError::OutputExists { .. })
        ));
        let forced = Cli::parse_from([
            "pdfukei",
            "--force",
            "-o",
            output.to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(forced.resolve_output_path_for_write().is_ok());

        // Missing output passes without --force.
        let fresh = Cli::parse_from([
            "pdfukei",
            "-o",
            dir.path().join("fresh.pdf").to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert!(fresh.resolve_output_path_for_write().is_ok());
    }

    #[test]
    fn cli_ai_request_requires_suggest_for_rename() {
        let suggest = Cli::parse_from(["pdfukei", "--suggest-metadata", "a.pdf"]);
        assert_eq!(
            suggest.ai_request().unwrap(),
            Some(AiRequest::Suggest(CliAiProvider::Auto))
        );
        let rename = Cli::parse_from([
            "pdfukei",
            "--suggest-metadata",
            "--apply-rename",
            "--ai-provider",
            "heuristic",
            "a.pdf",
        ]);
        assert_eq!(
            rename.ai_request().unwrap(),
            Some(AiRequest::SuggestAndRename(CliAiProvider::Heuristic))
        );
        let bare = Cli::parse_from(["pdfukei", "a.pdf"]);
        assert_eq!(bare.ai_request().unwrap(), None);
        let invalid = Cli::parse_from(["pdfukei", "--apply-rename", "a.pdf"]);
        assert!(matches!(
            invalid.ai_request(),
            Err(PdfukeiError::ApplyRenameWithoutSuggest)
        ));
    }

    #[test]
    fn cli_parses_openai_compat_options_with_defaults() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            "https://api.example.com/v1/",
            "--ai-model",
            "m1",
            "a.pdf",
        ]);
        assert_eq!(
            cli.ai_request().unwrap(),
            Some(AiRequest::Suggest(CliAiProvider::OpenAiCompat))
        );
        assert_eq!(
            cli.ai_base_url.as_deref(),
            Some("https://api.example.com/v1/")
        );
        assert_eq!(cli.ai_model.as_deref(), Some("m1"));
        assert_eq!(cli.ai_api_key_env, "PDFUKEI_AI_API_KEY");
        assert_eq!(cli.ai_timeout_secs, 30);
        assert_eq!(cli.ai_comm_log, None);
    }

    #[test]
    fn cli_renamed_output_suffixes_collisions_and_guards_input() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"dummy").expect("write input");
        let base = dir.path().join("scan_single.pdf");
        let mut used = std::collections::HashSet::new();

        let first =
            resolve_renamed_output(&input, &base, "請求書_2026-12-09", &mut used, false).unwrap();
        assert_eq!(first.file_name().unwrap(), "請求書_2026-12-09.pdf");
        // Same suggestion twice in one batch gets a numeric suffix.
        let second =
            resolve_renamed_output(&input, &base, "請求書_2026-12-09", &mut used, false).unwrap();
        assert_eq!(second.file_name().unwrap(), "請求書_2026-12-09_2.pdf");
        // An existing file on disk is suffixed unless --force overwrites it.
        std::fs::write(dir.path().join("見積.pdf"), b"existing").unwrap();
        let suffixed = resolve_renamed_output(&input, &base, "見積", &mut used, false).unwrap();
        assert_eq!(suffixed.file_name().unwrap(), "見積_2.pdf");
        let forced = resolve_renamed_output(&input, &base, "見積", &mut used, true).unwrap();
        assert_eq!(forced.file_name().unwrap(), "見積.pdf");
        // Renaming onto the input itself is refused, never suffixed.
        let same = resolve_renamed_output(&input, &input, "scan", &mut used, true);
        assert!(matches!(same, Err(PdfukeiError::OutputSameAsInput { .. })));
    }

    #[test]
    fn cli_batch_output_resolution_and_single_input_guard() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("vol01.pdf");

        // Single input resolves beside the input by default ...
        let single = Cli::parse_from(["pdfukei", input.to_str().unwrap()]);
        assert_eq!(
            single.resolve_output_path_for_write().unwrap(),
            dir.path().join("vol01_single.pdf")
        );

        // ... or inside --output-dir when set.
        let out_dir = dir.path().join("out");
        let batched = Cli::parse_from([
            "pdfukei",
            "--output-dir",
            out_dir.to_str().unwrap(),
            input.to_str().unwrap(),
        ]);
        assert_eq!(
            batched.resolve_output_path_for_write().unwrap(),
            out_dir.join("vol01_single.pdf")
        );
        assert_eq!(
            resolve_batch_output_path(&input, Some(&out_dir)),
            out_dir.join("vol01_single.pdf")
        );

        // -o with multiple inputs is refused.
        let multi = Cli::parse_from([
            "pdfukei",
            "-o",
            dir.path().join("out.pdf").to_str().unwrap(),
            "a.pdf",
            "b.pdf",
        ]);
        assert!(matches!(
            multi.resolve_output_path_for_write(),
            Err(PdfukeiError::MultipleInputsWithSingleOutput)
        ));
        assert!(matches!(
            multi.single_input(),
            Err(PdfukeiError::MultipleInputsWithSingleOutput)
        ));
    }

    #[test]
    fn cli_dry_run_and_format_flags_parse() {
        let default_cli = Cli::parse_from(["pdfukei", "in.pdf"]);
        assert!(!default_cli.dry_run);
        assert_eq!(default_cli.format, OutputFormat::Text);

        let json_cli = Cli::parse_from(["pdfukei", "--dry-run", "--format", "json", "in.pdf"]);
        assert!(json_cli.dry_run);
        assert_eq!(json_cli.format, OutputFormat::Json);
        assert!(json_cli.to_split_options().is_ok());

        let bad_format = Cli::try_parse_from(["pdfukei", "--format", "yaml", "in.pdf"]);
        assert!(bad_format.is_err());
    }

    #[test]
    fn cli_parses_orientation_and_adaptive_gutter_flags() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--auto-rotate",
            "--rotate-pages",
            "1:90,3:-90",
            "--adaptive-gutter",
            "scan.pdf",
        ]);
        let opts = cli.to_split_options().unwrap();
        assert!(opts.clean.auto_rotate);
        assert!(opts.clean.adaptive_gutter);
        assert_eq!(
            opts.clean.rotate_pages.get(&1),
            Some(&crate::geometry::Rotation::Deg90)
        );
        assert_eq!(
            opts.clean.rotate_pages.get(&3),
            Some(&crate::geometry::Rotation::Deg270)
        );

        let zero_rot = Cli::parse_from(["pdfukei", "--rotate-pages", "0:90", "scan.pdf"]);
        assert!(matches!(
            zero_rot.to_split_options(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages"
            })
        ));

        let bad_deg = Cli::parse_from(["pdfukei", "--rotate-pages", "1:45", "scan.pdf"]);
        assert!(matches!(
            bad_deg.to_split_options(),
            Err(PdfukeiError::InvalidRotatePageSpec(_))
        ));
    }

    #[test]
    fn cli_parses_layer1_clean_flags_and_content_box() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--clean",
            "--margin-mode",
            "a4",
            "--content-box",
            "1:0.05,0.05,0.95,0.95;2:0.1,0.1,0.9,0.9",
            "--content-box",
            "3:0.08,0.08,0.92,0.92",
            "--no-clean-pages",
            "2,4",
            "scan.pdf",
        ]);
        let opts = cli.to_split_options().unwrap();
        assert!(opts.clean.deskew);
        assert!(opts.clean.crop_border);
        assert!(opts.clean.unify_margins);
        assert!(opts.clean.is_layer1_enabled());
        assert_eq!(opts.clean.margin_mode, MarginMode::A4);
        assert_eq!(opts.clean.page_overrides.len(), 4);
        assert!(opts.clean.page_overrides.get(&2).unwrap().no_clean);
        assert!(
            opts.clean
                .page_overrides
                .get(&1)
                .unwrap()
                .content_box
                .is_some()
        );
        assert!(
            opts.clean
                .page_overrides
                .get(&3)
                .unwrap()
                .content_box
                .is_some()
        );

        let zero_no_clean = Cli::parse_from(["pdfukei", "--no-clean-pages", "0", "scan.pdf"]);
        assert!(matches!(
            zero_no_clean.to_split_options(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--no-clean-pages"
            })
        ));

        let bad_cbox =
            Cli::parse_from(["pdfukei", "--content-box", "1:0.9,0.1,0.2,0.9", "scan.pdf"]);
        assert!(matches!(
            bad_cbox.to_split_options(),
            Err(PdfukeiError::InvalidContentBoxSpec(_))
        ));
    }

    #[test]
    fn cli_parses_ink_flags_and_rejects_out_of_range_strength() {
        let cli = Cli::parse_from(["pdfukei", "--darken-ink", "--ink-strength", "0.9", "a.pdf"]);
        let opts = cli.to_split_options().unwrap();
        assert!(opts.clean.darken_ink);
        assert!((opts.clean.ink_strength - 0.9).abs() < 1e-12);
        assert!(opts.clean.is_layer2_enabled());

        let default_cli = Cli::parse_from(["pdfukei", "a.pdf"]);
        let opts = default_cli.to_split_options().unwrap();
        assert!(!opts.clean.darken_ink);
        assert!((opts.clean.ink_strength - 0.5).abs() < 1e-12);

        for bad in ["-0.1", "1.5", "NaN"] {
            let invalid = Cli::parse_from(["pdfukei", "--ink-strength", bad, "a.pdf"]);
            assert!(
                matches!(
                    invalid.to_split_options(),
                    Err(PdfukeiError::InvalidInkStrength(_))
                ),
                "ink strength `{bad}` must be rejected"
            );
        }
    }

    #[test]
    fn cli_parses_enhance_text_flags_and_rejects_out_of_range_strength() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--enhance-text",
            "--enhance-strength",
            "0.9",
            "a.pdf",
        ]);
        let opts = cli.to_split_options().unwrap();
        assert!(opts.clean.enhance_text);
        assert!((opts.clean.enhance_strength - 0.9).abs() < 1e-12);
        assert!(opts.clean.is_layer2_enabled());
        assert!(opts.clean.page_needs_layer2_without_dewarp(1));

        let default_cli = Cli::parse_from(["pdfukei", "a.pdf"]);
        let opts = default_cli.to_split_options().unwrap();
        assert!(!opts.clean.enhance_text);
        assert!((opts.clean.enhance_strength - 0.5).abs() < 1e-12);
        assert!(!opts.clean.is_layer2_enabled());

        let zero_cli = Cli::parse_from([
            "pdfukei",
            "--enhance-text",
            "--enhance-strength",
            "0.0",
            "a.pdf",
        ]);
        let opts = zero_cli.to_split_options().unwrap();
        assert!(opts.clean.enhance_text);
        assert!(!opts.clean.is_layer2_enabled());
        assert!(!opts.clean.is_any_enabled());

        for bad in ["-0.1", "1.5", "NaN", "inf"] {
            let invalid = Cli::parse_from(["pdfukei", "--enhance-strength", bad, "a.pdf"]);
            assert!(
                matches!(
                    invalid.to_split_options(),
                    Err(PdfukeiError::InvalidEnhanceStrength(_))
                ),
                "enhance strength `{bad}` must be rejected"
            );
        }

        let help = Cli::command().render_long_help().to_string();
        let no_protect_help = help
            .split("--no-protect-figures")
            .nth(1)
            .and_then(|s| s.split("\n\n").next())
            .unwrap_or("")
            .replace('\n', " ");
        assert!(
            no_protect_help.contains("--enhance-text"),
            "no-protect-figures help must mention --enhance-text: {no_protect_help}"
        );
    }

    #[test]
    fn cli_to_split_options_merges_multiple_overrides_for_same_page() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--content-box",
            "2:0.05,0.06,0.95,0.96",
            "--no-clean-pages",
            "2",
            "--clean-mode-pages",
            "2:gray",
            "--dewarp-pages",
            "2:auto",
            "--dewarp-mesh",
            "2:0,0.02,0.5,0,1,0.02|0,0.98,0.5,1,1,0.98",
            "--dewarp-depth",
            "3.0",
            "scan.pdf",
        ]);
        let opts = cli.to_split_options().unwrap();
        let ov = opts.clean.page_overrides.get(&2).expect("page 2 override");
        let rect = ov.content_box.expect("content box registered");
        assert!((rect.x0 - 0.05).abs() < 1e-9);
        assert!((rect.y1 - 0.96).abs() < 1e-9);
        assert!(ov.no_clean);
        assert_eq!(ov.mode, Some(crate::clean::PageCleanModeOverride::Gray));
        assert_eq!(ov.dewarp_mode, Some(crate::clean::PageDewarpOverride::Auto));
        let mesh = ov.dewarp_mesh.as_ref().expect("dewarp mesh registered");
        assert!((mesh.depth_perception - 3.0).abs() < 1e-9);
        assert_eq!(opts.clean.page_overrides.len(), 1);
    }

    #[test]
    fn cli_to_split_options_preserves_override_validation_precedence() {
        let zero_no_clean = Cli::parse_from([
            "pdfukei",
            "--no-clean-pages",
            "0",
            "--dewarp-mesh",
            "1:bad",
            "scan.pdf",
        ]);
        assert!(matches!(
            zero_no_clean.to_split_options(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--no-clean-pages"
            })
        ));
        let bad_mesh = Cli::parse_from(["pdfukei", "--dewarp-mesh", "1:bad", "scan.pdf"]);
        assert!(matches!(
            bad_mesh.to_split_options(),
            Err(PdfukeiError::InvalidDewarpMeshSpec(_))
        ));
    }

    #[test]
    fn cli_parses_no_protect_figures_flag() {
        let default_cli = Cli::parse_from(["pdfukei", "a.pdf"]);
        let opts = default_cli.to_split_options().unwrap();
        assert!(opts.clean.protect_figures);
        assert!(!opts.clean.is_layer2_enabled());
        assert!(!opts.clean.is_any_enabled());

        let disabled_cli =
            Cli::parse_from(["pdfukei", "--darken-ink", "--no-protect-figures", "a.pdf"]);
        let opts = disabled_cli.to_split_options().unwrap();
        assert!(!opts.clean.protect_figures);
        assert!(opts.clean.is_layer2_enabled());
    }
}
