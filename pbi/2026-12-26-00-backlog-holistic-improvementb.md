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
| 1 | [2026-12-26-06-fix-pdf-stream-decompression-limit.md](archive/2026-12-26-06-fix-pdf-stream-decompression-limit.md) | 信頼できない PDF ストリームの展開上限欠落 | 2 | 9 | 3 | 0.90 | 2.0 | **12.15** | なし |
| 2 | [2026-12-26-07-fix-sidecar-output-policy-single-validator.md](archive/2026-12-26-07-fix-sidecar-output-policy-single-validator.md) | sidecar 出力検証の3重複と `出力==入力` ガード欠落 | 1 | 4 | 2 | 0.95 | 1.0 | **7.60** | なし |
| 3 | [2026-12-26-08-fix-gui-inspection-request-generation.md](archive/2026-12-26-08-fix-gui-inspection-request-generation.md) | GUI 検査の世代管理欠如と古い応答の上書き | 2 | 8 | 2 | 0.85 | 2.0 | **6.80** | なし（11 の前） |
| 4 | [2026-12-26-09-refactor-gui-ai-request-boundary.md](archive/2026-12-26-09-refactor-gui-ai-request-boundary.md) | GUI AI リクエスト境界の重複・乖離とエラー変換不統一 | 3 | 6 | 2 | 0.90 | 3.0 | **3.60** | なし |
| 5 | [2026-12-26-10-fix-ai-audit-log-decoupling-and-cap.md](archive/2026-12-26-10-fix-ai-audit-log-decoupling-and-cap.md) | AI 監査ログが提案結果の成否を左右し単一ファイルが無制限 | 2 | 4 | 2 | 0.85 | 2.0 | **3.40** | なし |
| 6 | [2026-12-26-11-refactor-gui-preview-request-pipeline.md](archive/2026-12-26-11-refactor-gui-preview-request-pipeline.md) | GUI プレビュー3モードの並列実装と失効判定欠落・キャッシュ無制限 | 4 | 8 | 2 | 0.80 | 4.0 | **3.20** | 08 の後（`app.js` 共有） |
| 7 | [2026-12-26-12-fix-ci-workflow-permissions.md](archive/2026-12-26-12-fix-ci-workflow-permissions.md) | CI ワークフローの GITHUB_TOKEN 最小権限（Code Scanning #1/#2/#8） | 1 | 3 | 1 | 1.00 | 1.0 | **3.00** | なし |
| 8 | [2026-12-26-13-refactor-clean-option-projection-ssot.md](archive/2026-12-26-13-refactor-clean-option-projection-ssot.md) | 清書オプション有効判定の重複とプレビュー変換の非網羅性 | 2 | 7 | 1 | 0.85 | 2.0 | **2.98** | なし（14 の前） |
| 9 | [2026-12-26-14-refactor-layer1-shared-planner.md](archive/2026-12-26-14-refactor-layer1-shared-planner.md) | Layer 1 本番/プレビュー計画の重複とページ書き換え方針の乖離 | 4 | 7 | 1 | 0.75 | 4.0 | **1.31** | 13 の後（`preview.rs` 共有） |
| 10 | [2026-12-26-15-refactor-ppocr-store-pinned-spec.md](archive/2026-12-26-15-refactor-ppocr-store-pinned-spec.md) | PP-OCRv6 モデルストアの並列実装と可用性判定の乖離 | 5 | 4 | 2 | 0.70 | 5.0 | **1.12** | なし |

純 RICE 順と実行順は一致。逸脱なし（ファイル共有順 08→11、13→14 も RICE 順と整合）。

## 実行順

**06（DONE） → 07（DONE） → 08（DONE） → 09（DONE） → 10（DONE） → 11（DONE） → 12（DONE） → 13（DONE） → 14（DONE） → 15（DONE）**

- Batch 1（DONE）: 06 / 07 / 08 / 09 / 10 / 12
- Batch 2（DONE）: 11 / 13 / 15
- Batch 3（DONE）: 14

## 実行結果

- 06: DONE・アーカイブ済み。`pdf_obj::decode_stream_with_limit` と共有 `MAX_DECOMPRESSED_BYTES`（512MiB）を導入し、`pdf_text` 4箇所・`metadata` 1箇所・`redact` のローカル定数を統合。上限超過は Result 境界で `PdfStructure` エラー（上限値明記）、best-effort API は安全にスキップ。単体・統合テスト追加。
- 07: DONE・アーカイブ済み。`validate_sidecar_targets` へ出力ポリシーを集約し、`validate_sidecar_output` / `stage` / `commit` が共通検証を使用。`scan.md` 入力衝突を含む全公開経路で `OutputSameAsInput` を保証。sidecar 19 passed・ocr_sidecar 3 passed。
- 08: DONE・アーカイブ済み。DOM 非依存 `gui/dist/inspection_controller.js` を追加し、項目別世代・in-flight Promise 共有・デバウンス再検査の整合状態・未 await 呼び出しの拒否処理を実装。inspection_controller 7 passed・Node 全体 188 passed。
- 09: DONE・アーカイブ済み。`GuiAiRequestOptions` 共有構造体、`build_suggestion_request` 共通化、`suggest_metadata` への `cleanOverrides` 追加と `ocr_ai_controller.js` からの送信、`format_gui_error` へのエラー統一、超解像進捗ハンドラ共通化を実施。pdfukei-gui 67 passed・ai_metadata/ocr_ai_controller 30 passed。
- 10: DONE・アーカイブ済み。監査ログを提案結果確定後の best-effort に変更し、単一ファイルログへ 8MiB 上限・7日保持・最古削除・破損行の `.corrupt` 隔離を導入。openai_compat 28 passed。
- 12: DONE・アーカイブ済み。`.github/workflows/ci.yml` にルート `permissions: contents: read` を追加し Code Scanning 3件に対応。stdlib のみの権限ガードテストを追加（Python 20 passed）。
- 11: DONE・アーカイブ済み。Before/After/Compare の取得・キャッシュ・失効判定を `runPreviewRequest` / `isPreviewCurrent` の単一パイプラインへ統合し、After/Before 高解像度の await 後失効判定欠落とキャッシュ汚染を修正。LRU 容量上限付き `createBoundedPreviewCache`（entries/chars/bytes）を導入。Node 193 passed。
- 13: DONE・アーカイブ済み。Layer 2 有効化判定を `layer2_document_features_enabled` と `PageCleanModeOverride` ヘルパーへ集約し、`effective_dewarp_mode` / `plan.rs` の `no_clean`/`Off` 優先順位を共通化。`pre_layer2_comparison_options` / `pre_layer_split_options` を `CleanOptions` 網羅的分解へ変更。clean 136・preview 19・parity/guard green。
- 15: DONE・アーカイブ済み。`process_env_defaults` 共有化、ドメイン中立 `SharedStoreError` への変換一元化、`is_pp_ocr_model_available_locally` のレイアウト探索・マニフェスト/SHA-256 検証を解決処理と共通化。model_store 50・orono 14・super_res 10・guard 4 passed。
- 14: DONE・アーカイブ済み。共有 `plan_layer1_pages` / `Layer1Plan` を抽出し本番/プレビュー計画と `single_kept` 検証を統一。`rewrite_page_dict_for_replacement` と明示的 `PageGroupPolicy` で共通フィールドリセットを統一し、`Stream::compress()` 失敗をエラー伝播。正常時の出力 PDF バイトとプレビュー PNG バイトは不変。clean 141・preview 23・parity/guard green。
- 最終ゲート: `RUSTC_WRAPPER="" make ci` green（780 tests passed / 0 failed、テストサマリ 33.968s）、`make e2e-app` green（macOS `.app` リリースビルド・Info.plist / 同梱 OCR・超解像モデル検証）。全 10 件 DONE・アーカイブ済み。

## 積み残しセクション

- [2026-12-27-01-refactor-layer2-job-session-seam.md](2026-12-27-01-refactor-layer2-job-session-seam.md) — Layer 2 `apply_layer2_pages` の `Layer2Job` / `Layer2PageSession` / `Layer2RenderPlan` 分離と `enhance/apply.rs` 抽出（次ラウンド候補）
- [2026-12-27-02-refactor-gui-app-workflow-modules.md](2026-12-27-02-refactor-gui-app-workflow-modules.md) — `gui/dist/app.js` の主要ワークフロー（レポート・湾曲オーバーレイ・プレビューズーム/レイアウト）の機能別 ES モジュール抽出（次ラウンド候補）
- [2026-12-27-03-refactor-gui-tauri-main-modules.md](2026-12-27-03-refactor-gui-tauri-main-modules.md) — `gui/src-tauri/src/main.rs` の DTO・エラー整形・単体テストの責務別モジュール分離（次ラウンド候補）
- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `2026-12-04-02-backlog-windows-code-signing.md` は `ON HOLD` 継続（オーナー判断待ち）

## 台帳送りと再検討トリガー

- なし（検出候補 9 件とオーナー追加の Code Scanning 3 件を 10 PBI として処理）。
- 次回再検討トリガー: Layer 2 に新フィルタ/進捗/テレメトリを追加するとき、または `apply_layer2_pages` に引数を追加するとき。
