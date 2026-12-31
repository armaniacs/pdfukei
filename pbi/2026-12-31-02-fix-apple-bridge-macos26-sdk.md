# PBI: Apple Intelligence ブリッジ macOS 26 SDK 互換修正と厳格ゲート追加

## ユーザーストーリー
macOS（Apple Silicon）利用者およびメンテナとして、公式リリースバイナリと CI ビルドで Apple Intelligence バックエンド（`FoundationModels`）が確実に有効化され、万一コンパイルに失敗したときはサイレントに stub 化されず即座に検知できるようにしたい。なぜなら、`v0.10.6` の `macos-26-arm64` リリースログで `GenerationOptions(samplingMode:)` がコンパイル失敗し、公式バイナリで Apple Intelligence が無効化されていたから。

## ビジネス価値
- 公式 macOS arm64 リリースバイナリ（CLI / `.app`）でオンデバイス Apple Intelligence によるメタデータ提案が意図どおり動作するようになる。
- macOS 26 SDK / macOS 27 SDK の両方で `src/ai/apple_bridge.swift` がコンパイル可能になる。
- `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` ゲートにより、今後の SDK 破壊や Swift API 変更を CI（`ci.yml`）とリリース（`release.yml`）で確実に失敗として検出できる。
- `crates.io` や旧 macOS / Intel Mac / Linux / Windows など環境変数が未設定の環境では、従来の警告付き stub フォールバック互換を維持する。

## BDD受け入れシナリオ

```gherkin
Scenario: macOS 26 SDK と macOS 27 SDK の両方で Apple Intelligence ブリッジがコンパイル・リンクされる
  Given macOS arm64 環境に FoundationModels を含む macOS 26 SDK または macOS 27 SDK がある
  And PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 が設定されている
  When cargo build または cargo test を実行する
  Then src/ai/apple_bridge.swift が GenerationOptions(sampling: .greedy) でコンパイル成功する
  And 実ブリッジがリンクされ AppleAdvisor::is_available() が true を返す

Scenario: 厳格ゲート有効時に swiftc が失敗するとビルドが即座に失敗する
  Given macOS arm64 環境で PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 が設定されている
  And swiftc の実行またはコンパイルが失敗する状態である
  When cargo check -p pdfukei を実行する
  Then stub バックエンドへサイレントにフォールバックしない
  And build.rs が原因と環境変数名を含むエラーメッセージで非 0 終了する

Scenario: 厳格ゲート未設定時は従来どおり警告付き stub へフォールバックする
  Given PDFUKEI_REQUIRE_APPLE_INTELLIGENCE が未設定である
  And swiftc が利用できない・失敗する、または非 arm64-apple-macos ターゲットである
  When cargo check -p pdfukei を実行する
  Then ビルドは成功し、aarch64-apple-macos では warning のみ出して stub にフォールバックする
```

## 受け入れ基準
- [ ] `src/ai/apple_bridge.swift` が `GenerationOptions(sampling: .greedy)` を使用し、コメントを除いたコードに `GenerationOptions(samplingMode:` が残っていない。
- [ ] `build.rs` が `cargo:rerun-if-env-changed=PDFUKEI_REQUIRE_APPLE_INTELLIGENCE` を出力し、`aarch64-apple-macos` 分岐で `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` のとき失敗時に `panic!` する。
- [ ] `x86_64-apple-darwin` / Linux / Windows は早期 return のため `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` でも影響を受けない。
- [ ] `.github/workflows/ci.yml` の `check-workspace-macos` ジョブと `.github/workflows/release.yml` の `build-macos` ジョブに `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE: "1"` が設定されている。
- [ ] サンドボックス内（`swiftc` 失敗環境）の負のテストで、`PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` が実際にビルドを落とすことを確認済み。
- [ ] 実機（`BypassSandbox: true`）で `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` を付けて `cargo nextest run --workspace` と `make e2e-real-apple` が通過する。
- [ ] `make ci` 相当の全静的検査・Python テストが通過する。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 RUSTC_WRAPPER="" make e2e-real-apple` による実 Apple Intelligence E2E 2 本の実行確認。

### 統合テスト
- サンドボックス内での負のテスト（`PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` で `swiftc` 失敗時にビルドが実際に非 0 終了することを確認）。
- `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 RUSTC_WRAPPER="" cargo nextest run --workspace`（全 Rust ユニット・統合・ガード・GUI バックエンドテストを実ブリッジ有効で実行）。

### 単体テスト（ガード）
- `tests/guards/architecture_guard.rs`:
  - `apple_bridge_uses_macos26_sdk_compatible_generation_options`
  - `build_rs_enforces_strict_apple_intelligence_env_gate`
- `scripts/tests/test_render_package_manifests.py`:
  - `test_macos_ci_and_release_require_apple_intelligence_bridge`

## 実装アプローチ
- **Outside-In**: まずガードテスト 3 件を追加して RED を確認する。
- **Red-Green-Refactor**: `src/ai/apple_bridge.swift` → `build.rs` → `.github/workflows/ci.yml` → `.github/workflows/release.yml` の最小変更で GREEN にする。
- **検証**: 負のテスト（実際に落ちる証明）・正のテスト（実ブリッジリンク＋`e2e-real-apple`）・静的検査・全テストを通す。

## 見積もり
2 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`main` / `aa8a55e` ベースで独立完結）。
- SDK 互換性: macOS 27.2 SDK の `FoundationModels.swiftinterface` にて `init(sampling:)` が `@available(macOS 26.0, *)`、`init(samplingMode:)` が `@backDeployed(before: macOS 27.0)` ラッパーであることを確認済み。`apple_bridge.swift` が参照する他の全 API（`DynamicGenerationSchema`, `GenerationSchema`, `LanguageModelSession`, `respond(to:schema:includeSchemaInPrompt:options:)`, `jsonString`, `exceededContextWindowSize`）もすべて `@available(macOS 26.0, *)` である。
- マージ時の注意: `perf/macos-release-build-time` ブランチと両方 PR 化する際は、`.github/workflows/release.yml` の `build-macos` / `build-macos-arm64` 部分に `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE: "1"` を引き継ぐマージ調整が必要。

## 実装者向け注記

### 現状コードの確認
着手前に以下を確認済み（2026-12-31、既実装なし）:
- `v0.10.6` の GitHub Actions `macos-26-arm64` ログ（run `52869133808` / job `163684332820`）で `src/ai/apple_bridge.swift:96:40: error: incorrect argument label in call (have 'samplingMode:', expected 'sampling:')` を確認。
- `git grep -n "pdfukei_apple_intelligence\|apple_bridge" src/ tests/ build.rs .github/ scripts/` で `build.rs` が無条件に `cargo:warning` + stub へ落ちること、および `ci.yml` / `release.yml` に厳格ゲートがないことを確認。

### 実装手順
1. `tests/guards/architecture_guard.rs` と `scripts/tests/test_render_package_manifests.py` にガードテスト 3 件を追加し、RED を確認する。
2. `src/ai/apple_bridge.swift` の 96 行目を `GenerationOptions(sampling: .greedy)` に修正する。
3. `build.rs` に `cargo:rerun-if-env-changed=PDFUKEI_REQUIRE_APPLE_INTELLIGENCE` と `require_apple` 分岐の `panic!` を追加する。
4. `.github/workflows/ci.yml`（`check-workspace-macos`）と `.github/workflows/release.yml`（`build-macos`）に `env: PDFUKEI_REQUIRE_APPLE_INTELLIGENCE: "1"` を追加する。
5. ガードテスト GREEN・負のテスト・正のテスト（`cargo nextest run --workspace` + `make e2e-real-apple`）・静的検査を確認する。

### 落とし穴
- `apple_bridge_uses_macos26_sdk_compatible_generation_options` では、コメント行（`//` 始まり）を除外して `GenerationOptions(samplingMode:` の不在を検査すること（説明コメントでの誤検知を防ぐ）。
- `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` の負のテストは `CARGO_TARGET_DIR=/tmp/pdfukei-strict-apple-neg` など一時ディレクトリで実行し、確認後に削除する。
- macOS 27.2 SDK では `init(sampling:)` に soft deprecation 警告が出るが、macOS 26 SDK 互換を維持するための意図的な選択でありエラーにはならない。

## Definition of Done
- [ ] 全 BDD シナリオに対応する自動テスト（ガード・負のテスト・実機 E2E）がパスする
- [ ] `make ci` 相当の全チェックと `make e2e-real-apple` がパスする
- [ ] PBI が CP932 文字種規約に適合している
- [ ] 次回 macOS CI / リリースで Apple Intelligence ブリッジが有効リンクされたまま通過することを確認できる状態になっている
