# PBI: `OutputFormat` を report.rs へ移動し `report → cli` 依存逆転を解消

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
コア（lib クレート）の保守者として、レポート語彙 `OutputFormat` を report.rs に居住させ `report → cli` の依存を 0 にしたい、なぜなら プレゼン層（clap）の語彙がコアのレポート集約に侵入したままだと PBI-18（2026-12-28-18）で達成した「pipeline・ai・GUI の `crate::cli` 依存 0」と同じ一方向依存が report でだけ保証されず、cli.rs 分割時や report 単体改修時に依存方向が曖昧になるから

## 優先度
- 台帳: PBI 04（RICE 2.0: R2 I1 C1.0 E1 / 出所: SoC レビュー テーマ2）
- 依存関係: なし（実行順 4・バッチ B1）
- 分類: refactor（byte-identical・純移動 + re-export）

## 背景（レビュー確定事項・2026-12-29 実測）
- PBI-18（2026-12-28-18）で `pipeline`・`ai`・GUI の `crate::cli` 依存は 0 になったが、`src/report.rs:44`（`use crate::cli::OutputFormat;`）→ `render_report`（:179）のシグネチャ `format: OutputFormat` だけが残存する
- `OutputFormat` の定義は `src/cli.rs:85`（`ValueEnum` derive は :84）。clap での使用は `src/cli.rs:402-403`（`#[arg(long, value_enum, default_value_t = OutputFormat::Text)]` の `format` フィールド）
- `src/main.rs` は `OutputFormat` を直接 import せず `Cli.format` フィールド経由で `render_report` へ渡すのみ（grep 実測で main.rs 直使用 0）
- `report.rs` は `src/lib.rs:52` の `pub mod report`（コアのレポート集約）。プレゼン層の語彙（`--format text|json`）をコア側が参照する依存がこの 1 本だけ残っており、GUI 側は `pdfukei::cli` をガードテストで禁止しているのに、コア内部の report → cli は未制御
- `cli.rs` は行数トリガー（1,100 行）に接近中（本番 738 行）で、分割時の面にも波及する
- `tests/guards/cli_help_parity.rs` と PBI-20 の report golden 11 テストが既存契約を pin 済み

## ビジネス価値
- 「プレゼン解析（clap）は cli、レポート語彙は report」という語彙の居住地が統一され、cli.rs 分割（行数トリガー到達時）や report 単体改修時の影響範囲が縮む（測定方法: grep で `src/report.rs` からの `crate::cli` 参照が 0 件になったこと、および `cli_help_parity`・golden 全 green）
- `pub use report::OutputFormat;` の互換 re-export により既存の `crate::cli::OutputFormat` パスが変わらず、利用者・テストへの波及がゼロであることを保証できる（測定方法: 既存の cli.rs 単体テスト（:1132・:1136 の `Cli.format` assert）が無変更で green）

## BDD受け入れシナリオ

```gherkin
Scenario: CLI の解析とヘルプ出力は不変である
  Given 既存の CLI 契約を pin した tests/guards/cli_help_parity.rs と cli.rs の parse 単体テストがある
  When OutputFormat を src/report.rs へ移動し cli.rs に pub use で互換 re-export する
  Then --format text|json の解析・デフォルト値・ヘルプ出力は 1 バイトも変わらない
  And exit コードとエラー文言も変わらない

Scenario: レポート出力（Text/JSON）は byte-identical である
  Given report golden 11 テストと e2e golden が既存の Text/JSON 出力を pin している
  When 移動後の render_report で同じ ReportEvent をレンダリングする
  Then 全 golden は定数を 1 バイトも変更せずにパスする

Scenario: report → cli の依存が 0 になる
  Given OutputFormat の定義が src/report.rs へ移動している
  When src/report.rs の use 文を検査する
  Then crate::cli を参照する行は存在しない
  And cli.rs の pub use report::OutputFormat; により既存の crate::cli::OutputFormat パスはコンパイルされ続ける
```

## 受け入れ基準
- [x] `OutputFormat`（enum + `ValueEnum` derive + doc コメント）が `src/report.rs` へ純移動されている → コミット `bb7a62b`。enum + derive + doc コメントを 1 バイトも変えずに移植し、report.rs は `use crate::cli::OutputFormat;` を削除して derive 用 `use clap::ValueEnum;` を追加
- [x] `src/cli.rs` に `pub use report::OutputFormat;` の互換 re-export が残り、`crate::cli::OutputFormat` パスを参照する既存コード・テストが無変更でコンパイルされる → 元の定義位置に `pub use crate::report::OutputFormat;` を配置。OutputFormat 利用箇所は cli.rs（re-export 経由・既存 parse テスト含む）と report.rs 内のみで main.rs/tests/gui への波及ゼロ
- [x] `src/report.rs` から `use crate::cli::` が 0 件になる（grep で確認して記録） → grep で `crate::cli` 参照 report.rs 0 件を確認
- [x] CLI 解析・`--help` 出力・JSON 契約が byte-identical（`tests/guards/cli_help_parity.rs` と e2e golden が無変更で green） → `Cli.format` の `#[arg(long, value_enum, default_value_t = OutputFormat::Text)]`・derive 属性・variant・doc コメント全て無変更 → CLI 解析・`--help`・JSON 契約 byte-identical
- [x] report golden 11 テストが無変更で green（golden 定数の変更なし） → `cargo test -p pdfukei --lib report::` 13 passed（report golden 11 を含む）
- [x] 出力 PDF/PNG バイト・エラー文言・ログ文言が不変 → 純移動（byte-identical）で出力・文言に触れず・全体 `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（EXIT=0）で回帰保護
- [x] 既存テストの削減・緩和がない（実施前後のテスト件数を記録） → 本 PBI でのテスト変更なし。ラウンド全体は 969 → 1,001 passed（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み・EXIT=0）。`make e2e-app` も GUI E2E passed（EXIT=0）

## テスト戦略
- **parity/golden を先に pin してからリファクタする**: 変更前に `tests/guards/cli_help_parity.rs`・report golden 11 テスト・e2e golden の全 green をベースラインとして記録する。refactor 前後で golden ファイル・定数を 1 バイトも変更しない
- **単体**: cli.rs の既存 parse テスト（`Cli.format` のデフォルト・JSON 解析 assert）が re-export 経由で無変更で通ること。新規テストは原則不要（移動の正しさは既存スイートで検証）
- **guard**: `cli_help_parity` が `--format` のヘルプ出力を pin。byte-identical の検証は golden 無変更 + `make ci` 全緑で完了とする
- **grep 検証**: 実装後に `rg -n "crate::cli" src/report.rs` が 0 件であることを確認する

## 見積もり
- 1 SP（約 10 行の純移動 + re-export 1 行のみ。契約は既存 parity/golden が pin 済みで新規設計判断がない）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（CLI 解析・ヘルプ不変）= `cli_help_parity` と cli.rs の parse 単体テストが無変更で green・シナリオ 2（レポート出力 byte-identical）= report golden 11 を含む `report::` 13 passed + e2e golden（全体 make ci 全緑）・シナリオ 3（report → cli 依存 0）= grep 0 件確認 + re-export により既存 `crate::cli::OutputFormat` パスがコンパイルされ続ける
- [x] 受け入れ基準をすべて満たす（上記 evidence・下記実装記録参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 本 PBI でのテスト変更なし。ラウンド全体は 969 → 1,001 passed（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed・EXIT=0。`make e2e-app` GUI E2E passed・EXIT=0（いずれも 2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・内部 refactor でユーザー向け変更がなければ判断を記録） → byte-identical の内部 refactor（純移動 + re-export）でユーザー向け変更なし → README.md・CHANGELOG.md は更新なしと判断（下記実装記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- コミット: `bb7a62b`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- 移動内容: `OutputFormat`（enum + `ValueEnum` derive + doc コメント）を `src/report.rs` へ純移動（1 バイトも変えずに移植）。`src/report.rs` は `use crate::cli::OutputFormat;` を削除し derive 用 `use clap::ValueEnum;` を追加。`src/cli.rs` は enum 定義を削除し、元の位置に `pub use crate::report::OutputFormat;` の互換 re-export を配置（`crate::cli::OutputFormat` パス不変）
- byte-identical: `Cli.format` の `#[arg(long, value_enum, default_value_t = OutputFormat::Text)]`・derive 属性・variant・doc コメント全て無変更 → CLI 解析・`--help`・JSON 契約は byte-identical
- 検証: `cargo check -p pdfukei` 0 エラー 0 警告。`cargo test -p pdfukei --lib report::` 13 passed（report golden 11 を含む）。grep で `crate::cli` 参照 report.rs 0 件（BDD シナリオ 3 の受入条件達成）。OutputFormat 利用箇所は cli.rs（re-export 経由・既存 parse テスト含む）と report.rs 内のみで main.rs/tests/gui への波及ゼロ
- テスト: 本 PBI での削減・緩和なし。ラウンド全体は 969 → 1,001 passed（+32・fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み・EXIT=0）
- ドキュメント判断: 内部 refactor でユーザー向け変更なし → README.md・CHANGELOG.md は更新なし
