# バックログ台帳: Graphify 構造解析ベース・リファクタリング（2026-12-27）

出所: 2026-12-27 に実施した `graphify` 全リポジトリ解析（AST＋Gemini セマンティック抽出）と、実ファイル・既存テスト・アーキテクチャガード・既存 PBI 履歴との裏取りに基づく構造リファクタリング計画。優先度の高い 7 領域を RICE 採点し、挙動不変 PBI 7 件（`2026-12-27-04`〜`10`）へ垂直スライス化した。

## 解析データの限界と裏取り結果

`graphify` 出力（`graphify-out/`、未追跡・本ラウンドのコミット対象外）の限界を明記したうえで、行数・責務境界・ガード契約はすべて実コードで確認した。

- Gemini セマンティック抽出は 17 チャンク中 7 チャンクが HTTP 429 で失敗し、121/238 ファイルが未抽出（158 nodes / 96 edges のみ取得）。ドキュメント側の INFERRED エッジは部分的である。
- Graph health 診断では dangling-endpoint edges 914 / self-loop 9 / collapsed edges 323 の警告が出ており、グラフ中心性は探索の手がかりに留めた。
- 循環インポート警告の大半は Rust の `mod` 親子関係（`mod sub;`＋`use super::*`）であり、`src/ocr/render.rs:156` の `DirectionMode` 参照も `#[cfg(test)]` 限定のため、単独 PBI の対象外とした。

### 実測サマリ表（総行数 / 本番行数 / テスト行数）

| ファイル | 総行数 | 本番行数 | テスト行数 | graphify nodes / edges | 今回判定 |
|---|---:|---:|---:|---:|---|
| `src/ocr/model_store.rs` | 2,735 | 1,584 | 1,151 | 135 / 936 | **PBI-04**（最優先） |
| `src/ai/openai_compat.rs` | 1,806 | 1,032 | 774 | 98 / 572 | **PBI-05** |
| `src/preview.rs` | 2,288 | 1,102 | 1,186 | 77 / 538 | **PBI-06** |
| `src/splitter.rs` | 1,095 | 876 | 219 | 39 / 682 | **PBI-07**（`plan_output_pages` 等は既実装） |
| `gui/dist/app.js` | 2,003 | 2,003 | 0 | ― | **PBI-08**（単一ファイル本番最大） |
| `src/detector/mod.rs` | 1,452 | 1,202 | 250 | 114 / 557 | **PBI-09** |
| `src/pdf_text/mod.rs` | 1,732 | 976 | 756 | 63 / 416 | **PBI-10** |
| `src/ai/heuristic.rs` | 1,842 | 1,594 | 248 | 67 / 329 | 台帳送り（独立リーフ） |
| `src/clean/mod.rs` | 1,525 | 839 | 686 | 85 / 504 | 台帳送り（本番 839 行） |
| `src/cli.rs` | 1,518 | 896 | 622 | 86 / 358 | 台帳送り（本番 896 行） |
| `src/ocr/sidecar.rs` | 1,404 | 751 | 653 | 65 / 419 | 台帳送り（本番 751 行） |
| `src/clean/compose.rs` | 1,197 | 800 | 397 | 48 / 349 | 台帳送り（本番 800 行） |
| テストモノリス 4 ファイル | 7,970 | ― | 7,970 | ― | 台帳送り（ROI 低） |

注: `src/splitter.rs` は `plan_output_pages`（426 行付近）・`load_and_analyze`（240 行付近）・`save_split_document`（319 行付近）がすでに分離済みであり、残るモノリスは `split_pdf_bytes_with_cancel_and_super_res`（534〜748 行・215 行）の後半処理である。

## スコープと不変条件

- 既存 CLI/JSON 契約、公開・`pub(crate)` API シグネチャ、無劣化分割（`I1`）、純 Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI ファースト（`I6`）、ネットワーク境界（`I7`）を厳守する。
- 全 7 件は挙動不変リファクタリング。出力 PDF バイト、プレビュー PNG バイト、ログ文言、エラーバリアント/文言、DOM ID/class、設定 JSON キー、IPC 名・ペイロードを変更しない。
- `ON HOLD` の署名 PBI（`2026-12-04-01` / `02`）は触らない。
- 未追跡ディレクトリ `graphify-out/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`（PBI-08 は GUI 変更を含むため `make e2e-app` も必須）。

## ファイル所有権と並列バッチ計画

- **04**: `src/ocr/model_store.rs` → `src/ocr/model_store/{mod,context,manifest,download,pinned,ppocr,tests}.rs`、`tests/guards/architecture_guard.rs`（`allowed_network_files`）、`src/net.rs`（`include_str!`）
- **05**: `src/ai/openai_compat.rs`、`src/ai/comm_log.rs`（新設）、`src/ai/mod.rs`
- **06**: `src/preview.rs` → `src/preview/{mod,inspect,render,dto,tests}.rs`
- **07**: `src/splitter.rs`（後半 3 ステージ関数・内部文脈へ分離）
- **08**: `gui/dist/app.js`、`gui/dist/queue_view.js`（新設）、`gui/dist/page_controls.js`（新設）、`gui/tests/*.test.mjs`（契約テスト移行・境界テスト拡張）
- **09**: `src/detector/mod.rs` → `src/detector/{mod,options,decision,analyze}.rs`（既存 `direction.rs` / `grid.rs` / `image.rs` と並置）
- **10**: `src/pdf_text/mod.rs` → `src/pdf_text/{mod,cmap,extract,embed,tests}.rs`（既存 `coords.rs` / `font.rs` と並置）

全 7 PBI の所有ファイルは完全に非重複のため、以下の 2 バッチで並列実行できる。

- **Batch 1（最大 4 並列・Rust コアのみ）**: 04 / 05 / 06 / 07
- **Batch 2（最大 3 並列・08 のみ GUI 変更あり）**: 08 / 09 / 10

## RICE 表（全候補・同一基準）

基準（`2026-12-26-00-backlog-holistic-improvementb.md` と統一）: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 依存 | バッチ |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|---|
| 1 | [2026-12-27-04-refactor-model-store-submodules.md](archive/2026-12-27-04-refactor-model-store-submodules.md) | `src/ocr/model_store.rs` の責務別サブモジュール分割と I7 境界厳格化 | 5 | 9 | 3 | 0.90 | 5.0 | **4.86** | なし | Batch 1（DONE） |
| 2 | [2026-12-27-05-refactor-ai-comm-log-extraction.md](archive/2026-12-27-05-refactor-ai-comm-log-extraction.md) | `src/ai/openai_compat.rs` から監査ログを `src/ai/comm_log.rs` へ分離 | 3 | 6 | 2 | 0.95 | 3.0 | **3.80** | なし | Batch 1（DONE） |
| 3 | [2026-12-27-06-refactor-preview-pipeline-submodules.md](archive/2026-12-27-06-refactor-preview-pipeline-submodules.md) | `src/preview.rs` の内部要求文脈統一と責務別サブモジュール分割 | 4 | 8 | 2 | 0.90 | 4.0 | **3.60** | なし | Batch 1（DONE） |
| 4 | [2026-12-27-07-refactor-splitter-pipeline-stages.md](archive/2026-12-27-07-refactor-splitter-pipeline-stages.md) | `src/splitter.rs` の `split_pdf_bytes` 後半を 3 ステージ関数・文脈へ分離 | 3 | 9 | 1 | 0.95 | 3.0 | **2.85** | なし | Batch 2（DONE） |
| 5 | [2026-12-27-08-refactor-gui-app-queue-and-page-controls.md](archive/2026-12-27-08-refactor-gui-app-queue-and-page-controls.md) | `gui/dist/app.js` からキュー操作・判定/上書き/清書ページ操作を抽出 | 5 | 8 | 2 | 0.85 | 5.0 | **2.72** | なし | Batch 2（DONE） |
| 6 | [2026-12-27-09-refactor-detector-mod-submodules.md](archive/2026-12-27-09-refactor-detector-mod-submodules.md) | `src/detector/mod.rs` を設定・表示理由テーブル・並列判定へ分離 | 3 | 8 | 1 | 0.90 | 3.0 | **2.40** | なし | Batch 2（DONE） |
| 7 | [2026-12-27-10-refactor-pdf-text-cmap-and-embed-split.md](archive/2026-12-27-10-refactor-pdf-text-cmap-and-embed-split.md) | `src/pdf_text/mod.rs` から ToUnicode CMap・抽出/除去・埋め込みを分離 | 3 | 6 | 1 | 0.90 | 3.0 | **1.80** | なし | Batch 3（DONE） |

純 RICE 順と実行順は一致（全件依存なし）。

## 実行順

**04（DONE） → 05（DONE） → 06（DONE） → 07（DONE） → 08（DONE） → 09（DONE） → 10（DONE）**

- Batch 1（DONE）: 04 / 05 / 06
- Batch 2（DONE）: 07 / 08 / 09
- Batch 3（DONE）: 10

## 実行結果

- 04: DONE・アーカイブ済み（PR #149、`6e3fe7d`）。`src/ocr/model_store.rs` を 8 サブモジュールへ分割し、`tests/guards/architecture_guard.rs` と `src/net.rs` のネットワーク許可・構築検査を `download.rs` のみに厳格化。新規純粋単体 3 件追加（Rust 801 passed / Node 240 / Python 20）。
- 05: DONE・アーカイブ済み（PR #148、`b709126`）。`src/ai/openai_compat.rs` から監査ログ・秘密情報マスク・UTC 日付計算・8MiB 上限/7日保持/`.corrupt` 隔離を `src/ai/comm_log.rs` へ分離。`comm_log.rs` は `allowed_network_files` に含めず非ネットワーク強制（Rust 798 passed / Node 240 / Python 20）。
- 06: DONE・アーカイブ済み（PR #147、`ddeec06`）。`src/preview.rs` を `src/preview/{mod,dto,inspect,render,tests}.rs` へ分割し、`CleanPreviewRequest<'a>` へ描画ラッパーを統一。`CleanOptions` 網羅的分解を維持し境界パリティテスト追加（Rust 799 passed / Node 240 / Python 20）。
- Wave 1 統合後 `main`（`ddeec06`）の `RUSTC_WRAPPER="" make ci` は全緑（exit 0）。
- 07: DONE・アーカイブ済み（PR #152、`adf6258`）。`split_pdf_bytes_with_cancel_and_super_res` 後半を `MaterializedSplit`/`materialize_planned_pages`・`PostPlanContext<'a>`/`apply_post_plan_stages`・`finalize_split_document` の 3 ステージへ分離し単体テスト 4 件追加（Rust 806 passed / Node 240 / Python 20）。
- 08: DONE・アーカイブ済み（PR #153、`db3bafc`）。`gui/dist/app.js`（2,003 → 1,202 行）から `queue_view.js`・`page_controls.js` を抽出し `wireEvents` を 7 領域登録関数へ分解。契約テスト維持・新規 2 ファイル追加（Node 252 passed / nextest 797 passed / Python 20 / `make e2e-app` OK。実ウィンドウ手動 QA は未実施）。
- 09: DONE・アーカイブ済み（PR #151、`02dd60f`）。`src/detector/mod.rs`（1,452 → 25 行）を `options.rs`・`decision.rs`・`analyze.rs` へ分割し、`options.rs` に単体テスト 4 件追加（Rust 806 passed / `decision_display_parity` 1 文字一致）。
- Wave 2 統合後 `main`（`db3bafc`）の `RUSTC_WRAPPER="" make ci` と `make e2e-app` は全緑（exit 0）。
- 10: DONE・アーカイブ済み（Wave 3 逐次 PR）。`src/pdf_text/mod.rs`（1,732 → 27 行）を `cmap.rs`・`extract.rs`・`embed.rs`・`tests.rs` へ分割。512MiB 展開上限 4 箇所とインライン `/Resources` 非再利用を維持し、CMap 境界単体テスト 1 件を追加。全 7 件 DONE 完了。

## 台帳送りと再検討トリガー（今回 PBI 化しない P2 項目）

- **`src/ai/heuristic.rs`（総 1,842 行 / 本番 1,594 行）**: Rust 単体の本番行数ではリポジトリ最大だが、329 edges の独立リーフモジュールであり、現時点で他モジュールへの波及リスクは低い。再検討トリガー: 和暦・日付正規化・見出し抽出・カテゴリ辞書に仕様変更または不具合修正が入るとき。
- **`src/clean/mod.rs`（本番 839 行）・`src/cli.rs`（本番 896 行）・`src/ocr/sidecar.rs`（本番 751 行）・`src/clean/compose.rs`（本番 800 行）**: inline テストを除くと 750〜900 行で過密ではないため見送り。再検討トリガー: 本番行数が 1,100 行を超える、または別変更理由が混在し始めたとき。
- **テストモノリス 4 ファイル（`gui/src-tauri/src/tests.rs` 2,570 行、`tests/e2e/e2e_cli.rs` 2,259 行、`tests/integration/integration_test.rs` 1,603 行、`src/clean/enhance/tests.rs` 1,538 行）**: 単独分割の ROI が低いため、関連機能改修やテスト追加のタイミングで機能別サブモジュールへ段階分割する。
- **Graphify の循環インポート警告**: 親子 `mod` 構造とテスト限定参照（`src/ocr/render.rs:156` の `DirectionMode`）が実態のため、単独 PBI は起票しない。再検討トリガー: 本番コード同士で下位モジュールが上位モジュール型を逆参照する必要が生じたとき。
- **`ON HOLD` 継続**: `2026-12-04-01-backlog-macos-codesign-notarization.md` / `2026-12-04-02-backlog-windows-code-signing.md`（オーナー判断待ち）。
