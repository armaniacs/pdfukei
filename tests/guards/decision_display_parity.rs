//! Parity guard for C3: decision display outputs must stay byte-identical.
//!
//! Step 1 pins the current `format_log` output for every `SplitDecision`
//! variant (runs GREEN before the refactor). Step 2 (reason_code /
//! reason_text on `SplitDecision`) is added after, and must match the same
//! golden values once the single table lands in `detector`.

use pdfukei::detector::{
    DropReason, HalfKeepReason, KeepReason, PageDetection, SplitDecision, SplitReason,
};

fn detection(decision: SplitDecision) -> PageDetection {
    PageDetection {
        page_number: 7,
        aspect_ratio: 1.67,
        decision: decision.clone(),
        auto_decision: decision,
        manual_override: None,
        whole_page_blank: false,
        left_half_blank: false,
        right_half_blank: false,
        top_half_blank: false,
        bottom_half_blank: false,
        split_frac: None,
    }
}

fn all_cases() -> Vec<(SplitDecision, &'static str)> {
    vec![
        (
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold),
            "Page    7: KEEP  (ratio=1.67, below threshold)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::SplitDisabled),
            "Page    7: KEEP  (ratio=1.67, split disabled)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev: 1.5 }),
            "Page    7: KEEP  (ratio=1.67, blank page: stddev=1.50)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "Page    7: KEEP  (ratio=1.67, content across center: min_col_stddev=0.50, page_stddev=1.50)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
                empty_cells: 38,
                empty_area_pct: 23.2,
                crossing_lines: 0,
            }),
            "Page    7: KEEP  (ratio=1.67, answer sheet/grid detected: empty_cells=38 (23.2%), crossing=0)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols: 2,
                required_cols: 4,
            }),
            "Page    7: KEEP  (ratio=1.67, narrow center gap: 2px < 4px)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::ManualOverride),
            "Page    7: KEEP  (ratio=1.67, manual override)",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::RenderError {
                message: "boom".to_string(),
            }),
            "Page    7: KEEP  (ratio=1.67, visual render failed: boom)",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::AspectRatioOnly),
            "Page    7: SPLIT (ratio=1.67, visual check skipped)",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "Page    7: SPLIT (ratio=1.67, gutter detected: min_col_stddev=0.50, page_stddev=1.50)",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::ManualOverride),
            "Page    7: SPLIT (ratio=1.67, manual override)",
        ),
        (
            SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "Page    7: LEFT  (ratio=1.67, right half nearly blank: stddev=0.80)",
        ),
        (
            SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride),
            "Page    7: LEFT  (ratio=1.67, manual override: drop right)",
        ),
        (
            SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "Page    7: RIGHT (ratio=1.67, left half nearly blank: stddev=0.80)",
        ),
        (
            SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride),
            "Page    7: RIGHT (ratio=1.67, manual override: drop left)",
        ),
        (
            SplitDecision::DropPage(DropReason::BlankPage { page_stddev: 1.5 }),
            "Page    7: DROP  (ratio=1.67, nearly blank page: stddev=1.50)",
        ),
        (
            SplitDecision::DropPage(DropReason::ManualOverride),
            "Page    7: DROP  (ratio=1.67, manual override)",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly),
            "Page    7: SPLITV(ratio=1.67, visual check skipped)",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::VisualGutter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "Page    7: SPLITV(ratio=1.67, horizontal gutter detected: min_row_stddev=0.50, page_stddev=1.50)",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::ManualOverride),
            "Page    7: SPLITV(ratio=1.67, manual override)",
        ),
        (
            SplitDecision::KeepTopOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "Page    7: TOP   (ratio=1.67, bottom half nearly blank: stddev=0.80)",
        ),
        (
            SplitDecision::KeepTopOnly(HalfKeepReason::ManualOverride),
            "Page    7: TOP   (ratio=1.67, manual override: drop bottom)",
        ),
        (
            SplitDecision::KeepBottomOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "Page    7: BOTTOM(ratio=1.67, top half nearly blank: stddev=0.80)",
        ),
        (
            SplitDecision::KeepBottomOnly(HalfKeepReason::ManualOverride),
            "Page    7: BOTTOM(ratio=1.67, manual override: drop top)",
        ),
    ]
}

#[test]
fn format_log_output_is_pinned_for_every_variant() {
    for (decision, expected) in all_cases() {
        assert_eq!(detection(decision).format_log(), expected);
    }
}

fn code_and_text_cases() -> Vec<(SplitDecision, &'static str, &'static str)> {
    vec![
        (
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold),
            "keep_ratio",
            "単ページ維持（アスペクト比がしきい値未満）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::SplitDisabled),
            "keep_no_split",
            "単ページ維持（分割無効指定）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev: 1.5 }),
            "keep_blank",
            "単ページ維持（白紙判定: 全体σ=1.5）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "keep_figure",
            "横長図表として維持（中央に描画あり: 最小列σ=0.5, 全体σ=1.5）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
                empty_cells: 38,
                empty_area_pct: 23.2,
                crossing_lines: 0,
            }),
            "keep_answer_sheet",
            "解答用紙・グリッド構造を検出（空枠=38個・23.2%, 中央横断=0）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols: 2,
                required_cols: 4,
            }),
            "keep_narrow_gap",
            "単ページ維持（中央の白隙間が狭いためノド対象外: 2px < 4px）",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::ManualOverride),
            "keep_manual",
            "手動指定により単ページ維持",
        ),
        (
            SplitDecision::KeepSingle(KeepReason::RenderError {
                message: "boom".to_string(),
            }),
            "keep_error",
            "単ページ維持（レンダリング失敗: boom）",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::AspectRatioOnly),
            "split_ratio",
            "見開き分割（アスペクト比判定のみ）",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "split_gutter",
            "見開き分割（ノド検出: 最小列σ=0.5, 全体σ=1.5）",
        ),
        (
            SplitDecision::SplitSpread(SplitReason::ManualOverride),
            "split_manual",
            "手動指定により2分割",
        ),
        (
            SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "left_blank_right",
            "左ページのみ出力（右半分がほぼ白紙: σ=0.8）",
        ),
        (
            SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride),
            "left_manual",
            "手動指定により左半分のみ出力（右半分を削除）",
        ),
        (
            SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "right_blank_left",
            "右ページのみ出力（左半分がほぼ白紙: σ=0.8）",
        ),
        (
            SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride),
            "right_manual",
            "手動指定により右半分のみ出力（左半分を削除）",
        ),
        (
            SplitDecision::DropPage(DropReason::BlankPage { page_stddev: 1.5 }),
            "drop_blank",
            "ほぼ白紙のためページ削除（全体σ=1.5）",
        ),
        (
            SplitDecision::DropPage(DropReason::ManualOverride),
            "drop_manual",
            "手動指定によりページ削除",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::AspectRatioOnly),
            "split_tb_ratio",
            "上下見開き分割（アスペクト比判定のみ）",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::VisualGutter {
                min_col_stddev: 0.5,
                page_stddev: 1.5,
            }),
            "split_tb_gutter",
            "上下見開き分割（水平ノド検出: 最小行σ=0.5, 全体σ=1.5）",
        ),
        (
            SplitDecision::SplitVerticalSpread(SplitReason::ManualOverride),
            "split_tb_manual",
            "手動指定により上下2分割",
        ),
        (
            SplitDecision::KeepTopOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "top_blank_bottom",
            "上ページのみ出力（下半分がほぼ白紙: σ=0.8）",
        ),
        (
            SplitDecision::KeepTopOnly(HalfKeepReason::ManualOverride),
            "top_manual",
            "手動指定により上半分のみ出力（下半分を削除）",
        ),
        (
            SplitDecision::KeepBottomOnly(HalfKeepReason::OtherHalfBlank {
                blank_half_stddev: 0.8,
            }),
            "bottom_blank_top",
            "下ページのみ出力（上半分がほぼ白紙: σ=0.8）",
        ),
        (
            SplitDecision::KeepBottomOnly(HalfKeepReason::ManualOverride),
            "bottom_manual",
            "手動指定により下半分のみ出力（上半分を削除）",
        ),
    ]
}

#[test]
fn single_table_exposes_stable_code_and_text_for_every_variant() {
    for (decision, expected_code, expected_text) in code_and_text_cases() {
        assert_eq!(decision.reason_code(), expected_code);
        assert_eq!(decision.reason_text(), expected_text);
    }
}

#[test]
fn meta_exposes_single_source_values_matching_each_accessor() {
    let action_code_by_label = [
        ("KEEP", "keep"),
        ("SPLIT", "split"),
        ("LEFT", "left"),
        ("RIGHT", "right"),
        ("DROP", "drop"),
        ("SPLITV", "split_tb"),
        ("TOP", "top"),
        ("BOTTOM", "bottom"),
    ];

    for (decision, expected_log) in all_cases() {
        let meta = decision.meta();
        let rest = expected_log.strip_prefix("Page    7: ").unwrap();
        let (label_field, rest) = rest.split_at(6);
        let expected_label = label_field.trim_end();
        let expected_detail = rest
            .strip_prefix("(ratio=1.67, ")
            .unwrap()
            .strip_suffix(')')
            .unwrap();

        let expected_code = action_code_by_label
            .iter()
            .find(|(label, _)| *label == expected_label)
            .map(|(_, code)| *code)
            .unwrap();

        assert_eq!(meta.action_code, expected_code);
        assert_eq!(meta.action_label, expected_label);
        assert_eq!(meta.log_detail, expected_detail);
        assert_eq!(decision.action_code(), meta.action_code);
        assert_eq!(decision.action_label(), meta.action_label);
        assert_eq!(decision.log_detail(), meta.log_detail);
    }

    for (decision, expected_code, expected_text) in code_and_text_cases() {
        let meta = decision.meta();
        assert_eq!(meta.reason_code, expected_code);
        assert_eq!(meta.reason_text, expected_text);
        assert_eq!(decision.reason_code(), meta.reason_code);
        assert_eq!(decision.reason_text(), meta.reason_text);
    }
}
