# PBI: OCR 計測記録をグローバル状態から明示的な値へ変える

優先度: 順位2 / RICE 4.5（Reach 5 × Impact 2 × Conf 0.9 / Effort 2）
依存: なし

## ユーザーストーリー

OCR の計測記録を issue に貼る保守担当として、直近の一括処理の数値だけを正しく報告したい。なぜなら AI 提案のプレビューなど別の操作を挟むと件数が混ざり、実利用の性能を誤って判断してしまうからだ。

## 背景

- `src/ocr/measurement.rs:76` に `static RUN_TOTALS: Mutex<Option<OcrMeasurement>>` があり、`record()` / `current_report()` / `reset_recorded()` / `take_recorded()` がプロセス全体の隠れた状態を共有する。
- 呼び出し箇所が 3 つに分散し、それぞれが記録・リセットの責務を手で持つ: `src/main.rs:560`、`gui/src-tauri/src/main.rs:694`（`process_batch` 冒頭でリセット）、`:1005`（バッチ処理の OCR）、`:1322`（単体の `suggest_metadata_impl`）。
- `suggest_metadata_impl` は「出力を書かない提案プレビュー」なのに `record` するため、バッチ後に提案プレビューを実行すると `get_ocr_measurement_report` の本文にその OCR が合算される。
- 今後の実行経路（CLI dry-run、GUI 新コマンド等）が増えるたびに `record` を呼び忘れる/呼びすぎるリスクがある。

## BDD 受け入れシナリオ

```gherkin
Scenario: バッチ後の計測記録はバッチ分だけを含む
  Given GUI で OCR 付きバッチを実行した
  When  AI 提案のプレビューを実行してから「OCR の計測記録を送る」を開く
  Then  計測記録のページ数はバッチ分だけで、プレビューのページは含まれない

Scenario: CLI の計測記録は実行した OCR だけを反映する
  Given --ocr --ocr-report で 2 ファイルを処理した
  When  計測記録を出力する
  Then  2 ファイル分のページ数・行数・処理時間が合算されている

Scenario: 計測記録の状態が呼び出し間で共有されない
  Given 文書 A を計測した
  When  別の計測コンテキストで文書 B だけを集計する
  Then  B の集計結果に A の数値は混ざらない
```

## 受け入れ基準

- [x] `src/ocr/measurement.rs` からプロセスグローバルの `static` と `record` / `reset_recorded` / `take_recorded` / `current_report` を廃止し、`OcrMeasurement` を値として呼び出し側が集計する API にする
- [x] CLI は実行ごとの集計値をローカルで持ち、`--ocr-report` はその値だけを出力する（既存の Markdown 形式・許可リストは不変）
- [x] GUI の `process_batch` はバッチ分だけを集計し、終了時に最新バッチの計測値として保存する。`get_ocr_measurement_report` はその保存値を読む
- [x] `suggest_metadata_impl` は計測記録を書き換えない（プレビューはレポートに含まれない）
- [x] 計測の純粋関数テスト（許可リスト・丸め・空実行）が残り、状態汚染の回帰テストを追加する
- [x] `make ci` が通る

## テスト戦略

- 単体テスト: `OcrMeasurement::add` と `to_markdown` の既存契約を維持。別コンテキストの集計が混ざらないことを確認する。
- GUI バックエンドテスト: バッチ集計と提案プレビューが別管理であることを、抽出処理を分離した関数または集計ヘルパーで確認する。
- E2E: `--ocr --ocr-report` の出力形式が変わらないことを既存テストで固定する。

## 見積もり

2 SP

## 技術的考慮事項

- GUI 側の最新バッチ保存は GUI 層（`gui/src-tauri/src/main.rs`）に閉じてよい。コアの `src/ocr/measurement.rs` にグローバル状態を残さないことが要点。
- 既存の `--ocr-report` の出力文字列は互換性契約。変えない。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準の全項目を満たす
- [x] コードレビュー完了
- [x] `make ci` が通る
