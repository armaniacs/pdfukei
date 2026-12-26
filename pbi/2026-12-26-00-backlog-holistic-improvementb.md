# バックログ台帳: 大局的コード改善ラウンド 2（2026-12-26）

出所: 2026-12-26 の同日再実行 `holistic-code-improvement`（`holistic-code-review` を内包）で検出した構造的課題 5 テーマと、オーナー追加要望の GitHub Code Scanning アラート 3 件（`.github/workflows/ci.yml` の `actions/missing-workflow-permissions` #1 / #2 / #8）を RICE 採点し、PBI 10 件（`2026-12-26-06`〜`15`）へ垂直スライス化したラウンド台帳。前ラウンド台帳 `2026-12-26-00-backlog-holistic-improvement.md`（全 6 件 DONE）は追記型で保持する。

## スコープと不変条件

- 既存 CLI/JSON 契約、無劣化分割（`I1`）、純 Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI ファースト（`I6`）、ネットワーク境界（`I7`）を維持する。
- リファクタリングは byte-identical / 挙動不変を原則とし、意図的な修正（PBI-09 の `cleanOverrides` 欠落・エラー文言統一、PBI-10 の監査ログ失敗時の扱い、PBI-07 の `出力==入力` ガード）は回帰テストで固定してから変更する。
- `ON HOLD` の署名 PBI（`2026-12-04-01` / `02`）は触らない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`、GUI 変更を含むため最終確認で `make e2e-app`。

## フェーズ0 結果

- 型検査: 独立コマンドなし（`cargo clippy --workspace --all-targets -- -D warnings` に内包）
- lint: `make check`
- テスト: `make test`（`cargo nextest run --workspace`、未導入時 `cargo test --workspace`）
- ビルド: `make build`（CLI/GUI）、`make e2e-app`（リリース `.app` 検証）
- 最終ゲート: `RUSTC_WRAPPER="" make ci`
- PBI 運用: `pbi/` + `pbi/archive/`（INDEX ファイルなし、台帳追記型）。同日同トピック再実行のため台帳は英字接尾辞 `b`、連番は `01`〜`05` の次から。
- DoD 反映漏れ: なし。`pbi/` 直下の未完了は `ON HOLD` の署名 2 件のみ。
- アーカイブ重複: なし。
- 全体把握ツール: graphify 等なし。ソース実測（4 領域の並列探索＋メインエージェントの裏取り）で確認。

## ファイル所有権と並列性

- 06: `src/pdf_text/mod.rs`、`src/metadata.rs`、`src/pdf_obj.rs`（共通ヘルパー）、関連テスト
- 07: `src/ocr/sidecar.rs`、関連テスト
- 08: `gui/dist/app.js`、`gui/tests/*.test.mjs`
- 09: `gui/src-tauri/src/{main,ai,batch,preview}.rs`、`gui/dist/ai_metadata.js`、関連テスト
- 10: `src/ai/openai_compat.rs`、関連テスト
- 11: `gui/dist/preview_controller.js`、`gui/dist/app.js`（コールバック）、`gui/tests/*.test.mjs`（08 の後に実施）
- 12: `.github/workflows/ci.yml`、必要ならガードテスト
- 13: `src/clean/mod.rs`、`src/preview.rs`、関連テスト
- 14: `src/clean/compose.rs`、`src/clean/encode.rs`、`src/preview.rs`、関連テスト（13 の後に実施）
- 15: `src/ocr/model_store.rs`、`src/ocr/orono_model_store.rs`、`src/clean/super_res_model_store.rs`、関連テスト

バッチ計画（ファイル非重複を根拠に並列、ファイル共有は直列）:

- Batch 1（並列可）: 06 / 07 / 08 / 09 / 10 / 12
- Batch 2（並列可）: 11 / 13 / 15（11 は 08 完了後、13/15 は独立）
- Batch 3: 14（13 の `src/preview.rs` 変更後）

## RICE 表（全候補・同一基準）

基準: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---|---|
| 1 | [2026-12-26-06-fix-pdf-stream-decompression-limit.md](2026-12-26-06-fix-pdf-stream-decompression-limit.md) | 信頼できない PDF ストリームの展開上限欠落 | 2 | 9 | 3 | 0.90 | 2.0 | **12.15** | なし |
| 2 | [2026-12-26-07-fix-sidecar-output-policy-single-validator.md](2026-12-26-07-fix-sidecar-output-policy-single-validator.md) | sidecar 出力検証の3重複と `出力==入力` ガード欠落 | 1 | 4 | 2 | 0.95 | 1.0 | **7.60** | なし |
| 3 | [2026-12-26-08-fix-gui-inspection-request-generation.md](2026-12-26-08-fix-gui-inspection-request-generation.md) | GUI 検査の世代管理欠如と古い応答の上書き | 2 | 8 | 2 | 0.85 | 2.0 | **6.80** | なし（11 の前） |
| 4 | [2026-12-26-09-refactor-gui-ai-request-boundary.md](2026-12-26-09-refactor-gui-ai-request-boundary.md) | GUI AI リクエスト境界の重複・乖離とエラー変換不統一 | 3 | 6 | 2 | 0.90 | 3.0 | **3.60** | なし |
| 5 | [2026-12-26-10-fix-ai-audit-log-decoupling-and-cap.md](2026-12-26-10-fix-ai-audit-log-decoupling-and-cap.md) | AI 監査ログが提案結果の成否を左右し単一ファイルが無制限 | 2 | 4 | 2 | 0.85 | 2.0 | **3.40** | なし |
| 6 | [2026-12-26-11-refactor-gui-preview-request-pipeline.md](2026-12-26-11-refactor-gui-preview-request-pipeline.md) | GUI プレビュー3モードの並列実装と失効判定欠落・キャッシュ無制限 | 4 | 8 | 2 | 0.80 | 4.0 | **3.20** | 08 の後（`app.js` 共有） |
| 7 | [2026-12-26-12-fix-ci-workflow-permissions.md](2026-12-26-12-fix-ci-workflow-permissions.md) | CI ワークフローの GITHUB_TOKEN 最小権限（Code Scanning #1/#2/#8） | 1 | 3 | 1 | 1.00 | 1.0 | **3.00** | なし |
| 8 | [2026-12-26-13-refactor-clean-option-projection-ssot.md](2026-12-26-13-refactor-clean-option-projection-ssot.md) | 清書オプション有効判定の重複とプレビュー変換の非網羅性 | 2 | 7 | 1 | 0.85 | 2.0 | **2.98** | なし（14 の前） |
| 9 | [2026-12-26-14-refactor-layer1-shared-planner.md](2026-12-26-14-refactor-layer1-shared-planner.md) | Layer 1 本番/プレビュー計画の重複とページ書き換え方針の乖離 | 4 | 7 | 1 | 0.75 | 4.0 | **1.31** | 13 の後（`preview.rs` 共有） |
| 10 | [2026-12-26-15-refactor-ppocr-store-pinned-spec.md](2026-12-26-15-refactor-ppocr-store-pinned-spec.md) | PP-OCRv6 モデルストアの並列実装と可用性判定の乖離 | 5 | 4 | 2 | 0.70 | 5.0 | **1.12** | なし |

純 RICE 順と実行順は一致。逸脱なし（ファイル共有順 08→11、13→14 も RICE 順と整合）。

## 実行順

**06 → 07 → 08 → 09 → 10 → 11 → 12 → 13 → 14 → 15**

- Batch 1: 06 / 07 / 08 / 09 / 10 / 12
- Batch 2: 11 / 13 / 15
- Batch 3: 14

## 積み残しセクション

- Layer 2 `apply_layer2_pages` の 10 引数関数化・ページ処理シーム抽出（`src/clean/enhance/mod.rs:634-646`、難易度 高）
- `app.js` / `gui/src-tauri/src/main.rs` の残存巨大モジュールの段階分割（難易度 高）
- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `2026-12-04-02-backlog-windows-code-signing.md` は `ON HOLD` 継続（オーナー判断待ち）

## 台帳送りと再検討トリガー

- なし（検出候補 9 件とオーナー追加の Code Scanning 3 件を 10 PBI として処理）。
- 次回再検討トリガー: Layer 2 に新フィルタ/進捗/テレメトリを追加するとき、または `apply_layer2_pages` に引数を追加するとき。
