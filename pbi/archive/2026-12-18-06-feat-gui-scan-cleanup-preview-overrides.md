# PBI: Tauri GUI 統合（スキャン清書設定・Before/After プレビュー・失敗ページ簡易調整）

## ユーザーストーリー
デスクトップアプリから直感的にスキャン過去問 PDF を清書したい利用者として、サイドバーのチェックボックスで「無劣化清書」「背景白地化」を有効化し、Before/After プレビューで仕上がりを確認しつつ、自動判定が外れたページだけ回転や版面枠（4 辺ドラッグ）・白地化モードを手直ししたい、なぜならコマンドを暗記せずに高品質な清書と最終調整を行いたいから

## 優先度
- 順位: 06 / 07
- RICEスコア: 5.1（Reach=8 / Impact=3 / Confidence=0.85 / Effort=4）
- 根拠: PBI-03〜05 で確定したコア・CLI 契約をそのまま呼び出す薄い GUI ラッパーとして、一般ユーザーへスキャン清書体験を届ける（CLI-first I5/I6 遵守）

## ビジネス価値
- CLI を知らない GUI 利用者でも、ドロップ操作＋チェックボックスだけで黒枠カット・傾き補正・背景白地化と目視チェック・個別修正が完結する
- 測定方法: GUI 設定永続化（後方互換）・CLI との設定変換等価性・Before/After プレビュー描画・ページ上書き状態管理が自動テスト（Rust バックエンド＋Node JS 単体＋GUI バンドル確認）で検証されること

## BDD受け入れシナリオ

```gherkin
Scenario: サイドバーから無劣化清書・背景白地化を有効化して一括処理できる
  Given アプリにスキャン PDF をドロップし、サイドバーで「黒枠・傾き・余白を整える（無劣化）」と「背景を白地化する」を有効にしている
  When  「分割を実行」を押す
  Then  CLI と同じコア設定（CleanOptions）が渡されて清書済み PDF が保存され、再起動後も設定が復元される

Scenario: Before / After プレビューを確認し、外れたページだけ手動調整できる
  Given プレビュー画面で After 表示に切り替え、3 ページ目の版面枠がわずかに狭いまたは回転がズレていることを確認した
  When  プレビュー上で 90 度回転または版面枠の 4 辺をドラッグ調整し、必要ならこのページの白地化モードを「自動」から「オフ」に切り替える
  Then  そのページだけに手動上書きが記録され、再プレビューおよび実行結果に反映される

Scenario: 旧バージョンの保存設定を読み込んでもエラーにならない
  Given スキャン清書機能がなかった旧バージョン形式の localStorage 設定が保存されている
  When  アプリを起動して設定を読み込む
  Then  既定の清書設定（すべてオフ・強さ 0.5・自動モード）が安全に補完され、既存の分割設定も維持される
```

## 受け入れ基準
- [x] `gui/src-tauri/src/main.rs` に清書オプション DTO（`GuiCleanOptions`, `GuiCleanPageOverride`）と `render_cleaned_page_preview` IPC コマンドを追加し、`pdfukei` コアの `CleanOptions` へ変換して重複ロジックを持たない（`tests/architecture_guard.rs` I5 維持）
- [x] `gui/dist/settings.js` に後方互換の `clean` 設定スキーマと厳密な範囲サニタイズ（`whitenStrength ∈ [0, 1]`, `cleanDpi ∈ [72, 600]`, enum 検証）を追加する
- [x] `gui/dist/clean_controls.js`（純粋 ES Module）および `gui/dist/{index.html,styles.css,app.js}` に以下を実装する（バンドラ不使用・I4 維持）:
  - 左サイドバー「スキャン清書」セクション（無劣化チェック・白地化チェック・展開式詳細設定：`autoRotate`, `adaptiveGutter`, `marginMode`, `whitenStrength`, `cleanMode`, `despeckle`, `cleanDpi`）
  - プレビューヘッダの Before / After 切替トグル
  - 対象ページだけの簡易上書き UI（90° 左右回転、版面枠 4 辺ドラッグ＋リセット、Layer 1 オン/オフ、Layer 2 モード `既定/auto/gray/mono/オフ`）
- [x] GUI の全清書操作が PBI-02〜05 の CLI フラグと 1 対 1 対応している
- [x] `gui/tests/` に `clean_controls.test.mjs` および `settings.test.mjs` 拡張テストを追加し、`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新して `make ci`（`e2e-gui` 含む）が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `./scripts/e2e-gui.sh` による macOS アプリバンドル起動・スモーク検証および `node --check` 構文検証。

### 統合テスト
- `gui/src-tauri/src/main.rs` 単体/統合テストで `GuiCleanOptions` / `GuiCleanPageOverride` からコア `CleanOptions` への変換パリティ、不正パラメータ拒否、および `render_cleaned_page_preview`（合成 PDF に対する After PNG 返却）を検証する。

### 単体テスト
- `gui/tests/settings.test.mjs`: 旧設定 JSON からのマイグレーション補完・範囲外値クランプ・ラウンドトリップ保存テスト。
- `gui/tests/clean_controls.test.mjs`: 版面枠 4 辺ドラッグ座標のクランプ・最小サイズ `0.05` 保証・回転正規化・ページ削除/リセット時の状態クリーンアップテスト。

## 実装アプローチ
- **Outside-In**: バックエンド IPC 契約テストと JS 状態管理テスト（`clean_controls.test.mjs` / `settings.test.mjs`）を先に失敗状態で書き、次に Tauri コマンド・Vanilla ES Modules UI・CSS を実装する
- **Red-Green-Refactor**: プレビュー座標（画像表示 px ↔ 正規化 `[0, 1]` 版面枠）変換を純粋関数に保ち、テスト可能にする

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-03, PBI-04, PBI-05（CLI・コア清書機能の全実装）完了後に着手。詳細設計 Section 2.3, 3.2, 5.2, 6.1 を参照
- テスタビリティ: GUI 状態ロジックは DOM 非依存の ES Module として分離し、`node --test` で高速に自動テストする
- 非機能要件: `gui/package.json` やバンドラを一切置かない（`tests/architecture_guard.rs` I4 厳守）

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "DEFAULT_OPTIONS\|render_page_preview" gui/
```
確認済み事実: `gui/dist/settings.js` の `DEFAULT_OPTIONS` と `sanitizeOptions` に既存の設定永続化パターンがあり、`gui/tests/settings.test.mjs` と `gui/tests/sidebar_ux.test.mjs` が `Makefile` の `make check` で自動実行される。新規テスト `.mjs` を追加したら `Makefile` の `check:` ターゲットにも忘れず追加すること。

### 実装手順
1. `gui/tests/settings.test.mjs` と新規 `gui/tests/clean_controls.test.mjs` に失敗テスト、`gui/src-tauri/src/main.rs` に DTO 変換失敗テストを追加する
2. `gui/src-tauri/src/main.rs` に `GuiCleanOptions` 変換と `render_cleaned_page_preview`（および `inspect_pdf_file` の `clean` 検査連携）を実装する
3. `gui/dist/settings.js`・`gui/dist/clean_controls.js` を実装し、`index.html`・`styles.css`・`app.js` へサイドバー設定・Before/After 切替・4 辺ドラッグ枠 UI を組み込む
4. `Makefile` の `check` へ新規 `.test.mjs` を登録し、`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新して `make ci` を実行する

### 落とし穴
- `render_cleaned_page_preview` は 1 ページ分のプレビュー確認のためにドキュメント全ページをエンコードしないこと（対象ページ＋`KeepSize` 計算に必要な軽量ページ寸法取得だけで高速に描画すること）
- ドラッグ版面枠の座標系は表示画像左上原点 `[0.0, 1.0]` であり、PDF 下原点ではない。コア `NormalizedRect` の規約と一致させること

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `Makefile` の `check` に新規 JS テストが組み込まれ、`make ci`（`e2e-gui` 含む）が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
