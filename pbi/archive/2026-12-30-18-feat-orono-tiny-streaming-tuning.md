# PBI: `orono-tiny` 遅延ストリーミング供給・並列度最適化と投機実行スロットリングを導入する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: PBI 17

## ユーザーストーリー
多ページのスキャン PDF を OCR 処理する利用者（および GUI でバックグラウンド投機実行と同時に操作する利用者）として、少ないピークメモリかつ短い待ち時間で OCR を完了させたい、なぜなら全ページ画像を先行保持するとメモリ消費がページ数に比例して増大し、投機実行が前景 OCR とスレッドを奪い合うと体感が悪化するから

## ビジネス価値
- Stage 1 実測（`orono-tiny 0.2.9`）で全テキスト SHA-256 完全一致を保ちつつ以下を確認:
  - 遅延ストリーミング供給（`lazy-ch0`）: 16p でピーク RSS `1092.3 → 804.4 MiB`（-26.4%）・時間 `-5.1%`、32p で `1600.9 → 972.5 MiB`（-39.3%）・時間 `-6.5%`
  - 前景並列度 `conc=3`: 16p `7800.8 → 6953.0ms`（-10.9%）・`878.6 MiB`、32p `15238.7 → 13811.8ms`（-9.4%）・`1034.1 MiB`
  - `with_page_memory_budget_bytes`（`conc × 352 MiB`）: 通常 A4 の並列性を維持しつつ過大ページ（~4096px）同時実行を抑制
  - 投機実行スロットリング（`det=2, conc=1`）: 2 エンジン競合時に前景時間 `12836.6 → 10304.3ms`（-19.7%）・合計 RSS `-122.2 MiB`
- 測定方法: ストリーミングモック単体テスト（同時保持ページ数・順序・キャンセル・エラー伝播）、複数ページ実モデル E2E、PBI 20 定量ベンチマーク。

## BDD受け入れシナリオ

```gherkin
Scenario: orono-tiny が全ページ画像を先行保持せず遅延ストリーミングで OCR する
  Given 8 ページの見開き PDF とストリーミング対応 OCR バックエンドがある
  When 利用者が OCR 処理を実行する
  Then 同時にメモリ上に生存するレンダリング済みページ数は 2 枚以下に抑えられる
  And 出力される認識行のページ順序・フィルタリング・進捗通知は従来と完全に一致する

Scenario: 投機実行プロファイルがスレッド競合とメモリ圧迫を抑制する
  Given 利用可能並列数が 6 以上の実行環境である
  When 投機実行バックエンド（Background プロファイル）で orono-tiny を構築する
  Then concurrency = 1、detector_threads = min(avail, 2)、page_memory_budget_bytes = None が適用される
  And 前景プロファイル（Foreground）では concurrency = 3、detector_threads = None、page_memory_budget_bytes = 3 * 352 MiB が適用される

Scenario: ストリーミング OCR 中のキャンセルと非対応バックエンドが安全に処理される
  Given 複数ページの OCR 処理が実行中である
  When 途中でキャンセルが要求される（またはストリーミング非対応の pp-ocrv6 が選択されている）
  Then デッドロックせず速やかに中断エラーを返し、生成スレッドを確実に回収する
  And ストリーミング非対応バックエンドでも余分なスレッドを立てず 1 ページずつ順次供給して O(1) メモリで完了する
```

## 受け入れ基準
- [x] `src/ocr/engine.rs` に `OcrExecutionProfile`（`#[default] Foreground`, `Background`）と `build_local_speculative_backend` が追加されている（`EngineDescriptor` は不変）
- [x] `src/ocr/engines/orono_tiny.rs` に `PAGE_BUDGET_PER_SLOT_BYTES = 352 * 1024 * 1024`、`OronoRuntimeTuning`、`compute_orono_tuning`、`build_speculative_local_backend`、`OronoBackend::from_dir_with_profile`（`from_dir` は `Foreground` 委譲）が実装されている
- [x] `OronoBackend` が `supports_page_stream() -> true` および `recognize_page_stream` を実装し、`recognize_pages_with` へ遅延供給する（キャンセル・プロデューサエラー・推論エラーで安全に中断し、`0..total` の厳密順で回収）
- [x] `src/ocr/render.rs` に `pub(crate) fn serialize_split_document_for_ocr` / `ocr_base_scale` / `render_hayro_ocr_page<'a>` が抽出され、`render_split_pdf_bytes_with_cancel` がそれを再利用している（既存 `pub` API は不変）
- [x] `src/ocr/mod.rs` の `OcrBackend` に既定実装付き `supports_page_stream` / `recognize_page_stream` が追加され、`extract_ocr_on_split_document_with_progress_and_cancel` が遅延供給パス（`std::thread::scope` + `sync_channel(0)`）および非対応バックエンド向け逐次遅延パスを持つ
- [x] `src/main.rs` の `RebuildingOcrBackend` が `supports_page_stream` と `recognize_page_stream` を `catch_unwind` + panic 時 `self.backend = None` ガード付きで転送する
- [x] `src/speculative.rs` が `build_local_speculative_backend(ocr_opts)?` を呼ぶ
- [x] `CHANGELOG.md` の `[Unreleased]` が更新されている
- [x] `make ci` および `PDFUKEI_TEST_ORONO_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_orono_tiny`（4 ページ実モデル回帰テストを含む）が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_orono_tiny.rs`: 4 ページ見開き PDF をローカル実モデルで実行し、全ページ認識成功・ページ順序・再現性を検証する

### 統合テスト
- `src/ocr/mod.rs` 内のストリーミングモックテスト:
  - 順序・行フィルタ・進捗通知の一致
  - 8p PDF での同時生存ページ数 `<= 2` の検証
  - ストリーミング途中キャンセルでデッドロックせず終了すること
  - 非ストリーミングバックエンドの逐次遅延フォールバック
- `src/main.rs`: `RebuildingOcrBackend` の `supports_page_stream` / `recognize_page_stream` 転送および panic 時ドロップ

### 単体テスト
- `src/ocr/engines/orono_tiny.rs`: `compute_orono_tuning` の並列度境界値（avail = 1, 2, 4, 6, 8 × Foreground / Background）

## 実装アプローチ
- **Outside-In**: まず実モデル 4 ページ E2E・ストリーミングモック・`compute_orono_tuning` 単体テストを書いて失敗を確認し、最小実装で GREEN にしてからリファクタリングする
- **Red-Green-Refactor**: 各契約（並列度計算・遅延供給・デッドロック回避・`RebuildingOcrBackend` 転送）を順にテスト駆動で固める
- **リファクタリング**: `render_split_pdf_bytes_with_cancel` とストリーミング経路のレンダリング処理を `src/ocr/render.rs` のヘルパへ集約する

## 見積もり
3 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 17（`CHANGELOG.md`・台帳の直列共有）
- テスタビリティ: ページ生存数カウンタ（`Arc<AtomicUsize>`）付きモック `OcrBackend` でピークメモリ特性を決定的に検証できる
- 非機能要件: `plan_cache_capacity` は Mutex 直列化により悪化するため設定しない（不採用案 #1）。前景の `detector_threads` 固定は効果薄・退行ありのため `None`（不採用案 #2）。`512 MiB` の過度な予算制限は通常 A4 を直列化するため不採用（不採用案 #3）。

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -n "fn recognize_pages_with\|fn build_local\|struct OronoBackend\|struct RebuildingOcrBackend\|fn supports_page_stream" src/ocr/engine.rs src/ocr/engines/orono_tiny.rs src/ocr/mod.rs src/ocr/render.rs src/main.rs src/speculative.rs
```
確認結果:
- `src/ocr/engine.rs:104` に `build_local_backend` があるが、`OcrExecutionProfile` や `build_local_speculative_backend` は**未実装**。
- `src/ocr/engines/orono_tiny.rs:76` の `OronoBackend` は `recognize_images` を利用しており、`recognize_pages_with` による遅延供給は**未実装**。
- `src/ocr/mod.rs:254` の `extract_ocr_on_split_document_with_progress_and_cancel` は全ページ画像を先行保持する経路であり、`supports_page_stream` は**未実装**。
- `src/main.rs:49` に `RebuildingOcrBackend` がある。

### 実装手順
1. `compute_orono_tuning` 単体テスト・`src/ocr/mod.rs` ストリーミングモックテスト・`src/main.rs` 転送テスト・`tests/e2e/e2e_orono_tiny.rs` 4 ページ実モデルテストを追加して RED を確認する
2. `src/ocr/engine.rs` に `OcrExecutionProfile` と `build_local_speculative_backend` を追加する
3. `src/ocr/render.rs` に `serialize_split_document_for_ocr` / `ocr_base_scale` / `render_hayro_ocr_page<'a>` を抽出し、`render_split_pdf_bytes_with_cancel` を委譲させる
4. `src/ocr/engines/orono_tiny.rs` に `OronoRuntimeTuning`・`compute_orono_tuning`・`build_speculative_local_backend`・`from_dir_with_profile`・`recognize_page_stream` を実装する
5. `src/ocr/mod.rs` に `supports_page_stream` / `recognize_page_stream` と `std::thread::scope` + `sync_channel(0)` 遅延供給（および非対応バックエンド向け逐次遅延パス）を実装する
6. `src/main.rs` の `RebuildingOcrBackend` 転送と `src/speculative.rs` の `build_local_speculative_backend` 呼び出しを追加する
7. `CHANGELOG.md` 更新、`RUSTC_WRAPPER="" make ci`、`PDFUKEI_TEST_ORONO_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_orono_tiny` を通す
8. 本 PBI を `DONE` として `pbi/archive/` へ移動し、台帳を更新する

### 落とし穴
- `hayro::RenderCache` は `!Send`（`Rc<RefCell<...>>`）のため、`Pdf` と `RenderCache` は必ず単一の producer スレッド内に閉じ込めること
- `std::thread::scope` 内で `cancel` / `Break` / 推論エラーにより早期 return する際、producer スレッドが `sync_channel(0)` の送信でブロックしたまま join 待ちにならないよう、**必ず内側ブロックでイテレータ / `rx` を drop してから producer の join を行う**こと
- producer が返した最初のエラーを `Mutex<Option<PdfukeiError>>` 等に退避し、コンシューマ側へ確実に伝播させること

## Definition of Done
- [x] 全BDDシナリオが自動テスト（実モデル E2E + ストリーミングモック + 単体テスト）として実装されパスする
- [x] `make ci` および `e2e_orono_tiny` が全件パスする（スキップなし）
- [x] `CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
