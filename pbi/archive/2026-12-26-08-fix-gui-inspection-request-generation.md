# PBI: GUI 検査リクエストに世代管理と in-flight 共有を導入する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 3・inspection_controller 7 passed、Node 全体 188 passed）

## ユーザーストーリー
GUI 利用者として、オプション変更やファイル切替を素早く行っても、古い検査結果が新しい表示を上書きしたり同じ PDF の検査が二重実行されたりしてほしくない、なぜなら現在は応答順によってページ数・分割結果・プレビューが食い違い得るから

## 優先度
- 順位: 3 / 10。RICE 6.80（Reach=8 / Impact=2 / Confidence=0.85 / Effort=2.0）
- 依存: なし（後続 11 の `app.js` 変更の前に実施）
- 対象: `gui/dist/app.js`、`gui/tests/*.test.mjs`

## 背景（レビュー実測）
- `inspectItem`（`gui/dist/app.js:882-913`）は `await invoke("inspect_pdf_file", ...)` の結果を要求 ID / オプション / 世代の確認なしに `item.inspection = res` へ代入する。
- `scheduleReinspect`（`:1851-1866`）は全 queue の `q.inspection = null` で消してから選択項目だけ再検査する。飛行中の旧リクエストが後から返ると古い inspection が復活し、非選択項目は inspection が `null` のまま status だけ `ready`/`done` に残る。
- `selectFile`（`:863-880`）は `if (!item.inspection) await inspectItem(item)` で in-flight を共有しないため、連続選択で同じファイルの `inspect_pdf_file` が重複発火し `item.inspection` を奪い合う。`removeFile`（`:825`）は `selectFile` を await/catch していない。
- 関連する検査トリガーは 220ms デバウンス（`:1854`）で、遅い PDF では複数世代が交錯する。

## BDD シナリオ
1. Given ファイル A の検査が in-flight、When 同じ A を再度選択する、Then 新しい `inspect_pdf_file` を発火せず既存の in-flight 結果を共有する。
2. Given ファイル A の検査が遅延して返る、When その間にオプション変更で再検査（世代更新）が走る、Then 古い応答は破棄され、最新世代の inspection だけが表示・プレビューに使われる。
3. Given 複数ファイルが queue にありオプションを変更する、When デバウンス再検査が実行される、Then 非選択項目が「inspection なし・status だけ ready/done」の不整合状態にならず、選択項目の検査結果が正しく更新される。

## 受け入れ基準
- [x] ファイル項目ごとに検査要求の世代/ID と in-flight Promise を管理し、古い応答を適用しない
- [x] `selectFile` 経由の重複 `inspect_pdf_file` 呼び出しを 1 回にまとめる（in-flight 共有）
- [x] `scheduleReinspect` は全項目の inspection を無条件に null 化せず、状態整合を保つ（必要なら全項目を再検査対象にするか、無効化状態を明示する）
- [x] `removeFile` など未 await の非同期呼び出しに拒否ハンドリングを設け、unhandled rejection を出さない
- [x] `gui/tests` に偽 invoke と可変タイマーで上記シナリオのテストを追加し、既存の GUI テストが全緑
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- `gui/tests/*.test.mjs` に `inspectItem` / `selectFile` / `scheduleReinspect` を検証するテストを追加（遅延解決の fake invoke、deferred Promise、競合順序）
- 既存の `queue.test.mjs` 等の回帰

## 実装アプローチ
- `state` または項目ごとに `inspectSeq` / `inspectInFlight` を持たせ、`inspectItem` は最新世代のみを反映
- DOM 依存のない検査スケジューラ関数へ抽出できる部分は純粋関数/モジュールにして Node テスト可能にする
- ファイル境界を広げず `app.js` 内の最小差分を優先（11 と同ファイルのため順序は 08 → 11）

## 見積もり
- SP: 2
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
