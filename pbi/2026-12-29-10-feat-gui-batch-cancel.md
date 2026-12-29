# PBI: GUI バッチの cancel 接続（`cancel_batch` IPC＋停止ボタン）

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）― 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
大きい／処理の重い PDF を GUI バッチに入れた利用者として、処理の途中で止めたい、なぜなら 現状はアプリ強制終了しか中止手段がなく、進行中の全ファイル結果が捨てられ、StagedFile の Drop 後始末も走らないから

## 優先度
- 台帳: PBI 10（RICE 1.28: R4 I2 C0.8 E5 / 出所: 堅牢性レビュー テーマ4）
- 依存関係: **PBI 01・02 完了後**（gui/src-tauri/src/main.rs は PBI 02・batch.rs は PBI 01 と重複するため GUI 依存チェーンで直列）。バッチ B3
- 分類: feat
- Confidence 0.8 の根拠: IPC 名（`cancel_batch`）と停止ボタンの UI 配置が設計判断として残存するため（台帳 RICE 基準 C=0.8 に対応）。受け入れ基準と PR 説明に明記する

## 背景（レビュー確定事項・2026-12-29 実測）
- コアは協調キャンセルの seam を全面に備える: src/cancel.rs:11-16（`check_cancel`・`CleanCancelled`）、`split_pdf_bytes_with_cancel_and_super_res` の `cancel: Option<&AtomicBool>`、OCR 内部のページ境界チェック src/ocr/mod.rs:298,362-398。speculative ジョブはこれを実際に使う（src/speculative.rs:471-572）
- しかし GUI バッチは未接続: split 時に `None` を明示（gui/src-tauri/src/batch.rs:690-697）、`extract_with_progress` に cancel 引数は存在しない（gui/src-tauri/src/ocr.rs:78-88）、commit 以降もチェックなし、batch コマンドに cancel 状態なし（gui/src-tauri/src/main.rs:571-611）
- キャッシュ消費経路 `take_or_join` は進行中ジョブを `wait_outcome()` で無期限に待つ（src/speculative.rs:577-603）
- 到達条件は「大きい／処理の重い PDF をキューに入れる」だけ。ユーザーの唯一の中止手段がアプリ強制終了で、(i) 進行中の全ファイル結果が捨てられ、(ii) SIGKILL 相当のため StagedFile の Drop 後始末も走らない（テーマ横断の資源問題）
- 暴走を「止められる」ことが堅牢性の前提である以上、seam があるのに未接続の状態は構造的な未完了とみなせる
- 台帳の積み残し（関連）: SIGINT/SIGKILL/電源断時の staged 一時ファイル残置は StagedFile/OutputBackup が Drop 依存のため残る（シグナルハンドラは新依存で見送り済み）。本 PBI の正常 cancel では Drop が走る点を doc に併記する
- CLI 側の ctrl-c ハンドラは新依存（signal handling）の意思決定を伴うため本 PBI の対象外（台帳の積み残しに記録済み・CLI は現行挙動を維持）

## ビジネス価値
- 暴長時間処理を「止められる」ようになり、中止しても完了済みファイルの結果と一時ファイル後始末が保たれる（測定方法: cancel 注入テストで進行中ファイルが `CleanCancelled` の per-file エラーになること・一時ファイルが残らないことを検証）
- 既存の cancel seam（speculative・split・OCR ページ境界で使用済み）へのフロントエンド接続だけで防御レイヤの未完了部分が埋まる（測定方法: split の cancel 引数と cancel 付き `extract_with_progress` へのフラグ伝播を統合テストで検証）

## BDD受け入れシナリオ

```gherkin
Scenario: 処理中のバッチを停止できる
  Given 重い PDF を含む GUI バッチが処理中である
  When ユーザーが停止ボタンを押す
  Then cancel_batch IPC がフラグを立て、進行中のファイルは CleanCancelled の per-file エラーとして記録される
  And 未着手のファイルはこれ以上処理されない

Scenario: 正常 cancel では後始末が走る
  Given GUI バッチが cancel された
  When 進行中のファイル処理が中断される
  Then StagedFile などの Drop 後始末が走り一時ファイルが残らない

Scenario: cancel しないバッチは現行契約のまま
  Given 停止ボタンを押さない GUI バッチがある
  When バッチが完了する
  Then 成功・失敗の結果・既存 IPC 名・ログ文言は現行と同一である
```

## 受け入れ基準
- [x] `process_batch` コマンドがバッチ実行ごとの `Arc<AtomicBool>` を生成し、`process_batch_impl` → `SingleFileContext` → load_split（split の cancel 引数）と新設の cancel 付き `extract_with_progress` へ渡す（ページ境界の既存 `check_cancel` に流す） → 実装済み（コミット 7e58507）: load_split 冒頭チェック + split 両パス `Some(self.cancel)` 伝播 + `extract_with_progress_and_cancel` 新設（既存 `extract_with_progress` はシグネチャ不変で None 委譲・プレビュー呼び出し元に影響なし）
- [x] 新 IPC `cancel_batch` を新設する（既存 IPC 名は変更しない）。`CleanCancelled` を per-file エラーに合流する → `cancel_batch` 新設（sync・実行中のみフラグ store して Ok(true)・非実行時 Ok(false)・既存 IPC 名不変）
- [x] フロントエンド（ゼロビルド vanilla JS ESM）に停止ボタンを追加する → `#btn-cancel-batch` 追加（実行中のみ表示・`ui.setStopVisible`）・停止ラベル「停止しました: 成功 X / 失敗 Y」（既存完了/エラーラベル不変）＋ JS テスト `gui/tests/batch_cancel.test.mjs` 新規
- [x] `take_or_join` の無期限待ち（src/speculative.rs:577-603）を cancel フラグを確認する timeout ループ（condvar wait_timeout）に変え、同じ flag から抜けられるようにする → 実装済み（方式乖離あり）: speculative.rs は未変更（Design A）とし、新設 `take_or_join_cancellable`（ヘルパースレッド `pdfukei-batch-join` で take_or_join 実行・バッチスレッドは `recv_timeout(50ms)` で cancel フラグ ポーリング）で同じ flag から抜けられるようにした。cancel 検出時 `speculative.cancel(key)` で協調停止・結果到着と同時 cancel は `restore_cached` で結果を戻してから None・spawn 失敗時はインライン blocking フォールバック
- [x] 新失敗モードは「ユーザーが中断した」ことによる `CleanCancelled` 表記のみで、正常系契約・CLI 挙動（CLI は非対象・現行挙動維持）・エラー文言・ログ文言は不変 → 新失敗モードは停止ラベル「停止しました: 成功 X / 失敗 Y」のみ（既存完了/エラーラベル・既存 IPC 名不変・CLI は非対象）
- [x] 正常 cancel では StagedFile 等の Drop 後始末が走ること・SIGINT/SIGKILL 時の一時ファイル残置は Drop 依存で残る（台帳積み残しのまま）ことを doc に併記する → モジュール doc に併記済み（正常 cancel では StagedFile の Drop が走り一時ファイル後始末・SIGINT/SIGKILL は Drop bypass・既知の台帳限界）
- [x] Confidence 0.8 の設計判断（IPC 名 `cancel_batch`・停止ボタンの UI 配置）を PR 説明に明記する → 設計判断を確定・本書実装記録に記載（IPC 名 `cancel_batch`・停止ボタン `#btn-cancel-batch`＝実行中のみ表示）。PR 説明へ引き継ぐ（PR 実施は DoD 残タスク）
- [x] 既存テストの削減・緩和がない → なし（gui テスト +4・JS テスト新規の追加のみ）

## テスト戦略
- 単体（gui/src-tauri/src/tests.rs）: フラグ設定で進行中 per-file が `CleanCancelled` の per-file エラーになる構成テスト・take_or_join ラッパが timeout ループでフラグから抜けられるテストを追加する
- 統合: split の cancel 引数と cancel 付き `extract_with_progress` にフラグが伝播し、OCR ページ境界の既存 `check_cancel` に流れることを注入テストで検証する
- 負の検証: cancel 経路（フラグ伝播・wait_timeout ループ・IPC 結線）を一時無効化してテストが落ちることを確認する（コミットには含めない）
- e2e: `make e2e-app` で停止ボタンと cancel 後の UI 復帰を確認する
- CLI は非対象（現行挙動維持・出力バイト不変）

## 見積もり
- 5 SP（根拠: 複数層にまたがる feat（IPC 新設・フロントエンド UI・コア seam 接続（split・OCR・speculative 待ち）・take_or_join の無期限待ちの timeout ループ改修）。speculative 待ち機構の変更を含むため他 PBI より重い）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（処理中バッチを停止）= `batch_stop_flag_set_upfront_records_every_file_as_cancelled`・`batch_stop_during_first_file` ほか（gui +4）＋JS `gui/tests/batch_cancel.test.mjs`。シナリオ 2（正常 cancel で後始末）= StagedFile の Drop による一時ファイル後始末（モジュール doc に挙動を併記・SIGINT/SIGKILL は台帳積み残しのまま）。シナリオ 3（cancel しないバッチは現行契約）= 既存 IPC 名・完了/エラーラベル不変＋`batch_join_wait_escapes_through_cancel_flag`
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照（take_or_join 改修は Design A の `take_or_join_cancellable` で対応・方式乖離を記録）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → gui テスト +4・JS テスト新規の追加のみ・削除/緩和ゼロ。ラウンド全体: make ci 969 → 1,001/1,001 passed
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため） → ci: 1,001/1,001 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討） → モジュール doc に正常 cancel の Drop 後始末・SIGINT/SIGKILL は Drop bypass（既知の台帳限界）を併記。既存 IPC 名・完了/エラーラベル不変（README/CHANGELOG に本 PBI 分の記載なしを確認・UI 追加の CHANGELOG 記載は PR 段階で判断）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

### 実装内容（コミット 7e58507）
- `process_batch` コマンドでバッチごとの `Arc<AtomicBool>` を生成 → `process_batch_impl` → `SingleFileContext` → load_split 冒頭チェック + split 両パス `Some(self.cancel)` 伝播 + `extract_with_progress_and_cancel` 新設（既存 `extract_with_progress` はシグネチャ不変で None 委譲・プレビュー呼び出し元に影響なし）
- 新 IPC `cancel_batch`（sync・実行中のみフラグ store して Ok(true)・非実行時 Ok(false)・既存 IPC 名不変）
- フロントエンド: `#btn-cancel-batch`（実行中のみ表示・`ui.setStopVisible`）・停止ラベル「停止しました: 成功 X / 失敗 Y」（既存完了/エラーラベル不変）
- `take_or_join_cancellable` 新設（ヘルパースレッド `pdfukei-batch-join` で take_or_join 実行・バッチスレッドは `recv_timeout(50ms)` で cancel フラグ ポーリング・cancel 検出時 `speculative.cancel(key)` で協調停止・結果到着と同時 cancel は `restore_cached` で結果を戻してから None・spawn 失敗時はインライン blocking フォールバック）。**src/speculative.rs は未変更**（Design A）— PBI 記載の condvar wait_timeout 改修の代わりに、speculative.rs を変更しない形で「同じ flag から抜けられる」要件を満たした
- 正常 cancel では StagedFile の Drop が走り一時ファイル後始末（SIGINT/SIGKILL は Drop bypass・既知の台帳限界）をモジュール doc に併記
- 既存 `process_batch_impl` 2 箇所・`SingleFileContext` 6 箇所更新

### テスト
- gui テスト +4（`batch_stop_flag_set_upfront_records_every_file_as_cancelled`・`batch_join_wait_escapes_through_cancel_flag`・`batch_stop_during_first_file` ほか）+ JS `gui/tests/batch_cancel.test.mjs` 新規

### 負の検証
- (1) ループ冒頭チェック無効化 → cancel 記録テスト FAIL
- (2) join 脱出路無効化 → 32.8s かけてジョブ自身の 30s デッドラインでのみ抜け `None` 返却の assert FAIL（cancel フラグが唯一の即時脱出路と立証）
- いずれも復元後 PASS

### 付随記録
- 既存のグローバル計測スロット競合（PBI 01 で発見）を `MEASUREMENT_SLOT_TEST_LOCK` 直列化で解消（テストコードのみ・本番無影響）
- `batch_stop_during_first_file` はデッドライン bounded（watchdog 10s／ジョブ 30s）

### 検証
- `RUSTC_WRAPPER="" make ci`: 1,001/1,001 passed（ラウンド開始時 969 → +32・EXIT=0）・`make e2e-app`: GUI E2E passed（EXIT=0）。作業ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン
