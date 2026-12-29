# PBI: 公開 API 降格 8 種のリリース記録（`[Unreleased]` / リリース判断台帳への反映）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei ライブラリの利用者として、公開 API が `pub(crate)` に降格された破壊的変更を知りたい、なぜなら PBI 2026-12-29-09 は preview 4 種・ocr 4 種の計 8 種を互換ラッパーなしで降格したのに、`[Unreleased]` は空でリリース時の記載候補（PBI 02・08・10）にもこの縮小が挙がっておらず、次リリースの SemVer 判断・リリースノートから欠落する恐れがあるから。

## 優先度
- 台帳: PBI 09（RICE 2.0: R2 I1 C1.0 E1 / 出所: PR #193 レビュー Suggestion 6）
- 依存関係: なし
- 分類: docs（記録・CHANGELOG のみ。互換ラッパーを残す判断を採る場合のみコード追加）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- PBI 2026-12-29-09 で `pub` → `pub(crate)` へ降格された 8 種:
  - preview 4 種: `src/preview/render.rs:285,489,538,610`（`render_cleaned_page_preview_png_with_progress` ほか bytes/PNG 系バリアント）
  - ocr 4 種: `src/ocr/mod.rs:235,259,354,365`（`extract_ocr_from_pdf_file`・`extract_ocr_on_split_document`・`extract_ocr_on_rendered_pages`・`extract_ocr_on_rendered_pages_with_cancel`）
- 対照: `cli::OutputFormat` の report.rs 移動（PBI 2026-12-29-04）には `pub use crate::report::OutputFormat;` の互換 re-export が残されているが、これら 8 種には `#[deprecated]` も互換ラッパーもない
- `CHANGELOG.md:7` の `## [Unreleased]` は空。CHANGELOG 冒頭は Keep a Changelog / SemVer 準拠を明言
- ラウンド 6 の方針は「CHANGELOG 記載はリリース時点で判断（ユーザー向け候補: PBI 02・08・10）」だが、公開 API 縮小はその候補に含まれていない
- `git log origin/main..HEAD -- CHANGELOG.md` は空（PR #193 では未記載）

## ビジネス価値
- 次リリース時に公開 API 破壊（8 種の可視性降格）がリリースノート／リリース判断台帳へ確実に載り、外部利用者と SemVer 判断の説明が欠落しない（測定方法: 記録先に 8 種の一覧と判断が存在し、リリース手順で参照される）
- 互換ラッパーを残すか否かの方針が既存の `cli::OutputFormat` 互換 re-export と整合的に記録される

## BDD受け入れシナリオ

```gherkin
Scenario: 公開 API 縮小がリリース記録に載る
  Given PBI 2026-12-29-09 で 8 種の関数が pub から pub(crate) へ降格した
  When 次リリースの CHANGELOG / リリース判断の記録を確認する
  Then 8 種の公開 API 縮小が破壊的変更として記載され、リリース判断の参照先になっている

Scenario: 互換方針の判断が記録される
  Given cli::OutputFormat は互換 re-export を残している
  When 今回の 8 種の扱いを決定する
  Then 互換ラッパーを残さない（0.x のため許容）か残すかの判断理由が記録されている
```

## 受け入れ基準
- [x] 公開 API 降格 8 種の一覧と影響（破壊的変更）を記録する。置き場所は実行可能な 1 箇所に決める: `CHANGELOG.md` の `[Unreleased] ### Changed`（既存の互換 re-export 撤去項目と同粒度）、または本ラウンド台帳／リリース判断台帳への追記 → `CHANGELOG.md` の `## [Unreleased]` 直下に `### Changed` を新設し 1 項目で記録（コミット e99849f）。preview 4 種（`render_cleaned_page_preview_png_with_progress`・`render_cleaned_page_preview_png_bytes_with_progress`・`render_cleaned_pages_preview_png_bytes_with_progress`・`render_cleaned_comparison_page_preview_png_bytes_with_progress`）と ocr 4 種（`extract_ocr_from_pdf_file`・`extract_ocr_on_split_document` は PBI 07 のデッドチェーン削除を反映し「削除」、`extract_ocr_on_rendered_pages`・`extract_ocr_on_rendered_pages_with_cancel` は非公開化）を列挙
- [x] 互換ラッパー／`#[deprecated]` を残すかの判断を記録する（残さない場合は理由を明記） → 方針「0.x 系のため互換ラッパーは残さない（同 PR の `cli::OutputFormat` 互換 re-export とは別判断）」を CHANGELOG 項目に明記。移行先例（`render_cleaned_page_preview_png_bytes`・`extract_ocr_on_split_document_with_progress_and_cancel`・CLI/GUI 経由）も併記
- [x] 互換ラッパーを残さない場合、実行時コード変更なし。残す場合は `#[deprecated]` 付き互換 `pub` と移行先 doc を追加し、既存テスト・`make ci` 全緑 → 互換ラッパーを残さない判断のため実行時コード変更なし（追加コードなし・docs のみ・新規テストなし・既存テスト無変更）
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → 既存テスト無変更。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- 記録の検証: 記録先のファイルに 8 種の関数名が列挙されていることを確認（docs 変更のみのため自動テスト追加は必須でない）
- 互換ラッパーを残す場合のみ: `cargo check`・doc テスト・既存 preview/ocr テストが green
- 回帰 / e2e: 既存 `make ci` 全件（`cli_help_parity` 等の guard を含む）＋`make e2e-app`

## 見積もり
- 1 SP（根拠: 記録の追記と方針判断のみ。互換ラッパーを採る場合も小規模）

## 実装者向け注記

### 現状コードの確認
```bash
head -20 CHANGELOG.md
git show origin/main:src/ocr/mod.rs | grep -n "^pub fn extract_ocr"
git show origin/main:src/preview/render.rs | grep -n "^pub fn render_cleaned"
grep -n "pub(crate) fn" src/ocr/mod.rs src/preview/render.rs
grep -n "互換\|re-export\|compat" CHANGELOG.md docs/ 2>/dev/null
```
既実装確認済み（2026-12-30 実測）: `CHANGELOG.md:7` の `[Unreleased]` は空で、8 種の降格は未記録（未対処）。

### 実装手順
1. Outside-In: 記録先を 1 箇所に決める（CHANGELOG `[Unreleased] ### Changed` か台帳追記）。リリース手順・既存の互換 re-export 撤去の記載粒度を確認して合わせる
2. 8 種の一覧と影響、互換ラッパー有無の判断理由を記述する
3. 互換ラッパーを残さない場合はコード変更なし。残す場合は `#[deprecated]` 互換関数と移行先 doc を追加し、型検査・テストを通す
4. `make ci` 全緑を確認する

### 落とし穴
- ラウンド 6 は「CHANGELOG はリリース時点で判断」だったため、PR #193 内で `[Unreleased]` に書き始めるかリリース判断台帳に書くかは方針判断。記録先が 1 箇所であることを優先する
- 8 種のうち `extract_ocr_on_rendered_pages_with_cancel` は GUI の `pub` 経由チェーン内で使われるが、外部利用者から直接呼ぶことは可能だった。降格対象として一覧に含める
- PBI 07 がデッドチェーン（`extract_ocr_from_pdf_file`・`extract_ocr_on_split_document`）を削除する場合、8 種のうち 2 種は既に存在しなくなる。PBI 09 は PBI 07 の削除結果と整合するよう一覧の現況を確認して記録する（削除済みなら「削除」として区別）
- 互換ラッパーを追加する場合は `pub use` / `pub fn` の再露出で clippy・dead_code 警告を出さない

## Definition of Done
- [x] 全 BDD シナリオが「記録の確認」として満たされ、テストが要求されない項目はその理由を記録する → シナリオ 1（公開 API 縮小がリリース記録に載る）・シナリオ 2（互換方針の判断が記録される）とも CHANGELOG の `[Unreleased] ### Changed` への記録で満たされる。docs のみの変更（記録先のファイル内容の確認）で自動テストは要求されないため新規テストなし
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準 4 件すべて `[x]`（CHANGELOG 記録・互換ラッパー不採用の理由・実行時コード変更なし・全緑）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存テスト無変更（docs のみ）。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（記録先の更新を実施） → `CHANGELOG.md` の `## [Unreleased]` 直下に `### Changed` を新設し 1 項目で記録
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット e99849f）
- `CHANGELOG.md` の `## [Unreleased]` 直下に `### Changed` を新設し、公開 API の非公開化（`pub` → `pub(crate)` または削除）を 1 項目で記録
- 列挙: preview 4 種（`render_cleaned_page_preview_png_with_progress`・`render_cleaned_page_preview_png_bytes_with_progress`・`render_cleaned_pages_preview_png_bytes_with_progress`・`render_cleaned_comparison_page_preview_png_bytes_with_progress`）と ocr 4 種（`extract_ocr_from_pdf_file`・`extract_ocr_on_split_document` は削除、`extract_ocr_on_rendered_pages`・`extract_ocr_on_rendered_pages_with_cancel` は非公開化）
- 移行先例（`render_cleaned_page_preview_png_bytes`・`extract_ocr_on_split_document_with_progress_and_cancel`・CLI/GUI 経由）と方針「0.x 系のため互換ラッパーは残さない（同 PR の `cli::OutputFormat` 互換 re-export とは別判断）」を明記
- 注記: PBI 07 がデッドチェーン 2 関数を削除した結果を反映し「削除」として区別。ocr の 2 種は PBI 09 実装時は非公開化（`extract_ocr_on_rendered_pages` は `#[cfg(test)]`、`_with_cancel` は `pub(crate)`）

### テスト・検証
- 実行時コード変更なし（互換ラッパーを残さない判断のため追加コードなし）。docs のみのため新規テストなし・既存テスト無変更
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み・EXIT=0）
- `make e2e-app`: GUI E2E passed（EXIT=0）
- ラウンド台帳: `pbi/2026-12-30-00-backlog-pr193-review-fixes.md`
