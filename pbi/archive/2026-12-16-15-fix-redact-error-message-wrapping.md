# PBI: redact 内部エラーの二重ラップを解消する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 0.5 SP / type: `fix`

## ユーザーストーリー

保守担当として、`--redact-hidden` のエラーメッセージを一貫した読みやすい形式にしたい。なぜなら内部エラーを `PdfukeiError` のまま包むと「Cannot remove hidden-side image data: Cannot remove hidden-side image data: ...」と二重になるから。

## ビジネス価値

`PdfukeiError::Redact` の内部メッセージを剥がしてからページ文脈に付加する。

## BDD受け入れシナリオ

```gherkin
Given 未対応フィルタの画像を含む PDF
  When `--redact-hidden` で分割する
  Then エラー文字列に `Cannot remove hidden-side image data` が 1 回だけ現れ、ページとフィルタ名を含む

Scenario: 既存のエラー分類を維持する
  Given 未対応の入力 PDF
  When redact が失敗する
  Then 呼び出し側には `PdfukeiError::Redact` が返る
```

## 受け入れ基準

- [x] `redact_message` ヘルパーで `Redact` の内部文字列を取り出す
- [x] `image_kind` / `image_spec` / JPEG メタ解析 / SMask 解析のエラー包みに使用する
- [x] 二重ラップがないことを既存エラーテストで固定する

## テスト戦略（t_wadaスタイル）

統合: `unsupported_images_and_pages_fail_with_page_reason` で `Cannot remove hidden-side image data` の出現回数が 1 であることを確認する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

0.5 SP

## 技術的考慮事項

エラー生成箇所は `err(page_number, ...)` に集約されている。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `redact_message` を追加し、該当する `.map_err` を置き換えた。

### 落とし穴

- `format!("{e}")` と `e.to_string()` のどちらでも Display が付加されるため、内部メッセージ抽出用ヘルパーを通す。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
