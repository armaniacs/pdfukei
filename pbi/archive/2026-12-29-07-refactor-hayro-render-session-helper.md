# PBI: hayro レンダリングセッション定形の薄いヘルパ集約

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
保守担当として、hayro の描画設定（`InterpreterSettings` / `RenderSettings` / `PixmapSettings` の既定値）を 1 箇所だけ編集して全レンダリング経路へ反映したい、なぜなら 現在はレンダリングセッションの定形が 5〜6 モジュールにコピーされており、決定論的描画のための非既定フラグ導入や新 `PixmapSettings` フィールド対応などの横断変更のたびに全コピー箇所の同期編集を強要され、同期漏れが出力不整合のバグになるから

## 優先度
- 台帳: PBI 07（RICE 1.5: R3 I1 C1.0 E2 / 出所: DRY レビュー テーマ2）
- 依存関係: なし（先行 PBI なし）。ただし **PBI 08・09 が本 PBI に依存する**（preview/render.rs 等のレンダリング 3 ファイルを共有するため、チェーン B「07 → 08 → 09」としてこの順で直列実施）。バッチ B2
- 分類: refactor（byte-identical）

## 背景（レビュー確定事項・2026-12-29 実測）

「`Pdf::new(Arc::new(bytes))` + `pdf.pages()` + `RenderCache::new()` + `InterpreterSettings::default()` + `RenderSettings::default()` + `PixmapSettings { x_scale, y_scale, ..Default::default() }` + 5 引数 `render()` + `pages.get(idx).ok_or(PageOutOfRange { page: idx + 1, .. })`」というセッション定形が 5〜6 モジュールで反復されている。`..Default::default()` が 6 箇所で「既定値で良い」という判断を複製しており、hayro の描画設定に横断変更が必要になった場合（決定論的描画のための非既定フラグ・新 PixmapSettings フィールド等）に全コピー箇所の同期編集を要求するのが構造的な弱点。

- パース定形 `Pdf::new(Arc::new(..)).map_err(..)` — `src/ocr/render.rs:75`、`src/clean/compose.rs:437`、`src/clean/dewarp/mod.rs:252`、`src/clean/enhance/apply.rs:254`、`src/preview/render.rs:735`（エラー文言は文脈別で意図的に異なる）
- セッション trio + PixmapSettings + render 呼び出し — `src/ocr/render.rs:89-92,109-119`、`src/preview/render.rs:739-742,758-768`、`src/clean/compose.rs:443-445,474-484`、`src/clean/dewarp/mod.rs:258-260,273-283`、`src/clean/enhance/apply.rs:111-119,137-147`（session struct）、`src/detector/analyze.rs:204-213,288-298`（`VisualRenderContext` のスケール変調 variant）、`src/clean/orientation.rs:137`（`Option<RenderCache>` variant）
- ページ取得のエラー写像（1-based `PageOutOfRange`）— `src/ocr/render.rs:97-100`、`src/preview/render.rs:746-751`、`src/clean/compose.rs:450-453`、`src/clean/dewarp/mod.rs:267-270`、`src/clean/enhance/apply.rs:130-136`
- スケール算出（DPI 指定 / 目標幅指定 / 解析上限）は呼び出し文脈ごとの意図的な差異であり、共通化対象ではない

## ビジネス価値
- hayro アップグレード時や描画設定の横断変更（決定論的描画のための非既定フラグ等）が 1 箇所の編集で完結し、5〜6 モジュールの同期編集漏れによる出力不整合リスクが消える（測定方法: ヘルパ内の既定値変更が全経路へ反映されることをヘルパの単体テストで検証 / 全経路のレンダリング出力が byte-identical であることを既存 golden・E2E で検証）

## BDD受け入れシナリオ

```gherkin
Scenario: ヘルパ集約後も全レンダリング出力は byte-identical である
  Given OCR・compose・dewarp・enhance・preview の各レンダリング経路が既存の入力 PDF を処理している
  When セッション定形（パース・trio・PixmapSettings・render 呼び出し・ページ取得）を薄いヘルパへ移動する
  Then 出力 PDF・プレビュー PNG・OCR 経路の中間出力は 1 バイトも変わらない
  And 既存の golden・E2E テストは無変更でパスする

Scenario: parse_pdf_for_render は context 文字列で既存 5 箇所のエラー文言を再現する
  Given 不正な PDF バイト列が各レンダリング経路に与えられる
  When parse_pdf_for_render(bytes, context) が失敗する
  Then エラー文言は移動前の各経路の文言と 1 文字も異ならない（context 文字列で文脈別文言を再現）
  And PdfukeiError のバリアントも移動前と同一である

Scenario: page_at の 1-based PageOutOfRange 写像が 1 箇所化されても同一である
  Given pages と範囲外の idx が与えられる
  When page_at(pages, idx) が失敗する
  Then PageOutOfRange { page: idx + 1, total: pages.len() } が移動前と同一の形で返る
  And CLI・GUI の既存エラー文言テストは無変更でパスする
```

## 受け入れ基準
- [x] `parse_pdf_for_render` / `render_page_scaled` / `page_at` の 3 ヘルパが 1 モジュールに新設され、パース定形・セッション trio + PixmapSettings + render 呼び出し・ページ取得エラー写像がそれぞれ 1 箇所化される → 新規 `src/render_session.rs` に 3 ヘルパを新設し、パース定形・セッション trio + PixmapSettings + render 呼び出し・1-based PageOutOfRange 写像をそれぞれ 1 箇所化（実装記録参照）
- [x] 移動は「同一引数・同一既定値・同一バリアントの移動のみ」であり、`..Default::default()` の複製が解消される（既定値の決定がヘルパ内 1 箇所になる） → 同一引数・同一既定値・同一バリアントの移動のみ。`..Default::default()` の複製 6 箇所 → ヘルパ内 1 箇所化
- [x] 既存 5 箇所のパースエラー文言が context 文字列で再現され、全エラー文言が byte-identical である → `parse_pdf_for_render(bytes, context)` が既存 5 箇所の文言を context 文字列で再現（例: `"split PDF with hayro for OCR"` → `format!("Failed to parse {context}: {e:?}")`）。5 context 分の文言が直接 `Pdf::new` + テンプレートと byte 一致する契約テストで pin
- [x] `RenderCache` の再利用（ループで cache を回す現設計）は引数で維持され、ヘルパ内部でキャッシュを作り直さない → `render_page_scaled(page, cache, scale)` が RenderCache を引数で受け取り再利用を維持・既定 `InterpreterSettings`/`RenderSettings` と PixmapSettings はヘルパ内部に吸収
- [x] `src/detector/analyze.rs` の `VisualRenderContext`（スケール変調 variant）と `src/clean/orientation.rs` の `Option<RenderCache>`（variant）は無理に適合させず、採用の判断と理由を記録する（原則: コア helper のみ採用） → variant 2 箇所は不採用（記録済み）: analyze.rs はスケール変調・orientation.rs は条件付きキャッシュ生成のため無理に適合させずコア helper のみ採用（実装記録参照）
- [x] ヘルパの居場所（例: rendering 共通の小モジュール。新規 `src/render_session.rs` または既存 util の近傍）を選定し、選定理由を記録する → 新規 `src/render_session.rs`（中立トップレベル・ocr/clean/preview のいずれも他を所有しない）を選定・選定理由はモジュール doc に記録（実装記録参照）
- [x] 出力 PDF・プレビュー PNG・CLI/JSON 契約・エラー文言・ログ文言が byte-identical であることを pin テストで検証する → 新規 parity ピン 3 件（パース文言 byte 一致・`PageOutOfRange { page: 2, total: 1 }`・`render_page_scaled` が移動前インライン記法と同一入力で byte-identical な Pixmap）＋移行後の既存ピンテスト無変更でパス: ocr 105 / clean 188 / preview 28（PageOutOfRange ピンを含む）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（fmt/clippy `-D warnings`/JS 335・shell・JSON 検査込み）・EXIT=0（2026-12-29・feat/holistic-improvement-2026-12-29）

## テスト戦略
- **parity/golden 先行 pin 方針**: 実装前に「現行のレンダリング出力・エラー文言」を pin する。具体的には (1) 5 箇所のパース失敗文言と `PageOutOfRange` 写像の pin（単体/統合。既存テストの pin 範囲を棚卸しし、pin が薄い箇所のみ追加）、(2) 出力 PDF・プレビュー PNG・OCR 経路の既存 golden/E2E が byte-identical の正の検証として機能することを確認してから移動する（Red → 移動 → Green）
- 単体: ヘルパ 3 関数それぞれの契約テスト（正常系・パース失敗の文言再現・`PageOutOfRange`）。context 文字列 → 期待文言の対応表をテスト内に置き、5 経路分を網羅する
- 統合/guard: 既存の E2E・golden（出力 PDF・プレビュー PNG・OCR）が無変更でパスすることで byte-identical を検証する。既存テストの削減・緩和は禁止
- 検証コマンド: `RUSTC_WRAPPER="" make ci`

## 実装アプローチ（レビュー改善案・byte-identical 規律）
1 モジュールに薄いヘルパを新設する（居場所は実装時に決定。例: 描画経路の共通 place として新規 `src/render_session.rs`、または既存 util の近傍。`src/clean/enhance/raster.rs` はラスタ変換の家であって描画セッションではない点に注意）:

- `pub(crate) fn parse_pdf_for_render(bytes: Arc<Vec<u8>>, context: &str) -> Result<Pdf>` — 既存 5 箇所のエラー文言を context 文字列で再現し byte-identical を維持
- `pub(crate) fn render_page_scaled(page, cache: &RenderCache, scale: f32) -> Pixmap` — 既定 `InterpreterSettings` / `RenderSettings` の構築と `PixmapSettings { x_scale, y_scale, ..Default::default() }` を内部に吸収。キャッシュ再利用は引数で維持
- `pub(crate) fn page_at(pages, idx) -> Result<Page>` — 1-based `PageOutOfRange` 写像を 1 箇所化

すべて同一引数・同一既定値・同一バリアントの移動のみ。`analyze.rs` の `VisualRenderContext` と `orientation.rs` の `Option<RenderCache>` は variant なので無理に適合させず、コア helper のみ採用する。

## 見積もり
- 2 SP（同一引数・同一既定値の移動のみで、設計判断はヘルパの居場所と variant の適合判断に限定。DRY レビューの難易度評価「低」に基づく）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（byte-identical）= `render_page_scaled` の parity ピン（移動前インライン記法と同一入力・同一 Pixmap）＋既存ピンテスト無変更でパス（ocr 105 / clean 188 / preview 28）。シナリオ 2（パース文言再現）= 5 context 分の文言 byte 一致契約テスト。シナリオ 3（page_at 写像）= `PageOutOfRange { page: 2, total: 1 }` 契約テスト
- [x] 受け入れ基準をすべて満たす（上記 evidence 参照・ヘルパ居場所と variant 不採用の判断はモジュール doc と実装記録に記録）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 575 → 578（新規 3 件のみ・削除・緩和なし）。移行後の既存ピンテスト無変更でパス: ocr 105 / clean 188 / preview 28（PageOutOfRange ピンを含む）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（ラウンド開始時 969 → +32・fmt/clippy `-D warnings`/JS 335・shell・JSON 検査込み）・EXIT=0。`make e2e-app` も GUI E2E passed・EXIT=0（2026-12-29・feat/holistic-improvement-2026-12-29）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・内部 refactor でユーザー向け変更がなければ判断を記録） → byte-identical の内部 refactor でユーザー向け変更なし（README・CHANGELOG 更新不要と判断・実装記録参照）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- 実装: 新規 `src/render_session.rs` に 3 ヘルパを新設（コミット `2199ed4`・ブランチ feat/holistic-improvement-2026-12-29）
  - `parse_pdf_for_render(bytes, context)`: 既存 5 箇所のエラー文言を context 文字列で再現（例: `"split PDF with hayro for OCR"` → `format!("Failed to parse {context}: {e:?}")`）
  - `render_page_scaled(page, cache, scale)`: 既定 `InterpreterSettings`/`RenderSettings` と PixmapSettings を内部に吸収・RenderCache 再利用は引数で維持
  - `page_at(pages, idx)`: 1-based PageOutOfRange 写像を 1 箇所化
- 採用した呼び出し元（コア 5 経路）: `src/ocr/render.rs`・`src/clean/compose.rs`（`analyze_rendered_page` から不要になった interpreter/render_settings 引数を削除）・`src/clean/dewarp/mod.rs`・`src/clean/enhance/apply.rs`（Layer2PageSession から interpreter/render_settings フィールドを削除・cache は維持）・`src/preview/render.rs`（1-based page_number → `page_at(pages, page_number - 1)`・エラー写像 `page: page_number` と同一）
- byte-identical: 同一引数・同一既定値・同一バリアントの移動のみ。`..Default::default()` の複製 6 箇所 → ヘルパ内 1 箇所化
- ヘルパの居場所: 中立トップレベル `src/render_session.rs`（ocr/clean/preview のいずれも他を所有しない）・選定理由はモジュール doc に記録
- variant は不採用（記録済み）: `src/detector/analyze.rs` の VisualRenderContext（スケール変調）・`src/clean/orientation.rs` の Option<RenderCache>（条件付きキャッシュ生成）— 無理に適合させずコア helper のみ
- テスト: 新規契約テスト 3 件 — (1) 5 context 分のパース失敗文言が直接 `Pdf::new` + テンプレートと byte 一致 (2) `page_at` → `PageOutOfRange { page: 2, total: 1 }` (3) `render_page_scaled` が移動前のインライン記法（既定 trio 明示 + PixmapSettings）と同一入力で byte-identical な Pixmap を返す parity ピン。移行後の既存ピンテスト無変更でパス: ocr 105 / clean 188 / preview 28（PageOutOfRange ピンを含む）。テスト件数 575 → 578（新規 3 件のみ・削減緩和なし）
- baseline 補足: 作業開始時に並行エージェントの WIP により baseline 実行不可だったため「移動前 targeted テストの Green baseline 記録」はなし — 代替としてヘルパ parity テスト（移動前コードと同一入力・同一 Pixmap の直接比較）+ 既存 golden 無変更パスで byte-identical を担保
- ドキュメント: byte-identical の内部 refactor でユーザー向け変更なし（README・CHANGELOG 更新不要）
- 検証: `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（fmt/clippy `-D warnings`/JS 335・shell・JSON 検査込み）・EXIT=0・`make e2e-app` GUI E2E passed・EXIT=0（2026-12-29）
