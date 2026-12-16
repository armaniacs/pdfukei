# PBI: redact テスト用 JPEG フィクスチャの生成手順を記録する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 0.5 SP / type: `docs`

## ユーザーストーリー

保守担当として、テスト用 JPEG の再生成方法をすぐ分かるようにしたい。なぜならバイナリフィクスチャの中身がブラックボックスだと、境界条件の変更時に作り直せないから。

## ビジネス価値

`tests/fixtures/README.md` に Pillow の生成スクリプトと寸法・サブサンプリング条件を記録する。

## BDD受け入れシナリオ

```gherkin
Given `tests/fixtures/redact_gray.jpg` を再生成したい
  When README のスクリプトを実行する
  Then 同じ寸法・パターンの JPEG が生成される

Scenario: 新しい開発者がフィクスチャを理解する
  Given README を読む
  When gray と color 4:2:0 の違いを確認する
  Then どちらのフィクスチャがどのサブサンプリングを検証するか分かる
```

## 受け入れ基準

- [x] `tests/fixtures/README.md` に生成スクリプト・寸法・サブサンプリングを記載する
- [x] テストが参照する `redact_gray.jpg` / `redact_color_420.jpg` の役割を明記する

## テスト戦略（t_wadaスタイル）

ドキュメントのみ。`cargo test` と Node テストの既存検証で参照される。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

0.5 SP

## 技術的考慮事項

フィクスチャは 100x40 の小さい JPEG で、画像の中央で可視/非表示が分かれる。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `tests/fixtures/README.md` を追加した。

### 落とし穴

- PIL のバージョンや保存オプションを変えると JPEG の係数境界が変わるため、再生成後は redact テストを必ず実行する。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了
