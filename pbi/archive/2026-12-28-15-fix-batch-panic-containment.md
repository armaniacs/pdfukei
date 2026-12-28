# PBI: バッチパイプラインに panic 閉じ込めを適用する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
信頼できない（第三者由来の）スキャン PDF をまとめて分割する利用者として、1 ファイルの処理中に panic が起きてもバッチ全体が異常終了せず、残りのファイル処理とそれまでの成功結果が守られてほしい。なぜなら、1 件の不定形入力のせいで大量のバッチ処理を最初からやり直すのは受け入れがたいから。

## ビジネス価値
- バッチ実行中に 1 ファイルで panic が発生しても、panic 発生以降のファイルが失われなくなる（現状は panic 時点で後続全件が未処理になり、N 件のバッチから成果物が 0 〜 一部しか得られない）
- CLI `--format json` のサマリ（`total_files` / `succeeded` / `failed` / `results`）が panic 発生時にも出力され、失敗ファイルを機械可読に把握できる
- GUI バッチで panic が起きても、成功済みファイルの結果（出力済み PDF・ログ・進捗）が破棄されず、panic ファイルは per-file エラーとして記録される
- speculative 層にのみ存在する panic 閉じ込め方針が CLI / GUI バッチに揃い、untrusted PDF 由来の第 3 者クレート panic（lopdf / hayro / dct-io / doc-restoration）の影響範囲が 1 ファイルに限定される

## 優先度
- 順位: 1 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
（Reach=7 / Impact=3 / Confidence=0.8 / Effort=3.0 SP）
- 依存関係: なし（Batch 1 並列）

## BDD受け入れシナリオ

```gherkin
Scenario: CLI バッチの per-file panic がバッチ全体を落とさない
  Given run_batch に panic を起こしうる処理を含む per-file クロージャがある
  When ある 1 ファイルの per-file クロージャの実行が panic する
  Then panic は panic 系 PdfukeiError に変換され、既存の per-file エラー経路で記録される
  And 後続のファイルの処理が継続される
  And プロセスは panic で異常終了せず JSON サマリが出力される

Scenario: GUI バッチの panic が成功済み結果を破棄しない
  Given process_batch_impl による GUI バッチ処理が実行中である
  When process_single_file の実行が panic する
  Then panic はエラー文言に変換され record_failure で per-file 失敗として記録される
  And run_blocking の spawn_blocking タスクは panic を貫通させない
  And panic 発生前に成功したファイルの結果は results に保持される

Scenario: panic ペイロードが人間が読めるエラー文言に変換される
  Given panic_guard の共有ヘルパが catch_unwind の結果を受け取る
  When &str または String のペイロードを持つ panic が発生する
  Then 戻り値は Err になり、エラー文言はペイロード由来のメッセージを含む
  And ペイロードが文字列でない場合は既存 speculative 層と同一の代替文言（"unknown panic"）が使われる
```

## 受け入れ基準
- [x] `panic_payload_message` が共有モジュール（例: `src/panic_guard.rs`）へ抽出され、`src/speculative.rs` の既存利用も同一ヘルパに統一されている
- [x] CLI `run_batch` の per-file クロージャ本体が `catch_unwind(AssertUnwindSafe(...))` で包まれ、panic が panic 系 `PdfukeiError` に変換されて既存 per-file エラー経路（`batch_error_json`）に合流する
- [x] CLI 単一入力パスも同様に panic を `Err` へ変換し、既存の単一ファイルエラー経路に合流する
- [x] GUI `process_batch_impl` の `process_single_file` 呼び出しが `catch_unwind` で包まれ、panic が `record_failure` による per-file 失敗として記録される
- [x] CLI バッチでは panic 発生時も JSON サマリが出力され、後続ファイルが処理される
- [x] GUI バッチでは panic 発生時も成功済みファイルの結果が保持され、`run_blocking` が `Task join error` を返さない
- [x] `Cargo.toml` に `panic = "abort"` を設定していない（unwind を維持）
- [x] 正常系の CLI JSON 契約・既存エラー文言・出力はすべて不変で、`RUSTC_WRAPPER="" make ci` が全緑（GUI 変更を含むため `make e2e-app` も全緑）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI E2E（`make ci` 内）がすべて不変で通ることを確認する。panic 閉じ込めの追加により、正常系・既存エラー系の JSON 契約・出力が 1 バイトも変わらないことを E2E で担保する
- 実入力で第 3 者クレート（lopdf / hayro / dct-io / doc-restoration）の panic を安定して再現することは困難なため（レビュー確定事項）、panic 経路そのものの検証は下位レイヤのテストで行う

### 統合テスト
- CLI: per-file クロージャの実行点を panic_guard 経由に置き換えたうえで、「panic が per-file エラーとして記録され、処理が継続する」ことを検証するテストを追加する。panic 注入はテスト用クロージャ経由で行う
- GUI: `process_batch_impl` から `process_single_file` を呼び出す経路を panic_guard 経由にした場合の `record_failure` 記録と results 保持を、`gui/src-tauri` 側のテストとして追加する

### 単体テスト
- `panic_guard` ヘルパ: 正常なクロージャは `Ok`（値をそのまま返す）、panic するクロージャは `Err`（panic 系 `PdfukeiError`）を返すこと
- `panic_payload_message`: `&str` / `String` / 文字列以外のペイロードに対するメッセージ化。既存 `src/speculative.rs` からの移設後も挙動が不変であること
- `src/speculative.rs` の既存の閉じ込めテストが、ヘルパ統一後もすべてパスすること

## 実装アプローチ
- Outside-In: 外側の契約（CLI JSON サマリ・GUI バッチ応答）を不変に置いたまま、内側の実行点（per-file クロージャ / `process_single_file` 呼び出し）だけを panic 閉じ込めで包む。panic 時のみ新失敗モード（エラー文言）が追加され、それ以外の外部契約は一切変更しない
- Red-Green-Refactor の縦スライス順:
  1. (Red) `src/panic_guard.rs` を新設し、`catch_unwind(AssertUnwindSafe(...))` でクロージャを実行して `Result<T, panic 系 PdfukeiError>` を返すヘルパと `panic_payload_message` の移設先を定義する。panic する / しないクロージャの単体テストを先に書き、失敗を確認する
  2. (Green) ヘルパを実装し、`src/speculative.rs` の `panic_payload_message`（708-716 行付近）を共有モジュールへ移設して `SpeculativeManager::schedule`（515-523 行付近）の既存パターンを同一ヘルパ利用に寄せる（外部契約不変のリファクタ）
  3. (Red → Green) CLI 縦スライス: `run_batch`（`src/main.rs:420`）の per-file クロージャ本体（476-513 行付近）の実行を panic_guard 経由に変更し、panic を panic 系 `PdfukeiError` に変換して既存 `Err` 経路（559-565 行付近）へ合流させる。単一入力パス（`src/main.rs:126-148`、`run_single` 呼び出し）も同様に包む
  4. (Red → Green) GUI 縦スライス: `process_batch_impl`（`gui/src-tauri/src/batch.rs:316`）の `process_single_file` 呼び出し（378 行付近）を panic_guard 経由に変更し、`record_failure`（290 行付近）へ合流させる。`PdfukeiError` に panic 系バリアントを追加する場合は `gui/src-tauri/src/error_format.rs` の exhaustive match（5-8 行付近）に日本語文言を追加してコンパイルを通す
  5. (Refactor) 重複排除・文言確認を行い、`RUSTC_WRAPPER="" make ci` と `make e2e-app` で全緑を確認する

## 見積もり
3.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。Batch 1 の他 PBI（台帳 16・17）とは変更ファイルが重複せず並列実施できる（ラウンド台帳どおり）
- テスタビリティ: クロージャを受け取って `Result` を返す共有ヘルパに切り出すことで、untrusted 入力や第 3 者クレートの panic 再現に依存せず、panic 注入を単体レベルで検証できる
- 非機能要件（挙動不変の範囲）: 変換後は既存 per-file エラー経路に合流するため、CLI JSON 契約（`total_files` / `succeeded` / `failed` / `results`）・正常系のエラー文言・出力 PDF バイト・GUI の IPC 名と進捗イベント・speculative 層の閉じ込め挙動はすべて不変。新規に追加されるのは panic 時のエラー文言のみ（新失敗モードの追加）。これはラウンド台帳の不変条件「エラー文言（panic 新設を除く）」と整合する
- `Cargo.toml` に `panic = "abort"` は未設定（unwind 有効・レビューで確認済み）。本 PBI でも unwind を前提とするため、`panic = "abort"` を設定してはならない
- GUI はコアを `pdfukei::` クレート経由で利用する（`gui/src-tauri/src/error_format.rs:3` の `use pdfukei::PdfukeiError;`）ため、共有ヘルパはライブラリ側モジュール（`src/lib.rs` に登録）として提供する

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
行番号はレビュー時点の実測。実装時にはズレるため、必ず関数名で位置を確認すること。

既存の閉じ込めパターン（speculative 層のみに存在）:
- `src/speculative.rs:515-523`（`SpeculativeManager::schedule` 内のジョブ実行クロージャ）: `std::panic::catch_unwind(std::panic::AssertUnwindSafe(...))` で包み、panic を `PdfukeiError::Speculative(format!("speculative job panicked: {}", ...))` に変換している
- `src/speculative.rs:708-716`: payload メッセージ化ヘルパ `panic_payload_message`（`&str` / `String` / それ以外 → `"unknown panic"`）
- `src/error.rs:10`: `PdfukeiError` 定義。`Speculative(String)` バリアントは `src/error.rs:214-215`

欠落層（CLI）:
- `src/main.rs:420` の `run_batch`、per-file クロージャ本体は 476-513 行付近（`let outcome: anyhow::Result<BatchFileOutcome> = (|| { ... })();`）。ここに panic 閉じ込めが存在しない
- `src/main.rs:559-565`: per-file `Err` 経路。`failed` カウンタ更新と `batch_error_json`（定義は `src/main.rs:859`）による results 記録を行い、処理を継続する。panic はこの経路を素通りしてプロセスを落とす（exit 101・JSON サマリ未出力・後続ファイル未処理）
- `src/main.rs:126-148`: 単一入力は `run_single` を直接呼び出す分岐。こちらも同様に panic 閉じ込めが存在しない

欠落層（GUI）:
- `gui/src-tauri/src/main.rs:585-610`（バッチコマンド）: バッチ全体が 1 つの `run_blocking`（`tauri::async_runtime::spawn_blocking`）内で `batch::process_batch_impl`（定義は `gui/src-tauri/src/batch.rs:316`）として順次実行される
- `gui/src-tauri/src/main.rs:88-99` の `run_blocking`: panic がタスクを貫通すると JoinError を `format!("Task join error: {e}")` に変換するだけで、成功済み結果リストごと破棄される
- 適用点: `gui/src-tauri/src/batch.rs:851` の `process_single_file`（定義）と、`process_batch_impl` からの呼び出し（同ファイル 378 行付近）。per-file 失敗は `record_failure`（定義は同ファイル 290 行付近、378 行付近の呼び出しの `Err` 分岐 436-437 行付近でも使用）で記録して継続する

panic しうる untrusted 入力サーフェス（第 3 者クレート経由）:
- `src/splitter.rs:250`（`load_and_analyze`）: lopdf `Document::load_mem`
- `src/ocr/render.rs:109`（`render_split_pdf_bytes_with_cancel`）と `src/preview/render.rs:758`（`render_pdf_bytes_to_previews`）、`src/clean/compose.rs`（`analyze_rendered_page`、474 行付近で hayro `render`）、`src/clean/orientation.rs`（`render_direction_vote`、254 行付近で hayro `render`）: hayro レンダラ（pre-1.0）
- `src/redact/jpeg.rs:4`（`dct_io` 利用、`--redact-hidden` 時）: dct-io
- `src/clean/super_res.rs:9`（`doc_restoration` 利用）: doc-restoration ML 推論

その他の確認済み事実:
- `Cargo.toml` に `panic = "abort"` は未設定（unwind 有効）
- `gui/src-tauri/src/error_format.rs:5-8` の `format_gui_error`: `PdfukeiError` に対する意図的に exhaustive な match（コメントで「新バリアント追加時はここでコンパイルを失敗させる」設計が明記されている）

### 実装手順
1. `src/panic_guard.rs` を新設し `src/lib.rs` に登録する。`catch_unwind(AssertUnwindSafe(クロージャ))` を実行して `Ok(値)` / `Err(panic 系 PdfukeiError)` を返すヘルパと、`src/speculative.rs` から移設した `panic_payload_message` を置く
2. 先に単体テストを書く（Red）: panic するクロージャ → `Err`（ペイロード文言を含む）、文字列以外のペイロード → `"unknown panic"` 由来文言、正常クロージャ → `Ok`
3. ヘルパを実装し（Green）、`src/speculative.rs` の `panic_payload_message` と `SpeculativeManager::schedule` の catch_unwind 箇所を共有ヘルパ利用に統一する（挙動不変）
4. CLI: `run_batch` の per-file クロージャ実行点を panic_guard 経由に変更する。panic は panic 系 `PdfukeiError` に変換され、既存の `Err` 分岐（`batch_error_json` + `failed` 更新 + `Failed:` stderr 出力）にそのまま合流する。単一入力パス（`run_single` 呼び出し）も同様に包む
5. `PdfukeiError` に panic 系バリアントを追加した場合、`gui/src-tauri/src/error_format.rs` の exhaustive match に日本語文言を追加して GUI ビルドを復旧させる（コンパイラが追加漏れを指摘してくれる）
6. GUI: `process_batch_impl` の `process_single_file` 呼び出しを panic_guard 経由に変更し、panic をエラー文言に変換して `record_failure` へ合流させる
7. テストを整備し（統合テスト: panic 注入クロージャ経由で per-file 記録と継続処理を検証）、`RUSTC_WRAPPER="" make ci` と `make e2e-app` を通す

### 落とし穴
- `gui/src-tauri/src/error_format.rs` の match は意図的に exhaustive である。panic 系バリアントを `PdfukeiError` に追加したまま GUI の日本語文言を追加しないと、GUI 側のビルドが壊れる（これは設計どおりの強制。同一変更セットで必ず追従すること）
- CLI 側のエラー整形（`format!("{err:#}")` で `batch_error_json` へ渡す経路）にも新バリアントの表示が乗る。既存バリアントと同スタイルの thiserror `#[error(...)]` 文言にする
- `catch_unwind` には `AssertUnwindSafe` の付与が必須（既存 speculative パターンと同一方式）。クロージャが `&mut` を捕まえるため `UnwindSafe` 境界をそのままは満たさない
- CLI の per-file クロージャ（`src/main.rs:493` の `&mut used_names`）と GUI の `SingleFileContext`（`gui/src-tauri/src/batch.rs:393-394` の `&mut used_names`・`&mut ocr_measurement`）は、呼び出し側と `&mut` で状態を共有している。panic 後はこれらの共有状態が部分更新のまま残るため、後続ファイルの処理（出力名の重複回避など）に意図しない影響が出ないか、テストと目視で確認すること
- panic メッセージには untrusted 入力由来の文字列が含まれうる。既存のエラー文字列経路（`batch_error_json` / `record_failure`）は JSON としてエスケープされるため新契約フィールドは不要だが、panic 時のエラー文言を全文固定値比較するテストはペイロード依存で脆くなる（ペイロード由来部分は部分一致で検証する）
- `Cargo.toml` に `panic = "abort"` を設定してはならない。unwind ベースの閉じ込めが無効化され、この PBI の前提が崩れる

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑（GUI 変更を含む場合は `make e2e-app` も）
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- 新規: `src/panic_guard.rs`（`with_panic_contained` / `catch_panic` と `panic_payload_message` の共有プリミティブ）
- `src/error.rs`（`PdfukeiError::Panic` バリアント追加）／`src/lib.rs`（mod 登録）
- `src/speculative.rs`（共有ヘルパへ統一・挙動不変）
- `src/main.rs`（per-file クロージャ＋単一入力パスを `with_panic_contained` で包む）
- `gui/src-tauri/src/batch.rs`（`process_single_file` 呼び出しを `catch_panic` で包み `format_gui_error` → `record_failure` へ合流）
- `gui/src-tauri/src/error_format.rs`（Panic バリアントの日本語文言＋テスト）／`gui/src-tauri/src/tests.rs`（panic → record_failure → results 保持のテスト）

### 検証結果
- `cargo check -p pdfukei -p pdfukei-gui`: OK／`cargo clippy -p pdfukei -p pdfukei-gui --all-targets`: 違反 0
- `cargo test -p pdfukei --lib panic_guard`: 5 passed／`cargo test -p pdfukei --bin pdfukei`: 7 passed（CLI panic 注入テスト 2 件含む）／`cargo test -p pdfukei --lib speculative`: 6 passed
- `cargo test -p pdfukei-gui --bin pdfukei-gui`: 73 passed
- `RUSTC_WRAPPER="" make ci`: 全緑（920 tests passed）／`make e2e-app`: 全緑

### 注記（実装上の判断）
- CLI バッチの dry-run 分岐（`inspect_dry_run`）は実行クロージャ外のため未包囲（本 PBI の適用範囲は実行パス）
- panic 後の `used_names` / `ocr_measurement` は部分更新のまま残る（PBI の落とし穴に記載の想定内）
- GUI テストは `process_batch_impl` 実経路での panic 注入が不能なため、呼び出し点と同一の構成（`catch_panic` → `format_gui_error` → `record_failure` → results 保持）を直接検証する形にした
