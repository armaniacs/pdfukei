# PBI: sidecar 出力ポリシーを単一検証へ集約し入力上書きガードを閉じる

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 2・sidecar 19 passed、ocr_sidecar 統合 3 passed）

## ユーザーストーリー
sidecar を書き出す利用者として、Markdown/HTML の書き出し先が入力 PDF や既存ファイルと衝突した場合、どの公開 API 経由でも同じ規則で拒否され、入力を壊さないでほしい、なぜなら現在は検証経路によって `出力==入力` のガードが抜けており、入力ファイルを上書きし得るから

## 優先度
- 順位: 2 / 10。RICE 7.60（Reach=4 / Impact=2 / Confidence=0.95 / Effort=1.0）
- 依存: なし
- 対象: `src/ocr/sidecar.rs`、関連テスト・呼び出し元

## 背景（レビュー実測）
- 出力先ポリシーが3箇所に複製されている: `validate_sidecar_output`（`src/ocr/sidecar.rs:598-628`）、`StagedSidecar::stage`（`:644-668`）、`StagedSidecar::commit`（`:682-694`）。
- `path == input` を拒否する `OutputSameAsInput` ガードは `validate_sidecar_output`（`:611-614`）にのみ存在し、公開 `stage` / `commit` にはない。
- `sidecar_paths`（`:589-590`）は `<dir>/<stem>.md` を作るため、入力が `scan.md` のように拡張子 `.md` で同じディレクトリに sidecar を出すと `markdown == input` になる。`stage` / `commit` / `write_sidecar_files` を直接使う経路では入力 PDF を上書きし得る。
- `stage` は検証より先に `create_dir_all` を実行しており（`:650`）、「純粋な事前検証」と「副作用を伴う staging」の責務境界が曖昧。

## BDD シナリオ
1. Given 入力ファイルが `scan.md` で、sidecar 出力先が同じディレクトリ、When `StagedSidecar::stage` -> `commit` または `write_sidecar_files` を force 付きで呼ぶ、Then `OutputSameAsInput` エラーになり、入力ファイルの内容と mtime は変化しない。
2. Given sidecar 出力先が通常のファイル（ディレクトリでない）、When 任意の公開経路で作成する、Then 同じ文言の `Sidecar` エラーになる。
3. Given 既存の `.md` / `.html` があり force=false、When 任意の公開経路で作成する、Then `OutputExists` エラーになる。force=true なら従来どおり原子的に置換される。

## 受け入れ基準
- [x] 出力先ポリシー検証を単一の純粋関数へ集約し、`validate_sidecar_output` / `stage` / `commit` が同じ検証関数を通る（重複ロジックを削除）
- [x] `path == input` ガードが `stage` / `commit` を含む全公開経路で有効になり、入力ファイルへ触れないことをテストで固定
- [x] `validate_sidecar_output` はファイル/DIR を作成しない純粋検証のまま、`stage` のディレクトリ作成は検証成功後に実行される
- [x] 既存の sidecar の正常系（新規作成・force 置換・原子的ペア公開・失敗時ロールバック）の挙動とエラー文言は不変
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- `src/ocr/sidecar.rs` の単体テストに `scan.md` 入力の衝突ケース、`stage`/`commit` 直接呼び出しの衝突ケース、force 有無、出力先がファイル/ディレクトリのケースを追加
- 既存の `tests/integration/ocr_sidecar.rs` を回帰

## 実装アプローチ
- 純粋な `validate_sidecar_targets(input, paths, force)` を導入し、3箇所から呼ぶ。`input: Option<&Path>` を `StagedSidecar` に保持するか、`stage` の引数で入力パスを受け取れる形にする（既存公開 API の互換に注意し、内部呼び出し元 `pipeline.rs` 等を更新）
- ファイル/DIR 種別・存在・force・`path == input` の判定順を1箇所に固定し、エラー文言は現行と同一に保つ

## 見積もり
- SP: 1
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
