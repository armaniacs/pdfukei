# PBI: `src/ai/openai_compat.rs` から監査ログ処理を `src/ai/comm_log.rs` へ分離する

> ステータス: **実装・ローカル CI 完了（PR レビュー・アーカイブ待ち）**（2026-12-27 作成・挙動不変リファクタリング）

## ユーザーストーリー
AI メタデータ支援の保守担当として、`src/ai/openai_compat.rs`（総 1,806 行 / 本番 1,032 行 / テスト 774 行）の行 222〜739 に同居する監査ログ・秘密情報マスク・保持期限・ローテーション・破損行隔離を新設 `src/ai/comm_log.rs` へ分離したい、なぜなら HTTP 通信クライアントと監査ログ永続化の変更理由が混在し、監査ログ側が意図せずネットワーク境界（`allowed_network_files`）に同居しているから

## ビジネス価値
- HTTP リクエスト/レスポンス解析と JSONL 監査ログ永続化の変更理由を分離し、マスク処理や保持規約の変更を通信コードと独立して保守・テストできるようにする
- `src/ai/comm_log.rs` を `allowed_network_files` に含めないことで、監査ログ層がネットワークを持たないことを既存 I7 ガードで自動強制する
- 利用者向けのログ形式・マスク動作・7 日保持・8MiB 上限・`.corrupt` 隔離・提案失敗時の非致命化は完全に不変（測定方法: `openai_compat` / `comm_log` 単体テスト・`e2e_ai_provider`・`architecture_guard` の全緑）

## 優先度
- 順位: 2 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **3.80**（Reach=6 / Impact=2 / Confidence=0.95 / Effort=3.0 SP）
- 根拠: 境界が極めて明確（行 222〜739 の約 515 行が独立した監査ログ責務）で工数が小さく、分離するだけで I7 境界の厳格化とテスト分離が同時に得られるため P0 扱い
- 依存関係: なし（実行バッチ: **Batch 1**・04/06/07 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後も AI 通信の監査ログ記録と提案結果の挙動が不変である
  Given OpenAI 互換プロバイダが明示選択され、日次ディレクトリまたは単一ファイルログが指定されている
  When メタデータ提案リクエストを実行し、成功またはエラー応答を受け取る
  Then 秘密情報をマスクした JSONL レコードが従来どおり記録され、ログ書き込み失敗が発生しても提案結果の成否は左右されない

Scenario: 秘密情報マスクと保持・上限ローテーションを通信なしで単独検証できる
  Given API キーや認証ヘッダを含む記録データ、7 日超の古い記録、上限 8MiB を超える記録列、破損 JSONL 行
  When 監査ログモジュールのマスク・整理・隔離処理を実行する
  Then 機密値がマスクされ、期限切れ記録が削除され、最新 1 件を残して 8MiB 以内に縮小され、破損行が .corrupt ファイルへ隔離される

Scenario: 監査ログモジュールが I7 非ネットワーク境界に自動的に収まる
  Given 分割後の src/ai/comm_log.rs と src/ai/openai_compat.rs
  When アーキテクチャガードおよび HTTP エージェント構築ガードを実行する
  Then src/ai/comm_log.rs は allowed_network_files に登録されず非ネットワークを強制され、openai_compat.rs の build_http_agent 検査も従来どおり成功する
```

## 受け入れ基準
- [x] 新設 `src/ai/comm_log.rs` へ以下の監査ログ責務（現在 `src/ai/openai_compat.rs` 行 222〜739 付近）を移動する:
  - 定数: `LOG_RETENTION_DAYS`, `SINGLE_FILE_MAX_BYTES`, `SINGLE_FILE_QUARANTINE_SUFFIX`
  - URL サニタイズ: `sanitize_url_for_log`（`authority_hostname` / `is_loopback_host` / `normalize_base_url` で共有する補助は重複なく一方向依存にする）
  - マスク処理: `mask_secrets`, `is_sensitive_header_name`, `masked_headers`
  - UTC 日付計算: `days_from_civil`, `days_since_epoch`, `date_stamp`, `rfc3339_utc`, `parse_ymd_days`, `parse_record_days`, `parse_daily_filename`
  - ログ型・永続化: `CommLogTarget`, `default_comm_log_dir`, `CommRecord`, `AiCommLogger`, `ensure_private_log_dir`, `single_file_quarantine_path`, `trim_single_file_records`
- [x] `src/ai/mod.rs` に `pub mod comm_log;`（または `mod comm_log;`）を追加し、`src/ai/openai_compat.rs` で全公開シンボルを `pub use super::comm_log::{...};` で再エクスポートして、`gui/src-tauri/src/main.rs` 等の既存 import を破壊しない（`mod comm_log;` を採用し、既存公開 API 面を不変に維持）
- [x] `src/ai/comm_log.rs` を `tests/guards/architecture_guard.rs:512-517` の `allowed_network_files` に**追加しない**
- [x] `src/net.rs:185` の `include_str!("ai/openai_compat.rs")` が変更なしでそのまま pass する（`http_agent()` / `build_http_agent(` を `openai_compat.rs` に残す）
- [x] `2026-12-26-10` の契約（監査ログ書き込み失敗が提案結果の成否を左右しない best-effort、8MiB 上限＋7 日保持＋最新 1 件保証、破損行の `.corrupt` 隔離、ディレクトリ 0700 / ファイル権限）を完全維持する
- [x] `openai_compat.rs` の既存テスト 24 件のうち監査ログ系テストを `comm_log.rs` 側へ移し、`tests/e2e/e2e_ai_provider.rs` が無変更で全緑である（`comm_log` 9 件 + `openai_compat` 15 件 = 24 件）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_ai_provider.rs` を無変更で通し、マスク済みレコード出力・インジケータ表示・不正設定拒否の挙動不変を確認する

### 統合テスト
- `tests/guards/architecture_guard.rs` で `src/ai/comm_log.rs` が非ネットワークであることを確認し、`src/net.rs` の HTTP エージェント構築ガードも pass させる

### 単体テスト
- `comm_log.rs`: URL サニタイズ、ヘッダ/本文の秘密情報マスク、UTC 日付計算、日次パージ、単一ファイル 8MiB 上限・最新 1 件維持、`.corrupt` 隔離、プライベート権限
- `openai_compat.rs`: URL 正規化、ループバック判定、HTTP リクエスト/レスポンス解析、提案確定後の best-effort ログ記録失敗時挙動

## 実装アプローチ
- **Outside-In**: まず `cargo test -p pdfukei --lib openai_compat`・`--test e2e e2e_ai_provider`・`--test guards architecture_guard` をベースライン green にする
- **Red-Green-Refactor**: 公開再エクスポート契約を保ちつつ `comm_log.rs` を切り出し、テストを移動してその都度コンパイル・テスト green を維持する
- 縦スライス順:
  1. ベースラインテスト実行と移動対象シンボルの確認
  2. `src/ai/comm_log.rs` を新設して定数・マスク・日付計算・`CommLogTarget` / `CommRecord` / `AiCommLogger` を移動
  3. `src/ai/mod.rs` のモジュール宣言追加と `openai_compat.rs` の `pub use super::comm_log::{...};` 再エクスポート
  4. ログ系ユニットテストを `comm_log.rs` へ移動し、重複 helper が残っていないことを確認
  5. `RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API 変更なし
- テスタビリティ: `comm_log.rs` は `ureq` や `OpenAiCompatAdvisor` を一切知らずにファイルシステムと純粋関数のみでテストできる
- 非機能要件: `I7`（ネットワーク境界）の自動強制強化。ログファイル上限（8MiB）・保持日数（7 日）・UNIX ディレクトリ権限（0700）を維持する

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl " src/ai/openai_compat.rs
git grep -n "openai_compat" src/ tests/ gui/src-tauri/src/
```
確認結果:
- `src/ai/openai_compat.rs` は総 1,806 行（本番 1,032 行 + `mod tests` 774 行、`#[test]` 24 件）。`src/ai/comm_log.rs` は未作成
- ログ関連シンボルは行 35〜43 と行 222〜739 付近にまとまっている（ただし `authority_hostname` 244 行・`is_loopback_host` 265 行・`normalize_base_url` 276 行・`url_encode_component` 350 行は通信設定側と共有・近接しているため、一方向依存になるよう配置を整理すること）
- 外部呼び出し元: `src/ai/mod.rs`、`src/main.rs`、`gui/src-tauri/src/ai.rs`、`gui/src-tauri/src/main.rs`（`AiCommLogger`, `CommLogTarget`, `default_comm_log_dir` を `pdfukei::ai::openai_compat` 経由で import）
- ガード参照: `tests/guards/architecture_guard.rs:516`、`src/net.rs:185`

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib openai_compat`、`--test e2e e2e_ai_provider`、`--test guards architecture_guard`
2. `src/ai/comm_log.rs` を作成し、監査ログ定数・マスク・日付計算・`CommLogTarget` / `CommRecord` / `AiCommLogger`・単一ファイル整理関数を移動する
3. `src/ai/mod.rs` と `src/ai/openai_compat.rs` を配線し、既存 `pub use` パスを維持する（`openai_compat.rs` 側に `http_agent()` / `build_http_agent(` を残す）
4. `openai_compat.rs` 内のログ系テストを `comm_log.rs` 側へ移設し、両方のテストを実行する
5. `RUSTC_WRAPPER="" make ci` を実行して全緑を確認する

### 落とし穴
- `src/ai/comm_log.rs` を `tests/guards/architecture_guard.rs` の `allowed_network_files` に追加してはならない（非ネットワーク強制が目的）
- `src/net.rs:185` の `include_str!("ai/openai_compat.rs")` が `build_http_agent(` の存在を検査しているため、HTTP エージェント構築は必ず `openai_compat.rs` に残す
- `gui/src-tauri/src/main.rs:10` は `pdfukei::ai::openai_compat::{AiCommLogger, CommLogTarget, default_comm_log_dir}` を import しているため、再エクスポートを漏らすと GUI ビルドが失敗する
- `2026-12-26-10` で導入した best-effort 契約（提案確定後にログ記録し、書き込み失敗は提案結果のエラーにしない）・8MiB 上限・7 日保持・最新 1 件の保持保証・`.corrupt` 隔離・`0700` ディレクトリ権限を変更しない
- `sanitize_url_for_log` が `authority_hostname` 等を呼ぶ場合、URL 解析ヘルパーを重複定義せず依存を一方向（`openai_compat` → `comm_log` または共通ヘルパー関数共有）に保つ

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（I7 境界と best-effort 監査ログ契約を確認）
- [ ] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

### 実装記録（2026-12-27）
- `src/ai/comm_log.rs`（771 行）を新設し、定数・URL サニタイズ・秘密情報マスク・UTC 日付計算・`CommLogTarget` / `default_comm_log_dir` / `CommRecord` / `AiCommLogger`・単一ファイル整理処理および監査ログ系単体テスト 9 件を移動した。`sanitize_url_for_log` は `authority_hostname` 等に依存しないため、URL 解析補助の重複はゼロで依存は `openai_compat` → `comm_log` の一方向のみ。
- `src/ai/mod.rs` は `mod comm_log;` とし、`src/ai/openai_compat.rs`（1,065 行）は全公開シンボルを `pub use super::comm_log::{...};` で再エクスポート、`sanitize_url_for_log` / `masked_headers` を `pub(super)` 経由で利用した。`http_agent()` / `build_http_agent(` は `openai_compat.rs` に残し、`tests/guards/architecture_guard.rs` および `src/net.rs` は無変更。
- `src/ai/comm_log.rs` は `ureq` / `reqwest` / `std::net` / `TcpStream` / `UdpSocket` を一切含まない非ネットワークモジュール。
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` が終了コード 0（`cargo fmt`、`cargo clippy -D warnings`、JS 240 件、Python 20 件、bash/py_compile/JSON 検査、ワークスペース全テスト 798 件パス）。
