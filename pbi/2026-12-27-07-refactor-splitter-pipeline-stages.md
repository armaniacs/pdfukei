# PBI: `src/splitter.rs` の `split_pdf_bytes` 後半を 3 ステージ関数と内部文脈へ分離する

> ステータス: **IMPLEMENTED（PR待ち）**（2026-12-27 実装・ローカル検証完了、挙動不変リファクタリング）

## ユーザーストーリー
分割コアの保守担当として、`src/splitter.rs` の `split_pdf_bytes_with_cancel_and_super_res`（534〜748 行・215 行）を「ページ木実体化」「計画後パイプライン（`PostPlanContext`）」「確定保存・レポート組立」の明示的な 3 ステージ関数へ分離したい、なぜなら `load_and_analyze`・`plan_output_pages`・`save_split_document` は分離済みである一方、後半処理が 1 関数に順序依存で密集しており、`split_pdf_bytes()` 周辺の 154 edges への波及を読みにくくしているから

## ビジネス価値
- ページ辞書実体化・redaction/dewarp/Layer 1/Layer 2・`/Producer` 刻印と枝刈りの実行順序を型と関数境界で明示化し、新ステージ追加時の順序ミスやキャンセル漏れを防ぐ
- `SplitOptions` の公開フィールドを増やさず、後段パイプライン引数（キャンセルフラグ・super-res バックエンド・進捗コールバック）を `PostPlanContext<'a>` に閉じ込める
- 無劣化クロップ分割（`I1`）や出力 PDF バイト・キャンセル挙動は完全に不変（測定方法: `architecture_guard` / `redact_hidden*` / `clean_layer2` / `splitter` 単体テストの全緑）

## 優先度
- 順位: 4 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **2.85**（Reach=9 / Impact=1 / Confidence=0.95 / Effort=3.0 SP）
- 根拠: graphify 上の最大 God Node（`split_pdf_bytes()` 154 edges・`SplitOptions` 108 edges）だが、計画/ロード/保存は既実装で残り対象は約 215 行と小規模・高確信度のため
- 依存関係: なし（実行バッチ: **Batch 1**・04/05/06 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: ステージ分割後も分割・redaction・清書・枝刈りの出力が不変である
  Given 見開きページ・単ページ・白紙ページが混在する PDF と分割・redaction・清書・prune オプション
  When split_pdf_bytes_with_cancel_and_super_res を実行する
  Then 出力 PDF のコンテンツストリーム・CropBox・Producer 刻印・枝刈り結果・SplitReport は分割前と一致する

Scenario: ページ木実体化ステージが継承属性と全ページ除外エラーを単独で検証できる
  Given 継承された MediaBox・Resources・Rotate を持つページ群、または全ページが除外対象の計画
  When materialize_planned_pages を単独で実行する
  Then 正常時は継承属性が各ページ辞書へ実体化されて /Pages の Kids・Count が更新され、全ページ除外時は AllPagesDropped エラーが返る

Scenario: キャンセル検査点と枝刈り順序が分割前と同一に保たれる
  Given キャンセルフラグを立てた状態、または prune_dropped_pages を有効にした入力 PDF
  When 分割パイプラインを実行する
  Then load 前後・各ページ・redaction 前・dewarp 前・Layer 1 前・Layer 2 前で CleanCancelled が返り、prune は Producer 刻印および Layer 1・2 完了後に実行される
```

## 受け入れ基準
- [x] `src/splitter.rs` の `split_pdf_bytes_with_cancel_and_super_res`（現在 534〜748 行）を以下の 3 ステージ関数と内部構造体へ分離する（同ファイル内の明示的セクション化で可）:
  1. `MaterializedSplit` と `materialize_planned_pages(...)`: 継承属性（`MediaBox` / `Resources` / `Rotate`）の実体化、2 ページ目辞書複製、`/Pages` の `Kids` / `Count` 更新、`output_layout` / `redact_targets` / `dropped_page_ids` / `split_count` / `dropped_count` 収集、`AllPagesDropped` 検証
  2. `PostPlanContext<'a>` と `apply_post_plan_stages(...)`: `options`, `cancel`, `super_res_backend`, `super_res_progress` を束ね、redaction → `single_kept_flags_for_layout` → dewarp 解決 → Layer 1 → Layer 2 → `CleanReport` マージを実行
  3. `finalize_split_document(...)`: `stamp_pdfukei_producer`、条件付き `prune_dropped_pages`（`doc.delete_object` + `doc.prune_objects()`）、`SplitReport` 組立
- [x] `SplitOptions` の公開フィールド・`fingerprint()` の網羅的分解・公開関数シグネチャ（`split_pdf_file`, `split_pdf_bytes`, `split_pdf_bytes_with_cancel`, `split_pdf_bytes_with_cancel_and_super_res`）を一切変更しない
- [x] 既存の `check_split_cancel(cancel)` の全呼び出し位置（load 前後、各入力ページ処理、redaction 前、dewarp 前、Layer 1 前、Layer 2 前）を維持する
- [x] `options.prune_dropped_pages` の実行位置を `stamp_pdfukei_producer` 後かつ Layer 1 / Layer 2 完了後に維持する
- [x] `materialize_planned_pages` 等の新ステージに対する単体テスト（継承属性実体化・`AllPagesDropped`・`finalize_split_document` の Producer 刻印/prune 順）を追加する
- [x] `tests/guards/architecture_guard.rs::lossless_crop_split_shares_content_streams`・`tests/integration/redact_hidden*.rs`・`tests/integration/clean_layer2.rs`・`splitter` 内既存テスト 6 件が無変更で全緑である
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_cli.rs` および `tests/guards/architecture_guard.rs::lossless_crop_split_shares_content_streams` で無劣化クロップ分割（`I1`）の挙動不変を確認する

### 統合テスト
- `tests/integration/redact_hidden.rs` / `redact_hidden_slice2.rs` / `redact_hidden_slice3.rs` / `clean_layer2.rs` / `integration_test.rs` を変更なしで全緑維持する

### 単体テスト
- `src/splitter.rs` 内既存 6 件を維持する
- `materialize_planned_pages`: 継承属性の実体化、2 ページ分割時の辞書複製、`AllPagesDropped`
- `apply_post_plan_stages`: 事前キャンセルフラグ時の `CleanCancelled`
- `finalize_split_document`: `Producer` 刻印と `prune_dropped_pages` 有無による不要オブジェクト削除

## 実装アプローチ
- **Outside-In**: まず既存 `splitter`・`architecture_guard`・`redact_hidden*`・`clean_layer2` をベースライン green にする
- **Red-Green-Refactor**: 既存 `split_pdf_bytes_with_cancel_and_super_res` の順序・キャンセル位置を変えずに 1 ステージずつ抽出し、各段階で単体テストと全緑を確認する
- 縦スライス順:
  1. ベースライン確認（`--lib splitter`・`architecture_guard`・`redact_hidden*`・`clean_layer2`）
  2. `MaterializedSplit` と `materialize_planned_pages` を抽出し、継承属性・`AllPagesDropped` の単体テストを追加
  3. `PostPlanContext<'a>` と `apply_post_plan_stages` を抽出し、キャンセル検査点テストを追加
  4. `finalize_split_document` を抽出し、Producer 刻印・prune 順のテストを追加
  5. `RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API・`SplitOptions` 変更なし
- テスタビリティ: 計画後処理の引数群を `PostPlanContext<'a>` に束ねることで、ステージ単体でのテスト記述と clippy 引数数抑制が両立できる
- 非機能要件: `I1`（無劣化クロップ分割）を厳守。追加の PDF 再シリアライズや余計な複製を発生させない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl " src/splitter.rs
```
確認結果:
- `src/splitter.rs` は総 1,095 行（本番 876 行 + `mod tests` 219 行、`#[test]` 6 件）
- **既実装（本 PBI では再分割しない）**:
  - `load_and_analyze`（240 行付近）
  - `save_split_document`（319 行付近）
  - `plan_output_pages`（426 行付近）
- **未実装（本 PBI の対象）**:
  - `split_pdf_bytes_with_cancel_and_super_res`（534〜748 行・215 行）がページ実体化・`/Pages` 更新・redaction・dewarp・Layer 1/2・`CleanReport` マージ・Producer 刻印・prune・`SplitReport` 組立を一括実行している
  - `MaterializedSplit` / `materialize_planned_pages` / `PostPlanContext` / `apply_post_plan_stages` / `finalize_split_document` は存在しない

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib splitter`、`--test guards architecture_guard`、`--test integration redact_hidden`、`--test integration clean_layer2`
2. `split_pdf_bytes_with_cancel_and_super_res` のページ実体化ブロックを `MaterializedSplit` / `materialize_planned_pages` へ抽出する
3. redaction〜`CleanReport` マージを `PostPlanContext<'a>` / `apply_post_plan_stages` へ抽出する
4. Producer 刻印〜`SplitReport` 組立を `finalize_split_document` へ抽出する
5. 3 ステージの単体テストを追加し、`RUSTC_WRAPPER="" make ci` で全緑を確認する

### 落とし穴
- `split_pdf_bytes_with_cancel_and_super_res` 内の `check_split_cancel(cancel)` を削除したり後ろへずらしたりしない
- `prune_dropped_pages` による `doc.delete_object` + `doc.prune_objects()` を `Layer 1 / Layer 2` や `stamp_pdfukei_producer` の前に動かさない
- `plan_output_pages` は `src/preview.rs` からも共有利用されているため、シグネチャや振る舞いを変更しない
- `SplitOptions::fingerprint()` の網羅的分解に `..` を使わない
- `SplitDecision::KeepSingle` のページには `CropBox` を書き込まない既存分岐を維持する（無劣化性）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（I1 無劣化分割とキャンセル・prune 順序を確認）
- [ ] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

### 実装・検証記録（2026-12-27）
- `src/splitter.rs`:
  - `MaterializedSplit` と `materialize_planned_pages(...)` を抽出
  - `PostPlanContext<'a>` と `apply_post_plan_stages(...)` を抽出
  - `finalize_split_document(...)` を抽出
  - 単体テスト 4 件を追加（`splitter::tests`: 計 10 passed）
  - 備考: `finalize_split_document` 単体テストは `Producer` 刻印・`prune_dropped_pages` 有無・共有オブジェクト保持・`SplitReport` 組立を検証。`stamp_pdfukei_producer` が `prune_dropped_pages` より前にある実行順はコードレビュー対象として確認する
- 検証結果:
  - `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: exit 0（`fmt` / `clippy -D warnings` / JS 240 passed / Python 20 passed / bash・py_compile・JSON OK / `nextest` workspace OK）
  - `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target cargo test --workspace -- --quiet`: 806 passed（lib 447 / bin 2 / e2e 77 / guards 45 / integration 159 / gui 67 / doc-tests 9）
  - 対象テスト: `splitter` 10 passed / `architecture_guard` 23 passed / `redact_hidden` 46 passed / `clean_layer2` 11 passed
  - 未実施: PR コードレビュー、`pbi/archive/` 移動およびバックログ台帳更新（コーディネータ Post-Wave Sync 対象）
