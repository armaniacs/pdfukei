# PBI: CLI clean オプションと Gui OCR 既定値の網羅保護を追加する

> **ステータス**: READY
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)
> **実行順**: 5 / **候補**: 11a

## ユーザーストーリー

pdfukei の保守担当として、`CleanOptions` や `OcrOptions` にフィールドを追加したとき、CLI の変換処理や GUI の DTO 変換が「古い既定値のまま黙って新フィールドを落とす」のではなく、コンパイルエラーとガードテストで即座に気付けるようにしたい。なぜなら、現状の `Cli::apply_clean_settings` は個別代入、`GuiOcrOptions::to_core` は `..OcrOptions::default()` で残りフィールドを埋めており、GUI の clean オプション `cliFlag` も README と照合されていないため、フィールド追加や CLI フラグ変更が CI を緑のまま通過してしまうから。

## 優先度

- 台帳: 実行順 5 / 候補 11a
- RICE: 6.0（R6 I1 C1.0 E1）
- 依存関係: なし
- 分類: refactor（外部挙動・CLI 契約・IPC 契約・既存出力はすべて不変。コンパイル時網羅保護とガードテストのみ追加）

## 背景（現状と file:line）

- `src/clean/mod.rs:251-276` の `CleanOptions` は 22 フィールド（`page_overrides` を含む）。`src/cli.rs:626-649` の `Cli::apply_clean_settings` は `opts.clean.*` への個別代入のみで、`CleanOptions` にフィールドを追加してもコンパイルエラーにならない。`page_overrides` は別メソッド `register_clean_page_overrides`（`src/cli.rs:653-676`）で `clean_override_mut` により書き込まれる
- `opts.clean` は `build_split_options`（`src/output_policy.rs:58-87`、`clean: CleanOptions::default()`）経由で既定値が入り、その後 `apply_clean_settings` が全フィールド（`page_overrides` を除く）を上書きする。`--clean` の短縮は `deskew = self.clean || self.deskew` 等の合成で表現されている（`src/cli.rs:630-632`）
- `gui/src-tauri/src/dto.rs:331-341` の `GuiOcrOptions::to_core` は `OcrOptions { engine, model, min_score, ..OcrOptions::default() }` と省略記法を使っており、`src/ocr/mod.rs:55-75` の `OcrOptions`（`engine` / `model` / `model_dir` / `min_score` / `dpi`）にフィールドが増えても `default()` で黙って埋められる。`GuiOcrOptions`（`dto.rs:307-321`）には `no_split` / `force_ocr` / `sidecar` があり、これらは `OcrOptions` ではなく呼び出し側で扱う（`to_core` に含めない）
- GUI の clean オプションは `gui/dist/settings.js:33-87` の `CLEAN_OPTION_FIELDS` に `cliFlag`（`protectFigures` のみ `cliFalseFlag: "--no-protect-figures"`）を持つが、`gui/tests/option_boundary.test.mjs:169-183` が README と照合するのは `SPLIT_OPTION_FIELDS` のみ。`tests/guards/option_bounds_parity.rs` も冒頭コメントで `cliFlag` 照合を対象外と明記している（`tests/fixtures/option_bounds.json` は数値既定値・範囲のみ）
- `tests/guards/cli_help_parity.rs:29-47` は clap の全 long flag が README に現れることを固定しているため、clean の `cliFlag` / `cliFalseFlag` を README と突き合わせれば clap まで間接的に固定できる
- 既存の GUI 変換テスト（`gui/src-tauri/src/tests.rs:1243-1299`）は `to_core` の `dpi == DEFAULT_OCR_DPI`・`model_dir.is_none()`・エンジン既定 `orono-tiny`・`min_score` 既定 `0.5` を pin 済み

## ビジネス価値

- `CleanOptions` / `OcrOptions` へのフィールド追加時、CLI・GUI の変換漏れをコンパイルエラー（E0063/E0027）で即検出できる（測定方法: 一時的にダミーフィールドを追加した負の検証で `cargo check` が失敗することを確認）
- GUI clean の CLI フラグ表記と README / clap 定義の drift を CI が fail-closed で検知できる（測定方法: `cliFlag` の 1 件を一時的にズラしたガードテストの負の検証）
- 上記を既存の CLI/GUI 挙動・エラー文言・オプション既定値を一切変えずに達成する（測定方法: 既存テスト全緑＋`make ci`）

## BDD受け入れシナリオ

```gherkin
Scenario: CleanOptions にフィールドを追加すると CLI 変換がコンパイルエラーになる
  Given src/cli.rs の apply_clean_settings が CleanOptions を全フィールド構造体リテラルで構築している
  When CleanOptions に新フィールドを追加して cargo check を実行する
  Then apply_clean_settings の構造体リテラルで新フィールドが不足しコンパイルエラーになる

Scenario: OcrOptions にフィールドを追加すると GUI 変換がコンパイルエラーになる
  Given gui/src-tauri/src/dto.rs の GuiOcrOptions::to_core が OcrOptions を省略記法なしの全フィールド構造体リテラルで構築している
  When OcrOptions に新フィールドを追加して cargo check を実行する
  Then to_core の構造体リテラルで新フィールドが不足しコンパイルエラーになる

Scenario: GUI clean オプションの cliFlag が README / clap と一致する
  Given gui/dist/settings.js の CLEAN_OPTION_FIELDS と README のオプション表、clap の定義がある
  When option boundary ガードテストを実行する
  Then 各 clean フィールドの cliFlag または cliFalseFlag が README のオプション表に存在し、cli_help_parity を介して clap の実フラグと一致する

Scenario: clean の cliFlag に drift があるとガードが落ちる
  Given CLEAN_OPTION_FIELDS のいずれかの cliFlag を README に存在しない値へ一時的に変更する
  When option boundary ガードテストを実行する
  Then 該当フィールドの欠落を理由にテストが失敗する

Scenario: CLI clean・GUI OCR の既存契約が不変である
  Given 既存の CLI 引数（--clean / --deskew / --no-protect-figures 等）と GUI OCR ペイロードがある
  When to_split_options と GuiOcrOptions::to_core を実行する
  Then 生成される SplitOptions.clean と OcrOptions の値（既定値・短縮合成・反転フラグを含む）はリファクタ前と完全に一致する
```

## 受け入れ基準

- [x] `src/cli.rs:626-649` の `apply_clean_settings` を、`CleanOptions` の全 22 フィールドを明示列挙した構造体リテラルで `opts.clean` を構築する形に変更する（`..CleanOptions::default()` や `..Default::default()` を使わない）。`page_overrides` は `BTreeMap::new()` で初期化し、既存どおり直後の `register_clean_page_overrides`（`src/cli.rs:653-676`）で上書きされることを保つ。`--clean` による `deskew` / `crop_border` / `unify_margins` の合成、`protect_figures: !self.no_protect_figures`、`parse_rotate_pages` のエラー伝播をすべて現行どおり維持する
- [x] `gui/src-tauri/src/dto.rs:331-341` の `GuiOcrOptions::to_core` を、`OcrOptions` の全 5 フィールド（`engine` / `model` / `model_dir: None` / `min_score` / `dpi: crate::... または pdfukei::ocr::DEFAULT_OCR_DPI`）を明示列挙した構造体リテラルに変更し、`..OcrOptions::default()` を削除する。`GuiOcrOptions` の `no_split` / `force_ocr` / `sidecar` は従来どおり `OcrOptions` に含めない。値は現行と同一（`model_dir` は `None`、`dpi` は `DEFAULT_OCR_DPI`）
- [x] `gui/tests/option_boundary.test.mjs` に `CLEAN_OPTION_FIELDS` の `cliFlag` / `cliFalseFlag` と README オプション表の一致を検証するガードテストを追加する（`SPLIT_OPTION_FIELDS` の既存テスト `:169-183` と同様に各フィールドのフラグ文字列が README の表記に存在することを確認し、`protectFigures` は `cliFalseFlag: "--no-protect-figures"` を使う。全 clean フィールドが `cliFlag` か `cliFalseFlag` のいずれかを持つことも fail-closed で assert する）。README は `tests/guards/cli_help_parity.rs` により clap の実フラグと固定済みであることをコメントで明記する。既存値（`--clean` / `--auto-rotate` / `--adaptive-gutter` / `--margin-mode` / `--whiten` / `--whiten-strength` / `--darken-ink` / `--ink-strength` / `--enhance-text` / `--enhance-strength` / `--super-res` / `--no-protect-figures` / `--despeckle` / `--clean-mode` / `--clean-dpi` / `--dewarp` / `--dewarp-depth`）がすべて一致することを確認する
- [x] 既存 CLI 契約が不変: `Cli::to_split_options` が返す `SplitOptions.clean` の全フィールド値（既定値、`--clean` 短縮、各フラグ、ページ別上書き）はリファクタ前と同一。`src/cli.rs` の既存ユニットテストと `tests/guards/cli_help_parity.rs` を変更・削減しない
- [x] 既存 GUI 契約が不変: `GuiOcrOptions::to_core` の戻り値とエラー（`opts.validate().map_err(format_gui_error)`）はリファクタ前と同一。`gui/src-tauri/src/tests.rs` の既存 OCR テストを変更・削減しない
- [ ] 負の検証を実施して記録する（コミットには含めない）: (a) `CleanOptions` にダミーフィールドを一時追加 → `cargo check` が `apply_clean_settings` の E0063 で失敗、(b) `OcrOptions` にダミーフィールドを一時追加 → `cargo check` が `to_core` の E0063 で失敗、(c) `CLEAN_OPTION_FIELDS` の `cliFlag` を 1 件ダミー値へ変更 → option boundary ガードが FAIL、それぞれ復元後 PASS
- [x] ドキュメント更新判断を記録する: 分類 refactor でユーザー向け挙動・CLI オプション・README 表記に変更はないため README / CHANGELOG は更新不要（README は既存の表記のままガードが通ることを確認する）
- [x] `RUSTC_WRAPPER="" make ci` が全緑（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）。テスト件数の実施前後を記録し、既存テストの削減・緩和がないことを確認する

## テスト戦略

- 網羅保護（コンパイル時）: 負の検証 (a)(b) でダミーフィールド追加時の E0063 を実際に確認する。恒久テストは既存の CLI / GUI 変換テスト（`src/cli.rs` の `to_split_options` 系、`gui/src-tauri/src/tests.rs:1243-1299`）で値の同一性を担保し、必要なら `CleanOptions` 全フィールドが既定どおり写ることを 1 件の CLI テストで軽く確認する（既存 pin と重複しない範囲）
- ガード（JS）: `gui/tests/option_boundary.test.mjs` に clean 用の README 一致テストを追加。分割側と同じ書き方（`` `flag` `` または `` `flag < ``）に揃え、`cliFalseFlag` も対象にする。負の検証 (c) で RED→復元 PASS を確認
- 回帰: 既存 Rust テスト・JS テスト（`settings.test.mjs` の `cleanOptionsToCliArgs` 系を含む）・`tests/guards/cli_help_parity.rs` をすべてそのまま実行
- 最終ゲート: `RUSTC_WRAPPER="" make ci`（GUI Rust ソース変更を含むが gui/dist の挙動変更はないため、最終判断で必要なら `make e2e-app`）

## 実装アプローチ

1. `src/cli.rs` の `apply_clean_settings` を読み、現在の代入 22 件のうち `page_overrides` 以外の 21 フィールドと `CleanOptions` の全フィールド（`src/clean/mod.rs:251-276`）を突き合わせる。`opts.clean = CleanOptions { auto_rotate: self.auto_rotate, ..., page_overrides: BTreeMap::new() };` の形に置き換える（`parse_rotate_pages` の `?` は関数冒頭で先に評価してからリテラル内へ入れる）。必要なら `BTreeMap` の import 状況を確認する
2. `gui/src-tauri/src/dto.rs` の `GuiOcrOptions::to_core` を `let opts = OcrOptions { engine: self.engine.clone(), model: self.model.clone(), model_dir: None, min_score: self.min_score, dpi: DEFAULT_OCR_DPI };` の全フィールドリテラルへ置き換える（`DEFAULT_OCR_DPI` の既存 import を確認。`dto.rs` は `DEFAULT_ENGINE_ID` を import 済みなので同じ use に追加できる）
3. `gui/tests/option_boundary.test.mjs` に clean の cliFlag / cliFalseFlag と README の一致テストを追加する（既存 `readme` 読み込みはテスト内で行われているため、同等に読み込む）
4. 負の検証 (a)(b)(c) を実施し、結果を実装記録へ残す
5. `RUSTC_WRAPPER="" make ci` を実行し、テスト件数と結果を記録する

## 見積もり

- 1 SP（根拠: 2 箇所の構造体リテラル化＋JS guard テスト 1 件＋負の検証。設計判断なしで C1.0）

## 技術的考慮事項

- `CleanOptions` の `page_overrides` は `apply_clean_settings` では設定せず `register_clean_page_overrides` が `clean_override_mut` 経由で追記する設計。構造体リテラル化してもこの責務分担は変えず、`BTreeMap::new()` を初期値にする（`opts.clean` は `CleanOptions::default()` 由来なので従来も空マップ）
- `GuiOcrOptions::to_core` の `dpi` は `OcrOptions::default()` 経由で `DEFAULT_OCR_DPI` になっていた。明示列挙でも同じ定数を参照し、マジックナンバーを書かない（関連 PBI 20 の既定値 SSOT 方針と整合）
- `protectFigures` は `cliFlag` ではなく `cliFalseFlag` を持つ（`gui/dist/settings.js:69-75`）。ガードは両方を対象にしないとこのフィールドを検査から漏らす
- `CLEAN_OPTION_FIELDS` の `enabled` は `--clean` に対応し、CLI 側では `deskew` / `crop_border` / `unify_margins` の合成に展開される。`cropBorder` / `unifyMargins` は GUI の clean フィールドには無いので、ガード対象は `CLEAN_OPTION_FIELDS` のフラグのみとし、CLI 側の個別フラグ（`--crop-border` 等）は既存 `cli_help_parity` に任せる
- `OcrOptions` のフィールド追加は他箇所（`src/cli.rs:690-696` は既に全フィールドリテラル、テストの `..Default::default()` はテスト用で対象外）。本 PBI は `to_core` と `apply_clean_settings` の 2 箇所に限定する
- 関連 PBI 20 も `cli.rs` / `dto.rs` を触る予定だが、PBI 20 は本 PBI 12 に依存する実行順 13 のため、本 PBI の実装中に競合しない。`apply_clean_settings` と `to_core` の値は変えないこと

## 実装者向け注記

### 現状確認コマンド

```bash
sed -n '240,310p' src/clean/mod.rs
sed -n '600,700p' src/cli.rs
sed -n '300,345p' gui/src-tauri/src/dto.rs
sed -n '30,90p' gui/dist/settings.js
sed -n '165,190p' gui/tests/option_boundary.test.mjs
sed -n '1,70p' tests/guards/cli_help_parity.rs
```

確認済み（2026-12-31 実測）: `apply_clean_settings` は個別代入のみ、`to_core` は `..OcrOptions::default()`、`option_boundary.test.mjs` の README 照合は split のみ、`option_bounds_parity.rs` 冒頭コメントに `cliFlag` 対象外の明記あり。

### 落とし穴

- `apply_clean_settings` 内で `parse_rotate_pages(&self.rotate_pages)?` のエラーを先に返す順序を変えない（既存のエラー優先順位テストがある）
- `GuiOcrOptions::to_core` の `model_dir: None` は GUI が同梱/キャッシュモデルを使う契約（`gui/src-tauri/src/tests.rs:1258-1261`）。CLI 専用の `--ocr-model-dir` を GUI DTO に足さない
- JS ガードは `CLEAN_OPTION_FIELDS` を import 済みの `../dist/settings.js` から読む。`cliFalseFlag` のみのフィールドを `cliFlag` 参照で undefined にしないよう `field.cliFlag ?? field.cliFalseFlag` 等で扱う
- 負の検証で追加したダミーフィールドや編集は必ず戻し、差分に残さない
- GUI Rust ソース（`dto.rs`）を変更するが `gui/dist` の挙動変更はない。最終ゲートは `RUSTC_WRAPPER="" make ci`、必要に応じて `make e2e-app`

## Definition of Done

- [x] 全 BDD シナリオが自動テストまたは負の検証として確認されパスする
- [x] 受け入れ基準をすべて満たす
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑（必要に応じて `make e2e-app`）
- [x] ドキュメント更新判断済み（refactor でユーザー向け変更なし・README/CHANGELOG 更新不要と記録）
- [ ] コードレビュー完了（PR で実施）
- [x] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
