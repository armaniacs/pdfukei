# PBI-2027-01-02-07: GUI AI 提案プレビューの OCR 対象を `sampled_page_indices` 最大 5 ページに限定

- **ステータス**: DONE
- **台帳**: [2027-01-02-03-backlog-evidence-driven-round3.md](../2027-01-02-03-backlog-evidence-driven-round3.md)
- **RICE**: Reach 8 × Impact 3 × Confidence 0.95 / Effort 2 = **11.40**

## ユーザーストーリー

長文のスキャン PDF で GUI の「選択中の提案を確認」を実行する利用者として、提案生成で使われない中間ページまで全ページ OCR して待たされるのをなくしたい。それにより 16 ページ以上の文書でも提案プレビューを大幅に高速化し、消費 CPU とピーク RSS を削減したい。

## 根本原因

`gui/src-tauri/src/ai.rs::suggest_metadata_impl` は PDF を書き出さないプレビューであるにもかかわらず全出力ページに対して OCR を実行していたが、`sampled_page_indices`（PBI 06）により 6 ページ以上の文書では冒頭 3 ページと末尾 2 ページ（最大 5 ページ）以外のテキストは破棄されていた。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: 非ストリーミング・ストリーミング両経路で選択ページのみ OCR
- **Given** 12 ページの PDF と `sampled_page_indices(12) == [0, 1, 2, 10, 11]`
- **When** `extract_ocr_on_selected_pages_with_progress_and_cancel` を非ストリーミングおよびストリーミングの両モックで実行する
- **Then** 処理ページ数は厳密に `5`、進捗は `(1, 5)..(5, 5)`、戻り値の `output_page_number` は `[1, 2, 3, 11, 12]` となり、12 要素疎配列へ再構成した後の `metadata_context`・`sample_apple_context`・`suggest_for_text` は全 12 ページ OCR 結果と完全一致する

### シナリオ 2: 境界・不正添字の fail-closed 処理
- **Given** 空の `selected_indices` または範囲外の添字（`&[0, 3]` / 空レイアウト上の `&[0]`）
- **When** `extract_ocr_on_selected_pages_with_progress_and_cancel` を呼ぶ
- **Then** 空選択ではバックエンド呼び出しゼロで空結果を返し、範囲外では `PdfukeiError::PdfStructure` を返す

### シナリオ 3: 既存ガード不変条件
- **Given** `gui/src-tauri/src/ocr.rs` に `extract_selected_pages_with_progress` を追加し、未使用となった `extract_with_progress` を削除した状態
- **When** `pdfukei-gui` のテスト（`ocr_measurement_window_starts_after_backend_build` を含む）を実行する
- **Then** 全件無修正で通過する

## テスト戦略・負の証明・実モデル計測

- 単体テスト: `ocr::tests::extract_ocr_on_selected_pages_runs_only_sampled_pages_in_streaming_and_sequential_modes`
- 負の証明: ページフィルタを無効化して `0..total` を走査するよう一時変更 → `streaming=false, left: 12, right: 5` で FAILED 確認後、原状復帰
- 実モデル `orono-tiny` 計測（`split16.pdf`、`--no-split --ocr --direction ltr`、1 回ウォームアップ破棄・交互 3 ラウンド中央値）:
  - `full_16p`: wall `6.4147s` / CPU `36.8897s` / RSS `935.83 MiB`
  - `sampled_5p`（1, 2, 3, 15, 16）: wall **`2.4523s`**（**`2.616x` / `-3.9624s`**） / CPU **`11.3047s`**（**`3.263x` 削減**） / RSS **`833.67 MiB`**（**`-102.16 MiB`**）

## DoD

- [x] `src/ocr/mod.rs`: `extract_ocr_on_selected_pages_with_progress_and_cancel` 追加、既存関数から委譲
- [x] `gui/src-tauri/src/ocr.rs`: `extract_selected_pages_with_progress` 追加（測定窓ガードより上に配置）、未使用 `extract_with_progress` 削除
- [x] `gui/src-tauri/src/ai.rs`: `sampled_page_indices` 経由で OCR し疎配列へ再構成
- [x] 単体テスト・負の証明・実モデル 16p→5p 計測完了
- [x] `make ci` 通過
