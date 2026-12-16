# PBI: GUI のキュー・検査判定ロジックを DOM 非依存モジュールへ抽出し振る舞いテストを追加する

ステータス: READY

優先度: 順位2 / RICE 3.0（Reach 6 × Impact 1 × Conf 1.0 / Effort 2）
依存: なし

## ユーザーストーリー

保守担当として、GUI のページ上書き計算や検査一覧フィルタを DOM なしでテストしたい。なぜなら `gui/dist/app.js` に純粋な判定ロジックが同居し、テストの多くがソース文字列の正規表現一致に依存していて、リファクタリングで壊れやすいからです。

## ビジネス価値

- ページ上書き（split/keep/left/right/drop）の件数計算やフィルタリングを振る舞いとしてテストできる。
- DOM 配線の変更とロジック変更を分離し、`app.js` の変更時の回帰検出を強くする。

## BDD受け入れシナリオ

```gherkin
Scenario: ページ上書きによる件数を再計算する
  Given 自動判定が split のページに keep の上書きがある
  When  GUI の検査件数を再計算する
  Then  split/dropped/output の件数と各ページの action/shouldSplit が上書きを反映して更新される

Scenario: ページフィルタが種別ごとにページを絞り込む
  Given split / keep / dropped のページが混在する検査結果がある
  When  all 以外のフィルタを選ぶ
  Then  該当種別のページだけが返り、all では全ページが返る

Scenario: DOM なしで純粋ロジックをテストする
  Given Node テストが queue モジュールを import する
  When  各関数を直接呼び出す
  Then  DOM や window を必要とせず期待結果を返す
```

## 受け入れ基準

- [x] `gui/dist/queue.js`（または同等の DOM 非依存 ES module）に `recalcInspectionCounts`・`getEffectiveRtl`・`getFilteredPages`・`actionShortLabel` などの純粋ロジックを移す
- [x] `gui/dist/app.js` は移した関数を import して委譲し、DOM 配線と状態表示の責務に集中する
- [x] `gui/tests/queue.test.mjs` で振る舞いテスト（上書き反映・件数再計算・フィルタ・RTL判定）を追加する
- [x] `Makefile` の `check` に新しい Node テストを追加し、既存の GUI 配線テストが引き続き通る
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の GUI バックエンドテストと Node 構文チェック・契約テストを回帰として実行する。

### 統合テスト
- `app.js` が新モジュールを import していることを `node --check` と既存契約テストで確認する。

### 単体テスト
- `queue.test.mjs` で上書きなし/あり、drop/left/right/split、フィルタ、RTL判定を直接テストする。

## 実装アプローチ

- 先に新モジュールの振る舞いテストを書き、RED を確認してから抽出する。
- `app.js` のイベントハンドラや DOM 生成の挙動は変えない。
- Red-Green-Refactor。

## 見積もり

2 SP

## 技術的考慮事項

- ゼロビルド ES module を維持する（`tests/architecture_guard.rs` の不変条件）。
- 既存の `settings.js` / `ai_metadata.js` / `report.js` と同じ import/export スタイルにする。
- `recalcInspectionCounts` の action 別出力ページ数規則（split=2, left/right=1, drop=0, その他=1）をテストで固定する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "function recalcInspectionCounts\\|function getEffectiveRtl\\|function getFilteredPages\\|function actionShortLabel" gui/dist/app.js
grep -rn "readFileSync.*app.js" gui/tests/
```

### 実装手順

1. `gui/tests/queue.test.mjs` に振る舞いテストを追加して失敗を確認する。
2. `gui/dist/queue.js` に純粋関数を移す。
3. `app.js` を新モジュール利用に変更する。
4. `Makefile` と必要なら `scripts/e2e-gui.sh` の Node テスト一覧を同期する。
5. `node --test` と `make ci` を実行する。

### 落とし穴

- `app.js` の初期化時に DOM 要素参照が null になる環境（テストの import）を作らないよう、新モジュールには DOM 参照を持ち込まない。
- 既存の契約テストは文字列一致を含むため、関数名・HTML id・属性名を不用意に変えない。
- `getEffectiveRtl` の `directionMode` と `inspection.directionReason` の優先順位を保存する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準の全項目を満たす
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [ ] コードレビュー完了
