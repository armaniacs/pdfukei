# PBI (Refactor): GUI プレビュー実行をモジュール化し直接テスト可能にする

## ユーザーストーリー
pdfukei の GUI メンテナとして、Before/After プレビューの取得・キャッシュ・高解像度差し替え・古い応答破棄を、Tauri コマンドの薄いラッパーと import 可能なフロントエンドモジュールへ分けたい、なぜなら現在は 4,234 行の `gui/src-tauri/src/main.rs` と 3,416 行の `gui/dist/app.js` にプレビュー処理が埋め込まれ、Node テストがソース文字列の正規表現検査に依存していて、内部の整理で壊れやすく実際の配線不良も見逃しやすいから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 5 番目（PBI-01 後、GUI バックエンドのモジュール分割土台）
- RICE スコア: 1.95（Reach=6 / Impact=2.0 / Confidence=0.65 / Effort=4.0）
- 根拠: プレビューは Before/After の分岐、複数ページカード、高解像度、キャッシュ、競合制御が同じ巨大モジュールに集中している。ワークフロー単位で切り出せば、レンダリングやキャッシュの回帰を直接テストできる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- プレビューのキャッシュキー・古い応答破棄・高解像度差し替え・エラーフォールバックを、DOM や Tauri ランタイムなしで直接テストできる
- `main.rs` と `app.js` のプレビュー関連コードが責務ごとに分かれ、変更時の衝突・見落としが減る
- 既存の GUI の見た目・操作・HTML/CSS の ID 契約・ゼロビルド制約を維持したまま、ソース文字列依存のテストを挙動テストへ置き換えられる
- 測定方法: 抽出したプレビューサービスの単体/統合テスト、フロントエンドモジュールの Node 直接テスト、既存の GUI 契約テストと `make e2e-app`、`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: Before / After プレビューの既存挙動が抽出後も維持される
  Given 分割対象の合成 PDF を選択し、Before と After の2モードがある
  When  Before 表示、After の2ページカード表示、出力ページ切替、ズーム高解像度差し替え、設定変更による再取得を行う
  Then  表示画像・ページ寸法・カード選択・キャッシュ再利用・古い応答の破棄・エラーログへのフォールバックは既存どおり動作する

Scenario: プレビューの純粋ロジックと制御を直接テストできる
  Given 抽出したプレビュー制御モジュールに、モックの invoke と状態・DOM アダプタを渡す
  When  Before/After の取得競合、高解像度応答の順序逆転、キャッシュヒット、ページ切替・モード切替を行う
  Then  UI を起動せずに、最後の要求だけが反映され、キャッシュと表示状態が期待どおりになることをテストできる

Scenario: Tauri コマンドの外部契約とエラー表示が変わらない
  Given render_page_preview / render_cleaned_page_preview / render_cleaned_pages_preview、投機キャッシュ連携の既存リクエストがある
  When  抽出後の薄いコマンドラッパーを呼ぶ
  Then  レスポンスの camelCase フィールド・ページ番号エラー・日本語エラーメッセージ・spawn_blocking の挙動は既存どおりである
```

## 受け入れ基準
- [ ] **Tauri バックエンドのプレビュー分離**:
  - `gui/src-tauri/src/preview.rs`（新規）へプレビュー関連の DTO・レスポンス生成・`render_cleaned_pages_preview_impl`・投機キャッシュ参照・エラー変換を移す
  - `main.rs` のプレビューコマンドは引数を受け取りサービスを呼ぶ薄いラッパーにし、`generate_handler!` の登録名・シグネチャ・外部 JSON 契約を変えない
  - `AppHandle` に依存しないプレビュー処理は `Option<&AppHandle>` やコールバック注入等で Tauri ランタイムなしにテストできる形にする
  - 既存の `PreviewResponse` / `PreviewResponse` 相当 DTO の camelCase キー、`pageWidthPt` / `pageHeightPt`、`spawn_blocking`、投機キャッシュ再利用、0 ページ・範囲外エラーを維持する
- [ ] **フロントエンドのプレビュー制御分離**:
  - `gui/dist/app.js` からプレビューの Before/After 取得、キャッシュキー、高解像度デバウンス、リクエスト世代管理、表示状態更新を import 可能な ES Module（例: `gui/dist/preview_controller.js`）へ抽出する
  - 抽出モジュールは `invoke`・状態・DOM 更新コールバックを注入または引数で受け取り、Node から直接 import してテストできる
  - `app.js` は初期化・イベント配線・他機能（バッチ・OCR/AI 等）との接続に専念し、プレビューの分岐・キャッシュ実装を重複して持たない
  - HTML の既存 ID、CSS クラス、`preview_view.js` の純粋計算、Before/After の操作感、ゼロビルド（バンドラ・`package.json` なし）を維持する
- [ ] **テストの置き換え**:
  - プレビュー配線をソース文字列の正規表現だけで検証しているテスト（`gui/tests/preview_zoom_dom.test.mjs`、`gui/tests/after_spread_preview.test.mjs` のプレビュー部分など）を、抽出モジュールを直接 import する挙動テストへ移行する
  - 高解像度応答の逆順到着、ページ・モード切替中の古い応答破棄、キャッシュヒット、通信失敗時のフォールバックをモック `invoke` でテストする
  - Rust 側のプレビューサービスは Tauri ランタイムなしの単体/統合テストで、キャッシュヒット・未命中・0 ページ・範囲外・エラー変換を検証する
- [ ] **品質ゲート**:
  - `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である
  - 既存の GUI 契約テストのうち、HTML/CSS の構造・ID・ARIA を固定するテストは引き続きパスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で `.app` バンドルのビルド・起動整合を確認する
- 合成 PDF を使った既存の GUI バックエンド統合テストで、Before/After プレビュー・2ページカード・高解像度差し替え・出力ページ選択の外部挙動を確認する

### 統合テスト
- Rust のプレビューサービスに対し、投機キャッシュがある場合/ない場合、Before/After、0 ページ、範囲外、描画失敗、エラー日本語化を Tauri ランタイムなしで検証する
- Node のプレビューコントローラに対し、モック `invoke` で Before/After 取得、キャッシュ、180ms デバウンス、高解像度応答の逆順、古い要求の破棄、失敗時ログ・フォールバックを検証する

### 単体テスト
- プレビューキャッシュキー生成、解像度バケット選択、モード/ページ/パス照合、状態遷移を純粋関数またはコントローラの依存注入で検証する
- 既存の `preview_view.js` / `split_controls.js` の純粋関数テストを維持し、必要なら新規コントローラのテストを追加する
- コマンド登録名・既存 DTO のシリアライズ契約を Rust テストで固定する

## 実装アプローチ
- **Outside-In**: まず抽出モジュールを直接テストする新しい Node/Rust テストを追加し、現状のソース文字列依存テストが検出できないケースで Red を確認する
- **Red-Green-Refactor**: Tauri バックエンドのプレビューサービスを先に切り出して Rust テストをグリーンにし、次にフロントのプレビュー制御を 1 モジュールへ抽出して Node テストをグリーンにする
- **リファクタリング**: 抽出後に `app.js` からプレビュー実装の重複を削除し、ソース文字列依存テストを挙動テストへ置き換える。DOM/CSS の契約テストは残す

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-01 推奨（ページ判定・redaction 判定の共通化後）、PBI-05 は PBI-06 の `main.rs` 分割の土台になるため先行推奨
- テスタビリティ: フロントは `invoke`・`setTimeout`・状態ストア・描画コールバックを注入可能にし、実 DOM とブラウザに依存しないテストを書く
- 非機能要件: `I4` ゼロビルド GUI を維持する（ES Modules とブラウザ標準 API のみ）。Tauri の外部コマンド名・IPC シグネチャは変更しない
- 互換性: `#preview-mode-group`、`#preview-canvas-wrap`、`#after-spread-wrap`、ズームバー、出力ページセレクタ等の既存 DOM id と CSS クラスを変えない

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# プレビュー関連の巨大ファイル・関数・テストを確認
wc -l gui/src-tauri/src/main.rs gui/dist/app.js
grep -n "fn render_cleaned_pages_preview_impl\|async fn render_cleaned_page_preview\|async fn render_cleaned_pages_preview\|async fn render_page_preview\|fn preview_response_from_rendered" gui/src-tauri/src/main.rs
grep -n "function loadCurrentPagePreview\|function schedulePreviewHighRes\|function showPreviewResponse\|function showAfterSpreadResponse\|function wireEvents" gui/dist/app.js
grep -RIn "readFileSync.*app.js\|readFileSync.*main.rs" gui/tests/
```
確認済みの現状:
- `gui/src-tauri/src/main.rs` は 4,234 行で、プレビュー DTO・コマンド・サービス実装・テストが同居している
- `gui/dist/app.js` は 3,416 行で、プレビュー取得/キャッシュ/高解像度/競合制御が `loadCurrentPagePreview`（1821 行〜）と `schedulePreviewHighRes`（1729 行〜）に同居している
- `gui/tests/preview_zoom_dom.test.mjs` と `gui/tests/after_spread_preview.test.mjs` は `readFileSync` で `app.js`/`main.rs` を読み、正規表現・文字列包含で配線を検査している（純粋関数の一部は別テストあり）
- `render_cleaned_pages_preview_impl` は既に Tauri State の `SpeculativeManager` を受け取る関数へ分離されているが、コマンド・DTO・テストは `main.rs` に残っている

未実装の確認: プレビュー専用のバックエンドモジュールと、DOM 非依存の import 可能なプレビューコントローラは存在しない。既存の外部契約と GUI E2E を正本としてリファクタする。

### 実装手順
1. 既存のプレビュー関連 Rust テストと Node 契約テストの期待値を確認し、新しいサービス/コントローラを直接テストするテストを先に追加する（Red）
2. `preview.rs` を作成し、DTO・レスポンス生成・キャッシュ参照・`render_cleaned_pages_preview_impl` を移動して Rust テストをグリーンにする。`main.rs` は薄いコマンドラッパーだけにする
3. `preview_controller.js`（仮称）へ Before/After の取得、キャッシュキー、高解像度デバウンス、古い応答破棄、表示状態更新を抽出する
4. `app.js` をコントローラの初期化とイベント配線へ置き換え、既存 DOM 構造・CSS を維持したまま Node の挙動テストをグリーンにする
5. ソース文字列の正規表現テストを挙動テストへ移行し、残すべき DOM/CSS 契約テストだけを残す
6. `make ci` と `make e2e-app` を実行する

### 落とし穴
- **グローバル状態の移し漏れ**: `previewRequestSeq`、`previewHighResTimer`、`previewCache`、`previewBaseKey` 等のライフサイクルを抽出先でも一貫して管理し、destroy/clear 時にタイマーとリクエスト世代を正しく破棄する
- **IPC 契約を変えない**: コマンド名、引数キー、`PreviewResponse` の camelCase フィールド、`pageWidthPt`/`pageHeightPt`、エラー文字列を変えない
- **既存テストの意味を落とさない**: HTML の ID/ARIA/CSS 契約テストは残す。ソース文字列テストは挙動テストへ置き換えるが、テスト対象の振る舞いを減らさない
- **ゼロビルド制約**: バンドラ・依存パッケージを入れず、ES Modules のまま分割する
- **投機キャッシュ**: `render_cleaned_pages_preview_impl` のキャッシュ参照・途中合流・エラー時の扱いを変えない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] Tauri のプレビュー処理が `main.rs` から分離され、ランタイムなしでテストできる
- [x] フロントのプレビュー制御が import 可能なモジュールに抽出され、古い応答破棄・高解像度・キャッシュの挙動テストがパスする
- [x] ソース文字列依存のプレビュー配線テストが必要最小限の DOM/CSS 契約テストへ整理されている
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である（698 tests passed / JS 148 tests / GUI E2E passed）

## 実装結果（2026-12-21）
- `gui/src-tauri/src/preview.rs` を新設し、`PreviewResponse`・`preview_response_from_rendered`・`render_page_preview_impl`・`render_cleaned_pages_preview_impl`・`render_cleaned_page_preview_impl` を移動した。Tauri コマンドは `main.rs` の薄い `spawn_blocking` ラッパーだけにし、コマンド名・引数・DTO の camelCase・投機キャッシュ参照・エラー文言を維持した。
- `gui/dist/preview_controller.js` を新設し、Before/After の取得・キャッシュキー（ページ別クリーン署名含む）・リクエスト世代管理・180ms 高解像度デバウンス・キャッシュ再利用・失敗時フォールバックを DOM 非依存のコントローラへ抽出した。`app.js` はコントローラ初期化と DOM 描画コールバック（`showPreviewResponse` / `showAfterSpreadResponse` / 高解像度適用）へ委譲する。
- `gui/tests/preview_controller.test.mjs` に 9 件の挙動テスト（キャッシュヒット/ミス、古い応答破棄、After のページ別キャッシュ・部分ミス、キャッシュキー、180ms デバウンスと高解像度キャッシュ、取得失敗）を追加し、`preview_zoom_dom` / `after_spread_preview` / `speculative` のソース文字列検査を抽出先モジュール参照へ更新した。
- Rust テストに Tauri ランタイムなしの `render_page_preview_impl` / `render_cleaned_page_preview_impl` のページ検証・エラー伝播テストを追加した。
