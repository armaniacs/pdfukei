# PBI: 置き換えた旧リソース配下の未参照オブジェクトも xref から除去する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 2 SP / type: `fix`

## ユーザーストーリー

保守担当として、`--redact-hidden` の出力 PDF に旧画像や旧リソース配下のオブジェクトが残らないようにしたい。なぜなら lopdf の `save` は未参照オブジェクトも書き出し、xref 抽出で読めるから。

## ビジネス価値

旧ページリソースから到達していたが新ページツリーから到達不能になった全オブジェクトを削除し、旧画像・SMask・入れ子 XObject 辞書の残留を防ぐ。

## BDD受け入れシナリオ

```gherkin
Given ページの `/Resources` が間接オブジェクトで、その配下に XObject 辞書と旧画像がある
  When `--redact-hidden` で左のみに分割する
  Then 出力 Document の objects に旧 Resources / 旧 XObject 辞書 / 旧画像が存在しない

Scenario: 新しい画像だけが残る
  Given 上記の PDF を左のみ・`--redact-hidden` で分割する
  Then 出力の画像ストリームは redact 済みの 1 つだけで、非表示側の色を含まない
```

## 受け入れ基準

- [x] `redact_pages` の開始時に trailer から到達可能なオブジェクト集合を記録する
- [x] 処理後に到達不能になった旧オブジェクト（旧 Resources / XObject 辞書 / 画像 / 内容ストリーム）を `doc.objects` から削除する
- [x] 他のページから参照される共有画像は到達可能なので保持される
- [x] 入れ子の旧リソース配下のオブジェクトを検証する回帰テストを追加する

## テスト戦略（t_wadaスタイル）

統合: 間接 Resources → 間接 XObject 辞書 → 画像の 3 段構成 PDF を redact し、旧 3 ID が `doc.objects` に残らないことを確認する。
既存: 単一画像・共有画像・SMask のテストを回帰として維持する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

2 SP

## 技術的考慮事項

`Document::save` は objects マップ全体を出力するため、`candidates` の列挙だけでは旧リソース配下を網羅できない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `redact_pages` で before/after の `reachable_objects` 差分を削除するようにした。

### 落とし穴

- 未参照オブジェクトは `pdfimages -list` に出ないので、テストは `doc.objects` 全体と保存バイトを確認する。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
