# PBI: 互換 re-export を撤去し output_policy 正本経路へ統一する

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
クレートの公開 API 保守担当として、`src/cli.rs` に残置された output_policy 互換 re-export ブロックを撤去し、全利用者を `pdfukei::output_policy` 正本経路へ統一したい。なぜなら同一関数に新旧 2 つの公開経路が残ると「どちらが正か」が読めず、新規コードが互換経路をさらに増殖させて撤去機会を永久に失うから

## 背景（レビュー確定事項）

台帳の発見 V3-1〜V3-5。行番号は HEAD `ed64379` で裏取り済み。

- **V3-1（互換経路の実利用が残存）**: `src/cli.rs:17-23` は互換 re-export ブロック（doc comment のみで `#[deprecated]` 等の属性なし）。本ラウンド差分で後続作成された `src/report.rs:20` が `use crate::cli::{AiRequest, OutputFormat, file_name_of};` と互換経路で import し、`src/main.rs:10-12` も `ensure_writable_output` / `file_name_of` / `resolve_batch_output_path` を互換経路のまま使用している。CI・clippy・guard はいずれも沈黙する
- **V3-3（利用者ゼロの re-export 3 件）**: `src/cli.rs:20-23` のうち `build_split_options` / `find_duplicate_input` / `resolve_renamed_output` はリポジトリ全体で cli 経路の利用者 0 件（gui dto.rs:17・gui tests.rs:15-17・guard:23-25・gui batch.rs:18-20 はすべて output_policy 直指定。guard が cli 経由で pin していた経路も本 diff で張り替え済み）。`ensure_writable_output` / `file_name_of` / `resolve_batch_output_path` には実利用者が残存（main.rs:10-12・report.rs:20・tests/integration/batch_input_validation.rs:11）
- **V3-2（doctest の循環ピン）**: `src/output_policy.rs:81` の doctest が `use pdfukei::cli::default_output_path;` と旧名前空間をピンする（リポジトリで cli 経路をピンする唯一の doctest）。cli.rs:18-19 の「existing doctests のため残す」という doc の唯一の参照先がこの自分自身で循環している。当該 doctest は origin/main の cli.rs:786 から移動されたもので、移動時に正本経路へ張り替え可能だった
- **V3-4（二重残置テスト）**: `src/cli.rs:1090-1117` の `cli_batch_output_resolution_and_single_input_guard` のうち `:1114-1117` は移動済み `resolve_batch_output_path` の assert（cli.rs テストモジュールの `use super::*`〔:745-746〕と互換 re-export でベア名が有効になっている）。正本は `src/output_policy.rs:215-226`（None/Some 両ケース）で、cli.rs:1097-1113 の `resolve_output_path_for_write()` 委譲テストと `:1114-1117` は重複
- **V3-5（恒真パリティ pin と guard ヘッダ過大）**: `gui/src-tauri/src/tests.rs:96-115` の「Parity pin」コメント（:98-100）の実体は `:110-113` の「import した関数とそのフルパス呼び出しの比較」恒真アサーションで、GUI `batch.rs` の呼び出し経路を検証していない。guard ヘッダ `tests/guards/output_policy_unification.rs:3` の「Pins that the CLI and GUI batch paths share one core policy」も過大（guard 内に GUI クレートへの参照はコード上ゼロ）。恒真構造自体は origin/main から存在し、本 diff はパス張り替えとコメント書き直しで放置した

## ビジネス価値
- output_policy の公開経路を 1 本にし、新規コードが互換経路を踏む余地を構造的に排除する（測定方法: output_policy 由来 7 関数の cli 経路 import が grep で 0 件）
- 利用者 0 件の互換レイヤと恒真アサーションを撤去し、テストと guard の主張を実際の検証内容と一致させる（偽の安心の除去）
- 既存の CLI 振る舞い・出力には一切触れない refactor である（測定方法: `tests/e2e/e2e_cli.rs` golden が無編集で全件パス）

## 優先度
- 順位: 30（採番順。実施順は台帳「実行順と依存」に従う: fix 22-26 → test 27-29 → refactor/docs 30-34）
- 依存関係: **PBI 26 の後に実施**（`src/report.rs`・`src/main.rs` を共有するため台帳により直列化必須）。PBI 33 は本 PBI の後に実施
- 台帳の発見: V3-1 〜 V3-5

## BDD受け入れシナリオ

```gherkin
Scenario: output_policy 関数の公開経路は単一名前空間に統一される
  Given output_policy の公開関数は src/output_policy.rs に定義されている
  When クレート内コード・統合テスト・GUI・doctest のすべてから同関数を利用する
  Then すべての利用が pdfukei::output_policy 経路となり pdfukei::cli 経由の利用は 0 件である

Scenario: 互換経路の撤去は CLI 出力に 1 バイトも影響しない
  Given CLI の Text/JSON 出力・PDF 出力・エラー文言を pin する golden テストが存在する
  When 互換 re-export ブロックを撤去して import 経路のみを張り替える
  Then tests/e2e/e2e_cli.rs は無編集で全件パスする

Scenario: GUI パリティ pin は batch.rs の実際の呼び出し経路を検証する
  Given GUI のバッチ処理は共有 core policy を通るべきである
  When パリティ pin テストが production_source() で batch.rs のソースを走査する
  Then batch.rs が pdfukei::output_policy の関数を呼び出していることを検証し 正本経路の逸脱やローカル複製の混入を検出できる
```

## 受け入れ基準
- [x] `src/report.rs:20`・`src/main.rs:10-12` の import を正本経路へ張り替える: output_policy 由来の `file_name_of` / `ensure_writable_output` / `resolve_batch_output_path` は `crate::output_policy`（report.rs）および `pdfukei::output_policy`（main.rs）から import する。cli.rs が定義元の `Cli` / `AiRequest` / `OutputFormat` は cli 経路のまま残す
- [x] `tests/integration/batch_input_validation.rs:11` の `ensure_writable_output` も `pdfukei::output_policy` から import する（`Cli` は cli 経路のまま）。テスト内容・アサーションは変更しない
- [x] `src/cli.rs:17-23` の互換 re-export ブロックを全件撤去する（互換ブロックの全廃が最終形）。撤去前に cli 経路の利用者が 0 件であることを grep で再確認し、`src/cli.rs:508`（`find_duplicate_input`）と `src/cli.rs:615`（`build_split_options`）のベア名使用を private import へ置換する
- [x] `src/output_policy.rs:81` の doctest を `use pdfukei::output_policy::default_output_path;` へ修正し、cli 経路をピンする doctest を 0 件にする
- [x] `src/cli.rs:1114-1117` の重複 assert を削除する（正本 `src/output_policy.rs:215-226` が同一成立を担保し、`resolve_output_path_for_write()` 委譲テスト `src/cli.rs:1097-1113` は維持する）
- [x] `gui/src-tauri/src/tests.rs:96-115` を実効化する: 既存の `production_source()`（`tests.rs:21` 定義・`tests.rs:1155` と `:2537` が前例）で `gui/src-tauri/src/batch.rs` のソースを走査し、output_policy 関数の呼び出し経路を assert する。検証の緩和は禁止であり、恒真アサーション（`:110-113`）の単純削除のみでの代替は不可
- [x] `tests/guards/output_policy_unification.rs:1-13` のヘッダ主張を実態に一致させ修正する（guard は CLI クレート側の pin であり GUI クレート実装は参照していない旨を明記）。assert 内容は 1 件も緩和・削除しない
- [x] output_policy 由来 7 関数（`build_split_options` / `default_output_path` / `ensure_writable_output` / `file_name_of` / `find_duplicate_input` / `resolve_batch_output_path` / `resolve_renamed_output`）の cli 経路 import・参照が grep で 0 件、`tests/e2e/e2e_cli.rs` が無編集で全件パス、`RUSTC_WRAPPER="" make ci` と `RUSTC_WRAPPER="" make e2e-app`（gui/src-tauri を触るため）が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` は変更対象外。`RUSTC_WRAPPER="" make ci` 全体の一環として golden が無編集で全緑であることを確認する（byte-identical の証明）

### 統合テスト
- `tests/integration/batch_input_validation.rs` は import 経路のみ張り替え、テスト内容・アサーションは変更しない
- `tests/guards/output_policy_unification.rs` はヘッダ doc のみ修正し、assert は緩和・削除しない。他の guard も含め全体実行でリグレッションがないことを確認する

### 単体テスト
- `src/output_policy.rs:215-226`（`resolve_batch_output_path` の None/Some 両ケース）が cli.rs 側重複 assert 削除後も同一成立を担保することを確認する
- gui `tests.rs` の実効化 pin は、一時的に `batch.rs` の呼び出し経路を逸脱させると失敗すること（red 側の成立）を手元で確認してから元に戻す
- テスト件数は重複 assert 1 件の削除（同一検証内容の二重化解消）を除き減らさない

## 実装アプローチ
- **Outside-In**: 利用者側（report.rs → main.rs → integration test → doctest）から正本経路へ張り替え、最後に供給側（cli.rs の re-export 撤去）を行う。撤去前に全利用者ゼロを grep で確定させる
- **Red-Green-Refactor**: gui tests.rs の実効化 pin を先に入れ、現状の恒真 assert では検出できない偽経路を仕込んで red を確認 → 実効 assert で green → re-export 撤去と doc 修正（refactor）
- 縦スライス順:
  1. ベースライン: テスト一覧を保存し `RUSTC_WRAPPER="" make ci` 全緑を確認
  2. gui tests.rs:96-115 を実効化（red 確認 → green）
  3. report.rs:20 / main.rs:10-12 / batch_input_validation.rs:11 の import 張り替え
  4. output_policy.rs:81 の doctest 張り替え
  5. cli.rs:17-23 撤去（:508・:615 のベア名は private import 化）と cli.rs:1114-1117 重複 assert 削除
  6. guard ヘッダ修正 → grep 0 件確認 → `RUSTC_WRAPPER="" make ci` + `RUSTC_WRAPPER="" make e2e-app`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 26 の後（`src/report.rs`・`src/main.rs` を共有）。PBI 33 は本 PBI の後に実施する
- テスタビリティ: `production_source()` が既存で再利用可能（`gui/src-tauri/src/tests.rs:21`）。guard ヘッダ修正は doc のみで assert に触れない
- 非機能要件: CLI Text/JSON 出力・PDF 出力・エラー文言は 1 バイトも変更しない。`pdfukei::cli` は公開クレートの API であり本変更は公開面の縮小だが、リポジトリ内外で当該経路の利用者が 0 件であることを受入基準で担保する

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "pdfukei::cli|crate::cli" src tests gui/src-tauri/src --glob '*.rs'
rg -n "build_split_options|find_duplicate_input|resolve_renamed_output" src tests gui/src-tauri/src --glob '*.rs'
rg -n "default_output_path" src tests gui/src-tauri/src --glob '*.rs'
```
確認結果:
- 互換 re-export（`src/cli.rs:17-23`・doc comment のみで deprecation 属性なし）の実利用者は 3 箇所のみ: `src/main.rs:10-12`（`ensure_writable_output` / `file_name_of` / `resolve_batch_output_path`）、`src/report.rs:20`（`file_name_of`）、`tests/integration/batch_input_validation.rs:11`（`ensure_writable_output`）。いずれも cli 本体の型（`Cli` / `AiRequest` / `OutputFormat`）との混在 import
- `build_split_options` / `find_duplicate_input` / `resolve_renamed_output` の cli 経路利用者は 0 件（`gui/src-tauri/src/dto.rs:17`・`gui/src-tauri/src/batch.rs:18-20`・`gui/src-tauri/src/tests.rs:15-17`・`tests/guards/output_policy_unification.rs:23-25` はすべて output_policy 直指定。`src/pipeline.rs:25` も output_policy 直指定）。cli.rs 自身は `:508`・`:615` でベア名使用（re-export のスコープ内挙動）
- `default_output_path` の cli 経路 pin は `src/output_policy.rs:81` の doctest のみ
- `src/cli.rs:1090-1117` のテストのうち `:1114-1117` は `resolve_batch_output_path` の assert で正本 `src/output_policy.rs:215-226`（None/Some 両ケース）と重複
- `gui/src-tauri/src/tests.rs:96-115` の恒真アサーションは `:110-113`（import 名とフルパス呼び出しの比較）。guard `tests/guards/output_policy_unification.rs` に GUI クレートへの参照はコード上ゼロ

### 実装手順
1. `cargo test --workspace -- --list` 等でテスト一覧を保存し、ベースラインの `RUSTC_WRAPPER="" make ci` 全緑を確認
2. gui `tests.rs:96-115` を実効化する（先に偽経路を仕込んで red を確認してから、`batch.rs` の output_policy 呼び出し経路を pin する assert へ置換）
3. `src/report.rs:20`・`src/main.rs:10-12`・`tests/integration/batch_input_validation.rs:11` の output_policy 由来 3 関数を正本経路へ張り替え（cli 本体型は cli 経路維持）
4. `src/output_policy.rs:81` の doctest を `pdfukei::output_policy::default_output_path` へ修正
5. `src/cli.rs:508`・`:615` 用に `use crate::output_policy::{build_split_options, find_duplicate_input};`（非 pub）を追加してから `src/cli.rs:17-23` を撤去し、`:1114-1117` の重複 assert を削除
6. `tests/guards/output_policy_unification.rs:1-13` のヘッダを実態に合わせ修正
7. grep で 0 件確認 → `RUSTC_WRAPPER="" make ci` → `RUSTC_WRAPPER="" make e2e-app`
8. 対象ファイルを git 個別 add し Conventional Commits（`refactor: ...` 日本語・本文は「なぜ」）でコミット

### 落とし穴
- `Cli` / `AiRequest` / `OutputFormat` / `CliAiProvider` は cli.rs が定義元である。これらの cli 経路 import は正常であり「cli 経路 0 件化」の対象に含めない（含めると cli.rs 本体の移動という別 refactor に膨らむ）。grep 判定は output_policy 由来 7 関数名に限定する
- `pub use` は cli.rs 自身のスコープにも名前を導入している。ブロック撤去時に `src/cli.rs:508` と `:615` が unresolved になるため、private import の追加を撤去と同じコミットで行う
- doctest は通常の `cargo test` とは別経路で実行される。`make ci` が doctest を含むことを確認し、`src/output_policy.rs:81` の修正漏れが残っていないか grep で裏取りする
- gui テストのソース走査はコメント・doc 内の文字列で誤検知しない（stage 語彙ガード V6-4 の教訓）。assert は import 行と実際の call site を見る
- 出力 byte-identical: import の張り替えは出力に影響しないが、作業中にうっかり文言・順序を触らない。golden テストは無編集で通す
- `gui/src-tauri/**` を触るため `make e2e-app` を省略しない（AGENTS.md の検証要件）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` と `RUSTC_WRAPPER="" make e2e-app` が全緑
- [x] ドキュメント更新済み（CHANGELOG.md に公開 API 面の変更として記録。README の CLI オプション表へ影響がないことを確認）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳（2026-12-28-00-backlog-adversarial-review.md）のステータスを更新する
