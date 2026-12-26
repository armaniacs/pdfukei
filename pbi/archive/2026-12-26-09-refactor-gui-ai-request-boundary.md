# PBI: GUI の AI リクエスト境界を統一し提案に清書上書きを反映する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 4・cargo test -p pdfukei-gui 67 passed、ai_metadata/ocr_ai_controller 30 passed）

## ユーザーストーリー
GUI で AI メタデータ提案を使う利用者として、単一ファイル提案とバッチ出力で同じ分割・清書条件が使われ、エラーや進捗の表示も操作ごとに不揃いにならないでほしい、なぜなら現在は `suggest_metadata` が清書上書きを受け取らず、提案の内容と実際の出力が食い違い得るから

## 優先度
- 順位: 4 / 10。RICE 3.60（Reach=6 / Impact=2 / Confidence=0.90 / Effort=3.0）
- 依存: なし
- 対象: `gui/src-tauri/src/{main,ai,batch,preview}.rs`、`gui/dist/ai_metadata.js`、関連テスト

## 背景（レビュー実測）
- `GuiAiOptions`（`gui/src-tauri/src/main.rs:424-448`）と `GuiSuggestOptions`（`:1145-1167`）が同じ 9 個の AI フィールドを重複定義している。
- OpenAI リクエスト生成が `batch.rs:652-672` と `ai.rs:191-211` で重複し、`parse_gui_ai_provider` も `main.rs:797-798`・`batch.rs:314-315`・`ai.rs:183` から繰り返し呼ばれる。
- `suggest_metadata`（`main.rs:1171-1177`）は `clean_overrides` を受け取らず、`ai.rs:114` が `resolve_gui_split_options(..., None, ...)` を渡す。inspect / preview / batch は `cleanOverrides` を適用しており、フロントの `buildSuggestParams`（`gui/dist/ai_metadata.js:328-352`）も送っていない。
- エラー変換がコマンド間で不統一: `inspect_pdf_file`（`main.rs:724`）と `preview.rs:85` は `format!("{e:#}")`、batch/preview-cleaned（`batch.rs:471` 等）は `format!("{:#}", format_gui_error(e))`。
- 超解像モデル進捗クロージャと `max_width.unwrap_or(960.0)` 相当が `main.rs:753, 914-931, 950-967, 984-999` に複製。

## BDD シナリオ
1. Given GUI で清書オプション/ページ別清書上書きを設定したファイル、When 「AI提案を確認」を実行する、Then `suggest_metadata` は inspect/preview と同じ `cleanOverrides` を受け取り、提案は実際の出力分割に一致する。
2. Given 不正な AI 設定（例: 不正な provider や URL）で単一提案またはバッチを実行する、When エラーが返る、Then どちらのコマンドも同じ日本語エラー変換（`format_gui_error` 経路）を通る。
3. Given 超解像モデル進捗イベント、When preview / cleaned preview / comparison / inspect のいずれかを実行する、Then どの経路でも同じイベント形状・進捗生成関数で送出される。

## 受け入れ基準
- [x] AI 設定フィールドを単一の共有構造体（`#[serde(flatten)]` 等で既存 JSON 契約を維持）に集約し、`GuiAiOptions` / `GuiSuggestOptions` の重複定義を解消する
- [x] OpenAI 互換リクエスト生成を単一ヘルパーに集約し、単一/バッチが同じ入力から同じ `SuggestionRequest` を作る
- [x] `suggest_metadata` が `cleanOverrides` を受け取り、`resolve_gui_split_options` に渡す。フロント `ai_metadata.js` が inspect/preview と同じ payload を送る
- [x] GUI コマンド境界のエラー変換を統一し、既存の日本語エラー文言は保つ（`inspect_pdf_file` / preview の raw 表示が直ることをテストで固定）
- [x] 超解像モデル進捗クロージャの複製を単一の生成関数へ寄せ、イベント契約のテストで固定
- [x] 既存の GUI JS/Rust テストが全緑で、`RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- Rust 単体/統合テスト: `suggest_metadata_impl` が `cleanOverrides` を反映した分割結果を使うこと、エラー文言の統一、共有設定構造体の JSON デシリアライズ互換
- Node テスト: `ai_metadata.js` の `buildSuggestParams` が `cleanOverrides` を含むこと
- 既存の `gui/tests/ai_metadata.test.mjs` と GUI バックエンドテストを回帰

## 実装アプローチ
- まず現行 JSON 契約とエラー文言をテストで pin してから、共有構造体・共通リクエストビルダー・共通エラー変換へ寄せる
- `cleanOverrides` 追加は意図的な挙動修正としてテストで明示。既存呼び出し元（旧 payload）でも `Option<GuiCleanFileOverrides>` の default/None で後方互換にする
- progress クロージャは `fn super_res_progress_handler(app: &AppHandle) -> impl Fn(...)` のようにまとめる

## 見積もり
- SP: 3
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
