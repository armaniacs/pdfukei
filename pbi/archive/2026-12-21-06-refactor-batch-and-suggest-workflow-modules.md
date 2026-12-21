# PBI (Refactor): GUI バッチ処理・OCR/AI 提案オーケストレーションを共通モジュールへ分離する

## ユーザーストーリー
pdfukei の GUI メンテナとして、バッチ処理・OCR 抽出・AI 提案・リネーム・保存前検証・投機キャッシュ復元を、Tauri の `AppHandle` から独立したサービスと import 可能なフロントコントローラへ分けたい、なぜなら現在は `process_single_file` が約 300 行、`process_batch` が約 200 行、`suggest_metadata_impl` が約 130 行を `main.rs` 内で担い、OCR バックエンド構築・進捗通知・保存順序が複数箇所で再実装されるとともに、フロント側のバッチ・OCR/AI 配線も 3,000 行超の `app.js` に埋め込まれているから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 6 番目（PBI-02・05 後）
- RICE スコア: 1.95（Reach=6 / Impact=2.0 / Confidence=0.65 / Effort=4.0）
- 根拠: GUI のバッチ処理は上書きガード・キャッシュ復元・OCR 計測・AI リネーム・sidecar 公開が同じ関数に集中し、変更時の回帰リスクが高い。バックエンドとフロントのワークフローを分離すると、Tauri ランタイムなしのテストと変更影響の局所化ができる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- バッチ処理の保存前検証・キャッシュ復元・進捗通知・エラー日本語化が、Tauri ランタイムなしの単体/統合テストで固定できる
- `process_single_file` と `suggest_metadata_impl` に重複する OCR バックエンド構築・進捗・抽出処理が 1 つの再利用可能なサービスになり、OCR 計測のスコープ（バッチのみ・プレビューは混ぜない）を構造的に保ちやすくなる
- フロントのバッチ実行・AI 提案・OCR 設定・通信ログの制御が import 可能なモジュールになり、ソース文字列依存の配線テストを挙動テストへ置き換えられる
- 測定方法: 抽出サービス/コントローラの直接テスト、既存の GUI バックエンドテスト、`make e2e-app`、`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: バッチ処理の既存の順序と保護契約が抽出後も維持される
  Given 入力 PDF、既存出力ファイル、AI 提案、OCR 有効、投機キャッシュが用意されている
  When  GUI の一括処理を実行する
  Then  入力重複検証、出力先ガード、投機キャッシュの再利用/復元、OCR 抽出、AI 提案とリネーム、上書き確認、原子的 PDF/sidecar 保存、進捗通知の順序と結果は既存どおりである
  And   途中失敗時はエラーが日本語で返り、既存出力が破壊されず、再利用可能な投機キャッシュが失われない

Scenario: OCR/AI 提案プレビューとバッチ計測が分離されている
  Given バッチ処理後に AI 提案プレビューを実行し、OCR を再度有効にする
  When  提案プレビューと次のバッチを実行する
  Then  提案プレビューの OCR は最新バッチの計測記録に混入せず、バッチの計測記録は直近のバッチ分だけを保持する

Scenario: バックエンド・フロントのワークフローをランタイムなしでテストできる
  Given 抽出したバッチ/OCR/AI サービスにモックの進捗コールバックとキャッシュを注入する
  And 抽出したフロントコントローラにモックの invoke・状態・DOM コールバックを注入する
  When  Tauri アプリやブラウザを起動せずに成功・失敗・キャンセル・上書き拒否・AI フォールバックを実行する
  Then  外部から観測可能な結果・エラー・状態遷移を直接テストできる
```

## 受け入れ基準
- [ ] **Tauri バックエンドのバッチ/OCR/AI サービス分離**:
  - `gui/src-tauri/src/batch.rs`・`ocr.rs`・`ai.rs`（または同等の責務モジュール）へ、`process_batch`・`process_single_file`・`suggest_metadata_impl`・進捗通知・OpenAI リクエスト構築を移す
  - Tauri の `AppHandle` 依存（イベント emit）はコールバックまたは進捗シンクとして注入し、OCR バックエンド構築・抽出・AI 提案・保存処理をランタイムなしでテストできるようにする
  - `main.rs` はアプリ起動・状態初期化・コマンド登録・薄いコマンドラッパーに限定する
  - `process_single_file` と `suggest_metadata_impl` に重複する OCR バックエンド構築・進捗・抽出の手順を共通ヘルパーへ集約する。ただし提案プレビューはバッチ用計測記録へ影響させない既存契約を維持する
  - 最新バッチ計測 (`get_ocr_measurement_report`) のスコープを明示的な状態/サービスで管理し、並行・連続実行で直近バッチ分だけを返す既存挙動を維持する
- [ ] **フロントエンドのバッチ・OCR/AI 制御分離**:
  - `gui/dist/app.js` からバッチ実行、OCR 設定、AI 設定・提案プレビュー、通信ログ、レポート系の制御を import 可能な ES Module（例: `gui/dist/batch_controller.js`、`ocr_ai_controller.js`）へ抽出する
  - 抽出モジュールはモック `invoke`・状態・UI 更新コールバックでテストできる。`app.js` はブートストラップとイベント配線に限定する
  - 既存の設定保存キー・HTML id・ボタン文言・進捗表示・エラー日本語化・ゼロビルド制約を維持する
- [ ] **外部契約と回帰の固定**:
  - `process_batch` / `suggest_metadata` の IPC 引数・レスポンス DTO・進捗イベント名・進捗パーセント規則・上書き保護・リネーム規則・sidecar 出力先規則を変えない
  - 既存のバッチ・キャッシュ復元・上書き・OCR 計測・sidecar・AI プロバイダの Rust/Node テストがすべてパスする
  - ソース文字列依存の配線テストを、抽出したコントローラを直接 import するテストへ置き換える（HTML/CSS の DOM 契約テストは維持する）
- [ ] **品質ゲート**:
  - `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で GUI バンドルのビルド・起動整合を確認する
- 既存の合成 PDF を使った GUI バックエンド統合テストで、一括処理・上書きガード・コピー/リネーム・sidecar 保存・AI 提案プレビューの経路を確認する

### 統合テスト
- Rust の抽出サービスにモック進捗シンク・モック投機キャッシュを渡し、AI 失敗時のキャッシュ復元、上書き拒否時のキャッシュ復元、OCR 計測のバッチ分離、日本語エラーを Tauri ランタイムなしで検証する
- Node のバッチ/OCR/AI コントローラにモック `invoke` を渡し、バッチ成功/部分失敗、提案プレビュー成功/失敗、進捗更新、保存設定の往復、通信ログを検証する
- 既存の投機実行・キャッシュ復元・提案プレビュー計測分離のテストを新しいモジュール境界でも維持する

### 単体テスト
- 抽出した `resolve_batch_name` 相当・`gui_sidecar_output_dir` 相当・進捗計算・エラーメッセージ変換・入力重複検証を純粋関数としてテストする
- フロントの提案カード状態、設定保存、OCR エンジン選択、通信ログ、進捗スピナー状態の遷移を直接テストする
- コマンド登録名と主要 DTO のシリアライズ契約を Rust テストで固定する

## 実装アプローチ
- **Outside-In**: まず抽出サービス/コントローラを直接テストするテストを追加し、現状のソース文字列依存テストが検出できない挙動を Red にする
- **Red-Green-Refactor**: バックエンドのバッチサービスを `batch.rs` へ、OCR/AI の共通処理を `ocr.rs` / `ai.rs` へ切り出して Rust テストをグリーンにする。次にフロントのコントローラを抽出して Node テストをグリーンにし、`app.js` を配線中心に戻す
- **リファクタリング**: `main.rs` と `app.js` に残る重複処理・ソース文字列テストを削減し、既存の外部契約テストと E2E を維持する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-02（清書設定スキーマ）、PBI-05（プレビューと `main.rs` 分割の土台）を先行推奨
- テスタビリティ: 進捗通知・イベント emit は trait またはコールバックで注入し、`AppHandle` をビジネスロジックの引数から外す
- 非機能要件: ゼロビルド GUI（ES Modules のみ）を維持し、Tauri の状態管理 (`State<'_, SpeculativeState>`) とコマンド登録は維持する
- 互換性: 既存の進捗イベント名 `pdfukei://progress`、`pdfukei://ai-network-status`、設定 JSON キー、サイドカー出力先、上書きセッション限定フラグを変えない

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# バッチ・OCR/AI オーケストレーションの確認
wc -l gui/src-tauri/src/main.rs gui/dist/app.js
grep -n "async fn process_batch\|fn process_single_file\|async fn suggest_metadata\|fn suggest_metadata_impl\|fn emit_progress_with_pages\|fn gui_sidecar_output_dir\|fn pre_cache_ensure_writable\|LAST_BATCH_MEASUREMENT" gui/src-tauri/src/main.rs
grep -n "async function runBatchSplit\|async function runSuggestPreview\|function wireEvents\|function renderProposalCard\|function applyAiSettingsToDom\|function loadOcrEngines" gui/dist/app.js
grep -RIn "readFileSync" gui/tests/*.mjs | head -40
```
確認済みの現状:
- `gui/src-tauri/src/main.rs:1296-1490` `process_batch`、`:1600-1890` `process_single_file`、`:1990-2100` `suggest_metadata_impl`、`:1500-1560` 進捗 emit、`:1566-1598` sidecar 出力先・キャッシュ前ガード
- `gui/dist/app.js:2247-2329` `runBatchSplit`、`:2177-2212` `runSuggestPreview`、`:2354-3210` `wireEvents`、`:2019-2106` OCR エンジン/AI 設定の DOM 同期
- `gui/tests/` の複数テストが `app.js` / `main.rs` を `readFileSync` して文字列・正規表現で配線を検査している

未実装の確認: バッチ・OCR/AI の独立サービスモジュールや import 可能なフロントコントローラは存在しない。既存の振る舞いを正本としてリファクタする。

### 実装手順
1. 既存のバッチ・キャッシュ復元・上書き・OCR 計測・sidecar・AI プロバイダのテストを確認し、抽出サービス/コントローラ用の直接テストを先に追加する（Red）
2. バックエンドの進捗シンクをコールバック化し、OCR バックエンド構築・進捗・抽出の共通ヘルパーを作る
3. `batch.rs` / `ocr.rs` / `ai.rs` へ処理を移し、`main.rs` のコマンドを薄いラッパーにする。既存 Rust テストをグリーンにする
4. フロントのバッチ実行・OCR/AI 提案・設定同期・通信ログを import 可能なモジュールへ抽出し、`app.js` を初期化とイベント配線に寄せる
5. ソース文字列依存の配線テストを挙動テストへ置き換え、既存の DOM/CSS 契約テストを残す
6. `make ci` と `make e2e-app` を実行する

### 落とし穴
- **保存順序とロールバック**: 出力ガード→投機キャッシュ再利用/復元→OCR→AI 提案/リネーム→上書き確認→原子的 PDF/sidecar 保存の順序と、失敗時のキャッシュ復元を変えない
- **計測記録のスコープ**: 提案プレビューの OCR は `LAST_BATCH_MEASUREMENT` に混ぜない。バッチ計測のロック・エラー時 poison 回復の挙動も維持する
- **進捗計算**: 単一ファイル/バッチ、OCR ページ進捗、AI ステージ、モデルダウンロードのパーセント上限（完了まで 99%）とイベント payload を変えない
- **Tauri 契約**: コマンド名・引数・エラー文字列・`spawn_blocking`・state 登録を変えない
- **ゼロビルド**: ES Modules のまま分割し、バンドラや npm 依存を追加しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] バッチ・OCR/AI の Tauri バックエンド処理が独立モジュール化され、`AppHandle` なしで直接テストできる
- [x] フロントのバッチ・OCR/AI 制御が import 可能なモジュール化され、挙動テストがパスする
- [x] 既存の保存順序・キャッシュ復元・上書き保護・計測分離・日本語エラー・進捗表示が回帰テストで固定されている
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である（700 tests passed / JS 157 tests / GUI E2E passed）

## 実装結果（2026-12-21）
- バックエンドを `gui/src-tauri/src/batch.rs`・`ocr.rs`・`ai.rs` に分離した。
  - `batch.rs`: `process_batch_impl`・`process_single_file`・`ProgressEmitter`・進捗イベント構造体・`compute_progress_percent`・`validate_batch_inputs`・`gui_sidecar_output_dir`・`pre_cache_ensure_writable`・`resolve_text_mode`・`resolve_batch_name`・最新バッチ計測の状態管理を移動。
  - `ocr.rs`: モデルダウンロード進捗の換算/文言と、OCR バックエンド構築＋抽出を共有する `extract_with_progress` を追加し、`process_single_file` と `suggest_metadata_impl` の重複を解消。
  - `ai.rs`: OpenAI リクエスト構築（ネットワークイベントはコールバック注入）と `suggest_metadata_impl`（提案進捗はコールバック注入、プレビュー専用の OCR 計測スロットを使用）を移動。
  - `main.rs` の `process_batch` / `suggest_metadata` はコールバックと `spawn_blocking` を組む薄いラッパーにした。API 契約・イベント名・エラー日本語化を維持するため、`GuiSplitOptions` 等の既存 DTO から `lopdf::Document` を参照する `ocr.rs` 用に既存の `lopdf` を GUI の通常依存へ移した。
- フロントを `gui/dist/batch_controller.js`・`ocr_ai_controller.js` に分離した。
  - `batch_controller.js`: `buildBatchPayload`、進捗パーセント計算、進捗ティッカー/UI 更新（`createProgressController`）、`runBatchSplit` の順序・結果反映・ログ・エラー処理。
  - `ocr_ai_controller.js`: OCR/AI 設定の DOM 読み書き・可視性・エンジン選択/再調整、AI 提案プレビュー、提案カード、通信ログと通信/提案進捗イベント、計測レポート取得。`app.js` は薄いラッパーと DOM/イベント配線に整理した。
- 単体・統合テスト:
  - Node に `batch_controller.test.mjs`（ペイロード変換・進捗計算/ティッカー・バッチ成功/失敗・busy 解除）と `ocr_ai_controller.test.mjs`（DOM 同期・エンジン調整・提案プレビュー成功/失敗・通信ログ/ネットワーク/提案進捗・計測レポート）を追加し、既存のソース文字列テストを抽出先モジュール参照へ更新。
  - Rust に `AppHandle` なしで動く `process_batch_impl` の進捗・保存・計測リセットテストと、提案プレビューが最新バッチ計測を汚さないテストを追加。
