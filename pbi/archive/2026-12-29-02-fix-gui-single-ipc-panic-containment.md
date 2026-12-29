# PBI: GUI 単一ファイル系 IPC コマンドの panic 包囲漏れ是正（`run_blocking` 足場化）

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）― 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
GUI で単一 PDF の検査・プレビュー・dewarp 推定・AI 提案を利用する利用者として、第三者クレートが panic しても既存の日本語エラー文言と発生位置を知りたい、なぜなら 現状は英語の生メッセージ（`Task join error: …`）がそのまま表示され、日本語文言とも機械可読契約とも不整合で、どの段階・どのクレートで落ちたかの障害調査が手作業になるから

## 優先度
- 台帳: PBI 02（RICE 6.0: R3 I2 C1.0 E1 / 出所: 堅牢性レビュー テーマ2）
- 依存関係: なし（先行 PBI なし）。ただし (a) PBI 10 が本 PBI の主変更ファイル（gui/src-tauri/src/main.rs）に依存するため、本 PBI を先に完了する、(b) PBI 01 とともに gui/src-tauri/src/tests.rs にテスト追加するため同一バッチにしない（台帳バッチ計画: 本 PBI は B1・PBI 01 は B2）
- 分類: fix

## 背景（レビュー確定事項・2026-12-29 実測）
- panic 包囲の適用単位（src/panic_guard.rs:9-18）は「CLI 単一/batch、GUI バッチ、speculative」であり、GUI の単一ファイル系コマンドは意図せず包囲の外に残っている
- gui/src-tauri/src/main.rs:88-99 `run_blocking` ― 全 blocking コマンドの共通足場なのに panic を含んでおらず、panic は `tauri::async_runtime::spawn_blocking` の JoinError として `format!("Task join error: {e}")` に変換されるだけ
- 包囲されていない untrusted 入力コマンド: `inspect_pdf_file`（:160-170 → lopdf/hayro 解析）、`render_page_preview`（:172-181）、`render_cleaned_page_preview` / `render_cleaned_pages_preview` / `render_cleaned_comparison_preview`（:388-477 → hayro 描画＋超解像）、`estimate_dewarp_mesh`（:527-545 → 分割＋dewarp 推定）、`suggest_metadata`（:614-657 → `ai::suggest_metadata_impl` の `split_pdf_bytes`・OCR）
- 対照としてバッチのみ包囲済み: gui/src-tauri/src/batch.rs:432-457（`catch_panic` → `format_gui_error` → `record_failure`）
- 影響: (a) ユーザーには日本語化・位置情報なしの英語生メッセージが表示され、`format_gui_error` の Panic 文言（gui/src-tauri/src/error_format.rs:142,349）と不整合、(b) 2026-12-28 ラウンド（PBI 26）で整備された `panicked`/`panic_location` の機械可読契約に乗らない、(c) バッチで同一 PDF は per-file エラーに落ちるのに、単体フロー（検査→プレビュー→提案）では抽象度の低いエラーになる
- JS 側は promise reject を catch して UI は復帰する（gui/dist/ocr_ai_controller.js:240-241 等）ためハングはしないが、エラー品質が包囲の外側という状態は構造的な片落ちである

## ビジネス価値
- panic 時のエラーが既存の日本語文言＋発生位置になり、どのクレート・どの段階で落ちたかの初動調査が速くなる（測定方法: run_blocking レベルの panic 注入テストで Panic バリアント文言と位置の取り出しを検証）
- バッチと単一ファイル系 IPC のエラー品質が揃い、同じ PDF がどの入口でも同じ構造化契約で落ちる（測定方法: 包囲適用後も panic しない正常系応答が不変であることを既存テストで確認）

## BDD受け入れシナリオ

```gherkin
Scenario: 単一ファイル系 IPC の panic が既存の日本語エラーに整形される
  Given untrusted PDF を解析する単一ファイル系 IPC コマンドがある
  When 処理中に第三者クレートが panic する
  Then format_gui_error の Panic バリアントの既存日本語文言と発生位置がフロントエンドへ渡る
  And Task join error: … の英語生メッセージは panic 経路から出ない

Scenario: 吸収した panic が機械可読契約に乗る
  Given run_blocking 足場が panic を catch_panic で吸収する
  When エラーが format_gui_error で整形される
  Then 2026-12-28 ラウンドで整備された panicked / panic_location 相当の情報がエラーに含まれる

Scenario: panic しない正常系は不変
  Given panic しない正常な PDF がある
  When 単一ファイル系 IPC コマンドを呼ぶ
  Then 応答は現行と同一である
```

## 受け入れ基準
- [x] `run_blocking` を「panic を `catch_panic` で吸収し `format_gui_error` で整形する」共通足場に変える（クロージャ戻り値を `Result<T, PdfukeiError>` に寄せ、Err を format_gui_error する 1 箇所の修正で対象コマンド全体が覆盖される） → 実装済み（コミット 2de72b7）: blocking タスク内 `catch_panic` → `Ok(inner) => inner, Err(err) => Err(format_gui_error(err))`・join エラーは `.map_err(...).flatten()` で統合。乖離: 戻り値は PBI 記載の `Result<T, PdfukeiError>` ではなく `Result<T, String>` に寄せた（下記実装記録）
- [x] 包囲されていないコマンド（`inspect_pdf_file`・`render_page_preview`・`render_cleaned_page_preview` / `render_cleaned_pages_preview` / `render_cleaned_comparison_preview`・`estimate_dewarp_mesh`・`suggest_metadata`）がすべて run_blocking の包囲を通る → 覆盖済み: この 1 箇所の修正で inspect_pdf_file・render_page_preview・render_cleaned_* 3 種（run_preview_blocking / run_speculative_preview_blocking 経由）・estimate_dewarp_mesh・suggest_metadata を覆盖（provision_super_res_model・process_batch も付随的に包囲）
- [x] 新失敗モードは panic 時のエラー文言のみ: `Task join error: …` → Panic バリアントの既存日本語文言＋位置（panic 整形改善は 2026-12-28 ラウンドの制約と同型に許容範囲・panic しない join エラー文言は現行維持） → panic 時は `Task join error: …`（英語生メッセージ）→ Panic バリアントの既存日本語文言＋`発生位置`へ。panic しない join エラーの `Task join error:` は現行維持
- [x] src/panic_guard.rs:9-18 の包囲単位 doc に「GUI 単一ファイル系 IPC」を追記する → 追記済み（英語・既存リストに整合）
- [x] panic しない正常系の応答・CLI/JSON 契約・ログ文言・IPC 名は不変 → 不変（IPC 名不変・正常系不変は新テストで検証・provision_super_res_model・process_batch の正常系エラー文言も不変）
- [x] gui/src-tauri/src/tests.rs:2817-2824 の「呼び出し点と同一構成」方式のテストを run_blocking レベルに 1 本追加する → `run_blocking_panic_is_formatted_as_japanese_panic_error_with_position` 新規（block_on で実物の足場を直接駆動・日本語文言・payload・発生位置取り出し・Task join error 非出現・正常系不変を検証）
- [x] 既存テストの削減・緩和がない → なし（76→77 の +1 のみ。既存 `run_blocking_returns_value_and_formats_join_errors` は旧動作を固定していたため新契約に更新したがアサーションは維持・強化のみ）

## テスト戦略
- 単体（gui/src-tauri/src/tests.rs）: 「呼び出し点と同一構成」方式（tests.rs:2817-2824 と同型）の panic 注入テストを run_blocking レベルに 1 本追加し、Panic バリアントの日本語文言と発生位置が取り出せることを検証する
- 負の検証: run_blocking の `catch_panic` を一時無効化すると注入テストが落ちることを確認する（コミットには含めない）
- 正常系: panic しない応答は現行と同一（既存の単一ファイル系テスト群が回帰保護）
- e2e: `make e2e-app`（GUI 変更を含むため）

## 見積もり
- 1 SP（根拠: 共通足場 1 箇所の修正のみ。`catch_panic`・`format_gui_error`・Panic バリアントは既存で、error_format.rs の変更は不要。新規構造・新規依存なし）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（panic が既存日本語エラーに整形）＝シナリオ 2（機械可読契約に乗る）= `run_blocking_panic_is_formatted_as_japanese_panic_error_with_position`（Panic バリアントの日本語文言・payload・発生位置取り出し・`Task join error` 非出現）。シナリオ 3（panic しない正常系は不変）= 同テストの正常系不変検証＋既存の単一ファイル系テスト群
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照（クロージャ戻り値は `Result<T, String>` に寄せた乖離記録あり）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → gui テスト 76→77（+1）。既存 1 件は旧動作 pin のため新契約に更新（アサーション維持・強化のみ・削除/緩和ゼロ）。ラウンド全体: make ci 969 → 1,001/1,001 passed
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため） → ci: 1,001/1,001 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討） → src/panic_guard.rs の包囲単位 doc に「GUI 単一ファイル系 IPC」追記（英語・既存リストに整合）。CLI/JSON 契約・IPC 名・ログ文言は不変・新失敗モードは panic 時文言のみ（README/CHANGELOG に本 PBI 分の記載なしを確認・記載要否は PR レビューで判断）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

### 実装内容（コミット 2de72b7）
- `run_blocking`（main.rs:85-110）を blocking タスク内 `catch_panic` → `Ok(inner) => inner, Err(err) => Err(format_gui_error(err))` の共通足場に変更（batch.rs:432-457 のバッチ構成と同一）。join エラーは `.map_err(...).flatten()` で統合
- この 1 箇所の修正で inspect_pdf_file・render_page_preview・render_cleaned_* 3 種（run_preview_blocking / run_speculative_preview_blocking 経由）・estimate_dewarp_mesh・suggest_metadata を覆盖（provision_super_res_model・process_batch も付随的に包囲・正常系エラー文言不変）
- `src/panic_guard.rs` の包囲単位 doc に「GUI 単一ファイル系 IPC」追記（英語・既存リストに整合）

### 乖離記録（クロージャ戻り値の型）
- PBI 文書の「`Result<T, PdfukeiError>` に寄せ」ではなく **`Result<T, String>`** に寄せた。根拠: run_blocking に流れる実装（preview.rs/ai.rs/batch.rs/dto.rs）がすべて `Result<T, String>` で担当外ファイルであり、PdfukeiError 変換は非 panic エラーの文言を変えて制約違反になるため。ユーザーから見た結果は同等（panic 経路は catch_panic が `PdfukeiError::Panic` を生成し format_gui_error が 1 箇所で整形）

### 新失敗モード
- panic 時の文言のみ: `Task join error: …`（英語生メッセージ）→ Panic バリアントの既存日本語文言＋`発生位置`。panic しない join エラーの `Task join error:` は現行維持

### テスト
- `run_blocking_panic_is_formatted_as_japanese_panic_error_with_position` 新規（block_on で実物の足場を直接駆動・日本語文言・payload・発生位置取り出し・Task join error 非出現・正常系不変を検証）
- 既存 `run_blocking_returns_value_and_formats_join_errors` は旧動作を固定していたため新契約に更新（アサーション維持・強化のみ・76→77）

### 負の検証
- catch_panic を一時無効化 → 注入テスト 2 件が `Task join error: task N panicked with message "boom"` で FAIL → 復元後 PASS

### 検証
- `RUSTC_WRAPPER="" make ci`: 1,001/1,001 passed（ラウンド開始時 969 → +32・EXIT=0）・`make e2e-app`: GUI E2E passed（EXIT=0）。作業ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン
