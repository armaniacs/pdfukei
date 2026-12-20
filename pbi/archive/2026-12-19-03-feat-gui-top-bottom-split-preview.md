# PBI: Tauri GUI 上下 2 分割対応（水平線プレビュー・軸トグル付き手動切替・詳細設定・投機実行連携）

## ユーザーストーリー
デスクトップアプリでスキャン PDF を確認しながら分割したい利用者として、Before プレビュー上で赤い水平分割線・上下削除マスク・出力バッジを目視確認し、必要に応じてページ単位で「左右／上下」を切り替えて手動指定（上下 2 分割・上のみ・下のみ）および詳細設定（分割方向・上下出力順）を行いたい、なぜなら CLI オプションを覚えずに混在 PDF の上下分割を視覚的に確認・修正して安全に保存したいから

## 優先度
- 順位: 03 / 03
- RICEスコア: 7.2（Reach=8 / Impact=3 / Confidence=0.90 / Effort=3）
- 根拠: PBI-01 / PBI-02 で確定したコア・自動検出・CLI/JSON 契約を薄い Tauri ラッパーとゼロビルド GUI へ接続し、左右分割と同等の直感的なデスクトップ体験を完成させる（I4 / I5 / I6 遵守）

## ビジネス価値
- ユーザーが `kokugo-mondai (6).pdf` のような PDF をドロップするだけで、赤い水平破線・削除マスク・バッジで上下分割結果を即座に確認でき、外れたページも 1 クリックで上下／左右・片面出力へ修正できる
- 測定方法: DOM 非依存 ES Module 単体テスト（`gui/tests/*.test.mjs`）、GUI バックエンド変換テスト（`gui/src-tauri/src/main.rs`）、投機実行キャッシュ指紋テスト（`tests/integration/speculative.rs`）、`make ci` および `make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: A3 縦上下見開き（上半分白紙）をドロップすると水平分割プレビューと削除マスクが表示される
  Given 上半分白紙・下半分表紙の A3 縦上下見開き PDF をアプリにドロップしている
  When  対象ページの Before プレビューを表示する
  Then  赤い水平破線・左右端の水平トンボ・上半分削除マスク・「出力・下」「削除・上」バッジが表示される
  And   After プレビューに切り替えると下半分単ページを確認し、そのまま分割を実行できる

Scenario: ページ判定バーの軸トグルと詳細設定から上下分割を切り替えられる
  Given 任意の PDF を読み込んでいる
  When  ページ判定バーの「左右 | 上下」軸トグルで「上下」を選び「上下2分割 / 上のみ / 下のみ」を指定し、サイドバー詳細設定で「分割方向」「上下分割の出力順」を変更する
  Then  プレビューオーバーレイと絞り込み（「分割のみ」が split と split_tb を含む）が即座に更新され、投機キャッシュの旧ジョブがキャンセルされ、設定が保存・出力 PDF へ反映される

Scenario: 旧バージョンの保存設定 JSON を読み込んでも既定値が安全に補完される
  Given splitAxis および verticalOrder が存在しない旧バージョンの localStorage 設定 JSON が保存されている
  When  アプリを起動して設定を読み込む
  Then  エラーにならず splitAxis = "auto"・verticalOrder = "ttb" が補完され、既存の分割・清書・OCR 設定も維持される
```

## 受け入れ基準
- [x] `gui/src-tauri/src/main.rs` の `GuiSplitOptions` に `splitAxis` / `verticalOrder` を追加し、`parse_page_overrides` で `"split_tb"`・`"top"`・`"bottom"` を受理してコア `pdfukei::splitter::SplitOptions` へ変換する（重複ロジックなし、I5 維持）
- [x] `gui/dist/settings.js` の `DEFAULT_OPTIONS` / `sanitizeOptions` に後方互換の `splitAxis: "auto"`・`verticalOrder: "ttb"` を追加する
- [x] DOM 非依存の純粋 ES Module（`gui/dist/split_controls.js`）を追加し、以下を提供する（ゼロビルド I4 維持）:
  - 初期軸推定（`splitAxis` 優先、未分割時は `displayHeight > displayWidth` で `"tb"` 推定）
  - 選択軸に応じた 6 択ラベル・送信値定義
  - オーバーレイ描画状態計算（`isVertical`, `lineOffsetPct`（`splitFrac ?? 0.5`）, `overlapPct`, `maskClass`, バッジ文言）
  - ページ絞り込み（`"split"` が `"split"` と `"split_tb"` を含む）
- [x] `gui/dist/{index.html,styles.css,queue.js,app.js}` を更新する:
  - サイドバー「詳細設定」に `分割方向`（`自動 | 左右のみ | 上下`）と `上下分割の出力順`（`上 → 下 | 下 → 上`）を追加し、変更時に既存の `変更あり` バッジを点灯させる
  - ページ判定バーの 6 択セグメントの隣にコンパクトな `左右 | 上下` 軸トグルを配置する
  - `.split-overlay.is-vertical` で赤い水平破線・左右水平トンボ・上下オーバーラップ帯・`.mask-top` / `.mask-bottom`・上下バッジ（`出力 1・上` / `出力 2・下`、`btt` 反転、片面時 `出力・下` / `削除・上` 等）を描画し、既存左右オーバーレイも `splitFrac ?? 0.5` に追従させる
  - `--redact-hidden` チェックボックスの文言を「片面出力（左/右/上/下のみ）で外した側の画像データを除去（再符号化・未対応形式はエラー）」へ更新する
- [x] `tests/integration/speculative.rs` で `split_axis`・`vertical_order`・上下ページオーバーライド変更時に `SpeculativeKey`（`preview_digest` / `options_digest`）が変化し旧ジョブがキャンセルされることを確認する
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルドおよびスモーク起動検証

### 統合テスト
- `gui/src-tauri/src/main.rs` テスト: `GuiSplitOptions` の `splitAxis` / `verticalOrder` 変換パリティ、不正値拒否、`parse_page_overrides` の `"split_tb"` / `"top"` / `"bottom"` 受理と 0 ページ・不正文字列拒否
- `tests/integration/speculative.rs`: `split_axis`・`vertical_order`・`ForceSplitTopBottom` / `ForceTopOnly` / `ForceBottomOnly` 変更時のキャッシュ指紋変化と協調キャンセル確認

### 単体テスト
- `gui/tests/split_controls.test.mjs`（新規）: 軸初期推定、6 択ラベル/値切替、`splitFrac` 反映（未指定時 50%）、`ttb` / `btt` バッジ反転、`.mask-top` / `.mask-bottom` 判定、`split` フィルタの `split_tb` 包含
- `gui/tests/settings.test.mjs`: 旧バージョン JSON からの `splitAxis` / `verticalOrder` 補完・不正値フォールバック・保存ラウンドトリップ
- `gui/tests/queue.test.mjs`: `actionShortLabel` の `"split_tb"` / `"top"` / `"bottom"` 表示確認

## 実装アプローチ
- **Outside-In**: まず `gui/src-tauri/src/main.rs` の DTO 変換テスト・`tests/integration/speculative.rs`・`gui/tests/split_controls.test.mjs` を失敗状態で追加し、次に純粋 ES Module（`split_controls.js`, `settings.js`, `queue.js`）→ Tauri IPC → HTML/CSS/`app.js` オーバーレイ統合の順に実装する
- **Red-Green-Refactor**: 軸切替やオーバーレイ文言・座標計算を `app.js` の DOM 操作から分離し、`node --test` で高速に網羅検証する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [2026-12-19-01-feat-top-bottom-split-core-and-cli.md](2026-12-19-01-feat-top-bottom-split-core-and-cli.md)（PBI-01）および [2026-12-19-02-feat-top-bottom-auto-detection.md](2026-12-19-02-feat-top-bottom-auto-detection.md)（PBI-02）完了後に着手。
- テスタビリティ: `Makefile` の `check:` は `gui/dist/*.js` と `gui/tests/*.test.mjs` をグロブで自動実行するため、新規モジュール・テストは追加するだけで自動ゲートに組み込まれる。
- 非機能要件: `gui/package.json` やバンドラを一切導入しない（`tests/guards/architecture_guard.rs` I4 厳守）。`docs/guide.html` と `docs/en/guide.html` の `id` 属性とコマンド一覧を一致させる（`tests/guards/docs_site.rs`）。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（GUI 上下分割 UI は未実装）
grep -rn "page-override\|split-overlay\|DEFAULT_OPTIONS\|actionShortLabel" gui/
```
確認済み事実:
- `gui/dist/index.html` の `#page-verdict-banner` 内に `#page-override-group`（6 択ラジオ）があり、`#preview-canvas-wrap` 内に `#split-overlay` がある。
- `gui/dist/settings.js` に `DEFAULT_OPTIONS` / `sanitizeOptions` がある。
- `gui/dist/queue.js` に `actionShortLabel` がある。
- `gui/src-tauri/src/main.rs` に `parse_page_overrides` と `GuiSplitOptions`（`to_core`）がある。

### 実装手順
1. `gui/tests/split_controls.test.mjs`（新規）・`gui/tests/{settings,queue}.test.mjs`・`gui/src-tauri/src/main.rs`・`tests/integration/speculative.rs` に失敗テストを追加する
2. `gui/src-tauri/src/main.rs` の `GuiSplitOptions` / `parse_page_overrides` を拡張し、Tauri バックエンドテストと投機キャッシュテストをグリーンにする
3. `gui/dist/split_controls.js`（新規）・`gui/dist/settings.js`・`gui/dist/queue.js` を実装し、`gui/dist/{index.html,styles.css,app.js}` に詳細設定・`左右 | 上下` 軸トグル・`.split-overlay.is-vertical` を組み込む
4. `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` を通す

### 落とし穴
- **`splitFrac` の未反映**: `app.js` 側で分割線位置を `50%` 固定にしていると `--adaptive-gutter` 時の実際の分割位置とズレる。`pageInfo.splitFrac ?? 0.5` を必ず反映すること。
- **ページ絞り込み「分割のみ」の漏れ**: `action === "split"` のままにすると上下 2 分割ページが消える。`split_controls.js` の判定経由で `"split"` と `"split_tb"` の両方を含めること。
- **ゼロビルド・バンドラ禁止**: `gui/package.json` 等を追加すると `tests/guards/architecture_guard.rs` が失敗する。
- **`docs_site.rs` の日英一致**: `docs/guide.html` と `docs/en/guide.html` の `id` 属性と `<pre class="cmd-block">` を完全同期すること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` および `make e2e-app` が全緑で通る
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
