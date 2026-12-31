# PBI: 出力予約・finalize protocol を共有 pipeline に集約する

> **ステータス**: **READY**（2026-12-31 未着手）
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
pdfukei の保守担当として、出力ファイルの書き込みを「名前予約の取得 → 保存 → 成功時だけ予約確定／失敗時ロールバック」という 1 つの共有関数で行いたい。なぜなら今は同じ protocol が CLI 単体・CLI バッチ・GUI バッチの 3 箇所に手書きされ、予約の commit/drop、出力名、エラー文言、サイドカーのロールバックがそれぞれ独立に進化しており、1 箇所だけ直すと `_2` の連番ゴーストやロールバック漏れが起きるからだ。

## 優先度
- 台帳: PBI 15（実行順 8 / RICE 4.67: R7 I2 C1.0 E3 / 候補6 / 出所: `.holistic-review-tmp/holistic-2026-12-31.md` の 15 節）
- 依存関係: PBI 14（`src/main.rs` の OCR ライフサイクル core 化）の後。PBI 16 が `src/main.rs` を共有しており本 PBI に依存する。バッチ計画では B3（PBI 15・22 並列）で、担当ファイルは `src/pipeline.rs` / `src/main.rs` / `gui/src-tauri/src/batch.rs` / `src/output_policy.rs` の doc
- 分類: refactor（外部挙動・出力名・エラー文言・ロールバック挙動・サイドカー契約は不変。GUI の split フック共有化は今回対象外）

## 背景（現状と file:line）

- 予約取得 → 保存 → 成功 commit／失敗 drop の 3 実装:
  - CLI 単体: `src/main.rs:410-422`。`RenamedReservation::acquire(renamed, &output_path, &mut used_names)` → `embed_and_save(...)` → `reservation.commit()`。エラー時は `?` で早期リターンし `Drop` が予約を解放する
  - CLI バッチ: `src/main.rs:802-814`。`src/main.rs:410-422` と同一の 4 行（acquire / embed_and_save / commit）が並ぶ。コメント（`:798-801`）で `_2` ゴースト防止の意図を説明
  - GUI バッチ: `gui/src-tauri/src/batch.rs:903-953` の `SingleFileContext::commit`。`src/main.rs` の単体/バッチと異なり `Ok(paths)` なら `reservation.commit()`（`:941-944`）、`Err(err)` なら `drop(reservation)` して `format_gui_error(err)` で文字列化（`:946-951`）。さらに保存前の `ensure_writable_output` を `batch.rs:1171-1181` で独自に呼び、`commit_document_with_sidecar` 内部の `validate_output_target` との二重検証になっている
- 共有 finalize 本体: `src/pipeline.rs:239-284` の `commit_document_with_sidecar` が検証（`validate_output_target` `:207-209`）・サイドカー staging・`OutputBackup` 取得・`commit_document`（`:215-230`）・サイドカー commit・バックアップ破棄までを持つ。ただし名前の予約（`RenamedReservation`）は含まず、呼び出し側が acquire/commit を手書きする契約
- 予約・連番の実体: `src/output_policy.rs:201-238` の `resolve_renamed_output` が候補名を `used_names` に挿入し、`_2`・`_3` … を探索。`RenamedReservation` は `:267-305`。doc コメント `:260-266` は「各フロントエンドが書き込みを bracket する」と明記しており、3 箇所への分散が仕様化されている
- GUI の失敗時キャッシュ復元: `gui/src-tauri/src/batch.rs:1137-1203` の `process_single_file` に `restore_consumed_cache` を呼ぶ 4 分岐（OCR 抽出失敗 `:1139-1149`、メタデータ提案失敗 `:1154-1164`、書き込み前検証失敗 `:1171-1181`、commit 失敗 `:1192-1202`）が手書きされる。commit 失敗時は予約の drop（ロールバック）と投機キャッシュ復元の両方が順序依存で走る
- `src/main.rs:873-896` の `embed_and_save` は `commit_document_with_sidecar` への薄いラッパ（`TextEmbedMode::from(force_ocr)`）
- `src/pipeline.rs:102-155` の分割入口 `split_pdf_file_with_ocr[_and_super_res]` にはキャンセル・進捗フックがなく、GUI は `batch.rs:663-766` の `load_split` で投機キャッシュ消費と専用コールバック付きの分割を独自実装している。この split フック共有化は変更規模が大きく、review の 15 節でも今回対象外・台帳送り（トリガー: GUI バッチ分割配線の改修時）
- 既存の回帰テスト: `src/main.rs:1236-1318` `batch_apply_rename_releases_reservation_when_write_never_happens`、`gui/src-tauri/src/tests.rs:3593-3750` `single_file_commit_failure_releases_renamed_reservation_for_later_files`、`src/output_policy.rs:421-` `renamed_reservation_commit_keeps_name_for_later_files`、`src/pipeline.rs:424-467` `commit_failure_restores_existing_output_via_drop`、`:470-505` `successful_sidecar_commit_discards_backup_and_replaces_files`

## ビジネス価値
- 出力予約〜保存〜commit／ロールバックの protocol が 1 関数に集約され、CLI 単体・CLI バッチ・GUI バッチの変更が同期不要になる。予約の commit/drop 漏れによる `_2` ゴーストやロールバック漏れを、3 箇所を個別に直す必要なく防げる（測定方法: 3 経路の予約成功・失敗・panic のテストと、共有関数を外したときの負の検証で FAIL を確認）
- 出力名・`_2` 連番・エラー文言・既存ファイル復元・サイドカー出力・GUI の進捗イベントとキャッシュ復元は現行と完全に同一（測定方法: 既存テスト無変更での green と `make ci` / `make e2e-app` 全緑）

## BDD 受け入れシナリオ

```gherkin
Scenario: 予約成功時は予約を確定し、後続ファイルに _2 連番を振る
  Given --apply-rename 相当のリネーム候補名を持つ 2 ファイルがある
  When  1 ファイル目の保存が成功し、続けて同じ候補名の 2 ファイル目を finalize する
  Then  1 ファイル目は予約を commit して候補名のまま保存され、2 ファイル目は同じ候補名を避けて _2 付きで保存される
  And   CLI 単体・CLI バッチ・GUI バッチのどの経路でも同じ出力名になる

Scenario: 保存失敗時は予約をロールバックし、既存出力を復元する
  Given 既存の出力 PDF と、保存前に失敗する条件（例: サイドカー出力先がディレクトリ）がある
  When  finalize が失敗する
  Then  予約名は used_names から解放され、後続の同じ候補名ファイルは _2 ではなく素の候補名で保存される
  And  既存の出力 PDF とサイドカーは失敗前の内容のまま復元され、一時ファイル・バックアップは残らない
  And  エラーの型・文言（CLI は anyhow 連鎖、GUI は format_gui_error 相当の文字列）は現行と同一である

Scenario: 保存中の panic でも予約が残らない
  Given リネーム予約を取得した後に panic が発生する状態がある
  When  パニック包含の内側で finalize が巻き戻る
  Then   Drop により予約名が解放され、後続ファイルは素の候補名で保存される
  And   GUI の投機キャッシュ復元分岐は現行どおり保存失敗時に走る
```

## 受け入れ基準
- [x] 予約取得（`RenamedReservation::acquire`）→ 保存（`commit_document_with_sidecar`）→ 成功時 `commit`／失敗時 drop によるロールバックを 1 つの共有 finalize 関数（例: `pipeline::finalize_output_with_reservation`）に集約する。`src/output_policy.rs:260-266` の責任分離コメントも実態に合わせて更新する
- [x] CLI 単体（`src/main.rs:410-422`）・CLI バッチ（`src/main.rs:802-814`）・GUI バッチ（`gui/src-tauri/src/batch.rs:920-953`）の 3 箇所が同じ共有 finalize 関数を呼び、各箇所に acquire/commit/drop の手書きブロックを残さない
- [x] 出力名・`_2` 連番・エラー文言（CLI の anyhow 連鎖／GUI の `format_gui_error` ラップ）・失敗時の既存ファイル復元・サイドカー staging/commit・進捗イベント順序・キャンセル挙動は不変。`TextEmbedMode` の決定（`force_ocr`）は現行どおり呼び出し側が渡す
- [x] 予約成功・保存失敗ロールバック・panic ロールバック・連番 `_2` の振る舞いを自動テストで固定し、CLI 3 経路のうち少なくとも単体とバッチ、GUI バッチの既存回帰テスト（`src/main.rs:1236-1318`、`gui/src-tauri/src/tests.rs:3593-3750`）を無変更または強化済みで通す
- [x] GUI の split フック共有化（`gui/src-tauri/src/batch.rs:663-766` と `src/pipeline.rs:102-155` の入口統合）は対象外とし、触らない。GUI の失敗時キャッシュ復元（`batch.rs:1137-1203` の 4 分岐）も挙動を変えず、commit 失敗時に予約解放と復元が順序どおり走ることを維持する
- [x] 既存テストの削減・緩和なし。GUI バックエンドを変更するため `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑（実施前後のテスト件数を記録）

## テスト戦略
- Outside-In / 単体: `src/pipeline.rs` に共有 finalize 関数の単体テストを追加する。一時ディレクトリで (a) 成功時に予約が残り後続が `_2` になる、(b) 保存失敗（サイドカー先をディレクトリにする等の既存手法）で予約が解放され素の候補名に戻る、(c) `catch_unwind` 内で panic させても予約が解放される、の 3 点を固定
- 既存回帰: `src/main.rs:1236` の CLI バッチ予約テスト、`gui/src-tauri/src/tests.rs:3593` の GUI 単体ファイルテスト、`src/output_policy.rs:421` 群、`src/pipeline.rs:424,470` のバックアップ復元・破棄テストを維持する
- 負の検証: 共有 finalize 関数内の `reservation.commit()` を外す／エラー時に drop しない変更を一時的に入れると、単体テストまたは既存回帰テストが FAIL することを確認してから復元する（コミットには含めない）
- E2E / 回帰: `RUSTC_WRAPPER="" make ci` と `make e2e-app`（GUI バッチ変更のため）。出力バイト・JSON 契約の既存テストが無変更で通ることを確認

## 実装アプローチ
1. 現行 3 箇所の引数・戻り値・エラー変換・予約の所有権の流れを表にする（acquire 条件の `renamed`、`used_names` の借用、`force_ocr` → `TextEmbedMode`、`sidecar_dir`、`force`、GUI の事前 `ensure_writable_output` の有無）
2. 共有 finalize 関数のシグネチャを `src/pipeline.rs` に定義する。予約の取得から `commit_document_with_sidecar` 呼び出し、成功時 `commit()` までを内部で行い、`Result<Option<SidecarPaths>>` を返す。エラー変換（GUI の文字列化）は呼び出し側に残して CLI のエラー型を変えない。引数が 8〜9 個になるため `#[allow(clippy::too_many_arguments)]` は既存 `commit_document_with_sidecar` と同様に付けるか、必要なら小さな構造体にまとめる（公開 API の追加は最小限）
3. `src/main.rs:410-422` と `:802-814` を共有関数呼び出しに置き換える。`embed_and_save` が共有関数に吸収されるなら削除し、残すなら薄い委譲にする
4. `gui/src-tauri/src/batch.rs:920-953` を共有関数呼び出しに置き換える。GUI の保存進捗イベント（`:912-919`）は従来どおり保存前に発火させ、`format_gui_error` 変換と `Err` 時の `restore_consumed_cache` 分岐（`:1192-1202`）は呼び出し側に残す。GUI の事前 `ensure_writable_output`（`:1171-1181`）はエラー文言・キャッシュ復元順序を変えないため現状維持する
5. `src/output_policy.rs:260-266` の doc を「`pipeline` の共有 finalize が bracket する」に更新する
6. テスト追加 → 負の検証 → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
3 SP（根拠: 3 箇所の置換と共有関数 1 本の追加が中心。借用・エラー型・GUI イベント順序の保持に注意を要するが、新機能や大規模移動はない。R7 I2 C1.0 E3 = 4.67）

## 技術的考慮事項
- `RenamedReservation<'a>` は `used_names: &'a mut HashSet<String>` を借用するガード。共有関数はこの借用を引数で受け、内部で `acquire` と `commit`/drop を完結させる。`commit` は `self` 消費のため、成功パスで所有権を移して確定する形を崩さない
- 予約の解放は `Drop` に依存する。パニック時もアンワインドで確実に解放されることをテストで示す（`catch_unwind` は panic hook を抑止するか、テストプロセスを落とさない範囲で使う）
- GUI は失敗を `String` に変換して返す契約。共有関数が `PdfukeiError` を返し、GUI 側で従来どおり `format!("{:#}", format_gui_error(err))` することでエラー文言を完全一致させる
- `commit_document_with_sidecar` の検証・バックアップ・サイドカー staging の順序はそのまま利用し、二重検証や順序を変えない。`OutputBackup` の `Drop` 復元（`src/pipeline.rs:29-31` の参照維持コメント含む）も触らない
- 純 Rust・外部 PDF ライブラリ禁止（`tests/guards/architecture_guard.rs`）、無劣化クロップ分割、ゼロビルド GUI の不変条件を守る。公開 API の互換（`pdfukei` crate はライブラリとしてテストから利用）に注意し、既存の `pipeline` 公開関数は削除・改名しない（追加のみ）
- 共有 finalize 関数はキャンセル・進捗フックを持たない保存段専用にする。GUI split フック（`batch.rs:663-766`）や `split_pdf_file_with_ocr` の入口統合には踏み込まない

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "RenamedReservation" src/main.rs gui/src-tauri/src/batch.rs src/output_policy.rs src/pipeline.rs
grep -n "commit_document_with_sidecar\|embed_and_save" src/main.rs src/pipeline.rs gui/src-tauri/src/batch.rs
sed -n '400,430p;795,820p' src/main.rs
sed -n '900,955p;1135,1205p' gui/src-tauri/src/batch.rs
sed -n '239,305p' src/pipeline.rs
sed -n '260,305p' src/output_policy.rs
```
既実装確認済み（2026-12-31 実測）: 3 箇所の手書き予約ブロックと `src/pipeline.rs:239-284` の finalize 本体、GUI の 4 分岐キャッシュ復元が現存（未対処）。

### 実装手順
1. 既存テストを先に実行してベースライン件数を記録する（`cargo test --lib` / `cargo test --manifest-path gui/src-tauri/Cargo.toml` または `make ci` の件数）
2. 共有 finalize 関数の失敗系・成功系テストを `src/pipeline.rs` に追加し、現行実装で何が固定できるか確認する（Outside-In の一部は既存 3 箇所の呼び出しを直接テストできないため、共有関数の契約テストを先に書いてから置換する）
3. `src/pipeline.rs` に共有 finalize 関数を実装する。`commit_document_with_sidecar` を内部で呼び、成功時だけ `reservation.commit()` する
4. `src/main.rs` の単体・バッチを置換し、`embed_and_save` の扱いを整理する
5. `gui/src-tauri/src/batch.rs` の `commit` を置換し、保存進捗イベント・文字列エラー変換・キャッシュ復元の順序を維持する
6. `src/output_policy.rs` の doc 更新、負の検証、`RUSTC_WRAPPER="" make ci`、`make e2e-app`

### 落とし穴
- GUI の `Err` 分岐は `drop(reservation)` を明示してから文字列化していたが、共有関数内でエラー返却時に drop されるため同じ結果になる。ただし GUI の `restore_consumed_cache` は呼び出し側の `Err` 受領後に走るため、`doc` と `report` の所有権が共有関数に移動して戻らない設計にしない（`doc: &mut Document` の借用で渡す）
- CLI 単体（`src/main.rs:410-422`）は 1 ファイルのみで `used_names` がローカルだが、予約の commit を外すと将来の複数化でゴーストが出る。単体経路も必ず共有関数を通す
- `resolve_real_output` は `ensure_writable_output` を内部で呼ぶ経路とそうでない経路がある。共有 finalize 内の検証と二重になっても既存挙動なので順序・エラー型を変えない
- `gui/src-tauri/src/batch.rs:940-952` の `Ok`/`Err` 分岐は `Result<Option<SidecarPaths>, String>` を返す。共有関数の戻り値をそのままマップし、`?` で早期リターンすると `restore_consumed_cache` を飛ばす可能性があるため、既存の `match` 構造を保つ
- テストで `catch_unwind` を使う場合、`AssertUnwindSafe` とロック・panic hook の扱いに注意する。既存の `OutputBackup` 復元テスト（`src/pipeline.rs:424`）の手法を再利用する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする（予約成功／失敗ロールバック／panic ロールバック／`_2` 連番）
- [x] 受け入れ基準の全項目を満たす
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [x] 負の検証（共有 finalize の commit/drop を外すとテストが FAIL → 復元後 PASS）を記録
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑
- [ ] コードレビュー完了
