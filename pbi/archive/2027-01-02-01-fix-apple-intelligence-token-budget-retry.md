# PBI: Apple Intelligence のトークン予算制御・クロス SDK 分類・段階縮小リトライを実装する

> **ステータス**: **DONE**（コミット: `96e6bba`, `aa90da0`）
> **ラウンド**: AI 命名・2 段階フォールバック（2027-01-02）— 台帳: [2027-01-02-00-backlog-ai-naming-fallback.md](2027-01-02-00-backlog-ai-naming-fallback.md)

## ユーザーストーリー
macOS 26+ で「自動（オンデバイス）」AI メタデータ提案を使う利用者として、長文の日本語スキャン PDF でも 4,096 トークン上限超過で落ちずに Apple Intelligence でファイル名・分類・要約を生成してほしい、なぜなら現在はプロンプト二重投入と SDK 世代差により実文書で AI 命名が失敗しルールベースへ落ちてしまうから

## ビジネス価値
- 長文日本語入試 PDF 等（2,500〜4,000 文字級）で、オンデバイス AI が原則 1 回の推論で完走し、ファイル名・分類・要約の品質を取り戻す（測定方法: `make e2e-real-apple` の長文日本語入試 PDF 回帰 E2E が `provider_used == "apple"`・`fallback_reason == null`・`category == "試験・評価"` でパスすること）
- 仮に初回でコンテキスト上限を超過しても、macOS 26/27 双方で超過エラーを捕捉して段階縮小リトライ（最大 3 回）し、AI 完走率を高める（測定方法: `src/ai/apple_bridge.swift` の 3 層エラー分類・4 試行ループと `build.rs` の SDK 能力検出テスト）
- Apple Intelligence がオフ・準備中・非対応端末の場合は推論を起動せず即座に構造化コード（`apple_unavailable: [<code>]`）を返し、利用不可と推論失敗を正確に区別する（測定方法: `src/ai/apple.rs` と `src/ai/mod.rs` の 13 コード単体テスト、および二重プレフィックス不在アサーション）

## BDD 受け入れシナリオ

```gherkin
Scenario: 長文日本語入試 PDF でも Apple Intelligence が事前予算制御で完走する
  Given Apple Intelligence が有効な macOS 上で pdfukei を実行する
  When 表紙・長文設問・解答用紙ヘッダーを含む約 3,200 文字の日本語入試 PDF に対して自動（オンデバイス）でメタデータ提案を行う
  Then コンテキスト上限を超過せず Apple Intelligence が提案を返す
  And fallback_reason は null であり、カテゴリは「試験・評価」になる

Scenario: 初回推論でコンテキスト上限を超過した場合に段階縮小リトライで完走を狙う
  Given オンデバイスモデルのコンテキスト上限をわずかに超える文書テキストが渡される
  When macOS 26 または macOS 27 ランタイム上で上限超過エラーが発生する
  Then ブリッジは新しいセッションで最大 3 回まで行境界を保ってテキストを縮小し、後半では最小指示とプロンプト内スキーマ省略へ切り替えて再試行する
  And 全試行で超過した場合のみ構造化コード context_exceeded を伴う apple_failed を返す

Scenario: Apple Intelligence が利用不可または明示指定失敗時にサイレント縮退しない
  Given Apple Intelligence がオフ、モデル準備中、またはハードウェア非対応である
  When 自動（オンデバイス）でメタデータ提案を実行する
  Then 推論を起動せずに構造化コード付き apple_unavailable 理由を記録してルールベース提案を返す
  And AI プロバイダに apple を明示指定した場合はサイレントにフォールバックせず Apple Intelligence を含むエラーを返す
```

## 受け入れ基準
- [x] `src/ai/apple_sdk_flags.rs` と `build.rs` で `.swiftinterface` の実シンボル（`func tokenCount(for ` + `var contextSize` / `enum LanguageModelError`）を検出し、macOS 26 CI と macOS 27 ローカル双方で `-D PDFUKEI_FM_SDK_26_4` / `-D PDFUKEI_FM_SDK_27` が正しく切り替わる
- [x] `src/ai/heuristic.rs` に `APPLE_MAX_CONTEXT_CHARS = 900`、`sample_apple_context`、`distill_apple_context` を追加し、既存 `sample_context`（`MAX_CONTEXT_CHARS = 1500`）は不変維持する
- [x] `src/ai/mod.rs` に `build_apple_metadata_instructions()`（上限 260 文字）と `build_apple_minimal_instructions()`（上限 100 文字）を追加し、既存 `build_metadata_instructions()`（OpenAI 互換用）は不変維持する
- [x] `src/ai/apple_bridge.swift` で `SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)`、事前 `availability` 検査、事前トークン予算調整（`maximumResponseTokens = 320`, `systemSafetyMarginTokens = 450`）、`GenerationOptions(sampling: .greedy)` 互換、3 層クロス SDK エラー分類、4 試行段階縮小リトライを実装する
- [x] `src/ai/apple.rs` と `src/ai/mod.rs` で 13 種の `AppleErrorCode` を `apple_unavailable: [<code>] <detail>` / `apple_failed: [<code>] <detail>` へ正規化し、二重プレフィックス（`AI metadata suggestion failed: Apple Intelligence inference error:`）を排除する
- [x] `tests/e2e/e2e_ai_metadata.rs` に `e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow` を追加し、`Makefile` の `e2e-real-apple` から実行できるようにする
- [x] `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 make ci` および `make e2e-real-apple` が全パスする

## テスト戦略（t_wada スタイル）

### E2E テスト
- `tests/e2e/e2e_ai_metadata.rs::e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow`（`PDFUKEI_TEST_REAL_APPLE=1`）: UTF-16BE BOM 付き 8 ページ日本語入試 PDF（約 3,200 文字）で `provider_used == "apple"`, `fallback_reason == null`, `category == "試験・評価"` を検証
- 既存の `e2e_explicit_apple_never_silently_falls_back` および `e2e_ai_provider::e2e_auto_never_touches_the_network` を無変更で通過

### 統合テスト
- `tests/guards/architecture_guard.rs`: `apple_bridge_uses_macos26_sdk_compatible_generation_options`（`GenerationOptions(sampling: .greedy)` 維持・`samplingMode:` 不在）と `build_rs_enforces_strict_apple_intelligence_env_gate` を通過
- `src/ai/mod.rs` のテスト: `AppleAdvisor` 構造化エラーが `suggest_with_fallback` で二重プレフィックスなしに `apple_unavailable` / `apple_failed` へ変換されること、汎用モックの未コード化エラーが従来どおり `apple_failed:` を維持すること

### 単体テスト
- `src/ai/apple_sdk_flags.rs`: macOS 26.0 / 26.4 / 27.0 / 部分一致の `.swiftinterface` 断片に対する `-D` フラグ検出
- `src/ai/heuristic.rs`: `sample_apple_context` / `distill_apple_context`（ノイズ行除去・全ノイズ退避・冒頭/末尾配分・行境界切り詰め・上限順守）
- `src/ai/mod.rs`: Apple 向け通常/最小指示文の文字数上限ガード（260 / 100 文字）
- `src/ai/apple.rs`: 全 13 `AppleErrorCode` の文字列/プレフィックス変換、ブリッジ JSON 解析（`code` 有無）、`parse_coded_error`

## 実装アプローチ
- **Outside-In**: まず SDK 検出・蒸留・指示文・実機回帰テストを追加して失敗を確認してから、Swift ブリッジ・Rust 境界・エラー分類を順に実装する
- **Red-Green-Refactor**: 各タスクでテスト追加 → 失敗確認 → 最小実装 → 通過確認のサイクルを回す
- **互換性維持**: `MetadataSuggestion` の JSON キー構成、`sample_context`、`build_metadata_instructions()`、`GenerationOptions(sampling: .greedy)` を壊さない

## 見積もり
5 SP（Swift ブリッジ・`build.rs`・Rust `src/ai/` 4 ファイル・実機 E2E テスト）

## 技術的考慮事項
- 依存関係: なし（先頭 PBI）
- テスタビリティ: SDK 能力検出は `src/ai/apple_sdk_flags.rs` へ分離して `build.rs` から `include!` し、`src/ai/apple.rs` から `#[cfg(test)]` で単体テストする。プロバイダ切替・エラー分類は `AppleProvider` / `AppleErrorCode` 境界で実機なしに検証する
- 非機能要件: `auto` はオフライン完結（ネットワーク送信ゼロ）、推論タイムアウト 120 秒維持、`OwnedFmString` による FFI メモリ解放維持

## 実装者向け注記

### 現状コードの確認（着手前調査済み）
```text
src/ai/heuristic.rs:12       MAX_CONTEXT_CHARS = 1500
src/ai/mod.rs:242            build_metadata_instructions()（12カテゴリ説明込み、約550文字）
src/ai/apple.rs:39           AppleAdvisor::suggest で truncate_chars(trimmed, MAX_CONTEXT_CHARS)
src/ai/apple_bridge.swift:96 GenerationOptions(sampling: .greedy)（architecture_guard.rs:593 で固定）
src/ai/apple_bridge.swift:120 GenerationError.exceededContextWindowSize のみ単発 800 文字リトライ
src/pdf_text/cmap.rs:384     decode_text_bytes が \xFE\xFF UTF-16BE BOM をネイティブ復号
tests/e2e/e2e_ai_metadata.rs:475 e2e_explicit_apple_never_silently_falls_back
```
すべて未実装（`tokenCount` / `LanguageModelError` / `availability` / `distill_apple_context` / `AppleErrorCode` はコードベース内に存在しない）ことを確認済み。

### 実装手順（縦スライス順）
1. `src/ai/apple_sdk_flags.rs` と `build.rs` で SDK 能力検出を追加・単体テスト通過
2. `src/ai/heuristic.rs` に `APPLE_MAX_CONTEXT_CHARS` / `sample_apple_context` / `distill_apple_context` を追加・単体テスト通過
3. `src/ai/mod.rs` に圧縮指示文（通常 260 文字 / 最小 100 文字）と長さガードテストを追加
4. `src/ai/apple_bridge.swift` をガードレール設定・可用性事前確認・事前予算調整・3 層分類・4 試行リトライへ更新
5. `src/ai/apple.rs` と `src/ai/mod.rs` で 13 種の `AppleErrorCode` と二重プレフィックス排除を実装・単体テスト通過
6. `tests/e2e/e2e_ai_metadata.rs` と `Makefile` に長文日本語入試 PDF 実機回帰 E2E を追加

### 落とし穴
- `tests/guards/architecture_guard.rs:593` が `GenerationOptions(sampling: .greedy)` の完全一致を検査している。`maximumResponseTokens` は `var options = GenerationOptions(sampling: .greedy); options.maximumResponseTokens = maxResponseTokens` の形で設定すること
- macOS 27 SDK の `.swiftinterface` は `func tokenCount(for prompt:` のように `for` の後ろがスペース区切り（コロンなし）
- リトライ時は必ず新規 `LanguageModelSession` を生成すること（失敗セッションの履歴汚染を防ぐため）
- `src/pipeline.rs` は変更しないこと

## 検証記録（2027-01-02）
- `RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 CLANG_MODULE_CACHE_PATH=/tmp/pdfukei-clang-module-cache make ci`: exit 0（fmt / clippy `-D warnings` / `node --check` / JS 360 passed / `bash -n` / `py_compile` / Python 40 passed / JSON / workspace nextest）
- `RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 CLANG_MODULE_CACHE_PATH=/tmp/pdfukei-clang-module-cache TEST_RUNNER=cargo-test make test`: 計 1,127 passed, 0 failed, 0 ignored（lib 698 / bin 9 / e2e 99 / guards 64 / integration 162 / pdfukei-gui 86 / doc-tests 9）
- `RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 CLANG_MODULE_CACHE_PATH=/tmp/pdfukei-clang-module-cache make e2e-real-apple`: 3/3 passed（`e2e_explicit_apple_never_silently_falls_back` 12.23s、`e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow` 4.66s、`e2e_auto_never_touches_the_network` 9.76s）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 既存テスト（`architecture_guard.rs` を含む）が削減・緩和なしでパスする
- [x] `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 make ci` がパスする
- [x] `make e2e-real-apple`（長文日本語入試 PDF 回帰含む）がパスする
- [ ] コードレビューおよびリファクタリング確認完了（PR レビュー待ち）
- [x] `CHANGELOG.md` および本 PBI ステータス更新済み
