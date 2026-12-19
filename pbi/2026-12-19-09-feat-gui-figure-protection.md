# PBI: Tauri GUI 写真・図版自動保護（「写真・図を保護する」チェックボックス・After プレビュー連動）

## ユーザーストーリー
デスクトップアプリで理科・社会などの過去問 PDF を整えたい利用者として、「スキャン清書」の詳細設定で「写真・図を保護する」（既定 ON）の状態を確認しつつ必要に応じて ON/OFF を切り替え、After プレビューで写真と文字のバランスを確かめてから書き出したい、なぜなら CLI フラグを覚えずに、写真・図版の潰れや誤保護をその場で視覚確認して納得のいく仕上がりで保存したいから

## 優先度
- 順位: 03 / 03
- RICEスコア: 7.2（Reach=8 / Impact=2 / Confidence=0.9 / Effort=2）
- 根拠: PBI-08 で確定したコア・CLI・JSON 契約を薄い Tauri ラッパーとゼロビルド GUI へ接続し、プレビュー連動と設定互換まで完成させる（`I4` / `I5` / `I6` 遵守）。依存関係により PBI-08 の後に着手する。

## ビジネス価値
- 「背景を白地化」または「文字を濃くする」を使うだけで既定で写真・図が保護され、必要に応じた ON/OFF 比較も After プレビュー上で 1 クリックで完了する
- 測定方法: DOM 非依存 ES Module 単体テスト（`gui/tests/*.test.mjs`）、GUI バックエンド変換テスト（`gui/src-tauri/src/main.rs`）、投機実行キャッシュ指紋テスト（`tests/integration/speculative.rs`）、`make ci` および `make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 清書詳細設定で「写真・図を保護する」が既定 ON になり、ON/OFF がプレビューと出力に反映される
  Given 写真と薄い文字が混在する PDF をアプリに読み込み、「文字を濃くする」を有効にしている
  When  「スキャン清書」詳細設定で既定 ON の「写真・図を保護する」を確認し、OFF と ON を切り替える
  Then  After プレビューの写真領域の階調と文字の濃さが切り替えに応じて変化し、変更ありバッジが点灯する
  And   そのまま分割を実行すると、プレビューと同じ保護設定で出力 PDF が生成される

Scenario: 保護トグルの変更で進行中の投機実行が作り直される
  Given バックグラウンドの投機実行が進行中である
  When  「写真・図を保護する」を切り替える
  Then  旧ジョブがキャンセルされ、新しい設定で投機実行が再スケジュールされる

Scenario: protectFigures がない旧バージョンの設定 JSON でも安全に true 補完される
  Given protectFigures フィールドが存在しない旧バージョンの localStorage 設定 JSON が保存されている
  When  アプリを起動して設定を読み込む
  Then  エラーにならず protectFigures = true が補完され、既存の分割・清書・OCR 設定も維持される
```

## 受け入れ基準
- [x] `gui/src-tauri/src/main.rs` の `GuiCleanOptions` に `#[serde(default = "default_true")] protect_figures: bool`（JSON 名 `protectFigures`）を追加し、`Default::default()` で `true`、`to_core()` で `CleanOptions::protect_figures` へそのまま変換する（重複ロジックなし、`I5` 維持）
- [x] `gui/dist/settings.js` の `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` に `protectFigures: true` を追加し、フィールド欠落・非 boolean 値を `true` へ安全に補完する
- [x] `gui/dist/{index.html,app.js}` の「清書詳細設定」に「写真・図を保護する」チェックボックスを追加する。`whiten || darkenInk` がオンのときだけ活性にし、切り替え時に `変更あり` バッジを点灯させる
- [x] 切り替えで `render_cleaned_page_preview` の After プレビューが更新され、`cancelSpeculativeJob` / `scheduleSpeculativeJob` で投機実行が作り直される
- [x] `tests/integration/speculative.rs` で `protect_figures` の変更が `SpeculativeKey`（`preview_digest` / `options_digest`）を変えることを確認する
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`docs/guide.html` と `docs/en/guide.html` の `id` 属性一致を守り、`make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルドおよびスモーク起動検証

### 統合テスト
- `gui/src-tauri/src/main.rs` テスト:
  - `GuiCleanOptions` の `protectFigures` 変換パリティ（`true` / `false`）
  - 旧 JSON（`protectFigures` 欠落）がエラーなく `protect_figures == true` でデシリアライズされること
- `tests/integration/speculative.rs`: `protect_figures` 変更時の `SpeculativeKey` 指紋変化

### 単体テスト
- `gui/tests/settings.test.mjs`: 旧 JSON からの `protectFigures: true` 補完、非 boolean フォールバック、保存ラウンドトリップ
- `gui/tests/clean_controls.test.mjs`: バックエンドへ渡すペイロードに `protectFigures` が含まれること、`whiten || darkenInk` 状態に応じた活性判定

## 実装アプローチ
- **Outside-In**: まず `gui/src-tauri/src/main.rs` の旧 JSON / 変換テスト、`tests/integration/speculative.rs` の指紋テスト、`gui/tests/settings.test.mjs` を失敗状態で追加し、次に `GuiCleanOptions` → `settings.js` → `index.html` / `app.js` の順に実装する
- **Red-Green-Refactor**: 新規ロジックは設定のサニタイズと受け渡しに限定し、保護処理・プレビュー生成はコアの `render_cleaned_page_preview` を再利用する

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [2026-12-19-08-feat-figure-protection-core-and-cli.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-08-feat-figure-protection-core-and-cli.md)（PBI-08）完了後に着手。
- テスタビリティ: `Makefile` の `check:` が `gui/dist/*.js` と `gui/tests/*.test.mjs` を自動検査するため、追加テストはそのまま CI ゲートに入る。
- 非機能要件: `gui/package.json` やバンドラを導入しない（`tests/guards/architecture_guard.rs` `I4` 厳守）。保護領域オーバーレイ可視化は本 PBI のスコープ外（YAGNI）。

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "darkenInk\|whitenStrength\|GuiCleanOptions\|default_ink_strength" gui/
```
確認済み事実:
- `gui/src-tauri/src/main.rs`（L145–194）の `GuiCleanOptions` は `camelCase` JSON を受け取り、`to_core()` で `pdfukei::clean::CleanOptions` へ変換する。既存の `#[serde(default)]` は `bool` を `false` にするため、**必ず `#[serde(default = "default_true")]` を用意する**こと。
- `gui/dist/settings.js`（L5, L53）の `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` に清書オプションの既定値・補完ロジックが集約されている。
- `gui/dist/app.js` の DOM 同期と `cancelSpeculativeJob` / `scheduleSpeculativeJob` がプレビュー・投機再起動を担う。

### 実装手順
1. `gui/src-tauri/src/main.rs`・`tests/integration/speculative.rs`・`gui/tests/settings.test.mjs`・`gui/tests/clean_controls.test.mjs` に失敗テストを追加する
2. `GuiCleanOptions` に `default_true` 付きの `protect_figures` を追加し、`Default` / `to_core()` を実装してバックエンドテストと投機実行テストをグリーンにする
3. `gui/dist/settings.js` に `protectFigures: true` の既定・補完を追加し、`gui/dist/{index.html,app.js}` に「写真・図を保護する」チェックボックスと活性・プレビュー・投機連動を組み込む
4. `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` を通す

### 落とし穴
- **`#[serde(default)]` だけにする事故**: `bool` の既定は `false` のため、`default_true` を指定しないと旧バージョンの設定 JSON や未指定ペイロードで保護が勝手にオフになる。
- **`GuiCleanOptions` の構造体リテラル更新漏れ**: フィールド追加により `gui/src-tauri/src/main.rs` のテスト内リテラルがコンパイルエラーになる。`..GuiCleanOptions::default()` を使って更新すること。
- **ゼロビルド・バンドラ禁止（`I4`）**: `gui/package.json` やビルドツールを追加すると `architecture_guard.rs` が失敗する。
- **`docs_site.rs` の日英一致**: `docs/guide.html` と `docs/en/guide.html` の `id` 属性を完全に一致させること。
- **プレビューの After 切替挙動**: 既存の清書設定変更時と同じ After プレビュー切替フロー（`427950e` の規約）に合わせ、変更がすぐ視覚確認できるようにすること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` および `make e2e-app` が全緑で通る
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
