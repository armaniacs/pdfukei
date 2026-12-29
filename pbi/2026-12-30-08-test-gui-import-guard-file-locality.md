# PBI: GUI `output_policy` import guard のファイル局所性復元

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の保守担当として、GUI バッチが共有ポリシー関数を正規モジュール `pdfukei::output_policy` から直接 import する契約を guard がファイル局所で守ってほしい、なぜなら PR #193 は `import_blocks` を `production_source()` 全体の和集合を連結する形に緩めたため、`dto.rs` に re-export を置いて `batch.rs` が `use crate::dto::...` に切り替えても guard を通過してしまうから。

## 優先度
- 台帳: PBI 08（RICE 1.0: R2 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 7）
- 依存関係: なし（gui/src-tauri/src/tests.rs を PBI 04・05・12 と共有しうるため 同一バッチにしない）
- 分類: test（テストのみ・実行時コード変更なし）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/src-tauri/src/tests.rs:129-155`: `while let Some(offset) = source[cursor..].find("use pdfukei::output_policy::{")` で `production_source()`（`main.rs` / `dto.rs` / `error_format.rs` / `batch.rs` の連結）内の全 import ブロックを `import_blocks` に集めて `contains(policy_fn)` を判定する
- 旧ガードは最初の import ブロック（実質 `batch.rs`）だけを検査していた。PBI 2026-12-29-11 で `dto.rs` に `use pdfukei::output_policy::{SplitSettings, build_split_options}` が増えたため、ループ化して両ブロックを通す対応をした結果、ファイル局所性が落ちた
- 迂回例: `dto.rs` に `pub(crate) use pdfukei::output_policy::ensure_writable_output;` を置き、`batch.rs` を `use crate::dto::ensure_writable_output;` に差し替えると、`import_blocks` に名前が現れ、呼び出し形 `ensure_writable_output(input_path, default_output, force)` も不変なので guard は通る
- `dto.rs` の `SplitSettings` / `build_split_options` import は正規（本番 2 呼び出し点の 1 つ）なので許可対象

## ビジネス価値
- 「`batch.rs` が正規モジュールから共有ポリシー関数を直接 import する」契約がファイル局所検査で守られ、迂回経路（dto.rs 経由の再輸出）を fail-closed で検知する（測定方法: 迂回差し替えの負の検証で guard が FAIL）
- テストのみの変更で実行時挙動・契約は不変

## BDD受け入れシナリオ

```gherkin
Scenario: batch.rs が正規モジュールから 4 関数を直接 import していることを検査する
  Given batch.rs に use pdfukei::output_policy::{...} がある
  When guard を実行する
  Then ensure_writable_output / file_name_of / find_duplicate_input / resolve_batch_output_path が batch.rs の import ブロックに含まれる

Scenario: dto.rs 経由の迂回 import が検知される
  Given dto.rs に policy 関数の re-export を置き batch.rs が use crate::dto::ensure_writable_output に切り替えた
  When guard を実行する
  Then guard は FAIL する
```

## 受け入れ基準
- [x] 4 関数の import 検査対象を `batch.rs` 単体（`include_str!("batch.rs")` の import ブロック）に限定する。`dto.rs` の `SplitSettings` / `build_split_options` import は現状どおり許容する → 実装済み（コミット ffd307c・`gui/src-tauri/src/tests.rs` のみ）: `resolve_batch_output_path_uses_shared_core_policy` の 4 関数 import 検査を `production_source()` 和集合から `include_str!("batch.rs")`（`#[cfg(test)]` 以降を除去）の import ブロック単体へ限定。`source` 全体の `pdfukei::cli` 迂回禁止・呼び出し形・local duplicate 禁止 assert は維持
- [x] import ブロック抽出のヘルパをファイル指定で再利用できる形にし、`batch.rs` の import ブロックに 4 関数がすべて含まれることを assert する（部分マッチ・空文字の誤パスなし） → `output_policy_import_block(source)` ヘルパを追加し、4 関数 import 検査を `include_str!("batch.rs")` の import ブロック単体へ限定
- [x] 負の検証: `batch.rs` の import を `dto.rs` 経由に差し替えて guard が FAIL（修正前は PASS だった穴を実証）→ 復元後 PASS（コミットには含めない） → `dto.rs` に `pub(crate) use pdfukei::output_policy::ensure_writable_output;` を追加し `batch.rs` から `ensure_writable_output` を外して `use crate::dto::ensure_writable_output;` に差し替え → ガードが `GUI batch must import ensure_writable_output directly from pdfukei::output_policy` で FAIL（`tests.rs:168`）→ 復元後 PASS
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → 削減なし（既存テストの強化・gui 86 passed・テスト件数不変）。`make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- 単体（`gui/src-tauri/src/tests.rs`）: `include_str!("batch.rs")` から import ブロックを抽出して 4 関数を検査する。`production_source()` 全体の `pdfukei::cli` 迂回禁止・local duplicate 禁止の既存 assert は無変更で維持する
- 負の検証: 上記迂回ケースを一時的に作って FAIL を確認 → 復元
- 回帰: gui テスト全件＋`make ci`

## 見積もり
- 1 SP（根拠: テスト内の import 抽出ループのファイル限定化のみ。実行時コード変更なし）

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '120,175p' gui/src-tauri/src/tests.rs
grep -n "use pdfukei::output_policy" gui/src-tauri/src/main.rs gui/src-tauri/src/dto.rs gui/src-tauri/src/error_format.rs gui/src-tauri/src/batch.rs
```
既実装確認済み（2026-12-30 実測）: `gui/src-tauri/src/tests.rs:131-148` の union ループが現存（未対処）。

### 実装手順
1. Outside-In: 迂回ケース（dto.rs re-export + batch.rs の `use crate::dto::...`）の RED を先に確認できるよう、guard ヘルパをファイル指定に変えるテストを書く
2. `batch.rs` 単体の import ブロック抽出に限定する
3. `dto.rs` の `SplitSettings` import は別 assert（または検査対象外）として扱う
4. 負の検証で迂回 FAIL を確認する
5. `cargo test -p pdfukei-gui` → `make ci`

### 落とし穴
- `batch.rs` が今後 `build_split_options` / `SplitSettings` を import する可能性はある（現状は dto.rs のみ）。4 関数の必須集合は現在の契約を維持し、余計な import は拒否しない
- `find_duplicate_input` 等の呼び出し形 assert は `production_source()` 全体を見ている。import の局所性だけを厳しくする
- 負の検証はファイルを実際に書き換えるため、復元後に `git diff` 0 を確認する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（batch.rs 単体 import ブロックの 4 関数 assert）・シナリオ 2（dto.rs 経由迂回で FAIL）を `resolve_batch_output_path_uses_shared_core_policy` で検証
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準の各 evidence を参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → gui 86 passed（PBI 04/05/12 の +3 のみ・本 PBI は既存テストの強化）。削減・緩和なし
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（テストのみ・ユーザー向け変更なしを確認） → テストのみ・実行時コード変更なし・ユーザー向け変更なし（README/CHANGELOG 更新不要）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット ffd307c・`gui/src-tauri/src/tests.rs` のみ・実行時コード変更なし）
- `output_policy_import_block(source)` ヘルパを追加
- `resolve_batch_output_path_uses_shared_core_policy` の 4 関数 import 検査を `production_source()` 和集合から `include_str!("batch.rs")`（`#[cfg(test)]` 以降を除去）の import ブロック単体へ限定
- `source` 全体の `pdfukei::cli` 迂回禁止・呼び出し形・local duplicate 禁止 assert は維持

### 負の検証
- `dto.rs` に `pub(crate) use pdfukei::output_policy::ensure_writable_output;` を追加し、`batch.rs` の `use pdfukei::output_policy::{...}` から `ensure_writable_output` を外して `use crate::dto::ensure_writable_output;` に差し替え → ガードが `GUI batch must import ensure_writable_output directly from pdfukei::output_policy` で FAIL（`tests.rs:168`）→ 復元後 PASS（旧 union 検査では通っていた迂回の実証）

### 検証
- gui テスト 86 passed（PBI 04/05/12 の +3 のみ・本 PBI は既存テストの強化）・`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）
