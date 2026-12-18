# バックログ台帳: スキャン清書・投機実行レビュー修正（2026-12-18）

出所: v0.9.8..`44c2be0` 差分に対する `/code-review`（2026-12-18 実施）で発見した Critical 8 件・Suggestion 10 件の全 18 指摘を PBI 化したラウンド。
前ラウンド（スキャン清書・GUI投機実行ラウンド 01〜07）はすべて DONE・アーカイブ済み。今回の候補は継続採番として `2026-12-18-08`〜`21` とする。

## 準備作業（フェーズ0 既実装確認）

- 機能キーワード・関数名・既存テスト・CLI オプション一覧をコード検索で確認済み。今回の 18 指摘はすべて現行 `main`（`44c2be0`）に未修正のまま存在することを確認した。
- 確認コマンド例:
  ```bash
  grep -rn "scale = (target_dpi / 72.0).clamp\|flat_dark_region\|decompressed_content()\|render_cached_preview\|estimate_result_bytes\|old_job.cancel.store\|chunks(width as usize)" src/clean/enhance.rs src/clean/compose.rs src/speculative.rs src/clean/encode.rs
  grep -rn "take_or_join\|unified_target_size\|render_split_document_pages_with_cancel\|single_kept" src/preview.rs src/splitter.rs src/clean/mod.rs gui/src-tauri/src/main.rs
  ```
- 既存テスト（`tests/clean_layer2.rs`, `tests/clean_mono_despeckle.rs`, `tests/clean_single_page_size.rs`, `tests/speculative.rs`, GUI テスト）には今回の不具合を固定するケースが存在しない（または単体テストが実描画寸法を見ていない）ことを確認した。
- 対象外: `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `02`（ON HOLD）、`pbi/2026-12-15-02-feat-redact-hidden-half.md`（別ラウンド）。

## RICE表（全候補・同一基準）

基準: Reach = 1〜10（対象利用者到達率）、Impact = 1（中）/ 2（大）/ 3（最大・中核価値）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-18-08-fix-clean-dpi-scale-cap.md](archive/2026-12-18-08-fix-clean-dpi-scale-cap.md)（DONE） | 9（白地化で解像度指定する利用者） | 3（最大：既定 300/最大 600 が実効 288 固定） | 1.0 | 1 | **27.0** | なし |
| 2 | [2026-12-18-11-fix-cached-preview-zero-page-panic.md](archive/2026-12-18-11-fix-cached-preview-zero-page-panic.md)（DONE） | 5（GUI プレビュー・API 呼出し） | 3（最大：debug panic / 不正ページ描画） | 1.0 | 1 | **15.0** | なし |
| 3 | [2026-12-18-12-fix-mono-flat-dark-and-zero-size-encode.md](archive/2026-12-18-12-fix-mono-flat-dark-and-zero-size-encode.md)（DONE） | 6（モノクロ/デスペックル利用者） | 2（大：暗部紙面の黒ベタ化・panic） | 0.9 | 1 | **10.8** | 08完了後（`enhance.rs`） |
| 4 | [2026-12-18-10-fix-clean-input-decompression-and-page-size-bounds.md](archive/2026-12-18-10-fix-clean-input-decompression-and-page-size-bounds.md)（DONE） | 6（異常 PDF・大判ページを扱う利用者） | 3（最大：OOM/DoS 防御） | 0.95 | 2 | **8.55** | 09完了後（`enhance.rs` / `compose.rs`） |
| 5 | [2026-12-18-09-fix-whiten-large-foreground-preservation.md](archive/2026-12-18-09-fix-whiten-large-foreground-preservation.md)（DONE） | 9（写真・地図を含むスキャン利用者） | 3（最大：全面写真・大面積地図の白飛び） | 0.85 | 3 | **7.65** | 08完了後（`enhance.rs`） |
| 6 | [2026-12-18-13-fix-speculative-cache-large-document-eviction.md](archive/2026-12-18-13-fix-speculative-cache-large-document-eviction.md) （DONE）| 8（大容量スキャン PDF の GUI 利用者） | 2（大：大容量でキャッシュ即追い出し） | 0.9 | 2 | **7.2** | 11完了後（`speculative.rs`） |
| 7 | [2026-12-18-15-fix-after-preview-cache-ocr-and-lock-contention.md](archive/2026-12-18-15-fix-after-preview-cache-ocr-and-lock-contention.md)（DONE） | 8（OCR 有効・After プレビュー利用者） | 2（大：キャッシュ未再利用・ロック競合） | 0.85 | 2 | **6.8** | 14完了後（`speculative.rs` / GUI） |
| 8 | [2026-12-18-14-fix-speculative-cancel-race-and-panic-hang.md](archive/2026-12-18-14-fix-speculative-cancel-race-and-panic-hang.md) （DONE）| 7（設定を素早く切り替える GUI 利用者） | 2（大：取り残し・永久待機） | 0.85 | 2 | **5.95** | 13完了後（`speculative.rs`） |
| 9 | [2026-12-18-16-fix-cancel-in-analysis-and-redaction.md](archive/2026-12-18-16-fix-cancel-in-analysis-and-redaction.md)（DONE） | 7（大容量 PDF のキャンセル利用者） | 2（大：解析・redaction 中の停止遅延） | 0.85 | 2 | **5.95** | なし（並列可） |
| 10 | [2026-12-18-17-fix-margin-median-excludes-skipped-pages.md](archive/2026-12-18-17-fix-margin-median-excludes-skipped-pages.md)（DONE） | 6（`--no-clean-pages`・`/Annots` 利用者） | 1（中：余白統一サイズの歪み） | 0.95 | 1 | **5.7** | 10完了後（`compose.rs`） |
| 11 | [2026-12-18-19-fix-gui-split-page-output-overrides.md](archive/2026-12-18-19-fix-gui-split-page-output-overrides.md)（DONE） | 7（GUI で分割ページを手直しする利用者） | 2（大：後半ページの上書き不能） | 0.8 | 2 | **5.6** | なし（並列可） |
| 12 | [2026-12-18-20-perf-repair-large-foreground-skip.md](archive/2026-12-18-20-perf-repair-large-foreground-skip.md)（DONE） | 6（大量ページを白地化する利用者） | 1（中：不要な曲面フィット演算） | 0.8 | 1 | **4.8** | 10完了後（`enhance.rs`） |
| 13 | [2026-12-18-18-fix-gui-cache-consumed-before-guards.md](archive/2026-12-18-18-fix-gui-cache-consumed-before-guards.md)（DONE） | 5（GUI バッチ利用者） | 1（中：失敗後の再試行で再計算） | 0.9 | 1 | **4.5** | 15完了後（GUI `main.rs`） |
| 14 | [2026-12-18-21-fix-layer1-form-page-attributes.md](archive/2026-12-18-21-fix-layer1-form-page-attributes.md)（DONE） | 3（`/Group`・`/UserUnit` 付き PDF 利用者） | 1（中：外観・寸法の暗黙変化） | 0.8 | 2 | **1.2** | 17完了後（`compose.rs`） |

## 実行順（最終）

**08 → 11 → 12 → 09 → 10 → 13 → 14 → 15 → 16 → 17 → 18 → 19 → 20 → 21**

RICE 降順を基本とし、同じファイルを共有する PBI は直列化する: `enhance.rs` は 08 → 12 → 09 → 10 → 20、`speculative.rs` は 11 → 13 → 14 → 15、`compose.rs` は 10 → 17 → 21、GUI `main.rs` は 15 → 18。16（splitter/orientation/detector/redact）と 19（GUI JS）は他のファイルと非重複のため並列実行可能。

## 発見事項 → PBI 対応表（全 18 件）

| レビュー区分 | 指摘内容 | 対応 PBI |
|---|---|---|
| Critical #1 | Layer 2 の scale 上限 4.0 による 288 DPI 張り付き | 08 |
| Critical #2 | 全面写真・大面積前景の白地化による白飛び | 09 |
| Critical #3 | Layer 1 の `/Contents` 無制限展開（デコンブリュージョン） | 10 |
| Critical #4 | 巨大 `/MediaBox` で長辺上限 4200/2048px が突破され OOM 可能 | 10 |
| Critical #5 | `render_cached_preview` の 0 ページ指定で減算 panic | 11 |
| Critical #6 | `mono` の `flat_dark_region` が低輝度紙面を黒ベタ化 | 12 |
| Critical #7 | 投機キャッシュの 4MB/ページ見積もりで大容量 PDF が即追い出し | 13 |
| Critical #8 | `schedule` のキャンセル済みジョブ取り残し・panic で永久待機 | 14 |
| Suggestion #1 | After プレビューの OCR 有効時キャッシュキー不一致 | 15 |
| Suggestion #2 | `render_cached_preview` の Mutex 保持中の全体シリアライズ | 15 |
| Suggestion #3 | `load_and_analyze`（向き・解析）と `redact_pages` のキャンセル未伝播 | 16 |
| Suggestion #4 | `unified_target_size` の中央値にスキップページを含む | 17 |
| Suggestion #5 | `take_or_join` 消費後に上書きガード等で失敗しキャッシュ喪失 | 18 |
| Suggestion #6 | GUI で 2 分割後半ページの出力ページ上書きに到達不能 | 19 |
| Suggestion #7 | `encode_ccitt_g4` の幅 0 で `chunks(0)` panic | 12 |
| Suggestion #8 | `repair_large_foreground` の全ページ 4 回曲面フィット性能 | 20 |
| Suggestion #9 | `flat_dark_region` 低輝度境界のテスト不足 | 12 |
| Suggestion #10 | Form XObject 化で `/Group`・`/UserUnit` 等ページ属性が失われる | 21 |

## 依存マップとファイル所有権

- **08**: `src/clean/enhance.rs`, `tests/clean_layer2.rs`, `CHANGELOG.md`
- **09**: `src/clean/enhance.rs`, `tests/clean_layer2.rs`（全面写真・大面積前景の追加テスト）, `CHANGELOG.md`
- **10**: `src/clean/compose.rs`, `src/clean/enhance.rs`, 新規/既存の境界テスト, `CHANGELOG.md`
- **11**: `src/speculative.rs`, `src/preview.rs`, `tests/speculative.rs`, GUI テスト
- **12**: `src/clean/enhance.rs`, `src/clean/encode.rs`, `tests/clean_mono_despeckle.rs`, `CHANGELOG.md`
- **13**: `src/speculative.rs`, `tests/speculative.rs`, `CHANGELOG.md`
- **14**: `src/speculative.rs`, `tests/speculative.rs`, `CHANGELOG.md`
- **15**: `src/speculative.rs`, `src/preview.rs`, `gui/src-tauri/src/main.rs`, `tests/speculative.rs`, GUI テスト
- **16**: `src/splitter.rs`, `src/clean/orientation.rs`, `src/detector/mod.rs`, `src/redact/mod.rs`, 関連テスト
- **17**: `src/clean/compose.rs`, `tests/clean_single_page_size.rs` または新規テスト
- **18**: `gui/src-tauri/src/main.rs`, `src/speculative.rs`（必要なら補助 API）, GUI テスト
- **19**: `gui/dist/clean_controls.js`, `gui/dist/app.js`, `gui/dist/index.html`, `gui/dist/styles.css`, `gui/tests/clean_controls.test.mjs`, `docs/guide.html`, `docs/en/guide.html`, `CHANGELOG.md`
- **20**: `src/clean/enhance.rs`, 単体/統合テスト, `CHANGELOG.md`
- **21**: `src/clean/compose.rs`, `tests/integration_test.rs` または新規テスト, `CHANGELOG.md`

## 台帳送りと再検討トリガー

- 署名関連（`pbi/2026-12-04-01` / `02`）は `ON HOLD` 継続。
- `pbi/2026-12-15-02-feat-redact-hidden-half.md` の Slice 2/3 は今回の対象外（今回の redact 関連はキャンセル検査のみ）。
- 10 の展開上限値・巨大ページの扱い、09 の用紙信頼度フォールバック閾値、12 の平坦暗部保護条件は実装時にテストデータで校正し、詳細設計書またはコードコメントへ根拠を残すこと。
- 21 で `/UserUnit` をサポートしない判断をした場合は、明示スキップ理由とドキュメント記載を必須とする。

## 積み残しセクション

なし（レビューで発見した全 18 指摘を 14 PBI で網羅）。
