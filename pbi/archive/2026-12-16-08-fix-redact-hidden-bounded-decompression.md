# PBI: redact 処理のストリーム展開に上限を設ける

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 1 SP / type: `fix`

## ユーザーストーリー

保守担当として、細工された PDF を処理してもメモリを使い切らないようにしたい。なぜなら `--redact-hidden` は入力 PDF のコンテンツと画像ストリームを必ず展開するから。

## ビジネス価値

ページ内容と画像ストリームのデコードに上限（512 MiB）を設け、超過時は理由つきエラーにする。

## BDD受け入れシナリオ

```gherkin
Given 上限を超える展開結果になる圧縮画像ストリーム
  When `--redact-hidden` で分割する
  Then メモリを無制限に確保せず、上限超過のエラーを返す

Scenario: 通常の画像は従来どおり処理する
  Given 通常サイズの Flate 画像 PDF
  When `--redact-hidden` で分割する
  Then 既存の除去結果とテストが変わらず成功する
```

## 受け入れ基準

- [x] ページ内容と画像の展開に `decompressed_content_with_limit` 相当の上限を付ける
- [x] 上限超過時は `PdfukeiError::Redact` にページ番号と上限を含める
- [x] 既存の redact テストがすべて通る

## テスト戦略（t_wadaスタイル）

単体: `collect_refs` と併せて境界処理を確認する。
統合: 既存の Flate/CCITT/JPEG テスト一式を回帰として実行する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

1 SP

## 技術的考慮事項

`lopdf::Stream::decompressed_content_with_limit` は展開量を制限できる。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `MAX_DECOMPRESSED_BYTES = 512 MiB` を導入し、ページ内容と画像の展開を置き換えた。

### 落とし穴

- 上限が大きすぎても小さすぎても実運用に影響する。A3 600dpi の画像展開を目安にし、上限超過は安全側のエラーにする。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
