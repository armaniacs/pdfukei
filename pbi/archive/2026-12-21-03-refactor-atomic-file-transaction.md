# PBI (Refactor): 原子的ファイル公開と出力バックアップを共通トランザクション基盤へ集約する

## ユーザーストーリー
pdfukei のメンテナとして、PDF 保存・sidecar 公開・通信ログ更新・モデルダウンロードの一時ファイル作成とロールバックを共通基盤に集約したい、なぜなら現在は同じ「一時ファイルへ書く→flush→原子的 rename→失敗時削除」が複数モジュールに再実装され、さらに PDF 保存の汎用バックアップ処理が `ocr::sidecar` に所属していて、保存ポリシー変更時に複数箇所を同期する必要があるから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 3 番目（低コストで着手できる Quick Win）
- RICE スコア: 4.50（Reach=6 / Impact=2.0 / Confidence=0.75 / Effort=2.0）
- 根拠: v0.9.8〜v0.9.9 で原子的保存・バックアップ・権限・ロールバックの修正が多数入った領域であり、共通化の効果が高い。汎用処理が OCR sidecar に置かれている責務境界の逆転も解消できる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- 失敗時に既存出力を壊さず、一時ファイル・部分成果物を残さないという安全性契約が 1 つの実装で保証される
- `pipeline` が `ocr::sidecar` の汎用バックアップ API に依存する逆方向の境界が解消され、OCR 機能とファイル保存基盤が独立する
- 将来 sidecar やマニフェストなど成果物が増えても、バックアップ・復元・原子的公開の規則を再利用できる
- 測定方法: 失敗注入を含む一時ファイル・バックアップ・復元・権限の単体/統合テスト、既存の PDF/sidecar/ログ/モデル保存テスト、`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 保存や公開が失敗しても既存の出力と一時ファイルが安全な状態に戻る
  Given 既存の出力 PDF と既存 sidecar がある
  When  PDF 書き込み、sidecar の rename、またはログの原子的書き換えが途中で失敗する
  Then  既存の出力と sidecar は元の内容に復元され、一時ファイルや部分成果物は残らない

Scenario: セキュリティと権限の既存契約が全保存経路で維持される
  Given シンボリックリンクの出力先、既存ファイル、Unix 環境の一時ファイル・通信ログ・モデル part ファイルがある
  When  各保存経路が共通基盤を使って書き込む
  Then  `create_new` と `O_NOFOLLOW` によるシンボリックリンク拒否、Unix 0600 の作成時権限、一意な一時名、原子的 rename が維持される

Scenario: 既存のドメインエラー分類と利用者向けメッセージが変わらない
  Given 書き込み・rename・sidecar 検証・モデル検証の失敗条件がある
  When  共通基盤のエラーを各呼び出し側で変換する
  Then  `PdfukeiError::PdfSave` / `Sidecar` / `AiMetadata` / `OcrModel` の分類と表示文言は既存どおりである
```

## 受け入れ基準
- [ ] **共通のファイル公開・バックアップ API**:
  - `src/safe_fs.rs` または新規 `src/file_transaction.rs` に、`OutputBackup`（capture / restore / discard）と原子的ファイル書き込み `write_atomic`（または同等の staging/commit 型）を追加する
  - 既存の `safe_fs` が持つ `unique_temp_path` / `create_unique_temp_file` / `open_private_create_new` の性質（`create_new`、Unix 0600、衝突リトライ）を維持・再利用する
  - バックアップは同一ディレクトリの一意な一時名へ rename し、復元時は対象を戻す。途中失敗でバックアップや一時ファイルを孤児化しない
- [ ] **呼び出し側の重複解消と責務移動**:
  - `src/ocr/sidecar.rs` から汎用の `backup_existing_output` / `restore_output_backup` / `discard_output_backup` を移し、`src/pipeline.rs` が OCR モジュールではなく共通基盤を参照するようにする
  - `src/splitter.rs::save_split_document` の一時ファイル保存・flush・rename・失敗時削除を共通の原子的書き込みへ寄せる（メタデータ引き継ぎは既存どおり）
  - `src/ai/openai_compat.rs::write_single_file` と `src/ocr/model_store.rs::download_and_verify_atomic` の一時ファイル管理を共通基盤へ寄せる（検証・サイズ上限・進捗通知のドメイン処理は各モジュールに残す）
  - `src/ocr/sidecar.rs` の `StagedSidecar` は sidecar 固有の整形・検証・2 ファイル同時公開の責務に集中し、汎用バックアップ処理を再実装しない
- [ ] **既存契約の維持**:
  - `PdfukeiError` のエラー variant・表示文言・既存テストの期待値を変えない
  - 通信ログの Unix 0600・シンボリックリンク拒否、モデル `.part` の失敗時削除、既存出力の復元、PDF と sidecar の原子的ペア公開をテストで固定する
  - 既存の `split_pdf_file` / `commit_document_with_sidecar` / `write_sidecar_files` の公開 API と挙動を変えない
- [ ] **品質ゲート**:
  - 失敗注入を含む新規テストと既存の全テストがパスし、`RUSTC_WRAPPER="" make ci` が全緑である
  - 変更はファイル保存基盤とその呼び出し側に限定し、GUI の外部挙動を変更しない

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成入力と既存出力を用意し、`--ocr --ocr-sidecar` の保存経路で既存出力がある場合の `--force` なし拒否・失敗時ロールバック・成功時の PDF/sidecar 両方の公開を確認する
- 既存の CLI E2E のうち PDF 保存・上書き・sidecar・モデル取得のテストが回帰なく通ることを確認する

### 統合テスト
- `pipeline::commit_document_with_sidecar` で sidecar commit を失敗させた場合に、既存 PDF と既存 sidecar が復元され、一時ファイルが残らないことを確認する
- `splitter::save_split_document` で書き込み先の rename を失敗させた場合、既存出力が保持され一時ファイルが残らないことを確認する
- AI 単一ファイルログとモデル `.part` の失敗時削除、シンボリックリンク拒否、権限 0600 の既存テストを共通基盤経由でも維持する

### 単体テスト
- `OutputBackup` の capture（既存なし・既存あり・ディレクトリ・シンボリックリンク）、restore、discard の状態遷移をテストする
- `write_atomic` の成功、書き込み失敗、flush 失敗、rename 失敗で、対象ファイルが壊れず一時ファイルが残らないことをテストする
- 一意名の衝突時リトライと Unix 0600 の権限をテストする

## 実装アプローチ
- **Outside-In**: まず既存の失敗時ロールバック・権限・シンボリックリンクのテストを確認し、共通 API を直接使う失敗注入テストを追加して Red を確認する
- **Red-Green-Refactor**: `file_transaction` の pure に近い状態遷移を単体テストで固め、`pipeline` → `sidecar` → `splitter` → ログ/モデルの順に一経路ずつ置換し、都度既存テストを回す
- **リファクタリング**: 置換後に `backup_existing_output` 等の参照が `ocr::sidecar` から消え、各モジュールに rename/flush/remove の定型が残らないことを確認する

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（他 PBI と並行可能）
- テスタビリティ: `safe_fs` の低レベル関数と `OutputBackup` / `write_atomic` を分け、I/O エラーは呼び出し側で既存のドメインエラーへ変換する
- 非機能要件: 一時ファイルは同一ディレクトリ（原子的 rename のため）、隠しファイル、一意名、Unix 0600、シンボリックリンク非追跡を維持する
- 注意: Windows では rename の既存ファイル挙動が異なるため、既存の `#[cfg(unix)]` とクロスプラットフォーム CI の前提を壊さない

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# 保存・一時ファイル・バックアップ処理の検索
grep -RIn "create_unique_temp_file\|create_new\|backup_existing_output\|restore_output_backup\|write_single_file\|download_and_verify_atomic" src/
# 既存エラー分類と権限テストの確認
grep -RIn "PdfSave\|Sidecar(\|AiMetadata(\|OcrModel(\|0o600\|O_NOFOLLOW" src/ tests/
```
確認済みの重複・境界:
- `src/pipeline.rs:21-22`（`ocr::sidecar` から汎用バックアップを import）、`:208-252`（PDF + sidecar のロールバック）
- `src/ocr/sidecar.rs:644-695`（汎用 `reserve_backup` / `backup_existing_output` / `restore_output_backup` / `discard_output_backup`）、`:697-813`（`StagedSidecar`）
- `src/splitter.rs:325-357`（独自の PDF 一時ファイル・rename）
- `src/ai/openai_compat.rs:657-684`（通信ログの独自一時ファイル・rename）
- `src/ocr/model_store.rs:860-975`（モデル `.part` の独自管理）
- `src/safe_fs.rs:33-104`（低レベル一時ファイル関数のみ）

未実装の確認: 汎用の `OutputBackup` 型や複数成果物トランザクションの共通 API は存在しない。既存の安全テストを正本として共通基盤へ移す調査・改善タスクである。

### 実装手順
1. 既存のロールバック・失敗時削除・権限・シンボリックリンク拒否テストを棚卸しし、共通 API 用の失敗注入テストを先に追加する
2. `file_transaction` モジュールを作り、`OutputBackup` と原子的書き込みを実装して単体テストをグリーンにする
3. `pipeline.rs` と `ocr/sidecar.rs` のバックアップ処理を移し、`pipeline` から `ocr::sidecar` への汎用依存をなくす
4. `splitter::save_split_document`、AI ログ、モデル `.part` を共通の原子的書き込みへ置換する。各モジュールのメタデータ引き継ぎ・SHA-256 検証・進捗通知は残す
5. 失敗注入テストと既存の全テストを実行し、エラー分類・文言・権限・クリーンアップを確認する
6. `RUSTC_WRAPPER="" make ci` を実行する

### 落とし穴
- `pipeline::commit_document_with_sidecar` の「PDF 保存が成功した後に sidecar を公開し、sidecar 失敗時は PDF も戻す」順序を変えない
- sidecar の既存ファイルバックアップと `--force` の検証順序を変えない。検証前に一時ファイルを作らない
- Windows の rename は既存ファイルがあると失敗する場合がある。既存のバックアップ退避・置き換え規則を維持し、対象 OS でテストする
- モデルダウンロードの Content-Length・サイズ上限・SHA-256 不一致・進捗コールバックの順序を変えない
- エラーを `io::Error` のまま上位へ漏らさず、呼び出し側で既存の `PdfukeiError` variant へ変換する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 汎用バックアップ処理が `ocr::sidecar` から共通基盤へ移り、`pipeline` が OCR モジュールへ依存しない（`pipeline` は OCR の sidecar 整形/検証のみ参照）
- [x] PDF・sidecar・ログ・モデルの保存経路が共通の原子的書き込み基盤を利用する
- [x] 既存のエラー分類・文言・権限・失敗時ロールバックのテストがすべて通る
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である（684 tests passed）

## 実装結果（2026-12-21）
- `src/safe_fs.rs` に `StagedFile`（create/create_with/write_all_and_flush/commit/Drop クリーンアップ）、`write_atomic` / `write_atomic_with`、`OutputBackup`（capture/restore/discard/Drop ロールバック）を追加した。
- `pipeline.rs` の PDF バックアップを `OutputBackup` に置換し、`ocr::sidecar` から汎用の `backup_existing_output` / `restore_output_backup` / `discard_output_backup` を削除した。
- `splitter::save_split_document`（PDF）、`ai/openai_compat::write_single_file`（通信ログ）、`ocr/model_store::download_and_verify_atomic`（モデル `.part`）、`ocr/sidecar`（Markdown/HTML の一時ファイルと 2 ファイル公開・ロールバック）を共通基盤へ寄せた。メタデータ引き継ぎ・SHA-256 検証・サイズ上限・進捗通知は各モジュールに残した。
- `safe_fs` に失敗注入・権限・バックアップ復元/破棄・シンボリックリンクの単体テスト、`sidecar` に 2 ファイル目公開失敗時のロールバックテストを追加した。
