# PBI: --apply-rename の幽霊予約と panic 後バックエンド再利用の安全化

> ステータス: **DONE**（2026-12-28 実装・検証完了）
>
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
`--apply-rename` でバッチ保存するユーザーとして、1 ファイルの失敗が後続ファイルの保存名を汚さず、panic 後も OCR バックエンドの再利用が安全だと根拠づけられた状態で使いたい、なぜなら 存在しないファイル名の幽霊予約が後続出力に不要な `_2` 接尾辞を付け、panic 後のバックエンド状態は検証ゼロで「たまたま動いている」だけだから

## 優先度
- 順位: 採番順（PBI 23・24 の後。PBI 26 は本 PBI の後）
- 依存関係: PBI 24 の後（`src/main.rs` 共有による直列化）

## 背景（レビュー確定事項）

発見 ID はラウンド台帳準拠。行番号は HEAD `ed64379` で検証済み。

- V1-4（幽霊予約）: `src/output_policy.rs:183-189`（`resolve_renamed_output`）— `ensure_writable_output` Ok 後に `used_names.insert(file_name.to_lowercase())`（:185）が走り、実書き込みは `src/main.rs:516` の `embed_and_save` 以降。包囲クロージャ（main.rs:497-534）内で insert 後・書き込み前に panic すると、存在しないファイル名だけが予約に残り、後続ファイルが同名でも不要な `_2` 接尾辞（:168-174・:173）で保存される。発現は `--apply-rename` 時のみ（`resolve_output_path` は `src/main.rs:370-371` の rename 分岐のみで呼ばれる）。panic 以外の Err 経路でも予約は残る同型の構造
- V1-4（バックエンド再利用）: 同クロージャは `&mut ocr_backend`（:503 の `ocr_backend.as_deref_mut()`。`OcrBackendSlot = Option<&'a mut (dyn OcrBackend + 'static)>`、main.rs:32）をキャプチャし、panic 吸収後も同一インスタンスを後続ファイルで再利用する。OronoBackend は `&mut self` 推論 + `warmed_up` フラグ（`src/ocr/engines/orono_tiny.rs:128-145`）を持ち、panic 後の tract 内部状態の安全性についての検証・doc・テストがゼロ（`src/panic_guard.rs:10-11` は AssertUnwindSafe 必要性の言及のみ）
- 経緯: panic 後の `used_names` 部分更新は PBI アーカイブで「想定内」と記載されてきたが（[2026-12-28-15-fix-batch-panic-containment.md](archive/2026-12-28-15-fix-batch-panic-containment.md):159）、adversarial review で実害指摘に昇格

## ビジネス価値
- `--apply-rename` のバッチで 1 ファイルが失敗しても、後続出力が存在しない幽霊名の `_2` を作らない（測定方法: 失敗 + 同名提案のバッチテストで `_2` が付かないことを確認）
- panic 後の OCR バックエンド再利用の安全性が doc とテストで根拠づけられ、「動いたから安全」に依存しない

## BDD受け入れシナリオ

```gherkin
Scenario: 書き込みに失敗したファイルの提案名が後続で再利用できる
  Given --apply-rename で 2 つの入力が同じ提案ファイル名になる
  When 1 つ目のファイルが名前予約後に書き込みへ到達せず失敗する（panic を含む）
  Then 2 つ目のファイルは不要な _2 接尾辞なしで提案名のまま保存される

Scenario: 書き込みに成功した同名提案は現行どおり衝突回避される
  Given --apply-rename で 2 つの入力が同じ提案ファイル名になり両方とも書き込みが成功する
  When バッチを完了する
  Then 2 つ目のファイルは _2 接尾辞で衝突が回避される（現行契約どおり）
```

## 受け入れ基準
- [x] 幽霊予約を解消する: 予約（`src/output_policy.rs:185`）後に実書き込みへ到達しなかった場合（panic を含む Err 経路）、当該名を予約から除去するか、insert を書き込み成功後に移す。設計（解放 / 成功後移設）と責務分担を doc コメントに記録する → **「失敗時解放」を採用**。`resolve_renamed_output` は解決時点での予約 insert を維持（GUI が `resolve_output_path` 経由で同じ契約に依存するためシグネチャ不変）し、書き込み側を `RenamedReservation` Drop ガード（output_policy.rs）で包囲: 保存成功時に `commit()`、それ以外の drop（unwind を含む）で当該名だけを lowercase 正規化のまま解放。設計と責務分担は `resolve_renamed_output` と `RenamedReservation` の doc コメントに記録
- [x] 失敗後の再解決で `_2` が付かないことを検証するテストを追加する（単体: 予約と失敗のライフサイクル。統合: 失敗ファイルと同名提案を含むバッチ） → 単体 3 件（`renamed_reservation_commit_keeps_name_for_later_files` / `renamed_reservation_drop_releases_only_the_reserved_name` / `renamed_reservation_releases_during_panic_unwind`）+ 統合 1 件（`batch_apply_rename_releases_reservation_when_write_never_happens`・実 `run_batch` + fake OCR backend + sidecar staging 阻塞）+ e2e 1 件（`e2e_batch_apply_rename_failed_file_releases_its_suggested_name`・実バイナリ）。ガード無効化の負の検証で統合・e2e とも Red（後続が `_2` 保存）になることを記録済み
- [x] ループ中の重複保証を壊さない: 書き込みに成功した同名提案は現行どおり `_2` 接尾辞で衝突回避される（既存 `e2e_batch_apply_rename_suffixes_collisions`、`tests/e2e/e2e_ai_metadata.rs:272` が green 維持） → 無編集で green 維持
- [x] バックエンド再利用の安全性: panic 吸収後の同一 OronoBackend インスタンス再利用について、panic 後にリセット（再構築 or `warmed_up` を落とす）する安全側実装を既定とする。コストが明白に大きい場合のみ安全性の根拠を doc + 決定記録で代替できるが、その判断と根拠を受入基準の達成として明示する → **panic 後の再構築（rebuild）を採用**。`RebuildingOcrBackend`（main.rs）がインスタンスを所有し、推論系メソッドを抜けた panic でインスタンスを破棄（`backend = None`）して unwind を再送出、次のファイルの最初の利用時にローカルモデルから再構築して再 warmup。コスト判断: 再構築は panic 発生時のみで、ローカルモデルファイルの読み込み 1 回（直前に使用済みなのでダウンロードなし）。成功ファイル間の再利用・先頭ページ 1 回の warmup 契約は不変。`src/ocr/*`（engines 含む）は無変更
- [x] バックエンドの扱いを検証するテストを追加する（リセット実装なら panic 後の再 warmup を確認、根拠記録なら AssertUnwindSafe の安全性根拠を `src/panic_guard.rs` の doc と対にして記録） → `rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one`: panic → 旧インスタンス破棄 → 次回利用で rebuild 1 回 + 新インスタンスが再 warmup を検証。`self.backend = None` を外すと Red になる負の検証を記録済み
- [x] `--apply-rename` の正常系（提案名での保存・`_2` 連番・golden・JSON）は変更前とバイト一致・同一挙動 → golden（`e2e_cli_golden_apply_rename_dry_run_note_bytes_are_pinned`）・既存衝突 e2e・既存 output_policy 単体（`renamed_output_suffixes_collisions_and_guards_input`）・JSON テストがすべて無編集で green。ガードは `used_names` のみを操作し PDF バイトへは触れない
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 952 tests run: 952 passed, 0 skipped（fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査 / 全 Rust ユニット・統合・ガード・CLI E2E・GUI バックエンド。nextest 0.9.152・2026-12-29 実施）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--ai-provider heuristic` + `--apply-rename` で同名提案になる 2 ファイルのバッチに失敗ファイルを混ぜ、失敗後に後続ファイルが unsuffixed 名で保存されることを検証する（heuristic は決定的で既存 e2e が構成の雛形: tests/e2e/e2e_ai_metadata.rs:272）
- 既存の衝突 e2e（:272）が green 維持であること

### 統合テスト
- panic 注入（PBI 23 で抽出した per-file 単位があればそれを流用）で、予約後に panic した場合の `used_names` 状態と後続ファイルの保存名を検証する

### 単体テスト
- `resolve_renamed_output`（`src/output_policy.rs:160-197`）の予約ライフサイクル: 成功時は予約が残り、失敗（panic 含む）時に解放または成功後移設になる。既存 output_policy テスト（:199 以降）の維持
- OronoBackend の `warmed_up` リセット（実装する場合）: フェイク `OcrBackend` 実装で warmup 呼び出し回数を確認する（`OcrBackendSlot` はトレイトオブジェクトなのでフェイク実装が可能、main.rs:32）

## 実装アプローチ
- **Outside-In**: 失敗 + 同名提案の e2e/統合シナリオを Red で固定 → 予約ライフサイクルの設計（解放 or 成功後移設）を実装して Green → バックエンド再利用の安全化を Refactor
- **Red-Green-Refactor**: 予約の移設/解放は `src/output_policy.rs` と `src/main.rs` の責務移動。既存の成功系テストを壊さず失敗系テストだけを追加する
- 縦スライス順:
  1. ベースライン
  2. 失敗系 Red テスト（単体 + 統合/e2e）
  3. 予約ライフサイクル実装 → Green（失敗時解放 or 成功後移設。実装者が決定し doc に記録）
  4. バックエンド再利用の安全化（panic 後の再構築 or `warmed_up` リセット、または安全性根拠の doc + 決定記録）
  5. 正常系 byte-identical 確認 → `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 23・24 の後に実施（`src/main.rs` 共有）。PBI 26 は本 PBI の後
- テスタビリティ: `OcrBackendSlot` はトレイトオブジェクト（main.rs:32）なのでフェイク実装で warmup を観測可能。予約の解放/移設は `HashSet<String>` 操作のみで新規依存不要
- 非機能要件: 正常系出力 byte-identical・既存エラー文言不変。heuristic プロバイダの提案名は決定的（既存 e2e が前提）。`panic = "abort"` 追加禁止・新規依存追加禁止

## 実装者向け注記

### 現状コードの確認（レビュー時に確認済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "used_names|resolve_renamed_output|resolve_output_path" src/output_policy.rs src/main.rs
rg -n "embed_and_save" src/main.rs
rg -n "warmed_up" src/ocr/engines/orono_tiny.rs
rg -n "apply-rename|apply_rename" tests/e2e/e2e_ai_metadata.rs
```
確認結果:
- 予約は `src/output_policy.rs:185`（`resolve_renamed_output` 内・`ensure_writable_output` Ok 後）。書き込みは `src/main.rs:516` 以降。rename 分岐は main.rs:370-371 のみ
- バッチ実行クロージャ（main.rs:497-534）は `ocr_backend.as_deref_mut()`（:503）をキャプチャし panic 吸収後も再利用
- 既存の衝突 e2e は heuristic プロバイダで決定的（tests/e2e/e2e_ai_metadata.rs:272）
- 単一入力経路（`run_single`・main.rs:222 で `used_names` を新規作成）は 1 ファイルしか処理しないため幽霊予約の実害なし。設計共通化の要否は doc で判断

### 実装手順
1. ベースライン取得
2. 失敗系テストを Red で追加（単体: 予約ライフサイクル。統合/e2e: 失敗 + 同名提案のバッチ）
3. 予約の設計と実装（失敗時の解放 or insert の書き込み成功後への移設。決定と理由を doc コメントに記録）
4. バックエンド再利用の安全化（panic 後の再構築 or `warmed_up` リセットを既定。コストが大きい場合のみ安全性根拠の doc + 決定記録で代替し判断を明示）
5. 正常系 byte-identical・既存 e2e の green 確認 → `RUSTC_WRAPPER="" make ci`

### 落とし穴
- insert を「書き込み成功後に移す」場合の移設位置に注意。現行は per-file 処理が直列なのでファイル 1 の書き込み前にファイル 2 が解決されることはないが、移設位置を間違えると重複保証（同名提案の `_2` 連番）が壊れる
- 予約解放を実装する場合は当該名だけを除去する（`to_lowercase()` で正規化された名前で登録されているため、除去も同じ正規化を使う。output_policy.rs:185）。他の名前の予約は保持する
- heuristic プロバイダの提案名は入力内容に依存する。fixture の文言を変えると提案名が変わり `_2` の前提が崩れる。既存 e2e（e2e_ai_metadata.rs:272）の fixture 構成を流用する
- OronoBackend の tract 内部状態の安全性を検証なしに主張しない。安全側（リセット）のコストが大きいと判断した場合も、判断と根拠を受入基準の達成として明示すること（黙って現状維持は不可）
- panic 後の `ocr_measurement` も部分更新のまま残るが、本 PBI の範囲は予約とバックエンド再利用。measurement は集計用途であり doc で影響を確認する程度に留める
- e2e の「失敗ファイル」は PBI 23 と同様に通常エラー（`b"not a pdf"` 等）を使う。panic による幽霊予約の検証は注入テスト（統合/単体）の役割

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（失敗後の再利用）= 統合テスト + e2e、panic 経路は単体の `catch_panic` + unwind drop 解放（予約後に panic を注入できる決定的な seam が本番コードに存在しないため、構造的保証 + 単体で担保。PR 本文に記載）。シナリオ 2（成功時の衝突回避）= 既存衝突 e2e green 維持
- [x] 受け入れ基準をすべて満たす（バックエンド安全性の判断記録を含む）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数差分を記録） → `cargo nextest list` 871 → 877（+6、削除・assertion 緩和・skip・`#[ignore]` なし）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（952 tests: 952 passed, 0 skipped）
- [x] ドキュメント更新済み（`CHANGELOG.md`。ユーザー向け挙動変化の有無を確認し README・docs も必要に応じて同期） → `CHANGELOG.md` の `[Unreleased]` ### Fixed に 2 件追記。CLI オプション・出力契約の変更がないため README・docs の同期は不要
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する
