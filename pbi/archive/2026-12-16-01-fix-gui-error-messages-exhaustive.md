# PBI: GUI のエラー表示を全バリアント網羅・日本語化する

優先度: 順位1 / RICE 5.0（Reach 5 × Impact 1 × Conf 1.0 / Effort 1）
依存: なし

## ユーザーストーリー

日本語の GUI を使う利用者として、失敗時に表示されるエラーをすべて日本語で理解したい。なぜなら英語のままの内部エラーが出ると、何を直せばよいか分からず操作を諦めるからだ。

## 背景

- `gui/src-tauri/src/main.rs:286` の `format_gui_error` は 24 バリアントのうち 14 しか明示処理せず、`other => other.to_string()` で 10 バリアント（`UnknownOcrEngine` / `UnsupportedOcrModel` / `ConflictingPageOverride` / `Io` / `PdfParse` / `PdfSave` / `PdfStructure` / `DuplicateInput` / `PageOutOfRange` / `VisualRender`）を英語のまま返す。単体型（`EmptyPdf` / `AllPagesDropped` / `MultipleInputsWithSingleOutput` / `ApplyRenameWithoutSuggest`）も未網羅。
- `pbi/archive/2026-12-09-04-investigate-error-boundary-policy.md` の裁定で「後続 PBI で日本語化を完成させる」とされていた残り。
- ワイルドカードがあるため、新しい `PdfukeiError` バリアントを足してもコンパイル時に表示漏れを検出できない。

## BDD 受け入れシナリオ

```gherkin
Scenario: I/O 失敗を日本語で表示する
  Given 読めないパスの PDF を処理する
  When  GUI がエラーを受け取る
  Then  エラーメッセージは日本語で、対象パスと原因を含む

Scenario: 未対応 OCR モデルを日本語で表示する
  Given 選択中エンジンが対応しないモデルを指定する
  When  GUI がエラーを受け取る
  Then  エンジン名・バリアント名・対応バリアントが日本語の文で表示される

Scenario: 新しいバリアントの追加を強制検出する
  Given PdfukeiError に新しいバリアントを追加する
  When  ビルドする
  Then  format_gui_error の網羅チェックによりコンパイルエラーになる
```

## 受け入れ基準

- [x] `format_gui_error` からワイルドカードをなくし、全 `PdfukeiError` バリアントを網羅的にマッチする
- [x] 未翻訳だった全バリアントに日本語メッセージを用意し、CLI 用語（`--force` 等の内部オプション名）を GUI 向け文言に置き換える
- [x] 全バリアントの表示を固定する単体テストがあり、日本語であることと主要な情報（パス・ページ番号・エンジン名など）を含むことを確認する
- [x] 既存の `gui_error_maps_overwrite_guard_to_japanese_without_cli_terms` と `gui_ai_error_messages_stay_japanese_without_cli_terms` が引き続き通る
- [x] `make ci` が通る

## テスト戦略

- 単体テスト: 全バリアントを構築して `format_gui_error` の結果を表で固定する。英語の `Display` 文字列にフォールバックしていないことを確認する。

## 見積もり

1 SP

## 技術的考慮事項

- `PdfukeiError` は同じワークスペースの `src/error.rs` にあるため網羅マッチ可能。将来バリアントが増えたらコンパイルエラーで気づける。
- `OutputExists` / `OutputSameAsInput` の既存文言はテストで固定されているため変えない。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準の全項目を満たす
- [x] コードレビュー完了
- [x] `make ci` が通る
