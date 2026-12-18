# バックログ台帳: スキャン清書（無劣化幾何クリーンアップ＋オプトイン背景白地化）と GUI 投機実行（2026-12-18）

出所: ScanTailor 6 工程の再構成に基づくスキャン清書（Layer 1 無劣化幾何＋Layer 2 オプトイン背景白地化）と GUI 投機実行の[概要設計書](../docs/superpowers/specs/2026-12-18-scan-cleanup-speculative-design.md)および[詳細設計書](../docs/superpowers/specs/2026-12-18-scan-cleanup-speculative-detailed-design.md)を垂直スライス 7 件に分割し、RICE 採点したラウンド。

## 準備作業（フェーズ 0 既実装確認）

着手前に現行コードベースをキーワード検索（`clean`, `deskew`, `whiten`, `despeckle`, `adaptive_gutter`, `speculative`）およびモジュール精読で確認した事実は以下のとおり。

- `src/clean/` および `src/speculative.rs`、ならびに `--clean` / `--deskew` / `--crop-border` / `--unify-margins` / `--whiten` / `--despeckle` / `--adaptive-gutter` / `--auto-rotate` 相当の機能・CLI フラグ・GUI 設定項目は未実装である。
- 再利用可能な既存基盤を確認済み:
  - `src/geometry.rs`: `PdfRect`, `Rotation`（`0/90/180/270`）, `split_visual_left_right`
  - `src/detector/direction.rs` / `image.rs`: `analyze_writing_direction_vote`, `analyze_grayscale_gutter`, `rgba_premul_to_grayscale_on_white`
  - `src/pdf_text/coords.rs`: `/Rotate` 4 方向 × 非ゼロ原点 `CropBox` の座標変換規約
  - `src/redact/`: `redact_pages`, `fax` クレートを用いた CCITT G4 デコード/エンコード, `cleanup::reachable_objects`
  - `src/ocr/render.rs` & `src/pipeline.rs`: `hayro` によるページ別ラスタライズと OCR・透明テキスト埋込パイプライン
  - `src/json_contract.rs`: camelCase DTO 単一定義から CLI 用 snake_case JSON への自動変換
  - `gui/src-tauri/src/main.rs` & `gui/dist/settings.js`: `inspect_pdf_file`, `process_batch`, `DEFAULT_OPTIONS`

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`（対象利用者・実スキャン PDF 到達率）、`Impact = 1（中）/ 2（大）/ 3（最大・中核価値）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-18-01-feat-scan-cleanup-spike.md](archive/2026-12-18-01-feat-scan-cleanup-spike.md)（DONE・[調査メモ](2026-12-18-01-scan-cleanup-spike-results.md)） | 10（全後続 PBI の閾値・メモリ上限の土台） | 2（大：手戻り・誤切除防止） | 0.95 | 1 | **19.0** | なし（先頭必須） |
| 2 | [2026-12-18-02-feat-orientation-and-adaptive-gutter.md](archive/2026-12-18-02-feat-orientation-and-adaptive-gutter.md)（DONE） | 7（回転混在・ノドずれ PDF 利用者） | 2（大：前段向き統一＋ノド切れ解消） | 0.90 | 2 | **6.3** | PBI-01 |
| 3 | [2026-12-18-03-feat-lossless-deskew-border-margins.md](archive/2026-12-18-03-feat-lossless-deskew-border-margins.md)（DONE） | 9（黒枠・傾き・余白不揃いに悩むほぼ全員） | 3（最大：完全無劣化 Layer 1 中核価値） | 0.85 | 4 | **5.7** | PBI-01, PBI-02 |
| 4 | [2026-12-18-04-feat-background-whitening-color-gray.md](archive/2026-12-18-04-feat-background-whitening-color-gray.md)（DONE） | 9（印刷・iPad 向け白地化を求めるほぼ全員） | 3（最大：地図・赤字保護付き白地化） | 0.80 | 4 | **5.4** | PBI-03 |
| 5 | [2026-12-18-05-feat-mono-ccitt-despeckle-overrides.md](archive/2026-12-18-05-feat-mono-ccitt-despeckle-overrides.md)（DONE） | 6（白黒軽量化・ゴミ除去・ページ個別指定） | 2（大：CCITT G4 超軽量化＋精密制御） | 0.85 | 2 | **5.1** | PBI-04 |
| 6 | [2026-12-18-06-feat-gui-scan-cleanup-preview-overrides.md](archive/2026-12-18-06-feat-gui-scan-cleanup-preview-overrides.md)（DONE） | 8（デスクトップ GUI 利用者全般） | 3（最大：目視確認＋失敗ページ手直し） | 0.85 | 4 | **5.1** | PBI-03, PBI-04, PBI-05 |
| 7 | [2026-12-18-07-feat-gui-speculative-execution.md](archive/2026-12-18-07-feat-gui-speculative-execution.md)（DONE） | 8（GUI で AUTO 即実行する利用者） | 2（大：実行待ち時間短縮・プレビュー高速化） | 0.85 | 3 | **4.5** | PBI-06 |

## 実行順（最終）

**01（DONE） → 02（DONE） → 03（DONE） → 04（DONE） → 05（DONE） → 06（DONE） → 07（DONE）**

- 純 RICE 降順そのものが依存関係とも一致している（PBI-05 と PBI-06 は同点 `5.1` だが、`tests/architecture_guard.rs` の CLI-first パリティ不変条件 I5/I6 により CLI フラグとコア実装を先に確定させるため `05 → 06` とする）。
- いずれの PBI も前段の型定義・パイプライン境界・CLI 契約の上に積み上がるため、原則直列 1 本ずつ実装し、各 PBI 完了ごとに `make ci`（`fmt` / `clippy -D warnings` / 全テスト / `cli_help_parity` / `docs_site` / `architecture_guard` / E2E）を全緑にして PR マージする。

## 依存マップとファイル所有権

- **PBI-01（Phase 0 スパイク）**: `pbi/2026-12-18-01-scan-cleanup-spike-results.md`（調査記録のみ、本体コード変更なし）
- **PBI-02（Phase 1a 向き修正＋適応ノド分割）**: `src/clean/mod.rs`（初期型・`orientation` 関連設定）, `src/clean/orientation.rs`, `src/geometry.rs`, `src/detector/image.rs`, `src/detector/mod.rs`, `src/splitter.rs`, `src/cli.rs`, `src/error.rs`, `README.md`, `docs/**/cli.html`
- **PBI-03（Phase 1b 無劣化 Layer 1）**: `src/clean/{mod,deskew,border,compose}.rs`, `src/lib.rs`, `src/splitter.rs`, `src/pipeline.rs`, `src/cli.rs`, `src/main.rs`, `src/preview.rs`, `tests/architecture_guard.rs`, `tests/e2e_cli.rs`, `README.md`, `docs/**`
- **PBI-04（Phase 2a Layer 2 白地化 `auto`/`gray`）**: `Cargo.toml`, `Cargo.lock`, `src/clean/{mod,enhance,encode}.rs`, `src/redact/cleanup.rs`（到達性走査の共有化）, `src/cli.rs`, `src/main.rs`, `src/error.rs`, `README.md`, `docs/**`
- **PBI-05（Phase 2b `mono` CCITT G4＋デスペックル＋ページ上書き）**: `src/clean/{mod,enhance,encode}.rs`, `src/cli.rs`, `src/error.rs`, `tests/architecture_guard.rs`, `README.md`, `docs/**`
- **PBI-06（Phase 3 GUI 清書統合）**: `gui/src-tauri/src/main.rs`, `gui/dist/{index.html,styles.css,app.js,settings.js,clean_controls.js}`, `gui/tests/*.test.mjs`, `docs/**/guide.html`
- **PBI-07（Phase 4 GUI 投機実行）**: `src/speculative.rs`, `src/lib.rs`, `src/splitter.rs`（キャンセル対応）, `src/clean/mod.rs`（キャンセル対応）, `gui/src-tauri/src/main.rs`, `gui/dist/{app.js,queue.js}`, `gui/tests/*.test.mjs`

## 設計ドキュメント参照

- 概要設計: [2026-12-18-scan-cleanup-speculative-design.md](../docs/superpowers/specs/2026-12-18-scan-cleanup-speculative-design.md)
- 詳細設計: [2026-12-18-scan-cleanup-speculative-detailed-design.md](../docs/superpowers/specs/2026-12-18-scan-cleanup-speculative-detailed-design.md)

## 台帳送りと再検討トリガー

- **書籍見開きの湾曲補正（Dewarping）**: 本設計では非目標。平面スキャンではない書籍の歪み需要が高まった場合に別ラウンドでスパイク起票する。
- **180° 上下反転の自動判定**: 誤回転リスク回避のため本ラウンドでは手動上書きのみ。OCR 文字向き判定の信頼性が十分になった段階で再評価する。
- **既存バックログ**: `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `02`（`ON HOLD` 継続）、`pbi/2026-12-15-02-feat-redact-hidden-half.md` の Slice 2/3（本ラウンドと独立して別管理）。
