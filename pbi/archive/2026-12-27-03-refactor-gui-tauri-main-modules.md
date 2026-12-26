# PBI: Tauri main.rs の DTO・エラー整形・単体テストを責務別モジュールへ分離する

> ステータス: **DONE**（2026-12-27 実装・検証完了・挙動不変リファクタリング）

## ユーザーストーリー
Tauri バックエンドの保守担当として、`gui/src-tauri/src/main.rs`（4,114行）からオプション DTO と変換・検証、エラー文言整形、巨大な単体テストモジュールを責務別ファイルへ分離し、`main.rs` をコマンド登録と薄いエントリーポイントに近づけたい、なぜなら現在は本番コード1,345行とテスト2,769行が1ファイルに混在し、コマンドやオプションを1つ変更するたびに4,000行超のファイルを編集することになるから

## ビジネス価値
- GUI バックエンドの変更を「DTO/設定契約」「エラー表示」「コマンド実行」「テスト」の責務へ分け、レビューと影響範囲確認を容易にする
- すべての Tauri コマンド名・パラメータ名・返却 JSON・イベント名・エラー文言・既存単体/Node 契約テストを**完全に不変**に保つ
- ソース文字列検査に依存した結合を減らし、各モジュールの責務と同じ場所にテストを置く

## 優先度
- 順位: 次ラウンド候補（2026-12-27 PBI 化）。RICE 採点は次ラウンド台帳で実施予定
- 依存: なし（`2026-12-26-09` 適用後の状態を前提）

## BDD受け入れシナリオ

```gherkin
Scenario: GUI のコマンド契約と JSON 互換性が完全に維持される
  Given 既存の camelCase ペイロードで inspect / preview / batch / suggest / speculative 等のコマンドを呼ぶ
  When モジュール分離後の Tauri バックエンドがリクエストを処理する
  Then コマンド名・引数名・返却 JSON のキーと型・イベント名・進捗通知の順序は変更前と一致する

Scenario: オプション検証とエラー表示が従来どおりである
  Given 不正な分割オプション・清書オプション・AI 設定または未知フィールドを含むペイロード
  When 対象コマンドまたは変換関数を実行する
  Then 変更前と同じバリデーション結果・PdfukeiError バリアント・日本語エラー文言が返る

Scenario: 単体テストと契約テストが移動後も同じ検査力を持つ
  Given 分離前の `cargo test -p pdfukei-gui` と GUI Node 契約テスト
  When `main.rs` から DTO・エラー整形・単体テストを別ファイルへ移動した状態でテストを実行する
  Then 既存の全テストが同じアサーションで成功し、`include_str!("main.rs")` や `readFileSync(main.rs)` に依存するテストも移動先ファイルを含めて契約を検証する
```

## 受け入れ基準
- [x] オプション/設定 DTO とその変換・検証（`GuiDewarpMesh` / `GuiCleanPageOverride` / `GuiCleanOptions` / `GuiCleanFileOverrides` / `GuiSplitOptions` / `GuiOcrOptions` / `GuiAiRequestOptions` / `GuiSuggestOptions` 等）を専用モジュール（例: `gui/src-tauri/src/dto.rs` または `options.rs`）へ分離する。`serde(rename_all = "camelCase")`・`deny_unknown_fields`・`flatten`・`pub(crate)` 可視性は不変
- [x] `format_gui_error` と同名の表示契約テストを専用モジュール（例: `error_format.rs`）へ分離し、全 `PdfukeiError` バリアントの日本語文言・テストを維持する
- [x] `main.rs` の `#[cfg(test)] mod tests { ... }`（2,769行）を `tests.rs` 等へ移動し、`main.rs` は `#[cfg(test)] mod tests;` のみにする。テストのアサーション内容は削除・弱化しない
- [x] `main.rs` 内の `include_str!("main.rs")` によるソース文字列テスト（2662行付近・4006行付近）と `gui/tests/*.test.mjs` の `readFileSync(main.rs)` 依存テストは、移動先モジュールを含めて契約を検証するよう更新する（または同等以上の行動契約テストへ置換する）
- [x] `main.rs` は Tauri 起動（`main()` / `invoke_handler!` 登録）とコマンドハンドラの薄い定義中心に縮小し、必要に応じてシステム系コマンド群を別モジュールへ分離する。公開コマンド一覧・コマンド署名・戻り値型は不変
- [x] 既存の `ai.rs` / `batch.rs` / `preview.rs` / `ocr.rs` との責務境界を悪化させず、循環依存・不要な `pub` 公開を増やさない。新規クレート・依存追加は行わない
- [x] `cargo test -p pdfukei-gui`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node --test gui/tests/*.test.mjs` が全緑
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` でリリース `.app` バンドルと組み込みモデル検証を通す
- 既存の GUI バックエンド統合挙動（コマンド経由の preview/batch/suggest/speculative）を Rust 単体/統合テストで回帰させる

### 統合テスト
- `cargo test -p pdfukei-gui` の既存 67 件超（`tests.rs` 移動後も同等件数）を回帰
- `gui/tests/*.test.mjs` の Rust 側契約を読む約20ファイルのテストを、モジュール分離後も同じ契約を検証するよう更新して全件 green
- `option_boundary.test.mjs` の JS↔Rust フィールド一致ガードが新モジュール構成でも実フィールドを検査すること

### 単体テスト
- DTO デシリアライズ互換（camelCase、未知フィールド拒否、旧ペイロードの default）の既存テストを移動先モジュールで維持・追加
- `format_gui_error` の全バリアント網羅テストを維持
- 変換・検証ヘルパー（`parse_gui_rotate_pages`、`parse_gui_page_overrides`、`resolve_gui_split_options` 等）の境界値テストを移動先で維持

## 実装アプローチ
- **Outside-In**: まず既存の Rust/Node テストをベースライン green にし、移動前後で同じ契約が検証されることを確認しながら進める
- **Red-Green-Refactor**: 各抽出ごとに移動 → テストの参照先更新 → 全テスト green を繰り返す
- 手順:
  1. ベースライン確認: `cargo test -p pdfukei-gui`、`node --test gui/tests/*.test.mjs`
  2. `format_gui_error`（表示専用の葉）と関連テストを `error_format.rs` へ移動し、`pub(crate)` で再公開
  3. DTO・変換・検証を `dto.rs`（または `options.rs`）へ移動し、`batch.rs` / `ai.rs` / `preview.rs` の import を更新
  4. `#[cfg(test)] mod tests` を `tests.rs` へ移動し、`include_str!("main.rs")` テストの参照ファイルを更新（必要なら複数ファイルを連結して検査）
  5. システム系の小さなコマンド群を必要に応じ `system.rs` へ分離し、`main.rs` を起動・登録・薄いハンドラ中心にする
  6. `gui/tests/*.test.mjs` の `main.rs` 文字列参照を新構成に合わせて更新し、全ゲートを実行

## 見積もり
- SP: 5（1スプリント内。DTO/エラー/テスト/コマンドの段階分離と契約テスト更新を含む）

## 技術的考慮事項
- 依存関係: なし。既存モジュール `ai.rs` / `batch.rs` / `preview.rs` / `ocr.rs` との import 方向を維持し、`main.rs` からの一方向参照にする
- テスタビリティ: ソース文字列テストは可能な限り振る舞いテストへ寄せるが、Tauri 起動コードのような配線検証は複数ソースファイルを読み込む形で同等の検査力を維持する
- 非機能要件: ビルド時間・バイナリ構成を悪化させない。`#[tauri::command]` の登録漏れ・重複、`dead_code` / clippy `-D warnings` を出さない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
wc -l gui/src-tauri/src/main.rs
grep -n "^#\\[tauri::command\\]\\|^struct \\|^fn format_gui_error\\|^#\\[cfg(test)\\]" gui/src-tauri/src/main.rs
grep -rn 'readFileSync.*main\.rs\|include_str!("main.rs")' gui/tests gui/src-tauri/src
```
確認結果:
- `main.rs` は 4,114 行（本番コード 1,345 行 + `#[cfg(test)] mod tests` 2,769 行）。テストモジュールは 1346 行から開始
- `format_gui_error` は 512 行付近、`GuiSplitOptions` 329 行付近、`GuiOcrOptions` 365 行付近、`GuiAiRequestOptions` 427 行付近、`GuiSuggestOptions` 1161 行付近、`main()` 1311 行付近
- 既存の分離済みモジュール: `ai.rs` / `batch.rs` / `preview.rs` / `ocr.rs`。DTO・エラー整形・テストの独立ファイル化は**未実装**
- ソース文字列依存: `main.rs` 内の `include_str!("main.rs")` が 2662 行付近と 4006 行付近にあり、`gui/tests` の約20ファイルが `main.rs` を `readFileSync` して契約を検証している

### 実装手順
1. ベースラインの Rust/Node テスト結果と `format_gui_error` の全バリアント表示を固定する
2. 葉モジュール（`error_format.rs`）→ DTO（`dto.rs`）→ テスト（`tests.rs`）の順に移動し、各段階で `cargo test -p pdfukei-gui` を通す
3. `include_str!` / `readFileSync("main.rs")` テストを、移動先ファイルを含めて検証するよう更新する
4. `main.rs` に残ったコマンドを確認し、責務が明確に分かれるシステム系コマンドだけ追加分離する（過剰分割しない）
5. `cargo clippy --workspace --all-targets -- -D warnings` → `node --test gui/tests/*.test.mjs` → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

### 落とし穴
- `#[tauri::command]` 関数は `tauri::generate_handler![]` に登録されている。モジュール移動時は関数名・可視性・パスを合わせ、登録漏れがないことをテストする
- `serde` の `rename_all = "camelCase"`、`#[serde(default)]`、`deny_unknown_fields`、`flatten` の組み合わせは JS テストのフィールド一致ガードと連動する。移動だけで属性を落とさない
- `GuiAiRequestOptions` は `batch.rs` / `ai.rs` からも参照される `pub(crate)` 型。可視性を狭めすぎるとコンパイルエラーになる
- `include_str!("main.rs")` テストは `main.rs` の文字列分割（`split("#[cfg(test)]")` 等）に依存しているため、抽出後は対象ファイル集合と検索文字列の両方を確認する
- `gui/tests` の正規表現テストは単純に `main.rs` を読んだままだと「分割で関数が見つからない」失敗、または緩い別ファイル検査で偽陽性になる。抽出先を読み、契約が未実装なら必ず落ちるアサーションを維持する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] DTO/エラー整形/単体テストが責務別モジュールへ分離され、`main.rs` が起動・登録・薄いハンドラ中心になっている
- [x] 既存の Rust/Node テストが同等以上の検査力で全緑
- [x] `cargo clippy --workspace --all-targets -- -D warnings`・`cargo fmt --all -- --check`・`node --check` 全緑
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑
- [x] 完了後 `pbi/archive/` へアーカイブし `pbi/2026-12-05-00-backlog.md` を更新

## 完了サマリー（2026-12-27）
- 抽出モジュール: `gui/src-tauri/src/dto.rs`（494行、オプション/設定 DTO・変換・検証・OCRエンジン情報）、`gui/src-tauri/src/error_format.rs`（350行、`format_gui_error` と表示契約テスト）、`gui/src-tauri/src/tests.rs`（2,570行、単体テスト全体）
- `main.rs` は 4,114行 → 739行（起動・`invoke_handler!` 登録・薄いコマンドハンドラ・システム系コマンド）。コマンド名・署名・戻り値型・登録順は不変。`ai.rs` / `batch.rs` / `preview.rs` / `ocr.rs` は無変更で、`main.rs` の `pub(crate) use` 再公開により既存 import 境界を維持
- ソース文字列テスト更新: `tests.rs` の `production_source()` が `main.rs` / `dto.rs` / `error_format.rs` の本番コードを検査。`gui/tests` は DTO 契約を行う `option_boundary` / `prune` / `redact_hidden` / `sidecar` を `dto.rs` 参照へ、`speculative` は従来の検査範囲を保つため `main.rs` + `tests.rs` を参照するよう更新（アサーション削除・弱化なし）
- 検証結果: `cargo test -p pdfukei-gui` 67 pass、`node --test gui/tests/*.test.mjs` 240 pass / 0 fail、`node --check gui/dist/*.js` 全緑、`RUSTC_WRAPPER="" make ci` 全緑（workspace 789 tests pass）、`make e2e-app` 全緑（`.app` バンドル・同梱モデル検証 pass）
- 未実施の手動確認: GUI 実ウィンドウでの目視操作確認（リリース前確認として残す。自動ゲートは既存の Rust/Node 契約テスト＋Tauri リリースビルドで担保）
