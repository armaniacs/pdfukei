# PBI: 配置行列・fail-closed・旧オブジェクト残留の回帰テストを追加する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 1 SP / type: `test`

## ユーザーストーリー

保守担当として、今後の変更で赤化の配置ずれや残留が再発しないようにテストで固定したい。なぜなら今回のレビューで見つかった漏れは画像データの検証だけでは検出できなかったから。

## ビジネス価値

右のみ・回転ページの配置行列、Pattern/SoftMask/追加 XObject の拒否、旧入れ子リソース削除、JPEG 寸法不一致、COM 除去、CCITT Params のテストを追加する。

## BDD受け入れシナリオ

```gherkin
Given 右のみで赤化した PDF
  When 出力コンテンツの画像配置行列を計算する
  Then 画像は可視領域（右半分）に元の位置どおり配置される

Scenario: 回転ページの配置を検証する
  Given `/Rotate 90` のページを左のみで赤化する
  When 出力の画像配置を計算する
  Then 画像は回転後の可視領域に対応するユーザー空間の範囲に配置される

Scenario: 失敗すべきリソースを検証する
  Given Pattern / ExtGState soft mask / 追加 XObject を含む PDF
  When `--redact-hidden` を実行する
  Then それぞれ理由つきエラーになる
```

## 受け入れ基準

- [x] 右のみと `/Rotate 90` の配置行列を計算して検証するテストを追加する
- [x] Pattern / ExtGState / 追加 XObject のエラーテストを追加する
- [x] 間接 Resources → 間接 XObject 辞書 → 画像の旧オブジェクト削除テストを追加する
- [x] JPEG 寸法不一致・COM 除去・CCITT DecodeParms のテストを追加する
- [x] テスト用フィクスチャの生成手順を README に記録する

## テスト戦略（t_wadaスタイル）

統合: `tests/redact_hidden.rs` に 19 件のテストを維持・追加する。
単体: redact の深さガードテストを追加する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

1 SP

## 技術的考慮事項

既存のテストヘルパー（`build_pdf`、`image_streams`、`build_ccitt_image` 等）を再利用する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: 配置行列ヘルパー `draw_bbox_in_user_space` と各回帰テストを追加した。`tests/fixtures/README.md` に再生成手順を記載した。

### 落とし穴

- 配置行列の検証は PDF の `cm` 合成順序（`compose(outer, inner)`）をテスト側でも同じ規則で計算する。画像データだけの検証では配置バグを見逃す。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
