//! Detection decision types and single-source display/reason formatting table.

use super::options::PageOverride;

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
