# PBI: Apple Intelligence 実機依存の E2E テストを決定論化・opt-in 化する

優先度: 実行順位3 / RICE 16.20（Reach 9 × Impact 2 × Conf 0.9 / Effort 1）
依存: なし（並列可）

## ユーザーストーリー

開発者・CI として、通常の検証が実機 Apple Intelligence の応答待ちに律速されず、短時間で決定的に完了してほしい。なぜなら現在の `make test` / `make ci` は実機の Apple Intelligence ブリッジ呼び出しを含む E2E テストを毎回実行しており、マシンの状態と応答時間に検証が依存しているから。

## ビジネス価値

- 日常の検証時間を短縮する（実測で2テストだけで約208秒、ユーザーCPU はそれぞれ約9秒 / 約5.8秒）。
- 実機の Apple Intelligence 応答・タイムアウトに起因する環境依存フレークを減らす。
- 「実機依存の E2E」と「決定論的な契約テスト」を明示的に分離し、通常検証と実機検証の責務を明確にする。

## BDD受け入れシナリオ

```gherkin
Scenario: 通常の検証は実機 Apple Intelligence の応答を待たずに完了する
  Given 実機 Apple Intelligence の有無・応答時間に関わらない通常の検証環境で
  When  make ci または make test を実行する
  Then  実機ブリッジを起動するテストは実行されず、検証は短時間で決定的に完了する

Scenario: 実機依存の Apple E2E は明示 opt-in でのみ実行される
  Given 実機 Apple Intelligence を検証したい開発者が
  When   opt-in の環境変数または専用ターゲットを指定して E2E を実行する
  Then  実機バイナリの --ai-provider apple / auto 経路が実行され、結果が検証される

Scenario: --ai-provider apple 明示時は silent fallback しない契約が決定論的に固定される
  Given Apple プロバイダが失敗する注入バックエンド（または利用不可）を差し込んだ決定論的テストで
  When   --ai-provider apple を指定してメタデータ提案を解決する
  Then   heuristic へ黙ってフォールバックせず Apple Intelligence の失敗理由を含むエラーになる

Scenario: --ai-provider auto は通信せずにフォールバックする契約が決定論的に固定される
  Given Apple プロバイダが利用不可（または失敗）する注入バックエンドで
  When   --ai-provider auto でメタデータ提案を解決する
  Then   heuristic が採用され fallback_reason が記録され、外部通信は発生しない
```

## 受け入れ基準

- [x] Apple プロバイダの利用可否・推論バックエンドを注入可能にする、または実機依存 E2E を明示 opt-in ゲートへ移す
- [x] 通常のローカル `make ci` / `make test` が実機 Apple Intelligence の応答待ちに依存しない
- [x] `--ai-provider auto` が通信しないこと、`--ai-provider apple` が silent fallback しないことは決定論的テスト（既存 `MetadataAdvisor` fake や注入 seam）で固定する
- [x] 本番の Apple プロバイダ挙動は変えない
- [x] 既存 AI テスト・`make ci` がパスする
- [x] `CHANGELOG.md`（必要なら検証手順ドキュメント）を更新する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 実機依存の `e2e_explicit_apple_never_silently_falls_back` / `e2e_auto_never_touches_the_network` は通常実行から外し、明示 opt-in（環境変数ゲートや専用の実行手順）でのみ実行されるようにする。opt-in 実行時は従来どおり実バイナリで `provider_used` / `fallback_reason` / 通信インジケータを検証する。
- opt-in でない既定実行では、実機ブリッジを呼ぶ経路がテストプロセスから起動されないことを確認する（実行時間・実行テスト一覧の確認を含む）。

### 統合テスト
- 注入 seam（利用可否・推論バックエンドの差し替え）を使い、`suggest_for_provider_with_options` 経由で `AiProvider::Auto` が利用不可時に heuristic＋`fallback_reason` を返し、`AiProvider::Apple` がエラーを返して fallback しないことを固定する。
- 可能なら CLI バイナリの決定論的経路（利用不可を明示できる設定やフェイク）で `--ai-provider apple` のエラーメッセージ、`--ai-provider auto` の provider 選択を検証する。バイナリレベルで注入できない場合は統合レベルまでを契約テストの境界とする。

### 単体テスト
- `src/ai/mod.rs` のテストモジュールにある既存 fake `FailingApple` / `WorkingApple` を活用し、`AppleAdvisor::is_available()` や `bridge_suggest` を直接参照しない形で provider 選択・fallback 理由・silent fallback 禁止の分岐を検証する。
- 注入 seam のデフォルト実装（本番の `AppleAdvisor::is_available()` / `bridge_suggest`）が従来と同一の挙動であることを単体テストで固定する。

## 実装アプローチ

- **Outside-In**: まず既存の実機依存 E2E が通常の `make test` / `make ci` で動く現状を確認し、通常実行が短時間・決定的になることと、決定論的な契約テストが Red になるケース（seam 未導入で実機参照が残る状態）をテストで表現する。
- **Red-Green-Refactor**: `src/ai/mod.rs` の `suggest_for_provider_with_options` が `AppleAdvisor::is_available()` と具象 `AppleAdvisor` を直接決定している箇所へ、利用可否と推論バックエンド（`MetadataAdvisor` 相当）を注入できる最小の seam を導入する。本番呼び出しは既存の実装を渡すだけに保つ。実機依存 E2E は opt-in ゲートへ移し、デフォルトのテスト実行から除外する。グリーン後にテストヘルパーの重複を整理する。

## 見積もり

1 SP

## 技術的考慮事項

- 実機依存の確認済み箇所:
  - `tests/e2e_ai_metadata.rs:378`（テスト本体は 377-407 行）の `e2e_explicit_apple_never_silently_falls_back` が実バイナリで `--ai-provider apple` を実行する。
  - `tests/e2e_ai_provider.rs:304`（テスト本体は 304-349 行）の `e2e_auto_never_touches_the_network` が到達不能 URL を設定しても `auto` 経由で実機 Apple を試行する。コメントにも「Apple Intelligence is genuinely available on some machines (including this one)」とある。
  - `src/ai/mod.rs:176` の `suggest_for_provider_with_options` が 191 行で `AppleAdvisor::is_available()` を直接参照し、`AiProvider::Apple` / `Auto` で具象 `AppleAdvisor` を生成している。
  - `src/ai/apple.rs:40` の `AppleAdvisor::suggest` が `bridge_suggest` を呼び、`src/ai/apple.rs:145` の `bridge_suggest` が Swift ブリッジ `pdfukei_fm_suggest` を呼ぶ。
- 実測: この2テストだけで `make ci` に約208秒（85.05秒 + 122.80秒）かかり、ユーザーCPUはそれぞれ約9秒 / 約5.8秒。`Makefile:78-89` の `test` / `e2e` / `ci` が毎回実行する。
- `src/ai/mod.rs:354-378` に既存のテスト用 fake `FailingApple` / `WorkingApple`（`MetadataAdvisor` 実装）があり、`auto_uses_apple_when_it_succeeds` / `auto_falls_back_with_reason_when_apple_fails` 等で利用されている。
- 既存の opt-in 前例として `#[ignore]` はリポジトリ内の tests に見当たらないため、ゲート方式（環境変数チェックや専用ターゲット追加）を選ぶ場合は `Makefile` とテストの実行条件を揃え、通常の `make test` / `make ci` から確実に外れるようにする。
- `AppleAdvisor::is_available()` の cfg 分岐（`#[cfg(pdfukei_apple_intelligence)]` と非対応スタブ、`src/ai/apple.rs:163-174`）を壊さず、本番の Apple プロバイダ挙動を変えない。
- opt-in 時の実機検証手順（環境変数名・実行コマンド・期待結果・失敗時の見方）を README または該当ドキュメントへ明記し、`CHANGELOG.md` にも検証の決定論化を追記する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "fn e2e_explicit_apple_never_silently_falls_back\|fn e2e_auto_never_touches_the_network" tests/e2e_ai_metadata.rs tests/e2e_ai_provider.rs
grep -n "suggest_for_provider_with_options\|AppleAdvisor::is_available\|FailingApple\|WorkingApple" src/ai/mod.rs
grep -n "fn is_available\|fn bridge_suggest\|pdfukei_fm_suggest" src/ai/apple.rs
grep -n "^test:\|^e2e:\|^e2e-cli:\|^ci:" Makefile
# 実機依存の実測（時間がかかるため必要時のみ）
time cargo test -p pdfukei --test e2e_ai_metadata e2e_explicit_apple_never_silently_falls_back -- --nocapture
time cargo test -p pdfukei --test e2e_ai_provider e2e_auto_never_touches_the_network -- --nocapture
```

### 確認済みの事実

- 上記2テストは実バイナリを起動し、`--ai-provider apple` 明示または `auto` 既定で `AppleAdvisor` → Swift ブリッジに到達し得る。
- `suggest_for_provider_with_options` は provider ごとの分岐を1か所に集約しており、ここが注入 seam 導入の自然な境界になっている。
- `suggest_with_fallback` は既に `Option<&dyn MetadataAdvisor>` を受け取る形で、テスト用 fake も揃っている。

### 実装手順

1. 既存2テストの実行主体と到達経路（バイナリ起動 → `AppleAdvisor` → `bridge_suggest`）を確認し、通常実行から外す方針（環境変数 opt-in か専用ターゲット）を決める。
2. `suggest_for_provider_with_options` にプロバイダ解決（Apple の利用可否判定と advisor 生成）の注入 seam を追加する。本番デフォルトは現状の `AppleAdvisor::is_available()` / `AppleAdvisor` をそのまま使う。
3. 決定論的テストを追加・更新する:
   - `auto` で利用不可/失敗時に heuristic＋`fallback_reason` が付くこと、通信しないこと。
   - `apple` 明示で失敗時にエラーとなり、heuristic へ silent fallback しないこと。
   - デフォルト実装が本番の Apple 挙動から変わっていないこと。
4. 実機依存 E2E を opt-in ゲート配下へ移し、通常 `make test` / `make ci` ではスキップされることを確認する。opt-in 時は従来の検証がそのまま走るようにする。
5. `CHANGELOG.md` と検証手順ドキュメント（実機検証コマンド・環境変数）を更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 実機依存 E2E を単純に削除すると、実機での `--ai-provider apple` / `auto` の最終確認手段が失われる。必ず opt-in 経路として残す。
- `e2e_auto_never_touches_the_network` は `ENV_LOCK` と環境変数の設定・解除を伴うため、opt-in 化しても環境変数の後始末とテスト間排他を維持する。
- 注入 seam のデフォルト値をテスト専用の固定値にしてしまうと本番挙動が変わる。本番は必ず実機判定・実機ブリッジへ委譲し、単体テストでデフォルト配線を固定する。
- 非 Apple ビルド（`#[cfg(not(pdfukei_apple_intelligence))]`）でもテストがコンパイル・パスするよう、cfg 分岐を跨いだテスト設計にする。
- 実装後に `--ignored` や opt-in 実行を忘れて実機経路のテストが破損していないか確認する。可能なら opt-in 用の Makefile ターゲットも用意する。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] 通常の `make test` / `make ci` から実機 Apple Intelligence 呼び出しが除外され、決定論的に完了する
- [x] 実機依存 E2E が明示 opt-in で実行できる
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] 本番の Apple プロバイダ挙動が変わっていないことをテストで確認済み
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md` / 検証手順）