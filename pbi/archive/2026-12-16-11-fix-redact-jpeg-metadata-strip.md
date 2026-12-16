# PBI: JPEG の APPn/COM メタデータセグメントを除去する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 1 SP / type: `fix`

## ユーザーストーリー

秘密文書を配布する利用者として、JPEG に埋め込まれたサムネイルやメタデータから元画像が漏れないようにしたい。なぜなら `dct-io` は再エンコード時に非エントロピーセグメントをそのまま保持するから。

## ビジネス価値

再エンコード後の JPEG から APP0-APP15 と COM セグメントを除去し、画像本体の係数と再構築に必要なテーブルだけを残す。

## BDD受け入れシナリオ

```gherkin
Given COM セグメントに識別文字列を含む JPEG 画像の PDF
  When `--redact-hidden` で分割する
  Then 出力 JPEG にその識別文字列は含まれない

Scenario: メタデータ除去後も画像として読める
  Given 上記の PDF を redact する
  When 出力ストリームを JPEG として解析する
  Then 係数読み出しに成功し、非表示ブロックは除去されている
```

## 受け入れ基準

- [x] 再エンコード結果から APP0-APP15 と COM セグメントを除去する
- [x] 除去後も `dct-io` で係数読み出しできる
- [x] メタデータ文字列を含まないことを回帰テストで固定する

## テスト戦略（t_wadaスタイル）

統合: COM セグメントを挿入した gray JPEG PDF を redact し、文字列非存在・係数一致・可視ブロック不変を検証する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

1 SP

## 技術的考慮事項

APPn/COM は画像の表示に不要。ICC プロファイル等の色情報も削除されるため、利用者には仕様として明記する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `strip_jpeg_metadata_segments` を追加し、`redact_jpeg_stream` の出力に適用した。

### 落とし穴

- SOS 以降のエントロピー区間を壊さないようマーカー走査は SOS で打ち切る。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
