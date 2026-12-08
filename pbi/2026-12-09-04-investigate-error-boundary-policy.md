# PBI-2026-12-09-04: Error Boundary Policy の調査と裁定

## メタデータ

- 種別: investigate
- 優先度: 順位 4位
- RICE: 2.4 (Reach 6 / Impact 1 / Confidence 0.8 / Effort 2)
- 依存: C1-C3 の後に着手すること
- 見積もり: 2SP

## ユーザーストーリー（なぜ）

CLI / GUI の利用者として、処理が失敗したときに黙って成功扱いになったり、意味不明な英語エラーのまま表示されたりしてほしくない。なぜなら、黙殺された失敗に気づかず原本を上書き・削除してしまうと取り返しがつかないからである。

開発者として、エラーの握りつぶし (`let _`) を残すべきか、明示的な伝播・通知失敗時の扱いに変えるべきかの方針を決めたい。なぜなら、個別修正を重ねる前に全体方針の裁定がなければ、場当たり的な修正が増えて保守性が下がるからである。

## 背景（確認済み事実のみ）

推測は含まない。下記のみを調査対象とする。

- `gui/src-tauri/src/main.rs:79-97` の `format_gui_error` は 6 変種のみ日本語化し、`other` は素通しである。
- `src/metadata.rs:107-125` の `preserve_file_metadata` は `let _` による黙殺を含む。
- `gui/src-tauri/src/main.rs:366,403,437` の `let _ = app.emit(...)` は進捗通知失敗の黙殺である。
- `src/geometry.rs:68` の `overlap.clamp(0.0, 0.499)` と `src/splitter.rs:75` の `validate` による `0.0..0.5` 拒否は二重基準である。

## BDD シナリオ

### シナリオ 1: エラー通知経路の棚卸しが終わる

```gherkin
Given CLI と GUI のエラー返却経路の一覧が未整理である
When 調査担当者が上記 Background の 4 箇所を含む全ての error boundary を洗い出す
Then 裁定が記録される
```

裁定記録の内容: 対象箇所の一覧表 (file:line 付き) と、各箇所が `propagate / log-and-continue / user-notify` のどれに属するかの分類。

### シナリオ 2: 日本語化と二重基準の方針が決まる

```gherkin
Given format_gui_error の other 素通しと overlap 二重基準の方針が未定である
When 調査担当者が完成させる案と現状追認案の工数・影響を比較する
Then 裁定が記録される
```

裁定記録の内容: 日本語化の完成か現状追認かの選択、 `geometry.rs` と `splitter.rs` のどちらを正とするかの選択、および選択理由。

## 受け入れ基準

1. error boundary の一覧表が `file:line` 付きで記録されていること。
2. `preserve_file_metadata` の `let _` 黙殺を許容するか、呼び出し元への `Result` 伝播に変えるかの裁定が記録されていること。
3. `app.emit` の失敗黙殺 (3 箇所) について、リトライ・ログ・無視のいずれかを選ぶ裁定が記録されていること。
4. `format_gui_error` について、日本語化の完成か現状追認かの裁定が記録されていること。
5. `overlap` の二重基準 (`geometry.rs` の `clamp` と `splitter.rs` の `validate`) について、どちらを正とするかの裁定が記録されていること。
6. 裁定に基づく後続タスク案が列挙され、C1-C3 との順序関係が明記されていること。

## 調査手順

1. `format_gui_error` (`gui/src-tauri/src/main.rs:79-97`) の分岐を列挙する。各 `enum` 変種と `other` の到達条件を整理し、日本語化の漏れ一覧を作る。`grep` のみで行い、コード変更はしない。
2. `preserve_file_metadata` (`src/metadata.rs:107-125`) の `let _` 箇所を特定する。呼び出し元が `Result` を受け取れる形かを読み取りだけで確認し、変更案を 2 案 (現状追認 / 伝播) 比較する。
3. `app.emit` (`gui/src-tauri/src/main.rs:366,403,437`) の前後文脈を読む。進捗通知失敗時に利用者影響があるか整理し、対応案 (無視 / log / retry) を比較する。
4. `overlap` の二重基準 (`src/geometry.rs:68`, `src/splitter.rs:75`) の境界値を整理する。`0.499` と `0.5` の差異が利用者に見える条件を特定し、どちらを正とするか決める材料を記録する。
5. 上記 1-4 の結果を本ファイルの裁定記録としてまとめ、後続の実装 PBI 案を列挙する。実装・検証・git 操作は行わない。

## DoD

- 本ファイルに裁定記録 (一覧表 + 4 項目の選択 + 理由) が記載されていること。
- 推測で書かれた記述がなく、全ての事実主張に `file:line` が付いていること。
- 後続タスク案に見積もりの目安と C1-C3 との順序が書かれていること。
- 実装コードの変更、テストの実行、`git` 操作を一切行っていないこと。
