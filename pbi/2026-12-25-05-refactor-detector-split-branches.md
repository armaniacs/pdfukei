# PBI: detector の白紙判定・LR/TB 分割判定の重複ブランチを純粋関数へ抽出する

> ステータス: **READY**（大局的コード改善ラウンド 2026-12-25・実行順 3 / RICE 3.33）

## 優先度
- 順位: 3 / 5（テーマ5: detector の LR/TB 分割・白紙判定分岐の重複）
- RICE スコア: 3.33（Reach=7 / Impact=1 / Confidence=0.95 / Effort=2.0）
- 根拠: `analyze_single_page` 内で空白判定が左右2回、見開き判定（転置・適応ノド・半面白紙補正）が左右・上下でほぼ同じコードとして重複している。判定仕様変更時の片側修正リスクを取り除く。
- 依存: なし

## ユーザーストーリー
保守担当者として、ページ判定の白紙・見開き解析を軸（LR/TB）に依存しない共通関数へ集約したい。なぜなら白紙削除や適応ノドの条件変更が片側だけに入り、見開き判定が軸によって食い違う退行を防ぎたいから。

## ビジネス価値
- 左右・上下の分割判定と白紙判定の変更点が1箇所になる。
- 適応ノド・白紙補正・向き投票の組み合わせを LR/TB パリティテストで固定でき、退行検出がしやすい。
- 外部挙動（分割判定・理由コード・ログ・向き投票）は不変のまま保守性を上げる。

## BDD受け入れシナリオ

```gherkin
Scenario: 左右と上下の分割判定が同じ解析規則を使う
  Given ページが横方向または縦方向の見開き候補である
  When  白紙補正・適応ノドが有効な設定で解析する
  Then  左右・上下のどちらも同じ空白半面・分割位置・判定理由の規則で判定される
  And   既存の分割判定結果・split_frac・向き投票は変わらない

Scenario: 白紙ページ判定が分割候補外の2経路で同じ結果を返す
  Given ページが単ページ扱い（no_split）またはアスペクト比未満である
  When  drop_blank_pages が有効でページが白紙または非白紙である
  Then  どちらの経路でも白紙なら同じ BlankPage 理由で削除判定になる
  And  描画失敗時は各経路の既存 KeepReason で単ページ維持される
```

## 受け入れ基準
- [ ] 白紙判定の重複2ブロックを共通ヘルパーへ抽出し、`no_split` 経路とアスペクト比未満経路で共用する。描画失敗・非白紙時の `KeepReason` は既存どおり維持する。
- [ ] 見開き領域解析（転置・gutter 解析・`find_adaptive_gutter_split`・半面 blankness・`refine_wide_page_decision` 呼び出し）の LR/TB 重複を共通ヘルパーへ抽出し、`split_frac`・blank フラグ・判定理由を同一規則で計算する。
- [ ] `analyze_single_page` の外部挙動（`PageDetection` の全フィールド、向き投票、レンダリング回数・キャッシュ利用）を維持する。
- [ ] 既存の detector 単体・統合テストに加え、LR/TB パリティと白紙/非白紙・描画失敗の単体テストを追加する。
- [ ] `tests/guards/load_analyze_parity.rs` ほか関連ガードを含む `RUSTC_WRAPPER="" make ci` が green である。

## テスト戦略（t_wadaスタイル）
- **Red**: 抽出前の現行判定を固定するパリティテストと、共通ヘルパーの期待値テストを先に追加する。
- **Green**: 純粋ヘルパーを抽出して `analyze_single_page` を置き換える。
- **Refactor**: 名前とドキュメントコメントを整え、重複を除去する。

## 見積もり
2 ストーリーポイント

## 実装者向け注記
- 対象は `src/detector/mod.rs:912-1130`（`analyze_single_page`）。
- 白紙判定の重複: `src/detector/mod.rs:932-951` と `1000-1019`。
- 見開き判定の重複: `src/detector/mod.rs:961-996`（TB）と `1025-1052`（LR）。
- `render_ctx.render_grayscale` のエラー文字列・`KeepReason::RenderError` の扱い、`whole_page_blank`・各 half blank フラグ・`split_frac` の更新条件を変えないこと。
- `refine_wide_page_decision` の引数・戻り値は既存のまま利用する。

## Definition of Done
- [ ] 全 BDD シナリオが自動テスト（単体/統合）でパスする
- [ ] 白紙判定・LR/TB 見開き判定の重複が共通ヘルパーへ集約されている
- [ ] `RUSTC_WRAPPER="" make ci` が全緑である
- [ ] コードレビューが完了している
