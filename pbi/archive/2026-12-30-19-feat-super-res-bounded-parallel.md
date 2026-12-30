# PBI: `--super-res` 複数ページ有界並列パイプラインと所有バッファ受け渡しを導入する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: PBI 18

## ユーザーストーリー
複数ページのスキャン PDF を `--super-res` で高解像度化する利用者として、ピークメモリを爆発させず、かつキャンセルと進捗表示が正しく効く高速な超解像処理を使いたい、なぜなら `doc-restoration 0.4.1` のタイル推論は単一ページ内で逐次実行されるため、複数ページ直列処理では CPU が遊んで待ち時間が長すぎるから

## ビジネス価値
- Stage 1 実測（`doc-restoration 0.4.1`、16 ページ）で、全ページ出力 PDF SHA-256 ビット完全一致のまま `seq-copy t=0` `53040.1ms / 989.8 MiB` → `bounded w=2 t=0` `32800.9ms / 1544.3 MiB`（**1.62×、-38.2%**）を達成。
- `restore_batch` 直接利用時の `3431.0 MiB` RSS 爆発やキャンセル不能を回避し、毎ページの `rgb.to_vec()` も `upscale_2x_rgb_owned` でゼロコピー化する。
- 測定方法: 6 ページ混在統合テスト（ビット完全一致・単調進捗・途中キャンセル/エラー）、4 ページ実モデル決定性 E2E、PBI 20 定量ベンチマーク。

## BDD受け入れシナリオ

```gherkin
Scenario: 複数ページ超解像が有界 2 並列でビット完全一致のまま高速に完了する
  Given ラスターページとスキップ/素通りページが混在する 6 ページの PDF と 4 コア以上の環境がある
  When 利用者が --super-res で処理を実行する
  Then 2 ワーカーの有界パイプライン（threads: 0）で処理され、ページ順の単調な進捗が通知される
  And 出力 PDF は 1 ワーカー実行時とバイト完全一致する

Scenario: 投機実行や低コア環境および単一ページでは 1 ワーカーにフォールバックする
  Given 投機実行モード、対象ラスター 1 ページ以下、または利用可能コア数が 4 未満である
  When Layer 2 超解像を実行する
  Then ワーカー数は 1 に制限され、不要なスレッド生成や前景との競合を起こさない

Scenario: 並列超解像中のキャンセルやエラーでデッドロックせず終了する
  Given 複数ページの並列超解像パイプラインが実行中である
  When 途中でキャンセルが要求される、またはいずれかのページがエラーを返す
  Then チャネル受信端・送信端を適切に解放して全ワーカーが速やかに停止し、CleanCancelled または最初のエラーが返る
```

## 受け入れ基準
- [x] `src/clean/super_res.rs` の `SuperResBackend` に既定実装付き `upscale_2x_rgb_owned` が追加され、`DocRestorationBackend::restore_rgb_owned` が `rgb.to_vec()` を介さず `RgbImage::from_raw` へ直接 move する（`RestorerConfig { threads: 0, use_plan_cache: true, .. }` 維持）
- [x] `src/clean/enhance/apply.rs` の `apply_super_res_to_page` が `std::mem::take(&mut page.rgb)` と `upscale_2x_rgb_owned` を使用する
- [x] `super_res_page_workers(available, total_raster_pages, speculative)` が `speculative || total_raster_pages <= 1` で `1`、それ以外は `available >= 4` で `2` / 未満で `1` を返す
- [x] `Layer2Job` に `speculative: bool` が追加され、`clean.super_res && job.super_res_backend.is_some() && workers > 1` のとき有界並列パイプライン（単一 `hayro` プロデューサ → `sync_channel(1)` → `Arc<Mutex<work_rx>>` → `workers` ワーカー → `BTreeMap` で厳密順反映 + 単調 `job.on_page` 進捗 + `reachable_before.difference(&reachable_after)` GC）が実行される
- [x] `src/splitter.rs` と `src/speculative.rs` が内部 `PostPlanContext` / `split_pdf_bytes_for_speculative` 経由で `speculative: bool` を伝播し、`run_local_speculative_stage_with_backend` は `true`（`workers = 1`）を渡す（既存 `pub` シグネチャは不変）
- [x] `CHANGELOG.md` の `[Unreleased]` が更新されている
- [x] `make ci` および `PDFUKEI_REAL_SUPER_RES_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_super_res`（4 ページ実モデル決定性テストを含む）が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_super_res.rs`: 4 ページ PDF に対してローカル実モデルで `--super-res` を実行し、全ページ処理成功と決定性を検証する

### 統合テスト
- `tests/integration/clean_super_res.rs`:
  - 6 ページ混在 PDF（スキップ・素通り・ラスター）で並列結果と 1 ワーカー結果のバイト完全一致
  - 進捗通知の単調性
  - バッチ途中キャンセルでデッドロックせず `CleanCancelled` が返ること
  - バッチ途中エラーでデッドロックせず最初のエラーが返ること

### 単体テスト
- `src/clean/super_res.rs`: `upscale_2x_rgb_owned` の基本動作・境界値
- `src/clean/enhance/apply.rs`: `super_res_page_workers` の全条件マトリクス、および `upscale_2x_rgb_owned` 呼び出し確認

## 実装アプローチ
- **Outside-In**: まず 6 ページ混在統合テスト・実モデル 4 ページ E2E・`super_res_page_workers` 単体テストを書いて失敗を確認し、所有バッファ受け渡しと有界並列パイプラインを実装して GREEN にする
- **Red-Green-Refactor**: 共通の 1 ページ処理ヘルパ `process_rendered_page` を抽出し、直列経路と並列経路の重複をなくす
- **リファクタリング**: 既存 `pub` API シグネチャは変更しない。保護・白化重複排除は Stage 1 実測で不要と確認済みのため触らない（不採用案 #8）

## 見積もり
3 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 18（`src/speculative.rs`・`CHANGELOG.md`・台帳の直列共有）
- テスタビリティ: 決定的モック `SuperResBackend`（起動待ちバリア / 特定ページエラー注入 / キャンセルフラグ）で並列制御とデッドロック不在を決定的に検証できる
- 非機能要件: `Restorer::restore_batch` は 16p で 3,431 MiB かつキャンセル不能のため不採用（#4）。`threads: 1` は全並列度で低速・高 RSS 傾向のため `threads: 0` を維持（#5）。既定 `w=3`/`w=4` は RSS +606〜+753 MiB のため `w=2` を既定とする（#6）。

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -n "fn upscale_2x_rgb\|struct DocRestorationBackend\|struct Layer2Job\|fn apply_super_res_to_page\|fn run_local_speculative_stage_with_backend" src/clean/super_res.rs src/clean/enhance/apply.rs src/clean/enhance/mod.rs src/splitter.rs src/speculative.rs
```
確認結果:
- `src/clean/super_res.rs:24` に `upscale_2x_rgb`（借用スライスのみ）と `DocRestorationBackend`（34 行）があるが、`upscale_2x_rgb_owned` は**未実装**。
- `src/clean/enhance/apply.rs:197` の `apply_layer2_pages` は直列処理のみであり、有界並列パイプラインは**未実装**。
- `src/speculative.rs:742` に `run_local_speculative_stage_with_backend` がある。

### 実装手順
1. `upscale_2x_rgb_owned` 単体テスト・`super_res_page_workers` 単体テスト・`tests/integration/clean_super_res.rs` 6p 統合テスト・`tests/e2e/e2e_super_res.rs` 4p 実モデルテストを追加して RED を確認する
2. `src/clean/super_res.rs` に `upscale_2x_rgb_owned` と `DocRestorationBackend::restore_rgb_owned` を実装する
3. `src/clean/enhance/apply.rs` および `mod.rs` で `process_rendered_page` 抽出、`apply_super_res_to_page` の owned 呼び出し、`super_res_page_workers`、`Layer2Job.speculative`、`apply_layer2_pages_parallel` を実装する
4. `src/splitter.rs` と `src/speculative.rs` で `SplitRunContext` 経由の `speculative: bool` 配線を追加する
5. `CHANGELOG.md` 更新、`RUSTC_WRAPPER="" make ci`、`PDFUKEI_REAL_SUPER_RES_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_super_res` を通す
6. 本 PBI を `DONE` として `pbi/archive/` へ移動し、台帳を更新する

### 落とし穴
- `std::thread::scope` 内でワーカーを起動した直後、**メインスレッドが保持する `shared_rx`（`Arc<Mutex<work_rx>>` の参照または元の `work_rx`）と `res_tx` を確実に drop する**こと（drop 漏れがあると結果受信ループが永久に終了しない）
- `hayro` の `Pdf` と `RenderCache` は単一プロデューサスレッド内に閉じ込め、事前分類（スキップ/素通り/ラスター判定と `estimate_native_dpi`）はメインスレッドで完了させてから並列化する
- `BTreeMap` で `slot_pos` 昇順にドレインして `replace_page_with_image` / `update_layout_after_replace` / `dto_pages` を適用することで、1 ワーカー時とバイト完全一致を保つ

## Definition of Done
- [x] 全BDDシナリオが自動テスト（実モデル E2E + 6p 統合 + 単体テスト）として実装されパスする
- [x] `make ci` および `e2e_super_res` が全件パスする（スキップなし）
- [x] `CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
