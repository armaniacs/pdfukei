# バックログ台帳: 大局的コード改善ラウンド5（2026-12-28）

出所: 2026-12-28 に `holistic-code-review`（DRY / SoC（モジュール設計と関心事の分離）/ 拡張性 / 堅牢性・セキュリティ・リソース の 4 観点をサブエージェント並列レビュー）で抽出した改善テーマ TOP 5 + 積み残し 3 件。各テーマは graphify による構造把握と実コード裏取り（file:line）済み。レビュー詳細キャッシュは `.holistic-review-tmp/`（gitignore 済み・`make clean` 対象）。

## スコープと不変条件

- 無劣化クロップ分割（I1）/ ピュア Rust（I3）/ ゼロビルド GUI（I4）/ CLI・GUI コアロジック共有（I5）/ CLI ファースト（I6）/ ネットワーク境界（I7）を厳守する。
- fix 型 PBI は「新失敗モードの追加」のみ可（正常系・既存契約は不変）。test 型は実行時コード変更禁止。refactor 型は byte-identical。
- CLI/JSON 契約、出力 PDF バイト、プレビュー PNG バイト、エラー文言（panic 新設を除く）、ログ文言、DOM ID/class、設定 JSON キー、IPC 名を変更しない。
- 既存の `ON HOLD` PBI（`2026-12-04-01` / `02`）は触らない。
- 未追跡・gitignore 対象の `graphify-out/` と `.holistic-review-tmp/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`。GUI（gui/dist・gui/src-tauri）変更を含む PBI は `make e2e-app` も実行する。
- 過去台帳の再検討トリガーは未発火を確認済み: 行数トリガー 4 ファイル（`src/clean/mod.rs` 842 / `src/cli.rs` 903 / `src/ocr/sidecar.rs` 765 / `src/clean/compose.rs` 54 行、いずれも非テスト行数）は 1,100 行未満、`src/ai/heuristic.rs` は仕様変更なし、テストモノリス 4 ファイルは関連改修待ち。

## RICE 表（実行順）

基準（従来ラウンドと統一）: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 実行バッチ |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-28-15-fix-batch-panic-containment.md](archive/2026-12-28-15-fix-batch-panic-containment.md) | バッチパイプラインへの panic 閉じ込め適用（CLI per-file + GUI `process_single_file`） | 3 | 7 | 3 | 0.8 | 3.0 | **5.60** | Batch 1（DONE） |
| 2 | [2026-12-28-16-fix-gui-log-dom-cap.md](archive/2026-12-28-16-fix-gui-log-dom-cap.md) | GUI ログ DOM の cap とバッチ完了ループの一括追加最適化 | 2 | 5 | 2 | 1.0 | 2.0 | **5.00** | Batch 1（DONE） |
| 3 | [2026-12-28-17-test-option-bounds-parity-guard.md](archive/2026-12-28-17-test-option-bounds-parity-guard.md) | オプション値域・既定値のクロス言語パリティ Guard（JSON フィクスチャ方式） | 2 | 5 | 1 | 1.0 | 2.0 | **2.50** | Batch 1（DONE） |
| 4 | [2026-12-28-18-refactor-output-policy-module.md](archive/2026-12-28-18-refactor-output-policy-module.md) | 出力ポリシーの中立モジュール分離と依存方向の正常化 | 3 | 6 | 2 | 0.8 | 3.0 | **3.20** | Batch 2（DONE） |
| 5 | [2026-12-28-19-refactor-metadata-submodules.md](archive/2026-12-28-19-refactor-metadata-submodules.md) | `metadata/` サブモジュール化（info / xmp / os_attrs・純移動） | 2 | 4 | 1 | 1.0 | 2.0 | **2.00** | Batch 2（DONE） |
| 6 | [2026-12-28-20-refactor-cli-report-render-aggregation.md](archive/2026-12-28-20-refactor-cli-report-render-aggregation.md) | CLI レポート組立（Text/JSON）の render 集約 | 3 | 4 | 1 | 0.8 | 3.0 | **1.07** | Batch 3（DONE） |
| 7 | [2026-12-28-21-refactor-gui-batch-stage-enum.md](archive/2026-12-28-21-refactor-gui-batch-stage-enum.md) | GUI batch stage 語彙の enum 化 + `page_actions` 構造化 | 3 | 4 | 1 | 0.8 | 3.0 | **1.07** | Batch 3（DONE） |

## 実行順と並列バッチ計画（RICE 順からの逸脱理由）

- **Batch 1（並列 3 件・ファイル非重複）**: 15（panic 閉じ込め）/ 16（DOM cap）/ 17（値パリティ Guard）。17 は RICE 順位 4 だが、順位 3 の 18 が 15 と `src/main.rs`・`gui/src-tauri/src/batch.rs` 隣接のため Batch 2 へ回送された結果、Batch 1 に先行配置。Quick Win（16・17）を 15 と同時に消化する。
- **Batch 2（並列 2 件）**: 18（出力ポリシー分離）/ 19（metadata 分割）。18 は 15 完了後（`src/main.rs`・`gui/src-tauri/src/batch.rs` 重複回避）。19 は他 PBI と `src/metadata*複。
- **Batch （並列 2 件）**: 20（render 集約）/ 21（stage enum 化）。20 は 15・18 完了後（`src/main.rs`・`src/cli.rs` 重複回避）。21 は 15 完了後（`gui/src-tauri/src/batch.rs` 重複回避）で、20 とはファイル非重複のため並列可。
- 台帳送り: 下記「台帳送りと再検討トリガー」参照。

## 発見事項の網羅マッピング

| 発見事項（レビュー観点） | PBI |
|---|---|
| panic 閉じ込めが speculative 層のみ・CLI/GUI バッチで欠落（堅牢性テーマ1） | 15 |
| `appendLog` DOM 子上限なし・`recentErrors` のみ cap・append 毎 forced reflow（堅牢性テーマ2） | 16 |
| GUI オプション既定値・値域のクロス言語二重 SSOT、min/max/既定値は Guard 未カバー（SoC テーマ3） | 17 |
| `cli.rs` への依存逆転（pipeline・ai・GUI 3 ファイル）、出力ポリシーの居住地（SoC テーマ2） | 18 |
| `metadata.rs` の 3 変更理由（/Info・XMP 文字列手術・OS xattr）（拡張性テーマ2） | 19 |
| CLI レポート Text/JSON 組立の `run_batch` ループ内散在・6〜8 箇所の追加コスト（拡張性テーマ1） | 20 |
| batch stage 語彙の `&'static str` 契約・`format_log` 表示文字列の JS 再解析（SoC テーマ1） | 21 |
| AI プロバイダ名語彙の 4 面重複・エイリアス揺れ（DRY テーマ1・RICE 0.50） | 台帳送り |

## 台帳送りと再検討トリガー

- **AI プロバイダ名語彙の 4 面重複・エイリアス揺れ**（DRY 観点テーマ1・RICE 0.50・順位 8）: `src/ai/mod.rs:154-165` / `src/cli.rs:451-463` / `gui/src-tauri/src/dto.rs:397-407` / `gui/dist/ai_metadata.js:39`。GUI Rust は `openai_compat`/`openai` も受理するが CLI・JS は `openai-compat` のみと揺れが実在。**再検討トリガー: AI プロバイダの追加または改名時**。解法候補は core SSOT（`AiProvider::parse_user_code` + `ALL_CODES`）＋面別ガード、またはガードテストによる揺れの可視化と受容（裁定事項を含む）。
- **単一ファイル提案フローの stage 語彙と batch 語彙の不一致**（`gui/src-tauri/src/ai.rs` の "ocr_model" 等 vs batch の "model"）: **再検討トリガー: 提案フロー進捗表示の改修時**（PBI 21 で batch 語彙を enum 化した後、統一可否を再評価）。

## 積み残しセクション

なし（TOP 5 + 積み残し 3 のうち 7 件を候補化、1 件を台帳送り。出力制限による取りこぼしなし）。

## 実行結果

### Batch 1（完了・2026-12-28）
- **15（DONE・`cf43a6c`）**: `src/panic_guard.rs` 新設（`panic_payload_message` 抽出・`with_panic_contained` / `catch_panic`）＋ `PdfukeiError::Panic` 追加。CLI per-file・単一入力、GUI `process_single_file` を包囲し既存 per-file エラー経路へ合流。CLI panic 注入テスト 2 件を含む。
- **16（DONE・`2f5861b`）**: `appendLog` に DOM 上限 2,000 行（`LOG_DOM_MAX_LINES`）、バッチ完了ループを DocumentFragment 化。純粋関数 `collectLogOverflow` + `gui/tests/log-cap.test.mjs` 9 件追加。
- **17（DONE・`1fd6f50`）**: `tests/fixtures/option_bounds.json` 固定スナップショット＋Rust ガード 6 テスト＋JS 2 テスト。`cleanDpi.max` 逸脱による両側検知の負の検証込み。
- バッチ境界検証: `RUSTC_WRAPPER="" make ci` 全緑（920 tests passed）＋ `make e2e-app` 全緑。関連コミット: `cf43a6c` / `2f5861b` / `1fd6f50`（+ `34330a9` chore、`a94c2a6` docs）。

### Batch 2（完了・2026-12-28）
- **18（DONE・`92e019e`）**: `src/output_policy.rs` 新設＋互換 re-export、`From<CliAiProvider>` を cli 側へ移設。`pipeline`・`ai`・`gui` の cli 依存 0 件（grep 測定）、`cli.rs` 非テスト 905 → 743 行。
- **19（DONE・`dcb3909`）**: `metadata.rs` を `metadata/{mod,info,xmp,os_attrs}.rs` へ純移動。共有 /Info ヘルパは可視性維持のため `mod.rs` に配置。
- バッチ境界検証: `RUSTC_WRAPPER="" make ci` 全緑（921 tests passed）。

### Batch 3（完了・2026-12-28）
- **20（DONE・`b4cbcbf`）**: `src/report.rs` 新設（中間 struct + `render_report` の format match 1 箇所集約）。golden 11 テストを pin 先行 → byte-identical 確認。`main.rs` −547 / +121 行。
- **21（DONE・`a51833d`）**: `BatchStage` enum 化（IPC 文字列値不変）＋ `FileProcessResult.page_actions` 構造化。JS↔Rust 語彙一致ガード（`gui/tests/batch_stage_boundary.test.mjs`）を負の検証込みで追加。

### 最終ゲート（全バッチ完了後）
- `RUSTC_WRAPPER="" make ci`: 全緑（**940 tests passed**・fmt / clippy `-D warnings` / node --test / bash -n / py_compile / unittest / JSON / Rust 全テスト含む）
- `make e2e-app`: 全緑（GUI E2E・バンドル検証含む）
- バッチ内境界で見つかった失敗: なし（`cargo fmt` のみ統合側で 1 回適用）
