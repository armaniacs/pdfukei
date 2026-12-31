# PBI: CleanPageDto の生成・マージを網羅保護する

> **ステータス**: `READY`
> **作成日**: 2026-12-31
> **実行順**: 14 / RICE 2.5（R=5, I=1, C=1.0, E=2）
> **種別**: refactor
> **依存**: [PBI 10](2026-12-31-10-refactor-pdf-decode-limit-unification.md)（`compose.rs`）, [PBI 19](2026-12-31-19-refactor-layer2-plan-commit-shared.md)（`apply.rs`）

## ユーザーストーリー
将来 `CleanPageDto` に新しいテレメトリ項目を追加する保守担当者として、フィールド追加時に生成・マージ箇所の追加漏れをコンパイラに検出してほしい、なぜなら現行実装は `CleanPageDto::empty()` 起点のフィールド個別代入と手書きマージで構成され、新フィールドを `CleanPageDto` に追加しても生成・マージの片方だけ追加した状態でコンパイルが通ってしまい、特定の経路（L1 のみ・L2 のみ・skip/pass-through・dewarp 適用など）だけ値が静かに落ちるから

## ビジネス価値
- `CleanPageDto` の全フィールド（13 フィールド）が生成 4 箇所・マージ 1 箇所で網羅的に扱われ、将来のフィールド追加時に `E0063` / `E0027`（構造体リテラル不足）または網羅 `match` / 分解のコンパイルエラーで即座に検出できる。
- `--dry-run --format json` と GUI/レポートの scan-cleanup テレメトリ契約（キー集合・値・`skip_serializing_if` による省略挙動）は完全に不変。
- 既存の `empty()` ベース生成を全フィールド構造体リテラルに置き換え、意図しない既定値の混入（フィールド追加時に `None`/`0` のまま残る事故）を構造的に防ぐ。

## 背景（現状と問題）
- `src/clean/mod.rs:706-726` の `CleanPageDto` は 13 フィールドを持つ（`output_page_number`, `source_input_page`, `skew_deg`, `content_box`, `detected_color_space`, `effective_clean_mode`, `skipped_reason`, `dewarp_status`, `dewarp_curvature`, `dewarp_mesh`, `ink_black_point`, `ink_applied`, `figure_protected_ratio`）。
- `src/clean/mod.rs:753-772` の `CleanPageDto::empty(layout)` が全フィールドを既定値で埋める起点を提供している。フィールド追加時は `empty()` だけ直せば生成側はコンパイルが通るため、各生成関数が新フィールドを設定し忘れても検出できない。
- 生成箇所は `empty()` 起点の個別代入・上書きで分散している:
  - `src/clean/compose.rs:274-289` の `clean_page_dto`（`skew_deg` / `content_box` / `skipped_reason` のみ設定）
  - `src/clean/compose.rs:246-249`（L1 skip）、`:252-259`（dewarp 適用ページの空 DTO）
  - `src/clean/enhance/apply.rs:958-975` の `processed_page_dto`（11 フィールドを代入、`skipped_reason` 等は暗黙に既定値）
  - `src/clean/enhance/mod.rs:362-385` の `push_skipped_layer2_dto`、`:387-397` の `push_pass_through_layer2_dto`
  - `src/clean/mod.rs:776-788` の `build_pass_through_clean_report`（`empty` をそのまま使用）
- `src/clean/enhance/mod.rs:292-304` の no-raster 経路も上記 2 ヘルパ経由で DTO を生成する。
- `src/clean/mod.rs:790-849` の `merge_clean_reports` は L1 DTO をベースに L2 DTO のフィールドを手書きで 11 個マージしている（`:815-838`）。`l1_pages` 欠落時は `empty(layout)` 起点。新フィールド追加時にこのブロックへ条件付きマージを書き忘れてもコンパイルが通る。フィールドごとに `or` の優先順位（`page.skipped_reason.or(l2_page.skipped_reason)` と `l2_page.dewarp_status.or(page.dewarp_status)` が混在）も暗黙知になっている。
- 既存の契約テスト: `src/clean/mod.rs:1164-1220`（`empty_clean_page_dto_matches_legacy_literal_and_supports_overrides`）、`src/clean/mod.rs:1222-1254`（`clean_summary_dto_converts_to_snake_case_json`）、`src/clean/enhance/apply.rs:1450-1458`（`processed_page_dto` 単体）、`tests/e2e/e2e_cli.rs:2066-2103`（`--dry-run --format json` のキー存在・省略契約）、`tests/integration/clean_figure_protection.rs` / `clean_text_enhance.rs` のレポート値テスト。

## BDD受け入れシナリオ

```gherkin
Scenario: CleanPageDto に新フィールドを追加すると生成・マージの追加漏れがコンパイルエラーになる
  Given CleanPageDto の生成関数群と merge_clean_reports が全フィールドを構造体リテラル/網羅分解で扱っている
  When CleanPageDto に試作フィールドを 1 つ追加してコンパイルする
  Then 各生成関数（compose/apply/enhance mod/pass-through）で構造体リテラル不足のエラーになる
  And merge_clean_reports の網羅分解で未処理フィールドのコンパイルエラーになる
  And 試作フィールドを元に戻す

Scenario: マージと生成のリファクタリング後も JSON キー順・値が完全に不変である
  Given 同一の固定入力 PDF と同一の clean オプション群がある
  When 変更前後で --clean / --whiten / --darken-ink / --enhance-text / dewarp / skip 経路の --dry-run --format json と CleanSummaryDto::to_json() を比較する
  Then JSON のキー集合・キー順・値がすべて一致する
  And None フィールドの省略挙動（dewarpStatus / inkBlackPoint 等）が一致する
```

## 受け入れ基準
- [ ] `merge_clean_reports` が L1/L2 DTO を構造体パターンで網羅分解（`CleanPageDto { .. }` のワイルドカードなし、または網羅フィールド列挙）し、新フィールド追加時に未処理フィールドがコンパイルエラーになる。フィールドごとのマージ優先順位（L1 優先 / L2 優先）は現行 `src/clean/mod.rs:815-838` と同一で、意図をコメントまたは補助関数で明示する
- [ ] 生成関数（`clean_page_dto`、`processed_page_dto`、`push_skipped_layer2_dto`、`push_pass_through_layer2_dto`、compose の skip/dewarp ページ）を `empty()` 起点の個別代入から全フィールド構造体リテラル構築へ置き換え、フィールド追加時に E0063 になる
- [ ] `CleanPageDto::empty(layout)` の用途を整理する: 既定値そのものが仕様である経路（`build_pass_through_clean_report`、`merge_clean_reports` のページ欠落フォールバック、compose の dewarp 適用空 DTO 等）に限定して残すか、全フィールド明示の専用ヘルパへ置換する。残す場合は「意図的な既定値」であることをコメントで示す
- [ ] `src/clean/mod.rs:1164-1220` の既存単体テストおよび `src/clean/mod.rs:1222-1254` の snake_case JSON テスト、`src/clean/enhance/apply.rs:1450-1458` の `processed_page_dto` テストを維持し、必要なら構造体リテラル比較を維持したまま通す
- [ ] JSON キー順・値の不変を pin するテストを追加または既存契約テスト（`tests/e2e/e2e_cli.rs:2066-2103` 等）を拡充し、変更前後で出力 JSON が一致することを確認する
- [ ] 負の証明として、`CleanPageDto` へ一時的にダミーフィールドを追加したとき生成・マージ箇所でコンパイルエラーになることを確認し、元に戻す
- [ ] `RUSTC_WRAPPER="" make ci` が全件パスする（fmt / clippy `-D warnings` 含む）

## テスト戦略（t_wadaスタイル）
- **単体テスト**: `merge_clean_reports` の全分岐（L1 のみ / L2 のみ / 両方 / 両方なし / ページ数不一致 / L2 の `content_box`・`skew_deg` 上書き / `or` 優先順位 / dewarp・ink・figure フィールド）を固定入力で検証し、変更前の出力と等価であることを先に固定する。`processed_page_dto`・skip/pass-through DTO の各フィールド値を網羅的に検証する。
- **契約テスト**: `CleanSummaryDto::to_json()` の JSON（キー順を含む文字列比較、または serde_json のシリアライズ結果比較）と `empty` / skip / processed / merge 後の値等価。`serde_json` は `preserve_order` 無効のためキー順は構造体定義順ではなくソート順だが、実出力の文字列一致で固定する。
- **E2E・統合**: 既存 `tests/e2e/e2e_cli.rs`（`e2e_cli_darken_ink_dry_run_json_reports_black_point` 等の dry-run JSON 契約）と `tests/integration/clean_figure_protection.rs` / `clean_text_enhance.rs` / `clean_layer2.rs` が退行なくパス。CLI/GUI のレポート値・省略挙動が不変。
- **負の証明**: ダミーフィールド追加→コンパイル失敗の確認→原状復帰（`cargo check` 等で検証）。

## 実装アプローチ
1. 既存の出力契約を先に固定する（`merge_clean_reports` と各 DTO 生成の単体テスト、dry-run JSON の文字列/値 pin）。
2. `merge_clean_reports` の L1/L2 マージを、`CleanPageDto` の網羅分解（例: `let CleanPageDto { output_page_number, source_input_page, ... } = l2_page;` または全フィールド列挙の `match`/デストラクチャリング）で書き直し、フィールド追加時に `E0027` で落ちるようにする。マージ規則を 1 フィールドずつ現行と照合する。
3. 各生成関数を `CleanPageDto { output_page_number: layout..., ..., figure_protected_ratio: ... }` の全フィールド構造体リテラルへ変更する。既定値のままにするフィールドも明示的に `None` / 0.0 と書く。
4. `CleanPageDto::empty` の残存呼び出しを精査し、意図的な既定値用途のみ残す（コメント付与）か、明示リテラル/専用ヘルパへ寄せる。`empty_clean_page_dto_matches_legacy_literal_and_supports_overrides` は `empty` を残す場合そのまま維持し、削除するなら等価テストをリテラル比較へ置換する。
5. 負の証明（ダミーフィールド追加）を実施して元に戻し、`RUSTC_WRAPPER="" make ci` を実行する。

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: 新規クレートなし。`serde_json` の `preserve_order` 無効・既存 serde 属性（`rename_all = "camelCase"`, `skip_serializing_if = "Option::is_none"`）は変更しない。
- **PBI 10 / 19 との関係**:
  - PBI 10 は `src/clean/compose.rs` の decode ヘルパ統一を扱う。本 PBI は同じ `compose.rs` の `clean_page_dto` と skip/dewarp 生成箇所を触るため、PBI 10 の変更と行範囲が重なる場合は PBI 10 を先に取り込んでから rebase する。
  - PBI 19 は `src/clean/enhance/apply.rs` の直列/並列計画・コミット・DTO 共有化と `src/clean/enhance/mod.rs` の no-raster DTO 共通ヘルパ化を扱う。PBI 19 が DTO 生成ヘルパを移動・集約する可能性が高いため、本 PBI は PBI 19 完了後の関数配置に対して網羅リテラル化・`empty()` 整理を行う。PBI 19 で導入された共有 DTO ヘルパがあれば、本 PBI はそれを網羅リテラル化する形に合わせる。
- **互換性**: `CleanPageDto` は `Serialize` のみ（`Deserialize` なし）で、`pub` 構造体のフィールドは公開 API。フィールド名・型・順序・serde 属性は一切変更しない。`pub(crate)` の `empty()` シグネチャを残すか削除するかは crate 内利用のみのため自由だが、テストの互換確認を維持する。
- **非機能要件（6 軸）**: レイテンシ・RSS・バイナリサイズ・ビルド時間への影響なし（コンパイル時定数の構造変化のみ）。出力 PDF / JSON のバイト一致は不変。
- **リスク**: `or` の左右（L1 優先/L2 優先）を取り違えると値が静かに変わるため、フィールドごとの現行規則を表にした上で単体テストで固定する。

## 実装者向け注記

### 現状コードの確認（フェーズ0 確認済み・2026-12-31）
- `CleanPageDto` 定義: `src/clean/mod.rs:706-726`（13 フィールド）
- `CleanPageDto::empty`: `src/clean/mod.rs:753-772`
- `build_pass_through_clean_report`: `src/clean/mod.rs:776-788`
- `merge_clean_reports`: `src/clean/mod.rs:794-849`（マージ本体 `:815-838`）
- `clean_page_dto`: `src/clean/compose.rs:274-289`、呼び出し側の skip/dewarp 生成 `:246-259`
- `processed_page_dto`: `src/clean/enhance/apply.rs:958-975`（単体テスト `:1450-1458`）
- `push_skipped_layer2_dto` / `push_pass_through_layer2_dto`: `src/clean/enhance/mod.rs:362-397`（no-raster 経路 `:292-304`）
- 既存契約テスト: `src/clean/mod.rs:1164-1254`、`tests/e2e/e2e_cli.rs:2066-2103`、`tests/integration/clean_figure_protection.rs`、`clean_text_enhance.rs`

### マージ優先順位の現行規則（変えないこと）
- `output_page_number` / `source_input_page`: L1 ベース（L1 欠落時は `layout` 由来）
- `content_box`: L2 が `Some` なら L2、それ以外は L1
- `skew_deg`: L2 が `0.0` でなければ L2、それ以外は L1
- `detected_color_space` / `effective_clean_mode`: 常に L2 の値で上書き
- `skipped_reason`: L1 優先（`page.skipped_reason.or(l2_page.skipped_reason)`）
- `dewarp_status` / `dewarp_curvature` / `dewarp_mesh` / `ink_black_point` / `ink_applied` / `figure_protected_ratio`: L2 優先（`l2_page.xxx.or(page.xxx)`、`dewarp_mesh` は clone）

### 実装手順
1. 上記の単体テスト・JSON 契約テストを先に実行し、変更前の基準を確認する。
2. `merge_clean_reports` を網羅分解に書き換える。
3. 各生成関数を全フィールド構造体リテラルへ変更する（`empty()` を残す箇所は用途コメント付き）。
4. ダミーフィールド追加でコンパイルエラー（E0063 / E0027）を確認し、元に戻す。
5. `RUSTC_WRAPPER="" make ci` を通し、出力 JSON の差分がないことを確認する。

### 落とし穴
- `#[serde(skip_serializing_if = "Option::is_none")]` の付いた 6 フィールド（`dewarp_status`, `dewarp_curvature`, `dewarp_mesh`, `ink_black_point`, `ink_applied`, `figure_protected_ratio`）の省略挙動を壊さない。
- `src/clean/enhance/apply.rs` の並列・直列両経路が同じ DTO ヘルパを呼ぶことを確認し、片方の経路だけ別生成ロジックを持ち込まない（PBI 19 の共有化結果に従う）。
- `clean_page_dto` の `skew_deg` は 2 桁丸め（`(plan.skew_deg * 100.0).round() / 100.0`）を維持する。
- `src/clean/mod.rs:1164` のテストは `CleanPageDto { ... }` の全フィールドリテラルを含むため、`empty()` を廃止する場合はテストも併せて調整する（ただし構造体リテラル比較の意図は残す）。
- 他 PBI が追加するテストや台帳・CHANGELOG は触らない。

## Definition of Done
- [ ] 全BDDシナリオが自動テスト・負の証明（ダミーフィールド追加でのコンパイルエラー確認）で検証済み
- [ ] `merge_clean_reports` と全生成関数が網羅分解・構造体リテラルで構築され、`empty()` の残存用途が整理済み
- [ ] 既存 JSON 契約テスト・統合テスト・CLI E2E が全件パスし、JSON キー順・値が不変
- [ ] `RUSTC_WRAPPER="" make ci` が全件パスする
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み
