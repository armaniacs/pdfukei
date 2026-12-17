# PBI: OpenAI 互換リクエストの送信ボディと監査ログの生成を 1 箇所にまとめる

ステータス: DONE

優先度: 順位8 / RICE 4.0（Reach 4 × Impact 1 × Conf 1.0 / Effort 1）
依存: 04・06 完了後（`src/ai/openai_compat.rs` を共有）

## ユーザーストーリー

OpenAI 互換プロバイダ利用者・監査担当として、通信ログに記載されたリクエストボディが実際に送信された内容と常に一致してほしい、なぜなら現在は送信用とログ用に同じ JSON を 2 回組み立てており、片方だけ変更すると監査ログが実送信とずれるから。

## ビジネス価値

- 監査ログの信頼性を確保し、送信内容と記録内容の乖離を防ぐ。
- リクエスト形式の変更箇所が 1 つになり、システムプロンプトやメッセージ構造の変更が安全になる。
- 測定方法: ローカルサーバが受け取ったリクエストボディとログの `request_body` が一致することをテストで確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: 送信したリクエストとログの内容が一致する
  Given ローカルの OpenAI 互換サーバが 1 回応答するように設定されている
  When  pdfukei がメタデータ提案を実行する
  Then  サーバが受け取ったリクエストボディと通信ログの request_body は同じ JSON 内容である

Scenario: 既存の成功・失敗ログの契約が保たれる
  Given 成功応答または HTTP エラー応答を返すサーバがある
  When  メタデータ提案を実行する
  Then  通信ログの masked ヘッダ・レスポンスステータス・エラー内容は従来どおり記録される
```

## 受け入れ基準

- [x] `OpenAiCompatAdvisor` に `request_body(&self, context: &str) -> serde_json::Value` 相当の単一生成関数を設け、`call_once` と `suggest` の両方がそれを使う
- [x] 送信ボディと監査ログ用ボディの二重定義がなくなる
- [x] 既存の通信ログ・シークレットマスク・HTTP エラーのテストがすべて通る
- [x] ローカルサーバ受信ボディとログの `request_body` の一致を確認する回帰テストを追加する
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の OpenAI 互換通信テストを回帰として通す。

### 統合テスト
- ローカル TCP サーバで受信した JSON とログファイルの `request_body` を比較するテストを追加する（既存の `serve_canned` を再利用）。

### 単体テスト
- `request_body` がモデル名・system/user メッセージ・システムプロンプトを従来どおり含むことを確認する。

## 実装アプローチ

- Outside-In: ログ一致の統合テストを先に追加し、現状のコードで通ることを確認（または重複の一方を変更した場合に落ちるテストを用意）してから単一関数へ抽出する。
- Red-Green-Refactor: 抽出後も既存のログ形式・マスクが変わらないことをテストで固定する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- 抽出する関数は `serde_json::Value` を返し、送信時は `send_json(&body)`、ログ時は同じ `body` を `CommRecord` に渡す。所有権の扱いを工夫し不要な clone を避ける。
- `suggest` では `call_once` の結果からログ用に `request_body` をもう一度作っている。関数抽出で十分だが、可能なら `call_once` 側で生成した body を返す設計も検討する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "let body = serde_json::json!|request_body|system_prompt" src/ai/openai_compat.rs
sed -n '664,690p' src/ai/openai_compat.rs
sed -n '780,810p' src/ai/openai_compat.rs
```

確認時点の実装:
- `src/ai/openai_compat.rs:668-674`（`call_once` 内）と `783-789`（`suggest` 内）で同一の JSON（`model` と `messages` の system/user）を組み立てている。
- `CommRecord` の `request_body` に後者の値が入る。

### 実装手順

1. ローカルサーバ受信ボディとログの `request_body` を比較するテストを追加する。
2. `fn request_body(&self, context: &str) -> serde_json::Value` を `OpenAiCompatAdvisor` に追加し、`call_once` と `suggest` の両方を置き換える。
3. 既存の `success_path_reports_events_and_masks_key_in_log` と `http_error_is_logged_and_reported_without_key_leak` が通ることを確認する。
4. `make ci` を実行する。

### 落とし穴

- `send_json` はシリアライズのため参照で十分。ログ用に `Value` を clone する必要があるか、所有権を移すかを確認する。
- API キーはボディには含まれないが、ログのマスク処理を壊さない。リクエストボディの key は `model` / `messages` のまま維持する。
- 06 のログ権限変更と同じファイルを触るため、06 完了後に着手する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [ ] コードレビュー完了
- [x] リファクタリング完了（`OpenAiCompatAdvisor::request_body` に単一化）
- [x] ドキュメント更新済み（必要な場合: ユーザー向け仕様変更なしのためドキュメント更新は不要）

## 実装メモ

- `OpenAiCompatAdvisor::request_body(&self, context: &str) -> serde_json::Value` を追加し、`call_once` の送信パス（`send_json(&body)`）と `suggest` の `CommRecord.request_body` の両方をこの関数の戻り値に統一。
- 追加テスト: 単体 `request_body_contains_model_messages_and_system_prompt`（model / system・user メッセージ / システムプロンプトの契約を固定）、統合 `logged_request_body_matches_body_received_by_server`（`serve_canned` で受信した JSON とログの `request_body` を `serde_json::Value` として比較）。
- 既存の成功・HTTP エラーログ、マスク、URL サニタイズ、ログ権限のテストは変更なしで通過。`make ci` 全通過。
