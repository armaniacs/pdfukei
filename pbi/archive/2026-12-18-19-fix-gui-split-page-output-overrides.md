# PBI: GUI で 2 分割後の後半出力ページを選択して清書上書きできるようにする

優先度: 順位11 / RICE 5.6（Reach 7 × Impact 2 × Conf 0.8 / Effort 2）
依存: なし（並列可）

## ユーザーストーリー

GUI で見開きページを分割したあと、分割後の 2 枚のうち後半（例: 右ページ）だけ版面枠や白地化モードを調整したい利用者として、After プレビューで出力ページ（前半/後半）を選んで個別に上書きできるようにしてほしい。なぜなら `content_box`・`clean_mode_pages`・`no_clean_pages` は出力ページ単位の契約なのに、現在の `inputPageToOutputPage` は入力ページを常に最初の出力ページへ写像するため、2 分割後の後半ページの上書き UI に到達できないから。

## ビジネス価値

- 見開き分割後の左右どちらのページも、After プレビュー確認・版面枠ドラッグ・白地化モード切替・無清書指定の対象にできる。
- GUI のページ上書きが CLI の出力ページ単位フラグ（`--content-box` / `--clean-mode-pages` / `--no-clean-pages`）と 1 対 1 対応を完全に満たす。
- 測定方法: 2 分割される入力ページで After 表示から出力 1・出力 2 を切り替えられ、それぞれ別々の `contentBoxes[file][outputPage]` / `cleanModePages` / `noCleanPages` が保存・実行ペイロードへ渡ること。

## BDD受け入れシナリオ

```gherkin
Scenario: 分割された入力ページの後半出力ページを After プレビューで選択できる
  Given 1 ページが 2 分割される（出力ページ 1 と 2 になる）PDF を GUI に読み込んでいる
  When  After プレビューで後半の出力ページ 2 を選択する
  Then  出力ページ 2 の After 画像が表示され、描画・上書き対象の出力ページ番号が 2 になる
  And    出力ページ 2 への版面枠ドラッグ・白地化モード変更・無清書切替が出力 1 に混ざらない

Scenario: 前半と後半に別々の上書きを設定して実行できる
  Given 出力ページ 1 と 2 に対応する分割ページがある
  When  出力 1 に gray、出力 2 に off を設定し、出力 2 にだけ版面枠リセット/変更を行う
  Then  実行時に渡される cleanOverrides の pageOverrides が出力 1 と 2 で別々の値になる
  And    ページ数を減らした再検査やファイル削除時には不要になった出力ページの上書きが prune される

Scenario: 単ページ入力や削除ページでは選択 UI が安全にフォールバックする
  Given 分割されない入力ページ、または削除対象の入力ページがある
  When  After プレビューを表示する
  Then  単ページは出力ページ 1 として扱われ、削除ページでは上書きコントロールが無効化・非表示になる
  And    存在しない出力ページへの上書きは送信されない
```

## 受け入れ基準

- [x] `gui/dist/clean_controls.js` に、入力ページから対応する出力ページの一覧（複数出力ページ）を返す純粋関数が追加され、既存 `inputPageToOutputPage` の呼び出し互換を維持しつつ前半/後半を扱える
- [x] GUI の After プレビューに、分割ページの出力ページ（前半/後半など）を選択する UI（セレクタまたは切替ボタン）を追加し、選択した出力ページ番号を `render_cleaned_page_preview` の `outputPageNumber`、版面枠・モード・無清書の状態キー、`toCleanBackendPayload` に一貫して反映する
- [x] Before 表示は入力ページ単位のまま、回転（入力ページ単位の `--rotate-pages`）と出力ページ上書きの区別を維持する
- [x] 2 分割ページの出力 1/後半の状態管理・ペイロード変換・prune のテストを `gui/tests/clean_controls.test.mjs` に追加する
- [x] ゼロビルド制約（I4: バンドラ・`gui/package.json` なし）を維持し、`Makefile` の JS テストと `e2e-gui.sh` がパスする
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を同期し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `./scripts/e2e-gui.sh` のアセット構文チェック・GUI バックエンドテスト・バンドル検証を通す。必要なら GUI ソース契約テスト（既存 `sidebar_ux.test.mjs` 方式）で出力ページ切替 UI と `outputPageNumber` の使用を固定する。

### 統合テスト
- `gui/tests/clean_controls.test.mjs` で分割入力ページ（2026-12-18 の既存 `inputPageToOutputPage` テスト）を拡張し、出力ページ一覧取得、出力 1/2 への別々の `setContentBox` / `setCleanModePage` / `setNoCleanPage`、`toCleanBackendPayload` の pageOverrides 分離、`pruneCleanState` の後半削除を検証する。

### 単体テスト
- `clean_controls.js` の新規一覧関数と選択出力ページのバリデーション（0・範囲外・削除ページ）の境界値を node:test で検証する。

## 実装アプローチ

- **Outside-In**: `clean_controls.test.mjs` に 2 分割ページの出力 1/2 を別々に上書きするテスト（現在は後半へ到達できない）を追加し、RED を確認する。
- **Red-Green-Refactor**: `clean_controls.js` に純粋関数を追加し、`app.js` の After プレビュー選択状態・コントロール更新・キャッシュキー・`render_cleaned_page_preview` 呼び出しへ配線する。`index.html` / `styles.css` に出力ページ切替 UI を追加する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし（GUI JS/HTML/CSS で他 PBI とファイル非重複、並列可）。
- 座標系: ドラッグ版面枠は表示中 After 画像の左上原点 `[0.0, 1.0]`（`NormalizedRect` 規約）。選択した出力ページの画像に対する正規化座標として保存する。
- 既存設計: 回転は入力ページ単位（`rotatePages[file][inputPage]`）、`contentBoxes`/`cleanModePages`/`noCleanPages` は出力ページ単位。この 2 つのページ番号空間を UI と状態で混同しないこと。
- 非機能要件: ゼロビルド Vanilla ES Modules を維持し、`package.json` やバンドラを追加しない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "inputPageToOutputPage\|render_cleaned_page_preview\|previewMode" gui/dist/app.js gui/dist/clean_controls.js
node --test gui/tests/clean_controls.test.mjs
```

確認済みの事実:
- `gui/dist/clean_controls.js` の `inputPageToOutputPage(inspection, inputPageNumber)` は分割ページ（action `"split"`）でも最初の出力ページ番号だけを返し、対応する出力ページ一覧を返す API はない。
- `gui/dist/app.js:915` 付近の `loadCurrentPagePreview` はこの関数の戻り値を After プレビューの `outputPageNumber` に使用し、`updateCleanPageControls` / `toCleanBackendPayload` も同じ単一ページを使う。
- `gui/tests/clean_controls.test.mjs` には分割ページのテストで `inputPageToOutputPage(inspection, 2) == 2` のみ確認している。
- `gui/dist/index.html` のプレビュー上部には Before/After 切替（`preview-mode-group`）はあるが、入力ページ内の出力ページ選択 UI はない。

### 実装手順

1. `gui/tests/clean_controls.test.mjs` に分割入力ページの出力ページ一覧・後半への上書き・ペイロード分離・prune のテストを追加し、現状の API 不足で失敗することを確認する。
2. `clean_controls.js` に `outputPagesForInputPage(inspection, inputPageNumber)`（例: `[{outputPageNumber: 2, half: "left"}, ...]`）と選択ページの正規化・クランプ helper を追加し、既存 `inputPageToOutputPage` を互換ラッパーとして維持する。
3. `gui/dist/index.html` / `styles.css` / `app.js` に After プレビュー時の出力ページ切替 UI（前後半ラベル付き）を追加し、選択状態をファイル・入力ページごとに保持して `render_cleaned_page_preview`・`updateCleanPageControls`・`loadCurrentPagePreview` のキャッシュキー・prune に反映する。
4. `docs/guide.html` / `docs/en/guide.html` / `CHANGELOG.md` を更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- After プレビューのキャッシュキーに選択出力ページ番号が含まれること（含めないと前半/後半の画像が混ざる）。
- 出力ページ数が変わった再検査で、古い後半ページの選択状態・上書きが残らないよう `pruneCleanState` と選択状態リセットを連動させる。
- Before 表示の分割オーバーレイと After 表示の出力ページ切替を混同しない。Before は入力ページのまま、After のみ出力ページ選択を出す。
- 既存 `inputPageToOutputPage` の引数・戻り値互換を壊すと他呼び出しやテストが壊れる。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`docs/guide.html` / `docs/en/guide.html` / `CHANGELOG.md`）
