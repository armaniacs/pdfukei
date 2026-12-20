# PBI: Tauri GUI 文字濃度補正（「文字を濃くする」チェックボックス・強さスライダー・Before/After 確認）

## ユーザーストーリー
デスクトップアプリで薄いスキャン PDF を読みやすく書き出したい利用者として、「スキャン清書」の詳細設定で「文字を濃くする」をオンにし、強さをスライダーで調整しながら After プレビューで濃さを確認したい、なぜなら CLI オプションを覚えずに、仕上がりを見ながら納得できる濃さで保存したいから

## 優先度
- 順位: 02 / 02
- RICEスコア: 7.2（Reach=8 / Impact=2 / Confidence=0.9 / Effort=2）
- 根拠: PBI-04 で確定したコア・CLI・JSON 契約を薄い Tauri ラッパーとゼロビルド GUI へ接続し、プレビューで確認しながら使える体験を完成させる（I4 / I5 / I6 遵守）。依存関係により PBI-04 の後に着手する

## ビジネス価値
- 強さを変えるたびに After プレビューで読みやすさを確認でき、濃くしすぎ・薄すぎの試行錯誤が 1 画面で終わる
- 測定方法: DOM 非依存 ES Module 単体テスト（`gui/tests/*.test.mjs`）、GUI バックエンド変換テスト（`gui/src-tauri/src/main.rs`）、投機実行キャッシュ指紋テスト（`tests/integration/speculative.rs`）、`make ci` および `make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 詳細設定で文字を濃くし、After プレビューで確認できる
  Given 文字の薄いスキャン PDF をアプリに読み込んでいる
  When  「スキャン清書」の詳細設定で「文字を濃くする」をオンにし、強さスライダーを動かす
  Then  After プレビューの文字が濃くなり、強さに応じて見た目が変わる
  And   そのまま分割を実行すると、プレビューと同じ濃さで出力 PDF に反映される

Scenario: 設定変更で投機実行が作り直される
  Given 投機実行（バックグラウンド先読み）が進行中である
  When  「文字を濃くする」の切り替えまたは強さを変更する
  Then  旧ジョブがキャンセルされ、新しい設定で先読みが再開される

Scenario: 旧バージョンの保存設定 JSON を読み込んでも既定値が安全に補完される
  Given darkenInk および inkStrength が存在しない旧バージョンの localStorage 設定 JSON が保存されている
  When  アプリを起動して設定を読み込む
  Then  エラーにならず darkenInk = false・inkStrength = 0.5 が補完され、既存の分割・清書・OCR 設定も維持される
```

## 受け入れ基準
- [x] `gui/src-tauri/src/main.rs` の `GuiCleanOptions` に `darkenInk` / `inkStrength`（`#[serde(default)]`、範囲外は拒否）を追加し、`to_core` でコアの `CleanOptions` へ変換する（重複ロジックなし、I5 維持）
- [x] `gui/dist/settings.js` の `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` に `darkenInk: false`・`inkStrength: 0.5`（0.0 から 1.0 へクランプ）を追加し、旧設定 JSON を補完する
- [x] `gui/dist/{index.html,app.js}` の「清書詳細設定」に「文字を濃くする」チェックボックスと強さスライダーを追加する。オンのときだけスライダーを有効にし、変更時に既存の `変更あり` バッジを点灯させる
- [x] 設定変更で `render_cleaned_page_preview` の After プレビューが更新され、`cancelSpeculativeJob` / `scheduleSpeculativeJob` で投機実行が作り直される
- [x] `tests/integration/speculative.rs` で `darken_ink`・`ink_strength` の変更が `SpeculativeKey`（`preview_digest` / `options_digest`）を変えることを確認する
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルドおよびスモーク起動検証

### 統合テスト
- `gui/src-tauri/src/main.rs` テスト: `GuiCleanOptions` の `darkenInk` / `inkStrength` 変換パリティ、範囲外・NaN の拒否、旧 JSON のデシリアライズ既定値
- `tests/integration/speculative.rs`: `darken_ink` / `ink_strength` 変更時の指紋変化

### 単体テスト
- `gui/tests/settings.test.mjs`: 旧 JSON からの補完、不正値フォールバック、強さのクランプ、保存ラウンドトリップ
- `gui/tests/clean_controls.test.mjs`: バックエンドへ渡すペイロードに `darkenInk` / `inkStrength` が含まれること

## 実装アプローチ
- **Outside-In**: まず `gui/src-tauri/src/main.rs` の変換テストと `gui/tests/settings.test.mjs` を失敗状態で追加し、次に `settings.js` → Tauri IPC → HTML/`app.js` の順に実装する
- **Red-Green-Refactor**: 新規ロジックは設定のサニタイズと変換に限り、プレビュー生成は既存の `render_cleaned_page_preview` を再利用する

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [2026-12-19-04-feat-ink-contrast-core-and-cli.md](2026-12-19-04-feat-ink-contrast-core-and-cli.md)（PBI-04）完了後に着手。
- テスタビリティ: `Makefile` の `check:` が `gui/dist/*.js` と `gui/tests/*.test.mjs` をグロブで自動実行するため、新規テストは追加するだけで自動ゲートに入る。
- 非機能要件: `gui/package.json` やバンドラを導入しない（`tests/guards/architecture_guard.rs` I4 厳守）。`docs/guide.html` と `docs/en/guide.html` の `id` 属性を一致させる（`tests/guards/docs_site.rs`）。

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "whitenStrength\|optCleanWhitenStrength\|GuiCleanOptions" gui/
```
確認済み事実:
- `gui/dist/settings.js` の `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` に白地化の設定がある。
- `gui/dist/app.js` の `applyCleanOptionsToDom` / `readCleanOptionsFromDom` が清書設定の DOM 同期を担う。
- `gui/src-tauri/src/main.rs` の `GuiCleanOptions` が `to_core` でコアへ変換する。

### 実装手順
1. `gui/src-tauri/src/main.rs`・`gui/tests/settings.test.mjs`・`tests/integration/speculative.rs` に失敗テストを追加する
2. `GuiCleanOptions` を拡張し、バックエンドテストと投機実行テストをグリーンにする
3. `settings.js` を実装し、`index.html` / `app.js` に「文字を濃くする」とスライダーを組み込む
4. `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci` および `make e2e-app` を通す

### 落とし穴
- **`GuiCleanOptions` のリテラル漏れ**: フィールド追加で、テスト内の構造体リテラルがすべてコンパイルエラーになる。`default` を使って更新すること。
- **スライダーの更新頻度**: `input` イベントのたびにプレビューを再生成すると重い。既存の白地化スライダーと同じデバウンスに揃えること。
- **ゼロビルド・バンドラ禁止**: `gui/package.json` を追加すると `architecture_guard.rs` が失敗する。
- **`docs_site.rs` の日英一致**: `docs/guide.html` と `docs/en/guide.html` の `id` 属性を同期すること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` および `make e2e-app` が全緑で通る
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
