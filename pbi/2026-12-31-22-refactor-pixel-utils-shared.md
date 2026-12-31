# PBI: 画素変換と双一次軸テーブルを中立モジュールへ集約する

> **ステータス**: **READY**（未着手）
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）— 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
pdfukei の保守担当として、輝度変換・RGBA over-white 変換・双一次サンプリングの軸テーブル生成を 1 つの中立モジュールに集約し、`clean` が画素変換のために `detector`/`ocr` を参照しない依存方向にしたい、なぜなら 現在は純粋な画素ユーティリティの居住地が `detector` と `ocr` に分散し、下流の `clean` 各所がそれらを import する逆向き依存と、同型の軸テーブル計算の二重実装が同時に存在し、片方を直したときもう片方の式・丸めが静かに乖離し得るから。

## 優先度
- 台帳: PBI 22（実行順 15・RICE 2.33: R7 I1 C1.0 E3 / 出所: SoC・DRY レビュー 候補14）
- 依存関係: **PBI 18 完了後**（`src/clean/enhance/raster.rs`・`src/clean/protect.rs` を共有するため直列。バッチ B3 で PBI 15 と並列）
- 分類: refactor（byte-identical・出力バイト/数式の演算順を不変に保つ純移動＋薄い委譲）

## 背景（レビュー確定事項・2026-12-31 実測）

### 1. `clean` → `detector`/`ocr` の画素変換依存逆流
パイプライン順は `detector`（検出）→ `splitter`（分割）→ `clean`（清書）→ `ocr`（認識）だが、下流の `clean` が汎用画素変換のために上流/別モジュールを参照している。

- `src/clean/compose.rs:11` `use crate::detector::{MAX_ANALYSIS_DIM_PX, rgba_premul_to_grayscale_on_white};`（使用は `:467` の `rgba_premul_to_grayscale_on_white`）
- `src/clean/orientation.rs:11-14` の `crate::detector::{..., rgba_premul_to_grayscale_on_white}` 取り込み（使用は `:265`）。※ 同ファイルは `analyze_writing_direction_vote` / `OrientationVote` / `PageMetrics` も使うため、これら genuine な detector 機能の依存は残してよい
- `src/clean/dewarp/mod.rs:23` `use crate::detector::rgba_premul_to_grayscale_on_white;`（使用は `:269`）
- `src/clean/enhance/apply.rs:17` `use crate::ocr::render::rgba_premul_to_rgb_on_white;`（使用は `:210`）。`clean` が `ocr` の描画モジュールへ逆参照している
- `src/clean/enhance/raster.rs:15` `pub(crate) use crate::detector::luma_rgb;`（使用は同 `:309`、`src/clean/enhance/filters.rs:7`・`src/clean/enhance/post_dewarp.rs:3` も `raster::luma_rgb` 経由で参照）
- `luma_rgb` の実体定義は `src/detector/image.rs:4-8`（Rec.601 `0.299*r + 0.587*g + 0.114*b`、`f64`、`pub(crate)`）。再輸出は `src/detector/mod.rs:19` と `src/clean/enhance/raster.rs:15`
- なお `MAX_ANALYSIS_DIM_PX`（`src/clean/enhance/mod.rs:38` の再輸出）や `crate::clean::dewarp::trace::mod.rs:19` の `analyze_writing_direction_vote` は解析機能の依存であり本 PBI の画素変換整理の対象外

### 2. RGBA over-white 変換の分散（2 実装）
プレマルチプライ済み RGBA8 を白背景へ合成する処理が `detector` と `ocr` に別実装で存在する。

- `src/detector/image.rs:10-24` `pub fn rgba_premul_to_grayscale_on_white(rgba: &[u8]) -> Vec<f64>` — `f64` で `inv_a = 255.0 - a`、`(c + inv_a).min(255.0)`、続けて `luma_rgb(r, g, b)`
- `src/ocr/render.rs:152-169` `pub fn rgba_premul_to_rgb_on_white(rgba_premul: &[u8], width: u32, height: u32) -> RgbImage` — `u16` で `255u16.saturating_sub(a)`、`(c + inv_a).min(255) as u8`、`rayon` の `par_chunks_exact_mut(3).zip(par_iter)` で並列変換
- 合成の意味は同一（premul + `(255 - a)` を 255 クランプ）だが型・演算経路・並列化・戻り型が異なる。byte-identical を守るには両経路の式と型を保持したまま共通の居場所へ移す必要がある

### 3. 双一次サンプリングの軸テーブル二重実装
可変グリッド写像の per-axis 重みテーブル計算が `clean` 内の 2 箇所で同型に実装されている。

- `src/clean/protect.rs:143-179` `FigureProtectionMap::sampling_table` → `ProtectionSamplingTable { x, y: Vec<(usize, usize, f32)> }`（`:202-207`）。写像式は `(x as f64 + 0.5) * mw as f64 / width as f64 - 0.5` を `[0, (mw-1)]` にクランプし `fx.floor()` と `(fx - x0 as f64) as f32` の重み。補間は `:181-199` `sample_bilinear_with`（`f32` 演算）、参照実装は `:111-140` `sample_bilinear`（`f64` ソースを `f32` 化）
- `src/clean/enhance/raster.rs:602-628` `BackgroundSampleAxes { x, y: Vec<(usize, usize, f64)> }`。写像式は `((x as f64 + 0.5) / 8.0 - 0.5)` を `[0, w8.saturating_sub(1)]` にクランプし `fx - x0 as f64` の重み。補間は `:630-651` `sample_background_bilinear`（`f64` 演算）。参照実装は `:580-600` の `#[cfg(test)] sample_bilinear`（白背景既定値 `255.0`）
- 2 実装は `Vec<(usize, usize, T)>` の軸テーブル＋補間という形が同型だが、`f32` vs `f64`、グリッド寸法の一般式 `mw/width` vs 固定 `1/8.0`、空入力を `0.0` で返すか `255.0` で返すかの既定値が異なる。既存の bitwise parity テストは `src/clean/protect.rs:766-793` `sampling_table_matches_legacy_bilinear_bit_for_bit` と `src/clean/enhance/raster.rs:932-958` `background_sampling_axes_match_legacy_bilinear_bit_for_bit`

### 4. 既存テスト・利用面
- `src/detector/image.rs` の `luma_rgb` は `src/detector/mod.rs:19` で `pub(crate)` 再輸出、`src/clean/enhance/raster.rs:15` から再輸出され `filters.rs:202,437,489,609,779,940,968`・`post_dewarp.rs:170` 等が利用
- `rgba_premul_to_grayscale_on_white` は `src/detector/mod.rs:22` で公開再輸出され、`src/detector/analyze.rs:24,317`・`src/clean/compose.rs`・`src/clean/orientation.rs`・`src/clean/dewarp/mod.rs` が利用
- `rgba_premul_to_rgb_on_white` は `src/ocr/render.rs:81`（内部）と `src/clean/enhance/apply.rs:17,210` が利用

## ビジネス価値
- 輝度・over-white 変換・軸テーブル生成の定義が 1 箇所（中立モジュール）になり、`clean` の画素変換利用箇所から `detector`/`ocr` への依存が消えて、パイプラインの依存方向が「前段 → 後段」の原則に揃う（測定方法: `src/clean/` 内の画素変換シンボル (`luma_rgb` / `rgba_premul_to_grayscale_on_white` / `rgba_premul_to_rgb_on_white`) の `crate::detector` / `crate::ocr` 参照 grep が 0 件）
- 同型の軸テーブル計算が 1 型に集約され、境界条件・丸め・クランプの修正が両経路へ同時に届く。既存の bitwise parity テストと E2E golden が不変を保証する
- `f32`/`f64` の差は明示的な型/コンストラクタに分離され、「とりあえず f64 に揃える」等の暗黙の挙動変更を防ぐ

## BDD受け入れシナリオ

```gherkin
Scenario: 画素変換と軸テーブル抽出後も出力がビット一致する
  Given 複数の広さ・アルファ値の premultiplied RGBA 入力と、複数グリッド寸法・ページ寸法の f32/f64 双一次マップが用意されている
  When 輝度変換・RGBA over-white 変換・双一次軸テーブル生成を中立モジュールへ移動し既存モジュールを委譲/再輸出に差し替える
  Then 既存の parity テスト（sampling_table_matches_legacy_bilinear_bit_for_bit と background_sampling_axes_match_legacy_bilinear_bit_for_bit）が無変更でパスする
  And 追加した変換のビット一致テスト（to_bits/バイト比較）と既存 E2E golden・画像出力テストがすべてパスする

Scenario: clean の画素変換依存が detector/ocr から中立モジュールへ移る
  Given clean/compose.rs・orientation.rs・dewarp/mod.rs・enhance/apply.rs・enhance/raster.rs が画素変換を detector/ocr から import している
  When 中立モジュール（src/pixel.rs 等）が画素変換の正本を持ち各利用者がそこを参照する
  Then src/clean/ 内に画素変換シンボルに対する crate::detector / crate::ocr 参照が 1 件も存在しない
  And 中立モジュールは crate::clean / crate::detector / crate::ocr のいずれにも依存しない

Scenario: 既存の公開 API と利用者コードは無変更で動作する
  Given detector::rgba_premul_to_grayscale_on_white と ocr::render::rgba_premul_to_rgb_on_white と raster::luma_rgb が既存パスで公開・再輸出されている
  When 実体を中立モジュールへ移して既存パスを互換再輸出または薄い委譲にする
  Then 既存の呼び出し元（detector/analyze.rs・clean 各所・ocr/render.rs 内部）はシグネチャ・戻り型を変えずにコンパイル・テスト green を維持する
```

## 受け入れ基準
- [ ] 中立モジュール（例: `src/pixel.rs`、`src/lib.rs` に `pub(crate) mod pixel;` または必要に応じ `pub mod pixel;`）を新設し、`luma_rgb`・RGBA over-white 変換（グレースケール版・RGB 版）・双一次軸テーブルの共通型/生成関数を集約する。中立モジュールは `crate::clean` / `crate::detector` / `crate::ocr` を参照しない（`std`・`rayon`・`image` 等の外部依存のみ）
- [ ] 既存パス互換: `detector::image::luma_rgb`/`detector::mod.rs:19` 再輸出、`clean::enhance::raster::luma_rgb`（`src/clean/enhance/raster.rs:15`）、`detector::rgba_premul_to_grayscale_on_white`（`src/detector/image.rs:12`・`src/detector/mod.rs:22`）、`ocr::render::rgba_premul_to_rgb_on_white`（`src/ocr/render.rs:153`）は、公開・再輸出または薄い委譲で既存の公開シグネチャ・可視性・戻り型を維持する
- [ ] 双一次軸テーブルの二重実装（`src/clean/protect.rs:143-179,202-207` の `ProtectionSamplingTable` と `src/clean/enhance/raster.rs:602-628` の `BackgroundSampleAxes`）が共通型（例: `BilinearAxisTable<T>` / `AxisWeights<T>`）と生成・サンプルヘルパーへ寄せられ、両呼び出し元は薄い委譲または型エイリアス互換で動作する
- [ ] `clean` の画素変換 import が中立モジュール経由に張り替えられる（`src/clean/compose.rs:11`・`src/clean/orientation.rs:11-14` の画素変換部分・`src/clean/dewarp/mod.rs:23`・`src/clean/enhance/apply.rs:17`・`src/clean/enhance/raster.rs:15`）。`orientation.rs` の `analyze_writing_direction_vote` 等 genuine な detector 判定機能の依存は維持してよい
- [ ] 全ビット一致テストを追加/維持し、既存の `sampling_table_matches_legacy_bilinear_bit_for_bit`・`background_sampling_axes_match_legacy_bilinear_bit_for_bit` を無変更でパスさせる。`luma_rgb` の `to_bits` 一致、RGBA over-white のバイト/bit 一致（グレースケールは `Vec<f64>` の `to_bits`、RGB は `RgbImage` バイト一致、透明・半透明・端値 `a=255` を含む）を pin する
- [ ] E2E golden（`tests/e2e/e2e_cli.rs` の CLI golden 群）・既存の clean/detector/ocr テスト・画像系テストがすべて無変更でパスし、出力 PDF/画像/JSON が byte-identical である
- [ ] 既存テストの削除・緩和・スキップがない（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` が全緑（fmt / clippy `-D warnings` / 全 Rust・ガード・E2E テスト）。ドキュメント更新要否を判断し記録する（内部 refactor のため通常は README/CHANGELOG 不要）

## テスト戦略
- **parity/golden 先行 pin 方針**: 実装前に現行の `luma_rgb`・`rgba_premul_to_grayscale_on_white`・`rgba_premul_to_rgb_on_white`・両軸テーブル生成の出力を固定値で pin するテスト（未整備分のみ追加）を用意し、Red → 移動 → Green で bit-identical を検証する。既存の 2 つの bitwise parity テストは無変更のまま green を維持する
- 単体: 中立モジュールに移した各関数の境界ケース（空入力・`width/height = 0 or 1`・`a=0/128/255`・RGB 端値 0/255・グリッド 1x1 等）を `to_bits`/バイト一致で pin
- 構造ガード: `src/clean/` 内の画素変換シンボルの `crate::detector`/`crate::ocr` 参照が 0 件であること、`src/pixel.rs` に `crate::clean`/`crate::detector`/`crate::ocr` 参照がないことを grep または guard テストで確認する
- 回帰: `cargo test -p pdfukei --lib clean::`・`detector::`・`ocr::`、`tests/guards/`、`tests/e2e/`（golden 含む）を実行
- 検証コマンド: `RUSTC_WRAPPER="" make ci`（必要に応じ `make build`）

## 実装アプローチ
1. 新規 `src/pixel.rs`（`src/lib.rs` にモジュール宣言 1 行）を用意し、モジュール doc に「画素変換・双一次サンプリングの共通プリミティブ（パイプライン各層から中立）」と責務を記す
2. `luma_rgb` を `src/pixel.rs` へ逐語移動（Rec.601 `0.299*r + 0.587*g + 0.114*b`、`f64`、`#[inline(always)]` 維持）。`src/detector/image.rs` と `src/clean/enhance/raster.rs` は `pub(crate) use crate::pixel::luma_rgb;` の互換再輸出に差し替える
3. RGBA over-white 変換を 2 経路とも中立モジュールへ移す。グレースケール版は `Vec<f64>` を返す現行シグネチャ・`f64` 演算順・`luma_rgb` 呼び出しを逐語維持。RGB 版は `f32`/`u16` 演算・`rayon` 並列・`RgbImage` 構築を落とさずに実装し、`detector::image` / `ocr::render` の既存 `pub fn` は中立関数への薄い委譲または互換再輸出とする（`src/ocr/render.rs` の戻り型 `RgbImage` と `width * height * 3` 検証 `expect` の挙動を維持）
4. 双一次軸テーブルは `(usize, usize, T)`（最近傍 2 点 index と小数重み `T`）を要素とする共通型を中立モジュールに置き、生成関数は `protect.rs` 用（一般グリッド `mw/width` 写像・`f32` 重み・クランプ `0..(mw-1)`）と `raster.rs` 用（`/8.0` 固定写像・`f64` 重み・クランプ `0..w8.saturating_sub(1)`）を **別コンストラクタ/別型引数で保持** して演算順を変えない。`ProtectionSamplingTable` / `BackgroundSampleAxes` は互換ラッパまたは型エイリアス＋新コンストラクタで既存呼び出し（`filters.rs:474,597,925` 等）を無変更にする
5. `clean` 側の画素変換 import（`compose.rs:11`・`orientation.rs:11-14`・`dewarp/mod.rs:23`・`enhance/apply.rs:17`・`enhance/raster.rs:15`）を `crate::pixel` 参照へ張り替える。`orientation.rs` の detector 判定機能（`analyze_writing_direction_vote` 等）の import は残す
6. parity/境界テストを追加し、`RUSTC_WRAPPER="" make ci` を通す

## 見積もり
- 3 SP（根拠: 中立モジュール新設、3 系統（luma・RGBA over-white 2 種・軸テーブル 2 種）の逐語移動＋互換再輸出/委譲、parity テスト追加と E2E golden 確認。ロジック変更はないが f32/f64 と演算順の保持確認を伴う）

## 技術的考慮事項
- **public API 互換**: `detector::rgba_premul_to_grayscale_on_white`（`src/detector/mod.rs:22` で公開再輸出）と `ocr::render::rgba_premul_to_rgb_on_white`（`pub fn`）は外部・他モジュールから参照される。既存パスの型・可視性を変えず、中立モジュールへの委譲または `pub use` 再輸出で互換を保つ。`luma_rgb` は `pub(crate)` のまま
- **f32/f64 差の保持**: `ProtectionSamplingTable` は重み `f32`・補間も `f32` 式（`sample_bilinear_with`、`protect.rs:181-199`）、`BackgroundSampleAxes` は重み `f64`・補間も `f64` 式（`sample_background_bilinear`、`raster.rs:630-651`）。共通型をジェネリック化しても、各経路の型パラメータと式・キャスト位置・演算順を 1 文字も変えない。`f64`→`f32` キャスト位置（`protect.rs:163,175` の `(fx - x0 as f64) as f32`）も維持する
- **写像式の演算順**: `protect` は `(x as f64 + 0.5) * mw as f64 / width as f64 - 0.5`、背景は `(x as f64 + 0.5) / 8.0 - 0.5`。数学的には近いが浮動小数の結合順が異なるため、共通化の際に式を「統一」せず個別コンストラクタで原式を保持する（`background_sampling_axes_match_legacy_bilinear_bit_for_bit` が全 bit 比較で検出する）。空入力時の既定値も `protect` は `0.0`（`sampling_table` は空テーブル、補間は `self.values.is_empty()` で `0.0`）、背景は `255.0` で異なるため引数/呼び出し側で保持する
- **RGBA over-white の型差**: グレースケール版は `f64` の `inv_a = 255.0 - a` / `(c + inv_a).min(255.0)` と `luma_rgb`、RGB 版は `u16` の `saturating_sub` / `min(255)` と `rayon` 並列。数値的には同じ合成でも丸め・型が異なるため一本化せず中立モジュール内に 2 関数として残す（戻り型 `Vec<f64>` と `RgbImage` も現行維持）
- **PBI 18 との順序**: PBI 18 が `raster.rs`・`protect.rs` の境界ガード（`checked_rgb_len`・`ProtectionSamplingTable` の寸法保持等）を追加するため、本 PBI は 18 の完了後にその最終形を土台に実施する。18 の変更（`protect.rs:143-199` の境界チェック等）を壊さず移動・委譲する
- **無関係な detector 機能**: `orientation.rs`・`dewarp/trace/mod.rs` の書き方向解析や `MAX_ANALYSIS_DIM_PX` は画素変換ではないため本 PBI で移さない
- **性能**: 軸テーブルはページあたり 1 回生成・画素ループで再利用する現行構造を維持し、`#[inline(always)]` のサンプラも維持する。RGBA→RGB の `rayon` 並列を直列化しない

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "rgba_premul_to_grayscale_on_white\|rgba_premul_to_rgb_on_white\|luma_rgb" src/
grep -rn "ProtectionSamplingTable\|sample_bilinear_with\|BackgroundSampleAxes\|sample_background_bilinear" src/
grep -rn "crate::detector\|crate::ocr" src/clean/
```
既実装確認済み（2026-12-31 実測）: 上記の定義・利用箇所は未統合のまま現存（`src/pixel.rs` は未作成）。

### 実装手順
1. 現状の `cargo test -p pdfukei --lib clean:: protect::` 等でベースラインを確認し、`sampling_table_matches_legacy_bilinear_bit_for_bit`・`background_sampling_axes_match_legacy_bilinear_bit_for_bit` が green であることを確認
2. 未 pin の変換（`luma_rgb` 端値は既存 `raster.rs:663-673` にあり、over-white 2 種）の parity テストを先に追加（Red → Green で使える固定オラクルを持つ）
3. `src/pixel.rs` を作成し、`luma_rgb` → over-white 変換 2 種 → 軸テーブル共通型の順に逐語移動し、既存パスは再輸出/薄い委譲へ差し替える
4. `clean` の import 張り替えと `cargo check`・`cargo clippy --all-targets -- -D warnings` で未使用 import 整理
5. `RUSTC_WRAPPER="" make ci` を実行し、golden・parity が全緑であることを確認。テスト件数と grep 結果を記録する

### 落とし穴
- `src/clean/enhance/raster.rs` のテストは `use super::*;` で `luma_rgb` を参照している。再輸出が `pub(crate) use` のままで解決されるか確認する
- `BackgroundSampleAxes::new` は `w8.saturating_sub(1)` を使っており、`protect.rs` の `(mw - 1)` とは空/ゼロ寸法時の挙動が異なる。この差を統合しない
- `ocr::render::rgba_premul_to_rgb_on_white` は `take = pixel_count.min(pixels.len())` で短いバッファを許容する現行挙動がある。入力長検証の挙動を変えない
- `src/clean/enhance/apply.rs` の import 変更だけを理由に `Cargo.toml` の依存関係を変更しない（`image`・`rayon` は既依存）
- `make ci` は clippy `-D warnings` を含む。移動後に残る未使用 import/再輸出警告を放置しない
- アーキテクチャ guard や golden テストの `lib.rs` モジュール列挙・docs_site 等に影響がないか確認する（`src/pixel.rs` の追加は既存 guard の禁止パターンに抵触しない想定だが、実装時に確認する）

## Definition of Done
- [ ] 全 BDD シナリオが自動テスト（parity/golden・参照ゼロ確認・既存呼び出し互換）として実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑（fmt / clippy `-D warnings` / 全 Rust・guard・E2E テスト）
- [ ] ドキュメント更新判断済み（ユーザー向け変更の有無を確認し、README/CHANGELOG の要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
