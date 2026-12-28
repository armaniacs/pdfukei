# PBI: GUI プレビュー 3 モード処理・レイアウト・清書/設定ハンドラの重複を整理する

> ステータス: **DONE**（2026-12-28 起票・挙動不変リファクタリング完了）

## ユーザーストーリー
GUI フロントエンド保守担当として、`loadCurrentPagePreview` の after/compare/before 3 分岐、`applyPreviewLayout` の早期 return/スクロール重複、`clean_controls.js` の 7 連 delete ブロック、`app.js` の AI/分割オプション設定ハンドラ定型、ページ・プレビュー間の重複ヘルパと薄いラッパを整理したい、なぜならプレビューと設定の変更が複数モジュールに同じ形で散在し、修正漏れと契約テストの肥大化を招いているから

## ビジネス価値
- プレビュー要求（before/after/compare）とレイアウト確定処理をモード差の小さい構造へ寄せ、キャッシュ key・描画コールバック・スクロール挙動の回帰を防ぐ
- 清書ページ状態の削除処理と設定確定処理をヘルパ化し、DOM/IPC/設定キー契約を維持したまま変更影響を局所化する
- 操作感・表示・IPC 呼び出し・設定 JSON キー・DOM ID/class は完全に不変（測定方法: Node テスト全緑 + `make e2e-app`）

## 優先度
- 順位: 6 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **2.72**（Reach=8 / Impact=2 / Confidence=0.85 / Effort=5.0 SP）
- 依存関係: なし（Batch 2。PBI 07 とファイル所有権が非重複）

## BDD受け入れシナリオ

```gherkin
Scenario: プレビュー 3 モードが同じキャッシュと描画規約で動く
  Given after/compare/before の各プレビューモードでキャッシュ miss と hit がある
  When loadCurrentPagePreview を実行する
  Then 生成されるキャッシュキー・invoke 引数・コールバック呼び出し順・ハイライト再取得は変更前と一致する

Scenario: プレビューレイアウトの拡大縮小・フィット・スクロール保持が従来どおり動く
  Given after スプレッドと通常ページで、フィット/拡大/縮小/スクロール位置保持の各状態がある
  When プレビューレイアウトを再計算する
  Then ズームコントロールの表示・スクロール位置・ページ寸法は変更前と一致する

Scenario: 清書ページ設定の削除と設定ハンドラが従来どおり状態を更新する
  Given 複数ファイル・複数ページに contentBox/cleanMode/noClean/dewarp/rotate/override が設定されている
  When ページ単位の設定を削除したり、AI/分割オプションを変更したりする
  Then 空になったファイルマップの後始末・保存される設定 JSON・再検査/レイアウト更新の順序は変更前と一致する
```

## 受け入れ基準
- [x] `gui/dist/preview_controller.js:512-707` `loadCurrentPagePreview` の after/compare/before 3 分岐を、モード別の「baseKey・invoke 引数・描画 callback・キャッシュ応答整形」を返す小関数と共通の cache hit/miss plan 構築へ整理する
- [x] `gui/dist/preview_controller.js:294-298`, `709-727` の `resetPreviewState`/`cancelPendingPreview`/`clearActivePreview` の先頭初期化重複を共通 `invalidateRequests()` 等へ集約し、`258-279` の単純中継 `cacheHas/Get/Set/Delete/Clear` を直接 `previewCache.*` 呼び出しへ整理する（挙動同一）
- [x] `gui/dist/preview_layout.js:183-308` `applyPreviewLayout` の早期 return 5 箇所とスクロール処理（`266-271`, `301-306`）を `finalizeLayout()`/`applyScrollPosition(...)` 等へ抽出し、`computeCenter`/`scrollToPreservedCenter` の closure を整理する
- [x] `gui/dist/clean_controls.js:126-133`, `197-204`, `236-243`, `257-264`, `305-312`, `341-348`, `355-362` の「map delete→`cleanupEmptyFile`」7 連ブロックを `removePageEntry(...)` に集約し、`377-379` の未使用 `resetCleanControlsForFile` を削除する
- [x] `gui/dist/clean_controls.js:100-107` と `gui/dist/dewarp_mesh.js:27-34` の `clamp01`/`round6` を単一実装へ統合し、`gui/dist/page_controls.js:108-113` と `gui/dist/preview_controller.js:198-202` の `selectedOutputPageForState` を単一 export に統合する
- [x] `gui/dist/app.js:896-935` の AI 設定ハンドラ 5 連の `readAiSettingsFromDom(); persistAiSettings();` と、`976-1061` の分割オプション確定定型（`syncOptionLabels`/`persistSettings`/再検査/`updateSplitOverlay`）をローカル helper に集約する
- [x] `gui/dist/app.js:549-555` の `cleanPreviewSignatureForPage`/`afterSlotBaseKey` の薄いラッパと、`preview_controller.js:745-753` の `*ForState` 束縛ラッパの重複を解消する（呼び出し契約は維持）
- [x] `gui/dist/app.js:853-856` の `bindCleanRangeSlider` の `outputId`/`outputDecimals` ハードコード再指定を、`settings.js` の `CLEAN_OPTION_FIELDS` スキーマ由来にできる範囲で寄せる（挙動同一）
- [x] DOM ID/class、IPC コマンド名・ペイロード、設定 JSON キー、`state` プロパティ、再検査/再描画の順序を変更しない
- [x] 既存 Node 契約テストを削除・緩和せず全緑にし、プレビュー 3 モード・レイアウト・削除処理等の単体/振る舞いテストを追加する
- [x] `node --check gui/dist/*.js`、`node --test gui/tests/*.test.mjs`、`RUSTC_WRAPPER="" make ci`、`make e2e-app` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で macOS `.app` 構築と同梱物検証を通す（GUI JS 変更のため必須）

### 統合テスト
- `gui/tests/preview_controller.test.mjs`、`gui/tests/preview_layout.test.mjs`、`gui/tests/clean_controls.test.mjs`、`gui/tests/page_controls.test.mjs`、`gui/tests/app_module_boundaries.test.mjs`、設定/オプション境界の既存契約テストを全緑維持する

### 単体テスト
- `preview_controller`: after/compare/before の cache hit/miss で invoke 引数・cache key・コールバック順が一致、reset/cancel の request seq と timer 解除
- `preview_layout`: 早期 return 条件（stage なし・寸法 0・spread 空）と reset/preserveCenter のスクロール分岐
- `clean_controls`: 各ページ設定削除後に空マップが消えること、削除対象外ページが残ること
- `app.js`: AI 設定変更・分割オプション変更で persist 回数・再検査呼び出しが従来と同じこと（注入モックで検証）

## 実装アプローチ
- **Outside-In**: `node --test gui/tests/*.test.mjs` をベースライン green にし、対象挙動の振る舞いテストを先に追加
- **Red-Green-Refactor**: preview_controller → preview_layout → clean_controls/page_controls → app.js の順に 1 ファイルずつ整理し、都度 Node テストを実行
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `preview_controller.js` の 3 モード共通化・状態初期化・cache ラッパ・重複ヘルパ統合
  3. `preview_layout.js` のレイアウト確定/スクロール抽出
  4. `clean_controls.js`/`dewarp_mesh.js`/`page_controls.js` の削除ヘルパ・数値ヘルパ・selectedOutputPage 統合
  5. `app.js` の設定ハンドラ・薄いラッパ・スライダースキーマ整理
  6. `node --check` → `node --test` → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（PBI 07 とはファイル非重複。本 PBI は `preview_controller.js`/`preview_layout.js`/`clean_controls.js`/`page_controls.js`/`dewarp_mesh.js`/`app.js` とテスト）
- テスタビリティ: 既存の注入ファクトリ・モック DOM パターンを維持し、状態を引数注入で検証可能にする
- 非機能要件: `I4` ゼロビルド ES Module 制約を維持。DOM/IPC/設定キー/events のライフサイクル・日本語文言を変えない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "async function loadCurrentPagePreview|function resetPreviewState|function cancelPendingPreview|function clearActivePreview|cache(Has|Get|Set|Delete|Clear)" gui/dist/preview_controller.js
rg -n "function applyPreviewLayout|updatePreviewZoomControls\(\)|scrollToPreservedCenter" gui/dist/preview_layout.js
rg -n "cleanupEmptyFile|resetCleanControlsForFile|function clamp01|function round6" gui/dist/clean_controls.js
rg -n "selectedOutputPageForState|function clamp01|function round6" gui/dist/page_controls.js gui/dist/dewarp_mesh.js
rg -n "readAiSettingsFromDom\(\)|persistAiSettings\(\)|bindCleanRangeSlider|cleanPreviewSignatureForPage|afterSlotBaseKey" gui/dist/app.js
```
確認結果:
- `loadCurrentPagePreview` は 195 行で 3 モード分岐が同型（`512-707`）
- `resetPreviewState`/`cancelPendingPreview` 先頭が重複、`cacheHas` 等は単純中継
- `applyPreviewLayout` は 125 行、早期 return とスクロール分岐が重複
- `clean_controls.js` に delete→cleanup の同型 7 箇所、`resetCleanControlsForFile` は参照なし
- `selectedOutputPageForState` と `clamp01`/`round6` が別モジュールで重複
- `app.js` に `readAiSettingsFromDom(); persistAiSettings();` の反復と薄いラッパが存在

### 実装手順
1. Node テストのベースライン確認と特性テスト追加
2. `preview_controller.js` を整理（3 モードの共通 plan、invalidate helper、cache 直接利用、重複ヘルパ受込）
3. `preview_layout.js` の共通末尾/スクロール helper 抽出
4. `clean_controls.js` の `removePageEntry` と未使用出力削除、数値ヘルパ統一、`page_controls.js` の selectedOutputPage 共有化
5. `app.js` の設定ハンドラ/ラッパ/スライダー整理
6. `RUSTC_WRAPPER="" make ci` と `make e2e-app`

### 落とし穴
- 3 モードのキャッシュキーと invoke 引数（`path`/`pageNumber`/`maxWidth` 等）は契約。少しでも変えるとキャッシュヒット率・再描画が壊れる
- `cancelPendingPreview` は `previewAfterState` をクリアしない等、既存のフィールド初期化差がある可能性を確認してから共通化する
- `applyPreviewLayout` の詳細度・CSS 指定 px 値・`schedulePreviewHighRes` の呼び出し有無を変えない
- `app.js` のイベント登録順・`persistSettings` 呼び出し回数・`scheduleReinspect`/`reschedule` の使い分けを維持する
- 既存契約テストは `app.js` 等の文字列を直接検証することがある。削除・緩和せず参照整合を取る

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `node --test gui/tests/*.test.mjs`、`RUSTC_WRAPPER="" make ci`、`make e2e-app` が全緑
- [ ] コードレビュー完了（DOM/IPC/設定キー/文言不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `gui/dist/preview_controller.js`: `loadCurrentPagePreview` を `planAfterPreview`/`planSinglePreview`/`planComparePreview`/`planBeforePreview` と共通 plan に整理。`clearActivePreview`/`invalidateRequests` で状態初期化を共有し、`cacheHas/Get/Set/Delete/Clear` を直接 `previewCache.*` 利用へ変更。`selectedOutputPageForState` を `clean_controls.js` から受込、`*ForState` 束縛メソッドを削除（`*ForState` export は維持）。
- `gui/dist/preview_layout.js`: `applyPreviewLayout` に `finalizeLayout`/`applyScrollPosition` を抽出し、早期 return とスクロール分岐を共通化。
- `gui/dist/clean_controls.js`: `removePageEntry` に map delete→cleanup を集約、未使用 `resetCleanControlsForFile` を削除、`clamp01`/`round6` を `dewarp_mesh.js` から受込、`selectedOutputPageForState` を単一実装として export。
- `gui/dist/dewarp_mesh.js`: `clamp01`/`round6` を export して共有化。
- `gui/dist/page_controls.js`: `selectedOutputPageForState` を `clean_controls.js` から re-export。
- `gui/dist/app.js`: `cleanPreviewSignatureForPage`/`afterSlotBaseKey` を `*ForState.bind(null, state)` に置換、AI 設定ハンドラを `persistAiSettingsFromDom`/`syncAiSettingsFromDom` に集約、分割オプション確定処理を `commitSplitOptionChange` に集約、`bindCleanRangeSlider` を `CLEAN_OPTION_FIELDS` の数値・`outputId` フィールド由来のループへ変更。
- テスト: `gui/tests/preview_controller.test.mjs`（3 モード cache hit/miss 順序・payload、reset/cancel の世代/timer/After 状態差）、`gui/tests/preview_layout.test.mjs`（早期 return・After spread スクロール分岐）、`gui/tests/clean_controls.test.mjs`（ページ削除と空マップ後始末・共有 selectedOutputPageForState）、`gui/tests/dewarp_mesh.test.mjs`（共有 clamp01/round6）、`gui/tests/sidebar_ux.test.mjs`（スキーマ由来スライダー配線）、`gui/tests/simplification_contract.test.mjs`（構造契約と app.js ローカル helper の注入モック挙動検証）を追加・更新。

### テスト結果
- `node --check gui/dist/*.js`: PASS
- `node --test gui/tests/*.test.mjs`: PASS（282 tests / 282 pass / 0 fail）
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: PASS（Rust 841 tests 全緑含む全チェック通過）
- `CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make e2e-app`: PASS（macOS `.app` 構築・同梱物検証・OCR/復元モデル検証）

### 備考
- DOM ID/class、IPC コマンド名・ペイロード、設定 JSON キー、`state` プロパティ、日本語文言、イベント登録・再検査/再描画順序は不変。
- `pbi/archive/` へのアーカイブと台帳 RICE 表更新は、本担当の編集禁止範囲（他 PBI/アーカイブ非所有）のため未実施。
