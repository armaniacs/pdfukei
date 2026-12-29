# PBI: クリーンオプションの GUI 結線（el 束縛・イベント配線）を `CLEAN_OPTION_FIELDS` から生成する

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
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
- [x] `el` の clean 系束縛（`gui/dist/app.js:199-221` の `optClean*` 20 個）を `CLEAN_OPTION_FIELDS` の `domId` から生成する（`getElementById(field.domId)` → ハンドラ登録） → el 束縛 24 エントリを廃止（schema domId 17 + outputId 4 + rowId 3・全エントリが page_controls.js/app.js の他箇所から未参照であることを実測確認）→ `registerCleanOptionEvents` の schema ループで結線時生成（gui/dist/app.js +15/−47・コミット `f2a0f87`）
- [x] change イベント登録（`app.js:863-877` の手書き配列 12 個）を schema 生成に置き換える → change イベント登録 13 件（手書き配列 12 + cleanDpi 個別 1）を schema ループの else 分岐（`getElementById(field.domId)?.addEventListener("change", onCleanOptionChange)`・共有クロージャ）に統合
- [x] `bindCleanRangeSlider` ループ（`app.js:889-893`・outputId 駆動）と `cleanDpi` の個別登録（`app.js:895`）を同一の生成経路へ統合する → スライダ 4 フィールド（whitenStrength/inkStrength/enhanceStrength/dewarpDepth）を同一ループに統合（`bindCleanRangeSlider` 関数本体は 1 文字も変更せず・sidebar_ux の正規表現 pin も満たす）。change 配線の実装経路を schema ループ 1 つに集約
- [x] `optCleanSpeculativeBackground`（GUI 独自設定・スキーマ外）は手束縛のまま残す → 手束縛維持（独自ハンドラ・pin テストで確認）。併せて手束縛維持: btnProvisionSuperRes/btnResetClean（click・スキーマ外）・optCleanPageDisable/optCleanPageMode（page_controls.js 管轄）
- [x] 対象要素・イベント種別・ハンドラが現状と同一であることを pin テストで検証する → `gui/tests/clean_binding.test.mjs` 新規 8 件（app.js から registerCleanOptionEvents + bindCleanRangeSlider を brace カウントで抽出し mock DOM で実行する行動 pin）。pin 先行: リファクタ前に現行手書き結線へ parity 7 件が Green であることを確認してから着手
- [x] clean オプション追加の変更箇所が「schema 1 行＋index.html」の 2 箇所になることを、新規オプション追加の手順実施で確認する → pin テスト「schema 1 行追加のみで結線成立」（拡張 schema で新規 boolean フィールドが自動配線される受入テスト）で確認（app.js 内の追加箇所 0）
- [x] byte-identical を維持する: DOM ID/class・設定 JSON キー・IPC 名を変えない → byte-identical: DOM ID/class・イベント名・設定 JSON キー・IPC 名不変（pin テスト + make ci 全緑で確認）
- [x] `gui/dist/app.js` のワークフロー別モジュール分割（保留テーマ）には触れず、app.js 1 ファイル内の変更に留める → app.js 1 ファイル内の変更のみ（モジュール分割は保留テーマとして未接触）

## テスト戦略
- **先に pin**: 現行の束縛・イベント配線一覧（対象 ID・イベント種別・ハンドラ）を検査する JS unit テストを `gui/tests/` に配置して Green の状態から始める（app.js の ESM エクスポートが限られる場合は DOM 生成を伴うテストの既存方式に倣う・`gui/tests/sidebar_ux.test.mjs` が CLEAN_OPTION_FIELDS 駆動を pin しているので方針を踏襲）。schema 生成化後に同一テストが無変更で通ることで byte-identical を検証する
- **単体**: schema 登録のみで el 束縛と change イベントが成立することの unit テスト（domId ↔ index.html の要素存在を含む）
- **負の検証**: schema から domId を外す／index.html 側の id を変えると pin テストが落ちることの確認
- **byte-identical の検証**: 上記 pin ＋ `RUSTC_WRAPPER="" make ci` 全緑 ＋ `make e2e-app` 全緑（gui/dist/app.js を変更するため）

## 見積もり
- 3 SP（3 機構の統合・pin テストの新設・挙動不変の等価確認。RICE の C 0.8 は生成化時の細部挙動（スライダ output 表示の統合範囲）に設計判断が残るため）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（schema 登録のみで結線成立）= clean_binding.test.mjs の schema 1 行追加受入テスト。シナリオ 2（既存束縛・change 登録の挙動不変）= parity pin（binding セット ≡ schema domId の 1:1・イベント種別 pin・共有 change ハンドラの効果順序 pin・スライダ input 駆動・schema↔index.html 存在）。シナリオ 3（speculativeBackground 手束縛維持）= 独自ハンドラ pin
- [x] 受け入れ基準をすべて満たす（上記受け入れ基準の evidence 参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 新規 clean_binding.test.mjs 8 件を追加・既存テストの削除・緩和なし。sidebar_ux.test.mjs の旧手束縛 pin 4 箇所は schema 駆動 pin へ更新（アサーション維持・強化・同コミットに含む）。ラウンド全体では 969 → 1,001（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist を変更するため） → ci 1,001/1,001 passed・EXIT=0（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み）・e2e-app GUI E2E passed・EXIT=0（2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更があれば README.md・CHANGELOG.md を確認。byte-identical のため原則不要だが、確認した上で判断を記録する） → ユーザー向け変更なし（byte-identical: DOM ID/class・設定 JSON キー・IPC 名不変）のため README.md・CHANGELOG.md への記載不要と判断
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- **コミット**: `f2a0f87`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- **実装（gui/dist/app.js +15/−47）**: el 束縛 24 エントリ廃止（schema domId 17 + outputId 4 + rowId 3・全エントリが page_controls.js/app.js の他箇所から未参照であることを実測確認）→ `registerCleanOptionEvents` の schema ループで結線時生成。change イベント登録 13 件（手書き配列 12 + cleanDpi 個別 1）→ schema ループの else 分岐（`getElementById(field.domId)?.addEventListener("change", onCleanOptionChange)`・共有クロージャ）に統合。スライダ 4 フィールド（whitenStrength/inkStrength/enhanceStrength/dewarpDepth）を同一ループに統合（`bindCleanRangeSlider` 関数本体は 1 文字も変更せず・sidebar_ux の正規表現 pin も満たす）。手束縛維持: `optCleanSpeculativeBackground`（GUI 独自）・btnProvisionSuperRes/btnResetClean（click・スキーマ外）・optCleanPageDisable/optCleanPageMode（page_controls.js 管轄）。byte-identical: DOM ID/class・イベント名・設定 JSON キー・IPC 名不変
- **pin テスト**: `gui/tests/clean_binding.test.mjs` 新規 8 件（app.js から registerCleanOptionEvents + bindCleanRangeSlider を brace カウントで抽出し mock DOM で実行する行動 pin: binding セット ≡ schema domId の 1:1 + イベント種別 pin + 共有 change ハンドラの効果順序 pin + スライダ input 駆動 + speculativeBackground 独自ハンドラ + reset/provision click + schema↔index.html 存在 + **schema 1 行追加のみで結線成立**（拡張 schema で新規 boolean フィールドが自動配線される受入テスト））。**pin 先行**: リファクタ前に現行手書き結線へ parity 7 件が Green であることを確認してから着手
- **統合側で実施（同コミットに含む）**: `gui/tests/sidebar_ux.test.mjs` の旧手束縛 pin 4 箇所（optCleanEnhanceText/optCleanEnhanceStrength の el リテラル・optCleanSuperRes の el リテラルと配列要素）を schema 駆動 pin へ更新（アサーション維持・強化）
- **保留テーマ非介入**: app.js のワークフロー別モジュール分割（保留テーマ）は対象外・未接触
- **検証（ラウンド全体）**: `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（EXIT=0・fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。ラウンド開始時 969 → +32）・`make e2e-app` GUI E2E passed（EXIT=0）
