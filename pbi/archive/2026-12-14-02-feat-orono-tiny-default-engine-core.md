# PBI: orono-tiny を CLI とコアの既定かつ推奨エンジンにする

ステータス: 完了（PR #43）。

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## ユーザーストーリー

CLI で OCR を使うユーザーとして、エンジンを指定しなくても縦書き・横書き混在に向いた orono-tiny で処理したい。なぜなら、どのエンジンが自分の文書に向くのか事前に分からないから。

## ビジネス価値

- `--ocr` のみの実行で orono-tiny が使われる。
- `--help` と `--list-ocr-engines` で推奨が分かる。
- 測定方法: `--ocr` のみの実行で orono-tiny が使われること、明示指定と環境変数の優先順位が保たれること。

## BDD受け入れシナリオ

```gherkin
Scenario: CLI で --ocr だけを指定する
  Given --ocr-engine も環境変数 PDFUKEI_OCR_ENGINE も指定していない
  When  --ocr を付けて PDF を処理する
  Then  orono-tiny で OCR が実行される

Scenario: 明示指定は既定より優先される
  Given 環境変数 PDFUKEI_OCR_ENGINE が pp-ocrv6 である
  When  --ocr --ocr-engine orono-tiny を付けて処理する
  Then  引数が優先され orono-tiny が使われる

Scenario: 環境変数は既定より優先される
  Given 環境変数 PDFUKEI_OCR_ENGINE が pp-ocrv6 である
  When  --ocr を付けて処理する
  Then  pp-ocrv6 が使われる

Scenario: OCR を使わない実行は環境変数の影響を受けない
  Given 環境変数 PDFUKEI_OCR_ENGINE に古い値が残っている
  When  --ocr を付けずに処理する
  Then  OCR は実行されず、エンジンの検証エラーも出ない

Scenario: 推奨が表示される
  When  --list-ocr-engines を実行する
  Then  orono-tiny に推奨と表示され、既定が orono-tiny と分かる

Scenario: PP-OCRv6 用のモデルディレクトリが指定されたまま既定エンジンで実行する
  Given PDFUKEI_OCR_MODEL_DIR が PP-OCRv6 のレイアウトを指している
  When  --ocr のみで処理する
  Then  エラーになり、メッセージに --ocr-engine pp-ocrv6 の案内が含まれる
```

## 受け入れ基準

- [ ] `pp_ocrv6::ENGINE_ID` を切り出し、`pp_ocrv6.rs` が `DEFAULT_ENGINE_ID` に依存していない（ID の衝突を防ぐ）
- [ ] `DEFAULT_ENGINE_ID` が `orono-tiny` である
- [ ] `registry()` の先頭が orono-tiny である（既定と順序が連動し、GUI のドロップダウンの並びにも効く）
- [ ] 選択の優先順位は `--ocr-engine`、`PDFUKEI_OCR_ENGINE`、既定値の順（実装済みの `effective_ocr_engine` を維持）
- [ ] `PDFUKEI_OCR_ENGINE` は `--ocr` 指定時だけ読む挙動を維持している
- [ ] `--help` と `--list-ocr-engines` で orono-tiny が推奨と表示される
- [ ] モデルディレクトリ不一致のエラーに `--ocr-engine pp-ocrv6` の案内が含まれる
- [ ] README のオプション表、`docs/cli.html`、`docs/en/cli.html`、`docs/index.html`、`docs/en/index.html` が最新である（`tests/cli_help_parity.rs`、`tests/docs_site.rs`）
- [ ] CHANGELOG の Unreleased に `### Changed` を設け、既定エンジンの変更（無指定実行で orono-tiny になること）を明記している。旧記述「既定エンジンは引き続き `pp-ocrv6`」を削除している
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_ocr_engine.rs` に `--ocr` のみで orono-tiny が選ばれるテストを追加する（実モデルが無い環境ではスキップ）。
- 既存の次のテストは偽 ONNX（PP-OCRv6 用）を使うため、`--ocr-engine pp-ocrv6` を明示する。
  - `tests/e2e_ocr.rs`（5 箇所）、`tests/e2e_transparent_text.rs`、`tests/e2e_ai_metadata.rs`
- `tests/e2e_ocr_engine.rs` の `--list-ocr-engines` 完全一致と、`supported: small, medium` を期待するテストを新しい既定に合わせる。

### 統合テスト
- 優先順位（引数、環境変数、既定値）の組み合わせ。

### 単体テスト
- `src/ocr/engine.rs` の registry 順と既定 ID、`format_engine_list` の推奨表示。
- `src/cli.rs` の `effective_ocr_engine`、`to_ocr_options` の既定値。
- `src/ocr/mod.rs` の `OcrOptions::default()` を使うテスト群。

## 実装アプローチ

- Outside-In: `--ocr` のみで orono-tiny が選ばれる e2e の失敗から始める。
- `DEFAULT_ENGINE_ID` の書き換えより先に `pp_ocrv6::ENGINE_ID` を切り出す（先に書き換えると pp-ocrv6 の ID が orono-tiny になり衝突する）。
- 既定値を固定している既存テストを洗い出し、意図した変更として更新する。

## 見積もり

3 ポイント。

## 技術的考慮事項

- 依存関係: PBI 01（0.2.0 更新）が完了していること。
- 共有の `PDFUKEI_OCR_MODEL_DIR` はエンジン間で共有される。PP-OCRv6 のレイアウトを指したまま既定が変わると、`validate_explicit_or_env_dir` で orono-tiny のエラーになる。案内メッセージで吸収する。
- リリース: PBI 03、04 と同じリリースに入れる。既定だけ先に出すと GUI の初回 OCR にネットワークが必要になる。
- 非機能要件: 既存ユーザーの無指定実行はエンジンが変わるため、CHANGELOG で告知する。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] README、docs、CHANGELOG を更新済み
- [ ] `make ci` が通る
