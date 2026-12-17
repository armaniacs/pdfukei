# PBI: AI エンドポイント URL と秘密情報の扱いを強化する

ステータス: DONE

優先度: 順位4 / RICE 8.1（Reach 6 × Impact 3 × Conf 0.9 / Effort 2）
依存: 01 完了後（`src/ai/openai_compat.rs` を共有）

## ユーザーストーリー

OpenAI 互換プロバイダ利用者として、API キーや URL に含めた資格情報が平文で送信されたりログに残ったりしないようにしたい、なぜなら `--ai-base-url` は自由入力であり、HTTP の URL や userinfo を含む URL を渡すと秘密情報が漏れるから。

## ビジネス価値

- API キーが平文 HTTP で送信される危険を防ぎ、URL の資格情報・クエリが監査ログに残らない。
- 設定構造体のデバッグ出力から API キーが漏れる将来バグを防ぐ。
- 測定方法: 危険な URL が拒否され、ログと `Debug` 出力に API キーや URL 資格情報が現れないことをテストで確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: 資格情報を含む URL を拒否する
  Given --ai-base-url に "https://user:pass@api.example.com/v1" を指定する
  When  OpenAI 互換設定を解決する
  Then  設定はエラーになり、userinfo を含む URL は通信にもログにも使われない

Scenario: 非ローカルの平文 HTTP を拒否し、ローカル開発用 HTTP は許可する
  Given --ai-base-url に "http://api.example.com/v1" を指定する
  When  OpenAI 互換設定を解決する
  Then  セキュアでないスキームとしてエラーになる
  But  "http://127.0.0.1:8080/v1" や "http://localhost:8080/v1" はローカル用途として許可される

Scenario: API キーがデバッグ出力や通信ログに出ない
  Given API キーを保持した OpenAiCompatConfig がある
  When  設定を Debug 形式で出力し、通信ログを書き出す
  Then  Debug 出力のキーは伏せられ、通信ログの URL に資格情報やクエリが含まれない
```

## 受け入れ基準

- [x] `normalize_base_url` が userinfo（`@`）・query（`?`）・fragment（`#`）を含む URL を拒否する
- [x] `http://` はループバックホスト（`localhost`, `127.0.0.1`, `[::1]` 等）のみ許可し、それ以外は https を要求する
- [x] `OpenAiCompatConfig` の `Debug` 実装で `api_key` を伏せる（`[REDACTED]` 等）
- [x] 通信ログ・エラー表示に URL の資格情報や API キーが含まれない（`mask_secrets` の対象に URL も含める）
- [x] 既存のローカル HTTP サーバを使う統合テストが通り、`http://h/v1` 等の既存テストは新しい規則に合わせて更新される
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の OpenAI 互換 CLI/GUI テスト（ローカル HTTP サーバ）が通ることを回帰確認する。

### 統合テスト
- `resolve` / `resolve_with_key` の URL 検証とログ出力を、一時ログファイルを使って確認する。

### 単体テスト
- `normalize_base_url` の userinfo / query / fragment / http / https / loopback / IPv6 の境界値テスト。
- `format!("{:?}", config)` に API キー文字列が含まれないことを確認するテスト。
- マスク処理が URL 資格情報を含むエラー・ログで機能することを確認する。

## 実装アプローチ

- Outside-In: URL 検証と秘密情報漏洩のテストを先に書き、Red を確認する。
- Red-Green-Refactor: URL 正規化の検証を追加→Debug 実装→ログのマスクを追加し、既存のローカル HTTP テストをグリーンにする。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし（手動検証で十分。必要なら `url` crate 追加も検討するが、依存追加は最小限にする）。
- 既存の `normalize_base_url("https://example.com/v1/")` 等の正常系は維持する。
- URL のホスト判定は IPv6 のブラケット表記とポート付きを考慮する。
- `mask_secrets` は API キーを引数に取るが、ログの `endpoint_url` は `api_key` 以外の秘密も含み得るため、URL 側で秘密を拒否するのが第一防衛線。
- ユーザー向けの挙動変更（非ローカル HTTP の拒否）は README・CHANGELOG に必要に応じて追記する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "normalize_base_url|derive\(Debug|api_key|endpoint_url|mask_secrets" src/ai/openai_compat.rs
```

確認時点の実装:
- `src/ai/openai_compat.rs:200-239` の `normalize_base_url` は scheme が http/https であれば通す。userinfo/query/fragment の検査はない。
- `src/ai/openai_compat.rs:68-83` の `OpenAiCompatConfig` は `#[derive(Debug, Clone)]` で `api_key: String` を持つ。
- `src/ai/openai_compat.rs:790-808` の `CommRecord` は `endpoint_url` をそのまま保存する。`mask_secrets` は API キー文字列しか置換しない。
- 既存テスト `src/ai/openai_compat.rs:967-980` は `http://127.0.0.1` と `https://example.com` を想定している。`config_resolution_prefers_flags_and_requires_key_from_env` は `http://h/v1` を使うため、新しい規則に合わせて `http://127.0.0.1:9/v1` 等へ更新する。

### 実装手順

1. `normalize_base_url` のテストに userinfo / query / fragment / 非ループバック http / ループバック http のケースを追加し、Red を確認する。
2. `normalize_base_url` で `rest` の authority 部分（最初の `/` より前）に `@` がないこと、URL 全体に `?` や `#` がないことを確認する。scheme が http の場合はホストが loopback であることを確認する。
3. `OpenAiCompatConfig` の `Debug` を手書き実装に置き換え、`api_key` を `[REDACTED]` にする。
4. `endpoint_url` をログに保存する前に、資格情報を含まないことが保証された URL だけを使う（上記検証で既に保証されるが、`mask_secrets` の対象に API キーが URL エンコードされている場合も考慮するか確認する）。
5. 既存のローカル HTTP テストを更新し、全テストと `make ci` を実行する。

### 落とし穴

- `rest.contains('@')` だけで URL 全体を見るとパス中の `@` を誤検知する。authority（scheme の `://` 以降、最初の `/` まで）に限定する。
- `http://localhost` と `http://127.0.0.1`、`http://[::1]` を許可対象にする。ポート付きも許可する。
- `https://` のままでも userinfo は拒否する。資格情報を URL に埋め込む運用自体を防ぐ。
- 04 の後に 06・08 が同じファイルを触る。関数名 `normalize_base_url` の公開シグネチャは既存呼び出しを壊さないよう維持する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [ ] コードレビュー完了
- [x] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合） — README/CHANGELOG は本タスクの編集対象外のため未変更
