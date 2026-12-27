# PBI: `src/preview.rs` の内部要求文脈を統一し責務別サブモジュールへ分割する

> ステータス: **DONE**（2026-12-27 実装・PR #147 マージ済み・挙動不変リファクタリング）

## ユーザーストーリー
プレビュー・検査機能の保守担当として、`src/preview.rs`（総 2,288 行 / 本番 1,102 行 / テスト 1,186 行）を検査（`inspect`）・描画と公開ラッパー群（`render`）・JSON DTO（`dto`）・テスト（`tests`）へ分割し、`render_cleaned_*` 系の重複した検証・前段処理・進捗伝播を内部の `CleanPreviewRequest<'a>` 文脈構造体へ集約したい、なぜなら graphify 解析で Preview コミュニティの結合度が 0.066 と低く、4 つのサブドメインと 16 本前後の公開/crate ラッパーが 1 ファイルに混在しているため変更箇所の把握とテスト追加が重いから

## ビジネス価値
- 検査・PNG 描画・湾曲推定・DTO 変換の変更理由を分離し、Preview 関連機能改修時の影響範囲を明確化する
- `_bytes` / `_with_progress` / `_with_backend_and_progress` 系ラッパーを薄い委譲へ揃え、検証抜け・進捗伝播漏れ・比較オプション投影のドリフトを構造的に防ぐ
- 利用者向けの検査結果・JSON スキーマ・PNG 出力バイト・エラー文言は完全に不変（測定方法: `load_analyze_parity` / `clean_geometry_parity` / `clean_plan_parity` / `preview` 単体テストの全緑）

## 優先度
- 順位: 3 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](../2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **3.60**（Reach=8 / Impact=2 / Confidence=0.90 / Effort=4.0 SP）
- 根拠: 本番 1,102 行＋テスト 1,186 行の大規模ファイルで CLI・GUI・投機実行の全員が依存し、graphify 上で低結合度（0.066）として明示された分割候補のため上位
- 依存関係: なし（実行バッチ: **Batch 1**・04/05/07 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後も検査・プレビュー描画・比較プレビュー・DTO の契約が不変である
  Given 正常な見開き PDF と清書オプションおよび出力ページ指定
  When ファイル版およびメモリ版の検査・単一/複数ページ清書プレビュー・比較プレビューを実行する
  Then 返却される検査 DTO・テキスト層要約・PNG 画像バイト・出力ページ順は分割前と一致し、呼び出し元の import パスも変更不要である

Scenario: 清書プレビューの内部要求文脈が空配列・重複・RTL 順を統一的に扱う
  Given 内部の CleanPreviewRequest 文脈に空配列・重複ページ・逆順（RTL）ページ配列を渡す
  When 描画コア関数を実行する
  Then 空配列は即座に空結果を返し、重複や逆順は呼び出し側の指定順どおりのプレビュー配列を返す

Scenario: ページ番号エラーと CleanOptions 網羅的投影ガードが維持される
  Given 0 ページ指定・範囲外ページ番号・比較プレビュー用オプション
  When 検査または清書プレビューの公開入口を呼ぶ
  Then ZeroPageNumber および PageOutOfRange が従来どおり返り、pre_layer_split_options と pre_layer2_comparison_options は CleanOptions の全フィールドを網羅的に分解し続ける
```

## 受け入れ基準
- [x] `src/preview.rs` を `src/preview/{mod,inspect,render,dto,tests}.rs` へ分割する
  - `inspect.rs`: `PageInspection`, `PdfInspection`, `PdfInspectionWithTextLayer`, `inspect_pdf_file*`, `inspect_pdf_bytes*`, `inspection_from_loaded`, `text_layer_summary_from_loaded`
  - `render.rs`: `RenderedPreview`, `RenderedComparisonPreview`, `PageDewarpInfo`, 内部 `CleanPreviewRequest<'a>`, `render_*` ラッパー群、`pre_layer_split_options`, `pre_layer2_comparison_options`, `estimate_cleaned_page_dewarp*`, `render_pdf_bytes_to_preview*`
  - `dto.rs`: `PageInspectionDto`, `InspectionDto`, `TextLayerPageDto`, `TextLayerSummaryDto`、`From` 実装、`inspection_to_json` / `text_layer_summary_to_json`
  - `mod.rs`: 既存公開・`pub(crate)` API 全件をそのまま再エクスポートする薄い入口＋共有入力検証ヘルパー（`read_input_bytes`, `ensure_nonzero_page*`）
  - `tests.rs`: 既存 1,186 行（20 件）の単体テスト移設＋`CleanPreviewRequest` とラッパー間のパリティ境界テスト追加
- [x] `render_cleaned_*` 系の各公開/crate ラッパーは `CleanPreviewRequest<'a>` を組み立てて共通コアへ委譲する薄い入口に整理する
- [x] `pre_layer_split_options` と `pre_layer2_comparison_options` の `CleanOptions` 網羅的分解（`2026-12-26-13` のコンパイル時ガード）を絶対に `..` ワイルドカードへ戻さない
- [x] 空配列早期 return・0 ページエラー（`ZeroPageNumber`）・範囲外エラー（`PageOutOfRange`）・重複/RTL 順の呼び出し側順序維持を完全維持する
- [x] 既存呼び出し元（`src/main.rs`, `src/speculative.rs`, `gui/src-tauri/src/preview.rs`, `gui/src-tauri/src/tests.rs`）および統合/ガードテスト（`tests/guards/load_analyze_parity.rs`, `tests/integration/clean_geometry_parity.rs`, `tests/integration/clean_plan_parity.rs`, `tests/integration/clean_single_page_size.rs`, `tests/integration/integration_test.rs`）が無変更で全緑である
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存 CLI/GUI テストおよび `tests/integration/clean_single_page_size.rs` を通じて、検査・プレビュー全体の挙動不変を確認する

### 統合テスト
- `tests/guards/load_analyze_parity.rs`、`tests/integration/clean_geometry_parity.rs`、`tests/integration/clean_plan_parity.rs`、`tests/integration/integration_test.rs` を変更なしで全緑維持する

### 単体テスト
- `tests.rs` へ既存 20 件（1,186 行）を移設し全件 green を維持する
- `CleanPreviewRequest` 経由の空配列・0 ページ・範囲外・重複/RTL 順パリティを確認する境界テストを追加する

## 実装アプローチ
- **Outside-In**: まず既存 `preview` ユニットテストと `load_analyze_parity` / `clean_geometry_parity` / `clean_plan_parity` をベースライン green にする
- **Red-Green-Refactor**: 既存シグネチャ・再エクスポートを維持したまま `tests.rs` → `dto.rs` → `inspect.rs` → `render.rs` の順に切り出し、最後に `CleanPreviewRequest<'a>` でラッパー内部を整理する
- 縦スライス順:
  1. ベースライン確認（`--lib preview`・`load_analyze_parity`・`clean_geometry_parity`・`clean_plan_parity`）
  2. `src/preview/mod.rs` へ移行し、`tests.rs` を切り出してコンパイル・全緑を確認
  3. `dto.rs` と `inspect.rs` を分離し、`mod.rs` から再エクスポート
  4. `render.rs` を分離し、`CleanPreviewRequest<'a>` と共通コア関数へ `render_cleaned_*` ラッパーを寄せる
  5. パリティ境界テストを追加し、`RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
4 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API 変更なし
- テスタビリティ: `dto.rs` は `hayro` 非依存で単独検証可能、`render.rs` は `super_res_backend` 注入でオフライン検証可能
- 非機能要件: 比較プレビューおよび複数ページプレビューにおけるロード・解析回数やメモリ消費を悪化させない（`inspect_pdf_*_with_text_layer` の単一ロード契約も維持）

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl " src/preview.rs
git grep -n "pdfukei::preview\|crate::preview" src/ tests/ gui/src-tauri/src/
```
確認結果:
- `src/preview.rs` は総 2,288 行（本番 1,102 行 + `mod tests` 1,186 行、`#[test]` 20 件）。`src/preview/` ディレクトリは未作成
- 本番内訳: 検査系（21〜268 行）、描画・比較・湾曲推定系（269〜892 行）、DTO・JSON 変換系（893〜1102 行）
- `CleanPreviewRequest` は未実装
- 外部呼び出し元: `src/main.rs`、`src/speculative.rs`、`gui/src-tauri/src/main.rs`、`gui/src-tauri/src/preview.rs`、`gui/src-tauri/src/tests.rs`、`tests/guards/load_analyze_parity.rs`、`tests/integration/{clean_geometry_parity,clean_plan_parity,clean_single_page_size,integration_test}.rs`

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib preview`、`--test guards load_analyze_parity`、`--test integration clean_geometry_parity`、`--test integration clean_plan_parity`
2. `src/preview.rs` を `src/preview/mod.rs` へ移し、`tests.rs` を分離する
3. `dto.rs` → `inspect.rs` → `render.rs` の順に切り出し、`mod.rs` に `read_input_bytes` / `ensure_nonzero_page*` と全 `pub use` を配置する
4. `render.rs` 内の `render_cleaned_*` ラッパーを `CleanPreviewRequest<'a>` へ寄せ、追加の境界パリティテストを書く
5. `RUSTC_WRAPPER="" make ci` を実行して全緑を確認する

### 落とし穴
- `pre_layer_split_options` と `pre_layer2_comparison_options` の `CleanOptions { ... }` 網羅的分解に `..` を使わない（新フィールド追加時にコンパイルエラーで検知する `2026-12-26-13` 契約）
- `render_cleaned_pages_preview_png_bytes_with_backend_and_progress` の空配列早期 return・0 ページエラー・`PageOutOfRange`・重複/RTL 順の保持を崩さない
- `render_cleaned_comparison_page_preview_png_bytes_with_progress` の Before/After 寸法一致チェック（`ensure_comparison_dimensions_match`）と `model_progress` 伝播を維持する
- `inspect_pdf_file_with_text_layer` の best-effort 契約（split レベル失敗は `text_layer: None`、ページ単位テキスト判定失敗は `Some(空サマリ)`）を変更しない
- `pub(crate) fn render_cleaned_pages_preview_png_bytes_with_backend` の `#[cfg(test)]` 制限と `pub(crate) fn pre_layer2_comparison_options` 等の可視性を維持する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（公開 API・JSON 契約・網羅的分解ガードを確認）
- [x] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

### 実装・検証記録（2026-12-27）
- `src/preview.rs` を `src/preview/{mod,dto,inspect,render,tests}.rs` へ分割（`dto.rs` 222 行 / `inspect.rs` 220 行 / `mod.rs` 61 行 / `render.rs` 745 行 / `tests.rs` 1,286 行）
- `src/preview/render.rs` に内部要求文脈 `CleanPreviewRequest<'a>` と `PreviewSource<'a>` を導入し、`render_cleaned_*` 全ラッパーを共通コア関数へ委譲する薄い入口へ整理。`pre_layer_split_options` / `pre_layer2_comparison_options` の `CleanOptions` 網羅的分解と `PageCleanOverride` 網羅的分解はそのまま維持
- `src/preview/mod.rs` で既存 `pub` / `pub(crate)` API 全 38 件を再エクスポート（`render_cleaned_pages_preview_png_bytes_with_backend` の `#[cfg(test)]` を維持し、外部参照のない `pub(crate) use` のみ既存 `src/clean/dewarp/trace/mod.rs` 規約に合わせて `#[allow(unused_imports)]` を付与）
- `src/preview/tests.rs` へ既存 20 件を移設し、`clean_preview_request_matches_wrappers_for_empty_zero_oob_and_order`（空配列早期 return・0 ページ・不正オプション・範囲外・`[2, 1, 2]` 重複/RTL 順パリティ）を追加（計 21 件）
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` が exit 0（fmt / clippy `-D warnings` / `node --test` 240 passed / Python `unittest` 20 passed / bash・py_compile・JSON OK）、および共有 `target` 競合回避のため `cargo test --workspace -- --quiet` で全 799 件 passed を実測（lib 440 / bin 2 / e2e 77 / guards 45 / integration 159 / gui 67 / doctests 9、すべて 0 failed・0 ignored）
