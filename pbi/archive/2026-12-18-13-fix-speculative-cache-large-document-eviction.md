# PBI: 大容量スキャン PDF でも投機キャッシュが即時追い出されず実行時に再利用・合流できるよう修正する

優先度: 順位6 / RICE 7.2（Reach 8 × Impact 2 × Conf 0.9 / Effort 2）
依存: 11 完了後（`src/speculative.rs` を共有）

## ユーザーストーリー

出力ページ数の多いスキャン過去問 PDF を GUI で処理する利用者として、投機実行が完了した結果を「分割を実行」押下時にキャッシュから再利用・進行中ジョブへ合流できてほしい。なぜなら現在は推定メモリが出力 1 ページあたり一律 4MB のため 64 ページ超で常に 256MB 上限を超え、追加直後に自分自身が LRU から追い出されて `take_or_join` が「evicted before join」エラーを返し、通常計算をやり直すから。

## ビジネス価値

- 実スキャン級の大きな PDF（例: 69 出力ページ）でも投機先読みの効果が得られ、「分割を実行」押下時の待ち時間が短縮される。
- 単一結果が実際に上限を超える場合でも、waiter/joiner が自分のジョブの結果を受け取れずエラーになる状態を解消する。
- 測定方法: 64 出力ページ超相当の投機結果をスケジュール→完了→`take_or_join` したとき、`cached result was evicted` にならず `Ok(SpeculativeResult)` が返ること、既存の 2 件/256MB LRU 制限が維持されること。

## BDD受け入れシナリオ

```gherkin
Scenario: 出力ページ数の多い大容量 PDF の投機結果を再利用できる
  Given 64 出力ページ超に相当する投機結果がある
  When  投機ジョブをスケジュールし、完了後に take_or_join で結果を取り出す
  Then  「cached result was evicted before join completed」エラーにならず、結果が Ok で返る
  And    推定メモリが 256MB 以内に収まる場合はキャッシュに保持される

Scenario: 単一結果の推定サイズが 256MB を超えても joiner が結果を受け取れる
  Given 推定 approx_bytes が 256MB を超える単一の投機結果がある
  When  ジョブ完了後に take_or_join する
  Then  キャッシュには残らないが、実行中ジョブに合流した呼び出し元は結果を Ok で受け取れる
  And    キャッシュの総バイト数は常に 256MB 以下である

Scenario: 通常の LRU 上限（2 件 / 256MB）は維持される
  Given approx_bytes がそれぞれ 200MB の結果を 3 件投入する
  When  SpeculativeCache に挿入する
  Then  エントリ数は最大 2 件、合計 approx_bytes は 256MB 以下に保たれ、最古参照エントリから破棄される
```

## 受け入れ基準

- [x] `src/speculative.rs` の `estimate_result_bytes` が一律 4MB/ページの過大推定をやめ、実際のドキュメント/結果に基づく現実的な推定（または上限超過時の直接返却）にする
- [x] 単一結果が 256MB を超えてキャッシュに保持できない場合でも、`RunningJob` が結果を合流待ちの呼び出し元へ返せる（`JobOutcome::Success` なのにキャッシュから消えている状態を発生させない）
- [x] `SpeculativeCache` の最大 2 件 / 256MB LRU 上限は既存どおり維持される
- [x] 64 ページ超相当の結果が `take_or_join` で Ok になる統合テストと、上限超過単一結果の合流テストを `tests/speculative.rs` に追加する
- [x] 既存のキャッシュ LRU・合流・キャンセル・外部通信ゼロテストがパスする
- [x] `CHANGELOG.md` に修正を記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドの `speculative_schedule_runs_locally_and_reuses_cache_for_preview` 相当の経路で、ページ数の多い合成 PDF（または approx_bytes を大きくした結果）が Ready になることを確認する。

### 統合テスト
- `tests/speculative.rs` で 64 出力ページ超を模した `SpeculativeResult`（`with_approx_bytes` または多数ページの report）をマネージャにスケジュールし、`take_or_join` が Ok を返すことを確認する。
- 既存の `manager_joins_running_job_without_duplicate_compute_and_reuses_cache` に大容量ケースを追加し、`cached result was evicted before join completed` が発生しないことを固定する。

### 単体テスト
- `SpeculativeCache::insert` と `total_bytes` の上限（2 件・256MB）を既存テストどおり検証しつつ、単一超過結果の扱い（キャッシュ非保持だが joiner には返る）を検証する。
- `estimate_result_bytes` が小さい実ドキュメントで 256MB を過大に超えないこと、極端に大きい場合は適切に上限管理されることを確認する。

## 実装アプローチ

- **Outside-In**: 64 ページ超相当の結果を schedule→take_or_join する結合テストを追加し、現状 `Err(Speculative("cached result was evicted..."))` になることを確認する。
- **Red-Green-Refactor**: 見積もり式の見直しと、`RunningJob` に結果を一時保持して joiner へ直接返す（または consume 時のみキャッシュから消す）方式を実装する。LRU 上限テストを維持する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: 11 完了後（同じ `speculative.rs` の 0 ページ検証修正と直列）。
- 設計上の注意: `SpeculativeResult` は `Document` を所有するため、複数 joiner へ clone コストなしで渡すには「1 人目の joiner が take する」既存契約を維持しつつ、キャッシュに入らない場合は `RunningJob` の結果スロットから取り出す必要がある。`JobOutcome::Success` とキャッシュ有無の不整合をなくすこと。
- 非機能要件: メモリ上限 256MB の思想は維持し、無制限にキャッシュへ保持しない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "fn estimate_result_bytes\|4 \* 1024 \* 1024\|fn insert(&mut self\|fn take_or_join\|cached result was evicted" src/speculative.rs
```

確認済みの事実:
- `src/speculative.rs:259-270`: `estimate_result_bytes` は `report.output_pages * 4 * 1024 * 1024` を加算するため 64 ページで 256MB を超える。
- `src/speculative.rs:322-338`: `SpeculativeCache::insert` は追加後に上限超過で自分自身を `pop_front` する。
- `src/speculative.rs:587-604` 付近の `take_or_join` は `JobOutcome::Success` 後に `cache.take(key)` が `None` だと `PdfukeiError::Speculative("cached result was evicted before join completed")` を返す。
- 既存テスト `cache_enforces_two_entry_and_256mb_lru_limits` は明示 approx_bytes で LRU を検証している。

### 実装手順

1. `tests/speculative.rs` に 64 ページ超相当の結果を schedule→take_or_join するテストを追加し、現状失敗を確認する。
2. `estimate_result_bytes` を実ドキュメントの serialize サイズ相当やページ数比例の現実的な式へ見直す（上限超過時の挙動も明記）。
3. `RunningJob` が成功結果をキャッシュ挿入できなかった場合でも joiner へ返せるよう状態機械を修正する（例: 結果スロットに `Option<SpeculativeResult>` を保持し、`take_or_join` がキャッシュ優先・次にジョブ結果を取る）。キャッシュ LRU テストを維持する。
4. 既存の合流・キャンセル・LRU テストと `RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 結果を `Arc<Mutex<Option<SpeculativeResult>>>` 等で保持すると、結果取得後にメモリが解放されない参照が残らないよう `take()` で確実に消費すること。
- 既存の `JobOutcome::Success` 後に別キーの挿入でキャッシュから追い出されるケース（並行 LRU 競合）も考慮し、evicted エラーを返すのではなく結果を返せる設計にする。
- `approx_bytes` を過小評価すると 256MB 実メモリ上限を超えるため、シリアライズ実測または保守的な上限計算とのバランスを取る。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md`）
