# PBI: 比較プレビューの Before 側で超解像（super_res）を無効化し効果比較と二重推論を修正する

> ステータス: **READY**（2026-12-28 作成）

## ユーザーストーリー
GUI のプレビュー比較スライダーを使う利用者として、「超解像で文字をくっきりさせる（2x・背景白化）」を ON にしたとき、スライダーの左（Before）には超解像前のページ、右（After）には超解像後のページを表示してほしい、なぜなら現状では Before 側にも `super_res: true` が残っており前後とも同じ超解像＋白地化が掛かって差が見えず、ONNX 推論も 2 回走って表示が遅くなるから

## 優先度
- RICE スコア: **7.20**（Reach=8 / Impact=2.0 / Confidence=0.90 / Effort=2.0 SP）
- 依存関係: なし（`2026-12-28-01` と独立・並列実装可）
- 対象: `src/preview/render.rs`、`src/preview/tests.rs`（必要に応じ `src/clean/enhance/apply.rs` の湾曲併用寸法整合、`gui/src-tauri/src/tests.rs`）

## ビジネス価値
- 「超解像で文字をくっきりさせる（2x・背景白化）」の効果（2x 鮮鋭化＋紙地白化 `BackgroundPolicy::WhitenPaper`）を比較スライダーでそのまま確認できる
- 比較プレビュー 1 回あたりの ONNX 2x 超解像推論回数を 2 回から 1 回（After のみ）へ半減させ、プレビュー応答速度と CPU 負荷を大幅に改善する
- 測定方法: モック `SuperResBackend` を注入した比較プレビューテスト（Before で呼び出し 0 回・After で 1 回・寸法一致・Before/After 画素差分あり）、`dewarp`＋`super_res` 併用時の寸法一致テスト、`RUSTC_WRAPPER="" make ci`・`make e2e-app` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 超解像 ON で比較プレビューを表示すると Before は未適用・After のみ超解像が適用される
  Given スキャン PDF に対して「超解像で文字をくっきりさせる」（super_res = true）を有効にし、他の Layer 2 画質オプション（白地化・文字濃化・明瞭化・ゴミ除去）は OFF にしている
  When  比較プレビューを描画する
  Then  Before 画像は超解像バックエンドを呼び出さずに描画され、After 画像のみが超解像バックエンドを 1 回呼び出して描画される
  And   Before と After のピクセル寸法・物理ポイント寸法（width / height / width_pt / height_pt）は一致し、描画結果（PNG バイト列）は異なる

Scenario: 超解像と湾曲補正（dewarp）を併用した比較プレビューでも前後寸法が一致してエラーにならない
  Given 非恒等の湾曲メッシュを持つページで dewarp と super_res（および任意で Layer 1 余白設定）を同時に有効にしている
  When  比較プレビューを描画する
  Then  Before（super_res = false・dewarp 維持）と After（super_res = true・dewarp 維持）の寸法検査（ensure_comparison_dimensions_match）が失敗せず、比較ペアが正常に返る

Scenario: 比較用の Before オプション派生は元のオプションとジオメトリ系設定を壊さない
  Given 回転・Layer 1・湾曲・超解像・各 Layer 2 オプション・ページ別上書きをすべて設定した SplitOptions がある
  When  pre_layer2_comparison_options で Before 用オプションを派生させる
  Then  super_res は whiten / darken_ink / enhance_text / despeckle と同様に false になり、分割・回転・Layer 1・dewarp・no_clean / Off 上書きおよび元の SplitOptions は変更されない
```

## 受け入れ基準
- [ ] `src/preview/render.rs::pre_layer2_comparison_options` の網羅的分解で `super_res: _` とし、Before 側の `CleanOptions.super_res` を `false` に設定する（元の `options` は不変）
- [ ] `src/preview/render.rs::render_cleaned_comparison_with_request` で、Before 描画用の `CleanPreviewRequest` には `super_res_backend` および `model_progress` を渡さず、After 描画用のみに渡す（Before 側でモデル解決・ダウンロード・推論が一切走らないことを保証する）
- [ ] テスト専用のバックエンド注入ヘルパー（例: `#[cfg(test)] pub(crate) fn render_cleaned_comparison_page_preview_png_bytes_with_backend`）を追加し、オフラインのモック `SuperResBackend` で以下を検証する:
  - `super_res = true`（他 Layer 2 OFF）で `upscale_2x_rgb` がちょうど **1 回**（After のみ）呼ばれること
  - Before / After の `width`・`height`・`width_pt`・`height_pt` が一致し、`before.png_bytes != after.png_bytes` であること
  - `super_res = true` かつ `page_overrides` で `no_clean = true` のページは `upscale_2x_rgb` が 0 回で Before == After になること
- [ ] `dewarp`（非恒等の湾曲メッシュ）＋`super_res = true`（`margin_mode = keep-size` および `trim` を含む）の併用時に Before（`super_res = false`）と After（`super_res = true`）の `disp_w` / `disp_h` および `render_pdf_bytes_to_previews` の寸法が `ensure_comparison_dimensions_match` を通ることをテストで検証し、DPI 差による丸めズレが出る場合は整合を取る（落とし穴参照）
- [ ] `src/preview/tests.rs` の既存テスト `pre_layer2_comparison_options_disable_only_layer2_tone_and_mode_overrides` および `pre_layer2_comparison_options_full_clean_projection_is_pinned` の `before.clean.super_res` 期待値を `false` に更新する
- [ ] 既存の GUI 比較プレビュー契約テスト（`gui/tests/preview_compare.test.mjs`、`gui/tests/super_res_provision.test.mjs`、`gui/src-tauri/src/tests.rs`）がすべて緑である
- [ ] `CHANGELOG.md` に修正内容を記録する
- [ ] `RUSTC_WRAPPER="" make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で `.app` バンドルと GUI 起動整合を確認

### 統合テスト
- `src/preview/tests.rs` / `gui/src-tauri/src/tests.rs`:
  - モック `SuperResBackend` 注入による比較プレビューテスト（呼び出し回数 = 1、寸法一致、Before/After 差分発生、`no_clean` スキップ時は 0 回）
  - `dewarp`（非恒等メッシュ）＋`super_res` 併用時の比較プレビュー寸法一致テスト
  - 既存の比較プレビュー統合テスト・`gui/src-tauri/src/tests.rs` 比較コマンドテストの回帰確認

### 単体テスト
- `src/preview/tests.rs`:
  - `pre_layer2_comparison_options` の全フィールド射影テスト（`super_res: false`、その他ジオメトリ設定・`no_clean`/`Off` 維持、元オプション不変）

## 実装アプローチ
- **Outside-In**: モック `SuperResBackend` を使った比較プレビュー失敗テスト（呼び出し 1 回・差分発生・湾曲併用寸法一致）と `pre_layer2_comparison_options` ユニットテスト更新（Red）→ `src/preview/render.rs` 修正（必要に応じ湾曲＋超解像の寸法整合修正）（Green）→ `CHANGELOG.md`・`make ci`・`make e2e-app`
- **Red-Green-Refactor**: 既存の `CleanPreviewRequest` と `SuperResBackend` モック境界を再利用し、最小差分で修正する
- **リファクタリング**: Before 側に不要なバックエンド/進捗が流れないことを構造的に保つ

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API シグネチャ変更なし
- テスタビリティ: 既存の `SuperResBackend` トレイト（`src/clean/super_res.rs`）のモック実装を使えば ONNX モデルなしで決定論的・高速・完全オフラインにテスト可能
- 非機能要件: `I1`（未指定時無劣化）・`I3`（純 Rust）・`I5`（CLI/GUI 共有）・`I7`（ネットワーク境界: Before 側でモデル取得を発火させない）維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
```bash
grep -rn "pre_layer2_comparison_options\|render_cleaned_comparison" src/ gui/
```
確認結果:
- `src/preview/render.rs:346`: `super_res: *super_res`（Before でオフになっていない）
- `src/preview/render.rs:197-205`: Before の `CleanPreviewRequest` にも `.with_backend(request.super_res_backend).with_progress(request.model_progress)` が付いている
- `src/preview/tests.rs:841` および `src/preview/tests.rs:1168`: 既存テストが `before.clean.super_res == true` をそのまま固定している
- `gui/src-tauri/src/preview.rs:232-255`: `render_cleaned_comparison_preview_impl_with_progress` はコアの `render_cleaned_comparison_page_preview_png_with_progress` へそのまま委譲しているため、コア修正で自動的に反映される
- 関連 PBI: [2026-12-20-14-feat-preview-compare-slider.md](archive/2026-12-20-14-feat-preview-compare-slider.md) / [2026-12-26-13-refactor-clean-option-projection-ssot.md](archive/2026-12-26-13-refactor-clean-option-projection-ssot.md)

### 実装手順
1. 失敗テストを追加・更新（Red）: `src/preview/tests.rs` の `pre_layer2_comparison_options` テスト期待値を `super_res: false` に更新し、テスト用 `render_cleaned_comparison_page_preview_png_bytes_with_backend` を用いたモック `SuperResBackend` 比較テスト（呼び出し 1 回・寸法一致・差分あり・`no_clean` 0 回・非恒等 `dewarp`＋`super_res` 併用寸法一致）を追加する
2. 最小修正（Green）: `src/preview/render.rs` の `pre_layer2_comparison_options` で `super_res: false` とし、`render_cleaned_comparison_with_request` の Before 側から `.with_backend(...)` / `.with_progress(...)` を外す
3. 湾曲併用時の寸法整合確認: 非恒等 `dewarp_mesh`＋`super_res = true`（`keep-size` / `trim`）で `ensure_comparison_dimensions_match` が落ちる場合は最小修正で解消する
4. ドキュメント・総合検証: `CHANGELOG.md` を更新し、`RUSTC_WRAPPER="" make ci` と `make e2e-app` を通す

### 落とし穴
- **`dewarp`＋`super_res` 併用時の `ensure_comparison_dimensions_match` 失敗リスク**:
  - `src/clean/enhance/apply.rs:347` の `apply_dewarp_to_rgb` は `page.disp_w = page.disp_h * (f64::from(page.width) / f64::from(page.height).max(1.0))` と整数丸め後のピクセル比から物理幅 `disp_w` を再計算している。
  - `super_res = false`（Before、入力 DPI 例: 300・長辺上限 4200px）と `super_res = true`（After、入力 DPI 例: 150・長辺上限 2100px）で整数ピクセル丸め粒度が 2 倍違うと、非恒等の湾曲メッシュ適用時に `disp_w` が最大 0.2～0.3pt ズレ、許容誤差 `1e-6` の `ensure_comparison_dimensions_match`（`src/preview/render.rs:378-396`）がエラーになる可能性がある。
  - さらに `src/clean/enhance/post_dewarp.rs:11-90` では `dewarp` 後に Layer 1（`deskew` / `crop_border` / `Trim`）をラスター上で再実行するため、入力 DPI 差で `detect_content_box` の結果が 1px ズレると `Trim` 後の `disp_w` / `disp_h` もズレ得る。
  - 必ず非恒等 `dewarp_mesh`＋`super_res = true`（＋`deskew`/`crop_border`/`margin_mode = trim`）の統合テストを書き、丸めズレが出る場合は `apply_dewarp_to_rgb` で `model.out_aspect_wh` 基準の物理幅を使うか、比較 Before で `dewarp` 活性時の入力 DPI を整合させる等、既存の `clean_dewarp` / `clean_super_res` テストを壊さない最小修正で解消すること。
- **`super_res_model_dir` の扱い**: `before.clean.super_res = false` にしておけば `super_res_model_dir` を残してもモデル解決は走らない（他の強さパラメータ保持と整合）。ただし `render_cleaned_comparison_with_request` の Before 側からは `.with_backend(...)` / `.with_progress(...)` を外し、意図しない呼び出しを構造的に防ぐこと。
- **進捗イベント契約テスト**: `gui/tests/super_res_provision.test.mjs` は `render_cleaned_comparison_page_preview_png_with_progress` の配線を検査するため、After 側への `model_progress` 伝播は必ず維持すること。

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] `gui/tests/preview_compare.test.mjs`・`gui/tests/super_res_provision.test.mjs`・`gui/src-tauri/src/tests.rs` を含む既存テストの回帰がない
- [ ] コードレビュー・リファクタリング完了（グリーン後）
- [ ] `CHANGELOG.md` 更新済み
- [ ] `RUSTC_WRAPPER="" make ci` および `make e2e-app` が全緑で通る
