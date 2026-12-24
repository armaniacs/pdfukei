# PBI-26 結果メモ: `pdfukei` への `doc-restoration = "=0.1.1"` 統合

日付: 2026-12-24

## 実施内容

1. 依存関係・純 Rust ガード:
   - `Cargo.toml` に `doc-restoration = "=0.1.1"`（既定 feature `tract`・純 Rust）を exact pin で追加。
   - `tests/guards/architecture_guard.rs` に `doc_restoration_is_exact_pinned_and_lockfile_has_no_native_runtime` を追加し、exact pin と `Cargo.lock` 上の `ort` / `ort-sys` / `onnxruntime` 非混入を検証。
2. モデルストア・共有コアアダプタ:
   - `src/clean/restoration_model_store.rs`: `orono_model_store.rs` と同型の 4 階層解決（`--restore-model-dir` -> `PDFUKEI_RESTORE_MODEL_DIR` -> bundled -> OS cache）、固定 GitHub Release `v0.1.0` URL・SHA-256 検証・オフライン明示エラー、`doc_restoration::ModelManifest::official()` との定数パリティ検査を実装。HTTP 取得・SHA-256 検証は `src/ocr/model_store.rs` を再利用し重複を排除。
   - `src/clean/restore.rs`: `RestoreMode`（`off` / `1x` / `2x` / `classical-1x` / `classical-2x`）、`RestoreRegion`（`text-first` / `full-page`）、および公開 API のみを呼ぶ薄い `DocRestorationAdapter` を追加（推論・保護マスク・マニフェスト検証の複製なし）。
   - `src/clean/mod.rs` / `src/clean/enhance.rs`: `CleanOptions`・`fingerprint()`・Layer 2 前段に統合。ページ改変前に `DocRestorationAdapter::prepare()` を実行し、モデル欠落・破損時に出力ファイルを残さず失敗する。`2x` 時は元の物理 `MediaBox`（pt）を維持して画素数を縦横 2 倍化する。`off`（既定）時は一切実行されず既存出力とバイト一致。
3. CLI / GUI / ドキュメント同期:
   - `src/cli.rs`: `--restore-text` / `--restore-region` / `--restore-model-dir` を追加。
   - `gui/src-tauri/src/main.rs`: `GuiCleanOptions` へ後方互換フィールドを追加、`format_gui_error` に新エラー 4 種の日本語化を網羅追加。
   - `gui/dist/{index.html,settings.js,app.js}`: 詳細設定に「文書復元（doc-restoration）」「復元の適用領域」（既定 `off` / `text-first`）を追加し、`gui/tests/{settings.test.mjs,sidebar_ux.test.mjs}` を更新。
   - `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期。
4. テスト:
   - `tests/e2e/e2e_doc_restoration.rs`: 既定バイト一致・`classical-1x/2x`（物理 `MediaBox` 維持 + 2 倍画素）・`--dry-run`・上書き拒否・欠落/破損モデル時の残骸ゼロ・opt-in 実 ONNX 1x/2x（`PDFUKEI_TEST_REAL_RESTORATION_MODELS_DIR`）を追加。

## 検証

- `RUSTC_WRAPPER="" make ci`: 全緑（fmt / clippy `-D warnings` / JS 158 件 / Python 14 件 / Rust 全テスト・ガード・E2E）。
- 実 ONNX 1x/2x opt-in E2E（`PDFUKEI_TEST_REAL_RESTORATION_MODELS_DIR`）: 3/3 passed（`6.51s`、2x 物理 `MediaBox` 維持 + 画素数縦横 2 倍化、欠落/破損時出力残骸ゼロ、既定 `off` バイト一致）。
- `RUSTC_WRAPPER="" make e2e-app`: `GUI E2E passed: dist/pdfukei.app`（release build `30.24s`）。
