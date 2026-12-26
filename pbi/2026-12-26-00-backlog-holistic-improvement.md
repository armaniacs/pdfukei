# バックログ台帳: 大局的コード改善ラウンド（2026-12-26）

出所: 2026-12-26 の `holistic-code-improvement` で検出した 4 テーマ（モデル取得境界・GUI/コア境界・投機実行スケジューラ・湾曲補正トレース分割）を RICE 採点し、既存 READY の PBI-14（清書前後スライダー比較）を先頭に加えた 6 件のラウンド台帳。**全 6 件 DONE・アーカイブ済み。**

## スコープと不変条件

- 既存 CLI/JSON 契約、無劣化分割（`I1`）、純 Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI 共有コア（`I5`）、CLI ファースト（`I6`）、ネットワーク境界（`I7`）を維持する。
- PBI-14 は既存の READY PBI と設計書（`docs/superpowers/specs/2026-12-20-preview-compare-slider-design.md`）をそのまま使う。
- C2（`2026-12-26-02`）はプレビュー初回の未取得モデル自動取得を維持しつつ、進捗が報告される取得経路へ変更する（オーナー決定）。
- `ON HOLD` の署名 PBI（`2026-12-04-01` / `02`）は触らない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`、GUI 変更を含むため `make e2e-app`。

## ファイル所有権と並列性

- PBI-14: `src/preview.rs`、`gui/src-tauri/src/{main,preview}.rs`、`gui/dist/{preview_view,preview_controller,app,index,styles}.js|html|css`、`gui/tests/*.test.mjs`、`README.md`、`docs/{guide,en/guide}.html`、`CHANGELOG.md`
- 01: `src/ocr/model_store.rs`、`src/ocr/orono_model_store.rs`、`src/clean/super_res_model_store.rs`、関連テスト
- 02: `src/clean/super_res.rs`、`src/clean/enhance/mod.rs`、`gui/src-tauri/src/main.rs`、`gui/dist/app.js`、関連テスト（01 の後に実施）
- 03: `gui/dist/settings.js`、`gui/dist/clean_controls.js`、`gui/dist/app.js`、`gui/src-tauri/src/main.rs`、`gui/tests/settings.test.mjs` 等
- 04: `gui/dist/speculative_scheduler.js`（新規）、`gui/dist/app.js`、`gui/tests/speculative.test.mjs`
- 05: `src/clean/dewarp/trace.rs`（モジュール分割）、関連テスト

GUI ファイル（`app.js` / `index.html` / `main.rs`）を共有する PBI-14 → 02 → 03 → 04 は直列。01 は 02 の依存かつ 14 とファイル非重複だが、本ラウンドは承認済み順序で逐次実装する。

## RICE 表（全候補・同一基準）

基準: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---|---|
| 1 | [2026-12-20-14-feat-preview-compare-slider.md](archive/2026-12-20-14-feat-preview-compare-slider.md) | GUI プレビュー清書前後スライダー比較（既存・オーナー優先 #1） | 3 | 9 | 2 | 0.90 | 3.0 | **5.40** | なし |
| 2 | [2026-12-26-01-refactor-model-local-availability.md](archive/2026-12-26-01-refactor-model-local-availability.md) | モデルローカル可用性判定の解決規則統一 | 3 | 9 | 2 | 0.90 | 3.0 | **5.40** | なし |
| 3 | [2026-12-26-02-feat-super-res-provisioning-progress.md](archive/2026-12-26-02-feat-super-res-provisioning-progress.md) | 超解像モデルの明示取得・進捗付き自動取得境界 | 4 | 8 | 2 | 0.75 | 4.0 | **3.00** | 01 |
| 4 | [2026-12-26-03-refactor-gui-core-option-boundary.md](archive/2026-12-26-03-refactor-gui-core-option-boundary.md) | GUI 専用設定とコア清書オプション境界の分離 | 3 | 8 | 1 | 0.90 | 3.0 | **2.40** | なし（GUI 共有・14 の後） |
| 5 | [2026-12-26-04-refactor-speculative-scheduler-extraction.md](archive/2026-12-26-04-refactor-speculative-scheduler-extraction.md) | 投機実行スケジューラの DOM 非依存モジュール抽出 | 3 | 6 | 1 | 0.99 | 3.0 | **1.98** | なし（GUI 共有・14/02/03 の後） |
| 6 | [2026-12-26-05-refactor-dewarp-trace-split.md](archive/2026-12-26-05-refactor-dewarp-trace-split.md) | 湾曲補正トレース 1,802 行モノリスの段階分割 | 5 | 6 | 1 | 0.50 | 5.0 | **0.60** | なし |

純 RICE 順: PBI-14（オーナー優先 #1） → 01 → 02 → 03 → 04 → 05。01 は 02 の依存、02/03/04 は GUI ファイル共有のため直列。

## 実行順

**PBI-14（DONE） → 01（DONE） → 02（DONE） → 03（DONE） → 04（DONE） → 05（DONE）**

## 実行結果

- PBI-14: DONE・アーカイブ済み。3モード切替（Before / 比較 / After）、清書前後スライダー、共通ジオメトリの Before 派生、Before/After 寸法一致検証、比較キャッシュ・180ms 高解像度差し替え、閲覧専用ガード、清書変更時の自動切替、日英ガイド・README・CHANGELOG 更新を実装。`RUSTC_WRAPPER="" make ci` green（746 tests passed / 0 failed）、`make e2e-app` green。
- 01: DONE・アーカイブ済み。`is_pinned_store_available_locally` を解決規則（explicit/env 厳格・非空・SHA-256・任意マニフェスト）へ統一し、`is_pp_ocr_model_available_locally` の env フォールバックを修正。空ファイル・改ざんキャッシュ・壊れた env/explicit の回帰テストを追加。`make ci` green（749 tests passed / 0 failed）。
- 02: DONE・アーカイブ済み。`apply_layer2_preview_pages_with_progress` と進捗付きプレビュー API を追加し、Tauri の preview 各コマンドから `pdfukei://super-res-model-progress` を送出。`provision_super_res_model` コマンドと GUI の「超解像モデルを取得」ボタン・状態・進捗バーを追加し、オフライン/失敗は日本語エラー。`make ci` green（751 tests passed / 0 failed）・`make e2e-app` green。
- 03: DONE・アーカイブ済み。`speculativeBackground` を `CLEAN_OPTION_FIELDS` / `DEFAULT_CLEAN_OPTIONS` / `state.options.clean` からトップレベル GUI 設定 `guiPreferences` へ移し、旧 `options.clean.speculativeBackground` を移行読み込み。`GuiCleanOptions` / `GuiCleanPageOverride` / `GuiCleanFileOverrides` / `GuiSplitOptions` に `deny_unknown_fields` を追加し、JS↔Rust フィールド一致ガード `option_boundary.test.mjs` を追加。`make ci` green（752 tests passed / 0 failed）・`make e2e-app` green。
- 04: DONE・アーカイブ済み。`gui/dist/speculative_scheduler.js` に 10 秒デバウンス・リセット・OFF/ON 切替・busy/対象不在スキップ・キャンセル/dispose を抽出し、`app.js` の散在タイマーと直接 IPC を排除。`speculative.test.mjs` を振る舞いテストへ置換。`make ci` green（752 tests passed / 0 failed）・`make e2e-app` green。
- 05: DONE・アーカイブ済み。`src/clean/dewarp/trace.rs` を `trace/{mod,guard,contour,ink,curves,fit,tests}.rs` へ分割し、公開 API・閾値・出力メッシュ・既存テストを不変に保った。`make ci` green（752 tests passed / 0 failed）。
- 最終検証: `RUSTC_WRAPPER="" make ci` green（752 tests passed / 0 failed）、`make e2e-app` green。6 件すべて DONE・アーカイブ済み。

## 積み残しセクション

- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `2026-12-04-02-backlog-windows-code-signing.md` は `ON HOLD` 継続（オーナー判断待ち）。

## 台帳送りと再検討トリガー

- なし（検出 4 テーマすべて候補化し、既存 PBI-14 と合わせて 6 件を今回ラウンドで処理した）。
