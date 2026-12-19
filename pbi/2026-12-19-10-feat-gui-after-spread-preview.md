# PBI: GUI After プレビューの 2 面同時表示（Before と同じ空間配置・クリック選択編集・単一パス描画）

## ユーザーストーリー
デスクトップアプリで過去問や書籍の見開き PDF を確認・調整したい利用者として、After プレビューでも Before と同じ空間配置で左右（上下 2 分割なら上下）の 2 面を同時に見比べ、クリックした面に対して版面枠やページ別清書設定を調整したい、なぜならドロップダウンを何度も切り替えずに両面の文字の濃さや写真・図版の仕上がりを一目で確認でき、修正ミスと手間を減らせるから

## 優先度
- 順位: 次期 UX 改善最優先
- RICE スコア: 8.0（Reach=10 / Impact=2 / Confidence=0.9 / Effort=2.25）
- 根拠: 見開き 2 分割ページの After 表示で後半ページが隠れる課題は全 GUI 利用者に直撃し、設計書 [2026-12-19-after-spread-preview-design.md](file:///Users/yaar/Playground/pdfukei/docs/superpowers/specs/2026-12-19-after-spread-preview-design.md) で合意済み（アプローチ A: コア複数ページ単一パス描画 ＋ フロント 2 面カード表示）。

## ビジネス価値
- Before ↔ After を切り替えるだけで見開き 2 面の仕上がり（特に左右の文字濃度差・写真・図版の保護結果）を同時に比較できる
- 編集したい面をプレビュー上で直接クリックでき、ドロップダウン往復が不要になる
- 大容量スキャン PDF でもキャッシュ未命中時の PDF 読み込み・分割・解析を 1 パスで抑え、体感レスポンスと一時メモリを悪化させない
- 測定方法: Rust 単体／統合テスト（単一パス複数ページ描画・要求順保持・投機キャッシュ部分命中）、Node DOM 非依存単体テスト（配置・フィット・キャッシュ分離・DOM 契約）、`make ci`、`make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 左右 2 分割ページが After でも Before と同じ空間配置とバッジで 2 面同時表示される
  Given 左開きまたは右開きで見開き 2 分割と判定された PDF ページを読み込んでいる
  When  プレビュー表示を Before から After に切り替える
  Then  2 つの出力ページが横並びの 2 枚カードとして同時表示され、各カードに Before と同じ空間位置・出力番号のバッジ（「出力 N・左」「出力 N+1・右」／右開き時は左が「出力 N+1・左」・右が「出力 N・右」）が表示される
  And   初期選択は出力順の 1 枚目になり、選択枠で明示される

Scenario: 上下 2 分割ページが After でも縦並びで 2 面同時表示される
  Given 上下 2 分割（上→下 または 下→上）と判定された PDF ページを読み込んでいる
  When  プレビュー表示を Before から After に切り替える
  Then  2 つの出力ページが縦並びの 2 枚カードとして同時表示され、出力順に応じて「出力 N・上」「出力 N+1・下」（下→上時は逆順）のバッジが表示される

Scenario: After で反対側の面をクリックすると再描画を待たずに編集対象が切り替わる
  Given 2 分割ページの After プレビューが表示され、出力順 1 枚目の面が選択されている
  When  もう片方のカードをクリックする
  Then  画像の再取得を待たずに選択枠・版面枠ドラッグハンドル・湾曲メッシュ表示・上部のページ別設定バー（無劣化清書無効化／白地化モード／湾曲補正／リセット）がその面へ切り替わる
  And   そのまま版面枠の辺をドラッグすると、選択中の面の版面枠だけが更新され、上部の「出力ページ」ドロップダウンも双方向同期される

Scenario: 片面出力・単ページ・削除ページおよび拡大／手のひら移動でも表示と操作が破綻しない
  Given 片面出力（左のみ／右のみ／上のみ／下のみ）、単ページ維持、または削除と判定されたページが存在する
  When  After 表示へ切り替えるか、フィット・100% 実寸・拡大・手のひらツールでのドラッグ移動を行う
  Then  片面出力と単ページは残る 1 枚のみ表示され、削除ページは Before 表示へフォールバックする
  And   2 面表示時のフィット倍率は 2 枚＋隙間を収めた実比率で計算され、手のひらツールまたは Space 押下中のドラッグでは誤ってカード選択が切り替わらない

Scenario: 片面の個別設定変更や連続操作でも不要な再計算を起こさず古い応答で巻き戻らない
  Given 2 分割ページの After プレビューが表示されている
  When  片面だけの白地化モードを変更するか、ページや清書スライダを素早く切り替える
  Then  片面変更時は変更のないもう片面の表示キャッシュが再利用され、両面未取得時は PDF の読み込みと分割が 1 回だけ実行される
  And   遅れて返ってきた古いプレビュー応答や高解像度化応答で現在の表示が上書きされない
```

## 受け入れ基準
- [x] **Rust コア単一パス描画**:
  - `src/clean/compose.rs` に `apply_layer1_preview_pages` を追加し、`analyze_pages_150dpi` と `unified_target_size_for_layout` を 1 回だけ実行する（未使用の単一ページヘルパー `apply_layer1_preview_page` / `analyze_single_page_150dpi` は整理して重複除去）
  - `src/clean/enhance.rs` に `apply_layer2_preview_pages` を追加し、既存の `apply_layer2_pages(..., indices, ...)` を呼ぶ（未使用の `apply_layer2_preview_page` は整理して重複除去）
  - `src/preview.rs` に `render_pdf_bytes_to_previews` および公開関数 `render_cleaned_pages_preview_png` / `render_cleaned_pages_preview_png_bytes` を追加し、空配列は空 `Vec`、`0`/範囲外は既存エラー型を返し、逆順（RTL 等）や重複指定でも **要求順** で返す（既存 1 ページ関数は `&[page]` で委譲）
- [x] **Tauri バックエンド**:
  - `gui/src-tauri/src/main.rs` に `render_cleaned_pages_preview` コマンドを追加し `generate_handler!` に登録する（既存 `render_cleaned_page_preview` は後方互換のため維持）
  - `SpeculativeManager::render_cached_preview` を出力ページ単位で参照し、未命中分だけまとめて `render_cleaned_pages_preview_png` を 1 回呼び出し、元の要求順で `Vec<PreviewResponse>` を返す
- [x] **DOM 非依存ヘルパー（ゼロビルド GUI `I4` 維持）**:
  - `gui/dist/split_controls.js` に `afterPreviewSlots(pageInfo, outputPages, options, { effectiveRtl })` を追加し、`split`（LTR/RTL）・`split_tb`（TTB/BTT）・`left`/`right`/`top`/`bottom`/`keep`/`drop` の配置方向・バッジ・出力ページ番号を返す
  - `gui/dist/preview_view.js` に `PREVIEW_SPREAD_GAP_PX = 16`、`computeSpreadFitScale`、`computeSpreadLayout` を追加し、横並び／縦並び／異寸法／0 サイズ領域の安全なフィット計算を提供する（既存 `computeFitScale` / `pageCssSize` は不変）
- [x] **GUI 表示・選択・オーバーレイ・キャッシュ**:
  - `gui/dist/index.html` と `gui/dist/styles.css` に `#after-spread-wrap`・`.preview-page-card`・`.is-selected`・`.is-after-spread` を追加し、Before 表示の見た目と操作を変えない
  - `gui/dist/app.js` で、`#clean-box-overlay` と `#dewarp-overlay` を After 時は選択中 `.preview-page-card` 内に、Before 時は `#preview-canvas-wrap` 内に配置（reparent）する
  - `.clean-box-handle` ドラッグ座標は選択中カードの `<img>` の `getBoundingClientRect()` から算出し、カードクリックは手のひらツール ON / Space 押下中は無効化する
  - `#output-page-select` の選択肢表記を空間方向付き（例: `出力 4・左` / `出力 5・右` / `出力 4・上` / `出力 5・下`）に統一し、カードクリックと双方向同期させる
  - `previewCache` のキーを出力ページ単位の個別オーバーライド（`pageOverrides[outputPageNumber] ?? null`）に絞り、片面変更時に他方のキャッシュを保持する。高解像度化（`960 / 1600 / 2400px`）は不足カードだけ一括取得し、`requestSeq` / `previewBaseKey` で古い応答を破棄する
- [x] **ドキュメント・品質ゲート**:
  - `docs/guide.html`・`docs/en/guide.html`（日英 `id` 属性完全一致）・`CHANGELOG.md` を更新する
  - `make ci` および `make e2e-app` がすべて緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルド・モデル検証・起動整合チェック

### 統合テスト
- `src/preview.rs` テスト:
  - `render_cleaned_pages_preview_png_bytes` で見開き 2 出力ページを 1 パス描画し、個別 1 ページ描画と同じ寸法・結果が得られること
  - 逆順 `[2, 1]`（RTL 相当）や重複 `[1, 1]` 指定時に要求順のまま返ること
  - 空配列 `[]` は空 `Vec`、`0` や範囲外ページは `ZeroPageNumber` / `PageOutOfRange` を返すこと
  - `render_pdf_bytes_to_previews` が複数ページを要求順で返すこと
- `gui/src-tauri/src/main.rs` テスト:
  - `render_cleaned_pages_preview` の内部ヘルパーが、投機キャッシュ命中ページを再利用しつつ未命中ページのみを 1 回描画し要求順で返すこと

### 単体テスト
- `gui/tests/split_controls.test.mjs`:
  - `afterPreviewSlots` の全パターン（`split` LTR/RTL、`split_tb` TTB/BTT、`left`/`right`/`top`/`bottom`、`keep`、`drop`、空 `outputPages`）
- `gui/tests/preview_view.test.mjs`:
  - `computeSpreadFitScale` / `computeSpreadLayout` の横並び・縦並び・異寸法（片面だけサイズ違い）・0 サイズ領域フォールバック・ギャップ控除計算
- `gui/tests/ux_features.test.mjs`（および必要に応じて `gui/tests/clean_controls.test.mjs`）:
  - `#after-spread-wrap` / `.preview-page-card` の DOM 契約、`.clean-box-overlay` / `.dewarp-overlay` の Before/After 配置切替、選択中カード `<img>` 基準のドラッグ計算、手のひらツール／Space 押下中のクリック選択抑止、片面オーバーライド時のキャッシュキー分離、`render_cleaned_pages_preview` 呼び出し契約

## 実装アプローチ
- **Outside-In**: まず `src/preview.rs` と `gui/tests/{split_controls,preview_view}.test.mjs` に失敗テストを追加し、縦スライスとして「コア単一パス描画＋Tauri IPC」→「2 面カード表示＋配置／フィット」→「クリック選択＋オーバーレイ reparent＋ドラッグ＋片面キャッシュ」の順にグリーンへ通す
- **Red-Green-Refactor**: 既存の `apply_layer2_pages` / `analyze_pages_150dpi` / `computeFitScale` / `previewResolutionBucket` を再利用し、既存 1 ページ関数を複数ページ関数への委譲に整理して重複をなくす

## 見積もり
5 SP（要チームでの見積もり）

- 理由: 「After で 2 面を同時に確認し、クリックした面を編集する」という単一の顧客価値スライスであり、見積もりも 8 SP 以内に収まるため垂直分割は不要。

## 技術的考慮事項
- **依存関係**: なし（既存の PBI-03 上下分割・PBI-06 ズーム/パン・PBI-09 写真/図版保護の上にそのまま構築）。
- **テスタビリティ**: 空間配置・バッジ・フィット計算は `split_controls.js` / `preview_view.js` の純粋関数に閉じ込め、`node --test` で DOM なし検証できる。バックエンド複数ページ描画は `hayro` と合成 PDF で決定論的に検証できる。
- **非機能要件**:
  - `I3`（純 Rust・外部 PDF ライブラリ禁止）
  - `I4`（ゼロビルド GUI・`gui/package.json`/バンドラ禁止）
  - `I5`（CLI/GUI コア共有）
  - 投機キャッシュ未命中時でも見開き 2 面の PDF 読み込み・`split_pdf_bytes`・`hayro::Pdf` 解析を 1 回で完了させること

## 実装者向け注記

### 現状コードの確認
（着手前に実行して最新行を確認すること）
```bash
grep -rn "apply_layer1_preview_page\|apply_layer2_preview_page\|render_pdf_bytes_to_preview\|render_cleaned_page_preview" src/ gui/
grep -rn "cleanBoxOverlay\|outputPageSelect\|previewImg\|clean-box-handle" gui/dist/
```
確認済み事実（既実装なし・新規実装が必要）:
- `src/preview.rs`（L278–363, L447–495）は 1 出力ページのみを描画し、複数出力ページ API は未実装。
- `src/clean/compose.rs`（L355–467）には既に複数ページ一括解析用の `analyze_pages_150dpi` があるが、プレビュー入口は単一ページ `apply_layer1_preview_page` のみ。
- `src/clean/enhance.rs`（L95–119, L186）の `apply_layer2_preview_page` は既に内部で `apply_layer2_pages(..., &[idx], ...)` を呼んでいるため、複数ページ版の追加は極めて小さい。
- `gui/src-tauri/src/main.rs`（L1081–1126, L2120）は `render_cleaned_page_preview`（単一 `output_page_number`）のみ公開している。
- `gui/dist/app.js`（L1047–1061, L1220–1285, L1341–1590, L2394–2489, L2640–2672）は `#preview-img` 単一要素を前提としており、After 表示では `outputPageSelect` を切り替えるまで 2 面目が表示されない。

### 実装手順
1. `gui/tests/split_controls.test.mjs` / `gui/tests/preview_view.test.mjs` に `afterPreviewSlots`・`computeSpreadFitScale`・`computeSpreadLayout` の失敗テストを追加し、`gui/dist/split_controls.js`・`gui/dist/preview_view.js` を実装してグリーンにする
2. `src/preview.rs` に複数ページ単一パス描画の失敗テストを追加し、`src/clean/compose.rs`（`apply_layer1_preview_pages`）・`src/clean/enhance.rs`（`apply_layer2_preview_pages`）・`src/preview.rs`（`render_pdf_bytes_to_previews` / `render_cleaned_pages_preview_png[_bytes]`）を実装し、既存 1 ページ関数を委譲させる
3. `gui/src-tauri/src/main.rs` に `render_cleaned_pages_preview`（投機キャッシュページ単位参照＋未命中一括描画＋要求順復元）と単体テストを追加し、`generate_handler!` に登録する
4. `gui/dist/{index.html,styles.css,app.js}` に `#after-spread-wrap`・`.preview-page-card`・クリック選択（パン優先）・オーバーレイ reparent・選択カード `<img>` 基準ドラッグ・`#output-page-select` 双方向同期＆ラベル統一・出力ページ単位キャッシュキー・高解像度一括差し替えを組み込み、`gui/tests/ux_features.test.mjs` のテストをグリーンにする
5. `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` を通す

### 落とし穴
- **RTL・BTT の逆順応答**: `unique_indices` をソートして Layer 1/2 を適用した後、戻り値は必ず呼び出し元の `output_page_numbers` 順（例: RTL の `[2, 1]`）に並べ替えること。そうしないと左右バッジと画像が入れ替わる。
- **オーバーレイの reparent 漏れ**: After で `#clean-box-overlay` / `#dewarp-overlay` を選択中 `.preview-page-card` へ移動したあと、Before へ戻すとき必ず `#preview-canvas-wrap` 直下へ戻すこと。戻し忘れると Before の見開き画像上にずれて表示されたり、カード非表示と一緒に消える。
- **ドラッグ座標の参照先**: [app.js](file:///Users/yaar/Playground/pdfukei/gui/dist/app.js#L2648) は現在 `el.previewImg.getBoundingClientRect()` を固定参照している。After 2 面表示では必ず選択中 `.preview-page-card img` を参照すること。
- **手のひらツール / Space キーとの競合**: パン移動後の `pointerup` / `click` でカード選択が切り替わらないよう、`handTool === true || spaceHeld === true` またはパンドラッグ成立時はカード選択をスキップすること。
- **片面だけのサイズ違い**: `keep-size` や片面 `no_clean` で 2 枚の物理寸法が異なる場合があるため、フィット計算は常に `max(h0, h1)`（横並び）または `max(w0, w1)`（縦並び）を使い、各カードは自身の物理寸法比率を保つこと。
- **キャッシュ汚染**: `cleanPreviewSignature` が他ページの `pageOverrides` を含むと片面編集で両面がミスし、含めなすぎると編集が反映されない。必ず `cleanOverrides.pageOverrides[outputPageNumber] ?? null` のみを含めること。
- **`docs_site.rs` の日英一致**: `docs/guide.html` と `docs/en/guide.html` の `id` 属性を完全一致させること。

## Definition of Done
- [x] 全 BDD シナリオが Rust / JS 自動テストとして実装されパスする
- [x] `make ci` および `make e2e-app` が全緑で通る
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー完了
- [x] リファクタリング完了（既存 1 ページ公開関数の複数ページ版への委譲・未使用内部ヘルパーの削除含む）
