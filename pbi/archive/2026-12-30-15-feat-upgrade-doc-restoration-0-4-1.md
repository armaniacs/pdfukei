# PBI: `doc-restoration` を `0.3.0` から `0.4.1` へ更新・追随する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: PBI 14（`pbi/2026-12-30-14-feat-upgrade-orono-tiny-0-2-9.md`）

## ユーザーストーリー
CLI / GUI で 2x 超解像（`--super-res`）を使ってスキャン PDF を清書する利用者として、最新の `doc-restoration` `0.4.1` に追随した `pdfukei` を使いたい、なぜならタイル推論・背景処理の高速化とメモリ使用量削減の恩恵を既存の操作性・モデル互換性を保ったまま受けられるから

## ビジネス価値
- 上流 `doc-restoration` 0.4.0〜0.4.1 の最適化（行並列平面演算 `RowParallelGuard`・van Herk dilate・union-find 成分ラベリング・256 行バンド縦 box blur・内製 Catmull-Rom 2x・共有 `bg8` 計算・タイル並列化）を取り込み、ONNX 経路の速度（-3.4%〜-8.1%）とピーク RSS（-4.2〜-16.0 MB）を改善する。
- 0.4.0 の semver マイナー更新（古典経路・マスク・アップサンプルの丸め差および `mask_stats.mean_weight` 最終 ULP 差）と公開 API 互換性を検証・明文化し、将来の追随負荷を抑える。
- 測定方法: `make ci`、`model_manifest_parity`、`docs_site`、実モデル E2E（`e2e_super_res`）および `threads: 0` 連続実行での決定性確認。

## BDD受け入れシナリオ

```gherkin
Scenario: 公式 v0.1.0 モデルと doc-restoration 0.4.1 で 2x 超解像が正常かつ決定的に動作する
  Given Cargo.toml が doc-restoration = "=0.4.1" に固定され、ローカルに公式 v0.1.0 2x モデルがある
  When 利用者が --super-res と --super-res-model-dir を指定して PDF を処理する（および同一入力で 2 回推論する）
  Then 出力 PDF は物理 MediaBox 寸法を維持したまま 2 倍の画素寸法を持ち、同一入力での 2 回の推論出力がバイト一致する
  And ModelManifest::official() のファイル名・サイズ・SHA-256・URL が既存定数およびバンドルマニフェストと完全一致する

Scenario: モデル不備・オフライン未取得・禁止依存を確実に拒否する
  Given doc-restoration = "=0.4.1" のアダプタとアーキテクチャガードが有効である
  When 欠落・サイズ不一致・改ざんモデルまたはオフライン未取得キャッシュで --super-res を実行する
  Then 出力ファイルを一切生成せず明示的なエラーで失敗する
  And Cargo.lock の doc-restoration 依存ツリーに ureq や ort 系ネイティブランタイムが含まれない
```

## 受け入れ基準
- [x] `Cargo.toml` が `doc-restoration = "=0.4.1"` に exact pin されている
- [x] `tests/guards/architecture_guard.rs` の `doc_restoration_is_exact_pinned_without_download_or_native_features` が `=0.4.1` を検証している
- [x] 0.4.1 の公開 API / 挙動互換性が確認され、必要ならアダプタ層（`src/clean/super_res.rs`）が追随済みである
- [x] 実モデル E2E（`tests/e2e/e2e_super_res.rs`）で `threads: 0`（0.4.x `RowParallelGuard` 有効）の 2x 出力寸法・物理 `MediaBox` 維持・同一入力の決定性が検証されパスしている
- [x] `Cargo.lock` の `doc-restoration` が `0.4.1`、`tract-onnx` が `0.23.11` 単一、`serde_json` に `preserve_order` が無効、`ureq` / `ort` 系非依存である
- [x] バージョン参照箇所（`src/clean/super_res.rs`、`src/clean/super_res_model_store.rs`、`src/clean/enhance/apply.rs`、`README.md`、`docs/guide.html`、`docs/en/guide.html`）および `CHANGELOG.md` の `[Unreleased]` が更新されている
- [x] `make ci` および `PDFUKEI_REAL_SUPER_RES_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_super_res` が全件パスする（スキップなし）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_super_res.rs`: 欠落/空/サイズ不一致/改ざんモデル拒否・オフライン拒否・dry-run fail-fast・上書きガードに加え、`PDFUKEI_REAL_SUPER_RES_MODEL_DIR` を指定して実モデル 2x 超解像（物理 `MediaBox` 維持・2x 画素寸法・連続 2 回推論の決定性・`protect_figures` 有効/無効）を検証する

### 統合テスト
- `tests/integration/clean_super_res.rs`: モックバックエンドによる 2x 埋め込み・2100px/4200px 上限・二重白化回避・`protect_figures` 伝播・`no_clean_pages` / `off`・キャンセル・無効時バイト一致
- `tests/guards/architecture_guard.rs`: `doc-restoration = "=0.4.1"` exact pin および `ureq`/`ort` 非依存ガード
- `tests/guards/model_manifest_parity.rs`: `scripts/restoration-models-doc-restoration.json`・`super_res_model_store.rs`・`doc_restoration::ModelManifest::official()` の三者一致
- `tests/guards/docs_site.rs`: `docs/guide.html` と `docs/en/guide.html` の日英整合

### 単体テスト
- `src/clean/super_res.rs`: `load_from_dir_rejects_missing_and_wrong_size_and_corrupt_model`・`validate_upscaled_dimensions_requires_exact_2x`
- `src/clean/super_res_model_store.rs`: `constants_match_doc_restoration_official_manifest` および解決優先順位・キャッシュ検証

## 実装アプローチ
- **Outside-In**: まず `tests/guards/architecture_guard.rs` の期待値を `=0.4.1` に更新し、さらに `tests/e2e/e2e_super_res.rs` に実モデル 2x 決定性検証（2 回連続実行・画素寸法・`protect_figures`）を追記して RED を確認する。次に `Cargo.toml` 更新と `cargo update -p doc-restoration` を実行し、コンパイル・API 追随・ドキュメント更新・全検証を通す
- **Red-Green-Refactor**: ガード RED → 更新・追随 GREEN → 差分確認・不要変更の整理
- **リファクタリング**: 0.10.5 スコープ外（`restore_batch` 導入や並列度チューニングは 0.10.6 で実施）

## 見積もり
3 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 14（`Cargo.toml`・`Cargo.lock`・`CHANGELOG.md` を共有するため直列）
- テスタビリティ: `~/Library/Caches/pdfukei/restoration-models/doc-restoration` に公式 `v0.1.0` モデルが存在する。CI の既定実行はオフラインでモック・合成異常系のみ実行する
- 非機能要件: `doc-restoration 0.4.x` は `threads != 1`（`pdfukei` は `threads: 0`）で `RowParallelGuard` を有効化し、行並列と直列は同一バージョン内で bit-exact。`0.3.x` との間には丸め差・`mask_stats.mean_weight` 最終 ULP 差があり得ることを `CHANGELOG.md` に明記する
- 0.10.6 への申し送り: `Restorer::restore_batch` 活用やスレッド数チューニング・ベンチマークハーネス拡張は 0.10.6 で検討する

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -rn "doc-restoration\|doc_restoration\|0\.3\.0" Cargo.toml src/ tests/ README.md docs/guide.html docs/en/guide.html
```
確認結果:
- `Cargo.toml` は `doc-restoration = "=0.3.0"` に固定されており、**`0.4.1` は未導入**。
- 事前 API 調査で `src/clean/super_res.rs` が参照する全公開型（`ModelManifest`・`ModelSpec`・`RegionPolicy`・`RestorationError`・`RestorationMethod`・`RestoreRequest`・`Restorer`・`RestorerConfig`・`ScaleMode`・`TextRegionConfig`）は 0.4.1 でもソース互換。
- `manifest.json`（公式 `v0.1.0` 3 モデル）は不変で、`text-first-2x-t128-v0.1.0` の SHA-256 も完全一致。
- `doc-restoration` のバージョン表記が `src/clean/super_res.rs:33`・`src/clean/super_res_model_store.rs:42`・`src/clean/enhance/apply.rs:445`・`README.md:27`・`docs/guide.html:298`・`docs/en/guide.html:298`・`tests/guards/architecture_guard.rs:1130-1131` に存在する。

### 実装手順
1. `tests/guards/architecture_guard.rs` の exact pin 期待値を `doc-restoration = "=0.4.1"` に更新し、RED を確認する
2. `tests/e2e/e2e_super_res.rs` の `cli_super_res_real_model_opt_in`（または実モデルテスト）で、2x 出力寸法・`MediaBox` 維持・連続 2 回実行の決定性（出力ストリーム一致または画像画素一致）を検証するように補強する
3. `Cargo.toml` の `doc-restoration = "=0.3.0"` を `doc-restoration = "=0.4.1"` に更新し、`cargo update -p doc-restoration` を実行する
4. `cargo check --workspace --all-targets` で API 追随の要否を確認する（コンパイルエラーがあれば `src/clean/super_res.rs` 等の最小限の追随にとどめ、想定外の大規模変更が必要なら再計画する）
5. 上記 6 箇所のバージョン参照（日英 `guide.html` を同時更新）と `CHANGELOG.md` の `## [Unreleased]` を更新する
6. `cargo tree -i tract-onnx`・`cargo tree -e features -i serde_json`、`make ci`、および `PDFUKEI_REAL_SUPER_RES_MODEL_DIR="$HOME/Library/Caches/pdfukei/restoration-models/doc-restoration" cargo test -p pdfukei --test e2e e2e_super_res` を実行して全件パスを確認する

### 落とし穴
- `docs/guide.html` と `docs/en/guide.html` は `tests/guards/docs_site.rs` で対称性を検証される。片方だけ更新しないこと
- `pdfukei` 側の既存ユニット/統合テストが `0.3.x` の丸め差を暗黙に前提にしていないか確認する（実モデル PDF の `/Producer` やメタデータにタイムスタンプが含まれる場合は PDF バイト列ではなく埋め込み画像ストリームで決定性を比較する）
- `0.4.1` は `0.4.0` に e2e smoke 負荷時タイムアウト修正を加えた最新安定版であり、クレート本体の最適化内容は `0.4.0` 相当

## Definition of Done
- [x] 全BDDシナリオが自動テスト（実モデル E2E + 統合 + ガード + ユニットテスト）として実装・実行されパスする
- [x] `make ci` が全件パスする
- [x] 依存不変条件（`tract-onnx 0.23.11` 単一、`serde_json/preserve_order` 無効、`ureq`/`ort` 非依存、モデルマニフェスト三者一致）を確認済み
- [x] ソースコメント・`README.md`・`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
