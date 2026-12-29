# PBI: 停止ボタンの停止ラベル競合（`cancel_batch` の戻り値で受理を判定する）

> **ステータス**: `TODO`（未実装）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の利用者として、全ファイルが成功したバッチを「停止しました」と誤表示してほしくない、なぜなら `stopBatch` は `cancel_batch` が `Ok(false)`（実行中のバッチなし）を返しても `stopRequested = true` にするため、バッチが Rust 側で終了済みだが JS の `state.busy` がまだ true の窓で停止を押すと、全成功なのに「停止しました: 成功 N / 失敗 0」と表示されるから。

## 優先度
- 台帳: PBI 06（RICE 1.0: R2 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 9）
- 依存関係: なし（gui/tests/batch_cancel.test.mjs を PBI 02 と共有しうるため 02 完了後に実施するか、バッチ計画に従う）
- 分類: fix（新失敗モードなし・ラベル判定の是正）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/dist/batch_controller.js:242-253` `stopBatch`:
  ```js
  await invoke("cancel_batch");
  stopRequested = true;
  ```
  `cancel_batch` の戻り値を見ていない
- `gui/src-tauri/src/main.rs:658-669` `cancel_batch`: 実行中のみフラグを立てて `Ok(true)`、実行なしは `Ok(false)`
- バッチの完了時、Rust 側は `process_batch` 内で slot をクリアしてから結果を返す（`main.rs:646-652`）。そのため Rust 側終了直後〜JS が結果を処理して `state.busy=false` になるまでの窓では、`state.busy` は true のまま `cancel_batch` は `Ok(false)` を返す
- このとき `stopRequested` が true になり、`batch_controller.js:293-295` の分岐で `progress.stopped(res)` が呼ばれ、全ファイル成功でも「停止しました: 成功 N / 失敗 0」と表示される
- 最後のファイル完了直後に停止を押した場合も同様の競合が起きる

## ビジネス価値
- 停止ラベルは実際に停止要求が受理された（`Ok(true)`）ときだけ表示され、完了ラベルの誤表示が起きない（測定方法: `batch_cancel.test.mjs` に false 返却・true 返却・例外の 3 ケースを追加してラベル分岐を検証）
- 停止ボタンの意味論（受理されたかどうか）がフロントエンドとバックエンドの契約で一致する

## BDD受け入れシナリオ

```gherkin
Scenario: 受理されなかった停止要求は停止ラベルにしない
  Given cancel_batch が false を返す（バッチは既に終了している）
  When ユーザーが停止ボタンを押す
  Then stopRequested は true にならず、完了ラベル（完了: 成功 N / 失敗 0）が表示される

Scenario: 受理された停止要求は停止ラベルになる
  Given cancel_batch が true を返す
  When バッチが結果を返す
  Then 「停止しました: 成功 X / 失敗 Y」が表示される

Scenario: cancel_batch が拒否しても停止失敗ログが出る
  Given cancel_batch が例外で失敗する
  When ユーザーが停止ボタンを押す
  Then 停止失敗のログが表示され、stopRequested は true にならない
```

## 受け入れ基準
- [ ] `stopBatch` は `const wasRunning = await invoke("cancel_batch");` が truthy のときだけ `stopRequested = true` にし、false のときは停止受理ログも出さない（または未受理を明示する既存ログ表現に留める）
- [ ] `gui/tests/batch_cancel.test.mjs` に false 返却・true 返却・例外のケースを追加する
- [ ] IPC 名・エラー文言・受理時の既存停止挙動は不変
- [ ] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist 変更のため）

## テスト戦略
- 行動テスト（`gui/tests/batch_cancel.test.mjs`）: `createBatchController` に mock の `invoke`（`cancel_batch` の戻り値 false / true / reject）と mock `progress` を渡し、`progress.stopped` が false で呼ばれない／true で呼ばれることを検証する
- 負の検証: 戻り値判定を外す → false ケースが FAIL → 復元後 PASS
- 回帰 / e2e: 既存 JS テスト全件＋`make e2e-app`

## 見積もり
- 1 SP（根拠: JS 1 行の判定＋テスト 3 ケース。新規ファイル不要）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "stopRequested\|async function stopBatch\|invoke(\"cancel_batch\")" gui/dist/batch_controller.js
grep -n "cancel_batch" gui/src-tauri/src/main.rs
grep -n "stopBatch\|cancel_batch" gui/tests/batch_cancel.test.mjs
```
既実装確認済み（2026-12-30 実測）: `batch_controller.js:246` で `stopRequested = true` が無条件（未対処）。

### 実装手順
1. Outside-In: `batch_cancel.test.mjs` に false 返却ケースを先に追加し、現行実装で RED を確認する
2. `const wasRunning = await invoke("cancel_batch");` を判定に使うよう修正する
3. true ケース・例外ケースの回帰テストを追加する
4. `node --test gui/tests/*.test.mjs` → `make ci` → `make e2e-app`

### 落とし穴
- `await` 中にバッチが完了する競合は `wasRunning === true` でも起こり得る（受理時点で停止は成立しているため停止ラベルは妥当）。false のときは完了ラベルへ倒す
- `stopRequested` は `finally` で false にリセット済み
- `batch_cancel.test.mjs` に既存の停止ボタン表示（`setStopVisible`）pin があるため、mock `ui` の契約を壊さない

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑
- [ ] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
