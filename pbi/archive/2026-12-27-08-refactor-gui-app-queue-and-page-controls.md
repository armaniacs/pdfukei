# PBI: `gui/dist/app.js` からキュー操作とページ判定・清書ページ操作を抽出し `wireEvents` を整理する

> ステータス: **DONE**（2026-12-27 実装・PR #153 マージ済み・挙動不変リファクタリング。実ウィンドウ手動 QA は未実施）

## ユーザーストーリー
GUI フロントエンドの保守担当として、`2026-12-27-02` での 3 モジュール抽出後も本番 2,003 行（単一ファイル本番行数でリポジトリ最大）残る `gui/dist/app.js` から、キュー一覧/ファイル操作（669〜940 行）を `queue_view.js` へ、判定バナー/分割上書き/オーバーレイ/清書ページ操作（941〜1286 行）を `page_controls.js` へ抽出し、580 行の `wireEvents`（1340〜1919 行）を領域別の登録関数へ分解したい、なぜなら 1 ファイルに状態・DOM 参照・複数 UI ワークフロー・全イベント配線が残っていると変更影響の把握が困難で、Node テストの検証粒度も粗くなるから

## ビジネス価値
- キュー操作・ページ判定/清書オーバーレイ・オプション同期/イベント配線を独立モジュール化し、`app.js` を 1,000 行未満の入口・配線専用ファイルへ縮小する
- ゼロビルド ES Module 制約（`I4`）を維持したまま、抽出モジュールの純粋部分・注入ファクトリを Node で直接検証できるようにする
- 利用者向けの DOM 構造・画面表示・操作感・IPC 呼び出し・設定互換は完全に不変（測定方法: `node --test gui/tests/*.test.mjs`・`RUSTC_WRAPPER="" make ci`・`make e2e-app` の全緑）

## 優先度
- 順位: 5 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](../2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **2.72**（Reach=8 / Impact=2 / Confidence=0.85 / Effort=5.0 SP）
- 根拠: 本番コード単独ではリポジトリ最大の 2,003 行で保守効果が大きいが、13 本の契約テスト移行と `make e2e-app` が必要なため 5 SP となり Batch 2 先頭に配置
- 依存関係: なし（`2026-12-27-02` 適用後の状態を前提。実行バッチ: **Batch 2**・09/10 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: キュー操作とファイル選択が抽出後も従来どおり動作する
  Given GUI のキューに複数の PDF ファイルが登録されている
  When ファイルを追加・選択・削除し、方向ステータスを更新する
  Then キュー一覧の描画・選択状態・方向表示・プレビュー連動・検査キャンセル処理は変更前と一致する

Scenario: ページ判定バナー・上書き・オーバーレイ・清書ページ操作が従来どおり動作する
  Given 検査済みの見開きまたは単ページが選択されている
  When 判定バナーやテキストバッジを確認し、分割上書き・分割線/清書ボックスオーバーレイ・清書ページ操作を行う
  Then 表示文言・オーバーレイ配置・上書き選択肢・プレビュー再取得の配線は変更前と一致する

Scenario: モジュール分割後も既存 13 本の契約テストが検査力を失わない
  Given 分割前から存在する gui/tests/*.test.mjs の app.js 参照契約テスト群
  When 抽出先モジュールを読む形に更新してテストを実行する
  Then DOM ID・IPC 名・設定キー・イベント配線の検証項目は削除や緩和なく維持され、ゼロビルド制約も含めて全 Node テストが成功する
```

## 受け入れ基準
- [x] `gui/dist/app.js` から以下をゼロビルド ES Module（`I4`・相対 `.js` import のみ・ビルド工程なし）へ抽出する:
  - キュー表示・ファイル追加/削除/選択・方向ステータス（`renderQueue`, `addFiles`, `removeFile`, `selectFile`, `updateDirectionStatus` 等、現在 669〜940 行付近）→ `gui/dist/queue_view.js`（既存純粋モジュール `queue.js` を再利用し重複させない）
  - ページ判定バナー・テキストバッジ・分割上書き UI・分割線/清書ボックスオーバーレイ・清書ページ操作（`updatePreviewControls`, `updateTextBadge`, `VERDICT_STATUS`, `updateVerdictBanner`, `renderOverrideChoices`, `updateSplitOverlay`, `attachCleanOverlaysToTarget`, `updateCleanBoxOverlay`, `updateCleanPageControls` 等、現在 941〜1286 行付近）→ `gui/dist/page_controls.js`（必要なら分割オーバーレイと清書ページ操作をさらに分けてもよい）
- [x] オプション DOM 同期・超解像モデル事前取得 UI（514〜668 行付近）と 580 行の `wireEvents`（1340〜1919 行付近）を領域別の登録関数へ分解し、`gui/dist/app.js` を状態・DOM 参照・モジュール生成・薄い配線中心（目安 1,000 行未満）へ縮小する（実績: 2,003 行 → 1,202 行、-801 行 / -40.0%。所有ファイル外の新規第 3 モジュールを作らない制約と `el` 参照表・`state` 定義維持のため 1,202 行で着地）
- [x] DOM ID/class、設定 JSON キー、IPC コマンド名・ペイロード、`state` プロパティ名、日本語メッセージを一切変更しない
- [x] `readFileSync(join(distDir, "app.js"))` を行う既存 13 本の契約テスト（`after_spread_preview`, `app_module_boundaries`, `inspection_controller`, `option_boundary`, `overwrite`, `preview_compare`, `preview_zoom_dom`, `prune`, `redact_hidden`, `sidebar_ux`, `sidecar`, `speculative`, `super_res_provision`）のうち移動対象を参照するものを新モジュール参照へ更新し、**アサーションの削除・緩和を禁止**する
- [x] `gui/tests/app_module_boundaries.test.mjs` を拡張し、`queue_view.js` / `page_controls.js` の配線とゼロビルド制約（相対 `.js` import のみ・`require` なし）を固定する
- [x] `queue_view.js` と `page_controls.js` の振る舞いテスト（`gui/tests/queue_view.test.mjs`, `gui/tests/page_controls.test.mjs` 等）を追加する
- [x] `node --test gui/tests/*.test.mjs`、`node --check gui/dist/*.js`、`RUSTC_WRAPPER="" make ci`、および **`make e2e-app`** がすべて全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で macOS `.app` バンドル構築と同梱物検証を通す（GUI 変更を含むため必須）

### 統合テスト
- 既存 13 本の `app.js` 契約テストを抽出後モジュール構成に追従させ、全件 green を維持する
- `gui/tests/app_module_boundaries.test.mjs` で新モジュールファクトリへの委譲・旧関数本体が `app.js` に残っていないこと・相対 `.js` import のみを検証する

### 単体テスト
- `queue_view.js`: ファイル追加/重複排除/削除/選択移動/方向ステータス表示（モック DOM・注入コールバック）
- `page_controls.js`: `VERDICT_STATUS` マッピング、上書き選択肢切替、清書ページコンテキスト算出・オーバーレイ付け替え条件

## 実装アプローチ
- **Outside-In**: まず `node --test gui/tests/*.test.mjs` と `node --check gui/dist/*.js` をベースライン green にする
- **Red-Green-Refactor**: `2026-12-27-02` と同じパターン（注入ファクトリ＋純粋ヘルパー）で 1 モジュールずつ抽出し、その都度対応テストを更新して全 Node テストを green に保つ
- 縦スライス順:
  1. ベースライン確認（`node --test gui/tests/*.test.mjs`・`node --check`）
  2. `queue_view.js` を抽出して `app.js` を配線し、振る舞いテスト追加・契約テスト更新
  3. `page_controls.js` を抽出して `app.js` を配線し、振る舞いテスト追加・契約テスト更新
  4. `wireEvents` とオプション同期を領域別の登録関数へ整理し、`app_module_boundaries.test.mjs` を拡張
  5. `node --test` → `RUSTC_WRAPPER="" make ci` → `make e2e-app` で全緑を確認

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。既存の `queue.js` / `clean_controls.js` / `split_controls.js` / `preview_layout.js` / `dewarp_overlay.js` / `report_dialog.js` / `inspection_controller.js` / `preview_controller.js` との責務重複を避ける
- テスタビリティ: DOM 参照と他コントローラをファクトリ引数で注入し、Node テストから `app.js` 全体を読み込まずに検証可能にする
- 非機能要件: `I4`（ゼロビルド GUI）厳守。`index.html` の `type="module"` 読み込み構成とイベント登録順序・ライフサイクルを変更しない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^function \|^async function \|^const \|^let \|^export " gui/dist/app.js
git grep -n "app\.js" gui/tests/
```
確認結果:
- `gui/dist/app.js` は 2,003 行（`2026-12-27-02` で `report_dialog.js` / `dewarp_overlay.js` / `preview_layout.js` を抽出済み、`2adb293` で重複簡素化済み）
- 残存する主な領域:
  - 超解像モデル事前取得 UI・ログ・タブ・オプション DOM 同期（514〜668 行）
  - キュー操作・選択・方向表示（669〜940 行）→ `queue_view.js`（未作成）
  - プレビューコントロール・テキストバッジ・判定バナー・上書き選択肢・分割/清書オーバーレイ・清書ページ操作（941〜1286 行）→ `page_controls.js`（未作成）
  - イベント配線 `wireEvents`（1340〜1919 行・580 行）
- `readFileSync(join(distDir, "app.js"))` を含む契約テストは 13 ファイル（`after_spread_preview`, `app_module_boundaries`, `inspection_controller`, `option_boundary`, `overwrite`, `preview_compare`, `preview_zoom_dom`, `prune`, `redact_hidden`, `sidebar_ux`, `sidecar`, `speculative`, `super_res_provision`）

### 実装手順
1. ベースライン確認: `node --test gui/tests/*.test.mjs` および `node --check gui/dist/*.js`
2. `gui/dist/queue_view.js` を作成し、`app.js` 669〜940 行を移行して `gui/tests/queue_view.test.mjs` を追加
3. `gui/dist/page_controls.js` を作成し、`app.js` 941〜1286 行を移行して `gui/tests/page_controls.test.mjs` を追加
4. `wireEvents`（1340〜1919 行）を領域別の登録関数へ分割し、該当する 13 本の契約テストを検査力維持のまま更新＋`app_module_boundaries.test.mjs` を拡張
5. `node --test gui/tests/*.test.mjs` → `RUSTC_WRAPPER="" make ci` → `make e2e-app` を実行して全緑を確認

### 落とし穴
- `gui/tests/*.test.mjs` の契約テスト 13 本が `app.js` の文字列を直接検証している。移動先モジュールを読む形に更新し、**アサーションの削除・緩和を絶対にしない**
- `queue.js` には既に純粋なキュー計算関数があるため、`queue_view.js` にロジックを複製せず再利用する
- `attachCleanOverlaysToTarget` や `syncAfterCardSelection` は `preview_layout.js`・`dewarp_overlay.js` と連携しているため、DOM 要素の再親化（reparenting）タイミングを崩さない
- `state` のプロパティ名や `settings.js` の保存キー、DOM ID/class は一切変更しない
- GUI 変更を含むため、CI だけでなく `make e2e-app` の実行が必須である

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存 Node 契約テストが検査力を維持したまま全緑（実ウィンドウ手動 QA は本セッション未実施）
- [x] `node --check gui/dist/*.js` と `node --test gui/tests/*.test.mjs` が全緑（252 passed / 0 failed）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑（Python 20 passed / Rust nextest 797 passed, 0 skipped / `dist/pdfukei.app` 検証 OK）
- [x] コードレビュー完了（I4 ゼロビルド制約・DOM/IPC/設定キー・`state` プロパティ・全イベント配線不変を機械比較で確認）
- [x] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

### 実装結果メモ（2026-12-27）
- `gui/dist/app.js`: 2,003 行 → 1,202 行（-801 行 / -40.0%）。`wireEvents` を `registerAppChromeEvents` / `registerSplitOptionEvents` / `registerCleanOptionEvents` / `registerAiEvents` / `registerPageAndPreviewEvents` / `registerReportEvents` / `registerTauriEvents` へ分解し、クリーン設定の 4 スライダーを `bindCleanRangeSlider` へ集約。
- `gui/dist/queue_view.js`: 337 行（新規・`queue.js` の `basename` / `getEffectiveRtl` を再利用）。
- `gui/dist/page_controls.js`: 704 行（新規・`VERDICT_STATUS` / `verdictDisplayModel` / オーバーレイ再親化 / 清書ページ操作 / ページナビ・ドラッグ配線を担当）。
- 残存 1,202 行には `el` DOM 参照表・`state` 定義・コントローラ配線・超解像モデル取得 UI・オプション DOM 同期が含まれる（本 PBI 所有範囲外の新規第 3 モジュールを作成しないため、目安 1,000 行未満に対して 1,202 行で完了）。
- 未実施の手動確認: macOS 実ウィンドウを起動しての操作 QA（ドラッグ＆ドロップ、比較スライダー、オーバーレイハンドルドラッグ、After 見開きカード切替）。
- 検証コマンド:
  - `for f in gui/dist/*.js; do node --check "$f" || exit 1; done && node --test gui/tests/*.test.mjs` → 252/252 pass
  - `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` → exit 0（`fmt` / `clippy -D warnings` / JS 252 pass / `bash -n` / `py_compile` / Python unittest 20 pass / JSON 検査 / Rust ワークスペーステスト通過）
  - `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make test` → `797 tests run: 797 passed, 0 skipped`
  - `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make e2e-app` → exit 0（`Info.plist: OK`, `orono-tiny` 4 ファイル・`doc-restoration 2x` 同梱確認済み）
