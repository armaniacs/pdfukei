# PBI: バッチ dry-run の panic 包囲漏れを塞ぐ

> ステータス: **DONE**（2026-12-28 実装・検証完了）
>
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
バッチ `--dry-run` で一括検査を実行するユーザーとして、1 つの不正形 PDF が panic しても残りのファイルの検査結果と JSON サマリを失いたくない、なぜなら 1 ファイルの異常でバッチ全体の観測結果（後続ファイルの inspect 結果・failed カウンタ・サマリ）が消え、どのファイルが問題かも分からなくなるから

## 優先度
- 順位: 採番順（ラウンド台帳「実行順と依存」準拠。`src/main.rs` を共有する PBI 24・25・26 の前に実施）
- 依存関係: 先行依存なし（本 PBI が 24・25・26 の先行）

## 背景（レビュー確定事項）

発見 ID はラウンド台帳準拠。行番号は HEAD `ed64379` で検証済み。

- V1-1（実証済み）: `src/main.rs:447-494` — バッチ `--dry-run` 分岐（`inspect_dry_run` 呼び出しは :448）だけが `with_panic_contained` 未包囲。非 dry-run 実行分岐（:497-534）は包囲済み、単一入力側（:131-140）は dry-run 含め包囲済み。到達経路: `run_batch` → `if cli.dry_run`（:447）→ `inspect_dry_run`（:448）→ `inspect_pdf_file`（:389）→ `load_and_analyze`（`src/splitter.rs:241`）→ hayro render（`src/detector/analyze.rs:298`、既定オプションで視覚解析が走る）。不正形 PDF が panic すると後続ファイルも JSON サマリも出ず exit 101（レビュー時に実証）
- V1-2: `src/panic_guard.rs:1-4` と `src/error.rs:217-220` の doc は "each boundary wraps its per-file work" 等と全体主張しており、dry-run の穴がある時点で事実に反する
- V1-3: `src/main.rs:709-719` — テスト名 `batch_file_panic_is_contained_as_per_file_error` の実体は `with_panic_contained` ヘルパ単体の注入テストで、`run_batch` ループ（failed カウント・results 追加・継続・サマリ）を検証していない。コメント（:711-713）も "recorded per-file by run_batch" と主張している
- V5-2: `gui/src-tauri/src/tests.rs:2759-2777` — GUI panic テストは `gui/src-tauri/src/batch.rs:435-457` 呼び出し点の構成（`catch_panic` → `format_gui_error` → `record_failure`）をテスト内で再実装するのみで `process_batch_impl` 実経路を通らない。限界の記載は PBI アーカイブ（[2026-12-28-15-fix-batch-panic-containment.md](archive/2026-12-28-15-fix-batch-panic-containment.md):160）にしかなくテストコメントにない。なお `process_batch_impl` は AppHandle なしでテストから呼び出し可能（gui/src-tauri/src/tests.rs:425, :2712）であり、実経路テストの可否は「panic を決定的に起こす fixture を用意できるか」次第
- V2-2: `tests/e2e/e2e_cli.rs` — 壊しファイル e2e は実 run 3 件（:807, :2534, :2561）のみで dry-run × 失敗ファイルの e2e が 0 件。`ReportEvent::BatchDryRunFileFailed`（`src/report.rs:61`。Text は :139 で完全無言、JSON は :217-218 で `batch_error_json` :404-417 の共通形状）は文言の unit テスト（`src/report.rs:807-815`）しかない

## ビジネス価値
- 不正形 PDF を含む一括 dry-run でも panic した 1 ファイルで観測結果を失わない（測定方法: panic 注入テストで failed カウンタ・後続ファイル結果・サマリ出力を確認）
- panic 包囲の保証範囲が doc・テスト名で正確に伝わり、保守担当者が「包囲済み」と誤認して dry-run 経路を安全と判断する事故を防ぐ

## BDD受け入れシナリオ

```gherkin
Scenario: バッチ dry-run で 1 ファイルが panic しても後続の検査とサマリが続く
  Given 不正形 PDF と正常 PDF をこの順で含む入力リストがある
  When バッチ --dry-run を実行して不正形 PDF の解析中に panic する
  Then panic したファイルは既存の dry-run 失敗経路（BatchDryRunFileFailed）で per-file エラーとして記録され failed カウンタが増える
  And 後続ファイルの検査結果と最終のバッチサマリが出力される
  And プロセスは panic による異常終了（exit 101）にならずバッチ失敗として非ゼロ終了する

Scenario: 正常系のバッチ dry-run 出力は変更前とバイト一致する
  Given panic しない正常な入力のみのバッチがある
  When バッチ --dry-run を Text と JSON の両フォーマットで実行する
  Then 変更前と出力バイトが完全に一致する

Scenario: panic 包囲の保証範囲がドキュメントと一致する
  Given panic_guard.rs と error.rs の doc コメントがある
  When 単一実行・バッチ実行・バッチ dry-run の全 per-file 境界を確認する
  Then doc の主張はすべての境界が panic を包囲している実態と一致する
```

## 受け入れ基準
- [x] バッチ dry-run 分岐の per-file 処理（`src/main.rs:447-494` の `inspect_dry_run` 呼び出し）を panic 包囲し、panic を既存 `BatchDryRunFileFailed` 経路（failed カウンタ・results 追加・後続継続・サマリ出力・非ゼロ終了）へ合流する。正常系の dry-run 出力（Text/JSON・単一/バッチ）は変更前とバイト一致する
- [x] `run_batch` ループレベルの panic 注入検証を実効化する（ループ本体をテスト可能な単位へ抽出して注入するか、panic を起こす fixture での統合テスト）。failed カウント・results への追加・後続ファイルの継続・サマリを検証する
- [x] 上記ループレベルテストの負の検証（包囲を外すと落ちること）を実施し、その結果をテストコメントまたは PR 説明に記録する
- [x] `src/panic_guard.rs:1-4` と `src/error.rs:217-220` の doc を実態（dry-run 含め全 per-file 境界が包囲済み）と一致させる
- [x] `src/main.rs:709-719` のテスト名・コメント（:711-713）を実体と一致させる（ヘルパ単体テストとして名前を変えるか、`run_batch` ループを実際に検証するテストへ置き換える）
- [x] `gui/src-tauri/src/tests.rs:2759-2777` に限界（`process_batch_impl` 実経路を通らない理由）をテストコメントへ記載する。実経路テストが可能と判断した場合は実経路で通る形へ改善する
- [x] e2e にバッチ `--dry-run` × 壊しファイルを追加する（Text は当該ファイルの出力が完全無言・JSON は per-file エントリと failed カウンタ・非ゼロ終了コード）
- [x] `RUSTC_WRAPPER="" make ci` 全緑。gui crate（gui/src-tauri/src/tests.rs）を変更した場合は `make e2e-app` も全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` にバッチ `--dry-run` × 壊しファイル（`b"not a pdf"` 等の通常エラー・実 run 版 :807 と同型）を追加し、Text での無言（`src/report.rs:139` 契約）・JSON の `BatchDryRunFileFailed` エントリ（:217-218）・`failed` カウンタ・非ゼロ終了を検証する
- 既存 dry-run golden（`GOLDEN_BATCH_DRY_RUN_TEXT` / `GOLDEN_BATCH_DRY_RUN_JSON`、e2e_cli.rs:2359 / :2375）が変更前と不変であること

### 統合テスト
- panic 注入によるループレベル検証。`src/main.rs` の `run_batch` ループ本体をテスト可能な単位へ抽出した場合はその単位で、抽出しない場合は panic を起こす fixture での統合テストで継続性（failed カウンタ・後続ファイル・サマリ）を検証する。包囲を外すと落ちること（負の検証）を確認して記録する

### 単体テスト
- `src/panic_guard.rs` の既存単体テスト（:38-87）は維持
- `src/main.rs:709-719` のテスト名と検証内容の不一致を解消（名前を実体へ合わせる、または実体を名前へ合わせる）

## 実装アプローチ
- **Outside-In**: まず e2e（dry-run × 壊しファイル）で現行の報告契約を緑で固定 → panic 注入のループレベルテストを Red で追加 → `src/main.rs:447-494` の包囲追加で Green → doc・テスト名・GUI テストコメントの整合を Refactor
- **Red-Green-Refactor**: 包囲追加前は panic 注入テストが unwind で落ちることを確認し、包囲追加後に green。実装後に包囲を一時的に外して落ちること（負の検証）を確認する
- 縦スライス順:
  1. ベースライン: テスト件数の記録と `RUSTC_WRAPPER="" make ci` 全緑の確認
  2. e2e 追加（dry-run × 壊しファイル・Text/JSON・終了コード）→ この時点で緑であること（報告契約の固定）
  3. ループレベル panic 注入テストを Red で追加（`run_batch` ループまたは抽出した per-file 単位を通ること）
  4. `src/main.rs:447-494` の dry-run 分岐を包囲して Green（正常系は golden で byte-identical を確認）
  5. doc（`src/panic_guard.rs`・`src/error.rs`）・テスト名/コメント（`src/main.rs:709-719`・`gui/src-tauri/src/tests.rs:2759-2777`）の整合
  6. 負の検証の実施と記録 → `RUSTC_WRAPPER="" make ci`（gui 変更時は `make e2e-app` も）

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: 本 PBI 自体の先行依存はなし。`src/main.rs` を共有する PBI 24・25・26 は本 PBI の後に直列実施する（ラウンド台帳「実行順と依存」）
- テスタビリティ: ループ本体の抽出は `src/main.rs` 内の非公開関数で行い公開 API は増やさない。panic 注入は既存の `src/main.rs:709-719` と同型（`catch_unwind` ベース）でよい
- 非機能要件: `Cargo.toml` に `panic = "abort"` を追加しない（unwind 維持・包囲の前提）。新規依存追加禁止。正常系の CLI Text/JSON 出力・出力バイト・既存エラー文言は不変

## 実装者向け注記

### 現状コードの確認（レビュー時に確認済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "with_panic_contained|inspect_dry_run" src/main.rs
rg -n "BatchDryRunFileFailed" src tests
rg -n "dry_run" tests/e2e/e2e_cli.rs
rg -n "catch_panic|process_batch_impl" gui/src-tauri/src/tests.rs gui/src-tauri/src/batch.rs
```
確認結果:
- `src/main.rs` の包囲は 2 箇所のみ: 単一入力（:131-140）とバッチ実行分岐（:497-534）。dry-run 分岐（:447-494）は未包囲
- `BatchDryRunFileFailed` の Text 出力は空（report.rs:139）、JSON は `batch_error_json`（report.rs:217-218, :404-417）。dry-run × 失敗の e2e は未カバー
- `process_batch_impl` は AppHandle なしでテストから呼び出し可能（gui/src-tauri/src/tests.rs:425, :2712）。GUI panic テスト（:2759-2777）は実経路を通っておらず、限界の記載は PBI アーカイブ側のみ

### 実装手順
1. ベースライン取得（テスト件数・`RUSTC_WRAPPER="" make ci` 全緑）
2. e2e を追加（dry-run × 壊しファイル）→ 現行でも緑であること（報告契約の固定・Red ではない）
3. `run_batch` の dry-run per-file 処理を包囲（panic を既存 Err 経路へ合流）。`inspect_dry_run` 呼び出しを包み、印刷（`emit_batch_entry`）まで包囲に入れるかどうかは PBI 24（panic 包囲境界の単位整合）の方針と矛盾しない範囲で決定する
4. ループレベル panic 注入テストを追加して green にし、包囲を外した負の検証を実施して記録
5. doc（panic_guard.rs・error.rs）とテスト名/コメント（main.rs:709-719・gui tests.rs:2759-2777）を整合
6. `RUSTC_WRAPPER="" make ci`（gui 変更時は `make e2e-app` も）

### 落とし穴
- 壊しファイル（`b"not a pdf"`）は panic ではなく通常の `PdfParse` エラーになる。e2e は報告契約の固定であり、panic 挙動の検証は注入テストの役割。panic を決定的に起こす PDF fixture の作成は不安定になりやすいため e2e での panic 再現は狙わない
- dry-run 失敗の Text 出力は完全無言が現行契約（report.rs:139）。e2e で警告追加などの文言変更を入れないこと（共通制約: 既存エラー文言不変）
- `run_batch` は `&mut ocr_backend`・`&mut ocr_measurement`・`&mut used_names` をキャプチャするため、ループ本体を抽出する場合は借用の分割に注意（PBI 25 のバックエンド再利用問題と接続する）
- 包囲は panic を「既存の Err 経路」へ合流する形にする。`BatchDryRunFileFailed` と `BatchRunFileFailed` は report.rs:217-218 で同じ `batch_error_json` を共有しており、JSON 形状を増やさない
- 負の検証は一時的な変更で確認するもので、包囲を外した状態でコミットしない
- GUI テストの改善方向: 実経路テストを選ぶ場合は panic を決定的に起こす PDF fixture が必要。用意できない場合は「作れない理由」をテストコメントへ記載することが達成条件（テスト構成の大規模リファクタは本 PBI の範囲外）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする（シナリオ 1: ループ注入テスト + dry-run × 壊しファイル e2e。シナリオ 2: 既存 dry-run golden 無編集で通過。シナリオ 3: doc 主張の一致は doc 編集で達成、doc 本文の自動テストは本リポジトリに機構がないため手動確認）
- [x] 受け入れ基準をすべて満たす（負の検証の記録を含む）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数差分を記録）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（gui crate 変更時は `make e2e-app` も全緑）
- [x] ドキュメント更新済み（`CHANGELOG.md`。ユーザー向け挙動変化の有無を確認し README・docs も必要に応じて同期）
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する
