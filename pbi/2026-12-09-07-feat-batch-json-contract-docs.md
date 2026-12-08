# PBI: バッチ／dry-run JSON契約の文書化

## ユーザーストーリー
スクリプトやエージェントの作者として、バッチと `--dry-run --format json` の出力キー体系を文書で確認したい、なぜなら現状は `docs/cli.html` に記載がなく、E2Eテストと実出力を見比べないとキーを確定できないから。

## ビジネス価値
- CLI/APIファースト（PBI 04–07）の機械可読契約が「読める」状態になり、連携実装の試行錯誤が減る。測定方法: `docs/cli.html`（日英）のJSON節に記載のキー例を `cargo run -p pdfukei -- --dry-run --format json` の実出力と突き合わせ、差分ゼロであること。

## BDD受け入れシナリオ

```gherkin
Scenario: dry-run JSONのキーが文書と一致する
  Given サンプルの見開きPDFがある
  When  `--dry-run --format json` を実行し、文書のキー例と比べる
  Then  トップレベルキーと `pages[]` のキー集合が文書通りである

Scenario: バッチJSON（成功・失敗・dry-run）の形が文書と一致する
  Given 正常ファイルと存在しないファイルを混ぜたバッチ入力がある
  When  バッチ（通常・dry-run・`--format json`）を実行し、文書と比べる
  Then  成功時・失敗時・dry-run時の3形状がいずれも文書通りで、`ok`/`error`/`inspection` の有無が文書通りである
```

## 受け入れ基準
- [ ] `docs/cli.html` にバッチ／dry-run JSONの3形状（成功・失敗・dry-run）のキー表と最小例がある
- [ ] `docs/en/cli.html` が同一ID・同一コマンドで英訳され、`cargo test -p pdfukei --test docs_site` が通る
- [ ] 記載例が実出力と一致する（`--help` 同期と同様に目視＋コマンドで裏取り）
- [ ] 将来のキー追加時の更新手順がコードコメント（`batch_error_json`／`split_summary_json`／`inspection_to_json` 付近）に1行以上ある
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 文書の最小例と実出力の一致確認（手作業＋`docs_site` の日英・リンク・オプション検証が回帰を守る）

### 統合テスト
- `docs_site`（既存）が日英のID・コマンド一致を検証する。キー表自体の新テストは追加しない（文書差分は実出力突き合わせで担保）

### 単体テスト
- なし（コード変更なし。コメント追加のみ）

## 実装アプローチ
- **Outside-In**: まず文書の雛形（3形状の表）を書き、実出力との差分を洗い出してから埋める
- **Red-Green-Refactor**: `docs_site` テストが通る範囲で日英を同時編集
- **リファクタリング**: 該当なし（文書追加のみ）

## 見積もり
1ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。コード変更を含まないため他PBIと競合しない
- テスタビリティ: `tests/docs_site.rs` が `id="..."` と `cmd-block` の一致、日英一致を検証する。新規IDを付ける場合は日英両方に同じIDを付けること
- 非機能要件: テーマ（校正台・朱色ライン）は変えない。`id="options"` の節に `--` を含む文字列を置かない（`docs_site` のパース制約。plan 2026-12-08-02 の Task 1 参照）

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること。2026-12-09時点で未記載を確認済み）
```bash
grep -rn "inspection\|results" docs/cli.html  # 0件のはず
grep -n "fn batch_error_json\|fn split_summary_json" src/main.rs  # 175・190行目付近が成功・失敗形状の正本
grep -n "fn inspection_to_json" src/preview.rs  # dry-run形状の正本
cargo run -p pdfukei -- --dry-run --format json <sample.pdf>  # 実出力の取得に使う
```

### 実装手順
1. 実出力3形状を取得し、キー表の雛形を `docs/cli.html` に書く（`cli.html` の `options` 節と同様の `spec-table` 形式を流用）
2. `docs/en/cli.html` に同一ID・同一コマンドで英訳する
3. `cargo test -p pdfukei --test docs_site` が通ることを確認する
4. `src/main.rs` の3関数付近に「文書の正本は `docs/cli.html` の当該節」旨の1行コメントを追加する
5. `make ci` で全体検証（軽量変更のため `make check`＋対象テストでも可だが、最終は `make ci`）

### 落とし穴
- 英語版でコマンド例を翻訳してしまうと `docs_site` の `commands` 一致テストが落ちる。コマンドは日英同一にすること
- `id="options"` 節と同様、`--` を含む文字列を新規節に置く場合は `docs_site` のパース（`--` 分割）に引っかからないか確認する
- スクリーンショットは撮り直さない（対象外。plan 2026-12-08-02 の Task 7 参照）

## Definition of Done
- [ ] 全BDDシナリオ（実出力突き合わせ2件）が実施されパスする
- [ ] コードレビュー完了
- [ ] ドキュメント更新済み（本PBI自体が文書更新。`CHANGELOG.md` Unreleasedに1行追記）
