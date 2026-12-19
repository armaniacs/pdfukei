# バックログ台帳: 書籍・撮影ページ湾曲補正（Dewarping）ラウンド（2026-12-18）

出所: Graphic Design Stack Exchange #30948 で評価された ScanTailor 型の湾曲補正体験（全自動推定＋青い格子メッシュによる手動微調整）を、`pdfukei` の不変条件とライセンス方針に合わせて設計したラウンド。対象は「複合機・ブック/オーバーヘッドスキャナの見開きノド湾曲（縦書き/横書き日本語混在）」および「スマホ・カメラ撮影の書籍/プリント（台形パース＋湾曲）」の双方。

## 設計方針とライセンス・不変条件

- **採用アプローチ（案 A）**: 純 Rust「円筒曲面モデル（上下 3 次スプライン＋左右射影境界＋奥行き係数＋弧長展開）」＋ GUI 青い格子メッシュ手動調整＋ CLI パリティ（将来の ONNX 推定器追加を見据えた `DewarpEstimator` トレイト拡張口つき）。
- **Apache-2.0 クリーンルーム厳守**: `scantailor/scantailor` および ScanTailor Advanced 等のフォークは **GPLv3** であり、`pdfukei` は **Apache-2.0** である。**ScanTailor のソースコードの流用・移植・参照コピーは一切禁止**とし、幾何学原理・論文数式に基づく完全クリーンルーム実装のみを許可する。
- **I1（既定無劣化・ページ単位無劣化フォールバック）**: `--dewarp` / `--dewarp-mesh` 未指定時は従来通りバイト完全一致。`--dewarp` 単独指定時でも、曲率・歪みがしきい値未満の平坦ページは再エンコードせず無劣化のまま保持する。
- **I3（ピュア Rust）・I4（ゼロビルド GUI）・I5（コア共有）・I6（CLI-first パリティ）・I7（ネットワーク境界）**: 外部 PDF ライブラリ・原生 ONNX ランタイム・JS バンドラ・新規ネットワーク送信は導入しない。

## 準備作業（フェーズ 0 既実装確認）

着手前に現行コードベースをキーワード検索（`grep -rn -iE "dewarp|cylindr|coons|curvat|spline" src/ gui/src-tauri/src/ gui/dist/`）および関連ファイル精読で確認した事実は以下のとおり。

- 検索結果は **0 件（未実装）**。`src/clean/`（Layer 1 幾何清書・Layer 2 背景白地化）は実装済みだが、`--dewarp` 系の湾曲補正コード・CLI フラグ・GUI 設定は存在しない。
- [2026-12-18-00-backlog-scan-cleanup-speculative.md](2026-12-18-00-backlog-scan-cleanup-speculative.md) の台帳送り項目として「書籍見開きの湾曲補正（Dewarping）は非目標。需要が高まった場合に別ラウンドでスパイク起票する」と記録済み。
- 再利用可能な既存基盤を確認済み:
  - `src/clean/mod.rs`: `CleanOptions`（`fingerprint` 網羅分解）, `PageCleanOverride`, `CleanPageDto`, `CleanSummaryDto`, `CleanSkipReason`（`Annotations` / `UserOverride` / `UserUnit`）, `NormalizedRect`
  - `src/clean/compose.rs` & `src/clean/enhance.rs`: Layer 1 Form XObject 合成・Layer 2 単一パス `hayro` ラスタライズ（`MAX_RENDER_LONG_SIDE_PX = 4200.0`）・`whiten_rgb_in_place`・`despeckle_rgb_in_place`・`replace_page_with_image`・未到達オブジェクト掃除
  - `src/detector/direction.rs`: `analyze_writing_direction_vote`（縦書き・横書き書字方向ヒント）
  - `src/splitter.rs`, `src/preview.rs`, `src/speculative.rs`: `OutputPageLayout`, `SpeculativeKey`（`preview_digest` / `options_digest`）, 協調キャンセル `AtomicBool`, LRU 256 MiB / 2 件キャッシュ
  - `gui/src-tauri/src/main.rs`, `gui/dist/settings.js`, `gui/dist/clean_controls.js`: `GuiCleanOptions`, `DEFAULT_CLEAN_OPTIONS`, `sanitizeCleanOptions`, `render_cleaned_page_preview`, DOM 非依存 ES Module テスト基盤（`Makefile` の `check:` で実行）
  - `Cargo.lock` に純 Rust の `nalgebra`・`imageproc`・`tract-onnx` が既に存在（`ort` 等の原生ランタイムは `tests/architecture_guard.rs` で禁止）。

## 検証コマンド

- lint / 構文 / JS テスト: `make check`
- ワークスペース単体・結合テスト: `make test`
- CLI / GUI E2E: `make e2e`
- 最終ゲート: `make ci`

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`（対象利用者・実 PDF 到達率）、`Impact = 1（中）/ 2（大）/ 3（最大・中核価値）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-18-30-feat-dewarp-spike.md](archive/2026-12-18-30-feat-dewarp-spike.md)（DONE・[調査メモ](2026-12-18-30-dewarp-spike-results.md)） | 10（全後続 PBI の数理・閾値・メモリ上限の土台） | 2（大：過補正・OOM・設計手戻り防止） | 0.95 | 1 | **19.0** | なし（先頭必須） |
| 2 | [2026-12-18-31-feat-dewarp-core-and-manual-mesh-cli.md](archive/2026-12-18-31-feat-dewarp-core-and-manual-mesh-cli.md)（DONE・5 SP） | 8（撮影歪み・強ノド湾曲補正＋全後続の共通基盤） | 3（最大：円筒曲面展開＋CLI 手動メッシュ） | 0.85 | 3 | **6.8** | PBI-30 |
| 3 | [2026-12-18-32-feat-dewarp-auto-curve-estimation.md](archive/2026-12-18-32-feat-dewarp-auto-curve-estimation.md)（DONE・8 SP） | 9（見開き・撮影 PDF を全自動補正したいほぼ全員） | 3（最大：自動推定＋平坦ページ無劣化保持） | 0.75 | 4 | **5.1** | PBI-31 |
| 4 | [2026-12-18-33-feat-gui-dewarp-mesh-editor.md](archive/2026-12-18-33-feat-gui-dewarp-mesh-editor.md)（DONE・8 SP） | 8（デスクトップ GUI で目視＋手動修正したい利用者） | 3（最大：青い格子メッシュ操作＋投機実行統合） | 0.85 | 4 | **5.1** | PBI-31, PBI-32 |

## 実行順（最終）

**30（DONE） → 31（DONE） → 32（DONE） → 33（DONE・アーカイブ済み）**

- `tests/architecture_guard.rs` の CLI-first パリティ不変条件（I5 / I6）に従い、コア・自動推定・CLI 契約（PBI-31 / 32）を先に確定させたうえで GUI メッシュ編集（PBI-33）を載せる。
- 各 PBI は前段の型・契約・校正値に依存するため直列 1 本ずつ実装し、各完了ごとに `make ci`（`fmt` / `clippy -D warnings` / 全テスト / `cli_help_parity` / `docs_site` / `architecture_guard` / E2E）を全緑にする。

## 完了記録

湾曲補正ラウンド（PBI-30〜33）はすべて DONE・アーカイブ済み。PBI-33 は Tauri GUI の青いメッシュ編集（ドラッグ中は SVG のみ 60fps 再描画、`pointerup` で 1 回だけ IPC）、出力ページ別 自動 / 手動 / オフ、`GuiCleanOptions` / `GuiCleanPageOverride` のコア変換、`estimate_dewarp_mesh` IPC、投機指紋の整合まで実装し、`make ci` と `make e2e-app` を全緑で通過した。

## 依存マップとファイル所有権

- **PBI-30（湾曲補正スパイク）**: `pbi/2026-12-18-30-dewarp-spike-results.md`（調査記録のみ、本体コード変更なし）
- **PBI-31（円筒曲面コア＋手動メッシュ CLI）**: `src/clean/dewarp/{mod,model,resample}.rs`, `src/clean/{mod,compose,enhance}.rs`, `src/splitter.rs`, `src/preview.rs`, `src/cli.rs`, `src/error.rs`, `tests/architecture_guard.rs`, `tests/e2e_cli.rs`, `README.md`, `docs/**/cli.html`, `CHANGELOG.md`
- **PBI-32（湾曲自動推定＋平坦ページ無劣化フォールバック）**: `src/clean/dewarp/{mod,trace}.rs`, `src/clean/{mod,enhance}.rs`, `src/cli.rs`, `src/main.rs`, `src/error.rs`, `tests/architecture_guard.rs`, `tests/e2e_cli.rs`, `README.md`, `docs/**/cli.html`, `CHANGELOG.md`
- **PBI-33（GUI 青い曲面メッシュ編集＋投機実行統合）**: `gui/src-tauri/src/main.rs`, `gui/dist/{settings.js,clean_controls.js,dewarp_mesh.js,index.html,styles.css,app.js}`, `gui/tests/{settings,clean_controls,dewarp_mesh,speculative}.test.mjs`, `src/speculative.rs`, `Makefile`, `docs/**/guide.html`, `CHANGELOG.md`

## 台帳送りと再検討トリガー

- **Apache-2.0 軽量 ONNX 湾曲推定器（`UVDoc` 等）の追加エンジン対応**: PBI-31 で用意する `DewarpEstimator` トレイト拡張口に対し、PBI-32 の幾何自動推定の実運用で「スマホ手持ち撮影の非円筒 3D しわ・複雑背景」の失敗率が無視できないと判明した場合に、`--dewarp-engine` と `tract-onnx` + モデルストア（SHA-256 検証）を扱う別ラウンドを起票する。
- **既存 `ON HOLD` バックログ**: `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `02` は従来どおり対象外。
