# PBI: `ai/heuristic` の反復構造・元号/漢数字定数と provider/通信ログの重複を整理する

> ステータス: **DONE**（2026-12-28 完了・挙動不変リファクタリング）

## ユーザーストーリー
AI メタデータ保守担当として、`heuristic.rs` に散在する漢数字テーブル・元号配列・繰り返しの年号正規化ブロック・毎回再計算されるカテゴリ分類、`ai/mod.rs` の provider アダプタ/エラー文重複、`openai_compat.rs` の URL 正規化・`call_once` 戻り値・二重マスク、`comm_log.rs` の単一ファイル書換重複を整理したい、なぜならルールやエラー文言の変更が複数箇所に散り、提案結果の回帰リスクが高いから

## ビジネス価値
- ヒューリスティックの年号・漢数字・カテゴリ判定の規則を定数/ヘルパに集約し、仕様追加時の修正箇所を最小化する
- OpenAI 互換プロバイダの設定解決・エラー整形・監査ログ書換を読みやすくし、秘密情報マスクと監査上限の契約を守りやすくする
- 提案結果・エラー文言・監査ログ内容・通信挙動は完全に不変（測定方法: 既存 AI 単体/E2E テスト全緑 + 追加単体テスト）

## 優先度
- 順位: 11 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **1.42**（Reach=5 / Impact=1 / Confidence=0.85 / Effort=3.0 SP）
- 依存関係: なし（Batch 3）

## BDD受け入れシナリオ

```gherkin
Scenario: 年号・漢数字・カテゴリ分類のヒューリスティック結果が従来と一致する
  Given 令和/平成/昭和、4 桁漢数字年、年年度、各種見出し・本文行を含む文書テキストがある
  When heuristic でメタデータ提案と正規化を実行する
  Then 正規化文字列・日付・カテゴリ・タイトル・サマリーは変更前と完全に一致する

Scenario: AI provider の選択とエラー文言が従来どおり振る舞う
  Given auto/apple/heuristic/openai-compat の各プロバイダ設定と、endpoint 未設定の設定がある
  When 提案要求を解決・実行する
  Then 各プロバイダの選択・フォールバック理由・エラー文言・ログは変更前と一致する

Scenario: OpenAI 互換通信と監査ログが従来の契約を保つ
  Given URL の末尾スラッシュ・パス付き・認証キー・日次ログファイルがある
  When 設定正規化、1 回呼び出し、ログ追記/ローテーション/破損隔離を実行する
  Then 正規化 URL・マスク済みエラー・HTTP 挙動・ログ行・破損隔離後の内容は変更前と一致する
```

## 受け入れ基準
- [x] `src/ai/heuristic.rs:328-339`, `1455-1466`, `1210-1221` の漢数字→数字 `match` テーブル重複を `kanji_digit(ch) -> Option<u32>` 等に集約し、`parse_kanji_number` と `parse_four_kanji_year` から共有する（`parse_four_kanji_year` の `○` 対応差は維持）
- [x] 元号配列 `["令和", "平成", "昭和"]` の散在（`401`, `444`, `1357`, `1491` 付近）を定数化し、利用箇所を統一する
- [x] `src/ai/heuristic.rs:1345-1438` `normalize_era_kanji` の同型「consumed 計算 → format! → advance_char_index」ブロック（`1367-1396`, `1404-1424` 等）を接尾辞ヘルパ/テーブルへ集約し、分岐の重複を減らす（出力文字列・消費バイト数は完全一致）
- [x] `src/ai/heuristic.rs:792-827` `classify_category` の三重ループ内で毎回呼ばれる `is_body_sentence` / `chars().count()` を行ごとの事前分類（`(text, is_header_or_body)` 等）へ移し、判定結果を変えずに再計算を除去する
- [x] `src/ai/mod.rs:171-206`, `111-115`, `237-241` の3層 `AppleProvider`/`ProductionAppleProvider`/`AppleProviderAsAdvisor` アダプタを、`AppleAdvisor` が既に `MetadataAdvisor` を実装している点を踏まえて整理する（テスト差し替え点は維持）。`"openai-compat requires endpoint configuration"` の同文重複（`111-115`, `237-241`）を定数/ヘルパ化する
- [x] `src/ai/openai_compat.rs:260-268`, `378-436`, `460-463` の `normalize_base_url` と `authority_hostname` の authority 再計算を渡す形に整理し、`call_once` の `(Option<u16>, Result<(MetadataSuggestion, Option<String>)>)` を名前付き構造体/小さなヘルパ分割で読みやすくする。`suggest` 側の二重 `masked_ai_error`（該当行を実装時に確認）を解消する
- [x] `src/ai/comm_log.rs:302-350`, `398-425` の `log_single` と `compact_single_file` の「fresh records 読込 → corrupt 隔離 → trim → write」重複を `rewrite_single_file(path, push_line: Option<String>)` 等へ統合し、`write_jsonl_line`（`280-284`）と `log_single`（`342-346`）の parent 作成チェック、関数内 2 箇所の `use std::io::Write` を整理する
- [x] 提案結果・正規化文字列・エラー文言・HTTP リクエスト/レスポンス処理・監査ログの内容/上限/保持/隔離を変更しない
- [x] ヒューリスティック・provider 選択・URL 正規化・ログローテーション/破損隔離の単体テストを追加し、`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_ai_provider.rs`、`tests/e2e/e2e_cli.rs` のメタデータ提案/プロバイダ選択関連シナリオを変更なしで全緑にする（ネットワーク非依存テストの範囲）

### 統合テスト
- 既存の OpenAI 互換ローカルサーバテスト・`tests/common/test_server.rs` を使う統合テストを全緑にする

### 単体テスト
- heuristic: `kanji_digit`・`parse_kanji_number`・`parse_four_kanji_year` の全文字、元号 × 元/数字/漢数字 × 年年度/年度/年、`normalize_era_kanji` のゴールデン文字列、`classify_category` の見出し/本文境界
- provider: `AiProvider` 解決とフォールバック理由、endpoint 未設定エラー文言、Apple 差し替え点
- openai_compat: URL 正規化（末尾 `/`・パス・ポート・IPv6/authority）、`call_once` の成功/非 2xx/不正 JSON/欠損、秘密マスクが 1 回だけ適用されること
- comm_log: 追記・ローテーション・破損隔離・`compact_single_file` の残余レコード一致

## 実装アプローチ
- **Outside-In**: AI 関連単体テストと E2E（`e2e_ai_provider`）をベースライン green にし、heuristic のゴールデンテストを先に固定
- **Red-Green-Refactor**: heuristic → ai/mod → openai_compat → comm_log の順に領域ごとに実施
- 縦スライス順:
  1. ベースライン確認と heuristic ゴールデンテスト追加
  2. `heuristic.rs` の定数/テーブル/`normalize_era_kanji`/`classify_category` 整理
  3. `ai/mod.rs` の provider アダプタ・エラー文整理
  4. `openai_compat.rs` の URL/call_once/マスク整理
  5. `comm_log.rs` の単一ファイル書換共通化
  6. 単体テスト追加 → `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: heuristic は純粋関数中心。通信は既存 `MetadataAdvisor` 注入とローカルテストサーバで検証
- 非機能要件: 秘密情報マスク・通信境界（`I7`）・監査ログ 8MiB/7 日保持/.corrupt 隔離の契約を変えない。`I3` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "'〇'|'零'|'一'|\[\\\"令和\\\"" src/ai/heuristic.rs
sed -n '1345,1438p' src/ai/heuristic.rs
sed -n '792,827p' src/ai/heuristic.rs
rg -n "AppleProvider|ProductionAppleProvider|openai-compat requires endpoint configuration" src/ai/mod.rs
rg -n "normalize_base_url|authority_hostname|fn call_once|masked_ai_error" src/ai/openai_compat.rs
rg -n "fn log_single|fn compact_single_file|fn write_jsonl_line|use std::io::Write" src/ai/comm_log.rs
```
確認結果:
- 漢数字テーブルは `parse_kanji_number` と `parse_four_kanji_year` でほぼ重複（後者のみ `○` を含む）
- 元号配列が複数箇所に直接記述
- `normalize_era_kanji` は同型ブロック多数、`classify_category` はループ内で再計算
- `ai/mod.rs` に provider アダプタ 3 層と同文エラー 2 箇所
- `openai_compat.rs` の `normalize_base_url` と `authority_hostname` が authority を二重計算、`call_once` のタプル戻り値が読みにくい
- `comm_log.rs` の `log_single` と `compact_single_file` がほぼ同一の書換手順

### 実装手順
1. ベースライン確認と heuristic のゴールデン/境界テスト追加
2. `kanji_digit`/元号定数/年号正規化ヘルパを実装して `heuristic.rs` を整理
3. `classify_category` の行事前分類を導入し、判定結果一致をテスト
4. `ai/mod.rs` の provider 構造見直しとエラー文案共通化
5. `openai_compat.rs` の URL 正規化/`call_once` 構造化/二重マスク確認・解消
6. `comm_log.rs` の書換共通化
7. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- `parse_four_kanji_year` は `〇`/`零`/`○` の 3 種、`parse_kanji_number` は `〇`/`零` の 2 種。共通化で受容文字集合を広げない
- `normalize_era_kanji` は `年年度` の重複補正・4 桁漢数字年・ASCII 年後の補正の順序が仕様。文字列バイト長と `advance_char_index` の整合を崩さない
- `classify_category` のキーワード優先順位・スコア計算・本文判定の意味を変えない（事前計算は高速化と読みやすさのみ）
- `openai_compat.rs` のマスクは二重適用で `***` が増えないか確認する。URL 正規化は末尾スラッシュ/ポート/IPv6 の既存テストで固定する
- `comm_log.rs` の 8MiB 上限・7 日保持・破損 `.corrupt` 隔離を絶対に変えない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] コードレビュー完了（提案結果・エラー文言・監査ログ不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する（並列 PBI 実装中のため本ブランチでは触れず、統合時に実施）

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `src/ai/heuristic.rs`
  - 漢数字変換を `kanji_digit` に集約（`parse_four_kanji_year` の `○` 対応差は維持）
  - 元号名+西暦基点を `JAPANESE_ERAS` 定数に統一
  - `normalize_era_kanji` の接尾辞処理を `ERA_YEAR_SUFFIXES` + `emit_era_year` に集約（`年年度`・4 桁漢数字年・元号の処理順序と消費バイト数を維持）
  - `classify_category` で行ごとの見出し/本文判定を事前計算
- `src/ai/mod.rs`
  - `AppleProvider` を `MetadataAdvisor` の拡張とし、`AppleAdvisor` を直接本番実装に採用（`ProductionAppleProvider` / `AppleProviderAsAdvisor` を削除、テスト差し替え点は維持）
  - endpoint 未設定エラー文言を `OPENAI_COMPAT_ENDPOINT_ERROR` / `openai_compat_endpoint_error` に集約
- `src/ai/openai_compat.rs`
  - `authority_hostname` が authority を受け取る形に変更し再計算を除去
  - `call_once` の戻り値を `CallOutcome` 構造体に整理し、成功レスポンス解析を `parse_success_text` に分離
  - `suggest` のエラーログで二重マスクを解消（監査ログ・返却エラーともマスク 1 回）
- `src/ai/comm_log.rs`
  - `log_single` / `compact_single_file` を `rewrite_single_file(path, push_line)` に共通化
  - parent ディレクトリ作成を `ensure_parent_dir` に集約し、`use std::io::Write` をモジュール先頭へ移動
- `src/ai/apple.rs` は変更なし

### 追加テスト
- heuristic: `kanji_digit` 全文字、`parse_kanji_number`、`parse_four_kanji_year`（`〇`/`零`/`○` と範囲外）、元号 × 元/数字/漢数字 × 年年度/年度/年とゴールデン文字列、`classify_category` の 60/61 文字境界・本文文・旧実装参照との一致
- provider: `CliAiProvider`→`AiProvider` 変換、endpoint 未設定エラー文言の一致、明示 Apple の非フォールバック
- openai_compat: `authority_hostname`、URL 正規化（末尾 `/`・パス・ポート・IPv6・大文字スキーム）、`call_once` の成功/非 2xx/不正 JSON/欠損、エラー/レスポンス本文のマスク 1 回適用
- comm_log: `compact_single_file` の残余レコード一致と破損隔離、存在しないパスの purge no-op、単一ファイルログの親ディレクトリ作成（0700）

### 検証結果
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` → 全緑
  - fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査すべて成功
  - Rust: 849 tests run, 849 passed, 0 skipped（うち AI 関連 75 テスト）
  - Node: 282 tests pass / 0 fail
