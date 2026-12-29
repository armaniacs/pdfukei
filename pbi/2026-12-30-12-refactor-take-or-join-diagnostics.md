# PBI: `take_or_join_cancellable` の `Disconnected` 診断と意図明示

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の保守担当として、`take_or_join_cancellable` が `None` を返す 2 つの意味（停止要求 vs ヘルパー異常）を見分けられるようにしてほしい、なぜなら `Disconnected`（ヘルパースレッドが結果を送れずに終了した場合）は停止フラグ無しでも `None` を返して直接分割へ無通知フォールバックし、異常が黙って消えるうえ、detached ヘルパーとファイル毎 spawn の設計意図もコメントに書かれていないから。

## 優先度
- 台帳: PBI 12（RICE 0.5: R1 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 13）
- 依存関係: なし（`gui/src-tauri/src/batch.rs` と `gui/src-tauri/src/tests.rs` を触る。PBI 04・05・08 と tests.rs を共有しうるため同一バッチにしない）
- 分類: refactor（観測性・doc 整備。成功・停止・エラー・復元の既存挙動は不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/src-tauri/src/batch.rs:967-1015` `take_or_join_cancellable`:
  - ヘルパースレッドは `let Ok(_helper) = helper else { ... }` で detached（JoinHandle を保持しない）
  - `rx.recv_timeout` の `Err(Disconnected)`（`:1013`）は、ヘルパースレッドが `take_or_join` の panic 等で `tx` を drop した場合に来るが、停止フラグが立っていなくても `return None`
  - `None` は `load_split`（`:660-758`）で「投機キャッシュなし」として扱われ、直接分割経路へフォールバックする。停止フラグが立っていれば直接分割も `cancelled_message()` で即失敗するが、立っていなければ通常の分割処理が走る
  - コメントは cancel 時の挙動のみ説明し、`Disconnected` の二義性・detached 方針・ファイル毎 Thread spawn（キャッシュヒット時も spawn）の設計意図を書いていない
- 現挙動の安全性: フォールバック自体は正しい出力を出す（キャッシュ再利用が効かないだけ）。問題は診断不能性と doc 不足

## ビジネス価値
- ヘルパー異常（`Disconnected`）と停止要求が区別でき、異常時は診断が残る／意図が読み取れる（測定方法: channel 切断を模擬したテストで挙動を pin）
- 正常な join・停止・復元の既存契約は不変（測定方法: 既存 `batch_join_wait_escapes_through_cancel_flag` 等のテスト無変更で green）

## BDD受け入れシナリオ

```gherkin
Scenario: ヘルパー側の異常が停止要求と区別される
  Given ヘルパースレッドが結果を送れずに終了する（panic 等で channel が切断される）
  When take_or_join_cancellable が呼ばれる
  Then 停止フラグが立っていなければフォールバックである旨が診断されるか、意図が doc とテストで固定される

Scenario: キャンセルと正常な join は現行どおり動作する
  Given 進行中の投機ジョブがある
  When join が成功する／停止フラグが立つ
  Then 現行と同一の戻り値・復元挙動になる
```

## 受け入れ基準
- [x] `Disconnected` 分支の意味（停止要求ではない内部異常）を doc コメントに明記する。実装は最低ライン「意図の明示＋挙動 pin」とし、追加の診断（ログ出力等）は既存の stderr／ログ契約を変えない範囲で可能なものを採用する → 実装済み（コミット 69e1b8c・`gui/src-tauri/src/batch.rs`）: doc に `Disconnected` の意味（停止ではなく no-cache と同じ直接分割フォールバック）を明記し、`HelperDisconnected` 分岐は停止ではない旨のコメント付きで None → 直接分割フォールバック
- [x] テスト追加: `Disconnected` 経路の挙動を模擬（ヘルパー panic 相当）して pin する → `cancellable_join_channel_distinguishes_stop_result_and_disconnect` を追加（sender drop → HelperDisconnected・停止フラグ設定済み → 先読みで Stopped・`send(None)` → Joined(None)）
- [x] detached ヘルパー・キャッシュヒット時を含む spawn 方針の設計意図を doc に明記する（必要ならキャッシュヒットの fast path は挙動を変えず検討するに留める） → doc に detached ヘルパー（1 呼び出し 1 スレッド・JoinHandle を保持しない）の設計意図を明記
- [x] 成功・停止・エラー・`restore_cached` の既存挙動は不変 → 不変（`take_or_join_cancellable` は `match wait_join_channel(...)` で分岐: Stopped は `speculative.cancel(key)` → None、StoppedWith は `restore_cached` → None、HelperDisconnected は None → 直接分割フォールバック。既存 `batch_join_wait_escapes_through_cancel_flag` ほか cancel テストは無変更で green）
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/src-tauri 変更のため） → 削減なし（gui 86 passed・本 PBI は +1）。`make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- 単体（`gui/src-tauri/src/tests.rs`）: ヘルパー panic（`Disconnected`）を模擬したケースと、通常成功・cancel・結果到着と cancel の競合（既存テスト）を無変更で通過させる
- 負の検証: `Disconnected` を `Timeout` と誤認する変更等で新テストが FAIL → 復元後 PASS（コミットには含めない）
- e2e: `make e2e-app`

## 見積もり
- 1 SP（根拠: batch.rs の doc/分岐コメントと `Disconnected` 経路のテスト 1 本。正常系不変）

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '945,1020p' gui/src-tauri/src/batch.rs
grep -n "take_or_join_cancellable\|batch_join_wait_escapes_through_cancel_flag" gui/src-tauri/src/tests.rs
```
既実装確認済み（2026-12-30 実測）: `Disconnected` の `return None` が `gui/src-tauri/src/batch.rs:1013` に現存（未対処）。

### 実装手順
1. Outside-In: `Disconnected` 経路のテストを先に書く（ヘルパー panic を再現するテストダブル／チャネル切断の模擬）。現行実装で挙動を pin できる形にする
2. `Disconnected` の分岐に意図コメントを追加し、必要なら診断を 1 行入れる（既存のログ契機に影響しない範囲で）
3. detached ヘルパー・spawn 方針の doc を `take_or_join_cancellable` の doc コメントへ追記する
4. `cargo test -p pdfukei-gui` → `make ci` → `make e2e-app`

### 落とし穴
- `Disconnected` で `Some(Err(...))` を返すよう変えると、`load_split` の `_ =>` 分岐（直接分割フォールバック）から外れて挙動が変わる。既存契約を変えない範囲で「区分」することを優先する
- ヘルパースレッドは `take_or_join` の panic を `tx` drop で伝える。テストで panic を再現する場合はテストプロセスを落とさないよう `catch_unwind` 内で行う
- 既存の `restore_cached` 競合処理（cancel と結果到着）のテストを壊さない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（`HelperDisconnected` と停止の区別）＝ `cancellable_join_channel_distinguishes_stop_result_and_disconnect`（sender drop・停止フラグ・Joined(None)）。シナリオ 2（既存 join/cancel 不変）＝既存 `batch_join_wait_escapes_through_cancel_flag` ほか無変更で green
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準の各 evidence を参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → gui 86 passed（本 PBI は +1）。既存テストの削減・緩和なし
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑 → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録） → 内部診断・doc 整備のみでユーザー向け挙動・契約は不変（README/CHANGELOG 更新不要）。`batch.rs` の doc/分岐コメントを更新
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット 69e1b8c・`gui/src-tauri/src/batch.rs`）
- 待機ループを `pub(crate) fn wait_join_channel(rx, cancel) -> WaitJoinOutcome` に抽出
- `pub(crate) enum WaitJoinOutcome { Joined(Option<Result<SpeculativeResult, PdfukeiError>>), Stopped, StoppedWith(...), HelperDisconnected }` で join 結果・停止（前/競合）・sender drop を区別
- `take_or_join_cancellable` は `match wait_join_channel(...)` で分岐（Stopped は `speculative.cancel(key)` → None、StoppedWith は `restore_cached` → None、HelperDisconnected は停止ではない旨のコメント付きで None → 直接分割フォールバック）
- doc に detached ヘルパー（1 呼び出し 1 スレッド・JoinHandle を保持しない）の設計意図と `Disconnected` の意味（停止では無く no-cache と同じ直接分割フォールバック）を明記

### テスト（`gui/src-tauri/src/tests.rs`・+1）
- `cancellable_join_channel_distinguishes_stop_result_and_disconnect`（sender drop → HelperDisconnected、停止フラグ設定済み → 先読みで Stopped、`send(None)` → Joined(None)）

### 負の検証
- `Disconnected` 分岐を一時的に `WaitJoinOutcome::Stopped` へ変更 → テスト FAIL → 復元後 PASS
- 既存 `batch_join_wait_escapes_through_cancel_flag` ほか cancel テストは無変更で green

### 検証
- gui テスト 86 passed・`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）
