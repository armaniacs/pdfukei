# PBI: AI 通信ログ DailyDir にサイズ上限と肥大化ファイル読込防御を追加する

> **ステータス**: **READY**（2026-12-31 起票・未着手）
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)
> **レビュー報告書**: `.holistic-review-tmp/holistic-2026-12-31.md` の節 17（候補12）

## ユーザーストーリー
pdfukei の保守担当として、既定の AI 通信ログ保存先 `CommLogTarget::DailyDir` でも 1 日分の JSONL ファイルが際限なく肥大化せず、既に肥大化したログファイルを読むときもファイル全体をメモリへ読み込んでほしくない。なぜなら `SingleFile` には 8 MiB 上限と trim がある一方、既定の `DailyDir` は追記と 7 日 purge だけでサイズ上限がなく、AI リクエスト本文・レスポンス本文・エラー全文（`src/ai/openai_compat.rs:471-499`）を JSONL で記録し続けるため、1 日で数百 MB 級になり、さらに `read_fresh_records` が無制限の `std::fs::read_to_string` で読み込むため、その肥大化ファイルを読むだけで OOM・高遅延を招くから。

## 優先度
- 台帳: PBI 17（実行順 10 / RICE 4.0: R4 I2 C1.0 E2 / 出所: holistic-code-review 2026-12-31 候補12）
- 依存関係: なし
- 分類: fix（防御・失敗モード改善。正常系のログ内容・ファイル名規約・7 日保持は不変）

## 背景（現状と file:line・2026-12-31 実測）

- `src/ai/comm_log.rs:13-22`: `LOG_RETENTION_DAYS = 7` と `SINGLE_FILE_MAX_BYTES = 8 * 1024 * 1024`（SingleFile 専用の上限）はあるが、DailyDir 用の上限定数はない。
- `src/ai/comm_log.rs:25-31`: `CommLogTarget::DailyDir(PathBuf)` と `SingleFile(PathBuf)`。`DailyDir` の doc は「1 日 1 ファイル + 7 日 purge」のみを約束する。
- `src/ai/comm_log.rs:230,234-241`: `AiCommLogger` は `max_single_file_bytes` を持つが `new` で `SINGLE_FILE_MAX_BYTES` 固定。テスト（`:711,718`）がこの私有フィールドを直接書き換える。
- `src/ai/comm_log.rs:307-314`: `log_daily` は今日の `ai-comm-YYYY-MM-DD.jsonl` へ追記（`:288-301`）し、その後 `purge_daily_dir` を呼ぶだけでサイズ検査も trim も行わない。
- `src/ai/comm_log.rs:318-340`: `purge_daily_dir` は 7 日超過の `ai-comm-YYYY-MM-DD.jsonl` だけを削除する（`parse_daily_filename` は `:454-457`。非一致ファイルには触れない）。
- `src/ai/comm_log.rs:344-355`: `rewrite_single_file` が 7 日フィルタ（`read_fresh_records`）→ 破損行隔離 → 任意追記 → `trim_single_file_records` → 原子書き換え（`write_single_file`、`:407-419` の `safe_fs::write_atomic`、0600）を担うが、`SingleFile` 経路（`:357-359`, `:423-428`）からしか呼ばれない。
- `src/ai/comm_log.rs:367-396`: `read_fresh_records` は `path.exists()` のとき無条件に `std::fs::read_to_string(path)`（`:371`）でファイル全体を読む。サイズ上限もファイル長メタデータ検査もない。
- `src/ai/comm_log.rs:442-450`: `trim_single_file_records` は末尾（最新）行を必ず残し、古い行から落として `max_bytes` に収める共通ヘルパ。SingleFile のテスト `single_file_log_caps_size_and_drops_oldest`（`:707-742`）がこの挙動を固定する。
- `src/ai/openai_compat.rs:182-190`: `--ai-comm-log` 未指定時の既定は `CommLogTarget::DailyDir(default_comm_log_dir())` で、通常利用はすべて DailyDir 経路。
- `src/ai/openai_compat.rs:471-499,503-508`: 各試行ごとにリクエスト本文・レスポンス本文・エラー全文を含む `CommRecord` を組み立て、`logger.log(&record)` を best-effort で呼ぶ（失敗時は静的な warning のみで主結果を損なわない）。
- `src/ai/openai_compat.rs:16-19`: `SINGLE_FILE_MAX_BYTES` などが公開 re-export されている。上限値の公開名を変える場合は互換に配慮する。
- 既存テスト（`src/ai/comm_log.rs:548-579,617-654`）: DailyDir の 7 日 purge 境界（8 日前削除・ちょうど 7 日保持・無関係ファイル保持）と 0600/0700 の権限を固定している。

## ビジネス価値
- 既定の DailyDir 利用でも 1 日 1 ファイルが上限内に収まり、ディスク使用量が「7 日 × 上限」で予測可能になる（測定方法: 小さい上限値で複数回追記し、ファイルサイズと保持行を単体テストで assert）。
- 肥大化したログファイルが存在しても、読み込み時にファイル全体をメモリへ載せて OOM・高遅延を起こさない（測定方法: 上限を超えるファイルを用意し、有界読み込みで処理が完了することを単体テストで assert）。
- 正常系のログ内容・ファイル名規約 `ai-comm-YYYY-MM-DD.jsonl`・7 日保持・0600 権限・エラー隔離の挙動は従来どおり不変。

## BDD受け入れシナリオ

```gherkin
Scenario: DailyDir の当日ログが上限を超えたら古い行から trim される
  Given CommLogTarget::DailyDir の当日 ai-comm-YYYY-MM-DD.jsonl が上限ぎりぎりまで育っている
  When 新しい CommRecord を log する
  Then 当日ファイルは合計サイズ上限以内に収まり、最新レコードは必ず残り、古いレコードから落ちる
  And ファイルは既存の原子書き換え経路で 0600 のまま書き換わる
  And 上限未満の場合は追記のみで内容・行順が従来と一致する

Scenario: 肥大化したログファイルを読んでも全体をメモリへ読み込まない
  Given 上限（8 MiB 相当）を大きく超える JSONL ログファイルが存在する
  When read_fresh_records 経由で圧縮・trim が走る
  Then ファイル全体の read_to_string は行われず、有界の末尾読み込み（または明示エラー）で処理が完了する
  And 保持期限内の最新レコードは保持され、7 日超過レコード・破損行は既存規則どおり扱われる
  And 単一行だけで上限を超える場合はファイル全体を読まず明示的な PdfukeiError::AiMetadata を返し、best-effort ログ呼び出し元の主結果は損なわれない

Scenario: 7 日保持・ファイル名規約・正常系ログ内容は不変
  Given 8 日前・ちょうど 7 日前・当日の ai-comm-YYYY-MM-DD.jsonl と無関係ファイルが存在する
  When DailyDir で log または purge を実行する
  Then 8 日前ファイルだけが削除され、ちょうど 7 日前と当日は残り、無関係ファイルと非一致名は触られない
  And 上限内の通常ログは従来と同じ JSONL 1 行（キー順・値・マスク済み内容）で追記される
```

## 受け入れ基準
- [ ] DailyDir にも 1 ファイルあたりのサイズ上限を設け、既存 `SINGLE_FILE_MAX_BYTES`（8 MiB）と整合する単一定数で管理する（値を二重定義しない。公開 re-export 名・既存 `SingleFile` 挙動は不変）
- [ ] DailyDir の `log_daily` は追記後に当日ファイルが上限を超えた場合、既存の 7 日フィルタ＋一覧読み出し＋`trim_single_file_records` の共通経路で古い行から落とし、`write_single_file`（`safe_fs::write_atomic`・0600）で原子書き換えする。最新レコードは単独で上限を超えても保持する（既存 SingleFile と同じ規則）
- [ ] 上限未満の通常時は追記のみで、既存の DailyDir ログ内容・行順・0600/0700 権限・ファイル名規約・7 日 purge の境界（`today - days > LOG_RETENTION_DAYS`）が不変
- [ ] `read_fresh_records` はファイルサイズが上限を超える場合にファイル全体を読まない（末尾から上限相当バイトを有界読み込みし、先頭の途中行を捨てて完全行のみ扱う。単一行が上限超過で完全行を得られない場合は明示的 `PdfukeiError::AiMetadata` を返す）。`SingleFile` 経路にも同じ読込防御が効く
- [ ] 破損行の隔離（`SINGLE_FILE_QUARANTINE_SUFFIX`）と 7 日超過行の破棄が共通経路で壊れていない。DailyDir のサイズ上限書き換え時も破損行を無言で消さない
- [ ] 単体テストを `src/ai/comm_log.rs` に追加（DailyDir trim・上限未満不変・肥大化ファイルの有界読み込み・単一行上限超過のエラー・7 日保持の既存テスト無変更 green）と、必要なら `src/ai/openai_compat.rs` の best-effort ログ失敗で主結果が保たれることを確認
- [ ] 既存テストの削減・緩和なし、`RUSTC_WRAPPER="" make ci` 全緑

## テスト戦略
- 単体（`src/ai/comm_log.rs`）:
  - DailyDir で小さな上限（既存 `single_file_log_caps_size_and_drops_oldest` と同様にフィールドを差し替え）を使い、複数回 `log` してファイルサイズ・保持行数・最新レコード保持・古い行削除を assert
  - 上限未満の DailyDir 追記が従来と 1 バイトも変わらないこと（既存 `daily_log_purges_only_expired_ai_comm_files`・`daily_log_is_created_private_with_private_dir` を無変更で通す）
  - 上限超過の肥大化ファイル（例: 上限より十分大きい JSONL）を用意し、`read_fresh_records` / `purge` / `log` が有界読み込みで処理し、末尾の期限内レコードが残ることを assert。単一行 > 上限のファイルで `PdfukeiError::AiMetadata` が返り、ファイル全体が読まれないこと（サイズ上限を小さくして検証）を assert
  - 7 日境界・無関係ファイル非削除・`.corrupt` 隔離の既存テストが無変更で green
- 統合（`src/ai/openai_compat.rs`）: 既存の `logging_failure_does_not_fail_successful_suggestion` / `logging_failure_keeps_primary_api_error`（`:1031-1077`）を無変更で通過させ、DailyDir 既定（`:182-190`）でもログ失敗が主結果を損なわないことを必要に応じ 1 本追加
- 負の検証: サイズ上限チェック／有界読み込みを一時的に外すと、追加テストが肥大化ファイルで失敗（またはメモリサイズ依存のため、上限値と読み込みバイト数の観点で FAIL）することを確認して復元（コミットには含めない）
- 回帰: `cargo test -p pdfukei --lib ai::comm_log`、`cargo test -p pdfukei --lib ai::openai_compat` を先に回し、最終的に `RUSTC_WRAPPER="" make ci`

## 実装アプローチ（実装方針）
1. Outside-In: 上限超過の DailyDir ログと肥大化ファイル読込の単体テストを先に書き、現行実装で RED（サイズ超過のまま／無制限 read）を確認する。
2. 上限定数の整理: `SINGLE_FILE_MAX_BYTES` を単一の真実として DailyDir でも使用する（両者で共有する旨を doc に明記）。定数を増やす場合も値を重複させない。既存の re-export（`src/ai/openai_compat.rs:16-19`）の互換を保つ。
3. 共通ヘルパの再利用: `rewrite_single_file` / `read_fresh_records` / `trim_single_file_records` / `write_single_file` を DailyDir の当日ファイルにも適用できるよう整理する（例: 対象パスと `Option<String>` 追記行を受ける内部関数へ寄せ、`log_daily` は追記後に上限超過時のみ共通 rewrite を呼ぶ）。`max_single_file_bytes` フィールドは既存テストが直接触るため維持するか、テスト名・アクセスを最小限更新する。
4. 読込防御: `read_fresh_records` で `metadata().len()` を確認し、上限超過時は `SeekFrom::End` 等で末尾の有界ウィンドウ（上限バイト程度）だけを読み、先頭の不完全行を破棄して完全行のみ解析する。ウィンドウ内に改行がなく完全行を復元できない（単一行が上限超過）場合は `PdfukeiError::AiMetadata` の明示エラーを返す。上限以下のときは従来どおり（必要なら同じ読み込み関数で挙動不変）。
5. `log_daily` は追記後（既存の purge 呼び出し位置と整合させ、順序を 1 か所に固定）に当日ファイルの `metadata().len()` を検査し、上限超過時のみ 7 日フィルタ＋trim＋原子書き換えを実行する。上限未満では追記以外の I/O を増やさない。
6. `cargo test -p pdfukei --lib ai::comm_log` → `cargo test -p pdfukei --lib ai::openai_compat` → `RUSTC_WRAPPER="" make ci` を実行する。

## 見積もり
- 2 SP（根拠: `comm_log.rs` 内の共通 rewrite/read ヘルパの整理、有界読み込みの実装、DailyDir trim・肥大化読込・境界の単体テスト追加。外部 API・依存・GUI 変更なし）

## 技術的考慮事項

- 既存 `SingleFile` の 8 MiB と整合: 上限は `SINGLE_FILE_MAX_BYTES = 8 * 1024 * 1024`（`src/ai/comm_log.rs:20`）と同値を DailyDir にも適用し、値を二重定義しない。doc の「Maximum total size of a CommLogTarget::SingleFile log」は DailyDir にも適用される旨へ更新する（`max_single_file_bytes` の名前は既存テスト互換のため維持、または安全にリネーム）。
- 原子書き換え: DailyDir の上限超過時も `write_single_file` → `safe_fs::write_atomic`（`src/ai/comm_log.rs:407-419`）を使い、0600 権限・固定名 tmp シンボリックリンク非追従（既存テスト `single_file_log_ignores_legacy_fixed_temp_symlink` の性質）を継承する。追記済みレコードを含めて trim 対象にするため、追記→trim の間に読み手が見るサイズ超過は許容し、書き換え後に上限内へ収束させる。新レコード単独で上限を超える場合は既存 `trim_single_file_records` の「最新 1 行は必ず残す」規則に従う（`:437-449`）。
- 上限超過時の読込方式: `read_to_string` を廃し、`std::fs::metadata` でサイズ確認 → 上限超過なら末尾ウィンドウ（`max_single_file_bytes` 程度）を `File` の seek/read で有界読み込みし、先頭の部分行を `\n` まで読み飛ばす。JSONL は追記型で最新行が末尾にあるため、trim の「古い行から落とす」方針と整合する。ウィンドウ内に改行が存在せず完全行が得られない極端ケース（単一行が上限超過）は、ファイル全体を読まず `PdfukeiError::AiMetadata` を返す。`AiCommLogger::log` の呼び出し元（`src/ai/openai_compat.rs:503-508`）はログ失敗を warning に留めるため、主結果（提案・API エラー）は損なわれない。
- `.corrupt` 隔離との関係: DailyDir の当日ファイルを rewrite する際も既存の破損行隔離（`SINGLE_FILE_QUARANTINE_SUFFIX`、`:431-435`）を通し、破損行を黙って捨てない。隔離ファイル名 `ai-comm-YYYY-MM-DD.jsonl.corrupt` は `parse_daily_filename`（`:454-457`）に一致しないため 7 日 purge の対象にならない既存挙動は変えない（変更する場合は本 PBI の範囲外として注記）。
- 保持日数・ファイル名規約: `ai-comm-YYYY-MM-DD.jsonl`（UTC）、`LOG_RETENTION_DAYS = 7`、境界 `today - days > LOG_RETENTION_DAYS` は不変。UTC 日付計算・`parse_ymd_days` のバリデーションも触らない。
- ネットワーク境界（I7）: `comm_log.rs` はネットワーク I/O なし。変更後も `tests/guards/architecture_guard.rs` の I7 ガードを維持する。
- 並行性: 既存実装はプロセス間ロックを持たないため新規ロックは導入せず、既存の best-effort 契約の範囲で原子置換のみを保証する。

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '13,31p;225,241p;307,396p;407,457p' src/ai/comm_log.rs
grep -n "CommLogTarget::DailyDir\|logger.log\|SINGLE_FILE_MAX_BYTES" src/ai/openai_compat.rs
grep -n "daily_log\|single_file_log_caps\|read_fresh_records" src/ai/comm_log.rs
```
既実装確認済み（2026-12-31 実測）: `log_daily`（`src/ai/comm_log.rs:307-314`）にサイズ検査はなく、`read_fresh_records`（`:367-396`）は `:371` で無制限 `read_to_string`、既定ターゲットは DailyDir（`src/ai/openai_compat.rs:182-190`）。

### 実装手順
1. DailyDir の上限超過 trim と肥大化ファイル読込の単体テストを先に追加し RED を確認する。
2. 上限定数を SingleFile と共有し、DailyDir の `log_daily` から共通 rewrite 経路を呼べるようにする。
3. `read_fresh_records` をサイズ検査＋有界末尾読み込みに変更し、単一行超過は明示エラーにする。
4. 既存の DailyDir 7 日 purge・権限・SingleFile テストが無変更で green であることを確認する。
5. `RUSTC_WRAPPER="" make ci` を通し、必要に応じて `make build` も実行する。

### 落とし穴
- `single_file_log_caps_size_and_drops_oldest`（`src/ai/comm_log.rs:707-742`）は `logger.max_single_file_bytes` を直接代入している。フィールド名・可視性を変えると既存テストが壊れるため、テスト無変更を優先するならフィールドを維持する。
- `write_single_file` は空スライスでも `"\n"` を書く。DailyDir の rewrite で行が 0 件になるケース（全行破損や期限切れで実質空）をどう扱うか既存 SingleFile と揃え、意図しない空行や削除を避ける。
- 有界読み込みで UTF-8 マルチバイト境界を割らないよう、途中行の破棄はバイト列で `\n` を探してから `String::from_utf8_lossy` 等でデコードする（または完全行境界だけを扱う）。
- `log_daily` の順序（追記 → purge → 上限 rewrite など）を決め打ちし、テストの時計・日付計算を既存 `test_clock` / `date_stamp` で再現する。
- `openai_compat.rs:16-19` の re-export 一覧は外部公開面。新定数を足す場合は必要に応じ追加し、既存名を壊さない。
- 上限チェックの追加 I/O（`metadata` 1 回）が通常ログ経路の best-effort 挙動を変えないこと（失敗時は既存どおり `AiMetadata` エラー→呼び出し側 warning）。

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑
- [ ] ドキュメント更新判断済み（`SINGLE_FILE_MAX_BYTES` などの doc、ユーザー向け挙動変更の README/CHANGELOG 要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
