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

/// Metadata for a single [`SplitDecision`] variant/reason combination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionMeta {
    pub action_code: &'static str,
    pub action_label: &'static str,
    pub reason_code: &'static str,
    pub log_detail: String,
    pub reason_text: String,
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

    /// Single-source metadata for every decision/reason combination.
    ///
    /// All public display/reason accessors below delegate to this one
    /// exhaustive table so a new variant or reason fails to compile until its
    /// metadata is defined exactly once.
    pub fn meta(&self) -> DecisionMeta {
        match self {
            Self::KeepSingle(KeepReason::AspectRatioBelowThreshold) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_ratio",
                log_detail: "below threshold".to_string(),
                reason_text: "単ページ維持（アスペクト比がしきい値未満）".to_string(),
            },
            Self::KeepSingle(KeepReason::SplitDisabled) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_no_split",
                log_detail: "split disabled".to_string(),
                reason_text: "単ページ維持（分割無効指定）".to_string(),
            },
            Self::KeepSingle(KeepReason::BlankPage { page_stddev }) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_blank",
                log_detail: format!("blank page: stddev={page_stddev:.2}"),
                reason_text: format!("単ページ維持（白紙判定: 全体σ={page_stddev:.1}）"),
            },
            Self::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev,
                page_stddev,
            }) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_figure",
                log_detail: format!(
                    "content across center: min_col_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
                ),
                reason_text: format!(
                    "横長図表として維持（中央に描画あり: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
                ),
            },
            Self::KeepSingle(KeepReason::AnswerSheetGrid {
                empty_cells,
                empty_area_pct,
                crossing_lines,
            }) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_answer_sheet",
                log_detail: format!(
                    "answer sheet/grid detected: empty_cells={empty_cells} ({empty_area_pct:.1}%), crossing={crossing_lines}"
                ),
                reason_text: format!(
                    "解答用紙・グリッド構造を検出（空枠={empty_cells}個・{empty_area_pct:.1}%, 中央横断={crossing_lines}）"
                ),
            },
            Self::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols,
                required_cols,
            }) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_narrow_gap",
                log_detail: format!("narrow center gap: {contiguous_cols}px < {required_cols}px"),
                reason_text: format!(
                    "単ページ維持（中央の白隙間が狭いためノド対象外: {contiguous_cols}px < {required_cols}px）"
                ),
            },
            Self::KeepSingle(KeepReason::ManualOverride) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_manual",
                log_detail: "manual override".to_string(),
                reason_text: "手動指定により単ページ維持".to_string(),
            },
            Self::KeepSingle(KeepReason::RenderError { message }) => DecisionMeta {
                action_code: "keep",
                action_label: "KEEP",
                reason_code: "keep_error",
                log_detail: format!("visual render failed: {message}"),
                reason_text: format!("単ページ維持（レンダリング失敗: {message}）"),
            },
            Self::SplitSpread(SplitReason::AspectRatioOnly) => DecisionMeta {
                action_code: "split",
                action_label: "SPLIT",
                reason_code: "split_ratio",
                log_detail: "visual check skipped".to_string(),
                reason_text: "見開き分割（アスペクト比判定のみ）".to_string(),
            },
            Self::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => DecisionMeta {
                action_code: "split",
                action_label: "SPLIT",
                reason_code: "split_gutter",
                log_detail: format!(
                    "gutter detected: min_col_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
                ),
                reason_text: format!(
                    "見開き分割（ノド検出: 最小列σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
                ),
            },
            Self::SplitSpread(SplitReason::ManualOverride) => DecisionMeta {
                action_code: "split",
                action_label: "SPLIT",
                reason_code: "split_manual",
                log_detail: "manual override".to_string(),
                reason_text: "手動指定により2分割".to_string(),
            },
            Self::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                DecisionMeta {
                    action_code: "left",
                    action_label: "LEFT",
                    reason_code: "left_blank_right",
                    log_detail: format!("right half nearly blank: stddev={blank_half_stddev:.2}"),
                    reason_text: format!(
                        "左ページのみ出力（右半分がほぼ白紙: σ={blank_half_stddev:.1}）"
                    ),
                }
            }
            Self::KeepLeftOnly(HalfKeepReason::ManualOverride) => DecisionMeta {
                action_code: "left",
                action_label: "LEFT",
                reason_code: "left_manual",
                log_detail: "manual override: drop right".to_string(),
                reason_text: "手動指定により左半分のみ出力（右半分を削除）".to_string(),
            },
            Self::KeepRightOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                DecisionMeta {
                    action_code: "right",
                    action_label: "RIGHT",
                    reason_code: "right_blank_left",
                    log_detail: format!("left half nearly blank: stddev={blank_half_stddev:.2}"),
                    reason_text: format!(
                        "右ページのみ出力（左半分がほぼ白紙: σ={blank_half_stddev:.1}）"
                    ),
                }
            }
            Self::KeepRightOnly(HalfKeepReason::ManualOverride) => DecisionMeta {
                action_code: "right",
                action_label: "RIGHT",
                reason_code: "right_manual",
                log_detail: "manual override: drop left".to_string(),
                reason_text: "手動指定により右半分のみ出力（左半分を削除）".to_string(),
            },
            Self::DropPage(DropReason::BlankPage { page_stddev }) => DecisionMeta {
                action_code: "drop",
                action_label: "DROP",
                reason_code: "drop_blank",
                log_detail: format!("nearly blank page: stddev={page_stddev:.2}"),
                reason_text: format!("ほぼ白紙のためページ削除（全体σ={page_stddev:.1}）"),
            },
            Self::DropPage(DropReason::ManualOverride) => DecisionMeta {
                action_code: "drop",
                action_label: "DROP",
                reason_code: "drop_manual",
                log_detail: "manual override".to_string(),
                reason_text: "手動指定によりページ削除".to_string(),
            },
            Self::SplitVerticalSpread(SplitReason::AspectRatioOnly) => DecisionMeta {
                action_code: "split_tb",
                action_label: "SPLITV",
                reason_code: "split_tb_ratio",
                log_detail: "visual check skipped".to_string(),
                reason_text: "上下見開き分割（アスペクト比判定のみ）".to_string(),
            },
            Self::SplitVerticalSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => DecisionMeta {
                action_code: "split_tb",
                action_label: "SPLITV",
                reason_code: "split_tb_gutter",
                log_detail: format!(
                    "horizontal gutter detected: min_row_stddev={min_col_stddev:.2}, page_stddev={page_stddev:.2}"
                ),
                reason_text: format!(
                    "上下見開き分割（水平ノド検出: 最小行σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）"
                ),
            },
            Self::SplitVerticalSpread(SplitReason::ManualOverride) => DecisionMeta {
                action_code: "split_tb",
                action_label: "SPLITV",
                reason_code: "split_tb_manual",
                log_detail: "manual override".to_string(),
                reason_text: "手動指定により上下2分割".to_string(),
            },
            Self::KeepTopOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                DecisionMeta {
                    action_code: "top",
                    action_label: "TOP",
                    reason_code: "top_blank_bottom",
                    log_detail: format!("bottom half nearly blank: stddev={blank_half_stddev:.2}"),
                    reason_text: format!(
                        "上ページのみ出力（下半分がほぼ白紙: σ={blank_half_stddev:.1}）"
                    ),
                }
            }
            Self::KeepTopOnly(HalfKeepReason::ManualOverride) => DecisionMeta {
                action_code: "top",
                action_label: "TOP",
                reason_code: "top_manual",
                log_detail: "manual override: drop bottom".to_string(),
                reason_text: "手動指定により上半分のみ出力（下半分を削除）".to_string(),
            },
            Self::KeepBottomOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                DecisionMeta {
                    action_code: "bottom",
                    action_label: "BOTTOM",
                    reason_code: "bottom_blank_top",
                    log_detail: format!("top half nearly blank: stddev={blank_half_stddev:.2}"),
                    reason_text: format!(
                        "下ページのみ出力（上半分がほぼ白紙: σ={blank_half_stddev:.1}）"
                    ),
                }
            }
            Self::KeepBottomOnly(HalfKeepReason::ManualOverride) => DecisionMeta {
                action_code: "bottom",
                action_label: "BOTTOM",
                reason_code: "bottom_manual",
                log_detail: "manual override: drop top".to_string(),
                reason_text: "手動指定により下半分のみ出力（上半分を削除）".to_string(),
            },
        }
    }

    /// Machine-readable action code (`"split"`, `"keep"`, `"left"`, `"right"`, or `"drop"`).
    pub fn action_code(&self) -> &'static str {
        self.meta().action_code
    }

    /// Fixed-width English action label used in CLI log lines (single source).
    pub fn action_label(&self) -> &'static str {
        self.meta().action_label
    }

    /// Variable detail fragment of the CLI log line (single source; the page
    /// number and aspect ratio prefix is composed by `PageDetection::format_log`).
    pub fn log_detail(&self) -> String {
        self.meta().log_detail
    }

    /// Stable machine-readable reason code (single source shared by the GUI
    /// preview, the JSON inspection contract, and agents).
    pub fn reason_code(&self) -> &'static str {
        self.meta().reason_code
    }

    /// Human-readable Japanese explanation (single source shared by the GUI
    /// preview and the JSON inspection contract).
    pub fn reason_text(&self) -> String {
        self.meta().reason_text
    }
}

/// Aggregate decision counts shared by dry-run inspection and real splitting.
///
/// Definitions:
/// - `split_count`: decisions that split a page in two ([`SplitDecision::should_split`]).
/// - `dropped_count`: `DropPage` plus single-half-kept decisions
///   (`KeepLeftOnly` / `KeepRightOnly` / `KeepTopOnly` / `KeepBottomOnly`).
/// - `output_pages`: sum of [`SplitDecision::output_page_count`] (`0` for
///   `DropPage`, `1` for `KeepSingle` and `Keep*Only`, `2` for split decisions).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecisionCounts {
    pub split_count: usize,
    pub dropped_count: usize,
    pub output_pages: usize,
}

impl DecisionCounts {
    /// Aggregate counts from a sequence of decisions.
    pub fn from_decisions<'a>(decisions: impl IntoIterator<Item = &'a SplitDecision>) -> Self {
        let mut counts = Self::default();
        for decision in decisions {
            counts.add(decision);
        }
        counts
    }

    /// Accumulate a single decision.
    ///
    /// The exhaustive `match` below is the single source of truth for which
    /// decisions count as dropped; adding a [`SplitDecision`] variant fails to
    /// compile here until it is classified explicitly.
    pub fn add(&mut self, decision: &SplitDecision) {
        if decision.should_split() {
            self.split_count += 1;
        }
        let dropped = match decision {
            SplitDecision::DropPage(_)
            | SplitDecision::KeepLeftOnly(_)
            | SplitDecision::KeepRightOnly(_)
            | SplitDecision::KeepTopOnly(_)
            | SplitDecision::KeepBottomOnly(_) => true,
            SplitDecision::KeepSingle(_)
            | SplitDecision::SplitSpread(_)
            | SplitDecision::SplitVerticalSpread(_) => false,
        };
        if dropped {
            self.dropped_count += 1;
        }
        self.output_pages += decision.output_page_count();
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
    /// Aggregate [`DecisionCounts`] across a slice of detections using the
    /// shared exhaustive counting table.
    pub fn decision_counts(detections: &[PageDetection]) -> DecisionCounts {
        DecisionCounts::from_decisions(detections.iter().map(|detection| &detection.decision))
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(label: &str) -> SplitDecision {
        match label {
            "keep_single" => SplitDecision::KeepSingle(KeepReason::ManualOverride),
            "split_spread" => SplitDecision::SplitSpread(SplitReason::ManualOverride),
            "keep_left" => SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride),
            "keep_right" => SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride),
            "drop_page" => SplitDecision::DropPage(DropReason::ManualOverride),
            "split_vertical" => SplitDecision::SplitVerticalSpread(SplitReason::ManualOverride),
            "keep_top" => SplitDecision::KeepTopOnly(HalfKeepReason::ManualOverride),
            "keep_bottom" => SplitDecision::KeepBottomOnly(HalfKeepReason::ManualOverride),
            other => panic!("unknown decision label: {other}"),
        }
    }

    fn single_counts(decision: &SplitDecision) -> DecisionCounts {
        DecisionCounts::from_decisions(std::iter::once(decision))
    }

    #[test]
    fn decision_counts_pin_every_variant() {
        let cases = [
            // label, split_count, dropped_count, output_pages
            ("keep_single", 0, 0, 1),
            ("split_spread", 1, 0, 2),
            ("keep_left", 0, 1, 1),
            ("keep_right", 0, 1, 1),
            ("drop_page", 0, 1, 0),
            ("split_vertical", 1, 0, 2),
            ("keep_top", 0, 1, 1),
            ("keep_bottom", 0, 1, 1),
        ];
        for (label, split_count, dropped_count, output_pages) in cases {
            let decision = decision(label);
            let counts = single_counts(&decision);
            assert_eq!(
                counts,
                DecisionCounts {
                    split_count,
                    dropped_count,
                    output_pages,
                },
                "variant {label}"
            );
            assert_eq!(counts.split_count, usize::from(decision.should_split()));
            assert_eq!(counts.output_pages, decision.output_page_count());
        }
    }

    #[test]
    fn decision_counts_mixed_half_keep_and_drop_page() {
        let decisions = [
            decision("keep_single"),
            decision("split_spread"),
            decision("keep_left"),
            decision("keep_right"),
            decision("drop_page"),
            decision("split_vertical"),
            decision("keep_top"),
            decision("keep_bottom"),
        ];
        let counts = DecisionCounts::from_decisions(decisions.iter());
        assert_eq!(
            counts,
            DecisionCounts {
                split_count: 2,
                dropped_count: 5,
                output_pages: 9,
            }
        );
    }

    #[test]
    fn decision_counts_boundaries_empty_and_all_dropped() {
        assert_eq!(
            DecisionCounts::from_decisions(std::iter::empty()),
            DecisionCounts::default()
        );

        let all_dropped = [
            decision("drop_page"),
            decision("drop_page"),
            decision("keep_left"),
            decision("keep_bottom"),
        ];
        assert_eq!(
            DecisionCounts::from_decisions(all_dropped.iter()),
            DecisionCounts {
                split_count: 0,
                dropped_count: 4,
                output_pages: 2,
            }
        );
    }

    #[test]
    fn page_detection_decision_counts_uses_only_active_decision() {
        let make = |page_number, decision: SplitDecision| PageDetection {
            page_number,
            aspect_ratio: 1.5,
            auto_decision: SplitDecision::SplitSpread(SplitReason::AspectRatioOnly),
            decision,
            manual_override: None,
            whole_page_blank: false,
            left_half_blank: false,
            right_half_blank: false,
            top_half_blank: false,
            bottom_half_blank: false,
            split_frac: None,
        };
        let detections = vec![
            make(1, decision("keep_single")),
            make(2, decision("keep_right")),
            make(3, decision("drop_page")),
        ];
        assert_eq!(
            PageDetection::decision_counts(&detections),
            DecisionCounts {
                split_count: 0,
                dropped_count: 2,
                output_pages: 2,
            }
        );
    }
}
