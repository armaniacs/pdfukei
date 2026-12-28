# PBI: GUI Tauri バックエンドの `process_single_file` 分割・`spawn_blocking`/進捗定型を整理する

> ステータス: **READY**（2026-12-28 起票・挙動不変リファクタリング）

## ユーザーストーリー
GUI バックエンド保守担当として、319 行・16 引数の `process_single_file` と重複する speculative 復元/失敗処理、`main.rs` に 9 回反復する `spawn_blocking` 定型とプレビュー 3 コマンドの共通足場、超解像ダウンロード文言の `replace` 依存を整理したい、なぜならバッチ処理の分岐追加時に巨大関数と重複コピーを辿る必要があり、文言変更も壊れやすいから

## ビジネス価値
- バッチの 1 ファイル処理を段階ごとの小さな関数/文脈構造体へ分け、失敗記録とキャッシュ復元を一本化する
- Tauri コマンドの非同期実行とモデル進捗ハンドラ生成を共通化し、コマンド間の契約差を防ぐ
- 既存の進捗イベント・ボディ/ログ文言・IPC 応答・設定キーは完全に不変（測定方法: GUI バックエンドテスト全緑 + `make ci` + `make e2e-app`）

## 優先度
- 順位: 8 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **2.38**（Reach=7 / Impact=2 / Confidence=0.85 / Effort=5.0 SP）
- 依存関係: なし（Batch 2。Rust 本体の PBI とはファイル非重複）

## BDD受け入れシナリオ

```gherkin
Scenario: バッチ処理のキャッシュ復元・失敗記録・進捗通知が従来どおり動く
  Given speculative キャッシュ済み結果、キャッシュなし、途中失敗の各ファイルがある
  When process_batch を実行する
  Then 進捗イベントの順序と内容、results の成否、失敗メッセージ、キャッシュ復元内容は変更前と一致する

Scenario: Tauri コマンドが blocking 実行の join エラーを従来どおり返す
  Given 検査・プレビュー・バッチ等の Tauri コマンドがある
  When 各コマンドを実行し、blocking タスクが panic/join 失敗する
  Then エラー文言と Result 型は変更前と一致し、正常時は同じ IPC 応答を返す

Scenario: 超解像モデルのダウンロード進捗文言が従来どおり表示される
  Given 超解像モデル取得と OCR モデル取得の進捗イベントがある
  When total=1/2 以上の進捗を通知する
  Then 超解像は「超解像モデルを取得中」、OCR は「OCRモデルを取得中」のラベルで同一フォーマットの文言になる
```

## 受け入れ基準
- [ ] `gui/src-tauri/src/batch.rs:440-758` `process_single_file` の引数群を文脈構造体等へまとめ、処理段階（検証 → speculative 消費/復元 → OCR/AI → 保存/サイドカー）ごとのヘルパに分割する
- [ ] `batch.rs:620-631`, `676-687`, `697-708` の同一キャッシュ復元ブロックをローカル closure またはヘルパへ統合する
- [ ] `batch.rs:335-355` と `415-426` の失敗処理（`failed += 1` → error 進捗 → `FileProcessResult::failed`）を `record_failure(...)` に統合する
- [ ] `gui/src-tauri/src/main.rs` の `spawn_blocking(...).await.map_err(|e| format!("Task join error: {e}"))?` 9 箇所（`153-155`, `165-169`, `348-362`, `379-393`, `407-420`, `430-452`, `480-490`, `531-557`, `570-604`）を共通 `run_blocking` 等へ統合する
- [ ] `main.rs:334-421` の `render_cleaned_page_preview` / `render_cleaned_pages_preview` / `render_cleaned_comparison_preview` で重複する `target_w`・`Arc::clone(&manager)`・`super_res_progress_handler(&app)`・`Some(&on_model)` の定型を共通化する
- [ ] `batch.rs:202-209` と `ocr.rs:33-56` の超解像メッセージ生成（`format_model_download_message(...).replace("OCRモデルを取得中", "超解像モデルを取得中")`）を、ラベルを引数化した単一フォーマッタへ統合する（文言完全一致）。`preview.rs:58` の `total_files=0,1` 固定分岐の扱いも整合させる
- [ ] IPC コマンド名・ペイロード・レスポンス JSON キー、進捗イベント名 `pdfukei://progress`、日本語文言、順序、エラー文言を変更しない
- [ ] 既存の GUI バックエンドテストを維持し、対象挙動の単体テストを追加する
- [ ] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で macOS `.app` バンドルを構築し、Tauri バックエンド変更を含む同梱物検証を通す

### 統合テスト
- `gui/src-tauri/src/tests.rs` の既存バッチ・プレビュー・超解像・進捗イベント関連テストを全緑維持する
- `tests/e2e/e2e_cli.rs` は Rust 本体の契約回帰確認として実行する

### 単体テスト
- `process_single_file` 分割後の失敗記録: 検証失敗・OCR/AI 失敗・保存失敗で `results`/進捗/キャッシュ状態が同一
- キャッシュ復元 3 経路で `restore_cached` の引数（doc/report/ocr/approx_bytes）が同一
- `run_blocking` の成功値・join エラー文言
- ダウンロード文言フォーマッタが OCR/超解像で従来文字列と一致

## 実装アプローチ
- **Outside-In**: `cargo test -p pdfukei-gui` 相当のベースラインを green にし、`process_single_file` の代表シナリオを特性テストで固定
- **Red-Green-Refactor**: 失敗記録・キャッシュ復元ヘルパ→文脈構造体→段階分割、main.rs は定型→コマンド別の順で整理
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `batch.rs` の復元/失敗ヘルパ抽出、文脈構造体と段階分割
  3. `main.rs` の `run_blocking` とプレビュー共通足場の抽出
  4. ダウンロード文言フォーマッタの統一
  5. `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: 進捗 emitter とネットワーク sink は既存どおり注入可能。文脈構造体化でテストから組み立てやすくする
- 非機能要件: 進捗イベント順序・ファイル処理順序・原子保存・サイドカー復元・キャンセルの挙動を維持。Tauri IPC 契約不変

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "fn process_single_file|restore_cached|FileProcessResult::failed|progress.emit_progress" gui/src-tauri/src/batch.rs
rg -n "spawn_blocking|Task join error" gui/src-tauri/src/main.rs
rg -n "super_res_progress_handler|render_cleaned_.*preview" gui/src-tauri/src/main.rs
rg -n "OCRモデルを取得中|超解像モデルを取得中|format_model_download_message" gui/src-tauri/src/
```
確認結果:
- `process_single_file` は `batch.rs:440-758` の 319 行・16 引数（`#[allow(clippy::too_many_arguments)]`）
- speculative キャッシュ復元の同一ブロックが 3 箇所、失敗処理が 2 箇所
- `spawn_blocking` + `Task join error` 変換が `main.rs` に 9 箇所
- プレビュー 3 コマンドでモデル進捗ハンドラ等の生成が重複
- 超解像文言は文字列 `replace` で生成されており、元の OCR 文言変更に脆弱

### 実装手順
1. ベースライン確認とバッチ失敗/復元の特性テスト追加
2. `batch.rs` に `record_failure`・キャッシュ復元 closure を追加し、文脈構造体と段階関数へ分割
3. `main.rs` に `run_blocking` を追加し 9 箇所を移行、プレビュー共通足場を抽出
4. `format_model_download_message` をラベル引数化し、`batch.rs`/`ocr.rs`/`preview.rs` を移行
5. `RUSTC_WRAPPER="" make ci` と `make e2e-app`

### 落とし穴
- 進捗イベントの `emit` 順序と文言、`failed` カウントの更新タイミング、`results` の順序は UI 契約
- speculative キャッシュ復元は `consumed_cache.take()` の所有権移動と `ocr_result.take().or(precomputed_ocr.take())` の優先順位が重要。closure 化で評価順を変えない
- `process_single_file` はファイル安全ガード・上書き確認・サイドカー処理の順序がセキュリティ/安全性契約。段階分割で早期 return 条件を変えない
- `run_blocking` は `tauri::async_runtime::spawn_blocking` の戻り値をそのまま待ち、join エラー文言を完全一致させる
- ダウンロード文言は日本語ラベルを含め 1 文字も変えない

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑
- [ ] コードレビュー完了（IPC/進捗/文言不変の確認を含む）
- [ ] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する
