# PBI-2027-01-02-08: GUI バッチ OCR セッション再利用（`GuiBatchOcrSession` / `RebuildingOcrBackend`）

- **ステータス**: DONE
- **台帳**: [2027-01-02-03-backlog-evidence-driven-round3.md](../2027-01-02-03-backlog-evidence-driven-round3.md)
- **RICE**: Reach 7 × Impact 2 × Confidence 0.95 / Effort 2 = **6.65**

## ユーザーストーリー

GUI で複数ファイルに対して OCR 付きバッチ処理を実行する利用者として、ファイルごとに `orono-tiny` のセッション構築（約 290ms 固定費）をやり直さず、1 バッチ内でバックエンドを遅延構築して再利用したい。また公開 `OcrBackend` trait の `!Send` 契約を保ち、バッチ終了時にメモリを完全解放し、推論中の包含 panic 時はダウンロードを伴わずローカルモデルのみから再構築したい。

## 根本原因

`gui/src-tauri/src/ocr.rs::extract_with_progress_and_cancel` がファイルごとに `build_backend_with_progress` を呼び直していた。`pdfukei-base` による 4 ファイル実測（`synth_single_dense.pdf` × 4）では、個別起動（`single_4x`）wall `6.4459s` / CPU `17.9739s` に対し、再利用バッチ（`batch_1x`）は wall `5.3398s`（**`-1.1061s` / 1.207x**、追加セッションあたり約 `369 ms` 短縮）/ CPU `15.8114s`（**`-2.1625s`**、約 `721 ms` CPU 短縮）だった。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: 遅延構築と 3 ファイル再利用
- **Given** `GuiBatchOcrSession::new()` 直後（未使用／全投機ヒット時）
- **When** `is_initialized()` を確認し、続いて 3 ファイル分の抽出を連続実行する
- **Then** 未使用時は `is_initialized() == false` で構築ゼロ、3 ファイル実行時は初回構築 `1` 回・再構築 `0` 回で全ファイルが同じバックエンドを再利用し `OcrMeasurement` が蓄積される

### シナリオ 2: 包含 panic 後のローカル限定再構築
- **Given** 1 ファイル目成功後、2 ファイル目の推論中に panic が発生し `panic_guard::catch_panic` に捕捉された状態
- **When** 3 ファイル目の抽出を実行する
- **Then** 汚染インスタンスは破棄され、`build_initial` は再呼び出しされず（`build_count == 1`）、`rebuild`（本番では `build_local_backend`）が `1` 回だけ呼ばれて成功する

### シナリオ 3: 既存ガード不変条件
- **Given** `GuiBatchOcrSession::extract_with_progress_and_cancel` を `extract_with_backend_and_cancel` より上に配置し、`batch.rs` で `Some(self.cancel)` を維持した状態
- **When** `pdfukei-gui` のテストを実行する
- **Then** `ocr_measurement_window_starts_after_backend_build` および `batch_stop_wiring_pins_split_ocr_and_join_propagation` が無修正で通過する

## テスト戦略・負の証明

- 単体テスト: `tests::gui_batch_ocr_session_reuses_backend_lazily_and_rebuilds_locally_after_panic`
  - `gui/src-tauri/Cargo.toml` の `[dev-dependencies]` に `image = { version = "0.25", default-features = false }` を追加（ワークスペース `Cargo.lock` の既存 `0.25.10` を再利用し、`pdfukei` 公開 API 変更・新規推移依存ゼロ）。
- 負の証明: 抽出末尾で一時的に `self.backend = None;` を実行したところ、`assertion failed: session.is_initialized()` で FAILED 確認後、原状復帰。

## DoD

- [x] `gui/src-tauri/src/ocr.rs`: `GuiBatchOcrSession`・`extract_with_backend_and_cancel`・`#[cfg(test)] is_initialized` / `extract_with_factories` 実装
- [x] `gui/src-tauri/src/batch.rs`: `process_batch_impl`・`SingleFileContext` へバッチスコープで配線
- [x] `gui/src-tauri/src/tests.rs`: 既存 7 箇所の `SingleFileContext` 更新＋再利用/遅延/panic 再構築テスト追加
- [x] `gui/src-tauri/Cargo.toml`: `[dev-dependencies]` に `image = { version = "0.25", default-features = false }` 追加
- [x] 負の証明・`make ci` 通過
