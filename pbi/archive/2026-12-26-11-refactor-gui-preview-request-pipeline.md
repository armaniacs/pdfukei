# PBI: GUI プレビュー3モードの取得パイプラインを単一化しキャッシュを有界化する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 6・Node 193 passed）

## ユーザーストーリー
GUI で Before / 比較 / After プレビューを使う利用者として、モード切替やズームを素早く操作しても古い応答が表示を壊さず、長時間の編集でメモリ使用量が際限なく増えないでほしい、なぜなら3モードがそれぞれ別実装で失効判定を欠落させ、オプション変更ごとにプレビューキャッシュが増え続けるから

## 優先度
- 順位: 6 / 10。RICE 3.20（Reach=8 / Impact=2 / Confidence=0.80 / Effort=4.0）
- 依存: 08 の後（`gui/dist/app.js` 共有）
- 対象: `gui/dist/preview_controller.js`、`gui/dist/app.js`（コールバック）、`gui/tests/*.test.mjs`

## 背景（レビュー実測）
- `schedulePreviewHighRes`（`gui/dist/preview_controller.js:98-229`）は After / Compare / Before の3分岐で「キャッシュ参照→invoke→保存→失効確認→コールバック→高解像度スケジュール」を重複実装している。
  - After 高解像度（`:123-158`）は `await` 後に `state.previewBaseKey` を再確認せずキャッシュへ書き、`cb.onHighResAfter` を呼ぶ。
  - Compare（`:172-197`）は `previewBaseKey` と `previewMode` を確認する。
  - Before（`:209-228`）は `await` 後の失効確認自体がない。
- `loadCurrentPagePreview`（`:231-418`）も同様に3モードへ分岐し、Compare（`:359-365`）だけ追加条件付き。Before（`:402-407`）は追加条件なし。キャッシュ書き込み（`:305,358,401`）は失効確認より前。
- `state.previewCache`（`gui/dist/app.js:136-137`）はオプション全体を含むキー（`preview_controller.js:19-44`）で base64 PNG を保持し、件数/容量上限がない。`dewarpEstimates`（`app.js:164-167`）も同様。
- 呼び出し側 `app.js` の `applyHighResPreview` 等（`:1771-1845`）も独自に `previewBaseKey` を確認しており、失効判定の所有箇所が2層に分散している。

## BDD シナリオ
1. Given After 高解像度リクエストが in-flight、When その間にページ/モードが切り替わる、Then 応答が返っても古いプレビューを描画せず、現在のキーのキャッシュだけを壊さない。
2. Given Before 高解像度リクエストが in-flight、When 別モードへ切り替わる、Then 同様に古い応答は破棄される（現状は無確認で描画コールバックまで到達する）。
3. Given オプションを何度も変更してプレビューを多数生成する、When キャッシュ保持量が上限を超える、Then 最も古いエントリから削除され、メモリ使用量は上限内に収まる。現在のキーのプレビューは表示を維持する。

## 受け入れ基準
- [x] 3モードの「invoke→キャッシュ保存→失効判定→描画コールバック→高解像度スケジュール」を単一の共通ヘルパーへ抽出し、失効判定を1つの predicate に統一する（モード分岐から個別ガードを排除）
- [x] await 後の失効判定を欠落させず、古い応答は描画にもキャッシュ汚染にも使わない
- [x] プレビューキャッシュを有界化（エントリ数/合計文字数の上限を明示し、上限超過時に最古削除）。キャッシュ操作 API を controller に集約し、既存の path 単位削除/全消去と整合
- [x] 3モードの表示・キャッシュヒット・高解像度差し替え・エラーログの既存挙動は不変（意図する失効バグ修正を除く）
- [x] `gui/tests` に失効応答・キャッシュ上限のテストを追加し、既存プレビューテストが全緑
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- Node テスト: fake invoke + fake timers で各モードの in-flight 中にモード/ページ変更を起こし、古い応答がコールバックされないことを検証
- キャッシュ上限: 小さい上限を注入して古いキーが削除されること、現在キーが残ることを検証
- 既存の `preview_controller.test.mjs`、`preview_compare.test.mjs` 等を回帰

## 実装アプローチ
- `runPreviewRequest({baseKey, cacheKey, fetch, onApply, onHighRes})` のような単一実行ヘルパーを導入し、失効判定は `isPreviewCurrent({requestSeq, baseKey, mode, ...})` に一本化
- キャッシュは `createBoundedPreviewCache({maxEntries, maxBytes})`（DOM 非依存・テスト可能）に置き換え、`state.previewCache` の Map 互換 API を最小限保つ
- `app.js` 側コールバックは純粋な描画更新に寄せ、失効判定の二重化を排除

## 見積もり
- SP: 4
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
