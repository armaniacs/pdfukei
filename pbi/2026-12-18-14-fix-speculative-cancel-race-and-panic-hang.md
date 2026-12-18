# PBI: 投機実行の A→B→A 再スケジュール取り残しとジョブ panic による永久待機を修正する

優先度: 順位8 / RICE 5.95（Reach 7 × Impact 2 × Conf 0.85 / Effort 2）
依存: 13 完了後（`src/speculative.rs` を共有）

## ユーザーストーリー

GUI で設定を素早く切り替える利用者として、設定を A→B→A と戻しても投機処理が新しい設定で正しく開始・完了し、ジョブが内部エラーで panic しても待機が永久に続かずエラーとして返ってほしい。なぜなら現在の `SpeculativeManager::schedule` は旧ジョブにキャンセルフラグを立てるだけで `running` マップに残すため、旧キーを再スケジュールすると `AlreadyRunning` が返りキャンセル済み旧ジョブは結果を破棄して新しい処理が永久に走らず、`job_fn` panic 時は `RunningJob::finish` が呼ばれず `take_or_join` が永久ブロックするから。

## ビジネス価値

- 設定変更を素早く往復しても投機パイプラインがデッドロック・取り残しを起こさず、最新設定の結果が得られる。
- 異常終了した投機ジョブで UI / バッチの実行ボタンが固まらず、エラー表示または通常実行へのフォールバックが機能する。
- 測定方法: A→B→A の再スケジュールテストで最終ジョブが完了し結果が取れること、panic するジョブを `take_or_join` しても有限時間でエラーが返り後続ジョブが実行できること。

## BDD受け入れシナリオ

```gherkin
Scenario: 設定を A→B→A と素早く戻しても最終的な A ジョブが実行される
  Given ファイル F の設定 A の投機ジョブがまだ実行中である
  When  設定 B のジョブをスケジュールして A をキャンセルさせ、続けてすぐ設定 A を再スケジュールする
  Then  旧 A ジョブの完了を待たずに新しい A ジョブが開始され、完了後に take_or_join で結果を取得できる
  And    旧 A ジョブの結果はキャッシュへ保存されない

Scenario: 投機ジョブ内で panic が起きても join が永久待機しない
  Given job_fn が panic する投機ジョブをスケジュールする
  When  別スレッドから take_or_join で合流する
  Then  有限時間で Err（Speculative エラー）が返り、プロセスはハングしない
  And    同じキー・別キーの後続ジョブをスケジュールできる

Scenario: キャンセル済みジョブの結果が新しいキャッシュを汚染しない
  Given 設定 B への変更でキャンセルされた旧 A ジョブが、後から Ok 結果を返す
  When  マネージャが結果を取り込む
  Then  キャンセルフラグを確認して破棄し、新しい A/B のキャッシュエントリを上書きしない
```

## 受け入れ基準

- [ ] `SpeculativeManager::schedule` で旧キーをキャンセルしたとき、`running` マップの扱いを修正して、同一キーの再スケジュールが新しいジョブを開始できるようにする（旧ジョブは世代 ID 等で結果破棄）
- [ ] `job_fn` が panic した場合でも `RunningJob` の終了状態が設定され、`take_or_join` の待機が解除されてエラーが返る。`running` マップのエントリも解放される
- [ ] キャンセル済み旧ジョブが後から成功結果を返してもキャッシュへ挿入されず、世代の異なる新ジョブの結果を上書きしない
- [ ] A→B→A 再スケジュール、panic ジョブの有限時間 join、キャンセル済み結果の非汚染を検証するテストを `tests/speculative.rs` に追加する
- [ ] 既存の合流・キャンセル・LRU・外部通信ゼロテストがパスする
- [ ] `CHANGELOG.md` に修正を記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドの投機スケジュール相当ヘルパーで設定変更を連続実行し、最新設定の状態が Ready になることを確認する（必要なら GUI テストのヘルパー経由）。

### 統合テスト
- `tests/speculative.rs` に mpsc/Barrier を使った決定的テストを追加する:
  - A ジョブをチャネルでブロック→B をスケジュール→A を再スケジュールし、新 A が Started になり結果を取得できること。
  - panic する job_fn を schedule し、別スレッドの `take_or_join` がタイムアウト付きで Err を受け取ること（永久待機しないこと）。
  - キャンセル済み旧ジョブが遅延して Ok を返してもキャッシュに残らないこと。

### 単体テスト
- `RunningJob` の状態遷移・世代 ID 比較・キャンセルフラグ確認を単体で検証する（panic 捕捉には `std::panic::catch_unwind(AssertUnwindSafe(...))` 等を使用）。

## 実装アプローチ

- **Outside-In**: `tests/speculative.rs` に A→B→A と panic ジョブのテストを追加し、現状の `AlreadyRunning` 取り残し・永久待機（テストではチャネル/受信タイムアウトで検出）を確認する。
- **Red-Green-Refactor**: schedule 時に旧ジョブを running マップから差し替え/除去できるようにし、ジョブ実行を `catch_unwind` などで包んで必ず終了状態を notify する。世代 ID で古い結果のキャッシュ挿入を防ぐ。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: 13 完了後（同じ `speculative.rs` のキャッシュ/合流修正と直列）。
- 同期設計: Mutex のロック順序（`inner` と各 `RunningJob::outcome`）を一定に保ち、panic 時の poisoned lock は `unwrap_or_else(|e| e.into_inner())` で回復する。
- 非機能要件: キャンセル応答性と既存の専用 rayon プール（`(cores/2).max(1)`）を維持する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "pub fn schedule<F>\|contains_key(&key)\|old_job.cancel.store\|inner.running.insert\|fn finish\|job_for_task.finish\|wait_outcome" src/speculative.rs
```

確認済みの事実:
- `src/speculative.rs:505-531`: `schedule` は `inner.running.contains_key(&key)` で `AlreadyRunning` を返し、旧キーは `old_job.cancel.store(true, ...)` のみで `running` に残る。
- 同じく `schedule` の背景タスク（531 行以降）は `job_fn(&cancel)` を直接呼び、panic 時に `job_for_task.finish(outcome)` に到達しない。
- `take_or_join` は `job.wait_outcome()` で `outcome` が `Some` になるまで Condvar 待機するため、panic 時は永久待機になる。
- 既存テスト `scheduling_a_new_key_for_same_file_cancels_the_old_job` は A→B の取消のみで A→B→A を検証していない。

### 実装手順

1. `tests/speculative.rs` に A→B→A と panic ジョブのテストを追加し、現状の失敗（新 A が Started にならない / join がタイムアウトする）を確認する。
2. `schedule` で旧キーのキャンセル時に running マップから旧ジョブを除去または同一キーの新ジョブで置換できるようにし、旧世代の結果がキャッシュへ挿入されないよう世代 ID を確認する。
3. 背景タスクの `job_fn` 呼び出しを `catch_unwind` 等で保護し、panic 時も `JobOutcome::Failed(...)` を設定して `finish` + `running` 除去を保証する。
4. 既存の並行テストと `RUSTC_WRAPPER="" make ci` を実行する。

### 落とし穴

- 旧ジョブを即座に running マップから消す場合、旧ジョブの `take_or_join` 待機者が既に `Arc<RunningJob>` を取得しているケースに配慮する（旧 waiter はキャンセル結果を受け取れること）。
- `catch_unwind` の境界では `AssertUnwindSafe` を使うが、Mutex poisoned から回復する処理を忘れない。
- 同一キー再スケジュールで旧ジョブと新ジョブの両方が同じキーでキャッシュへ書こうとするため、世代 ID とキャンセルフラグの二重確認を行う。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`）
