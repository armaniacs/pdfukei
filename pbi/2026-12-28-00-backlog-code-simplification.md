# バックログ台帳: コード簡素化ラウンド（2026-12-28）

出所: 2026-12-28 に `code-simplifier` 観点でリポジトリ全体（Rust 本体、GUI Tauri、GUI JS/CSS、スクリプト）を読み取り専用で調査した簡素化候補一覧。すべて挙動不変のリファクタリングとして垂直スライス化した。各 PBI は実コードの行・重複・未使用参照を確認済み。

## スコープと不変条件

- 既存 CLI/JSON 契約、公開・`pub(crate)` API シグネチャ、無劣化分割（`I1`）、純 Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI ファースト（`I6`）、ネットワーク境界（`I7`）を厳守する。
- 全 PBI は挙動不変リファクタリング。出力 PDF バイト、プレビュー PNG バイト、ログ文言、エラーバリアント/文言、DOM ID/class、設定 JSON キー、IPC 名・ペイロードを変更しない。
- 既存の `ON HOLD` PBI（`2026-12-04-01` / `02`）は触らない。
- 未追跡ディレクトリ `graphify-out/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`。GUI の JS/バックエンド変更を含む PBI は `make e2e-app` も実行する。

## RICE 表（実施予定順）

基準（`2026-12-27-00-backlog-graphify-structural-refactor.md` と統一）: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-28-03-refactor-rust-shared-simplification-helpers.md](archive/2026-12-28-03-refactor-rust-shared-simplification-helpers.md) | キャンセル判定・`CleanPageDto` 生成・dewarp 状態・境界定数の共有ヘルパ化 | 3 | 9 | 2 | 0.95 | 3.0 | **5.70** | なし（DONE・PR #164） |
| 2 | [2026-12-28-04-refactor-cli-pipeline-speculative-cleanup.md](archive/2026-12-28-04-refactor-cli-pipeline-speculative-cleanup.md) | `main`/`cli`/`pipeline`/`speculative`/`splitter` の重複・冗長コード整理 | 3 | 8 | 2 | 0.95 | 3.0 | **5.07** | なし（DONE・PR #166） |
| 3 | [2026-12-28-05-refactor-redact-jpeg-tree-simplification.md](archive/2026-12-28-05-refactor-redact-jpeg-tree-simplification.md) | `redact` の JPEG マーカー走査・画像 dispatch・CCITT/色空間整理 | 3 | 6 | 2 | 0.90 | 3.0 | **3.60** | なし（DONE・PR #163） |
| 4 | [2026-12-28-06-refactor-preview-ocr-pdftext-metadata-dedup.md](archive/2026-12-28-06-refactor-preview-ocr-pdftext-metadata-dedup.md) | `preview`/`ocr`/`pdf_text`/`metadata` の重複ヘルパ・薄いラッパ整理 | 4 | 7 | 2 | 0.90 | 4.0 | **3.15** | 03 完了後（DONE・PR #167） |
| 5 | [2026-12-28-07-refactor-gui-js-shared-helpers-dead-code-css.md](archive/2026-12-28-07-refactor-gui-js-shared-helpers-dead-code-css.md) | GUI JS 共通ヘルパ・デッドコード削除・CSS 重複宣言整理 | 2 | 6 | 1 | 0.95 | 2.0 | **2.85** | なし（DONE・PR #162） |
| 6 | [2026-12-28-08-refactor-gui-js-preview-workflow-simplification.md](archive/2026-12-28-08-refactor-gui-js-preview-workflow-simplification.md) | プレビュー 3 モード処理・レイアウト・清書/設定ハンドラの重複整理 | 5 | 8 | 2 | 0.85 | 5.0 | **2.72** | 07 とファイル所有権非重複（DONE・PR #168） |
| 7 | [2026-12-28-09-refactor-rust-numeric-component-primitives.md](archive/2026-12-28-09-refactor-rust-numeric-component-primitives.md) | ガウス消去・8 連結成分・輝度/クロマ・DPI 計算の共有プリミティブ化 | 5 | 7 | 2 | 0.85 | 5.0 | **2.38** | 03 完了後（DONE・PR #170） |
| 8 | [2026-12-28-10-refactor-gui-tauri-batch-main-simplification.md](archive/2026-12-28-10-refactor-gui-tauri-batch-main-simplification.md) | `process_single_file` 分割・Tauri `spawn_blocking`/進捗定型の共通化 | 5 | 7 | 2 | 0.85 | 5.0 | **2.38** | なし（DONE・PR #171） |
| 9 | [2026-12-28-11-refactor-scripts-duplication.md](archive/2026-12-28-11-refactor-scripts-duplication.md) | Python/シェル/スクリーンショットスクリプトの重複整理 | 2 | 4 | 1 | 0.95 | 2.0 | **1.90** | なし（DONE・PR #169） |
| 10 | [2026-12-28-12-refactor-test-pdf-fixture-helper.md](archive/2026-12-28-12-refactor-test-pdf-fixture-helper.md) | テストの PDF フィクスチャ生成ヘルパ共有化 | 2 | 4 | 1 | 0.90 | 2.0 | **1.80** | なし（DONE・PR #173） |
| 11 | [2026-12-28-13-refactor-ai-heuristic-provider-simplification.md](archive/2026-12-28-13-refactor-ai-heuristic-provider-simplification.md) | `ai/heuristic` の反復構造・元号/漢数字定数、provider/通信ログ整理 | 3 | 5 | 1 | 0.85 | 3.0 | **1.42** | なし（DONE・PR #172） |
| 12 | [2026-12-28-14-refactor-dense-function-splits.md](archive/2026-12-28-14-refactor-dense-function-splits.md) | `redact_page`・dewarp 輪郭/フィット・Layer 2 エンコード等の過密関数分割 | 5 | 6 | 1 | 0.85 | 5.0 | **1.02** | 03/05/09 完了後（DONE・PR #174） |

## 発見事項の網羅マッピング

| 発見事項 | PBI |
|---|---|
| キャンセル判定 9 箇所重複、`CleanPageDto` リテラル 7 箇所、`ResolvedPageDewarp` 4 箇所、`is_applied` 判定 6 箇所、`FULL_CONTENT_BOX`/境界閾値重複 | 03 |
| `main.rs` no-op `map_err`・dry-run 表示重複・提案二重実行・進捗 closure、`cli.rs` `to_split_options`、`pipeline.rs` backup 二重復元・薄いラッパ、`speculative.rs` 冗長削除・同一メソッド、`splitter.rs` 軸分岐・読み込み定型、I/O 読み込みヘルパ | 04 |
| JPEG マーカー走査 2 実装・可視ブロック再計算・dead binding、`redact/tree` dispatch 重複、`ccitt` 不要 clone、`raster` ColorSpace 再列挙 | 05 |
| `preview/render` コンストラクタ・ページ解決重複、sidecar 定数/エスケープ/commit/`is_numeric_grid`、engine `build_backend*`、`ocr/mod` 蓄積ループ、model_store 可用性/メッセージ重複、`pdf_text` coords/cmap/embed、`metadata` Info/XML 走査 | 06 |
| `isFiniteInRange`/basename 重複、`report.js` デッドコード、CSS ダイアログ/状態色重複 | 07 |
| `loadCurrentPagePreview` 3 分岐、`resetPreviewState`/`cancelPendingPreview`/`clearActivePreview`、cache ラッパ、`applyPreviewLayout`、`selectedOutputPageForState`/`clamp01`/`round6` 重複、`clean_controls` delete ブロック 7 連・未使用出力、`app.js` AI/分割オプションハンドラ定型・薄いラッパ | 08 |
| ガウス消去 3 箇所、8 連結 BFS 群、輝度式 10 箇所、chroma guard/blend 3 関数、DPI/長辺クランプ、`MAX_ANALYSIS_DIM_PX` 3 定義 | 09 |
| `process_single_file` 319 行・16 引数・キャッシュ復元 3 連・失敗処理 2 連、Tauri `spawn_blocking` 9 箇所、プレビュー 3 コマンド定型、超解像ダウンロード文言の replace 依存 | 10 |
| `sha256_file` 2 実装、`stage-ocr-models.py` 手書き引数解析、version awk 2 実装、スクリーンショット canvas 生成重複 | 11 |
| テスト PDF フィクスチャ生成の重複 | 12 |
| `heuristic` 漢数字テーブル/元号配列/`normalize_era_kanji`/`classify_category`、`ai/mod` provider アダプタ・エラー文重複、`openai_compat` 正規化/`call_once`/二重マスク、`comm_log` 単一ファイル書換重複 | 13 |
| `redact_page` 302 行、`try_extract_dark_surround` 268 行、`fit_and_evaluate_curves` 241 行、`encode_layer2_page` 124 行、`darken_ink_rgb_impl` 158 行 | 14 |

## 実行順と並列バッチ計画

純 RICE 順を基本とし、共有ファイルの競合を避けるため以下 3 バッチで実行する。

- **Batch 1**: 03 → 04 → 05（Rust コアの独立領域。ファイル所有権は概ね非重複）
- **Batch 2**: 07 / 08（GUI JS）、10（Tauri）、11（scripts）、12（tests）は並列可。06 は 03 完了後に実行（`ocr/mod.rs` と `clean` 系の共有のため）
- **Batch 3**: 09（03 完了後）、13（AI）、14（03/05/09 完了後）。14 は 03・05・09 が触るファイル（`redact/mod.rs`、`enhance/apply.rs`、`dewarp/trace/fit.rs` 等）に跨るため最後に置く。

## 実行結果

- **Wave 1（完了）**: 03 / 05 / 07 を並列 worktree で実装し、PR #162（07）→ #164（03）→ #163（05）の順で CI 全緑確認後に `main` へマージ。PR #163 は macOS ジョブのインフラキャンセルを 1 回再実行して全緑化。
- マージ後の `main`（`7c9ffc2`）で `RUSTC_WRAPPER="" make ci` を再実行し、Rust 822 passed / Node 265 passed / Python 20 passed を確認。
- Wave 1 の PBI ファイルは `pbi/archive/` へ移動済み。
- **Wave 2（完了）**: 04 / 06 / 08 を並列実装。PR #166（04）→ #168（08）の順で CI 全緑確認後に `main` へマージ。#167（06）は macOS ジョブを 1 回再実行した影響でマージが遅延し、Wave 3 の #169・#170 の後にマージ。
- **Wave 3（完了）**: 09 / 10 / 11 を並列実装。PR #169（11）→ #170（09）→ #171（10）の順で CI 全緑確認後に `main` へマージ。
- **Wave 4/5（完了）**: 13（PR #172）と 12（PR #173）をマージし、最後に 14（PR #174）をマージ。PR #174 は GitHub macOS runner のキュー待ち 15 分キャンセルが 3 回続いたが、復旧後の再実行で全緑を確認。最終マージは `a342058`（14 マージ時点の `main`）。
- 最終 `main`（`a342058`）で `RUSTC_WRAPPER="" make ci` を実行し、Rust 906 passed / 0 skipped（fmt / clippy / JS / Python / shell / JSON 検査含む）を確認。`make e2e-app` はビルド・バンドル検証までは成功したが、外部 Hugging Face の HTTP 502 により OCR モデルのステージングで失敗（コード起因ではない。各 GUI 変更 PR のワーカー実行時には `make e2e-app` 全緑を確認済み）。
- 全 12 PBI のファイルを `pbi/archive/` へ移動済み。

## 完了条件（ラウンド全体）

- 全 12 PBI が `pbi/archive/` へアーカイブされ、本台帳の RICE 表に DONE が反映されている。
- 各 PBI の受け入れ基準と DoD を満たし、`RUSTC_WRAPPER="" make ci`（GUI 変更分は `make e2e-app`）が全緑である。
- ユーザー向け挙動・CLI/JSON 契約・DOM/IPC・設定互換・PDF/PNG 出力バイトの不変がテストとレビューで確認されている。
