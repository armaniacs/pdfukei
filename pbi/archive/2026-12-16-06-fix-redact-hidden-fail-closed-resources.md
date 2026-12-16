# PBI: 非表示側除去で未対応の画像保持経路を成功扱いにしない

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 2 SP / type: `fix`

## ユーザーストーリー

PDF を配布する教員として、`--redact-hidden` が成功したときは非表示側の画像データが本当に残っていないと保証してほしい。なぜなら Pattern や ExtGState 経由で画像が残ったまま「成功」と表示されるのが最も危険だから。

## ビジネス価値

成功表示なのに非表示側の画像が xref に残る fail-open を閉じる。Pattern/ExtGState soft mask/複数の XObject リソースを持つページは理由つきエラーにする。

## BDD受け入れシナリオ

```gherkin
Given ページの `/Resources` に `/Pattern` があり内容は `scn` で描画される
  When `--redact-hidden` を付けて左のみに分割する
  Then 成功せず、pattern が未対応である理由つきエラーになる

Scenario: 未使用の画像 XObject があるページを拒否する
  Given ページが画像を 1 つ描画し、資源に使われていない画像 XObject も 1 つある
  When `--redact-hidden` を付けて左のみに分割する
  Then 成功せず、追加 XObject が未対応である理由つきエラーになる

Scenario: ExtGState の soft mask を拒否する
  Given ページの ExtGState に `/SMask` がある
  When `--redact-hidden` を付けて分割する
  Then 成功せず、soft mask が未対応である理由つきエラーになる
```

## 受け入れ基準

- [x] `draws.is_empty()` で無条件に成功せず、画像を含み得るリソース（Pattern/ExtGState soft mask/残りの XObject）を検査してエラーにする
- [x] 画像を 1 つ描画するページでも、対象以外の XObject リソースが残っていればエラーにする
- [x] エラーはページ番号と理由を含む `PdfukeiError::Redact` になる
- [x] 既存の単一画像ページの Flate/CCITT/JPEG テストは引き続き通る

## テスト戦略（t_wadaスタイル）

E2E: `--left-pages 1 --redact-hidden` で Pattern ページが失敗する。
統合: Pattern / ExtGState soft mask / 未使用画像 XObject の 3 ケースを `tests/redact_hidden.rs` で検証する。
単体: リソース辞書解決の分岐を既存テストで確認する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

2 SP

## 技術的考慮事項

`src/redact.rs` の `redact_page` / `parse_image_draws` / `resource_xobjects` を起点にする。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `ensure_no_pattern_or_soft_mask_resources` と `ensure_only_target_xobject` を追加し、`draws.is_empty()` は `/XObject` が空のときだけ許可する。

### 落とし穴

- Pattern は `scn` で描画され `Do` に現れない。ExtGState の soft mask は Form XObject に画像を入れられる。XObject リソースには描画されない画像も残り得る。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
