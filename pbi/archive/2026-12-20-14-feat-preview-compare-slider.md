# PBI: GUI プレビューの清書前後スライダー比較（Before / 比較 / After の3モード）

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンドで実装・`RUSTC_WRAPPER="" make ci` 746 tests green・`make e2e-app` green）

## ユーザーストーリー
デスクトップアプリでスキャン PDF の清書結果を調整したい利用者として、選択中出力ページの清書前後を1枚のステージ上に重ね、ドラッグ可能なスライダーで左右に開示して見比べたい、なぜなら白地化・文字濃化・写真/図版保護の効き目を Before と After の往復なしで同じ位置のまま確認でき、調整の手間と見落としを減らせるから

## 優先度
- 順位: GUI プレビュー体験改善（PBI-06 / PBI-10 の次）。**実装は `pdfukei` 0.10.0 以降**（オーナー決定 2026-12-20）
- RICE スコア: 5.4（Reach=9 / Impact=2 / Confidence=0.9 / Effort=3.0）
- 根拠: 清書調整は GUI の主要操作であり、Before ↔ After の往復と形状の不一致（見開き入力 vs 分割・回転・湾曲後の出力）が比較を難しくしている。同一出力ページで Layer2 のみ切り替える共通ジオメトリ方式なら、既存のプレビュー基盤を再利用して低リスクに価値を出せる。

## ビジネス価値
- 清書前後を同一形状・同一位置でスライダー比較でき、白地化・文字濃化・デスペックル・文字明瞭化（PBI-15 `--enhance-text`）・グレー/モノ化の効果を直感的に確認できる
- 既存の Before（編集可）と After（2ページカード・カード選択）を残したまま3モード化するため、既存の分割・版面・湾曲編集の操作感を壊さない
- 2分割ページでも選択中出力ページを切り替えて比較でき、片面ごとの清書設定変更がスライダーに即反映される
- 測定方法: Rust 単体／統合テスト（`pre_layer2_comparison_options` のレイヤ境界、Before/After 寸法一致、比較描画）、Tauri バックエンドテスト、Node 単体／DOM 契約テスト、`make ci`、`make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 比較モードで選択中出力ページの清書前後をスライダーで比較できる
  Given 分割・回転・湾曲・白地化・文字濃化・文字明瞭化が有効なスキャン PDF を読み込み、比較対象ページを表示している
  When  プレビューモードを「比較」に切り替える
  Then  ステージには選択中出力ページの Before（Layer2トーンOFF・共通ジオメトリ適用済み）と After（フル清書）が完全に同じ形状で重なり、左に Before・右に After が表示される
  And  中央のスライダーは初期位置 50% で、ドラッグまたはキーボード操作で境界を左右に動かすと、左側は清書前、右側は清書後の画素が同じ位置で切り替わって見える

Scenario: 2分割ページでは出力ページセレクタの選択に応じて比較対象が切り替わる
  Given 見開き2分割ページで比較モードを表示している
  When  出力ページセレクタで別の出力ページを選ぶ
  Then  比較ステージは選んだ出力ページの Before / After ペアに再取得・差し替えされ、スライダー位置は維持される

Scenario: 清書設定を変更すると比較モードへ自動で切り替わり効果が反映される
  Given プレビューが Before または After を表示している
  When  サイドバーで白地化・文字濃化・清書モード・保護などの清書オプションを変更する
  Then  プレビューモードは「比較」に切り替わり、変更後の Before / After ペアが表示される
  And  既に比較モードの場合はモードを変えずに選択中出力ページの比較が更新される

Scenario: 比較モードは閲覧専用で既存の編集モードを壊さない
  Given 比較モードを表示している
  When  プレビュー上をドラッグする、または Before / After へ切り替える
  Then  比較モードではドラッグがスライダー操作になり、分割線・削除マスク・版面枠・湾曲ハンドルは表示されず、手のひらパンツールも無効化される
  And  Before では従来どおり分割線・版面枠・湾曲ハンドルを編集でき、After では従来どおり2ページカードとカード選択ができる

Scenario: 比較中でもフィット・実寸・拡大と高解像度差し替えが利用できる
  Given 比較モードで比較画像が表示されている
  When  ズームバーの実寸や拡大を押して表示幅が画像の等倍を超える
  Then  Before / After の両画像が解像度段階に応じて差し替わり、ページ枠サイズと比較位置・スクロール位置は保たれる
  And  取得中にページやモードやオプションを変更しても、古い応答で現在の表示が上書きされない

Scenario: Layer2が無効なページ・エラー時でも安全に表示が維持される
  Given Layer2の白地化・文字濃化・文字明瞭化・デスペックルが無効で、Layer1や湾曲のみ有効なページがある
  When  比較モードを表示する
  Then  Before と After は同一内容・同一寸法で表示され、エラーにならない
  When  比較用プレビューの描画が失敗する、または0ページ・範囲外ページを要求する
  Then  エラーがログされ、既存のプレビュー失敗表示へフォールバックしてアプリは落ちない
```

## 受け入れ基準
- [x] **比較対象のレイヤ境界（Rustコア `src/preview.rs`）**:
  - `pre_layer2_comparison_options(&SplitOptions) -> SplitOptions` を追加し、元のオプションを変更しない
  - Before 用では `clean.whiten` / `clean.darken_ink` / `clean.despeckle` / `clean.enhance_text` を `false`、`clean.mode` を `CleanMode::Auto` にし、`clean.page_overrides[*].mode` が `Auto | Gray | Mono` のときのみ `None` に戻す
  - 分割に関わる `SplitOptions` 全般、`clean.auto_rotate` / `adaptive_gutter` / `rotate_pages` / `deskew` / `crop_border` / `unify_margins` / `margin_mode` / `dewarp` / `dewarp_depth`、ページ別の `content_box` / `dewarp_mesh` / `dewarp_mode` / `no_clean` / `Off` は保持する（`is_layer2_enabled()` が dewarp を含むため、Before でも湾曲補正のジオメトリを適用する）。`enhance_strength` / `whiten_strength` / `ink_strength` は保持してよい（`enhance_text = false` により未適用）
- [x] **比較プレビューAPI（Rustコア）**:
  - `RenderedComparisonPreview { before: RenderedPreview, after: RenderedPreview }` を追加
  - `render_cleaned_comparison_page_preview_png` と `_png_bytes` を追加し、`0` ページは `ZeroPageNumber`、範囲外は `PageOutOfRange`、`options.validate()` 適用、既存の `render_cleaned_page_preview_png_bytes` を Before/After で再利用する
  - Before / After の `width` / `height` / `width_pt` / `height_pt` が一致しない場合は `PdfukeiError::VisualRender` でエラーにする
  - 既存の `render_cleaned_page_preview_png` / `render_cleaned_pages_preview_png` 等の出力・挙動は変更しない
- [x] **Tauriバックエンド**:
  - `ComparisonPreviewResponse { page_number, before: PreviewResponse, after: PreviewResponse }`（camelCase）と `render_cleaned_comparison_preview` コマンドを追加し、`generate_handler!` に登録する
  - 既存の `GuiSplitOptions` / `page_overrides` / `GuiCleanFileOverrides` 変換とエラー日本語化を再利用し、`spawn_blocking` で実行する
  - 既存の `render_cleaned_page_preview` / `render_cleaned_pages_preview` の契約は不変
- [x] **DOM非依存ヘルパー（ゼロビルドGUI `I4` 維持）**:
  - `gui/dist/preview_view.js` に `clampComparisonPercent(value, fallback = 50)` を追加し、`null` / `undefined` / 空文字 / `NaN` / `Infinity` は `fallback`、範囲外は 0〜100 にクランプする
- [x] **3モードUIと比較ステージ（`gui/dist/index.html` / `styles.css` / `app.js`）**:
  - `#preview-mode-group` を `Before | 比較 | After` の3択に拡張し、既定は `Before` のまま
  - `#comparison-wrap`（`#comparison-before` / `#comparison-after` / Before・Afterバッジ / `#comparison-range` / `#comparison-divider`）を `#preview-canvas-wrap` 内に追加し、比較モード時のみ表示する
  - `#comparison-range` は `min=0 max=100 step=1 value=50`、`aria-label="Before/After 比較スライダー"` を持ち、ドラッグ・キーボードで `--compare-pos` と画像の `clip-path: inset(0 0 0 var(--compare-pos))` を更新する
  - 比較中は分割オーバーレイ・削除マスク・版面枠・湾曲ハンドルを非表示にし、手のひらパンと Space 一時パンを無効化する。ズームボタン・フィット・ホイールスクロールは維持する
  - `Before` の編集機能と `After` の2ページカード・カード選択・読み取り専用オーバーレイは既存どおり動作する
- [x] **比較の取得・キャッシュ・高解像度・競合制御**:
  - 比較キャッシュキーにパス・入力ページ・出力ページ・清書署名・解像度バケットを含め、`state.previewCache` の既存 `${path}::` クリアと整合させる
  - `loadCurrentPagePreview` の比較分岐でキャッシュヒットは即表示、未命中は `render_cleaned_comparison_preview` を呼び、`previewRequestSeq`・選択パス・ページ・モード照合で古い応答を破棄する
  - 手動ズームの高解像度化は比較用コマンドを 180ms デバウンスで呼び、Before / After 両画像・ページ寸法を更新する
  - 比較位置（`state.previewComparePos`、既定50）は同一ファイル内のページ・出力ページ・モード切替では保持し、新規ファイル選択・クリア時は50へリセットする
  - `ensureAfterPreviewForCleanEdit` を `ensureComparisonPreviewForCleanEdit` に置き換え、清書オプション変更・強さスライダー・清書初期化時に比較モードへ自動切替する
- [x] **エラー・境界**:
  - Layer2無効ページで Before / After が同一でも正常表示する
  - 選択中出力ページが無い・削除ページ時は既存の Before フォールバックに従う
  - 比較描画失敗時は既存のプレビューエラー表示・ログへフォールバックし、比較用画像を残さない
- [x] **ドキュメント・品質ゲート**:
  - `README.md`（主な GUI 機能）・`docs/guide.html` / `docs/en/guide.html`（日英ID一致維持）・`CHANGELOG.md` を更新する
  - `make ci` と `make e2e-app` がすべて緑で通る（環境上 e2e-app が実行不能な場合は理由を記録）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`./scripts/e2e-gui.sh`）による macOS `.app` バンドルビルド・起動整合確認

### 統合テスト
- `src/preview.rs`:
  - 分割・白地化・文字濃化・回転・湾曲・Layer1を含む合成 PDF で `render_cleaned_comparison_page_preview_png_bytes` の Before/After が同一寸法・同一 pt 寸法を持ち、内容が異なること
  - 2分割の出力ページ1/2それぞれで対象ページが正しいこと
  - Layer2無効時に Before と After が同一画像になること
  - 0ページ・範囲外・不正オプションのエラー
- `gui/src-tauri/src/main.rs`:
  - `ComparisonPreviewResponse` のシリアライズ（`pageNumber` / `before` / `after`）とコマンド登録、オプション変換・エラー日本語化

### 単体テスト
- `src/preview.rs`: `pre_layer2_comparison_options` の解除対象・保持対象を全フィールドについて検証
- `gui/tests/preview_view.test.mjs`: `clampComparisonPercent` の境界値・不正値
- `gui/tests/preview_compare.test.mjs`（新規）: 3モードHTML、比較DOM/range属性/ARIA、clip-path CSS、focus-visible、`app.js` の比較表示・キャッシュ・高解像度・エラー・パン無効化・自動切替配線
- `gui/tests/sidebar_ux.test.mjs`: 清書オプション変更時の `ensureComparisonPreviewForCleanEdit` と `preview-mode="compare"` 自動切替へ更新
- 既存の `after_spread_preview.test.mjs` / `preview_zoom_dom.test.mjs` / `clean_controls.test.mjs` 等が回帰なくパスすること

## 実装アプローチ
- **Outside-In**: まず `src/preview.rs` の比較テスト、`gui/tests/preview_view.test.mjs`、`gui/tests/preview_compare.test.mjs`、`sidebar_ux.test.mjs` を失敗状態で追加し、Red を確認する
- **Red-Green-Refactor**: Rust コア（`pre_layer2_comparison_options` → 比較レンダリング）→ Tauri コマンド → `preview_view.js` → HTML/CSS → `app.js` の順に最小実装し、各段でテストをグリーンにしてから次へ進む
- **リファクタリング**: 既存 `render_cleaned_page_preview_png_bytes` の再利用を保ち、キャッシュキー・モード判定・オーバーレイ表示条件の重複を整理する

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（既存の `RenderedPreview` / `render_cleaned_page_preview_png_bytes` / `PreviewResponse` / `previewCache` / `previewRequestSeq` / `previewResolutionBucket` を再利用）
- 前提: PBI-06（ズーム・パン・高解像度化）および PBI-10（After 2ページカード表示）は `main` に取り込み済み（`d0c7ef6` 時点）
- テスタビリティ: 比較オプション派生と画像寸法一致を Rust テストで固定し、スライダーのクランプ・DOM構造・JS配線を Node テストで固定する。Tauri コマンドはレスポンス DTO・変換・登録をテストする
- 非機能要件: ゼロビルド GUI 維持（`gui/package.json`・バンドラ・`node_modules` 禁止、`tests/guards/architecture_guard.rs` I4）、CLI/GUI コア共有（I5）、純Rust（I3）、既定の無劣化分割不変（I1）。比較は選択中1ページのみを対象とし、キャッシュは解像度バケット付きで既存 `${path}::` プレフィックスによりクリアする

## 実装者向け注記

### 現状コードの確認（2026-12-20 main 復活時点）
```bash
# 既実装・既存API確認
grep -rn "preview-mode\|compare\|comparison\|Before\|After" gui/dist/
grep -rn "render_cleaned\|RenderedPreview\|preview" src/preview.rs gui/src-tauri/src/main.rs
# CLI --help（比較スライダーはGUI専用のため新規CLIオプションなし）
cargo run -- --help | grep -i "preview\|compare\|比較" || true
```
確認済み事実:
- PBI-15（`--enhance-text` / `--enhance-strength`）と PBI-20（`--ocr-sidecar`）は main に実装済み。`CleanOptions` には `enhance_text` / `enhance_strength` と `whiten` / `darken_ink` / `despeckle` / `protect_figures` / `dewarp` があり、`pre_layer2_comparison_options` は `enhance_text = false` も必ず OFF にすること
- `gui/dist/index.html` の `#preview-mode-group` は `before` / `after` の2択のみで、比較ステージ・スライダーの DOM は存在しない
- `gui/dist/app.js` の `state.previewMode` は `"before"` / `"after"` のみ。`ensureAfterPreviewForCleanEdit()` が清書編集時に `"after"` へ切り替えている。比較表示・比較キャッシュ・比較スライダー処理は未実装
- `gui/dist/preview_view.js` に `clampComparisonPercent` 等の比較ヘルパーは未実装
- `src/preview.rs` は `render_cleaned_page_preview_png[_bytes]`、`render_cleaned_pages_preview_png[_bytes]`、`render_pdf_bytes_to_previews` を提供しているが、比較ペアを返す API や Layer2 前オプション派生は未実装
- `gui/src-tauri/src/main.rs` には `render_cleaned_page_preview` / `render_cleaned_pages_preview` があるが、比較用コマンドは未実装
- CLI にはプレビュー比較用のオプションは存在しない（今回も追加しない）
- 2026-12-20 main 復活時点でも比較スライダー機能は**未実装**。実装は **`pdfukei` 0.10.0 以降**に別ブランチ・別PRで行う（0.9.9 では未実装）
- 詳細設計: [docs/superpowers/specs/2026-12-20-preview-compare-slider-design.md](../docs/superpowers/specs/2026-12-20-preview-compare-slider-design.md)

### 実装手順
1. 失敗テストを追加する:
   - `src/preview.rs` に `pre_layer2_comparison_options` のユニットテストと `render_cleaned_comparison_page_preview_png_bytes` の統合テスト
   - `gui/tests/preview_view.test.mjs` に `clampComparisonPercent` テスト、`gui/tests/preview_compare.test.mjs` を新規追加、`gui/tests/sidebar_ux.test.mjs` を比較モード自動切替の契約へ更新
   - `gui/src-tauri/src/main.rs` に `ComparisonPreviewResponse` の変換・シリアライズテスト
2. `src/preview.rs` に `pre_layer2_comparison_options`、`RenderedComparisonPreview`、`render_cleaned_comparison_page_preview_png[_bytes]` を実装し、寸法一致検証と Rust テストをグリーンにする
3. `gui/src-tauri/src/main.rs` に `render_cleaned_comparison_preview` コマンドと DTO を追加し、`generate_handler!` へ登録する
4. `gui/dist/preview_view.js` に純関数を追加し、`gui/dist/index.html` → `gui/dist/styles.css` → `gui/dist/app.js` の順で3モード・比較ステージ・range/divider・キャッシュ・高解像度・自動切替・オーバーレイ非表示・パン無効化を配線して契約テストをグリーンにする
5. `README.md`、`docs/guide.html`、`docs/en/guide.html`、`CHANGELOG.md` を更新する
6. `RUSTC_WRAPPER="" make ci` と `make e2e-app` を実行し、全緑を確認する

### 落とし穴
- **Layer2全体をBeforeで無効にしない**: `CleanOptions::is_layer2_enabled()` は `is_dewarp_enabled()` を含む。`dewarp` を残さないと湾曲補正ページの Before 形状が After と一致しなくなる。逆に `whiten` / `darken_ink` / `despeckle` / `enhance_text` / 出力モードだけを OFF にすること
- **ページ別 override の `Off` / `no_clean` を消さない**: `Off` を `None` に変えると `effective_dewarp_mode` が変わり、`no_clean` も無効化される。Before で `None` に戻すのは `Auto | Gray | Mono` のモードだけにする
- **暗黙のexhaustive match**: `previewMode` の分岐は `after` だけを特別扱いすると `compare` が Before 扱いになる（`updateSplitOverlay` / `drawDewarpOverlay` / パン処理など）。比較モードは明示的に閲覧専用として扱う
- **range オーバーレイと手のひらパン/Spaceの競合**: 比較モードでは full-stage range がポインターを取るため、パン処理と Space 一時パンを無効化し、手のひらボタンも disabled にする
- **スライダー位置とキャッシュ/競合**: 位置はページ・モード・設定変更で保持するが、新規ファイル・クリアで 50 に戻す。比較リクエスト/高解像度応答は `previewRequestSeq`・`previewBaseKey`・`state.previewMode === "compare"`・選択パス/ページを照合してから適用する
- **既存テストの文言依存**: `gui/tests/sidebar_ux.test.mjs` は `ensureAfterPreviewForCleanEdit` の関数名と `"after"` への置換を正規表現で固定しているため、比較モード導入時に契約テストも更新する。`preview_zoom_dom.test.mjs` のズームバー DOM 契約を壊さない
- **After の既存機能を壊さない**: 比較モードは追加モードであり、After の2ページカード・カード選択・読み取り専用オーバーレイ・高解像度差し替えの挙動は変更しない
- **ドキュメントの日英ID一致**: `docs/guide.html` と `docs/en/guide.html` は `id` 属性一覧が完全一致する必要がある（`tests/guards/docs_site.rs`）

## Definition of Done
- [x] 全 BDD シナリオが Rust 単体／統合テストおよび Node 単体／DOM 契約テストとして実装されパスする
- [x] `RUSTC_WRAPPER="" make ci` および `make e2e-app` が全緑で通る
- [x] `README.md`・`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] 実装は `pdfukei` 0.10.0 以降の別ブランチ・別PRで行い、本 PBI と設計書のレビュー後に着手する（0.9.9 では未実装のまま）
