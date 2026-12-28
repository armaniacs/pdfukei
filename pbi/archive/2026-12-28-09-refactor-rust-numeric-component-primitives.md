# PBI: ガウス消去・8 連結成分・輝度/クロマ・DPI 計算の共有プリミティブを整備する

> ステータス: **DONE**（2026-12-28 完了・挙動不変リファクタリング）

## ユーザーストーリー
画像処理・清書・dewarp 保守担当として、3 箇所に重複するガウス消去法、複数再実装の 8 連結成分 BFS、10 箇所に散在する輝度式、3 関数で重複するクロマガード/保護ブレンド、重複する DPI/長辺クランプと解析上限定数を共有プリミティブに整理したい、なぜなら数値アルゴリズムの修正・境界調整がコピーごとにずれ、画質や性能の差異を生むから

## ビジネス価値
- 数値計算・連結成分・画素変換・スケール計算の単一情報源を作り、画質調整や不具合修正の適用漏れを防ぐ
- 処理結果（ピクセル・PDF・レンダリング）は変更前とビット一致（測定方法: 既存の clean/enhance/dewarp/detector テスト全緑 + 追加単体テストまで含め出力一致を固定）

## 優先度
- 順位: 7 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **2.38**（Reach=7 / Impact=2 / Confidence=0.85 / Effort=5.0 SP）
- 依存関係: PBI 03（`src/clean/border.rs` の定数/閾値整理とファイル共有のため 03 完了後実行）

## BDD受け入れシナリオ

```gherkin
Scenario: 共有数値ソルバと連結成分抽出が従来と同じ結果を返す
  Given 既知の連立方程式と、8 連結/孤立/境界接触を含む 2D ラベル画像がある
  When 共有プリミティブで解を求め、成分を列挙する
  Then 数値解・成分集合・bbox・処理順は変更前と一致し、既存の画質テストが全緑である

Scenario: 輝度・クロマガード・保護ブレンド・DPI 計算が従来とビット一致する
  Given white/darken/enhance の各フィルタ入力画像と、各種 DPI/長辺/超解像の組み合わせがある
  When 共有ヘルパ経由でフィルタとスケール計算を行う
  Then 画素値・スケール・上限値は変更前と完全に一致する

Scenario: 解析用画像サイズ上限が全経路で同じ値を使う
  Given compose / enhance / detector の各解析経路がある
  When 長辺上限を適用する
  Then どの経路でも同じ 2048px 上限と既定値を使う
```

## 受け入れ基準
- [x] 部分ピボット付きガウス消去法を共通ソルバ（例: `solve_gauss<const N: usize>`）へ統合し、`src/clean/enhance/raster.rs:90-126`、`src/clean/dewarp/trace/fit.rs:525-562`、`src/clean/dewarp/model.rs:143-175` を移行する（精度・加算順・特異行列時の挙動維持）
- [x] 8 連結成分 BFS を共通イテレータ／ヘルパ（例: `for_each_component_8(...)`）へ抽出し、`src/clean/protect.rs:469-553`, `556-611`、`src/clean/dewarp/trace/curves.rs:71-135`, `308-373` の重複を解消する。必要に応じ `src/clean/enhance/filters.rs:135-206`、`src/clean/border.rs:75-178` も共通化する（探索順・成分の扱いを変えない）
- [x] 輝度式 `0.299*r + 0.587*g + 0.114*b` を共有 `luma_rgb(r,g,b)`（既存 `rgb_to_luma` と整合）へ統一し、`src/clean/enhance/filters.rs:220,413,462,600-602,673,773-775,795`、`src/clean/enhance/raster.rs:26-28`、`post_dewarp.rs:173-175`、`src/detector/image.rs:15` を移行する（f64/f32 の型・演算順維持）
- [x] 高輝度クロマガード（`((40 - chroma) / 24).clamp(0,1)` と `t = ((y_out-238)/17).clamp(0,1) * gate`）と保護マップブレンド `c*p + out*(1-p)` を `src/clean/enhance/filters.rs:471-490`, `693-720`, `811-831` から共通ヘルパへ抽出する
- [x] 長辺上限クランプ（`src/clean/enhance/apply.rs:377-386`、`post_dewarp.rs:95-105`）と、`effective_target_dpi` / `effective_super_res_input_dpi`（`src/clean/enhance/mod.rs:431-465`）のほぼ同骨格を、差分（native 下限・36DPI 下限・上限値）引数化した共有ヘルパへ統合する
- [x] `MAX_ANALYSIS_DIM_PX = 2048.0` の重複定義（`src/clean/compose.rs:33`、`src/clean/enhance/mod.rs:35`、`src/detector/analyze.rs:270`）を単一定数に統合する
- [x] 公開挙動・PDF 出力・画素値・ログ/エラー文言を変更しない
- [x] 数値ソルバ・成分抽出・luma・chroma guard・DPI の単体テストを追加し、既存 clean 系統合テストを含め `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の clean 有効ケースを変更なしで通り、出力 PDF が既存期待と一致することを確認する

### 統合テスト
- `tests/integration/clean_text_enhance.rs`、`clean_ink.rs`、`clean_mono_despeckle.rs`、`clean_figure_protection.rs`、`clean_dewarp.rs`、`clean_layer2.rs` を全緑維持する（バイト/画質回帰の検出）

### 単体テスト
- ガウスソルバ: 既知解、特異/部分ピボット、10x10 と 8x9 の次数差
- 8 連結成分: 斜め連結・孤立点・境界・空入力・キャンセル（該当時）
- luma: 0/255/中間値・グレー/カラー、chroma guard の境界 40/16/238/255、blend の p=0/0.5/1
- DPI/長辺: native 上限、長辺超え、最小 DPI、超解像入力、`MAX_ANALYSIS_DIM_PX` 参照の一致

## 実装アプローチ
- **Outside-In**: 既存 clean 系テストをベースライン green にし、プリミティブの単体テストを追加
- **Red-Green-Refactor**: 1 プリミティブずつ抽出し、抽出前後で対象テストと出力一致を確認
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `luma_rgb` と chroma guard/blend の統一
  3. ガウスソルバ共通化（3 箇所）
  4. 8 連結成分ヘルパ抽出（protect → curves → 必要なら filters/border）
  5. DPI/長辺クランプ・`MAX_ANALYSIS_DIM_PX` の統一
  6. `RUSTC_WRAPPER="" make ci`

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 03（`border.rs` の定数/閾値整理と競合回避）
- テスタビリティ: 数値ヘルパは純粋関数として単体テスト可能。画像パイプラインは既存統合テストで回帰検出
- 非機能要件: 出力画素・係数・PDF バイトの完全一致を優先。f32/f64 の演算順・丸めを変えない。`I3` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "0\.299|0\.587|0\.114" src/clean src/detector --glob '*.rs'
rg -n "solve_surface_system|solve_gauss|gauss" src/clean --glob '*.rs'
rg -n "visited|stack|component" src/clean/protect.rs src/clean/dewarp/trace/curves.rs src/clean/border.rs
rg -n "MAX_ANALYSIS_DIM_PX|2048" src/clean src/detector --glob '*.rs'
rg -n "effective_target_dpi|effective_super_res_input_dpi|long_side" src/clean/enhance --glob '*.rs'
```
確認結果:
- ガウス消去は `raster.rs`・`fit.rs`・`model.rs` の 3 箇所
- 8 連結 BFS は `protect.rs` に 2 実装、`curves.rs` に 2 実装、`filters.rs`/`border.rs` にも同型が存在
- 輝度式が約 10 箇所に散在
- chroma guard と protect blend が `filters.rs` の 3 関数で重複
- DPI/長辺クランプが `enhance/mod.rs`・`apply.rs`・`post_dewarp.rs` に重複、`2048.0` が 3 定義

### 実装手順
1. ベースライン確認と各プリミティブの単体テスト追加
2. `luma_rgb` を配置して全置換（型・キャストを確認）
3. chroma guard/blend を抽出して 3 関数から呼び出し
4. 共通ガウスソルバを実装して 3 箇所を置換（部分ピボット条件・ゼロ除算扱いを確認）
5. 8 連結成分イテレータを実装し、BFS ごとに探索順・bbox 計算の等価を確認して移行
6. DPI/長辺ヘルパと `MAX_ANALYSIS_DIM_PX` を統一
7. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- ガウス消去は部分ピボット選択の不等式・ゼロ判定閾値・列順が結果を変える。旧実装ごとの差がないか確認する
- 8 連結 BFS は探索順が出力（例: dewarp 曲線選択・despeckle 連結判定）に影響しうる。スタック順・近傍順を 1 箇所でも変えない
- luma は f32 と f64 の両方で使われている。f32 を f64 に昇格させると画素値が変わる可能性があるため型を保持する
- `src/clean/border.rs` は PBI 03 と共有するため、03 の変更を先に取り込んでから着手する
- キャンセル判定は 03 のヘルパを使い、独自実装を増やさない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（画素/PDF 出力一致の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する（別 PBI・アーカイブ操作は今回の所有範囲外のため未実施）

## 実装結果メモ（2026-12-28）
- 変更ファイル: `src/clean/enhance/raster.rs`, `filters.rs`, `post_dewarp.rs`, `apply.rs`, `mod.rs`, `src/clean/dewarp/model.rs`, `trace/fit.rs`, `trace/curves.rs`, `src/clean/protect.rs`, `src/clean/border.rs`, `src/clean/compose.rs`, `src/detector/image.rs`, `src/detector/analyze.rs`
- 共通プリミティブ:
  - `src/clean/enhance/raster.rs` に `solve_gauss<const N: usize>`（部分ピボット・`1e-12` 特異判定・有限性検証）を置き、surface 10 次・dewarp fit 2/3/5/10 次・homography 4 隅 8 次連立の 3 実装を移行
  - 同ファイルに `luma_rgb(r,g,b)` と `for_each_component_8` / `try_for_each_component_8` / `for_each_component_4` / `for_each_component_4_bfs` を追加し、`filters.rs`・`raster.rs`・`post_dewarp.rs`・`detector/image.rs` の輝度式と `protect.rs` 2 箇所・`curves.rs` 2 箇所・`filters.rs` の孤立点探索・`border.rs` の 4 連結 BFS を移行（探索順・近傍順を維持）
  - `filters.rs` に `high_luma_chroma_gate` / `high_luma_guard_weight` / `high_luma_ramp` / `blend_with_protection` を追加し、whiten・darken ink・enhance text の 3 経路から利用
  - `enhance/mod.rs` に `effective_dpi_capped` と `clamp_long_side_to_pixels` を追加し、`effective_target_dpi` / `effective_super_res_input_dpi` / `apply.rs` / `post_dewarp.rs` の差分を引数化
  - `MAX_ANALYSIS_DIM_PX`（f64 `2048.0`）を `enhance/mod.rs` に単一化し、`compose.rs` と `detector/analyze.rs` はそこを参照
- 追加単体テスト: `solver` の既知解・部分ピボット・特異/非有限・8x8/10x10、8 連結/4 連結成分の斜め連結・孤立・境界・空入力・キャンセル伝播、`luma_rgb` の 0/255/中間/グレー/カラー、chroma guard 境界（16/28/40・238/246.5/255）、blend の p=0/0.5/1、DPI/長辺クランプ/超解像入力/解析上限
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` 全緑（Rust nextest 836 passed / 0 skipped、既存 integration/e2e/guard、GUI バックエンド、JS 265 tests、Python/shell/JSON 検査すべて成功）
