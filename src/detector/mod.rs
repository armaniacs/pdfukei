//! Two-stage spread detection, writing-direction detection, and blank-page analysis.

mod direction;
mod grid;
mod image;

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::Document;
use rayon::prelude::*;

use crate::{PdfukeiError, Result};

pub use direction::analyze_writing_direction_vote;
use direction::{aggregate_direction_votes, detect_direction_from_pdf_metadata};
pub use image::{
    analyze_grayscale_gutter, analyze_region_blankness, analyze_spread_halves_blankness,
    find_adaptive_gutter_split, rgba_premul_to_grayscale_on_white, transpose_grayscale,
};
use image::{analyze_grayscale_gutter_adaptive, analyze_spread_halves_blankness_at};

/// Blank-page overall luminance standard-deviation threshold.
pub const BLANK_PAGE_STDDEV_THRESHOLD: f64 = 10.0;

/// User-specified page reading/splitting order mode.
///
/// ```
/// use pdfukei::detector::DirectionMode;
///
/// assert_eq!("auto".parse::<DirectionMode>().unwrap(), DirectionMode::Auto);
/// assert_eq!("rtl".parse::<DirectionMode>().unwrap(), DirectionMode::Rtl);
/// assert!("invalid".parse::<DirectionMode>().is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectionMode {
    /// Automatically detect whether the PDF is vertical (RTL) or horizontal (LTR).
    #[default]
    Auto,
    /// Force left-to-right (horizontal text: left page -> right page).
    Ltr,
    /// Force right-to-left (vertical Japanese text / manga: right page -> left page).
    Rtl,
}

impl FromStr for DirectionMode {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "ltr" => Ok(Self::Ltr),
            "rtl" => Ok(Self::Rtl),
            other => Err(PdfukeiError::InvalidDirectionMode(other.to_string())),
        }
    }
}

/// Automatically detected writing direction of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedDirection {
    VerticalRtl,
    HorizontalLtr,
    Unknown,
}

impl DetectedDirection {
    /// Return `true` when the detected direction is right-to-left.
    pub fn is_rtl(self) -> bool {
        matches!(self, Self::VerticalRtl)
    }

    /// Stable machine-readable identifier used in GUI IPC responses.
    pub fn code(self) -> &'static str {
        match self {
            Self::VerticalRtl => "vertical_rtl",
            Self::HorizontalLtr => "horizontal_ltr",
            Self::Unknown => "unknown",
        }
    }
}

/// Per-page manual override chosen by the user.
///
/// ```
/// use pdfukei::detector::PageOverride;
///
/// let ov: PageOverride = "keep".parse().unwrap();
/// assert_eq!(ov, PageOverride::ForceKeep);
/// assert_eq!(ov.as_code(), "keep");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOverride {
    ForceSplit,
    ForceKeep,
    ForceLeftOnly,
    ForceRightOnly,
    ForceDrop,
    ForceSplitTopBottom,
    ForceTopOnly,
    ForceBottomOnly,
}

impl PageOverride {
    /// Return the stable action string (`"split"`, `"keep"`, `"left"`, `"right"`, `"drop"`,
    /// `"split_tb"`, `"top"`, or `"bottom"`).
    pub fn as_code(self) -> &'static str {
        match self {
            Self::ForceSplit => "split",
            Self::ForceKeep => "keep",
            Self::ForceLeftOnly => "left",
            Self::ForceRightOnly => "right",
            Self::ForceDrop => "drop",
            Self::ForceSplitTopBottom => "split_tb",
            Self::ForceTopOnly => "top",
            Self::ForceBottomOnly => "bottom",
        }
    }

    /// Whether this override cuts the page along a horizontal line.
    pub fn is_top_bottom(self) -> bool {
        matches!(
            self,
            Self::ForceSplitTopBottom | Self::ForceTopOnly | Self::ForceBottomOnly
        )
    }
}

impl FromStr for PageOverride {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "split" => Ok(Self::ForceSplit),
            "keep" => Ok(Self::ForceKeep),
            "left" => Ok(Self::ForceLeftOnly),
            "right" => Ok(Self::ForceRightOnly),
            "drop" => Ok(Self::ForceDrop),
            "split_tb" => Ok(Self::ForceSplitTopBottom),
            "top" => Ok(Self::ForceTopOnly),
            "bottom" => Ok(Self::ForceBottomOnly),
            _ => Err(()),
        }
    }
}

/// Which axis automatic detection may split along (`--split-axis`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitAxisMode {
    /// Left/right for wide pages, top/bottom for qualifying tall pages.
    #[default]
    Auto,
    LeftRight,
    TopBottom,
}

impl SplitAxisMode {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LeftRight => "lr",
            Self::TopBottom => "tb",
        }
    }
}

impl FromStr for SplitAxisMode {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "lr" => Ok(Self::LeftRight),
            "tb" => Ok(Self::TopBottom),
            _ => Err(()),
        }
    }
}

/// Output order of the two pages of a top/bottom split (`--vertical-order`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalOrder {
    #[default]
    TopToBottom,
    BottomToTop,
}

impl VerticalOrder {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::TopToBottom => "ttb",
            Self::BottomToTop => "btt",
        }
    }
}

impl FromStr for VerticalOrder {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "ttb" => Ok(Self::TopToBottom),
            "btt" => Ok(Self::BottomToTop),
            _ => Err(()),
        }
    }
}

/// Configuration for the spread and document-layout detector.
#[derive(Debug, Clone)]
pub struct DetectorConfig {
    pub ratio: f64,
    pub no_visual: bool,
    /// Disable automatic spread splitting (`--no-split`), keeping pages single unless overridden.
    pub no_split: bool,
    pub gutter_threshold: f64,
    pub adaptive_gutter: bool,
    pub direction_mode: DirectionMode,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    pub page_overrides: BTreeMap<usize, PageOverride>,
    /// Axis automatic detection may split along.
    pub split_axis: SplitAxisMode,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            ratio: 1.2,
            no_visual: false,
            no_split: false,
            gutter_threshold: 18.0,
            adaptive_gutter: false,
            direction_mode: DirectionMode::Auto,
            drop_blank_pages: false,
            page_overrides: BTreeMap::new(),
            split_axis: SplitAxisMode::Auto,
        }
    }
}

/// Geometry summary for a single PDF page used during detection.
#[derive(Debug, Clone, Copy)]
pub struct PageMetrics {
    /// 1-based page number.
    pub page_number: usize,
    /// Display width after `/Rotate`.
    pub display_width: f64,
    /// Display height after `/Rotate`.
    pub display_height: f64,
}

impl PageMetrics {
    /// Display aspect ratio (`display_width / display_height`).
    pub fn aspect_ratio(self) -> f64 {
        if self.display_height <= 0.0 {
            0.0
        } else {
            self.display_width / self.display_height
        }
    }
}

/// Minimum short/long side (pt) for a single page to qualify as a top/bottom spread
/// by size alone. Both are required: US Legal (612x1008) passes the long side only.
const LARGE_SHORT_SIDE_PT: f64 = 680.0;
const LARGE_LONG_SIDE_PT: f64 = 950.0;
/// Display height / width at or above which a page is treated as a stacked 2-up.
const TALL_2UP_RATIO: f64 = 1.85;
/// Relative tolerance when matching a half-page to another page of the same file.
const HALF_SIZE_TOLERANCE: f64 = 0.15;
/// Pages smaller than this never qualify through the same-file half-size rule
/// (keeps small memos and receipts single).
const HALF_RULE_MIN_SHORT_SIDE_PT: f64 = 400.0;
const HALF_RULE_MIN_LONG_SIDE_PT: f64 = 700.0;

fn within_tolerance(actual: f64, expected: f64) -> bool {
    expected > 0.0 && ((actual - expected).abs() / expected) <= HALF_SIZE_TOLERANCE
}

/// Whether page `idx` may be analysed as a top/bottom spread.
///
/// Safety gate for automatic top/bottom detection: `Auto` only admits tall pages
/// that are large, are twice the size of another page of the same file, or are
/// extremely elongated, and never without the visual check.
pub fn is_portrait_split_candidate(
    metrics: &[PageMetrics],
    idx: usize,
    config: &DetectorConfig,
) -> bool {
    let Some(m) = metrics.get(idx) else {
        return false;
    };
    match config.split_axis {
        SplitAxisMode::LeftRight => return false,
        SplitAxisMode::TopBottom => return true,
        SplitAxisMode::Auto => {}
    }
    if config.no_visual {
        return false;
    }
    let (w, h) = (m.display_width, m.display_height);
    // Wide pages (including squares at ratio 1.0 with the default threshold) stay left/right.
    if !(w.is_finite() && h.is_finite()) || w <= 0.0 || h <= w || m.aspect_ratio() >= config.ratio {
        return false;
    }
    let (short, long) = (w.min(h), w.max(h));
    if short >= LARGE_SHORT_SIDE_PT && long >= LARGE_LONG_SIDE_PT {
        return true;
    }
    if h / w >= TALL_2UP_RATIO {
        return true;
    }
    if short < HALF_RULE_MIN_SHORT_SIDE_PT || long < HALF_RULE_MIN_LONG_SIDE_PT {
        return false;
    }
    let half = h / 2.0;
    metrics.iter().enumerate().any(|(j, o)| {
        j != idx
            && ((within_tolerance(o.display_width, w) && within_tolerance(o.display_height, half))
                || (within_tolerance(o.display_width, half)
                    && within_tolerance(o.display_height, w)))
    })
}

/// Map a decision computed on the transposed image back to the top/bottom axis
/// (transposed left is the original top, transposed right the original bottom).
fn transposed_to_top_bottom(decision: SplitDecision) -> SplitDecision {
    match decision {
        SplitDecision::SplitSpread(r) => SplitDecision::SplitVerticalSpread(r),
        SplitDecision::KeepLeftOnly(r) => SplitDecision::KeepTopOnly(r),
        SplitDecision::KeepRightOnly(r) => SplitDecision::KeepBottomOnly(r),
        other => other,
    }
}

/// Reason why a page is kept as a single page.
#[derive(Debug, Clone, PartialEq)]
pub enum KeepReason {
    AspectRatioBelowThreshold,
    /// Spread splitting disabled via `--no-split`.
    SplitDisabled,
    BlankPage {
        page_stddev: f64,
    },
    ContentAcrossCenter {
        min_col_stddev: f64,
        page_stddev: f64,
    },
    /// Japanese exam answer sheet / ruled grid / form crossing the center.
    AnswerSheetGrid {
        empty_cells: usize,
        empty_area_pct: f64,
        crossing_lines: usize,
    },
    /// Narrow 1-2px whitespace gap (e.g. between grid cells) rather than a true spread gutter.
    NarrowGapNotGutter {
        contiguous_cols: usize,
        required_cols: usize,
    },
    ManualOverride,
    RenderError {
        message: String,
    },
}

/// Reason why a page is split into two single pages.
#[derive(Debug, Clone, PartialEq)]
pub enum SplitReason {
    AspectRatioOnly,
    VisualGutter {
        min_col_stddev: f64,
        page_stddev: f64,
    },
    ManualOverride,
}

/// Reason why a page or half-page is dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum DropReason {
    BlankPage { page_stddev: f64 },
    ManualOverride,
}

/// Reason why only one half of a spread is kept (the other half is dropped).
#[derive(Debug, Clone, PartialEq)]
pub enum HalfKeepReason {
    OtherHalfBlank { blank_half_stddev: f64 },
    ManualOverride,
}

/// Final classification for a page.
#[derive(Debug, Clone, PartialEq)]
pub enum SplitDecision {
    KeepSingle(KeepReason),
    SplitSpread(SplitReason),
    KeepLeftOnly(HalfKeepReason),
    KeepRightOnly(HalfKeepReason),
    DropPage(DropReason),
    SplitVerticalSpread(SplitReason),
    KeepTopOnly(HalfKeepReason),
    KeepBottomOnly(HalfKeepReason),
}

impl SplitDecision {
    /// Return `true` when this decision splits the page into two single pages.
    pub fn should_split(&self) -> bool {
        matches!(self, Self::SplitSpread(_) | Self::SplitVerticalSpread(_))
    }

    /// Axis the page is cut along (`LeftRight` for decisions that do not cut).
    pub fn axis(&self) -> crate::geometry::SplitAxis {
        match self {
            Self::SplitVerticalSpread(_) | Self::KeepTopOnly(_) | Self::KeepBottomOnly(_) => {
                crate::geometry::SplitAxis::TopBottom
            }
            _ => crate::geometry::SplitAxis::LeftRight,
        }
    }

    /// Number of output pages produced for this input page (`0`, `1`, or `2`).
    ///
    /// ```
    /// use pdfukei::detector::{DropReason, KeepReason, SplitDecision, SplitReason};
    ///
    /// assert_eq!(SplitDecision::SplitSpread(SplitReason::ManualOverride).output_page_count(), 2);
    /// assert_eq!(SplitDecision::KeepSingle(KeepReason::ManualOverride).output_page_count(), 1);
    /// assert_eq!(SplitDecision::DropPage(DropReason::ManualOverride).output_page_count(), 0);
    /// ```
    pub fn output_page_count(&self) -> usize {
        match self {
            Self::SplitSpread(_) | Self::SplitVerticalSpread(_) => 2,
            Self::KeepSingle(_)
            | Self::KeepLeftOnly(_)
            | Self::KeepRightOnly(_)
            | Self::KeepTopOnly(_)
            | Self::KeepBottomOnly(_) => 1,
            Self::DropPage(_) => 0,
        }
    }

    /// Machine-readable action code (`"split"`, `"keep"`, `"left"`, `"right"`, or `"drop"`).
    pub fn action_code(&self) -> &'static str {
        match self {
            Self::SplitSpread(_) => "split",
            Self::KeepSingle(_) => "keep",
            Self::KeepLeftOnly(_) => "left",
            Self::KeepRightOnly(_) => "right",
            Self::DropPage(_) => "drop",
            Self::SplitVerticalSpread(_) => "split_tb",
            Self::KeepTopOnly(_) => "top",
            Self::KeepBottomOnly(_) => "bottom",
        }
    }

    /// Fixed-width English action label used in CLI log lines (single source).
    pub fn action_label(&self) -> &'static str {
        match self {
            Self::SplitSpread(_) => "SPLIT",
            Self::KeepSingle(_) => "KEEP",
            Self::KeepLeftOnly(_) => "LEFT",
            Self::KeepRightOnly(_) => "RIGHT",
            Self::DropPage(_) => "DROP",
            Self::SplitVerticalSpread(_) => "SPLITV",
            Self::KeepTopOnly(_) => "TOP",
            Self::KeepBottomOnly(_) => "BOTTOM",
        }
    }

    /// Variable detail fragment of the CLI log line (single source; the page
    /// number and aspect ratio prefix is composed by `PageDetection::format_log`).
    pub fn log_detail(&self) -> String {
        match self {
            Self::KeepSingle(KeepReason::AspectRatioBelowThreshold) => {
                "below threshold".to_string()
            }
            Self::KeepSingle(KeepReason::SplitDisabled) => "split disabled".to_string(),
            Self::KeepSingle(KeepReason::BlankPage { page_stddev }) => {
                format!("blank page: stddev={page_stddev:.2}")
            }
            Self::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "content across center: min_col_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
            ),
            Self::KeepSingle(KeepReason::AnswerSheetGrid {
                empty_cells,
                empty_area_pct,
                crossing_lines,
            }) => format!(
                "answer sheet/grid detected: empty_cells={empty_cells} ({empty_area_pct:.1}%), crossing={crossing_lines}"
            ),
            Self::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols,
                required_cols,
            }) => format!("narrow center gap: {contiguous_cols}px < {required_cols}px"),
            Self::KeepSingle(KeepReason::ManualOverride) => "manual override".to_string(),
            Self::KeepSingle(KeepReason::RenderError { message }) => {
                format!("visual render failed: {message}")
            }
            Self::SplitSpread(SplitReason::AspectRatioOnly) => "visual check skipped".to_string(),
            Self::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "gutter detected: min_col_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
            ),
            Self::SplitSpread(SplitReason::ManualOverride) => "manual override".to_string(),
            Self::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("right half nearly blank: stddev={blank_half_stddev:.2}")
            }
            Self::KeepLeftOnly(HalfKeepReason::ManualOverride) => {
                "manual override: drop right".to_string()
            }
            Self::KeepRightOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("left half nearly blank: stddev={blank_half_stddev:.2}")
            }
            Self::KeepRightOnly(HalfKeepReason::ManualOverride) => {
                "manual override: drop left".to_string()
            }
            Self::DropPage(DropReason::BlankPage { page_stddev }) => {
                format!("nearly blank page: stddev={page_stddev:.2}")
            }
            Self::DropPage(DropReason::ManualOverride) => "manual override".to_string(),
            Self::SplitVerticalSpread(SplitReason::AspectRatioOnly) => {
                "visual check skipped".to_string()
            }
            Self::SplitVerticalSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "horizontal gutter detected: min_row_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
            ),
            Self::SplitVerticalSpread(SplitReason::ManualOverride) => "manual override".to_string(),
            Self::KeepTopOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("bottom half nearly blank: stddev={blank_half_stddev:.2}")
            }
            Self::KeepTopOnly(HalfKeepReason::ManualOverride) => {
                "manual override: drop bottom".to_string()
            }
            Self::KeepBottomOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("top half nearly blank: stddev={blank_half_stddev:.2}")
            }
            Self::KeepBottomOnly(HalfKeepReason::ManualOverride) => {
                "manual override: drop top".to_string()
            }
        }
    }

    /// Stable machine-readable reason code (single source shared by the GUI
    /// preview, the JSON inspection contract, and agents).
    pub fn reason_code(&self) -> &'static str {
        match self {
            Self::KeepSingle(KeepReason::AspectRatioBelowThreshold) => "keep_ratio",
            Self::KeepSingle(KeepReason::SplitDisabled) => "keep_no_split",
            Self::KeepSingle(KeepReason::BlankPage { .. }) => "keep_blank",
            Self::KeepSingle(KeepReason::ContentAcrossCenter { .. }) => "keep_figure",
            Self::KeepSingle(KeepReason::AnswerSheetGrid { .. }) => "keep_answer_sheet",
            Self::KeepSingle(KeepReason::NarrowGapNotGutter { .. }) => "keep_narrow_gap",
            Self::KeepSingle(KeepReason::ManualOverride) => "keep_manual",
            Self::KeepSingle(KeepReason::RenderError { .. }) => "keep_error",
            Self::SplitSpread(SplitReason::AspectRatioOnly) => "split_ratio",
            Self::SplitSpread(SplitReason::VisualGutter { .. }) => "split_gutter",
            Self::SplitSpread(SplitReason::ManualOverride) => "split_manual",
            Self::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { .. }) => "left_blank_right",
            Self::KeepLeftOnly(HalfKeepReason::ManualOverride) => "left_manual",
            Self::KeepRightOnly(HalfKeepReason::OtherHalfBlank { .. }) => "right_blank_left",
            Self::KeepRightOnly(HalfKeepReason::ManualOverride) => "right_manual",
            Self::DropPage(DropReason::BlankPage { .. }) => "drop_blank",
            Self::DropPage(DropReason::ManualOverride) => "drop_manual",
            Self::SplitVerticalSpread(SplitReason::AspectRatioOnly) => "split_tb_ratio",
            Self::SplitVerticalSpread(SplitReason::VisualGutter { .. }) => "split_tb_gutter",
            Self::SplitVerticalSpread(SplitReason::ManualOverride) => "split_tb_manual",
            Self::KeepTopOnly(HalfKeepReason::OtherHalfBlank { .. }) => "top_blank_bottom",
            Self::KeepTopOnly(HalfKeepReason::ManualOverride) => "top_manual",
            Self::KeepBottomOnly(HalfKeepReason::OtherHalfBlank { .. }) => "bottom_blank_top",
            Self::KeepBottomOnly(HalfKeepReason::ManualOverride) => "bottom_manual",
        }
    }

    /// Human-readable Japanese explanation (single source shared by the GUI
    /// preview and the JSON inspection contract).
    pub fn reason_text(&self) -> String {
        match self {
            Self::KeepSingle(KeepReason::AspectRatioBelowThreshold) => {
                "単ページ維持（アスペクト比がしきい値未満）".to_string()
            }
            Self::KeepSingle(KeepReason::SplitDisabled) => {
                "単ページ維持（分割無効指定）".to_string()
            }
            Self::KeepSingle(KeepReason::BlankPage { page_stddev }) => {
                format!("単ページ維持（白紙判定: 全体σ={page_stddev:.1}）")
            }
            Self::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "横長図表として維持（中央に描画あり: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
            ),
            Self::KeepSingle(KeepReason::AnswerSheetGrid {
                empty_cells,
                empty_area_pct,
                crossing_lines,
            }) => format!(
                "解答用紙・グリッド構造を検出（空枠={empty_cells}個・{empty_area_pct:.1}%, 中央横断={crossing_lines}）"
            ),
            Self::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols,
                required_cols,
            }) => format!(
                "単ページ維持（中央の白隙間が狭いためノド対象外: {contiguous_cols}px < {required_cols}px）"
            ),
            Self::KeepSingle(KeepReason::ManualOverride) => {
                "手動指定により単ページ維持".to_string()
            }
            Self::KeepSingle(KeepReason::RenderError { message }) => {
                format!("単ページ維持（レンダリング失敗: {message}）")
            }
            Self::SplitSpread(SplitReason::AspectRatioOnly) => {
                "見開き分割（アスペクト比判定のみ）".to_string()
            }
            Self::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "見開き分割（ノド検出: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
            ),
            Self::SplitSpread(SplitReason::ManualOverride) => "手動指定により2分割".to_string(),
            Self::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("左ページのみ出力（右半分がほぼ白紙: σ={blank_half_stddev:.1}）")
            }
            Self::KeepLeftOnly(HalfKeepReason::ManualOverride) => {
                "手動指定により左半分のみ出力（右半分を削除）".to_string()
            }
            Self::KeepRightOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("右ページのみ出力（左半分がほぼ白紙: σ={blank_half_stddev:.1}）")
            }
            Self::KeepRightOnly(HalfKeepReason::ManualOverride) => {
                "手動指定により右半分のみ出力（左半分を削除）".to_string()
            }
            Self::DropPage(DropReason::BlankPage { page_stddev }) => {
                format!("ほぼ白紙のためページ削除（全体σ={page_stddev:.1}）")
            }
            Self::DropPage(DropReason::ManualOverride) => "手動指定によりページ削除".to_string(),
            Self::SplitVerticalSpread(SplitReason::AspectRatioOnly) => {
                "上下見開き分割（アスペクト比判定のみ）".to_string()
            }
            Self::SplitVerticalSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "上下見開き分割（水平ノド検出: 最小行σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
            ),
            Self::SplitVerticalSpread(SplitReason::ManualOverride) => {
                "手動指定により上下2分割".to_string()
            }
            Self::KeepTopOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("上ページのみ出力（下半分がほぼ白紙: σ={blank_half_stddev:.1}）")
            }
            Self::KeepTopOnly(HalfKeepReason::ManualOverride) => {
                "手動指定により上半分のみ出力（下半分を削除）".to_string()
            }
            Self::KeepBottomOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!("下ページのみ出力（上半分がほぼ白紙: σ={blank_half_stddev:.1}）")
            }
            Self::KeepBottomOnly(HalfKeepReason::ManualOverride) => {
                "手動指定により下半分のみ出力（上半分を削除）".to_string()
            }
        }
    }
}

/// Detection outcome for one input page.
#[derive(Debug, Clone)]
pub struct PageDetection {
    pub page_number: usize,
    pub aspect_ratio: f64,
    pub decision: SplitDecision,
    /// The automatic decision before any manual override was applied.
    pub auto_decision: SplitDecision,
    pub manual_override: Option<PageOverride>,
    /// Whether the entire page was detected as nearly blank.
    pub whole_page_blank: bool,
    /// Whether the visual left half of the page was detected as nearly blank.
    pub left_half_blank: bool,
    /// Whether the visual right half of the page was detected as nearly blank.
    pub right_half_blank: bool,
    /// Whether the visual top half of the page was detected as nearly blank.
    pub top_half_blank: bool,
    /// Whether the visual bottom half of the page was detected as nearly blank.
    pub bottom_half_blank: bool,
    /// Normalized visual split fraction in `[0.45, 0.55]`, measured from the left edge for
    /// left/right decisions and from the top edge for top/bottom ones (`None` uses `0.5`).
    pub split_frac: Option<f64>,
}

impl PageDetection {
    /// Format a concise human-readable log line for this page.
    ///
    /// The wording comes from the single [`SplitDecision`] display table
    /// (`action_label` + `log_detail`); this method only adds the page
    /// number and aspect ratio prefix.
    pub fn format_log(&self) -> String {
        format!(
            "Page {:>4}: {:<6}(ratio={:.2}, {})",
            self.page_number,
            self.decision.action_label(),
            self.aspect_ratio,
            self.decision.log_detail()
        )
    }
}

/// Combined document-level detection result (per-page decisions + writing direction).
#[derive(Debug, Clone)]
pub struct DocumentAnalysis {
    pub detections: Vec<PageDetection>,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
}

/// Per-page vertical vs horizontal text projection vote.
#[derive(Debug, Clone, Copy, Default)]
pub struct OrientationVote {
    pub vertical_score: f64,
    pub horizontal_score: f64,
    pub usable: bool,
}

/// Blankness statistics for a rectangular region of a grayscale page image.
#[derive(Debug, Clone, Copy)]
pub struct RegionBlankness {
    pub stddev: f64,
    pub dark_ratio: f64,
    pub is_blank: bool,
}

/// Number of leading pages sampled for visual writing-direction voting.
const DIRECTION_SAMPLE_LIMIT: usize = 6;

/// Run the full detection pipeline across all pages (including writing direction and exam-format heuristics).
pub fn analyze_document(
    doc: &Document,
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: &DetectorConfig,
) -> Result<DocumentAnalysis> {
    analyze_document_with_cancel(doc, pdf_bytes, metrics, config, None)
}

/// Like [`analyze_document`], checking `cancel` at page boundaries.
pub fn analyze_document_with_cancel(
    doc: &Document,
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: &DetectorConfig,
    cancel: Option<&AtomicBool>,
) -> Result<DocumentAnalysis> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    let has_manual_split_override = config.adaptive_gutter
        && config.page_overrides.values().any(|o| {
            matches!(
                o,
                PageOverride::ForceSplit
                    | PageOverride::ForceLeftOnly
                    | PageOverride::ForceRightOnly
                    | PageOverride::ForceSplitTopBottom
                    | PageOverride::ForceTopOnly
                    | PageOverride::ForceBottomOnly
            )
        });
    let needs_visual_spread = !config.no_visual
        && (config.drop_blank_pages
            || has_manual_split_override
            || (!config.no_split
                && (metrics.iter().any(|m| m.aspect_ratio() >= config.ratio)
                    || (0..metrics.len())
                        .any(|i| is_portrait_split_candidate(metrics, i, config)))));
    let metadata_direction = detect_direction_from_pdf_metadata(doc);
    let needs_visual_direction = !config.no_visual
        && config.direction_mode == DirectionMode::Auto
        && metadata_direction.is_none();

    let hayro_pdf = if needs_visual_spread || needs_visual_direction {
        Some(Pdf::new(pdf_bytes).map_err(|e| {
            PdfukeiError::VisualRender(format!("Failed to parse PDF for visual analysis: {e:?}"))
        })?)
    } else {
        None
    };

    let render_ctx = VisualRenderContext {
        pdf: hayro_pdf.as_ref(),
        interpreter: InterpreterSettings::default(),
        render: RenderSettings::default(),
        pixmap: PixmapSettings {
            x_scale: 1.0,
            y_scale: 1.0,
            ..Default::default()
        },
    };

    let per_page: Vec<Result<(PageDetection, OrientationVote)>> = metrics
        .par_iter()
        .enumerate()
        .map_init(RenderCache::new, |cache, (idx, m)| {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(PdfukeiError::CleanCancelled);
            }
            Ok(analyze_single_page(
                idx,
                metrics,
                m,
                config,
                &render_ctx,
                cache,
                needs_visual_direction,
            ))
        })
        .collect();

    let mut detections = Vec::with_capacity(per_page.len());
    let mut total_v = 0.0;
    let mut total_h = 0.0;
    let mut usable_pages = 0usize;

    for page_result in per_page {
        let (det, vote) = page_result?;
        detections.push(det);
        if vote.usable {
            total_v += vote.vertical_score;
            total_h += vote.horizontal_score;
            usable_pages += 1;
        }
    }

    let (detected_direction, auto_reason) = metadata_direction
        .unwrap_or_else(|| aggregate_direction_votes(total_v, total_h, usable_pages));

    let (effective_rtl, direction_reason) = match config.direction_mode {
        DirectionMode::Auto => (detected_direction.is_rtl(), auto_reason),
        DirectionMode::Rtl => (true, "手動指定: 右開き（右 → 左）".to_string()),
        DirectionMode::Ltr => (false, "手動指定: 左開き（左 → 右）".to_string()),
    };

    Ok(DocumentAnalysis {
        detections,
        detected_direction,
        effective_rtl,
        direction_reason,
    })
}

/// Long-side pixel cap for the detector's visual pass. Normal pages render at
/// 1px/pt; only pathologically large `/MediaBox` pages are downscaled so the
/// renderer never allocates or addresses out-of-range pixel coordinates.
const MAX_VISUAL_RENDER_DIM_PX: f32 = 2048.0;

struct VisualRenderContext<'a> {
    pdf: Option<&'a Pdf>,
    interpreter: InterpreterSettings,
    render: RenderSettings,
    pixmap: PixmapSettings,
}

impl<'a> VisualRenderContext<'a> {
    fn render_grayscale(
        &self,
        cache: &RenderCache<'a>,
        idx: usize,
    ) -> std::result::Result<(Vec<f64>, usize, usize), String> {
        let pdf = self.pdf.ok_or_else(|| "renderer unavailable".to_string())?;
        let pages = pdf.pages();
        let page = pages
            .get(idx)
            .ok_or_else(|| format!("page index {idx} out of range"))?;
        let (w_pt, h_pt) = page.render_dimensions();
        let max_side = w_pt.max(h_pt);
        let pixmap_settings = if max_side.is_finite() && max_side > MAX_VISUAL_RENDER_DIM_PX {
            let scale = (MAX_VISUAL_RENDER_DIM_PX / max_side).max(1.0 / max_side);
            PixmapSettings {
                x_scale: self.pixmap.x_scale * scale,
                y_scale: self.pixmap.y_scale * scale,
                ..self.pixmap
            }
        } else {
            self.pixmap
        };
        let pixmap = render(
            page,
            cache,
            &self.interpreter,
            &self.render,
            &pixmap_settings,
        );
        let width = pixmap.width() as usize;
        let height = pixmap.height() as usize;
        let gray = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice());
        Ok((gray, width, height))
    }
}

type RenderedGray = (Vec<f64>, usize, usize);

/// Decide whether a rendered page is blank (dropped) or kept when blank dropping is active.
fn blank_page_decision(
    rendered: Option<std::result::Result<RenderedGray, String>>,
    keep_reason: KeepReason,
) -> (SplitDecision, Option<RenderedGray>, bool) {
    match rendered {
        Some(Ok((gray, width, height))) => {
            let blank = analyze_region_blankness(&gray, width, height, 0.04, 0.96, 0.04, 0.96);
            if blank.is_blank {
                (
                    SplitDecision::DropPage(DropReason::BlankPage {
                        page_stddev: blank.stddev,
                    }),
                    Some((gray, width, height)),
                    true,
                )
            } else {
                (
                    SplitDecision::KeepSingle(keep_reason),
                    Some((gray, width, height)),
                    false,
                )
            }
        }
        _ => (SplitDecision::KeepSingle(keep_reason), None, false),
    }
}

/// Run gutter + half-blankness analysis for a spread, transposing for top-bottom pages.
fn analyze_spread_regions(
    gray: &[f64],
    width: usize,
    height: usize,
    transposed: bool,
    config: &DetectorConfig,
) -> (SplitDecision, Option<f64>, RegionBlankness, RegionBlankness) {
    let transposed_buf;
    let (buf, buf_w, buf_h) = if transposed {
        // Transposing turns a horizontal gutter into a vertical one so the
        // column-based analyzers work unchanged for top-bottom splits.
        transposed_buf = transpose_grayscale(gray, width, height);
        (&transposed_buf[..], height, width)
    } else {
        (gray, width, height)
    };
    let base_dec = if config.adaptive_gutter {
        analyze_grayscale_gutter_adaptive(buf, buf_w, buf_h, config.gutter_threshold)
    } else {
        analyze_grayscale_gutter(buf, buf_w, buf_h, config.gutter_threshold)
    };
    let split_frac = if config.adaptive_gutter && matches!(base_dec, SplitDecision::SplitSpread(_))
    {
        find_adaptive_gutter_split(buf, buf_w, buf_h, config.gutter_threshold)
    } else {
        None
    };
    let (first_blank, second_blank) = if config.adaptive_gutter {
        analyze_spread_halves_blankness_at(buf, buf_w, buf_h, split_frac.unwrap_or(0.5))
    } else {
        analyze_spread_halves_blankness(buf, buf_w, buf_h)
    };
    (base_dec, split_frac, first_blank, second_blank)
}

fn analyze_single_page<'a>(
    idx: usize,
    all_metrics: &[PageMetrics],
    metric: &PageMetrics,
    config: &DetectorConfig,
    render_ctx: &VisualRenderContext<'a>,
    cache: &RenderCache<'a>,
    needs_visual_direction: bool,
) -> (PageDetection, OrientationVote) {
    let aspect_ratio = metric.aspect_ratio();
    let override_val = config.page_overrides.get(&metric.page_number).copied();

    let mut rendered_gray: Option<(Vec<f64>, usize, usize)> = None;
    let mut whole_page_blank = false;
    let mut left_half_blank = false;
    let mut right_half_blank = false;
    let mut top_half_blank = false;
    let mut bottom_half_blank = false;
    let mut split_frac: Option<f64> = None;

    let auto_decision = if config.no_split {
        let rendered = (config.drop_blank_pages && !config.no_visual)
            .then(|| render_ctx.render_grayscale(cache, idx));
        let (decision, gray, blank) = blank_page_decision(rendered, KeepReason::SplitDisabled);
        rendered_gray = gray;
        whole_page_blank = blank;
        decision
    } else if is_portrait_split_candidate(all_metrics, idx, config) {
        if config.no_visual {
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly)
        } else {
            match render_ctx.render_grayscale(cache, idx) {
                Ok((gray, w, h)) => {
                    let (base_dec, local_split_frac, top_blank, bottom_blank) =
                        analyze_spread_regions(&gray, w, h, true, config);
                    split_frac = local_split_frac;
                    top_half_blank = top_blank.is_blank;
                    bottom_half_blank = bottom_blank.is_blank;
                    let refined = refine_wide_page_decision(
                        base_dec,
                        config.drop_blank_pages,
                        top_blank,
                        bottom_blank,
                        &mut whole_page_blank,
                    );
                    rendered_gray = Some((gray, w, h));
                    transposed_to_top_bottom(refined)
                }
                Err(message) => SplitDecision::KeepSingle(KeepReason::RenderError { message }),
            }
        }
    } else if aspect_ratio < config.ratio {
        let rendered = (config.drop_blank_pages && !config.no_visual)
            .then(|| render_ctx.render_grayscale(cache, idx));
        let (decision, gray, blank) =
            blank_page_decision(rendered, KeepReason::AspectRatioBelowThreshold);
        rendered_gray = gray;
        whole_page_blank = blank;
        decision
    } else if config.no_visual {
        SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)
    } else {
        match render_ctx.render_grayscale(cache, idx) {
            Ok((gray, w, h)) => {
                let (base_dec, local_split_frac, l_blank, r_blank) =
                    analyze_spread_regions(&gray, w, h, false, config);
                split_frac = local_split_frac;
                left_half_blank = l_blank.is_blank;
                right_half_blank = r_blank.is_blank;

                let final_dec = refine_wide_page_decision(
                    base_dec,
                    config.drop_blank_pages,
                    l_blank,
                    r_blank,
                    &mut whole_page_blank,
                );
                rendered_gray = Some((gray, w, h));
                final_dec
            }
            Err(message) => SplitDecision::KeepSingle(KeepReason::RenderError { message }),
        }
    };

    let mut vote = OrientationVote::default();
    if needs_visual_direction && idx < DIRECTION_SAMPLE_LIMIT {
        let skip_for_dir = whole_page_blank
            || matches!(
                auto_decision,
                SplitDecision::KeepSingle(
                    KeepReason::BlankPage { .. } | KeepReason::AnswerSheetGrid { .. }
                ) | SplitDecision::DropPage(_)
            );
        if !skip_for_dir {
            if rendered_gray.is_none()
                && let Ok(r) = render_ctx.render_grayscale(cache, idx)
            {
                rendered_gray = Some(r);
            }
            if let Some((ref gray, w, h)) = rendered_gray {
                let is_spread = matches!(
                    auto_decision,
                    SplitDecision::SplitSpread(_)
                        | SplitDecision::KeepLeftOnly(_)
                        | SplitDecision::KeepRightOnly(_)
                );
                vote = analyze_writing_direction_vote(gray, w, h, is_spread);
            }
        }
    }

    let decision = apply_manual_override(override_val, &auto_decision);

    if config.adaptive_gutter
        && !config.no_visual
        && split_frac.is_none()
        && matches!(
            decision,
            SplitDecision::SplitSpread(_)
                | SplitDecision::KeepLeftOnly(_)
                | SplitDecision::KeepRightOnly(_)
                | SplitDecision::SplitVerticalSpread(_)
                | SplitDecision::KeepTopOnly(_)
                | SplitDecision::KeepBottomOnly(_)
        )
    {
        if rendered_gray.is_none()
            && let Ok(r) = render_ctx.render_grayscale(cache, idx)
        {
            rendered_gray = Some(r);
        }
        if let Some((ref gray, w, h)) = rendered_gray {
            split_frac = if decision.axis() == crate::geometry::SplitAxis::TopBottom {
                // Transposing turns the horizontal gutter into a vertical one, so the
                // existing column-based search yields the fraction from the top edge.
                let transposed = transpose_grayscale(gray, w, h);
                find_adaptive_gutter_split(&transposed, h, w, config.gutter_threshold)
            } else {
                find_adaptive_gutter_split(gray, w, h, config.gutter_threshold)
            };
        }
    }

    (
        PageDetection {
            page_number: metric.page_number,
            aspect_ratio,
            decision,
            auto_decision,
            manual_override: override_val,
            whole_page_blank,
            left_half_blank,
            right_half_blank,
            top_half_blank,
            bottom_half_blank,
            split_frac,
        },
        vote,
    )
}

fn refine_wide_page_decision(
    base: SplitDecision,
    drop_blank_pages: bool,
    left_blank: RegionBlankness,
    right_blank: RegionBlankness,
    whole_page_blank: &mut bool,
) -> SplitDecision {
    match base {
        SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev }) => {
            *whole_page_blank = true;
            if drop_blank_pages {
                SplitDecision::DropPage(DropReason::BlankPage { page_stddev })
            } else {
                SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev })
            }
        }
        SplitDecision::SplitSpread(reason) if drop_blank_pages => {
            match (left_blank.is_blank, right_blank.is_blank) {
                (true, true) => {
                    *whole_page_blank = true;
                    SplitDecision::DropPage(DropReason::BlankPage {
                        page_stddev: left_blank.stddev.max(right_blank.stddev),
                    })
                }
                (false, true) => SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank {
                    blank_half_stddev: right_blank.stddev,
                }),
                (true, false) => SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank {
                    blank_half_stddev: left_blank.stddev,
                }),
                (false, false) => SplitDecision::SplitSpread(reason),
            }
        }
        other => other,
    }
}

fn apply_manual_override(
    override_val: Option<PageOverride>,
    auto_decision: &SplitDecision,
) -> SplitDecision {
    match override_val {
        Some(PageOverride::ForceSplit) => SplitDecision::SplitSpread(SplitReason::ManualOverride),
        Some(PageOverride::ForceKeep) => SplitDecision::KeepSingle(KeepReason::ManualOverride),
        Some(PageOverride::ForceLeftOnly) => {
            SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceRightOnly) => {
            SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceDrop) => SplitDecision::DropPage(DropReason::ManualOverride),
        Some(PageOverride::ForceSplitTopBottom) => {
            SplitDecision::SplitVerticalSpread(SplitReason::ManualOverride)
        }
        Some(PageOverride::ForceTopOnly) => {
            SplitDecision::KeepTopOnly(HalfKeepReason::ManualOverride)
        }
        Some(PageOverride::ForceBottomOnly) => {
            SplitDecision::KeepBottomOnly(HalfKeepReason::ManualOverride)
        }
        None => auto_decision.clone(),
    }
}

#[cfg(test)]
mod portrait_candidate_tests {
    use super::*;

    fn pm(n: usize, w: f64, h: f64) -> PageMetrics {
        PageMetrics {
            page_number: n,
            display_width: w,
            display_height: h,
        }
    }

    fn solo(w: f64, h: f64, config: &DetectorConfig) -> bool {
        is_portrait_split_candidate(&[pm(1, w, h)], 0, config)
    }

    #[test]
    fn size_and_ratio_boundaries_in_auto_mode() {
        let c = DetectorConfig::default();
        // Standalone pages that must stay single.
        for (w, h) in [
            (595.0, 842.0),  // A4
            (516.0, 729.0),  // B5
            (612.0, 792.0),  // Letter
            (612.0, 1008.0), // US Legal: long side passes, short side does not
            (200.0, 280.0),  // small memo
            (800.0, 800.0),  // square: left/right wins
            (300.0, 551.0),  // ratio 1.84
        ] {
            assert!(!solo(w, h, &c), "{w}x{h} must not be a candidate");
        }
        // Standalone pages that qualify.
        for (w, h) in [
            (729.0, 1032.0), // B4
            (842.0, 1191.0), // A3
            (792.0, 1224.0), // Tabloid
            (300.0, 556.0),  // ratio 1.853
        ] {
            assert!(solo(w, h, &c), "{w}x{h} must be a candidate");
        }
    }

    #[test]
    fn same_file_half_size_match_uses_fifteen_percent_tolerance() {
        let c = DetectorConfig::default();
        // Double-size page next to an A4-landscape-sized sibling (w x h/2 = 595 x 421).
        let pages = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0)];
        assert!(is_portrait_split_candidate(&pages, 0, &c));
        // Rotated sibling (h/2 x w).
        let pages = [pm(1, 595.0, 842.0), pm(2, 421.0, 595.0)];
        assert!(is_portrait_split_candidate(&pages, 0, &c));
        // Just inside / outside +-15% of the half height (421).
        let inside = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0 * 1.14)];
        assert!(is_portrait_split_candidate(&inside, 0, &c));
        let outside = [pm(1, 595.0, 842.0), pm(2, 595.0, 421.0 * 1.2)];
        assert!(!is_portrait_split_candidate(&outside, 0, &c));
        // A page never matches itself.
        assert!(!is_portrait_split_candidate(&[pm(1, 595.0, 842.0)], 0, &c));
    }

    #[test]
    fn axis_mode_and_no_visual_gate_candidates() {
        let a4 = pm(1, 595.0, 842.0);
        let lr = DetectorConfig {
            split_axis: SplitAxisMode::LeftRight,
            ..DetectorConfig::default()
        };
        assert!(!is_portrait_split_candidate(
            &[pm(1, 842.0, 1191.0)],
            0,
            &lr
        ));
        let tb = DetectorConfig {
            split_axis: SplitAxisMode::TopBottom,
            ..DetectorConfig::default()
        };
        assert!(is_portrait_split_candidate(&[a4], 0, &tb));
        let auto_no_visual = DetectorConfig {
            no_visual: true,
            ..DetectorConfig::default()
        };
        assert!(!is_portrait_split_candidate(
            &[pm(1, 842.0, 1191.0)],
            0,
            &auto_no_visual
        ));
        let tb_no_visual = DetectorConfig {
            no_visual: true,
            split_axis: SplitAxisMode::TopBottom,
            ..DetectorConfig::default()
        };
        assert!(is_portrait_split_candidate(&[a4], 0, &tb_no_visual));
    }

    #[test]
    fn transposed_decisions_map_left_to_top_and_right_to_bottom() {
        let half = HalfKeepReason::OtherHalfBlank {
            blank_half_stddev: 1.0,
        };
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::KeepLeftOnly(half.clone())),
            SplitDecision::KeepTopOnly(half.clone())
        );
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::KeepRightOnly(half.clone())),
            SplitDecision::KeepBottomOnly(half)
        );
        assert_eq!(
            transposed_to_top_bottom(SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)),
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly)
        );
    }
}

#[cfg(test)]
mod analysis_rule_tests {
    use super::*;

    fn synthetic_spread_gray() -> (Vec<f64>, usize, usize) {
        let w = 200;
        let h = 100;
        let mut gray = vec![250.0; w * h];
        for y in 0..h {
            for x in 96..104 {
                gray[y * w + x] = 140.0;
            }
        }
        for y in 15..85 {
            for x in 10..85 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
            for x in 115..190 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
        }
        (gray, w, h)
    }

    fn assert_region_eq(a: RegionBlankness, b: RegionBlankness) {
        assert!((a.stddev - b.stddev).abs() < 1e-9, "{a:?} vs {b:?}");
        assert!(
            (a.dark_ratio - b.dark_ratio).abs() < 1e-12,
            "{a:?} vs {b:?}"
        );
        assert_eq!(a.is_blank, b.is_blank, "{a:?} vs {b:?}");
    }

    #[test]
    fn blank_page_decision_drops_blank_and_keeps_non_blank_or_error() {
        let (w, h) = (100usize, 80usize);
        let white = vec![255.0; w * h];
        let (decision, gray, blank) =
            blank_page_decision(Some(Ok((white, w, h))), KeepReason::SplitDisabled);
        assert!(matches!(
            decision,
            SplitDecision::DropPage(DropReason::BlankPage { .. })
        ));
        assert!(blank);
        assert!(gray.is_some());

        let gradient: Vec<f64> = (0..w * h).map(|i| (i % w) as f64 * 2.5).collect();
        let (decision, gray, blank) = blank_page_decision(
            Some(Ok((gradient, w, h))),
            KeepReason::AspectRatioBelowThreshold,
        );
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
        );
        assert!(!blank);
        assert!(gray.is_some());

        let (decision, gray, blank) = blank_page_decision(
            Some(Err("render failed".to_string())),
            KeepReason::AspectRatioBelowThreshold,
        );
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
        );
        assert!(!blank);
        assert!(gray.is_none());

        let (decision, gray, blank) = blank_page_decision(None, KeepReason::SplitDisabled);
        assert_eq!(
            decision,
            SplitDecision::KeepSingle(KeepReason::SplitDisabled)
        );
        assert!(!blank);
        assert!(gray.is_none());
    }

    #[test]
    fn spread_regions_match_between_lr_and_transposed_tb_inputs() {
        let (wide, w, h) = synthetic_spread_gray();
        let tall = transpose_grayscale(&wide, w, h); // dimensions: h wide x w tall
        let config = DetectorConfig {
            adaptive_gutter: true,
            ..DetectorConfig::default()
        };

        let (lr_dec, lr_frac, lr_a, lr_b) = analyze_spread_regions(&wide, w, h, false, &config);
        let (tb_dec, tb_frac, tb_a, tb_b) = analyze_spread_regions(&tall, h, w, true, &config);

        assert!(
            matches!(lr_dec, SplitDecision::SplitSpread(_)),
            "{lr_dec:?}"
        );
        assert_eq!(lr_dec, tb_dec);
        assert_eq!(lr_frac, tb_frac);
        assert_region_eq(lr_a, tb_a);
        assert_region_eq(lr_b, tb_b);
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    #[test]
    fn analyze_document_with_cancel_stops_when_flag_is_set() {
        let flag = AtomicBool::new(true);
        let err = analyze_document_with_cancel(
            &Document::new(),
            Arc::new(Vec::new()),
            &[],
            &DetectorConfig::default(),
            Some(&flag),
        )
        .unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));
        let flag_false = AtomicBool::new(false);
        let analysis = analyze_document_with_cancel(
            &Document::new(),
            Arc::new(Vec::new()),
            &[],
            &DetectorConfig {
                no_visual: true,
                ..DetectorConfig::default()
            },
            Some(&flag_false),
        )
        .unwrap();
        assert!(analysis.detections.is_empty());
    }
}
