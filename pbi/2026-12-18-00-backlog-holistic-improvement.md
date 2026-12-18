# バックログ台帳: 大局的コード改善ラウンド（2026-12-18）

出所: コードベース全体に対する `holistic-code-review`（2026-12-18 実施）。DRY / SoC / 拡張性 / 堅牢性・検証リソースの4観点で改善テーマ TOP 5 と候補6件を抽出し、RICE 採点のうえユーザー確認済みの最終順位を確定したラウンド。

前ラウンド（スキャン清書レビュー修正 08〜21）はすべて DONE・アーカイブ済み。同日の継続採番として新規 PBI は `2026-12-18-22`〜`27` とする。進行中 PBI `2026-12-15-02-feat-redact-hidden-half.md` の残り Slice 2/3 は候補 0a / 0b として本ラウンドの最優先に含める（ユーザー確認済み）。

## 検証コマンド（フェーズ0）

- 型検査: 独立コマンドなし（`cargo check` は clippy/build に内包）
- lint: `make check`（fmt check / `clippy --workspace --all-targets -- -D warnings` / JS・shell・Python 構文・テスト）
- テスト: `make test`（`cargo test --workspace`）
- E2E: `make e2e`（`make e2e-cli` + `make e2e-gui`）
- ビルド: `scripts/build-macos-app.sh`（`cargo build --release -p pdfukei-gui` + `.app` 組み立て + OCR モデル staging）
- 最終ゲート: `RUSTC_WRAPPER="" make ci`

## フェーズ0 補足

- PBI 運用: `pbi/`、アーカイブ `pbi/archive/`。既存アーカイブとの重複ファイルなし。
- 全体把握ツール: `graphify-out/` 等はなし。grep / Read で実コードと行番号を確認。
- 進行中 PBI: `pbi/2026-12-15-02-feat-redact-hidden-half.md`（Slice 1 実装済み、Slice 2/3 未着手。チェックボックスと実装状態は整合しており DoD 反映漏れではない）。
- 着手禁止ゲート: `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md`、`pbi/2026-12-04-02-backlog-windows-code-signing.md`（ON HOLD のため対象外）。
- レビュー時の実測: ローカル `make ci` は1回 267〜342 秒。うち `tests/e2e_ai_metadata.rs` の実機 Apple テスト 85.05 秒、`tests/e2e_ai_provider.rs` の実機 Apple テスト 122.80 秒で約208秒を占めていた（CPU 時間は合計約15秒）。

## RICE表（全候補・同一基準）

基準: Reach = 1〜10（保守・利用者への到達/頻度）、Impact = 1（中）/ 2（大）/ 3（最大・実害/中核）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存・備考 |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-15-02 Slice2（完了・アーカイブ）](archive/2026-12-15-02-feat-redact-hidden-half.md) | 4 | 3 | 0.8 | 5 | 1.92 | 既存継続PBIのSlice2。ユーザー指定で最優先・DONE | 4 | 3 | 0.8 | 5 | 1.92 | 既存継続PBI。実在サンプルB必須。ユーザー指定で最優先 |
| 2 | Slice3 分割先: [PBI-28](archive/2026-12-18-28-feat-redact-hidden-additional-formats.md)（技術検証メモ: [2026-12-18-28-redact-hidden-formats-verification.md](2026-12-18-28-redact-hidden-formats-verification.md)） / [PBI-29](archive/2026-12-18-29-fix-redact-hidden-text-and-metadata-leaks.md)（**DONE**） | 4 | 3 | 0.5 | 5 | 1.20 | 2026-12-18 に分割・実装完了 |
| 3 | [2026-12-18-22-test-decouple-real-apple-e2e.md](archive/2026-12-18-22-test-decouple-real-apple-e2e.md)（DONE） | 9 | 2 | 0.9 | 1 | **16.20** | なし。実機 Apple E2E の決定論化・opt-in 化 |
| 4 | [2026-12-18-23-fix-preview-layer2-redact-text-summary.md](archive/2026-12-18-23-fix-preview-layer2-redact-text-summary.md)（DONE） | 6 | 2 | 0.95 | 1 | **11.40** | なし。preview の Layer2/redaction 条件差分修正 |
| 5 | [2026-12-18-24-refactor-ocr-local-readiness-seam.md](archive/2026-12-18-24-refactor-ocr-local-readiness-seam.md)（DONE） | 4 | 2 | 0.9 | 1 | **7.20** | なし。OCR ローカル準備判定を EngineDescriptor へ |
| 6 | [2026-12-18-25-refactor-option-schema-ssot.md](archive/2026-12-18-25-refactor-option-schema-ssot.md)（DONE） | 8 | 2 | 0.8 | 3 | **4.27** | なし。オプションスキーマ・投機指紋の SSOT 化 |
| 7 | [2026-12-18-26-refactor-output-page-plan.md](archive/2026-12-18-26-refactor-output-page-plan.md)（DONE） | 7 | 2 | 0.8 | 3 | **3.73** | PBI-23 完了後（preview/splitter の出力ページ計画を共通化） |
| 8 | [2026-12-18-27-refactor-shared-file-transaction-pipeline.md](archive/2026-12-18-27-refactor-shared-file-transaction-pipeline.md)（DONE） | 8 | 2 | 0.9 | 5 | **2.88** | PBI-25/26 後推奨（CLI/GUI 1ファイル処理トランザクションの抽出） |

## 実行順（最終）

**既存 Slice2 → 既存 Slice3 → 22 → 23 → 24 → 25 → 26 → 27**

- 純 RICE 降順では 22 が最上位だが、進行中 PBI `2026-12-15-02` を今回ラウンドの最優先に含めるユーザー指定を反映し、Slice2 / Slice3 を先頭に置く。
- 新規6件は RICE 降順（22 → 23 → 24 → 25 → 26 → 27）。26 は 23 の条件修正を前提に共通化する依存順。27 は 25/26 の境界整理後に着手すると差分が小さい。
- ファイル所有権と並列可否:
  - 既存 Slice2/3: `src/redact/**`, `tests/redact_hidden.rs`, `README.md`, `docs/**`, `CHANGELOG.md`
  - **22**: `src/ai/**`, `tests/e2e_ai_metadata.rs`, `tests/e2e_ai_provider.rs`, `Makefile`/検証ドキュメント（必要なら）
  - **23**: `src/preview.rs`, `src/splitter.rs`（条件共有の補助）, 関連テスト
  - **24**: `src/ocr/engine.rs`, `src/ocr/engines/**`（各エンジン）, `src/speculative.rs`, 関連テスト
  - **25**: `src/clean/mod.rs`, `src/splitter.rs`, `src/speculative.rs`, `gui/src-tauri/src/main.rs`, `gui/dist/settings.js`, `gui/dist/clean_controls.js`, 関連テスト
  - **26**: `src/splitter.rs`, `src/preview.rs`, 関連テスト
  - **27**: `src/pipeline.rs`, `src/main.rs`, `gui/src-tauri/src/main.rs`, 関連テスト
  - 22/24 は他とファイル非重複のため並列可。23→26、25→27 は直列推奨。

## レビュー報告書テーマ → PBI 対応表

| テーマ | 内容 | 対応候補 |
|---|---|---|
| テーマ1 | CLI/GUI のファイル処理トランザクション二重実装・薄い pipeline | PBI-27 |
| テーマ2 | preview/splitter の出力ページ計画重複と Layer2 redaction 条件差分 | PBI-23（差分修正）→ PBI-26（共通化） |
| テーマ3 | オプションスキーマ・投機指紋の4層重複 | PBI-25 |
| テーマ4 | OCR ローカル準備判定のエンジンID分岐と registry seam 迂回 | PBI-24 |
| テーマ5 | Apple Intelligence 実機依存 E2E の環境依存・長時間化 | PBI-22 |

## 台帳送りと再検討トリガー

- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `02` は ON HOLD 継続。
- Slice3 は PBI-28（追加形式・MSRV技術検証）と PBI-29（OCR透明テキスト・/Metadata 等の残留経路）へ分割し、2026-12-18 に実装・アーカイブ完了。JPEG 2000 / JBIG2 の実対応を将来行う場合のみ別スパイク PBI を再検討する。
- テーマ3（オプション SSOT）実装時に canonical 指紋形式を変更した場合、セッション内キャッシュの挙動変化がないことをテストで固定すること。
- テーマ5（Apple E2E）の実機検証は opt-in 手順として文書化し、通常 `make ci` では実行しない。実機での `--ai-provider apple` 動作確認はリリース前の任意確認とする。

## 実装状況（2026-12-18）

- **既存 `2026-12-15-02` Slice2**: DONE（`src/redact/**` 拡張、`tests/redact_hidden_slice2.rs` 12テスト、既存含め36 passed）。
- **PBI-22〜27**: 全6件 DONE・アーカイブ済み（`pbi/archive/2026-12-18-22`〜`27`）。
- **PBI-28〜29（Slice3分割分）**: DONE・アーカイブ済み。技術検証メモ `pbi/2026-12-18-28-redact-hidden-formats-verification.md` を追加し、CMYK/16bit/Indexed 可逆テスト、未対応形式の fail-closed、ページ `/Metadata` 除去、OCR 透明テキストの明示 fail-closed を実装。
- 最終ゲート: `RUSTC_WRAPPER="" make ci` green（ローカル）。

## 積み残しセクション

- なし（PBI-28・PBI-29 まで DONE・アーカイブ済み。JPEG 2000 / JBIG2 の実対応が必要になった場合のみ別スパイク PBI を再検討する）。
