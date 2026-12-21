# バックログ台帳: 大局的コードレビュー・保守性改善ラウンド（2026-12-21）

出所: 2026-12-21 の大局的コードレビュー（`main` `48f7bf3` 時点）で検出した 5 テーマの構造的課題を、外部挙動を変えないリファクタリング PBI 6 件として垂直スライスに分割したラウンド台帳。レビューで確認したコード検索・既存 API 一覧の結果は各 PBI の「実装者向け注記」に記録済み。

## スコープと不変条件

- 目的は重複・責務境界・テスト容易性の改善であり、機能追加や出力仕様の変更は行わない。
- 無劣化既定分割（`I1`）・純 Rust（`I3`）・ゼロビルド GUI（`I4`）・CLI/GUI コア共有（`I5`）・CLI-first（`I6`）を維持する。
- 既存の出力 PDF バイト、CLI JSON、エラーメッセージ、設定 JSON の後方互換、警告文言、ファイル権限を回帰テストで固定する。
- GUI を変更する PBI は `RUSTC_WRAPPER="" make ci` と `make e2e-app` を通す。

## RICE 表

基準: `Reach = 1〜10`、`Impact = 1（中）/ 2（大）/ 3（最大）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | 対応テーマ | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-21-01-refactor-unify-page-cleanup-decisions.md](archive/2026-12-21-01-refactor-unify-page-cleanup-decisions.md) | ページ単位の適用・スキップ判定の重複 | 3 | 9 | 2.0 | 0.90 | 3.0 | **5.40** | なし |
| 2 | [2026-12-21-02-refactor-unify-clean-options-schema.md](archive/2026-12-21-02-refactor-unify-clean-options-schema.md) | 清書オプションの多層スキーマ重複 | 3 | 8 | 2.0 | 0.85 | 3.0 | **4.53** | なし |
| 3 | [2026-12-21-03-refactor-atomic-file-transaction.md](archive/2026-12-21-03-refactor-atomic-file-transaction.md) | 原子的保存・バックアップの分散 | 2 | 6 | 2.0 | 0.75 | 2.0 | **4.50** | なし |
| 4 | [2026-12-21-04-refactor-unify-layer1-geometry-plan.md](archive/2026-12-21-04-refactor-unify-layer1-geometry-plan.md) | Layer 1 幾何のベクター／ラスター二重実装 | 5 | 8 | 2.0 | 0.70 | 4.0 | **2.80** | 01 推奨（競合回避） |
| 5 | [2026-12-21-05-refactor-preview-workflow-modules.md](archive/2026-12-21-05-refactor-preview-workflow-modules.md) | GUI プレビュー実行のモノリス化 | 5 | 6 | 2.0 | 0.65 | 4.0 | **1.95** | 01 推奨（判定計画を共有） |
| 6 | [2026-12-21-06-refactor-batch-and-suggest-workflow-modules.md](archive/2026-12-21-06-refactor-batch-and-suggest-workflow-modules.md) | GUI バッチ・OCR/AI 提案のモノリス化 | 5 | 6 | 2.0 | 0.65 | 4.0 | **1.95** | 02・05 推奨（共有境界と `main.rs` 分割） |

## 実行順

**01（DONE・2026-12-21） → 02（DONE・2026-12-21） → 03（DONE・2026-12-21） → 04（DONE・2026-12-21） → 05（DONE・2026-12-21） → 06（DONE・2026-12-21） — 全 6 件完了（アーカイブ済み）**

- 01 は全清書・redaction 経路の共通土台のため最初に実施する。
- 02 と 03 は 01 と独立して並行可能だが、ファイル競合を避けるため順にマージする。
- 04 は 01 のページ判定計画と `compose.rs` の変更が入ってから着手する。
- 05 は 01 の判定計画をプレビューでも消費する形にし、Tauri バックエンドのモジュール分割の土台を作る。
- 06 は 05 の `main.rs` 分割後のモジュール構成と 02 の共有スキーマを利用する。

## 共通の検証

- `RUSTC_WRAPPER="" make ci`（Rust 全テスト・fmt・clippy・JS/Python/shell/JSON 検査・ガード）
- GUI を変更する 05・06 は `make e2e-app`
- 各 PBI は Red → Green → Refactor の順で、既存出力・エラー・設定互換の回帰テストを先に固定する

## ファイル所有権（予定）

- 01: `src/clean/plan.rs`（新規）、`src/clean/{mod,compose,enhance}.rs`、`src/clean/dewarp/mod.rs`、`src/splitter.rs`、`src/preview.rs`、テスト
- 02: `gui/dist/{settings,clean_controls,app}.js`、`gui/dist/index.html`、`gui/src-tauri/src/main.rs`、`src/clean/mod.rs`、テスト
- 03: `src/safe_fs.rs`（または `src/file_transaction.rs` 新規）、`src/pipeline.rs`、`src/splitter.rs`、`src/ocr/{sidecar,model_store}.rs`、`src/ai/openai_compat.rs`、テスト
- 04: `src/clean/compose.rs`、`src/clean/enhance.rs`、`src/clean/geometry_plan.rs`（新規）、テスト
- 05: `gui/src-tauri/src/{main,preview}.rs`、`gui/dist/app.js` と抽出したプレビュー用 ES Module、`gui/tests/`
- 06: `gui/src-tauri/src/{main,batch,ocr,ai}.rs`、`gui/dist/app.js` と抽出したバッチ・OCR/AI 用 ES Module、`gui/tests/`
