# PBI: app.js の主要ワークフローを機能別 ES モジュールへ段階抽出する

> ステータス: **DONE**（2026-12-27 実装・検証完了・挙動不変リファクタリング）

## ユーザーストーリー
GUI フロントエンドの保守担当として、`gui/dist/app.js`（約2,930行）に同居するレポート/課題報告ダイアログ、湾曲メッシュ SVG エディタ、プレビューのズーム/パン・レイアウト計算を機能別の DOM 非依存寄り ES モジュールへ分離し、`app.js` を初期化・状態保持・イベント配線の薄い入口にしたい、なぜなら1ファイルに複数ワークフローが混在すると変更の影響範囲が読みにくく、Node テストで検証できる範囲も狭いから

## ビジネス価値
- GUI の各操作フロー（課題報告・湾曲編集・プレビュー表示）を独立して変更・テストできるようにする
- **利用者向けの挙動は完全に不変**（DOM ID・画面表示・IPC 呼び出し・設定キー・キーボード操作・スクロール/ズーム挙動を維持）
- ゼロビルド ES Modules 制約（`I4`）を維持しつつ、ソース文字列に依存したテストをモジュール境界の振る舞い検証へ寄せる

## 優先度
- 順位: 次ラウンド候補（2026-12-27 PBI 化）。RICE 採点は次ラウンド台帳で実施予定
- 依存: なし（`2026-12-26-08` / `2026-12-26-11` 適用後の状態を前提）

## BDD受け入れシナリオ

```gherkin
Scenario: レポート・課題報告ダイアログの操作が従来どおり動く
  Given ファイルを queue に読み込みクリーン状態を検査済みにする
  When レポートダイアログを開いて内容を確認し、コピーまたは Issue 報告を実行する
  Then 生成される本文・URL・クリップボード/外部起動の呼び分け・表示メッセージは変更前と一致する

Scenario: 湾曲メッシュエディタの編集とプレビューが従来どおり動く
  Given 湾曲補正対象のページと推定メッシュがある
  When メッシュの制御点をドラッグし、ページを切り替えて再描画する
  Then SVG の格子・制御点位置、推定メッシュのキャッシュキー、IPC 再スケジュール、リセット動作は変更前と一致する

Scenario: プレビューのズーム・パン・スプレッド表示が従来どおり動く
  Given Before / 比較 / After のいずれかのプレビューが表示されている
  When ズーム倍率を変更し、パンし、ウィンドウをリサイズし、モードを切り替える
  Then フィット計算・スクロール位置・比較スライダー位置・高解像度差し替えの表示結果は変更前と一致する

Scenario: モジュール分割後も既存の契約テストが検査力を失わない
  Given 分割前から存在する GUI 契約テスト群
  When 新しいモジュール構成でテストを実行する
  Then DOM 要素 ID・IPC 名・設定キー・イベント配線の契約は同等以上に検証され、全 Node テストが成功する
```

## 受け入れ基準
- [x] 少なくとも次の3責務を独立した ES モジュールへ抽出する（既存 `report.js` の拡張でもよい）:
  - レポート/課題報告ダイアログのワークフロー（現在 `app.js` 2730行付近の `collectReportVerdict` / `buildReportBody` / `openReportDialog` / `submitReport` / `copyReportToClipboard` 等）→ `gui/dist/report_dialog.js`
  - 湾曲メッシュ SVG オーバーレイと編集（現在 `app.js` 1201〜1352行付近の `dewarpHalfFor` / `drawDewarpOverlay` / `refreshDewarpOverlay` とドラッグ処理）→ `gui/dist/dewarp_overlay.js`
  - プレビューのズーム/パン・スプレッドレイアウト（現在 `app.js` 1431〜1836行付近の `applyPreviewLayout` / `showPreviewResponse` / `showAfterSpreadResponse` / `showComparisonResponse` 等）→ `gui/dist/preview_layout.js`
- [x] `gui/dist/app.js` は DOM 参照の初期化、状態定義、モジュール生成、イベント配線（`wireEvents`）、起動処理を中心に縮小し、抽出した機能の本体ロジックを持たない（2,931 行 → 2,088 行、抽出 3 モジュールは注入ファクトリ＋純粋関数）
- [x] 新モジュールは `gui/dist/` 配下のゼロビルド ES Module（`import`/`export` のみ、npm・バンドラ・ビルド工程なし）で、DOM 依存は注入または明確な初期化関数に分離し Node から import 可能な部分を増やす
- [x] 既存の DOM ID/class、IPC コマンド名・ペイロード、設定 JSON キー、イベント名、イベントリスナー登録、キーボード/ポインター操作、日本語メッセージを一切変更しない
- [x] `gui/tests/*.test.mjs` のソース文字列依存テストは、抽出後も**検査力を落とさず**新モジュールファイルを読むか振る舞い検証へ移行する（単純削除・緩和は禁止）
- [x] 新モジュールの振る舞いテスト（レポート本文/URL、湾曲オーバーレイ計算、ズーム/レイアウト計算の純粋部分と主要分岐）を追加する
- [x] `node --test gui/tests/*.test.mjs`（既存 193 件以上）と `node --check gui/dist/*.js` が全緑（240 件 pass / 0 fail）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で macOS `.app` バンドル構築と同梱物検証を通す（GUI 変更を含むため必須）
- GUI 実ウィンドウの手動確認はリリース前確認として残すが、自動ゲートは Node 契約/振る舞いテスト＋Tauri ビルドで担保する

### 統合テスト
- 既存の `gui/tests/*.test.mjs`（`preview_compare` / `preview_zoom_dom` / `report` / `dewarp_mesh` / `sidebar_ux` / `overwrite` 等）をモジュール構成に合わせて更新し全件 green にする
- app.js から新モジュールへの import と初期化が実際に配線されていることを既存テストの延長で検証する

### 単体テスト
- レポート本文・Issue URL・エンコード長フォールバックの純粋関数
- 湾曲オーバーレイの座標変換・制御点ヒット判定・ドラッグ更新計算（DOM 非依存部分を関数化して検証）
- ズーム倍率・フィット計算・スプレッド表示矩形・比較位置クランプの純粋部分
- 既存テストのうち DOM 非依存部分は `app.js` を import せず高速に回るよう分離する

## 実装アプローチ
- **Outside-In**: まず既存 Node テスト全件と `make e2e-app` をベースライン green にして、抽出対象の現在の振る舞いをテストで pin する
- **Red-Green-Refactor**: モジュール抽出ごとに「現行の契約テストを新モジュール参照へ更新（または新テスト追加）→ 実装移動 → 全 Node テスト green」を1スライスずつ繰り返す
- 手順:
  1. ベースライン: `node --test gui/tests/*.test.mjs`、`for f in gui/dist/*.js; do node --check "$f"; done`、必要なら `make e2e-app`
  2. 純粋部分と DOM 依存部分の境界を整理し、レポート/課題報告 → 湾曲オーバーレイ → プレビュー配線/レイアウトの順に1つずつ抽出
  3. 抽出のたびにソース文字列テストを実際のモジュール構成に合わせて更新し、検査対象を弱めない
  4. 最後に `wireEvents` の重複や残存ロジックを監査し、`app.js` が入口と配線に集中していることを確認
  5. `node --test gui/tests/*.test.mjs` → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
- SP: 5（1スプリント内。3ワークフローの段階抽出＋テスト移行を含む）

## 技術的考慮事項
- 依存関係: なし。既存の `preview_controller.js` / `inspection_controller.js` / `clean_controls.js` / `report.js` / `dewarp_mesh.js` との責務重複を避け、既存モジュールを拡張・再利用する
- テスタビリティ: DOM 参照はモジュール初期化時に注入し、計算・整形・状態遷移は注入なしで Node テスト可能にする
- 非機能要件: `I4`（ゼロビルド GUI）維持。`index.html` の module script 読み込み順・初期化タイミングを壊さない。パフォーマンス（描画・ドラッグ）を悪化させない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
wc -l gui/dist/app.js
grep -n "^function \|^async function \|^const state\|^const el" gui/dist/app.js
grep -rn "readFileSync.*app\\.js" gui/tests | head -40
```
確認結果:
- `gui/dist/app.js` は 2,931 行。状態と DOM 参照（`state` 106行付近、`el` 174行付近）、湾曲 SVG（1201〜1352行付近）、ズーム/レイアウト/レスポンス表示（1431〜1836行付近）、イベント配線 `wireEvents`（1926〜2729行付近）、レポート/課題報告（2730〜2869行付近）、起動処理（2870行以降）が同居
- 既存モジュール: `preview_controller.js`、`preview_view.js`、`inspection_controller.js`、`clean_controls.js`、`settings.js`、`report.js`（純粋関数のみ）、`dewarp_mesh.js` 等。レポートの DOM ワークフロー、湾曲オーバーレイ、プレビューレイアウトの分離は**未実装**
- ソース文字列を読むテストが約20ファイル（`gui/tests/*.test.mjs`）に存在。無関係なテストを壊さないよう、抽出対象を参照するテストだけを更新する

### 実装手順
1. ベースラインの Node テストと e2e-app を記録し、抽出対象の現在挙動をテストで pin する
2. レポート/課題報告ワークフローを新モジュール（例: `report_dialog.js`、既存 `report.js` と分担明確化）へ移動し、DOM 依存を注入化する
3. 湾曲オーバーレイ（SVG 描画・制御点ドラッグ・キャッシュ/再スケジュール）を `dewarp_overlay.js` へ移動し、純粋計算は `dewarp_mesh.js` と重複しない形で関数化する
4. プレビューのズーム/パン・レイアウト/レスポンス表示を `preview_layout.js`（または同等の責務名）へ移動する
5. `wireEvents` は各モジュールの初期化/ハンドラ登録を呼ぶだけに薄くし、関連するソース文字列テストを新構成へ更新して全テストを実行する

### 落とし穴
- `gui/tests/*.test.mjs` の多くが `readFileSync(app.js)` の正規表現で契約を検証している。移動先ファイルを読み込むように更新し、**assert を緩めたり削除したりしない**
- `preview_controller.js` のコールバック（`onBeforeRender` / `onAfterRender` / `onCompareRender` / high-res 系）と `inspection_controller.js` のコールバック契約を壊さない
- ポインター操作中の `window` リスナー登録・解除、`ResizeObserver`、`beforeunload` などの既存ライフサイクルを維持（この PBI では挙動修正を混ぜない）
- `index.html` は `type="module"` の `app.js` を読み込む構成。新 ES Module は相対 import で解決できる `gui/dist/` 直下に置き、ビルドを要求しない
- 設定保存キー・`state` のプロパティ名は `settings.js` / `app.js` テストや Rust 側 JSON 契約と直結しているため変更しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする（`report_dialog.test.mjs` / `dewarp_overlay.test.mjs` / `preview_layout.test.mjs` / `app_module_boundaries.test.mjs` と既存契約テスト更新）
- [x] 3責務が独立モジュールへ抽出され、`app.js` は入口・配線中心になっている
- [x] 既存 Node テストと新規モジュールテストが全緑・`node --check` 全緑（240 pass / 0 fail）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑（Rust/nextest 780 tests pass、scripts 20 tests pass、`.app` バンドル検証 pass）
- [x] コードレビュー・ゼロビルド制約の確認（相対 `.js` import のみ・`require` なしを `app_module_boundaries.test.mjs` で固定）
- [x] 完了後 `pbi/archive/` へアーカイブ（`pbi/2026-12-05-00-backlog.md` の更新はコーディネーター側で実施）

## 完了サマリー（2026-12-27）
- 抽出モジュール: `gui/dist/report_dialog.js`（186行）、`gui/dist/dewarp_overlay.js`（336行）、`gui/dist/preview_layout.js`（703行）
- テスト移行: `after_spread_preview` / `preview_compare` / `preview_zoom_dom` / `speculative` のソース文字列契約テストを新モジュール参照へ更新し、既存アサーションは維持・一部強化
- 新規テスト: `report_dialog.test.mjs` / `dewarp_overlay.test.mjs` / `preview_layout.test.mjs` / `app_module_boundaries.test.mjs`（44 + 3 件追加、合計 240 件）
- 検証結果: `node --test gui/tests/*.test.mjs` 240 pass / 0 fail、`node --check gui/dist/*.js` 全緑、`make ci` 全緑（Rust 780 pass、scripts 20 pass）、`make e2e-app` 全緑
- 未実施の手動確認: GUI 実ウィンドウでの目視操作確認（リリース前確認として残す。自動ゲートは Node 契約/振る舞いテスト＋Tauri ビルドで担保）
