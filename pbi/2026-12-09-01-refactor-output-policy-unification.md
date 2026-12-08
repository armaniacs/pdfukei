# PBI 2026-12-09-01: output policy unification (refactor)

## 優先度

- 順位: 1位
- RICE: 9.0 = (Reach 9 x Impact 3 x Confidence 1.0) / Effort 3
- Reach 9: CLI と GUI の全実行経路が対象であり、分割出力のたびに重複ロジックを通過する
- Impact 3: 上書きガード欠落という実害（データ上書きリスク）に直結する
- Confidence 1.0: 下記背景の重複・未呼び出しは file:line で確認済み
- Effort 3: core への集約と GUI/CLI からの呼び替えであり、範囲が明確
- 根拠: 毎回実行経路＋上書きガードの実害
- 依存: なし（先頭で実施する）

## ユーザーストーリー

CLI ユーザーおよび GUI ユーザーとして、CLI と GUI のどちらの経路で分割しても、出力先の決定規則と上書き保護が同一であってほしい。なぜなら、経路によって上書きガードの有無が異なると、GUI 使用時に既存ファイルを意図せず上書きする実害が生じ、ツールの安全性への信頼が損なわれるからである。

## 背景（確認済み事実のみ）

- `src/cli.rs:234-239` の `file_name_of` と `gui/src-tauri/src/main.rs:260-265` の `display_file_name` は同一ロジックの複製である。
- `src/cli.rs:270-281` の `resolve_batch_output_path` と `gui/src-tauri/src/main.rs:247-258` の同名関数は複製である。`src/main.rs:60` は core 側（CLI 経由）を使用し、GUI は自前実装を使用している。
- `src/cli.rs:287-307` の `ensure_writable_output` は同一絶対パス拒否と `force` なし既存拒否を行う。`gui/src-tauri/src/main.rs:355-451` の `process_batch` は `ensure_writable_output` を呼び出していない。
- `src/cli.rs:211-231` の `to_split_options` と `gui/src-tauri/src/main.rs:126-146` の `GuiSplitOptions::to_core` は `SplitOptions` 組み立ての重複である。

## BDD シナリオ

### Scenario 1: GUI batch でも CLI と同一の出力先解決になる

- Given: 同一の入力ファイル集合と出力ディレクトリ指定がある
- When: CLI 経路の `resolve_batch_output_path` と GUI 経路の出力先解決をそれぞれ実行する
- Then: 両者が同一の出力パス集合を返し、命名規則の差異がない

### Scenario 2: GUI batch でも既存ファイルは force なしで拒否される

- Given: 出力先に既存ファイルが存在し、`force` が指定されていない
- When: GUI の `process_batch` で batch 実行する
- Then: CLI の `ensure_writable_output` と同一の理由で書き込みが拒否され、既存ファイルは上書きされない

### Scenario 3: 入力と同一絶対パスの出力は CLI/GUI ともに拒否される

- Given: 出力先が入力と同一絶対パスになる指定がある
- When: CLI または GUI の batch 実行で出力可否判定を行う
- Then: いずれの経路でも同一絶対パスとして拒否され、入力ファイルは破壊されない

## 受け入れ基準

1. `file_name_of` / `display_file_name` の重複が解消され、単一の core 実装を CLI と GUI が共有する。
2. `resolve_batch_output_path` の重複が解消され、GUI が core 実装を使用する（CLI の `src/main.rs:60` の使用経路と整合する）。
3. GUI の `process_batch` が `ensure_writable_output` と同等のガード（同一絶対パス拒否＋`force` なし既存拒否）を行う。
4. GUI ガード追加は挙動変更であるため、変更前に parity test で現行の上書き挙動を pin し、その上でガード追加後の挙動変更をテストで明示する。
5. `to_split_options` と `GuiSplitOptions::to_core` の `SplitOptions` 組み立て重複が解消され、変換規則が一箇所に集約される。
6. 既存の architecture guard / CLI help parity / 結合テストがすべて通過する。

## テスト戦略

- 変更前: GUI 現行上書き挙動を pin する parity test を追加し、ガード欠落の現状を固定する（RED としての記録目的）。
- 変更後:
  - core に集約した `resolve_batch_output_path` に対する unit test（命名・出力先解決の一致）。
  - `ensure_writable_output` 相当のガードに対する test（同一絶対パス拒否、`force` なし既存拒否、`force` あり通過）。
  - CLI/GUI 両経路の parity test（同一入力・同一指定で同一出力パス＋同一拒否理由）。
  - `SplitOptions` 組み立ての一元化に対する変換 test（CLI `to_split_options` と GUI `to_core` の等価性）。
- `make ci`（fmt / clippy `-D warnings` / test / e2e）の通過を必須とする。

## 見積もり

- 3SP

## DoD

- 上記受け入れ基準の全項目を満たす。
- 追加・変更したテストがすべて通過する。
- `make ci` が通過する。
- PBI 以外の既存ファイルの仕様変更点がレビュー可能な差分として説明できる。
