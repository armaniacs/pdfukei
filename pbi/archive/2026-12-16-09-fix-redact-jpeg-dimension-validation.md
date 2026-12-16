# PBI: JPEG の SOF 寸法と PDF 画像辞書の Width/Height の不一致を拒否する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 1 SP / type: `fix`

## ユーザーストーリー

保守担当として、壊れた PDF で可視領域の対応がずれたまま赤化処理を成功させたくない。なぜなら除去すべき領域の計算が辞書寸法と JPEG 実寸法で食い違うと残留・誤切りの原因になるから。

## ビジネス価値

JPEG の SOF 幅・高さと `/Width` `/Height` が一致しない場合はエラーにし、一致する場合だけ係数操作する。

## BDD受け入れシナリオ

```gherkin
Given SOF が 100x40 の JPEG を `/Width 101` として埋め込んだ PDF
  When `--redact-hidden` で分割する
  Then 寸法不一致の理由つきエラーになる

Scenario: 一致する JPEG は従来どおり処理する
  Given SOF と辞書寸法が一致する JPEG 画像 PDF
  When `--redact-hidden` で分割する
  Then これまでどおり非表示ブロックが除去される
```

## 受け入れ基準

- [x] `redact_jpeg_stream` で JPEG SOF 寸法と PDF 画像辞書の Width/Height を比較する
- [x] 不一致時は `PdfukeiError::Redact` を返す
- [x] 不一致の回帰テストを追加する

## テスト戦略（t_wadaスタイル）

統合: `redact_hidden.rs` で Width を 1 だけ変えた JPEG PDF が失敗することを確認する。
既存: gray/4:2:0 JPEG の除去テストを維持する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

1 SP

## 技術的考慮事項

JPEG の寸法は `parse_jpeg_meta` で取得済み。PDF 辞書の寸法は `dict_usize` で検証できる。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `redact_jpeg_stream` に一致検証を追加した。

### 落とし穴

- JPEG の寸法は SOF が正本。PDF 辞書の `/Width` `/Height` は画像の配置・サンプル解釈に使われるため、不一致 PDF は拒否する。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
