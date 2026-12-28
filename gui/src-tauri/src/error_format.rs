//! Japanese user-facing error formatting for the GUI boundary.

use pdfukei::PdfukeiError;

pub(crate) fn format_gui_error(err: PdfukeiError) -> String {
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
        PdfukeiError::Panic { message, location } => match location {
            // The panic position (src/…:line:col) recorded by panic_guard is
            // shown so the first-response investigation can find the failing
            // crate and stage; without a recorded position the message keeps
            // the historical wording.
            Some(location) => {
                format!("処理中に予期しない問題が発生しました: {message}（発生位置: {location}）")
            }
            None => format!("処理中に予期しない問題が発生しました: {message}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
            (
                PdfukeiError::Panic {
                    message: "hayro boom".to_string(),
                    location: Some("src/lib.rs:12:34".to_string()),
                },
                "予期しない問題",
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
    fn gui_panic_error_includes_the_recorded_position_and_stays_japanese() {
        // PBI 26: the GUI panic wording carries the structured panic position
        // (src/…:line:col) recorded by panic_guard, in Japanese.
        let with_location = format_gui_error(PdfukeiError::Panic {
            message: "hayro render boom".to_string(),
            location: Some("src/ocr/backend.rs:98:17".to_string()),
        });
        assert!(
            with_location.contains("予期しない問題"),
            "the message must stay Japanese: {with_location}"
        );
        assert!(with_location.contains("hayro render boom"));
        assert!(
            with_location.contains("発生位置: src/ocr/backend.rs:98:17"),
            "the recorded panic position must be shown: {with_location}"
        );
        assert!(
            !with_location.contains("--") && !with_location.contains("-o "),
            "GUI message must not leak CLI terms: {with_location}"
        );

        // Without a recorded position the message keeps the historical
        // wording.
        let without_location = format_gui_error(PdfukeiError::Panic {
            message: "hayro render boom".to_string(),
            location: None,
        });
        assert_eq!(
            without_location,
            "処理中に予期しない問題が発生しました: hayro render boom"
        );
        assert!(!without_location.contains("発生位置"));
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
}
