# PBI: クリーンオプションの GUI 結線（el 束縛・イベント配線）を `CLEAN_OPTION_FIELDS` から生成する

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
clean オプションを 1 個追加する GUI 開発者として、el 束縛とイベント配線を schema の domId から自動生成で受けたい、なぜなら schema が domId を知っているのに、現在は schema エントリ＋el 束縛＋イベント配線（3 機構のいずれかを選んで修正）＋index.html の 4 箇所同時変更が必要だから

## 優先度
- 台帳: PBI 13（RICE 0.53: R2 I1 C0.8 E3 / 出所: 拡張性レビュー テーマ3）
- 依存関係: なし（バッチ B4・担当ファイル gui/dist/app.js はバッチ内で排他）
- 分類: refactor（byte-identical）

## 背景（レビュー確定事項・2026-12-29 実測）
- `CLEAN_OPTION_FIELDS` は 1 フィールドごとに `domId` まで保持する SSOT（`gui/dist/settings.js:30-84`）だが、DOM 結線は schema 外で並列管理されている
- `gui/dist/app.js:199-221` — `optClean*` の `document.getElementById` 手束縛 **20 個**（app.js 全体の getElementById は 178 箇所）
- `gui/dist/app.js:863-877` — change イベント登録対象 12 個を手書き配列で列挙（`onCleanOptionChange` への登録）
- 同じイベント配線が **3 機構に分化**: 強度スライダ 3 つは `bindCleanRangeSlider` のループ（`gui/dist/app.js:889-893`・`field.kind === "number" && field.outputId` 条件で schema 駆動・実装は `app.js:837`）、`cleanDpi` は個別登録（`app.js:895`）、残り 12 個は上記手書き配列
- 結果、clean オプション 1 個の追加が「schema エントリ＋el 束縛＋イベント配線（3 機構のいずれかを選んで修正）＋index.html」の **4 箇所同時変更**になる。schema が domId を知っているのに、追加者が 3 箇所を人手で同期する構造
- `optCleanSpeculativeBackground`（GUI 独自設定・スキーマ外・`app.js:879-885` 付近で手束縛＋個別ハンドラ）は `CLEAN_OPTION_FIELDS` に含まない（2026-12-26-03 で GUI 設定 `guiPreferences` へ分離済み）
- 本 PBI は `gui/dist/app.js` のワークフロー別モジュール抽出（保留テーマ・2026-12-26b 台帳相当）とは**別物**で、app.js の分割には触れない。オプション結線の SSOT 化のみを対象にする

## ビジネス価値
- clean オプション 1 個の追加コストが「schema 1 行＋index.html」の 2 箇所に減る（測定方法: 新規 clean オプション追加手順で触る app.js 内の箇所数が 3 機構分 → 0 になること）
- schema 登録済みなのに el 束縛・イベント配線を忘れる乖離が構造的に起きなくなる（測定方法: schema 登録のみで change イベントが発火することの unit テスト）
- スライダの output 表示（`bindCleanRangeSlider`）も outputId を持つフィールドで駆動しているため統合可能で、イベント配線の経路が 3 → 1 に単純化される（測定方法: change 配線コードの実装経路が 1 つに収まること）

## BDD受け入れシナリオ

```gherkin
Scenario: schema 登録のみで clean オプションの el 束縛と change 配線が成立する
  Given CLEAN_OPTION_FIELDS に新しい boolean フィールドと対応する DOM 要素（index.html）がある
  When 結線生成コードが実行される
  Then schema の domId から el 束縛と change ハンドラ登録が行われる
  And 対象要素・イベント種別・ハンドラは現状の 3 機構と同一である

Scenario: 既存 20 個の optClean* 束縛と change 登録の挙動が不変である
  Given 現行の束縛・配線一覧（対象 ID・イベント種別・ハンドラ）を pin したテストがある
  When 結線を schema 生成へ移行する
  Then すべての要素で束縛・イベント種別・ハンドラが同一であり、pin テストが無変更で通る

Scenario: GUI 独自設定の speculativeBackground は手束縛のまま残る
  Given optCleanSpeculativeBackground は CLEAN_OPTION_FIELDS 外の GUI 独自設定である
  When 結線生成への移行を行う
  Then この要素の束縛と change ハンドラは現行の手束縛から変更されない
```

## 受け入れ基準
- [ ] `el` の clean 系束縛（`gui/dist/app.js:199-221` の `optClean*` 20 個）を `CLEAN_OPTION_FIELDS` の `domId` から生成する（`getElementById(field.domId)` → ハンドラ登録）
- [ ] change イベント登録（`app.js:863-877` の手書き配列 12 個）を schema 生成に置き換える
- [ ] `bindCleanRangeSlider` ループ（`app.js:889-893`・outputId 駆動）と `cleanDpi` の個別登録（`app.js:895`）を同一の生成経路へ統合する
- [ ] `optCleanSpeculativeBackground`（GUI 独自設定・スキーマ外）は手束縛のまま残す
- [ ] 対象要素・イベント種別・ハンドラが現状と同一であることを pin テストで検証する
- [ ] clean オプション追加の変更箇所が「schema 1 行＋index.html」の 2 箇所になることを、新規オプション追加の手順実施で確認する
- [ ] byte-identical を維持する: DOM ID/class・設定 JSON キー・IPC 名を変えない
- [ ] `gui/dist/app.js` のワークフロー別モジュール分割（保留テーマ）には触れず、app.js 1 ファイル内の変更に留める

## テスト戦略
- **先に pin**: 現行の束縛・イベント配線一覧（対象 ID・イベント種別・ハンドラ）を検査する JS unit テストを `gui/tests/` に配置して Green の状態から始める（app.js の ESM エクスポートが限られる場合は DOM 生成を伴うテストの既存方式に倣う・`gui/tests/sidebar_ux.test.mjs` が CLEAN_OPTION_FIELDS 駆動を pin しているので方針を踏襲）。schema 生成化後に同一テストが無変更で通ることで byte-identical を検証する
- **単体**: schema 登録のみで el 束縛と change イベントが成立することの unit テスト（domId ↔ index.html の要素存在を含む）
- **負の検証**: schema から domId を外す／index.html 側の id を変えると pin テストが落ちることの確認
- **byte-identical の検証**: 上記 pin ＋ `RUSTC_WRAPPER="" make ci` 全緑 ＋ `make e2e-app` 全緑（gui/dist/app.js を変更するため）

## 見積もり
- 3 SP（3 機構の統合・pin テストの新設・挙動不変の等価確認。RICE の C 0.8 は生成化時の細部挙動（スライダ output 表示の統合範囲）に設計判断が残るため）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist を変更するため）
- [ ] ドキュメント更新済み（ユーザー向け変更があれば README.md・CHANGELOG.md を確認。byte-identical のため原則不要だが、確認した上で判断を記録する）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
