# PBI: Tauri GUI 湾曲補正統合（青い曲面メッシュ手動調整・Before/After プレビュー・投機実行連携）

## ユーザーストーリー
デスクトップアプリから見開き書籍や撮影写真の PDF を仕上げたい利用者として、サイドバーのチェックボックスで湾曲補正を自動有効化し、プレビューで仕上がりを確認しながら自動推定が外れたページだけ ScanTailor 風の青い格子メッシュ（赤い制御点ドラッグ＋奥行きスライダ）で手直ししたい、なぜなら複雑な座標文字列を CLI で書くことなく視覚的に納得いくまで微調整し、設定変更中も軽快なプレビューと保存を行いたいから

## 優先度
- 順位: 04 / 04
- RICEスコア: 5.1（Reach=8 / Impact=3 / Confidence=0.85 / Effort=4）
- 根拠: PBI-31 / 32 で確定したコア・自動推定・CLI 契約を薄い GUI ラッパー＋直感的な青い曲面メッシュエディタとして届け、既存のスキャン清書 UI および投機実行キャッシュと統合する（CLI-first I5/I6 遵守）

## ビジネス価値
- CLI を知らない利用者でも「ワンクリック自動湾曲補正＋外れたページだけ青い格子ドラッグ調整」という ScanTailor 相当の体験を単一アプリ内で完結できる
- 測定方法: 設定後方互換マイグレーション、メッシュ補間・クランプ・CLI 等価変換、GUI↔コア DTO 変換、1 ページ推定メッシュ＆After プレビュー IPC、および `dewarp` 変更時の投機キャッシュ指紋・キャンセルがすべて自動テストで検証されること

## BDD受け入れシナリオ

```gherkin
Scenario: サイドバーで湾曲補正を有効化して自動補正・設定永続化できる
  Given アプリにスキャンまたは撮影 PDF をドロップし、サイドバー「スキャン清書」で「湾曲を補正する」をオンにしている
  When  「分割を実行」を押す
  Then  CLI と同じコア CleanOptions（dewarp = true）で湾曲補正済み PDF が保存され、再起動後も設定が復元される

Scenario: 自動推定が外れたページだけプレビュー上で青い曲面メッシュの制御点をドラッグ修正できる
  Given 湾曲補正有効時にプレビューを開き、対象出力ページに自動推定された青い格子メッシュと赤い制御点が表示されている
  When  Before 表示で制御点をドラッグ調整（または奥行きスライダ変更・ページ別オフ切替・リセット）して After 表示へ切り替える
  Then  その出力ページだけに手動メッシュ上書きが記録され、単頁 After プレビューと最終出力 PDF の両方に即座に反映される

Scenario: 旧バージョンの保存設定を読み込んでもエラーにならず安全に既定値が補完される
  Given 湾曲補正設定が存在しない旧バージョン形式の localStorage 設定 JSON が保存されている
  When  アプリを起動して設定を読み込む
  Then  dewarp = false と既定の奥行き係数が安全に補完され、既存の分割・清書・OCR 設定も維持される
```

## 受け入れ基準
- [x] `gui/src-tauri/src/main.rs` に以下を実装し、重複ロジックを持たずコア `pdfukei` クレートを呼び出す（I5 維持）:
  - `GuiCleanOptions`・`GuiCleanPageOverride` へ湾曲補正フィールド（`dewarp`, `dewarpDepth`, `dewarpMode`, `dewarpMesh`）を追加し、コア `CleanOptions` へ厳密変換する
  - 選択中の 1 出力ページに対する自動推定メッシュ（および曲率・状態）を返す軽量 IPC コマンドを追加する
  - 既存の `render_cleaned_page_preview` が手動/自動の湾曲補正を含む After PNG を 1 ページ単位で返却する
- [x] `gui/dist/settings.js` の `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` に後方互換の `dewarp` / `dewarpDepth` を追加する
- [x] `gui/dist/dewarp_mesh.js`（DOM 非依存の純粋 ES Module）を新設し、上下 3 次スプライン補間・青い格子メッシュ線分生成・赤い制御点ドラッグの境界クランプ（`[0..1]` 範囲・上下曲線非交差）・CLI `--dewarp-mesh` 文字列変換を実装する（バンドラ不使用 I4 維持）
- [x] `gui/dist/{clean_controls.js,index.html,styles.css,app.js}` に以下を実装する:
  - 左サイドバー「スキャン清書」に「湾曲を補正する（ノド湾曲・撮影歪み）」チェック＋詳細設定に奥行き係数スライダ
  - プレビュー上に SVG 青い格子メッシュ＋ドラッグ可能な赤い制御点（上下曲線制御点・4 隅）＋出力ページ別 `自動 / 手動 / オフ` 切替＋リセットボタン
  - Before（メッシュ編集）↔ After（展開結果確認）切替と 2 分割ページ時の出力ページ切替連携
- [x] `src/speculative.rs` の指紋（`preview_digest` / `options_digest`）・300ms デバウンス再スケジュール・ページ境界キャンセル・LRU 256 MiB 上限と整合させ、`dewarp` 設定や手動メッシュ変更時に旧投機ジョブが協調キャンセル・破棄されることを確認する
- [x] `gui/tests/dewarp_mesh.test.mjs` を新設し、`gui/tests/{settings,clean_controls,speculative}.test.mjs` と `tests/speculative.rs` を拡張、`Makefile` の `check:` ターゲットへ `node --check gui/dist/dewarp_mesh.js` と `node --test gui/tests/dewarp_mesh.test.mjs` を追加する
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci`（`e2e-gui` 含む）が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `./scripts/e2e-gui.sh` による macOS アプリバンドル起動・スモーク検証および `node --check` 構文検証。

### 統合テスト
- `gui/src-tauri/src/main.rs` テスト: `GuiCleanOptions` / `GuiCleanPageOverride` ↔ コア `CleanOptions` 変換パリティ、不正メッシュ座標・範囲外奥行き値の拒否、1 ページ推定メッシュ IPC ＆ `render_cleaned_page_preview` での湾曲展開 After PNG 返却テスト。
- `tests/speculative.rs`: `dewarp` 有効化・手動メッシュ上書き変更時に `SpeculativeKey`（`preview_digest` / `options_digest`）が変化し、進行中ジョブがキャンセルされ正しい新結果へ切り替わることを検証。

### 単体テスト
- `gui/tests/dewarp_mesh.test.mjs`: 3 次スプライン格子点生成、上下曲線非交差クランプ、4 隅/曲線点ドラッグ、`--dewarp-mesh` CLI 引数等価変換、不正入力の安全フォールバック。
- `gui/tests/settings.test.mjs`: 旧バージョン JSON からの `dewarp` / `dewarpDepth` マイグレーション補完・範囲クランプ・ラウンドトリップ保存テスト。
- `gui/tests/clean_controls.test.mjs`: 出力ページ単位の `dewarp` モード/メッシュ保存・リセット・ページ削除（`pruneCleanState`）・ファイル削除（`removeFileCleanState`）テスト。

## 実装アプローチ
- **Outside-In**: まず Tauri バックエンド DTO 変換失敗テストと `gui/tests/dewarp_mesh.test.mjs` を失敗状態で書き、次に純粋 ES Module（`dewarp_mesh.js`, `clean_controls.js`, `settings.js`）→ Tauri IPC → SVG オーバーレイ UI の順に実装する
- **Red-Green-Refactor**: メッシュ描画用のスプライン計算と座標変換を DOM から完全分離した純粋関数に保ち、`node --test` で高速に検証できるようにする

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-31（円筒曲面モデル・手動メッシュ型）および PBI-32（自動曲線推定）完了後に着手。
- テスタビリティ: GUI 状態・メッシュ幾何ロジックは DOM 非依存の ES Module として分離し、`Makefile` の `make check` で毎回自動実行する。
- 非機能要件: `gui/package.json` やフロントエンドバンドラを一切導入しない（`tests/architecture_guard.rs` I4 厳守）。ドラッグ中の中間フレームごとにバックエンド IPC を連打せず、`pointerup` 確定時に再スケジュール・単頁プレビュー更新する。**ScanTailor ソースコード（GPLv3）の流用・移植禁止（数学モデル・論文原理に基づく Apache-2.0 完全クリーンルーム実装）**。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（湾曲補正 UI は未実装）
grep -rn "DEFAULT_CLEAN_OPTIONS\|render_cleaned_page_preview\|cleanOverridesToCliArgs" gui/
```
確認済み事実:
- `gui/dist/settings.js` に `DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions` があり、後方互換マイグレーションテストが `gui/tests/settings.test.mjs` にある。
- `gui/dist/clean_controls.js` に 1-based 出力ページ管理（`outputPagesForInputPage`, `normalizeSelectedOutputPage`, `cleanOverridesToCliArgs`, `toCleanBackendPayload`）と、ファイル削除時クリーンアップ（`removeFileCleanState`, `pruneCleanState`）がある。
- `gui/src-tauri/src/main.rs` に `GuiCleanOptions`・`render_cleaned_page_preview` があり、既存の `pdfukei::preview::render_cleaned_page_preview_png` を呼んでいる。

### 実装手順
1. `gui/tests/dewarp_mesh.test.mjs`（新規）・`gui/tests/{settings,clean_controls,speculative}.test.mjs`・`gui/src-tauri/src/main.rs`・`tests/speculative.rs` に失敗テストを追加する
2. `gui/src-tauri/src/main.rs` に `GuiCleanOptions` 拡張・1 ページ推定メッシュ IPC・`render_cleaned_page_preview` 連携を実装し、`src/speculative.rs` の指紋整合を確認する
3. `gui/dist/dewarp_mesh.js`・`gui/dist/settings.js`・`gui/dist/clean_controls.js` を実装し、`index.html`・`styles.css`・`app.js` にサイドバー項目と SVG 青い格子メッシュオーバーレイを組み込む
4. `Makefile` の `check:` へ `dewarp_mesh.js` と `dewarp_mesh.test.mjs` を追加し、`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新して `make ci` を通す

### 落とし穴
- **座標系と 2 分割ページ**: メッシュ座標は Step 2 出力ページの Before 表示空間 `[0.0, 1.0] × [0.0, 1.0]`（左上原点）で管理すること。見開き 2 分割ページの編集時は、既存の出力ページ切替（左ページ/右ページ選択）と同期させ、左右独立のメッシュを保持すること。
- **制御点ドラッグの応答性**: `pointermove` 中はブラウザ側の SVG 青い格子だけ 60fps で再描画し、重い Rust IPC（単頁 After プレビューや投機再スケジュール）は `pointerup` 後に 1 回だけ発行すること。
- **`Makefile` の登録漏れ**: 新規 `gui/dist/*.js` と `gui/tests/*.test.mjs` を追加したら `Makefile` の `check:` ターゲットに追加し忘れないこと。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `Makefile` の `check` に新規 JS 構文チェック・単体テストが組み込まれ、`make ci`（`e2e-gui` 含む）が全パスする
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了

## 実施記録（2026-12-19）
- **フロントエンド（ゼロビルド ES Module）**:
  - `gui/dist/dewarp_mesh.js`（新規・DOM 非依存純粋モジュール）: 単調 3 次 Hermite 補間（PCHIP）、青い格子線分生成、制御点ドラッグの `[0,1]^2`・上下非交差・隣接点順序クランプ、バックエンド DTO（`topPts` / `bottomPts` / `depthPerception`）と CLI `--dewarp-mesh` 文字列の相互変換、2 分割ハーフのオーバーレイ矩形。`gui/tests/dewarp_mesh.test.mjs` で 9 テスト。
  - `gui/dist/settings.js`: `DEFAULT_CLEAN_OPTIONS` に `dewarp=false` / `dewarpDepth=2.0` を追加し、`sanitizeCleanOptions` で深度を `[0.5, 5.0]` にクランプ。旧設定 JSON は既定値で後方互換補完。
  - `gui/dist/clean_controls.js`: `dewarpModePages`（`auto` / `off`）と `dewarpMeshes` をページ単位状態へ追加し、モードと手動メッシュを排他管理。`toCleanBackendPayload` が `dewarpMode` / `dewarpMesh` を、`cleanOverridesToCliArgs` が `--dewarp-pages` / `--dewarp-mesh` を、`cleanOptionsToCliArgs` が `--dewarp` / `--dewarp-depth` を出力。clone / prune / remove も同期。
  - `gui/dist/{index.html,styles.css,app.js}`: サイドバーの湾曲チェック＋奥行きスライダ、プレビュー上の SVG 青い格子＋赤い制御点（上下曲線・四隅）、出力ページ別 自動 / 手動 / オフ、リセット、Before / After 連携、2 分割時の出力ページセレクタ同期とハーフ領域クリップ。ドラッグ中は `requestAnimationFrame` で SVG のみ再描画し、`pointerup` で 1 回だけメッシュ確定 → プレビュー更新＋投機再スケジュール。
- **Tauri バックエンド・コア共有**:
  - `gui/src-tauri/src/main.rs`: `GuiCleanOptions`（`dewarp` / `dewarpDepth`）・`GuiCleanPageOverride`（`dewarpMode` / `dewarpMesh`）・`GuiDewarpMesh` をコア `CleanOptions` / `PageCleanOverride` / `DewarpMesh` へ厳密変換。軽量 IPC `estimate_dewarp_mesh` を追加し、1 出力ページの推定メッシュ・曲率・状態のみ返却。`render_cleaned_page_preview` は既存の単一ページ経路で湾曲 After PNG を返却。
  - `src/preview.rs`: `PageDewarpInfo` と `estimate_cleaned_page_dewarp(_bytes)` を追加し、PBI-32 の `resolve_dewarp_for_pages` を再利用（重複ロジックなし・I5 維持）。
- **投機実行・テスト**:
  - `tests/integration/speculative.rs`: `--dewarp` 有効化・手動メッシュ/深度変更で `preview_digest` / `options_digest` が変化し、新キー投入時に旧ジョブが協調キャンセルされることを検証。
  - `gui/tests/speculative.test.mjs`: ドラッグ中の IPC 呼び出しゼロ（rAF 再描画のみ）・`pointerup` でのみ確定/再スケジュールされる契約を固定。
- **ドキュメント**: `docs/guide.html` / `docs/en/guide.html` に `dewarp-editor` 節を追加（JA/EN 同 id）、`CHANGELOG.md` を更新。
- **検証結果**:
  - `RUSTC_WRAPPER="" make ci`: 全緑（JS 98 テスト・Rust 556 テスト、`fmt` / `clippy -D warnings` / `docs_site` JA/EN パリティ含む）。
  - `RUSTC_WRAPPER="" make e2e-app`: macOS `.app` バンドル生成＋`scripts/e2e-gui.sh` スモーク検証パス。
  - `Makefile`: 既存の `gui/dist/*.js` 構文チェックと `gui/tests/*.test.mjs` グロブが新規ファイルを自動対象にするため追加変更なし。
