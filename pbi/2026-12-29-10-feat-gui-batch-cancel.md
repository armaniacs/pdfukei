# PBI: GUI バッチの cancel 接続（`cancel_batch` IPC＋停止ボタン）

> **ステータス**: `TODO`（未実装）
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
- [ ] `process_batch` コマンドがバッチ実行ごとの `Arc<AtomicBool>` を生成し、`process_batch_impl` → `SingleFileContext` → load_split（split の cancel 引数）と新設の cancel 付き `extract_with_progress` へ渡す（ページ境界の既存 `check_cancel` に流す）
- [ ] 新 IPC `cancel_batch` を新設する（既存 IPC 名は変更しない）。`CleanCancelled` を per-file エラーに合流する
- [ ] フロントエンド（ゼロビルド vanilla JS ESM）に停止ボタンを追加する
- [ ] `take_or_join` の無期限待ち（src/speculative.rs:577-603）を cancel フラグを確認する timeout ループ（condvar wait_timeout）に変え、同じ flag から抜けられるようにする
- [ ] 新失敗モードは「ユーザーが中断した」ことによる `CleanCancelled` 表記のみで、正常系契約・CLI 挙動（CLI は非対象・現行挙動維持）・エラー文言・ログ文言は不変
- [ ] 正常 cancel では StagedFile 等の Drop 後始末が走ること・SIGINT/SIGKILL 時の一時ファイル残置は Drop 依存で残る（台帳積み残しのまま）ことを doc に併記する
- [ ] Confidence 0.8 の設計判断（IPC 名 `cancel_batch`・停止ボタンの UI 配置）を PR 説明に明記する
- [ ] 既存テストの削減・緩和がない

## テスト戦略
- 単体（gui/src-tauri/src/tests.rs）: フラグ設定で進行中 per-file が `CleanCancelled` の per-file エラーになる構成テスト・take_or_join ラッパが timeout ループでフラグから抜けられるテストを追加する
- 統合: split の cancel 引数と cancel 付き `extract_with_progress` にフラグが伝播し、OCR ページ境界の既存 `check_cancel` に流れることを注入テストで検証する
- 負の検証: cancel 経路（フラグ伝播・wait_timeout ループ・IPC 結線）を一時無効化してテストが落ちることを確認する（コミットには含めない）
- e2e: `make e2e-app` で停止ボタンと cancel 後の UI 復帰を確認する
- CLI は非対象（現行挙動維持・出力バイト不変）

## 見積もり
- 5 SP（根拠: 複数層にまたがる feat（IPC 新設・フロントエンド UI・コア seam 接続（split・OCR・speculative 待ち）・take_or_join の無期限待ちの timeout ループ改修）。speculative 待ち機構の変更を含むため他 PBI より重い）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため）
- [ ] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
