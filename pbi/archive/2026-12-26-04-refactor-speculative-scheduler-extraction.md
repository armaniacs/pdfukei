# PBI: 投機実行スケジューラを DOM 非依存モジュールへ抽出する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド C4・`RUSTC_WRAPPER="" make ci` 752 tests green・`make e2e-app` green）

## ユーザーストーリー
`app.js` を保守する開発者として、投機実行のデバウンス・キャンセル・再有効化の状態機械を DOM から切り離して振る舞いテストで固定したい、なぜなら現在は `speculativeTimer` と `setTimeout`/`invoke` 呼び出しが `app.js` に散在し、テストは正規表現でソース文字列を照合するだけで実際の振る舞いを検証できていないから

## 優先度
- 順位: 5。RICE 1.98（Reach=6 / Impact=1 / Confidence=0.99 / Effort=3.0）

## ビジネス価値
- 10 秒デバウンス、OFF 時のタイマー解除＋全キャンセル、再有効化時の再スケジュール、`scheduleReinspect` / ファイル削除 / `beforeRun` / ウィンドウ終了時のキャンセルを純粋なモジュールとして抽出し、Node 単体テストで実際の処理を検証する
- `app.js` のハンドラから繰り返しの副作用（重複した `clearTimeout` / `invoke("cancel_...")`）を整理し、既存の IPC 契約・10 秒デバウンス・設定挙動は不変に保つ

## 受け入れ基準
- [x] `gui/dist/speculative_scheduler.js`（新規・DOM 非依存・zerobuild）にスケジューラを抽出する
  - `schedule()` は 10,000ms 後に 1 回だけ `run()` を呼び、再呼び出しでタイマーをリセットする
  - `setEnabled(false)` は保留タイマーを解除し `cancelAll()` を呼ぶ。既に false なら重複キャンセルしない
  - `setEnabled(true)` は再有効化時のみスケジュールする
  - `cancelPending()` / `cancelForPath(path)` / `cancelAll()` / `dispose()` を提供し、`busy` や対象不在時は実行しない
- [x] `gui/tests/speculative.test.mjs` の正規表現依存を振る舞いテストへ置き換え、`app.js` の配線契約は最小限だけ残す
- [x] 既存の `schedule_speculative_job` / `cancel_speculative_job` / `cancel_speculative_job_all` の呼び出し契約・ペイロード・デバウンス 10 秒は不変
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑

## テスト戦略
- Node 単体テスト: 注入タイマーで 10 秒デバウンス、リセット、OFF/ON、busy スキップ、キャンセル、再入を検証
- 契約テスト: `app.js` がスケジューラを利用し、backend コマンド登録・ハンドラ契約が保たれていることを確認

## Definition of Done
- [x] 受け入れ基準を満たし、振る舞いテストが追加されている
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑
- [x] 完了後 `pbi/archive/` へアーカイブし台帳・INDEX を更新
