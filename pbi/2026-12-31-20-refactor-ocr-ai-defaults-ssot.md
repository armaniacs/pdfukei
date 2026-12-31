# PBI: OCR/AI 既定値を core 定数 SSOT 化し GUI JS parity ガードを追加する

> **ステータス**: **READY**
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）— 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
OCR/AI の既定値（エンジン・最小スコア・API キー環境変数名・タイムアウト秒）を変更する開発者として、core 定数を唯一の正本とし、CLI・GUI Rust・GUI JS の既定値がそこからずれたらテストで即座に検知したい、なぜなら現在は同じ値が Rust の 4 ファイルと GUI JS の 2 ファイルに再ハードコードされ、片方だけ変更してもビルド・既存テストが通ってしまうから

## 優先度
- 台帳: PBI 20（実行順 13 / RICE 3.0: R6 I1 C1.0 E2 / 出所: 拡張性レビュー テーマ2・候補9）
- 依存関係: **PBI 12 完了後**（`src/cli.rs` / `gui/src-tauri/src/dto.rs` を共有。バッチ B2）
- 分類: refactor（既定値・UI 表示・IPC 契約・JSON 契約は不変）
- Confidence 1.0 の根拠: core 側の既存定数と各面の現行リテラル値がすべて一致しており、定数参照への置換と JS parity ガード追加のみで挙動が変わらない

## ビジネス価値
- OCR/AI 既定値の変更が「core 定数 1 箇所 + JS 既定値（parity ガードで同期を強制）」に集約され、面ごとの同期漏れが構造的に検知される（測定方法: 片側の値を変えた負の検証で guard が失敗すること、および Rust 側は定数参照なので変更がコンパイル時に自動伝播すること）
- 将来 OCR エンジン名や AI タイムアウトの既定値を変えたとき、CLI・GUI Rust・GUI JS の値が暗黙に食い違う「既定値ドリフト」を出荷前に防ぐ（測定方法: `make ci` に組み込まれた parity ガードが不一致を検出すること）
- 定数名・参照経路が明示されることで、既定値の意味（例: タイムアウト秒・環境変数名）を追う調査コストが下がる

## 背景（現状と file:line）
- core 側の正本定数（既に public）:
  - `src/ocr/engine.rs:8` — `pub const DEFAULT_ENGINE_ID: &str = "orono-tiny";`（`src/ocr/mod.rs:28` で re-export）
  - `src/ocr/mod.rs:45` — `pub const DEFAULT_OCR_MIN_SCORE: f64 = 0.5;`
  - `src/ai/openai_compat.rs:36` — `pub const DEFAULT_API_KEY_ENV: &str = "PDFUKEI_AI_API_KEY";`
  - `src/ai/openai_compat.rs:38` — `pub const DEFAULT_TIMEOUT_SECS: u64 = 30;`
- 既に SSOT 参照済みの箇所（本 PBI で壊さない対照例）:
  - `src/cli.rs:339` — `ocr_min_score` は `DEFAULT_OCR_MIN_SCORE` を参照
  - `src/cli.rs:730` — `effective_ocr_engine` は `DEFAULT_ENGINE_ID` を参照
  - `gui/src-tauri/src/dto.rs:16,323-325` — `default_ocr_engine` は `DEFAULT_ENGINE_ID` を参照
  - `gui/src-tauri/src/dto.rs:332-338` — `GuiOcrOptions::to_core` は `..OcrOptions::default()` を参照
- 再ハードコードされている箇所（本 PBI の対象）:
  - `src/cli.rs:371` — `#[arg(long, value_name = "ENV_VAR", default_value = "PDFUKEI_AI_API_KEY")]`
  - `src/cli.rs:379` — `#[arg(long, default_value_t = 30)]`（`ai_timeout_secs`）
  - `src/cli.rs:13` — 現状 `DEFAULT_ENGINE_ID, DEFAULT_OCR_DPI, DEFAULT_OCR_MIN_SCORE, OcrOptions` のみ import（AI 定数は未 import）
  - `gui/src-tauri/src/dto.rs:327-329` — `fn default_ocr_min_score() -> f64 { 0.5 }`
  - `gui/src-tauri/src/ai.rs:62` — `.unwrap_or_else(|| "PDFUKEI_AI_API_KEY".to_string())`
  - `gui/src-tauri/src/ai.rs:89` — `timeout_secs: ai.ai_timeout_secs.unwrap_or(30)`
  - `gui/src-tauri/src/ai.rs:8` — `openai_compat` からは `AiNetworkEvent, NetworkReporter` のみ import（既定値定数は未 import）
  - `gui/dist/ai_metadata.js:13-21` — `DEFAULT_OCR_SETTINGS` の `engine: "orono-tiny"`（:15）・`minScore: 0.5`（:18）
  - `gui/dist/ai_metadata.js:23-32` — `DEFAULT_AI_SETTINGS` の `keyEnv: "PDFUKEI_AI_API_KEY"`（:28）・`timeoutSecs: 30`（:29）
  - `gui/dist/ocr_ai_controller.js:277` — `keyEnv: el.aiKeyEnv?.value.trim() || "PDFUKEI_AI_API_KEY"`
- 既存テストの pin（値そのものを守る回帰網。値が不変であることの確認に使う）:
  - `src/cli.rs:1061-1062` — CLI 既定値 `"PDFUKEI_AI_API_KEY"` / `30` の assert
  - `src/ocr/engine.rs:228-229` — `DEFAULT_ENGINE_ID == "orono-tiny"` と registry 先頭一致の assert
  - `gui/src-tauri/src/tests.rs:1285` — IPC で engine 省略時に `"orono-tiny"` になる assert
  - `gui/tests/ai_metadata.test.mjs:92,246` — `timeoutSecs: 30` 等の既定値前提
  - `gui/tests/ocr_ai_controller.test.mjs:139` — keyEnv 空入力時のフォールバック `"PDFUKEI_AI_API_KEY"` の assert
- 既存の guard 前例:
  - `gui/tests/ocr_first_dialog_registry_guard.test.mjs:20-33,61-123` — Rust ソースを fail-closed に解析して JS 側期待値と照合する guard の書式
  - `gui/tests/option_boundary.test.mjs:29-46` — fixture/ソース文字列から Rust 定義を抽出して JS 側と比較する前例
- 問題の核心: JS は Rust の定数を実行時に import できないため値の複製自体は避けられないが、複製が Rust の正本と一致しているかを検査するテストが存在しない。Rust 側の CLI・GUI 既定値も定数参照でなくリテラルなので、正本変更時に黙ってずれる

## BDD受け入れシナリオ

```gherkin
Scenario: Rust 側の既定値が core 定数を参照する
  Given core に DEFAULT_ENGINE_ID / DEFAULT_OCR_MIN_SCORE / DEFAULT_API_KEY_ENV / DEFAULT_TIMEOUT_SECS がある
  When CLI の既定値（ai_api_key_env / ai_timeout_secs / ocr_min_score / OCR engine）と GUI Rust の既定値（GuiOcrOptions / OpenAI 互換リクエスト）を解決する
  Then すべての既定値が core 定数と同一の値になり、CLI ヘルプ・serde 既定値・IPC 既定値は変更前と同一である

Scenario: GUI JS の既定値が Rust の core 定数からずれたら parity ガードが落ちる
  Given gui/tests の JS parity ガードが src/ocr/engine.rs・src/ocr/mod.rs・src/ai/openai_compat.rs の定数定義を解析し、gui/dist/ai_metadata.js の DEFAULT_OCR_SETTINGS / DEFAULT_AI_SETTINGS と比較する
  When JS 側または Rust 側の既定値のどちらか一方だけを変更する
  Then parity ガードが失敗し、どの定数がどちらの値と不一致かが出力される
  And 両方が一致している通常状態ではガードがパスする

Scenario: 既定値の SSOT 化後も表示・IPC 契約・既存挙動が不変である
  Given 既定値の置換と parity ガード追加が完了している
  When 既存の CLI・GUI Rust テストおよび GUI JS テストを実行する
  Then 既定値の実値・CLI ヘルプ文言・README オプション表・GUI の表示文字列（推奨エンジン表示・placeholder を含む）・IPC JSON のキー名と省略時の既定値はすべて変更前と同一である
```

## 受け入れ基準
- [ ] `src/cli.rs` の AI 既定値を core 定数参照へ置換する: `ai_api_key_env`（:371）を `DEFAULT_API_KEY_ENV`、`ai_timeout_secs`（:379）を `DEFAULT_TIMEOUT_SECS` にし、不要なリテラルを残さない（import 追加を含む）。clap の既定値表示・`--help` 出力・`Cli::parse_from(["pdfukei", ...])` の既定値は不変
- [ ] GUI Rust の既定値を core 定数参照へ置換する: `gui/src-tauri/src/dto.rs:327-329` の `default_ocr_min_score` を `DEFAULT_OCR_MIN_SCORE` に、`gui/src-tauri/src/ai.rs:62` を `DEFAULT_API_KEY_ENV` に、`:89` を `DEFAULT_TIMEOUT_SECS` に置換する。`to_core` の構造は PBI 12 の担当（`..OcrOptions::default()` の網羅化は PBI 12）に委ね、本 PBI では重複編集しない
- [ ] GUI JS の parity ガードを `gui/tests/` に新規追加する（例: `ocr_ai_defaults_parity.test.mjs`）。Rust ソースから `DEFAULT_ENGINE_ID`・`DEFAULT_OCR_MIN_SCORE`・`DEFAULT_API_KEY_ENV`・`DEFAULT_TIMEOUT_SECS` の定義値を fail-closed に抽出し、`gui/dist/ai_metadata.js` の `DEFAULT_OCR_SETTINGS.engine` / `.minScore` と `DEFAULT_AI_SETTINGS.keyEnv` / `.timeoutSecs` に一致することを assert する（抽出パターンが崩れたら失敗する）
- [ ] `gui/dist/ocr_ai_controller.js:277` の keyEnv フォールバックを `DEFAULT_AI_SETTINGS.keyEnv`（`ai_metadata.js` から import）参照に統一する（実値は不変。JS 側の既定値複製を `ai_metadata.js` の 1 箇所に寄せる）
- [ ] 既定値・表示・IPC 契約の不変を確認する: CLI 既定値（`src/cli.rs:1061-1062` の pin を含む）、GUI Rust の serde/IPC 既定値（`gui/src-tauri/src/tests.rs:1283-1299` 等）、GUI JS の設定既定値・表示文言（`gui/tests/ai_metadata.test.mjs` / `ocr_ai_controller.test.mjs`）を変更なしで通過させる。IPC のフィールド名・省略可否・JSON キー順・HTML の表示文言/placeholder は変えない
- [ ] 負の検証を実施する（コミットに含めない）: (a) JS 側の既定値を 1 つ変えて parity ガードが失敗すること、(b) Rust 側定数を 1 つ変えて JS 既定値と不一致になりガードが失敗すること（または Rust 側参照箇所のコンパイル時伝播を確認）。復元後に正例パスを確認する
- [ ] `RUSTC_WRAPPER="" make ci` が全緑（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）。`gui/dist` の実行時 JS を変更するため `make e2e-app` も全緑。既存テストの削減・緩和がないこと（件数を記録）
- [ ] ユーザー向け挙動の変更がないため README.md・CHANGELOG.md は原則未変更とし、確認した判断を記録する（既定値・表示文言・オプション表に差分がないこと）

## テスト戦略
- **先に既存 pin を確認**: 変更前に `src/cli.rs:1061-1062`、`src/ocr/engine.rs:228-229`、`gui/src-tauri/src/tests.rs:1283-1299`、`gui/tests/ai_metadata.test.mjs`、`gui/tests/ocr_ai_controller.test.mjs` が Green であることを確認し、置換後も同一テストを無変更で通過させる（既定値・表示・IPC 不変の証明）
- **parity ガード（新規）**: `gui/tests/ocr_ai_defaults_parity.test.mjs`（node:test）を追加。`ocr_first_dialog_registry_guard.test.mjs` と同様に、Rust ソース文字列から `pub const NAME` の定数宣言を正規表現で抽出し、値（文字列リテラル / 数値リテラル）を JS の `DEFAULT_OCR_SETTINGS` / `DEFAULT_AI_SETTINGS` と `assert.equal` で比較する。抽出不能・未発見時は明示的なメッセージで失敗させる fail-closed 設計。`Makefile` の `node --test gui/tests/*.test.mjs` ワイルドカードで `make ci` に自動組み込む
- **Rust 単体**: CLI 既定値の既存テスト（`src/cli.rs:1056-1063`）と GUI の `GuiOcrOptions` 既定値テスト（`gui/src-tauri/src/tests.rs:1283-1299`）を維持。必要なら `default_ocr_min_score() == DEFAULT_OCR_MIN_SCORE` 等の恒等 assert を追加してよい（既存テストの置換・削除はしない）
- **負の検証**: テスト内の一時的な改変ではなく作業ツリー上で値を変えて guard の失敗メッセージを確認し、`git checkout` 等で復元してから正例を再実行（検証差分はコミットしない）
- **最終ゲート**: `RUSTC_WRAPPER="" make ci` と `make e2e-app`（`gui/dist/ocr_ai_controller.js` 変更のため）

## 実装アプローチ
1. **Rust CLI**: `src/cli.rs:13` の import に `crate::ai::openai_compat::{DEFAULT_API_KEY_ENV, DEFAULT_TIMEOUT_SECS}` を追加し、:371 の `default_value` と :379 の `default_value_t` を定数へ置換。clap の属性が定数式を受け付けるかコンパイルで確認し、必要なら `default_value_t = DEFAULT_API_KEY_ENV` 等の等価な書き方を用いる（ヘルプ出力・既定値は不変）
2. **GUI Rust**: `gui/src-tauri/src/dto.rs` に `pdfukei::ocr::DEFAULT_OCR_MIN_SCORE`（または既存 import 経路）を追加し `default_ocr_min_score` を定数返却へ。`gui/src-tauri/src/ai.rs:8` の `openai_compat` import に `DEFAULT_API_KEY_ENV, DEFAULT_TIMEOUT_SECS` を追加し :62 と :89 を置換。`dto.rs` の `to_core` や PBI 12 の網羅化対象には触れない
3. **GUI JS**: `gui/dist/ocr_ai_controller.js` の import に `DEFAULT_AI_SETTINGS` を追加し :277 を `DEFAULT_AI_SETTINGS.keyEnv` に置換（値同一）。`gui/dist/ai_metadata.js` の既定値リテラルは JS 側の正本として残す（Rust を import できないため）
4. **Guard 追加**: `gui/tests/ocr_ai_defaults_parity.test.mjs` を新設し、Rust 3 ファイル（`src/ocr/engine.rs`・`src/ocr/mod.rs`・`src/ai/openai_compat.rs`）から 4 定数を抽出して JS 既定値と照合する。fail-closed の抽出ヘルパは既存 guard を参考にする
5. **検証**: 既存 pin 無変更通過 → 負の検証 → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
- 2 SP（Rust 4 ファイルの定数参照置換・UI 影響なし・JS 1 箇所の参照統一・新規 parity ガード 1 本と負の検証）

## 技術的考慮事項
- **JS は Rust 定数を実行時共有できない**: ゼロビルド ESM のため生成コードやビルド時定数注入は導入しない。`ai_metadata.js` の `DEFAULT_OCR_SETTINGS` / `DEFAULT_AI_SETTINGS` を JS 側の単一表とし、Rust 正本との一致をテストで強制する（既存 `option_boundary.test.mjs` / `ocr_first_dialog_registry_guard.test.mjs` と同じ方式）
- **既定値の意味の境界**: `DEFAULT_OCR_SETTINGS.model: "tiny"`（`gui/dist/ai_metadata.js:16`）はエンジン固有の既定 variant（`EngineDescriptor.default_variant`）であり、本 PBI の対象 4 定数には含めない。`provider: "auto"` 等の GUI 既定値も対象外（AI プロバイダ語彙は既存の台帳送り）。`gui/dist/index.html:376` の placeholder は表示文字列であり実行時既定値ではないため変更しない
- **PBI 12 との共有ファイル**: `src/cli.rs`（clean 構造体リテラル化）と `gui/src-tauri/src/dto.rs`（`GuiOcrOptions::to_core` の網羅化）は PBI 12 が先に編集する。本 PBI は PBI 12 完了後の差分の上で、`default_ocr_min_score` と clap AI 既定値のみを触る。`to_core` の `..OcrOptions::default()` には干渉しない
- **clap 属性の定数式**: clap 4.6 の derive 属性は定数式を受け付ける想定だが、ビルドで確認する。`default_value` / `default_value_t` の選択でヘルプ出力の表示が変わらないよう既存の `cli_help_parity` / `make ci` で確認する
- **fail-closed な guard**: ソース解析は正規表現に依存するため、抽出に失敗した場合はテストをスキップせず明示エラーで落とす（リファクタでパターンが外れたら更新を強制）。複数定義・型注釈の揺れ（`&str` / `f64` / `u64`）を許容する最小限のパターンにする
- **表示・契約の不変**: CLI ヘルプ文言、README オプション表、GUI の「推奨」表示（`ocr_ai_controller.js:52`）、API キー env の placeholder、IPC フィールド名（camelCase）・省略時の扱い（`Option` フィールドの fallback 含む）を変えない

## 実装者向け注記
- 着手前に PBI 12 が完了していること（依存）。`git diff` 等で PBI 12 の `cli.rs` / `dto.rs` 変更を取り込んだ状態から始める。本 PBI の差分に PBI 12 の変更を混ぜない
- `gui/dist/ai_metadata.js` の既定値リテラルを消したり生成化したりしないこと。JS 側の値は現行どおり維持し、parity ガードのみ追加する
- `gui/tests` の既存テスト（特に `ai_metadata.test.mjs` と `ocr_ai_controller.test.mjs`）の期待値を「新しい既定値」に書き換えないこと。値は不変なので既存 assert はそのまま通るはず。通らなければ実装ミスとして扱う
- parity ガードの名前・配置は `gui/tests/*.test.mjs` であれば `Makefile` のワイルドカードに自動で乗る。新規 Rust guard ファイルを `tests/guards/` に追加する場合は単一ハーネス構成のため `tests/guards/main.rs` への mod 追加が必要になる点に注意（JS 側 guard を推奨）
- 負の検証は必ず復元してからコミットし、検証用の改変を残さないこと
- 定数参照化に伴い、`src/cli.rs:1061-1062` 等の既存テストの期待値リテラルは「独立した値の pin」として残してよい（消すと既定値検証が弱くなる）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする（シナリオ 1 = 既存 CLI/GUI Rust テストの無変更通過＋必要最小限の恒等 assert、シナリオ 2 = 新規 parity ガード＋負の検証、シナリオ 3 = 既存 JS/Rust テスト・`make e2e-app` の通過）
- [ ] 受け入れ基準をすべて満たす（上記受け入れ基準の各項目に evidence を記載）
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（`gui/dist` 変更のため）
- [ ] 負の検証を実施し、復元後に正例パスと差分のクリーンさを確認
- [ ] ドキュメント更新済み（ユーザー向け変更なしのため README.md・CHANGELOG.md への記載不要を確認・記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
