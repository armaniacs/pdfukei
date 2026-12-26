# PBI: 超解像モデルの明示取得と進捗付き自動取得の境界

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド C2・`RUSTC_WRAPPER="" make ci` 751 tests green・`make e2e-app` green）

## ユーザーストーリー
GUI で超解像プレビューを使う利用者として、初回取得が始まったときに進捗と日本語の状態を見られ、また事前にモデル取得を明示的に実行・失敗理由を確認したい、なぜならモデル取得中に画面が固まったように見えたり、オフラインや取得失敗の原因が分からないとプレビューが使えない理由を判断できないから

## 優先度
- 順位: 3（01 の依存）。RICE 3.00（Reach=8 / Impact=2 / Confidence=0.75 / Effort=4.0）
- 決定事項: プレビュー初回の未取得モデル自動取得は**維持**し、進捗報告付き取得経路へ変更する（オーナー決定）

## ビジネス価値
- `--super-res` 有効時のプレビュー自動取得（`enhance::run_layer2_pages` の `resolve_cached_backend(..., None)`）に進捗を流し、取得中・オフライン・失敗を日本語でログ/UI に表示する
- 明示的なモデル取得コマンド（Tauri command + GUI ボタン）を追加し、進捗・成功・失敗を表示する
- 進捗コールバックは既存 `ModelProgressFn` / `ModelDownloadProgress` を再利用し、取得済みキャッシュヒットは無通知のまま

## 受け入れ基準
- [x] プレビュー初回取得の挙動を維持しつつ、`apply_layer2_preview_pages` から進捗コールバックを渡せるようにする（未指定時は従来どおり無通知）
- [x] Tauri バックエンドに超解像モデル取得コマンド（例 `provision_super_res_model`）を追加し、`spawn_blocking` で解決を実行、進捗イベントを日本語ラベル付きで送る
- [x] GUI に明示取得ボタンと進捗/状態表示を追加し、成功・失敗・オフラインの日本語メッセージを表示する
- [x] プレビュー取得の長時間処理中に UI がブロックされず、失敗時は既存のプレビューエラーフォールバックへ戻る
- [x] 既存の CLI・JSON・分割出力契約は不変。キャッシュヒット時にダウンロードも進捗通知も起きない
- [x] 単体・統合テスト（Rust / Node 契約）と `RUSTC_WRAPPER="" make ci`、`make e2e-app` が全緑

## テスト戦略
- Rust: 進捗コールバックが `resolve_cached_backend` 経由で呼ばれること、未指定時は従来どおりであること、オフラインエラー文言
- Node: `app.js` の取得ボタン配線・進捗イベントハンドリング・日本語表示、Tauri コマンド登録

## Definition of Done
- [x] 受け入れ基準を満たし、テストが追加されている
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑
- [x] README / CHANGELOG を必要に応じ更新し、`pbi/archive/` へアーカイブ
