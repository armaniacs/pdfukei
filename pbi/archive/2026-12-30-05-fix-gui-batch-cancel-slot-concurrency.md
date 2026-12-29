# PBI: バッチ停止フラグスロットの並行安全（`process_batch` 直列化）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の保守担当として、バッチ停止フラグのスロットが実行中のバッチと常に 1:1 に対応してほしい、なぜなら `BatchCancelState` は単一スロットで、バックエンドは並行 `process_batch` を拒否せず（フロントエンドの `state.busy` 頼り）、二重起動すると後発がスロットを上書きして先発が停止不能になるうえ、終了時の無条件クリアで他方のスロットまで消えるから。

## 優先度
- 台帳: PBI 05（RICE 2.0: R2 I1 C1.0 E1 / 出所: PR #193 レビュー Suggestion 8）
- 依存関係: なし（gui/src-tauri/src/tests.rs を PBI 04・08・12 と共有しうるため同一バッチにしない）
- 分類: fix（新失敗モード: 並行 `process_batch` の拒否・スロットの確実な解放。既存の単一バッチ挙動・IPC 名は不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/src-tauri/src/main.rs:206-209` `BatchCancelState { current: Mutex<Option<Arc<AtomicBool>>> }` の単一スロット
- `gui/src-tauri/src/main.rs:593-655` `process_batch` は入口で無条件に slot を上書き（`*slot = Some(Arc::clone(&cancel))`）し、`run_blocking(...).await` 後に無条件で `*slot = None` にクリアする
- `gui/src-tauri/src/main.rs:658-669` `cancel_batch` は slot に `Some(flag)` があれば `flag.store(true)` して `Ok(true)`、無ければ `Ok(false)`
- 命令のコメントは「At most one batch runs at a time (the frontend guards with `state.busy`)」前提だが、バックエンドは並行呼び出しを検査しない。二重起動時:
  - 後発がスロットを上書き → 先発の停止フラグは `cancel_batch` から到達不能（先発が停止不能）
  - 先発完了時のクリアで後発のスロットが消える（後発も停止不能）
- また `run_blocking(...).await` が途中で Future ごと破棄される（ランタイムのキャンセル等）と slot に `Some(stale)` が残り、次回バッチ開始まで `cancel_batch` が `Ok(true)` を誤って返す

## ビジネス価値
- バックエンド自身が単一バッチ実行を保証し、停止要求が常に現在実行中のバッチへ届く（測定方法: 並行 `process_batch` のテストで拒否とスロット非上書きを検証、完了後 `cancel_batch` が `false` を返すことを確認）
- スロットが実行有無と常に一致し、全経路（成功・失敗・panic 包囲・その他）で解放される（測定方法: RAII ガード等の単体テスト）

## BDD受け入れシナリオ

```gherkin
Scenario: 実行中のバッチがあるときに二重起動しても追い出されない
  Given バッチ A が実行中である
  When process_batch を再度呼ぶ
  Then 後発は実行されず既存のエラー契約に沿って拒否され、バッチ A の停止フラグは cancel_batch で操作可能なまま

Scenario: 停止要求は常に現在のバッチへ届く
  Given バッチ A が実行中である
  When cancel_batch を呼ぶ
  Then A のフラグが立ち、バッチ A は次の協調停止点で停止する

Scenario: バッチ終了後は停止要求が実行なしとして返る
  Given バッチが正常・エラー・panic のいずれかで完了した
  When cancel_batch を呼ぶ
  Then Ok(false) が返り、スロットは解放されている
```

## 受け入れ基準
- [x] バックエンドで単一バッチ実行を保証する（実行中フラグ／`try_lock` 等の排他ガード。並行時は既存契約に整合する新失敗モードのエラー文言で拒否） → 実装済み（コミット d43707e）: `BatchCancelState` に `running: AtomicBool` を追加し `try_acquire(cancel)` が `running.swap(true, SeqCst)` で単一実行を保証・並行時は `None`。`process_batch` は `None` で新定数 `BATCH_ALREADY_RUNNING_ERROR = "別のバッチ処理が実行中です"` を返す
- [x] スロットが実行バッチと 1:1 に保たれ、完了・失敗・panic 包囲・Future 破棄の全経路で確実に解放される（RAII ガード推奨） → RAII の `BatchRunGuard<'a>` を導入し `Drop` で slot クリア→`running=false` の順に解放。`process_batch` は `_run_guard` を保持して `run_blocking` 実行（従来の手動 slot 設定/クリアを削除）。`cancel_batch` は `Ok(batch_cancel.request_stop())` へ委譲（IPC 名・`Result<bool,String>` 不変）
- [x] gui テスト追加: 並行 `process_batch` の拒否・スロット非上書き、完了後 `cancel_batch` = `Ok(false)`、各終了経路での解放 → `batch_cancel_state_rejects_concurrent_runs_and_releases_slot` を追加（エラー文言 const・初回 admitted・`request_stop` が初回フラグを立てる・並行 2 回目は拒否されフラグ未変更・guard drop 後は false・再 admitted）
- [x] 既存の単一バッチ挙動・停止挙動・IPC 名・既存エラー文言は不変 → 不変（新失敗モードは並行 `process_batch` の `"別のバッチ処理が実行中です"` のみ・正常系・既存 IPC 名・`Result<bool,String>` 契約は不変）
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/src-tauri 変更のため） → 削減なし（gui テスト 83→86・PBI 04/05/12 の +3 のうち本 PBI は +1）。`make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- 単体（`gui/src-tauri/src/tests.rs`）: 排他ガード・スロット lifecycle の単体テスト（並行呼び出しで 2 回目が拒否される／`cancel_batch` の true→false 遷移）。既存の `batch_stop_flag_set_upfront_records_every_file_as_cancelled` 等の cancel テストを無変更で通過させる
- 負の検証: 排他ガードを外して並行上書きを再現 → FAIL → 復元後 PASS（コミットには含めない）
- 回帰 / e2e: 既存のバッチ・cancel テスト全文＋`make e2e-app`

## 見積もり
- 1 SP（根拠: main.rs の `BatchCancelState`/`process_batch`/`cancel_batch` 周辺の排他と RAII 解放＋テスト。新規依存なし）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "BatchCancelState\|batch_cancel\|fn cancel_batch\|async fn process_batch" gui/src-tauri/src/main.rs
grep -n "cancel_batch\|process_batch" gui/src-tauri/src/tests.rs gui/dist/app.js gui/dist/batch_controller.js
```
既実装確認済み（2026-12-30 実測）: 単一スロット・無条件上書き・無条件クリアが現存（未対処）。

### 実装手順
1. Outside-In: 並行 `process_batch` の拒否とスロット非上書き、完了後 `cancel_batch` = false のテストを先に書き、現行実装で RED を確認する
2. `BatchCancelState` に排他ガードを追加し、`process_batch` の入口で確保・出口（RAII drop）で解放する
3. `process_batch` 内の手動上書き・手動クリアを RAII に置き換える
4. 既存 cancel テスト無変更で green を確認、fmt / clippy を通す

### 落とし穴
- フロントエンドの `state.busy` ガードは残っているので通常操作では二重起動は起きない。テストは IPC を直接二重呼び出しして検証する
- 拒否時のエラーは `Result<BatchResponse, String>`。既存エラー文言を変えない新しい拒否文言を 1 つだけ追加（具体文言は実装時に決め、テストで pin）
- `run_blocking` の戻り値は `Result<T, String>`（PBI 2026-12-29-02）。Future 破棄時に slot が残らないよう、slot の占有は必ず guard で行う
- `cancel_batch` は `Result<bool, String>` の既存契約を維持する（IPC 名・戻り型不変）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → `batch_cancel_state_rejects_concurrent_runs_and_releases_slot` が並行拒否・フラグ非上書き・停止要求の初回フラグ・guard drop 後のフラグ false・再 admitted を検証
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準の各 evidence を参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → gui テスト 83→86（PBI 04/05/12 で +3・本 PBI は +1）。既存テストの削減・緩和なし
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑 → ci: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録） → バックエンドの並行 `process_batch` 拒否という新失敗モードのみ（IPC 名・正常系不変）。ユーザー向け変更の記載要否は PR レビューで判断（README/CHANGELOG への本 PBI 分の記載なし）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット d43707e・`gui/src-tauri/src/main.rs`）
- `BatchCancelState` に `running: AtomicBool` を追加。新定数 `BATCH_ALREADY_RUNNING_ERROR: &str = "別のバッチ処理が実行中です"`
- RAII の `BatchRunGuard<'a>`（`Drop` で slot クリア→`running=false` の順）を導入
- `BatchCancelState::try_acquire(cancel)` が `running.swap(true, SeqCst)` で単一実行を保証し並行時は `None`。`request_stop()` に停止処理を集約
- `process_batch` は入口で `try_acquire` → `None` なら新失敗モードのエラーを返し、`_run_guard` を保持して `run_blocking` 実行（従来の手動 slot 設定/クリアを削除）
- `cancel_batch` は `Ok(batch_cancel.request_stop())` へ委譲（IPC 名・`Result<bool,String>` 不変）

### テスト（`gui/src-tauri/src/tests.rs`・+1）
- `batch_cancel_state_rejects_concurrent_runs_and_releases_slot`: エラー文言 const・初回 admitted・`request_stop` が初回フラグを立てる・並行 2 回目は拒否されフラグ未変更・guard drop 後は false・再 admitted

### 新失敗モード
- 並行 `process_batch` は `"別のバッチ処理が実行中です"` で拒否（正常系・既存 IPC 不変）

### 負の検証
- `try_acquire` の running ガードを一時的にバイパス → 並行テスト FAIL → 復元後 PASS

### 検証
- gui テスト 83→86（PBI 04/05/12 で +3）・`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）
