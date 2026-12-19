# PBI: GUI プレビューの実比率フィット・実寸ズーム・Shift横スクロール・手のひら移動

## ユーザーストーリー
デスクトップアプリで分割結果を確認する利用者として、macOS のプレビューアプリのように、縦横比を崩さずフィット表示から実寸・拡大へ切り替え、2本指スクロールや Shift + ホイール、手のひらツールで見たい場所を移動したい、なぜなら別アプリを開かずに細かい文字や地図まで確認できるから

## ビジネス価値
- プレビューで実寸と拡大表示を確認でき、薄い文字や地図の色・内容を出力前に見落としにくくなる
- 操作感が macOS のプレビューに揃い、ページ確認のためにアプリを切り替える手間が減る
- 測定方法: DOM 非依存 ES Module テスト、GUI バックエンドのプレビュー寸法テスト、DOM 契約テスト、`make ci` および `make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 初期は実比率のフィット、1ボタンでPDF実寸、±で段階ズームできる
  Given 分割プレビューにPDFページが表示されている
  When  プレビューを開いたままにする
  Then  ページはプレビュー領域に収まり、表明の幅・高さは実際のPDFの縦横比と一致する
  When  「1」ボタンを押す
  Then  1pt = 96/72 CSS px の100%実寸で表示される
  When  「+」または「-」ボタンを押す
  Then  25%〜400%のプリセット倍率へ段階的に移動し、ページの縦横比は変わらない

Scenario: 拡大時に高解像度プレビューへ切り替わり、古い応答で上書きされない
  Given プレビューが表示され、ユーザーが200%以上へ拡大している
  When  表示幅が取得済み画像の等倍を超える
  Then  960 / 1600 / 2400 の段階で高解像度プレビューがデバウンス取得され、ページ枠サイズを変えずに画像だけ差し替わる
  And   ページ切り替え後に旧ページの高解像度応答が返っても現在の表示は上書きされない

Scenario: 2本指スクロール、Shift + ホイール横移動、手のひらツールで閲覧できる
  Given ユーザーがページを拡大してスクロール領域に収まっていない
  When  2本指でスクロールする
  Then  スクロール領域が縦横とも自然にスクロールする
  When  Shift キーを押しながらホイール操作する
  Then  縦デルタが横スクロールへ変換される
  When  手のひらツールボタンを押してページをドラッグする、または Space を押している間にドラッグする
  Then  掴んだ位置に追従して表示が移動し、カーソルは grab / grabbing になる

Scenario: 領域が0サイズや寸法欠落でも壊れずに表示を維持する
  Given プレビュー領域の幅または高さが0、またはプレビュー応答にページ寸法がない
  When  フィット計算または表示更新が走る
  Then  ゼロ除算やナビゲーション不能にならず、安全な既定倍率・画像の固有縦横比へフォールバックする
```

## 受け入れ基準
- [ ] `gui/dist/preview_view.js` を追加し、フィット倍率計算（縦横比維持）、実寸換算（1pt = 96/72 CSS px）、プリセット遷移（25 / 50 / 75 / 100 / 125 / 150 / 200 / 300 / 400%）、フィットから手動への遷移、高解像度段階選択（960 / 1600 / 2400）、Shift + ホイール横移動量変換、ドラッグ移動量計算を DOM 非依存で提供する
- [ ] `gui/dist/index.html` / `gui/dist/styles.css` / `gui/dist/app.js` のプレビュー領域右上に、`縮小 / 1（実寸） / 拡大 / フィット / 手のひら` の浮動ピル型ズームバーを追加する。プレビュー表示中のみ表示し、ボタンには `aria-label`、手のひらには `aria-pressed` を付ける
- [ ] 初期表示はフィットで、ページ枠は `PDF寸法(pt) x 倍率` の明示サイズ、画像は枠いっぱいに実比率で描画する。ウィンドウ/領域リサイズ時はフィット時のみ再計算し、手動ズーム時は倍率を維持する
- [ ] ページ切り替え・ファイル切り替えでズーム状態を維持し、ページ切り替え時はスクロール位置をリセットする。新規ファイル読み込み直後はフィットにする
- [ ] 2本指スクロールはネイティブ動作を維持し、Shift + ホイールは横スクロールへ変換して二重スクロールしない。手のひらツールはボタンと Space 一時押下で有効になり、ドラッグで `scrollLeft` / `scrollTop` を移動する。入力欄フォーカス中は Space を奪わず、版面枠ハンドルのドラッグと競合しない
- [ ] 手動ズームで表示幅が画像の等倍を超えた場合、180ms デバウンスで段階別の高解像度プレビューを再取得し、枠サイズとスクロール位置を変えずに差し替える。キャッシュキーに解像度段階を含め、古い応答や失敗応答で現在の表示を壊さない
- [ ] `src/preview.rs` の `RenderedPreview` にページ表示幅・高さ（pt）を追加し、`gui/src-tauri/src/main.rs` の `PreviewResponse` に `pageWidthPt` / `pageHeightPt` を追加する。通常プレビュー・清書後プレビューの両方で返し、`maxWidth` は最大 2400px まで許容する
- [ ] `docs/guide.html`・`docs/en/guide.html`（id 属性一致）・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルドおよびスモーク起動検証

### 統合テスト
- `src/preview.rs`: プレビュー結果がページ表示寸法（pt）と縦横比を返すこと
- `gui/src-tauri/src/main.rs`: `PreviewResponse` の `pageWidthPt` / `pageHeightPt` シリアライズと、通常・清書後プレビューの寸法返却
- DOM 契約テスト: ズームバー要素、浮動配置、ズーム状態とページ寸法フォールバックの配線、Shift + ホイール・手のひらドラッグ・Space の配線を検証する

### 単体テスト
- `gui/tests/preview_view.test.mjs`: フィット倍率の縦横比維持と収まり、実寸換算、プリセット遷移と境界、フィットから手動への遷移、解像度段階選択、Shift + ホイール変換、ドラッグ移動量

## 実装アプローチ
- **Outside-In**: まず `gui/tests/preview_view.test.mjs` と DOM 契約テストを失敗状態で追加し、バックエンド寸法テストを追加してから実装する
- **Red-Green-Refactor**: 表示計算を `preview_view.js` に集約し、DOM 配線は薄く保つ。既存のプレビュー取得・キャッシュ・オーバーレイ・版面枠編集の構造を維持する

## 見積もり
4 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: ズーム・フィット・解像度選択・移動量の計算を DOM 非依存モジュールへ切り出し Node テストで固定する。プレビュー応答の物理寸法はバックエンドテストで固定する
- 非機能要件: ゼロビルド GUI を維持し、`gui/package.json`・バンドラ・`node_modules` を追加しない（`tests/guards/architecture_guard.rs` I4）。既存プレビューの 960px と既定動作を維持し、高解像度取得は必要なときだけ行う

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "previewCanvasWrap\|preview-img\|preview-stage\|render_cleaned_page_preview\|RenderedPreview\|PreviewResponse" gui/ src/
```

確認済み事実:
- `gui/dist/app.js` の `loadCurrentPagePreview` が `render_page_preview` / `render_cleaned_page_preview` を呼び、`state.previewCache` に dataUrl を文字列で保存している。ズーム・パン・実寸表示の状態やボタンは存在しない。
- `gui/dist/styles.css` の `.preview-canvas-wrap img` は `max-width: 100%` / `max-height` による固定フィット表示で、`.preview-stage` が `overflow: auto` を持つ。
- `src/preview.rs` の `render_pdf_bytes_to_preview` は `page.render_dimensions()` から `base_w` / `base_h` を取得しているが、`RenderedPreview` は画像の `width` / `height` のみ返す。`max_width` は 200..2000 にクランプされる。
- `gui/src-tauri/src/main.rs` の `PreviewResponse` は `pageNumber` / `width` / `height` / `dataUrl` のみ返す。

### 実装手順
1. `gui/tests/preview_view.test.mjs` に失敗する単体テストと DOM 契約テストを追加し、`src/preview.rs` / `gui/src-tauri/src/main.rs` に寸法返却の失敗テストを追加する
2. `gui/dist/preview_view.js` を実装して単体テストをグリーンにする
3. `src/preview.rs` と `gui/src-tauri/src/main.rs` でページ表示寸法と最大 2400px 対応を実装する
4. `index.html` / `styles.css` / `app.js` にズームバー、実比率レイアウト、スクロール・手のひら操作、高解像度デバウンス差し替えを配線し、DOM 契約テストを通す
5. `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` と `make e2e-app` を通す

### 落とし穴
- **オーバーレイと版面枠のズレ**: 画像の表示サイズと `preview-canvas-wrap` のサイズを一致させる。高解像度画像へ差し替えても枠サイズを変えない。版面枠ドラッグの座標計算は `previewImg.getBoundingClientRect()` を使っているため、画像と枠の比率を崩さない。
- **古い高解像度応答**: ページ・モード・出力ページ・オプション・解像度段階を含むキーで現在の要求と照合してから画像を差し替える。ページ切り替え直後の旧応答で新ページを上書きしない。
- **Space の奪取**: 入力欄・セレクト等にフォーカスがあるときは Space の一時手のひら状態を開始しない。ウィンドウの blur で必ず解除する。
- **Shift + ホイールの二重スクロール**: wheel ハンドラを `{ passive: false }` で登録し、横移動へ変換したら `preventDefault` する。
- **ゼロ幅領域・寸法欠落**: フィット計算で領域が 0 の場合のゼロ除算を避け、ページ寸法がない場合は画像の固有比率へフォールバックする。
- **既知の未コミット変更**: 作業ツリーに別作業の未コミット変更が残っている場合がある。対象外ファイルを巻き込んでコミットしない。

## Definition of Done
- [ ] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [ ] `make ci` および `make e2e-app` が全緑で通る
- [ ] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [ ] コードレビュー・リファクタリング完了
