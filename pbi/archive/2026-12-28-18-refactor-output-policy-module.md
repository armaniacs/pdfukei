# PBI: 出力ポリシーを中立モジュールへ分離し依存方向を正常化する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
ライブラリ・GUI 開発者として、「出力パス命名と上書きガード」という共有ポリシーが CLI プレゼン層名の `cli` モジュールではなく中立モジュールに置かれ、core pipeline と GUI から `cli` への依存が消えた状態にしたい、なぜならモジュール依存方向が正しくなり、プレゼン層変更と共有ポリシー変更が同じファイルで交差しなくなるから

## ビジネス価値
- `src/pipeline.rs` と GUI バックエンド 3 ファイルから `cli` 名前空間への依存が 0 件になり、`core pipeline → cli`・`GUI → cli` の依存逆転が解消される（grep で測定可能）
- `src/cli.rs` の非テスト行が約 905 行から約 700 行台に減り、意図的見送り中の分割トリガー（非テスト 1,100 行超）の到達を先送りできる
- ポリシー変更時の影響範囲が中立モジュール 1 ファイルに集約され、guard テスト `tests/guards/output_policy_unification.rs` が意味論をピン留めし続けるため、CLI/GUI の契約ずれを変更時に即検出できる

## 優先度
- 順位: 3 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **3.20**（Reach=6 / Impact=2 / Confidence=0.8 / Effort=3.0 SP）
- 依存関係: PBI 15 完了後（src/main.rs・gui/src-tauri/src/batch.rs 隣接のため Batch 2 へ）

## BDD受け入れシナリオ

```gherkin
Scenario: 出力ポリシーは中立モジュールに住み、CLI と GUI が同一契約を使う
  Given build_split_options・file_name_of・resolve_batch_output_path・ensure_writable_output・resolve_renamed_output が中立モジュールへ移動され、src/cli.rs に互換 re-export が残っている
  When CLI バッチと GUI バッチが同じ入力と同じ論理設定で出力パス解決・表示名・上書きガードを実行する
  Then 両者の結果は移動前と 1 バイトも変わらず、guard テストの検証意味論は緩和されていない

Scenario: CLI の出力とエラー文言は完全に不変
  Given 単一ファイル分割・バッチ（--output-dir あり/なし）・--apply-rename（名前衝突時の接尾辞）・上書き拒否・同一入力重複検出の既存契約がある
  When 移動後に同じ引数列で CLI を実行する
  Then 標準出力・標準エラー・生成 PDF・終了コードは移動前と byte-identical である

Scenario: core と GUI は cli 名前空間に依存しない
  Given src/pipeline.rs と gui/src-tauri/src/{batch,dto,main}.rs がポリシー関数を利用している
  When 依存方向を検証する
  Then これらのファイルから crate::cli / pdfukei::cli の import は 0 件になり、src/ai/mod.rs も crate::cli を参照しない
```

## 受け入れ基準
- [x] `build_split_options`・`file_name_of`・`resolve_batch_output_path`・`ensure_writable_output`・`resolve_renamed_output` の 5 関数と関連ヘルパ（`default_output_file_name`・`default_output_path`・`find_duplicate_input`・`resolved_identity`）を中立モジュール（例: `src/output_policy.rs`）へ移動し、`src/cli.rs` に互換 re-export を残す
- [x] `src/pipeline.rs` と GUI 3 ファイル（`gui/src-tauri/src/batch.rs`・`dto.rs`・`main.rs`）の import を中立モジュールへ張り替え、GUI から cli への不要依存解消（`pdfukei::cli` import 0 件）を達成する
- [x] `From<CliAiProvider> for AiProvider` を `src/cli.rs` 側へ移動し、`src/ai/mod.rs` の `use crate::cli::CliAiProvider` を削除して依存を正方向（cli → ai）に統一する
- [x] CLI の標準出力・標準エラー・生成 PDF・エラー文言・終了コードは byte-identical である（単一・バッチ・`--apply-rename`・上書き拒否・重複入力検出を含む）
- [x] `tests/guards/output_policy_unification.rs` は移動に伴う参照修正のみで検証意味を緩和せず、guard テスト全パスである
- [x] `gui/src-tauri/src/tests.rs` の参照（import とフルパス参照）を移動先に合わせて修正し、GUI バックエンドテストが全パスする
- [x] `pdfukei::cli::...` 経路の互換 re-export がコンパイル・doctest を含めて壊れない（`src/cli.rs` の doctest が `pdfukei::cli::default_output_path` を参照しているため）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存 CLI E2E・CLI JSON 契約テスト群（`tests/e2e` 等）を再実行し、バッチ JSON の `file_name` フィールドを含む出力が移動前と byte-identical であることを確認する
- 単一ファイル分割・バッチ（`--output-dir` あり/なし）・`--apply-rename`（衝突時接尾辞 `_2`・`_3`）・上書き拒否（`--force` なし/あり・入力=出力の拒否）・重複入力検出の CLI 実行結果が不変であることを確認する

### 統合テスト
- guard テスト `tests/guards/output_policy_unification.rs` を参照修正のみで全パスさせる（命名・表示名・上書きガード・オプション組立の意味論ピン留めを維持）
- `src/pipeline.rs` 経由の呼び出し（`resolve_renamed_output`・`ensure_writable_output`）を含む既存統合テストが無修正で通ることを確認する
- `gui/src-tauri/src/tests.rs` の出力パス解決・上書きガード・オプション組立テストを移動先参照に修正して全パスさせる

### 単体テスト
- 移動した関数の既存単体テストを移動先モジュールに追随させる（`default_output_path` のディレクトリ保持・裸ファイル名、`resolve_renamed_output` の接尾辞・バッチ内同一名排他・入力自身へのリネーム拒否、`resolve_batch_output_path` の出力ディレクトリ有無）
- `From<CliAiProvider> for AiProvider` の変換テストを `src/ai/mod.rs` から移動先（`src/cli.rs` 側）へ移し、テストコードからの `crate::cli` 依存を残さない

## 実装アプローチ
- **Outside-In**: まず guard テストが現契約（命名・表示名・上書きガード・オプション組立）をピン留めしていることを確認し、移動後も同じアサーションが通り続けることを外側の検証として据える
- **Red-Green-Refactor**: 移動は「無編集で移す → 参照を張り替える → 矮小化された cli.rs を確認する」の順で小さく行い、各段階で guard が green であることを確認する
- 縦スライス順:
  1. ベースライン: `RUSTC_WRAPPER="" make ci` を green で開始し、guard テストのピン留め対象を確認する
  2. `src/output_policy.rs` を新規作成し、5 関数＋関連ヘルパ（約 150-200 行）を中身は無編集で移す。`src/lib.rs` に登録し、`src/cli.rs` に互換 re-export を残す（この時点で byte-identical・guard 全パスを確認）
  3. `src/pipeline.rs` と GUI 3 ファイルの import を `output_policy` へ張り替え、GUI から `pdfukei::cli` import を 0 件にする
  4. `From<CliAiProvider> for AiProvider` を `src/cli.rs` へ移動し、`src/ai/mod.rs` の `crate::cli` 依存（import・随伴テスト）を除去する
  5. guard テストと `gui/src-tauri/src/tests.rs` の参照先を移動先へ更新する（検証意味は緩和しない）
  6. doctest・CLI E2E / JSON 契約テストを再実行して byte-identical を確認し、`RUSTC_WRAPPER="" make ci` 全緑で完了

## 見積もり
3.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 15（panic 閉じ込め）完了後に実施する。両 PBI が `src/main.rs`（import・呼び出し）と `gui/src-tauri/src/batch.rs` に触るため同一バッチ不可（Batch 2）
- テスタビリティ: 対象関数は書き込みを行わない pure check 中心のため、既存 guard テストがそのまま意味論をピン留めできる。移動は import 経路の変更が主体で、関数本体は無編集を保つ
- 非機能要件: **byte-identical**（CLI 標準出力・標準エラー・生成 PDF・エラー文言・終了コードすべて不変）。ピュア Rust（外部 PDF ライブラリ禁止）・ゼロビルド GUI の不変条件を変えない（`tests/guards/architecture_guard.rs` が監視）。新規外部依存を追加しない

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
行番号はレビュー時点の実測であり実装時にはズレる。実装時は関数名 + 概略位置で実コードを再確認すること。

- `src/cli.rs`: 全 1,579 行、テストモジュール開始は 904 行目付近（非テスト約 905 行）。clap 解析・CLI→core 変換・共有オプション構築・fs ガード付き出力ポリシーが同居している
- 移動対象 5 関数（file:line + 関数名）:
  - `build_split_options`（src/cli.rs 734 行付近）: 共有オプション構築。`Cli::to_split_options`（596 行付近）と GUI `dto.rs`（464 行付近）から利用
  - `file_name_of`（src/cli.rs 766 行付近）: ユーザー向け表示名（`"unknown.pdf"` フォールバック）
  - `resolve_batch_output_path`（src/cli.rs 807 行付近）: バッチ出力パス解決（`<stem>_single.pdf`）
  - `ensure_writable_output`（src/cli.rs 843 行付近）: 上書きガード（同一ファイル識別子は常に拒否・既存出力は `force` 要求。pure check）
  - `resolve_renamed_output`（src/cli.rs 865 行付近）: `--apply-rename` のリネーム先解決（接尾辞 `_2`・`_3`…、バッチ内同一名排他、入力自身へのリネーム拒否）
- 関連ヘルパ: `default_output_file_name`（774 行付近・private）・`default_output_path`（797 行付近・doctest 786 行付近が `pdfukei::cli::default_output_path` を参照）・`find_duplicate_input`（818 行付近・CLI と GUI バッチ共有・`Cli::find_duplicate_input` 488 行付近から委譲）・`resolved_identity`（834 行付近・private・`ensure_writable_output` と `find_duplicate_input` が使用）
- 依存逆転の実在箇所:
  - `src/pipeline.rs` 17 行付近: `use crate::cli::{ensure_writable_output, resolve_renamed_output};`（使用は 191 行付近・208 行付近）
  - `src/ai/mod.rs` 23 行付近: `use crate::cli::CliAiProvider;`、34-43 行付近: `impl From<CliAiProvider> for AiProvider`（変換テスト 694-701 行付近）
  - GUI: `gui/src-tauri/src/batch.rs` 16-18 行付近（`ensure_writable_output, file_name_of, find_duplicate_input, resolve_batch_output_path`）・`gui/src-tauri/src/dto.rs` 13 行付近（`build_split_options`）・`gui/src-tauri/src/main.rs` 11 行付近（`file_name_of`）
- CLI 側の参照: `src/main.rs` 11 行付近で `ensure_writable_output`・`file_name_of`・`resolve_batch_output_path` を cli から import し、307・334・344・428・477・862・888 行付近で使用（462・862・888 行付近はバッチ JSON の `file_name` フィールド）
- GUI 内部の indirect 利用: `gui/src-tauri/src/ai.rs` 17-20 行付近が `super::` 経由で `file_name_of` を再利用（main.rs import の再輸出経路）
- ガードテスト: `tests/guards/output_policy_unification.rs` が 21-23 行付近で `pdfukei::cli::{Cli, build_split_options, ensure_writable_output, file_name_of, resolve_batch_output_path}` を import、doc コメント（4-7 行付近）も `pdfukei::cli::*` を参照、98 行付近で "`file_name_of` (core)" と core 関数と呼称している
- 影響（レビュー確定事項）: 出力パス命名・上書きガードというドメインポリシーがプレゼン層名のモジュールに住み、依存が `core pipeline → cli`・`GUI → cli` と逆転している。プレゼン変更と共有ポリシー変更が同一ファイルで交差し、cli.rs は分割トリガー（非テスト 1,100 行超）に接近中

### 実装手順
1. `RUSTC_WRAPPER="" make ci` でベースライン確認。guard テスト `tests/guards/output_policy_unification.rs` のピン留め対象（命名・表示名・上書きガード・オプション組立）を確認する
2. `src/output_policy.rs` を新規作成し、5 関数＋関連ヘルパを無編集で移動。`src/lib.rs` に `pub mod output_policy;` を登録し、`src/cli.rs` に `pub use output_policy::{...};` を残す。この時点でコンパイル・guard・doctest が通ることを確認する（外部挙動不変）
3. `src/pipeline.rs` の import（17 行付近）を `crate::output_policy::{ensure_writable_output, resolve_renamed_output}` へ張り替える
4. GUI 3 ファイル（batch.rs・dto.rs・main.rs）の `pdfukei::cli` import を `pdfukei::output_policy` へ張り替え、`gui/src-tauri` 全体から `pdfukei::cli` import を 0 件にする（`gui/src-tauri/src/tests.rs` の 12 行付近 import・110 行付近フルパス参照も修正）
5. `From<CliAiProvider> for AiProvider` を `src/cli.rs` へ移動し、`src/ai/mod.rs` から `use crate::cli::CliAiProvider`（23 行付近）と変換テスト（694-701 行付近）を除去・移設する
6. guard テストの import・doc コメント参照を `output_policy` へ更新する（アサーション自体は無修正・検証意味の緩和禁止）
7. CLI E2E・JSON 契約テストを再実行し、byte-identical を確認する
8. `RUSTC_WRAPPER="" make ci` 全緑。移動後の cli.rs 非テスト行が約 700 行台になったことを確認する

### 落とし穴
- 互換 re-export の範囲: re-export は `pdfukei::cli` 経路の互換性維持（doctest・既存呼び出し側）のためのもの。pipeline・GUI・ai は re-export を経由させず移動先を直接参照する（re-export 経由に戻すと依存逆転が残る）
- GUI 張り替え漏れ: `gui/src-tauri/src/ai.rs` は `super::` 経由で `file_name_of` を受けるため、`pdfukei::cli` で grep しても直接は出ない。main.rs の import 張り替えで連動解決されるが、`gui/src-tauri` 配下で `cli::` 残存がないか確認する
- `From<CliAiProvider>` 移動時: `src/ai/mod.rs` の本体 import 削除だけでは、同ファイル内テスト（694-701 行付近）がテストコード経由の `crate::cli` 依存を残しうる。変換テストごと移動先へ移す
- doctest: `src/cli.rs` 786 行付近の doctest が `pdfukei::cli::default_output_path` を参照する。互換 re-export を残さないと `make ci` の doctest 段階で失敗する
- CLI JSON 契約テスト群（tests/e2e 等）の再実行: バッチ JSON の `file_name` フィールドは `file_name_of` 出力。移動後に byte-identical を必ず確認する
- guard テストは「移動に伴う参照修正のみ」でパスを維持すること。アサーションの削除・緩和は禁止
- 過去ラウンドの「CLI/pipeline/speculative 重複整理」とは別論点（あちらは重複排除、本 PBI は SSOT の置き場所と依存方向）。重複を戻す提案ではない
- 行番号はレビュー時点の実測であり実装時にはズレる。関数名 + 概略位置で実コードを再確認してから着手する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- 新規: `src/output_policy.rs`（`build_split_options` / `file_name_of` / `resolve_batch_output_path` / `ensure_writable_output` / `resolve_renamed_output` と関連テスト）
- `src/lib.rs`（mod 登録）／`src/cli.rs`（移動・互換 re-export・`From<CliAiProvider> for AiProvider` をここへ移設）
- `src/pipeline.rs`・`src/ai/mod.rs`（cli 依存の解消）
- `gui/src-tauri/src/{batch,dto,main}.rs`・`gui/src-tauri/src/tests.rs`（`pdfukei::output_policy` 経由へ張り替え）
- `tests/guards/output_policy_unification.rs`（参照修正のみ・検証は緩和せず）

### 検証結果
- `cargo check -p pdfukei -p pdfukei-gui`: OK／`cargo clippy -p pdfukei -p pdfukei-gui --all-targets`: 違反 0
- `cargo test -p pdfukei --test guards output_policy`: 5 passed／`--lib`: 553 passed／`--bin pdfukei`: 7 passed／`pdfukei-gui --bin`: 73 passed／`--doc`: 9 passed
- 依存方向: `pipeline.rs`・`src/ai/**`・`gui/**` の `crate::cli` / `pdfukei::cli` 参照 0 件（grep 測定）
- `src/cli.rs` 非テスト行: 約 905 → 743 行（分割トリガー 1,100 行の先送り効果）
- `RUSTC_WRAPPER="" make ci`: 全緑（921 tests passed）

### 注記（実装上の判断）
- テスト `cli_renamed_output_suffixes_collisions_and_guards_input` は移動先モジュールに追随させ `renamed_output_suffixes_collisions_and_guards_input` に改名し、`resolve_batch_output_path` の出力ディレクトリ有無テストを新モジュールに追加
