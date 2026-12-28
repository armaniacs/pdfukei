# PBI: 過密関数（`redact_page`・dewarp 輪郭/フィット・Layer 2 エンコード等）を段階分割する

> ステータス: **DONE**（2026-12-28 実装完了・挙動不変リファクタリング）

## ユーザーストーリー
保守担当として、`redact_page`（302 行）、`try_extract_dark_surround`（268 行）、`fit_and_evaluate_curves`（241 行）、`encode_layer2_page`（124 行）、`darken_ink_rgb_impl`（158 行）の巨大関数を処理段階ごとの小さな関数へ分割したい、なぜなら 1 関数に複数段階・深いネスト・局所変数が集中し、変更影響の見積もりとテストが困難になっているから

## ビジネス価値
- 墨消し・dewarp・画質フィルタ・Layer 2 エンコードの各段階を命名された関数にし、レビューと障害切り分けを容易にする
- 既存の出力 PDF・画素・エラー文言・ログ・公開 API は完全に不変（測定方法: 関連統合/E2E テスト全緑 + 必要に応じた特性テスト追加）

## 優先度
- 順位: 12 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **1.02**（Reach=6 / Impact=1 / Confidence=0.85 / Effort=5.0 SP）
- 依存関係: PBI 03・05・09 完了後推奨（`clean/enhance/apply.rs`・`filters.rs`・`dewarp/trace/fit.rs`・`redact/mod.rs` を共有するため）

## BDD受け入れシナリオ

```gherkin
Scenario: 墨消しページ処理が分割後も同じ PDF とログを返す
  Given テキスト・画像・フォーム・リソース整理対象を含む複数ページの PDF がある
  When redact_page 相当の処理を実行する
  Then 墨消し済み PDF の内容・除去対象・エラー/ログは変更前と完全に一致する

Scenario: dewarp 輪郭抽出と曲面フィットが分割後も同じメッシュを返す
  Given 湾曲を含むテスト画像とキャンセル/失敗を含む入力がある
  When 深い周辺抽出と曲線フィット・評価を実行する
  Then 抽出曲線・メッシュ・ステータス・エラーは変更前と一致する

Scenario: Layer 2 フィルタ適用とページエンコードが分割後も同じ画素を返す
  Given whiten/darken_ink/enhance_text/protect_figures/despeckle/超解像の各組み合わせがある
  When ページ処理とエンコードを実行する
  Then 出力画素・色クラス・有効モード・テレメトリ DTO は変更前と一致する
```

## 受け入れ基準
- [x] `src/redact/mod.rs:150-451` `redact_page`（302 行）を、画像・画像ツリー・テキスト・リソース/注釈整理など処理段階ごとの private 関数へ分割し、制御フローと順序を変えない
- [x] `src/clean/dewarp/trace/contour.rs:21-288` `try_extract_dark_surround`（268 行）を入力前処理・輪郭候補抽出・選別・後処理などの段階関数へ分割する
- [x] `src/clean/dewarp/trace/fit.rs:97-337` `fit_and_evaluate_curves`（241 行）を曲線フィット・評価・結果選択の段階関数へ分割する
- [x] `src/clean/enhance/apply.rs:441-564` `encode_layer2_page`（124 行）の protection 生成・whiten/ink/enhance/despeckle 分岐適用・色判定・エンコードを `build_protection_map` / `apply_whiten_and_ink_filters` / `encode_page_image` 等の小さな関数へ分離する
- [x] `src/clean/enhance/filters.rs:573-730` `darken_ink_rgb_impl`（158 行）の照明正規化・黒点推定・USM/ガンマ/白背景処理・保護ブレンドを段階関数へ分割する（PBI 09 の共通 luma/chroma ヘルパを利用）
- [x] 各分割関数は `pub(crate)` 以上の新規公開 API を増やさない（private または既存モジュール内 `pub(super)` に留める）。既存公開関数のシグネチャ・戻り値・エラーを変更しない
- [x] イテレーション順・浮動小数演算順・早期 return・キャンセルチェック位置・エラー文言を変更しない
- [x] 既存テストを全緑維持し、各関数の代表境界（空入力・キャンセル・失敗・フィルタ組み合わせ）を特性テスト/単体テストで固定する
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の `--redact-hidden`・`--clean`・dewarp 関連既存ケースを変更なしで全緑にする

### 統合テスト
- `tests/integration/redact_hidden.rs`、`redact_hidden_slice2.rs`、`clean_dewarp.rs`、`clean_text_enhance.rs`、`clean_ink.rs`、`clean_layer2.rs`、`clean_figure_protection.rs`、`clean_mono_despeckle.rs` を変更なしで全緑にする

### 単体テスト
- 分割前に各巨大関数の代表入出力を特性テストとして固定（可能な範囲で `#[cfg(test)]` 内の private 関数テスト）
- 墨消し: 画像なし/テキストのみ/注釈あり/キャンセル時の早期終了
- dewarp: 候補なし・1 本のみ・複数曲線・フィット失敗・キャンセル
- Layer 2: フィルタ無効/単独/複数併用、保護マップあり、空画像/寸法 0、エンコード失敗伝播

## 実装アプローチ
- **Outside-In**: 既存の redact/dewarp/enhance テストをベースライン green にし、各関数の特性テストを先に追加
- **Red-Green-Refactor**: 1 関数ずつ「段階抽出 → テスト全緑 → 次へ」を繰り返す。大きな同時変更をしない
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `encode_layer2_page` / `darken_ink_rgb_impl`（PBI 09 後の共通ヘルパを利用）
  3. `try_extract_dark_surround` / `fit_and_evaluate_curves`
  4. `redact_page`
  5. `RUSTC_WRAPPER="" make ci`

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 03（キャンセル/DTO ヘルパ）、PBI 05（redact 整理）、PBI 09（luma/chroma/成分/BFS 共通化）。先に完了させることで本 PBI の差分が純粋な関数分割に集中する
- テスタビリティ: 抽出した段階関数は private のまま `#[cfg(test)]` モジュールから直接テスト可能
- 非機能要件: PDF/画素出力・キャンセル応答・エラー文言・テレメトリを一切変えない。`I1`・`I3` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "fn redact_page" src/redact/mod.rs
rg -n "fn try_extract_dark_surround" src/clean/dewarp/trace/contour.rs
rg -n "fn fit_and_evaluate_curves" src/clean/dewarp/trace/fit.rs
rg -n "fn encode_layer2_page|fn darken_ink_rgb_impl" src/clean/enhance/apply.rs src/clean/enhance/filters.rs
```
確認結果（行数は 2026-12-28 時点）:
- `redact_page` 302 行（`src/redact/mod.rs:150-451`）
- `try_extract_dark_surround` 268 行（`src/clean/dewarp/trace/contour.rs:21-288`）
- `fit_and_evaluate_curves` 241 行（`src/clean/dewarp/trace/fit.rs:97-337`）
- `encode_layer2_page` 124 行（`src/clean/enhance/apply.rs:441-564`）
- `darken_ink_rgb_impl` 158 行（`src/clean/enhance/filters.rs:573-730`）

### 実装手順
1. 関連テストのベースライン確認
2. `encode_layer2_page` と `darken_ink_rgb_impl` を段階関数へ分割し、既存テスト＋特性テストで緑を確認
3. `try_extract_dark_surround` と `fit_and_evaluate_curves` を分割し、`clean_dewarp` 系テストで緑を確認
4. `redact_page` を分割し、`redact_hidden*` と E2E で緑を確認
5. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- 関数分割の際に borrow スコープや可変参照の貸出順が変わり、意図しない clone や早期解放を入れない。`&mut Document` 等の変更順を維持する
- 浮動小数の累積順・イテレーション順・キャンセルチェックの位置を変えない
- エラー型・文言・ログの順序を維持する。段階関数が余分なコンテキストを追加しない
- 既存の公開 API（`redact_page` 等の呼び出し元）のシグネチャを変えない
- PBI 03/05/09 の未適用状態で着手するとコンフリクトするため、依存先の完了を確認する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] コードレビュー完了（出力/キャンセル/エラー不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する（本作業の所有範囲外のため未実施）


## 実装結果メモ（2026-12-28）

### 変更ファイル
- `src/redact/mod.rs`: `redact_page` を `load_redaction_context` / `strip_page_metadata` / `resolve_drawn_xobjects` / `plan_image_draws` / `build_redacted_xobjects` / `page_content_needs_rewrite` / `rewrite_page_content` / `install_redacted_page` に分割。段階関数の特性テストを追加。
- `src/clean/dewarp/trace/contour.rs`: `try_extract_dark_surround` を `surround_paper_threshold` / `flood_dark_surround` / `find_row_spans` / `fit_side_geometry` / `extract_contours` / `intersect_side_line` / `sample_curve` / `evaluate_contour_mesh` に分割。境界・キャンセルの特性テストを追加。
- `src/clean/dewarp/trace/fit.rs`: `fit_and_evaluate_curves` を `prepare_curve_fit` / `accumulate_surface_system` / `regularize_surface_system` / `update_curve_lambdas` / `solve_coupled_surface` / `endpoint_coefficients` / `curve_fit_residual` / `build_expanded_dewarp_mesh` / `evaluate_fitted_mesh` に分割。空入力・Span 境界・交差・伸張の特性テストを追加。
- `src/clean/enhance/apply.rs`: `encode_layer2_page` を `encode_layer2_page_rgb` / `build_protection_map` / `apply_whiten_and_ink_filters` / `apply_enhance_and_despeckle_filters` / `encode_page_image` に分割（テストモジュールは未編集）。
- `src/clean/enhance/filters.rs`: `darken_ink_rgb_impl` を `normalize_illumination_luma` / `estimate_darken_ink_black_point` / `usm_pre_ink_luma` / `tone_map_ink_luma` / `guard_ink_rgb_chroma` / `apply_darken_ink_tone_pass` に分割。
- `src/clean/enhance/mod.rs`: `#[cfg(test)] mod split_tests;` を登録。
- `src/clean/enhance/split_tests.rs`: Layer 2 の保護マップ生成条件・フィルタ単独/併用・保護マップあり・無効化・寸法 0/不一致のエンコード失敗伝播の特性テストを追加。
- 本ファイル（`pbi/archive/2026-12-28-14-refactor-dense-function-splits.md`）のステータス・受け入れ基準・実装結果メモを更新。

### 検証結果
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: **全緑**（fmt / clippy `-D warnings` / ユニット・統合・ガード・CLI E2E・GUI バックエンド 903 テストすべてパス）。
- 新規分割関数は private または `pub(super)` のみで、既存公開 API・出力・キャンセル位置・エラー文言・テレメトリ DTO の変更なし。
- PBI 12 と競合しないよう `apply.rs` の `#[cfg(test)]` テストモジュールおよび `src/clean/enhance/tests.rs` は未編集。
