# PBI: Layer 1 本番/プレビュー計画を共通化しページ書き換え方針を統一する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 9・clean 141 / preview 23 / parity・guard green）

## ユーザーストーリー
Layer 1 清書の保守担当・GUI 利用者として、本番出力とプレビューが同じ計画規則でページを扱い、ページ辞書の書き換えが経路ごとに黙って違う方針にならないでほしい、なぜなら現在は本番/プレビュー計画が複製されて既に挙動が分岐し、Layer 1 と Layer 2 でページ辞書のリセット方針も異なるから

## 優先度
- 順位: 9 / 10。RICE 1.31（Reach=7 / Impact=1 / Confidence=0.75 / Effort=4.0）
- 依存: 13 の後（`src/preview.rs` 共有）
- 対象: `src/clean/compose.rs`、`src/clean/encode.rs`、`src/preview.rs`、関連テスト

## 背景（レビュー実測）
- `apply_layer1_clean`（`src/clean/compose.rs:103-249`）と `apply_layer1_preview_pages`（`:324-419`）が同一の計画処理を重複実装している: ページ数検証、`PlannedPage` 構築、`decide_page_for_doc(...).skip`、`need_render_indices` 選択、`analyze_pages_150dpi`、統一キャンバス計算、`compose_planned_page` 呼び出し。
- 既に乖離がある: 本番は `single_kept` の件数不一致でエラー（`:120-126`）、プレビューは `.get(i).copied().unwrap_or(false)` で黙って既定値（`:367`）。本番だけ警告を出し `CleanPageDto` を作る。`src/preview.rs:661` は `apply_layer1_preview_pages` の戻り値（skip 理由）を `let _ = ...` で破棄している。
- ページ辞書書き換えが2実装: `rewrite_page_with_form_xobject`（`compose.rs:673-699`）と `replace_page_with_image`（`encode.rs:179-204`）は `/Contents`, `/Resources`, `/MediaBox`, `/CropBox`, `/Rotate`, `/Thumb`, `/TrimBox`, `/BleedBox`, `/ArtBox` を同様に更新するが、`/Group` は前者が Form へ移してページから除去、後者は触らない。
- `compose.rs:653,670` は `form_stream.compress()` / `wrapper_stream.compress()` の失敗を `let _ =` で破棄している。

## BDD シナリオ
1. Given Layer 1 清書可能な PDF、When 本番 `apply_layer1_clean` とプレビュー `apply_layer1_preview_pages` を同じオプションで実行する、Then ページごとの skip 判定、統一キャンバス寸法、合成結果が一致する。
2. Given `single_kept` の件数が `output_layout` と不一致、When 本番・プレビューのどちらかを実行する、Then 双方が同じ `PdfStructure` エラーを返す（黙って false 扱いにしない）。
3. Given Layer 2 画像置換と Layer 1 Form ラップ、When 各書き換えを実行する、Then 共通フィールドのリセット方針は単一ヘルパー経由で適用され、`/Group` の意図的な差異は明示的なポリシー引数としてテストで固定される。

## 受け入れ基準
- [x] ページ計画（検証・`PlannedPage` 構築・skip 判定・150dpi 対象選択・統一キャンバス計算）を共通関数へ抽出し、本番/プレビューが同じ実装を使う
- [x] `single_kept` 件数不一致の扱いを両経路で統一（既存本番のエラーに合わせる）し、プレビューの skip 理由破棄については既存表示挙動を pin したうえで扱いを明確化する
- [x] ページ辞書の共通リセット（Contents/Resources/MediaBox/CropBox/Rotate/Thumb/TrimBox/BleedBox/ArtBox）を単一ヘルパー化し、`/Group` の扱いは経路別に明示的なポリシーとして残しテストで固定する
- [x] `compress()` 失敗を黙って破棄しない（エラー返却へ変更。正常時の出力バイトは不変）
- [x] 既存の出力 PDF バイト・CLI JSON・警告文字列・プレビュー結果が不変（意図した件数不一致エラー統一を除く）
- [x] 回帰テストを追加し、`RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- `tests/integration/clean_geometry_parity.rs`、`tests/guards/load_analyze_parity.rs`、`tests/integration/clean_layer1_attributes.rs` 等の既存パリティを拡張
- 本番 vs プレビューの skip 判定一致、`single_kept` 不一致エラー、`/Group` ポリシー、compress 失敗注入（可能なら）のテスト
- 先に本番/プレビューの代表 PDF 出力バイトを pin してから共通化

## 実装アプローチ
- 共通 planning 関数（例: `plan_layer1_pages(...) -> Layer1Plan`）を `compose.rs` に置き、本番は全ページ、プレビューは `indices` サブセット適用として共有
- ページ辞書リセットは `pdf_obj` か `compose.rs` のヘルパーに寄せ、`GroupPolicy::{MoveToForm, Remove}` のような明示パラメータで現行挙動を保持
- バイト一致を壊さないよう `compress()` の呼び出し順・条件は変えない

## 見積もり
- SP: 4
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
