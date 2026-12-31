# PBI: Layer 2 直列/並列の計画・スロット・コミット・GC・DTO を共有化する

> **ステータス**: `READY`
> **作成日**: 2026-12-31
> **種別**: refactor
> **実行順**: 12 / 15
> **RICE**: 3.2（Reach 8 / Impact 2 / Confidence 1.0 / Effort 5）
> **依存**: PBI 11（`src/clean/enhance/apply.rs` を共有）
> **出所**: `.holistic-review-tmp/holistic-2026-12-31.md` の 19（候補2）、台帳 [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
メンテナとして、Layer 2 の直列実行と並列実行で重複している「ページ計画・スロット・PDF コミット・GC・DTO 生成」を共有ヘルパに集約したい、なぜなら現在は同じ規則が 2 経路（さらに no-raster 経路を含め 3 箇所）に手書き重複しており、スキップ理由・DTO 項目・GC・キャンセル判定の変更が片方だけに適用されるドリフトが起きるから

## ビジネス価値
- Layer 2 の出力仕様（出力 PDF・DTO 内容・エラー型・キャンセル・進捗）を定義するコードを 1 箇所に集約し、今後の Layer 2 改修（PBI 21 の DTO 網羅保護を含む）の変更漏れを防ぐ。
- 直列/並列の違いを「実行戦略（ワーカーの構成）」だけに限定し、新しい実行戦略やテスト用戦略を追加しやすくする。
- refactor のため出力 PDF バイト・DTO JSON・エラー文言・キャンセル挙動・進捗呼び出しは完全に不変（測定方法: 既存の Layer 2 統合/CLI E2E/単体テスト全緑＋直列/並列の出力等価テスト）。

## 背景（現状）
2026-12-31 時点のベースライン（PBI 11 適用前。PBI 11 適用後は行番号がずれるため関数名で再確認すること）:

- `src/clean/enhance/apply.rs:353-599` の `apply_layer2_pages_serial` と `src/clean/enhance/apply.rs:674-951` の `apply_layer2_pages_parallel` が以下をそれぞれ手書きで重複実装している。
  - unified canvas 計算: 直列 `:371-381` / 並列 `:690-700`（`unified_target_size_for_layout` 呼び出しは同一）
  - スロット計画ループ: 直列 `:383-425` / 並列 `:702-740`（`indices`・`skip_reasons` の zip、`check_cancel`、`ParallelSlot::Skipped` / `PassThrough` / `Raster` 判定、`estimate_native_dpi` + `Layer2RenderPlan::compute` による `Layer2PageRequest` 生成が同一）
  - split PDF の直列化と `Arc` 化・エラー文言 `"Failed to serialize split PDF for Layer 2 whitening"`: 直列 `:427-434` / 並列 `:743-751`
  - スロット順コミット（Skipped DTO、PassThrough DTO、`replace_page_with_image`、`update_layout_after_replace`、`processed_page_dto` 押下、`next_slot` 前進）: 直列 `flush_serial_layer2_slots` `:601-660` / 並列の `flush_ready` クロージャ `:760-805`
  - GC（`reachable_before` / `reachable_after` の差分オブジェクト削除）: 直列 `:427,584-589` / 並列 `:743,936-941`
  - `CleanReport { summary: CleanSummaryDto { layer1_enabled: false, layer2_enabled: true, pages } , warnings }` の組み立て: 直列 `:591-598` / 並列 `:943-950`
- スロット列挙型 `ParallelSlot`（`apply.rs:662-666`）は直列側でも `ParallelSlot::...` として使われており、名前と実体が直列/並列の責務と食い違っている。
- no-raster 経路（`src/clean/enhance/mod.rs:292-304`）が `skip_reasons` から Skipped/PassThrough DTO を組み立てるループを第 3 に持つ。`push_skipped_layer2_dto` / `push_pass_through_layer2_dto`（`mod.rs:362-397`）は既に共有だが、計画からの DTO 列構築自体は重複している。
- **進捗順序の既存意味の差異**: 直列は `flush_serial_layer2_slots` 内 `apply.rs:649-652` でコミット（スロット）順に `on_page(processed_raster_pages, total_raster_pages)` を呼ぶ（Raster スロットのみで Skipped/PassThrough では呼ばない）。並列は結果受信ループ `apply.rs:899-902` で完了順に `on_page(completed_raster_pages, total_raster_pages)` を呼ぶ（受信時に呼ばれ、完了カウントは 1 ずつ単調増加）。この 2 つの順序は現状で意味が異なり、統合時に誤って同一視すると挙動が変わる。
- エラー型・文言も複製されている（例: 直列の `"Layer 2 renderer worker stopped unexpectedly"` / `"Layer 2 encoder worker stopped unexpectedly"` / `"Layer 2 pipeline committed {next_slot} of {} pages"` `apply.rs:503-506,511-512,561-566`、並列の `"Parallel super-resolution completed {completed} of {total} pages"` `apply.rs:919-922`）。これらは PBI 11 の変更対象を含むため、本 PBI は文言・型・発生条件を一切変えない。

## BDD受け入れシナリオ

```gherkin
Scenario: 直列実行と並列実行が同一の出力 PDF と DTO を生成する
  Given スキップ・素通り・ラスター（グレー/カラー/白黒）が混在し、dewarp と Layer 1 統一キャンバスを含む複数ページの PDF がある
  And 同一の CleanOptions・resolved_dewarp・モック SuperResBackend を用意する
  When 直列経路（ワーカー1）と並列経路（ワーカー2以上）でそれぞれ Layer 2 を実行する
  Then 両者の出力 PDF はバイト完全一致し、返却される CleanReport（DTO の全ページ・warnings・summary）と JSON シリアライズ結果は完全一致する

Scenario: 直列と並列の進捗順序の既存意味が維持される
  Given 複数ラスターページを含む Layer 2 実行で on_page コールバックを記録する
  When 直列経路と並列経路をそれぞれ実行する
  Then 直列ではコミット（スロット）順のラスター処理数で (1,total)..(total,total) が通知され、Skipped/PassThrough ページでは通知されない
  And 並列では完了順で (1,total)..(total,total) が単調に通知され、最終件数は total_raster_pages に一致する
  And 共有化後もこの順序の意味はコード上のコメントとテストで明示される

Scenario: キャンセルとエラーが両経路で同じ型・文言で返る
  Given 計画段階・レンダリング中・コミット直前のいずれかでキャンセルフラグが立つ、またはモック SuperResBackend がエラーを返す状況がある
  When 直列経路および並列経路で Layer 2 を実行する
  Then キャンセル時は既存どおり PdfukeiError::CleanCancelled が返り、エラー時は既存どおりの PdfukeiError バリアントとメッセージが返る
  And 失敗時は GC が走らず、置換済みページ・output_layout・返却されない DTO の扱いは変更前と同じである

Scenario: no-raster 経路のスキップ/素通り DTO が従来と一致する
  Given 全ページが Skipped または PassThrough となる計画（ラスター対象ページなし）と resolved_dewarp がある
  When Layer 2 を実行する
  Then 警告文言・DTO の全フィールド（camelCase JSON のキー順と値）・summary は変更前と完全に一致する
```

## 受け入れ基準
- [ ] `src/clean/enhance/apply.rs` に共有スロット型（例: `Layer2Slot { Skipped { idx, reason }, PassThrough { idx }, Raster { idx } }`）と計画ヘルパ `build_layer2_slots`（unified canvas 計算、`indices`/`skip_reasons` zip、`check_cancel`、`Skip`/`PassThrough`/`Raster` 判定、`estimate_native_dpi`、`Layer2RenderPlan::compute`、`Layer2PageRequest` 列生成を 1 箇所に集約）を導入し、直列・並列の両経路が利用する
- [ ] `flush_layer2_slots`（スロット順の Skipped/PassThrough DTO 生成、`replace_page_with_image`、`update_layout_after_replace`、`processed_page_dto`、`next_slot` 前進、Raster 結果の `Result` 処理）を共有化し、直列の `flush_serial_layer2_slots` と並列の `flush_ready` が同じコミット処理を使う。直列/並列の差分は結果の取得・並べ替え・ワーカー構成（実行戦略）と進捗コールバックのタイミングのみに閉じる
- [ ] split PDF 直列化（`doc.save_to` と既存エラー文言）、`reachable_objects` による GC、`CleanReport` 組み立てを共有ヘルパまたは共有後処理に集約し、GC は成功時のみ `any_replaced` に応じて走る既存条件を維持する
- [ ] `src/clean/enhance/mod.rs:292-304` の no-raster 経路の DTO 列構築を、スロット計画または plan からの共有ヘルパ（例: `push_plan_layer2_dtos`）へ寄せ、`push_skipped_layer2_dto` / `push_pass_through_layer2_dto` の警告文言・フィールド順を変更しない
- [ ] 進捗コールバックの既存順序（直列=コミット順・Raster のみ、並列=完了順・受信ごと）を維持し、その意図を共有コードのコメントと単体テストで明記する。どちらの経路も `total_raster_pages` と最終件数は従来どおり
- [ ] 公開シグネチャ・`Layer2Job` の外部契約・エラー型/文言・DTO JSON キー順・PDF 出力バイト・キャンセル位置の挙動を変更しない（`refactor` のため機能変更なし）
- [ ] 直列/並列の等価を検証するテスト（出力 PDF バイト一致・CleanReport JSON 一致・進捗記録の意図的な差異・キャンセル/エラー）を追加し、既存の Layer 2 単体/統合/CLI E2E テストが変更なしで全緑である
- [ ] `RUSTC_WRAPPER="" make ci` が全緑である（GUI 変更なし）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の既存 `--clean` 系シナリオ（skip/pass-through/super-res/キャンセルを含むもの）を変更なしで実行し、出力 PDF・JSON レポートが一致することを確認する

### 統合テスト
- `tests/integration/clean_super_res.rs`（6 ページ混在 PDF の直列/並列ビット一致、進捗単調性、途中キャンセル、途中エラー）および `tests/integration/clean_*.rs`・`clean_dewarp.rs` を変更なしで全緑にする
- 必要なら 6 ページ混在ケースで「直列実行の進捗がコミット順」「並列実行が完了順」であることを記録する統合テストを追加する（既存テストの意図を固定）

### 単体テスト
- `src/clean/enhance/apply.rs`:
  - `build_layer2_slots` が直列/並列で同一のスロット列・`Layer2PageRequest` を返すこと（Skipped/PassThrough/Raster、unified canvas 有無、`use_super_res_render_budget`、キャンセル時 Err）
  - `flush_layer2_slots` が Skipped/PassThrough/Raster をスロット順に処理し、Raster の欠落時は `next_slot` で停止、`Result` エラーを伝播、Raster のみ進捗をコミット順で通知すること
  - no-raster 経路の DTO 生成ヘルパが従来の DTO/警告と等価であること
- `src/clean/enhance/mod.rs`: 既存の `split_tests` / `tests` の DTO 期待値を変更せず維持

## 実装アプローチ
- **Outside-In**: まず既存テストをベースライン green にし、共有ヘルパの等価テスト（スロット計画・コミット・進捗順序）を追加して現状実装で通ることを確認する。その後リファクタリング中もテストが常に green であることを保証する。
- **Red-Green-Refactor（挙動不変確認型）**: 既存テスト＋新規等価テストで仕様を固定してから、直列経路→並列経路の順に共有ヘルパへ置換する。
- 縦スライス順:
  1. PBI 11 適用後の `src/clean/enhance/apply.rs` を確認し、`build_layer2_slots` / 共有スロット型を抽出して直列・並列両方を置換（canvas・計画ループの重複削除）
  2. `flush_layer2_slots` を抽出し、直列 `flush_serial_layer2_slots` と並列 `flush_ready` を統合。進捗コールバックは呼び出し側（戦略側）に残すか引数で差し替え、順序の意味をコメント化
  3. split PDF 直列化・GC・`CleanReport` 組み立てを共有後処理へ集約
  4. `src/clean/enhance/mod.rs` の no-raster DTO 生成を共有ヘルパへ寄せる
  5. 単体・統合テスト追加 → `RUSTC_WRAPPER="" make ci`

## 見積もり
5 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 11（`apply.rs` の renderer/encoder キャンセル・panic 位置・バックプレッシャ変更）。PBI 11 マージ後のコードを起点に作業する。PBI 21（`CleanPageDto` 網羅保護）が本 PBI の `processed_page_dto` 等を参照するため、本 PBI で DTO 生成の構造的位置を分かりやすく保つ
- テスタビリティ: `build_layer2_slots` は `Document` と `output_layout` を読む計画段階として分離でき、`flush_layer2_slots` は渡された `pending` とスロット列に対して決定的に動くため単体テスト可能。進捗コールバックはテスト用クロージャで順序を記録できる
- 非機能要件: メモリ・並列度・`super_res_page_workers` の挙動を変えない。`Arc` 化や `BTreeMap` 再整列は既存性能改善（PBI 06 系）を維持する。`I3` 純 Rust・無劣化出力（I1）維持
- 進捗順序は直列と並列で意図的に異なる（直列=確定コミット順、並列=完了順）。統合のためだけに片方へ寄せてはならない

## 実装者向け注記

### 現状コードの確認（2026-12-31 時点・PBI 11 適用前）
```bash
grep -n "fn apply_layer2_pages_serial\|fn apply_layer2_pages_parallel\|fn flush_serial_layer2_slots\|enum ParallelSlot\|let flush_ready\|fn prepare_layer2_pages\|fn push_skipped_layer2_dto\|fn push_pass_through_layer2_dto" src/clean/enhance/apply.rs src/clean/enhance/mod.rs
```
確認結果（上記背景の行番号）:
- 直列 `apply_layer2_pages_serial`: `apply.rs:353-599`、スロット計画 `:383-425`、PDF 直列化 `:427-434`、`flush_serial_layer2_slots` `:601-660`、進捗 `:649-652`、GC `:584-589`、`CleanReport` `:591-598`
- 並列 `apply_layer2_pages_parallel`: `apply.rs:674-951`、スロット計画 `:702-740`、PDF 直列化 `:743-751`、`flush_ready` `:760-805`、進捗 `:899-902`、GC `:936-941`、`CleanReport` `:943-950`
- `ParallelSlot`: `apply.rs:662-666`
- no-raster DTO 生成ループ: `enhance/mod.rs:292-304`、`push_skipped_layer2_dto` / `push_pass_through_layer2_dto`: `enhance/mod.rs:362-397`
- **注意**: PBI 11 が `apply.rs` の worker 起動・panic 処理・RAII ガード・バックプレッシャを変更するため、本 PBI 着手時は必ず最新の `apply.rs` で関数名・行を再確認すること

### 実装手順
1. PBI 11 適用後の `apply.rs` と既存テストを確認し、`RUSTC_WRAPPER="" make ci` がベースラインで全緑であることを確認する
2. `build_layer2_slots`・共有スロット型・等価テストを追加し、直列/並列の計画ループを置換する
3. `flush_layer2_slots` を抽出し、直列 `flush_serial_layer2_slots`・並列 `flush_ready` を置換する。進捗の順序差異をコメントとテストで固定する
4. PDF 直列化・GC・`CleanReport` 組み立てを共有化する
5. `enhance/mod.rs` の no-raster DTO 列構築を共有ヘルパへ寄せる
6. `RUSTC_WRAPPER="" make ci` を通し、変更ファイルを確認する

### 落とし穴
- 並列の `pending` は `Result<Layer2ProcessedPage>` を受ける設計（PBI 11 でエラー処理・`aborted` 周りが強化される可能性がある）で、直列は `BTreeMap<usize, Result<Layer2ProcessedPage>>` を使う。`flush_layer2_slots` のシグネチャを揃える際、`Result` のまま `?` で伝播する位置（キャンセル確認の順序含む: `check_cancel` が `result?` より前か後か）を変えない
- 直列の `flush_serial_layer2_slots` はループ内で `next_slot` を進め、`pending` に未到着の Raster があれば `break` する。この「確定できるスロットまで前進して止まる」意味を保つ
- 直列はループ終了後に `next_slot != slots.len()` で `"Layer 2 pipeline committed {next_slot} of {} pages"` エラーを返す。共有化してもこのチェックと文言を残す
- 並列の完了数チェック `"Parallel super-resolution completed {completed} of {total} pages"` と `PdfukeiError::SuperResInference` 型を変えない
- 並列の GC は `outcome?` 成功後のみ実行。直列も `pipeline_outcome?; collect_outcome?;` の後に実行される。エラー時に GC が走らない順序を壊さない
- スロットの `idx` は `output_layout[idx]` と `ordered_page_ids[idx]` の両方の index。並列の `ParallelSlot::Raster { idx, .. }` のように余分なフィールドを足さない
- no-raster 経路は `warnings` を生成しうる（`CleanSkipReason::Annotations` / `UserUnit`）。共有ヘルパ化で警告の追加順（ページ順）を変えない
- `CleanPageDto::empty(layout)` ベースの構成と `skip_serializing_if` の挙動は PBI 21 の対象。本 PBI では `processed_page_dto` のフィールド代入内容を変えない
- 進捗コールバックは `job.on_page: Option<&dyn Fn(usize, usize)>`。クロージャのキャプチャや `Send/Sync` 要件、`std::thread::scope` 境界を壊さないよう、コールバック呼び出しはメインスレッド側に留める

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存の Layer 2 単体・統合・CLI E2E テストが変更なし（または等価確認のみ）で全緑
- [ ] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] 出力 PDF・DTO JSON・エラー文言・進捗順序の不変をテストと diff レビューで確認済み
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する
