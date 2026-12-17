# PBI: OpenAI 互換 HTTPS 通信の panic を解消し、HTTP エージェント設定を共通化する

ステータス: DONE

優先度: 順位1 / RICE 27.0（Reach 9 × Impact 3 × Conf 1.0 / Effort 1）
依存: なし

## ユーザーストーリー

OpenAI 互換プロバイダ利用者として、`https://` のエンドポイントへ API キー付きで安全に接続したい、なぜなら通常の OpenAI 互換 API は HTTPS であり、現状は最初のリクエストでプロセスが panic して機能が使えないから。

## ビジネス価値

- `--ai-provider openai-compat` と GUI の AI メタデータ機能が HTTPS エンドポイントで動作する。
- HTTP エージェント（TLS provider・タイムアウト・ルート証明書）の設定が 1 箇所に集約され、モデルダウンロードと AI 通信で挙動がずれなくなる。
- 測定方法: HTTPS エージェント構築・接続経路のテストが panic せずエラーまたは成功を返すこと。

## BDD受け入れシナリオ

```gherkin
Scenario: HTTPS の OpenAI 互換エンドポイントへ接続する準備ができる
  Given 共有 HTTP エージェント生成関数がある
  When  OpenAI 互換クライアントが HTTPS エンドポイント向けにエージェントを構築する
  Then  ring CryptoProvider が設定され、panic せずに接続試行の結果（成功またはエラー）が返る
  And   設定したタイムアウトが引き継がれる

Scenario: モデルダウンロードと AI 通信が同じ TLS 設定を使う
  Given アプリケーションにモデルダウンロード用と AI 通信用の 2 つのクライアントがある
  When  それぞれの HTTP エージェントを構築する
  Then  どちらも同じ共有ビルダー経由で構築され、ring provider を明示的に設定している
  And   既存のモデルダウンロードの進捗・SHA-256 検証テストが通る
```

## 受け入れ基準

- [x] `src/ocr/model_store.rs` の `build_http_agent` 相当を共通モジュール（例: `src/net.rs`）へ移動し、モデルダウンロードと `src/ai/openai_compat.rs` の両方がそれを使う
- [x] `openai_compat` のエージェントが ring CryptoProvider を設定し、HTTPS リクエストで panic しない
- [x] タイムアウトは呼び出し元の設定（AI は `config.timeout`、モデルは従来の 120 秒）を維持する
- [x] HTTPS を模した（ローカル TCP リスナーへ `https://` で接続し TLS ハンドシェイクを失敗させる）テストで panic せずエラーになることを固定する
- [x] `cargo test` と `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI/GUI テストとローカル HTTP サーバによる OpenAI 互換通信テストを回帰として通す。

### 統合テスト
- 共有エージェントが開く HTTPS 接続が panic せず `Result` のエラーになることを、到達不能な HTTPS URL で確認する。

### 単体テスト
- 共通 HTTP エージェントビルダーがタイムアウトと TLS 設定を保持して構築できることを確認する。
- `openai_compat` のエージェント構築経路が共通ビルダーを呼ぶことをテスト（またはコード構造ガード）で固定する。

## 実装アプローチ

- Outside-In: `openai_compat` の HTTPS 経路テストを先に書き、panic（RED）を確認してから共通化する。
- Red-Green-Refactor: 共通モジュール抽出→両呼び出し元の置換→既存テストのグリーン確認。
- グリーン後に重複した `ureq::Agent::new_with_config` 呼び出しが残っていないことを確認する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし（`ureq`・`rustls` は既存）。
- 原因: `Cargo.toml` は `ureq` に `rustls-no-provider`、`rustls` に `ring` を指定しているが、`openai_compat.rs` は provider 未設定のエージェントを作る。ureq 3.6 は `CryptoProvider::get_default()` も設定されていない場合に panic する。
- 非機能要件: セキュリティ上、TLS 検証を無効化しない。`ureq` のデフォルトのルート証明書設定を維持する。
- モジュール依存の向き: `ai` から `ocr::model_store` を参照する形にせず、両者から中立な共通モジュールへ置く。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "build_http_agent|Agent::new_with_config|rustls_crypto_provider|install_default" src/
rg -n "rustls-no-provider|rustls =" Cargo.toml
```

確認時点の実装:
- `src/ocr/model_store.rs:656-665`: `build_http_agent` が `unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))` を設定している。
- `src/ai/openai_compat.rs:676-681`: デフォルト設定の `ureq::Agent` を毎回構築している（provider 未設定）。
- 既存の OpenAI 互換テストは `http://127.0.0.1` のローカルサーバのみ。

### 実装手順

1. `openai_compat` で `https://127.0.0.1:9/v1/chat/completions` を対象にしたテストを追加し、現状で panic することを確認する。
2. `src/net.rs`（または `src/http.rs`）を新設し、`build_http_agent(timeout: Duration) -> ureq::Agent` を移す。`src/lib.rs` にモジュールを追加する。
3. `src/ocr/model_store.rs` の呼び出し元・テストを共通モジュール参照へ更新する。
4. `openai_compat.rs` の `call_once` で `build_http_agent(self.config.timeout)` を使い、`http_status_as_error(false)` など必要な設定は共通ビルダーの引数または戻り値で表現する（AI 側のステータス扱いを壊さないこと）。
5. 全テストと `make ci` を実行し、グリーン後に共通化の重複が残っていないか見直す。

### 落とし穴

- `ureq` の `http_status_as_error(false)` は AI 側の HTTP ステータス分類に必要。共通化で既定値を変えるとエラー処理テストが壊れる。
- `#[allow(deprecated)]` が `build_http_agent` に付いている理由（`unversioned_rustls_crypto_provider` の非推奨警告）を引き継ぐ。clippy `-D warnings` を維持する。
- 実ネットワークへアクセスするテストは書かず、ローカルまたは到達不能アドレスで完結させる。
- GUI バックエンド（`gui/src-tauri`）も同じコアライブラリを使うため、修正はルートクレートに置く。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（既存 E2E/統合テスト回帰 + 単体/結合テスト追加）
- [x] `make ci` が通る
- [ ] コードレビュー完了
- [x] リファクタリング完了（重複した HTTP エージェント設定の除去）
- [x] ドキュメント更新済み（必要な場合: CLI/ユーザー向け仕様変更なしのためドキュメント更新は不要）

## 実装メモ

- `src/net.rs` に `build_http_agent(timeout, http_status_as_error)` を新設し、`rustls` + `ring` の CryptoProvider を明示設定。
- `src/ocr/model_store.rs` はタイムアウト 120 秒・`http_status_as_error(true)`（従来の既定）、`src/ai/openai_compat.rs` は `config.timeout`・`http_status_as_error(false)` で共通ビルダーを利用。
- `tests/architecture_guard.rs` の `allowed_network_files` に `src/net.rs` を追加（ガードのコメント「新しいネットワークモジュールはこのガードを更新する」に従う）。
