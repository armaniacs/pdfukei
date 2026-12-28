# PBI: CLI レポート出力（Text/JSON）の組立を 1 モジュールへ集約する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー

メンテナとして、CLI レポート（Text/JSON）の組立を 1 モジュールへ集約したい、なぜならバッチ制御ループ内に散在した出力コードが新しい出力形式や報告項目の追加コストを押し上げ、修正漏れによる出力崩れのリスクになっているから。

## ビジネス価値

- 報告項目の追加コストが下がる: 現在は項目 1 件の追加で run_batch ループ内 6〜8 箇所の同じパターン修正が必要だが、集約後は 1 モジュールの 1 箇所の修正で済む
- 出力形式の拡張が局所化する: 新形式（例: `--format jsonl`）の追加が `OutputFormat` enum と render match 1 箇所の拡張で完結する
- 出力崩れの検出が機械化される: golden テストにより、Text 文言・JSON キーの意図しない変化を byte 単位で検出できる
- run_batch の変更理由が減る: 「バッチ制御 + 進捗 + Text 表示 + JSON 組立」の 4 変更理由が、制御と進捗に専念する 1 つに減る

## 優先度

- 順位: 6 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **1.07**（Reach=4 / Impact=1 / Confidence=0.8 / Effort=3.0 SP）
- 依存関係: PBI 15・18 完了後（src/main.rs・src/cli.rs 重複回避のため Batch 3）

## BDD受け入れシナリオ

```gherkin
Feature: CLI レポート出力（Text/JSON）の組立集約
  外部契約（Text 文言・JSON キー・出力バイト）は一切変えずに、組立コードだけを集約する

  Background:
    Given 見開き 2 ページを含むスキャン PDF をビルド済みである
    And リファクタリング前の CLI 出力を golden として tests/e2e に pin 済みである

  Scenario: 実 run バッチの Text 出力が byte-identical を保つ
    When 正常な PDF を入力に --output-dir 指定で Text 形式のバッチ実行を行う
    Then stdout が golden と byte-identical である
    And stderr も golden と byte-identical である

  Scenario: 実 run バッチの JSON 出力が byte-identical を保つ
    When 同じ入力で --format json のバッチ実行を行う
    Then stdout が golden と byte-identical である
    And 出力は有効な JSON で total_files / succeeded / failed / results のキーを維持する

  Scenario: dry-run の単一・バッチ出力が byte-identical を保つ
    When 単一ファイルで --dry-run --format json を実行する
    Then stdout が golden と byte-identical である
    When 同じ入力で --dry-run --format json のバッチ実行を行う
    Then results の先頭エントリの inspection が単一実行の JSON と一致する

  Scenario: 失敗ファイル混在バッチの既存契約維持
    Given 存在しないパスと正常な PDF を入力に混ぜる
    When --format json でバッチ実行する
    Then 失敗エントリは既存契約（ok: false、error 文言、output: null、ゼロカウント）を維持する
    And バッチ終了コードは非ゼロである（failed が 1 以上の現行挙動を維持）
```

## 受け入れ基準

- [x] 実装前に現行 CLI の Text/JSON 出力（単一 run・--dry-run・バッチ、成功・失敗混在、`OutputFormat::Text` / `OutputFormat::Json` の組合せ）を golden/parity テストとして pin し、実装着手時点で全パスする（既存 tests/e2e に不足があれば tests/e2e へ追加する）
- [x] 報告項目の中間 struct（`BatchFileOutcome` / `BatchDryRunOutcome` 相当を 1 度変換したもの）が定義され、レポート組立の本体が 1 モジュール（例: `src/report.rs`）へ集約されている
- [x] `render_batch_report(event, format)` 相当の format 分岐 match が 1 箇所に集約され、`run_single` / `run_batch` / `inspect_dry_run` から Text 文言のインライン出力と `serde_json::json!` によるエントリ組立が除去されている
- [x] `inspect_dry_run` が `cli.format`（および quiet）を参照しない（検査関数から表示責務が外れている）
- [x] trait・registry・動的ディスパッチを導入しない（形式は 2 個であり `OutputFormat { Text, Json }` の enum match 1 箇所で完結する＝過剰抽象化禁止）
- [x] リファクタリング前後で CLI の Text/JSON 出力が byte-identical である（JSON キー名・テキスト文言・stdout/stderr の振り分け・逐次/一括の出力タイミングを含む）
- [x] `batch_error_json` / `split_summary_json` の doc comment にある docs/cli.html（`#json-output`）同期の責務が集約モジュールへ引き継がれている
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト

- `tests/e2e/e2e_cli.rs` に golden テストを追加し、現行出力（stdout と stderr を分けて記録）を pin する。リファクタリング前後で同一入力・同一オプションの CLI プロセス起動結果を byte 比較する
- 対象: 単一 run（Text/JSON）、`--dry-run`（Text/JSON）、バッチ成功（Text/JSON）、失敗ファイル混在バッチ（Text/JSON）、`--quiet` あり/なし
- 既存の JSON 契約テスト（例: `e2e_cli_dry_run_json_outputs_machine_readable_report`、単一 dry-run JSON とバッチ `results[0].inspection` の一致検証）はすべて維持してパスさせる

### 統合テスト

- `run_single` / `run_batch`（dry-run ループ・実 run ループ・失敗経路・最終サマリ）/ `inspect_dry_run` が集約モジュールの render 関数へ正しい event を渡すことを、CLI プロセス起動による e2e 契約テストの組合せ（format × dry-run × quiet × 成功/失敗）で検証する
- 契約の境界を個別に pin する: dry-run 単一 JSON とバッチ `results[0].inspection` の一致、失敗エントリのキー契約、JSON 出力が quiet の影響を受けないこと

### 単体テスト

- 集約モジュール内の純関数（中間 struct から Text 行リスト / `serde_json::Value` への変換）を `#[cfg(test)]` で検証する（`src/main.rs` の tests モジュールと同形式）
- 検証項目: optional フィールド（ocr / metadata / text_layer / clean）不在時にキーを追加しないこと、`batch_error_json` 相当のゼロ値契約、JSON キー名（snake_case）、Done / Batch / Failed などのテキスト文言

## 実装アプローチ

- Outside-In: 外側から観測可能な契約（CLI の Text/JSON 出力）を golden として先に固定し、その内側に中間 struct、そのさらに内側に render 関数を作る。Red-Green-Refactor では golden pin を「Red 前の契約固定」として扱い、集約後も golden が Green の定義であり続ける
- 縦スライス順:
  1. golden pin（現行出力の固定、全パス確認）
  2. 中間 struct（`BatchFileOutcome` / `BatchDryRunOutcome` 相当の 1 度変換）
  3. render 集約（`src/report.rs` 相当に match を 1 箇所実装）と main.rs 痩せ（呼び出し側置換・`inspect_dry_run` から表示責務を除去）
  4. byte-identical 検証（golden 全パス + `make ci` 全緑）

## 見積もり

3.0 SP（要チームでの見積もり）

## 技術的考慮事項

- 依存関係: PBI 15（panic 閉じ込め）と PBI 18（出力ポリシー分離）の完了後に着手する。両 PBI が `src/main.rs`・`src/cli.rs` に触るため、競合回避のため Batch 3 で実行する
- 対象外: GUI の `FileProcessResult`（gui/src-tauri/src/batch.rs 180 行付近、camelCase・逐次 emit）は別契約であり本 PBI では触らない。CLI JSON（snake_case・最後の一括出力）と GUI 契約が「1 ファイルの処理結果を報告する」という同じ理由で変わるデータである点は認識したうえで、本 PBI では CLI 側の集約のみを行い両契約の統合はしない
- テスタビリティ: 中間 struct と render 関数は `println!` などの IO から分離し、Text 行（stdout 行と stderr 行を区別）と `serde_json::Value` を返す純関数として実装する。既存の `inspection_body_lines`（Vec&lt;String&gt; 返却）と `inspection_json`（serde_json::Value 返却）がこの分離の雛形になる
- 非機能要件: **byte-identical**（最重要）。JSON キー名（snake_case）・テキスト文言・出力順序・stdout/stderr の振り分け・per-file 逐次出力と最終サマリ一括出力のタイミングを一切変えない。性能要件の変更なし（出力バイトが変わらない範囲での内部整理のみ許容）

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）

行番号は 2026-12-28 時点の実測。実装時はズレうるため、必ず関数名で該当箇所を再確認する。

- `src/main.rs` の `run_single`（220-232 行付近）: `match cli.format` 分岐。JSON は `split_summary_json` + `attach_optional_report_fields` + `println!`、Text は quiet チェック付きで `print_clean_warnings` / Direction 行 / detections の `format_log` / `print_ocr_text_summary` / `print_metadata_summary` / Done 行 / OCR sidecar 行をインライン出力
- `src/main.rs` の `inspect_dry_run`（402 行付近）: `AiRequest::SuggestAndRename` 分岐内に `if cli.format == OutputFormat::Text && !cli.quiet` による note の `eprintln!` が混在（検査関数が表示を知っている）
- `src/main.rs` の `run_batch`（454-466 行付近）: dry-run ループ内で Text 出力（`print_inspection_leading_notes` / `== <入力>: inspect ok ==` 行 / `print_inspection_body`）と `serde_json::json!` によるエントリ組立（input / file_name / ok / error / inspection）が並存
- `src/main.rs` の `run_batch`（523-547 行付近）: 実 run ループ内に Text 出力（`print_clean_warnings` / Done 行 / `print_ocr_text_summary` / `print_metadata_summary` / OCR sidecar 行）がインライン
- `src/main.rs` の `run_batch`（549-557 行付近）: `split_summary_json` + `attach_optional_report_fields` でエントリ組立
- `src/main.rs` の `run_batch`（562-564・569-586 行付近）: 失敗時 `eprintln!`（Failed: 行）と最終サマリの format 分岐（Json は total_files / succeeded / failed / results の一括 `println!`、Text は `Batch: n/m succeeded` 行）
- 集約側の既存雛形: `inspection_body_lines`（694-707 行付近、Vec&lt;String&gt; 返却）、`print_inspection`（762 行付近、format match 済みの dry-run 表示）、`inspection_json`（729 行付近）、`attach_optional_report_fields`（741 行付近）、`batch_error_json`（859 行付近）、`split_summary_json`（881 行付近）
- 形式フラグ: `src/cli.rs` の `OutputFormat { Text, Json }`（82 行付近、clap `ValueEnum`、デフォルト Text）
- 既存契約テスト: `tests/e2e/e2e_cli.rs` が CLI 出力の JSON をパースして主要キーを検証する（例: `e2e_cli_dry_run_json_outputs_machine_readable_report`、単一 dry-run JSON とバッチ results の inspection 一致、失敗エントリの ok: false）。byte 全文比較の golden は本 PBI の pin 段階で不足有無を確認し、あれば追加する
- doc 契約: `batch_error_json` / `split_summary_json` の doc comment に「キー構成は docs/cli.html（`#json-output`）に記載、一緒に更新すること」の注記がある

### 実装手順

1. **golden pin**: 現行 CLI の出力を `tests/e2e/e2e_cli.rs` に golden として pin する。単一 run（Text/JSON）、`--dry-run`（Text/JSON）、バッチ成功・失敗混在（Text/JSON）、`--quiet` あり/なし。stdout と stderr を別々に比較する。この時点で全パスを確認する
2. **中間 struct 定義**: 実 run 成功（report / ocr_res / metadata / output_path / sidecar）と dry-run（inspection / ocr_result / metadata / text_layer / clean）を 1 度変換した報告項目の中間 struct を `src/report.rs` 相当に定義する。失敗イベント（`batch_error_json` 相当）も表現できるようにする
3. **render 集約**: `render_batch_report(event, format)` 相当の match を集約モジュールに実装する。Text は stdout 行と stderr 行を区別して返し、JSON は `serde_json::Value` を返す。JSON 組立は `json!` のまま集約するか serde 構造体化するかを実装時に決定し、コードコメントへ記録する
4. **呼び出し側置換**: `run_single` / `run_batch`（dry-run ループ・実 run ループ・失敗経路・最終サマリ）/ `inspect_dry_run` の出力コードを render 呼び出しへ置換する。`inspect_dry_run` の note 表示は呼び出し側へ移し、`inspect_dry_run` から `cli.format` / quiet 参照を除去する。main.rs から format 分岐と `json!` 組立を除去する
5. **検証**: golden テスト全パス（byte-identical）を確認し、`RUSTC_WRAPPER="" make ci` を全緑にする。docs/cli.html（`#json-output`）は契約不変のため更新不要であることを確認する

### 落とし穴

- JSON キーは文字列リテラルで散在している（`split_summary_json` / `batch_error_json` / dry-run エントリの `json!` 内）。serde 構造体化するか `json!` のまま集約するかは実装時に記録する。構造体化する場合は `attach_optional_report_fields` による追加フィールド（ocr / metadata / text_layer / clean）の付与方法に注意する
- テキスト出力は stdout への逐次 print と最終サマリが混在している: per-file 行はループ内で逐次出力、JSON は最後に一括出力。この「逐次 vs 一括」の違いは現行契約であり、統一しない（統一すると byte 差分になる）
- `attach_optional_report_fields` の条件分岐（ocr / metadata / text_layer / clean が Some のときのみキー追加、キー不在が現行契約）を render 側で正確に再現する。dry-run の `inspection_json` のみ text_layer を渡し、実 run のエントリは None を渡すという呼び出し差分がある
- stdout と stderr の振り分けを混同しない: Failed: 行（run_batch 失敗時）、clean warnings（`print_clean_warnings` は `eprintln!`）、dry-run の note 行は stderr。Done / Batch / Direction / 検出ログ / OCR / metadata / sidecar は stdout
- quiet の扱いを混同しない: Text 出力の各所と最終サマリに quiet 条件が付くが、JSON 出力には付かない（現行契約どおりに維持する）
- trait・registry を作らない。形式は 2 個であり enum match 1 箇所で十分（過剰抽象化禁止）。新しい `OutputFormat` のバリアントを本 PBI で追加しない
- GUI `FileProcessResult` は本 PBI の対象外（別契約・今回は触らない）。camelCase・逐次 emit の GUI 契約へ CLI render を流用しない
- e2e の golden 比較は、絶対パスなど実行環境差を期待値に含めないよう入力指定と出力比較を安定させる
- 行番号はレビュー時点の実測であり実装時にはズレる。関数名 + 概略位置で実コードを再確認してから着手する

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- 新規: `src/report.rs`（中間 struct `BatchFileOutcome` / `BatchDryRunOutcome` + `ReportEvent` / `render_report` の format match 1 箇所集約 + `apply_rename_dry_run_note` + Text/JSON 組立と `docs/cli.html` 同期 doc comment 引継ぎ + 単体テスト 9 件）
- `src/lib.rs`（`pub mod report;` 登録のみ）
- `src/main.rs`（`run_single` / `run_batch` / `inspect_dry_run` を render 委譲に痩せさせ、`inspect_dry_run` から format/quiet 参照除去。−547 行 / +121 行）
- `tests/e2e/e2e_cli.rs`（golden 11 テストを追加のみ・既存テスト無改変。tempdir は `@@TMP@@` 正規化で環境差を排除）

### 検証結果
- golden はリファクタ前の現行コードで全パス確認（pin 先行）→ リファクタ後も byte-identical 全パス
- `cargo check -p pdfukei -p pdfukei-gui`: OK／`cargo clippy -p pdfukei -p pdfukei-gui --all-targets`: 新規違反 0
- `cargo test -p pdfukei --bin pdfukei`: 5 passed／`--test e2e`: 88 passed／`--lib`: 561 passed
- `RUSTC_WRAPPER="" make ci`: 全緑（940 tests passed）
