# GUI After プレビュー 2 面同時表示 設計書

作成日: 2026-12-19
対象 PBI: [2026-12-19-10-feat-gui-after-spread-preview.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-10-feat-gui-after-spread-preview.md)
採用方式: **アプローチ A（コア複数出力ページ単一パス描画 ＋ フロント 2 面カード表示）**

---

## 1. 背景と課題

- 現在の **Before** プレビューでは、見開き 2 分割ページ（例: 社会・理科の過去問見開き）で左面（`出力 1・左`）と右面（`出力 2・右`）が 1 画面に同時に表示され、分割位置と両面の内容を一目で確認できる。
- 一方、現在の **After** プレビューは `selectedOutputPageFor(item, pageInfo)` が返す **1 出力ページだけ**（既定は前半のみ）を描画している（[app.js](file:///Users/yaar/Playground/pdfukei/gui/dist/app.js#L1508-L1566)）。このため、後半ページ（例: 左開きなら右面、右開きなら左面）は上部の `出力ページ` ドロップダウンを手動で切り替えない限り確認できない。
- 特に `--whiten` / `--darken-ink` / `写真・図を保護する` の調整時に、左右ページの文字濃度バランスや写真・淡灰図版・カラー図表の階調保持を Before と同じ視界で比較できず、見落としや操作の往復が発生する。

---

## 2. 設計目標と非目標（YAGNI）

### 目標
1. 2 分割ページ（左右 `split`・上下 `split_tb`）の After プレビューを、Before と同じ空間配置の **2 枚のページカード** として同時表示する。
2. カードをクリックするだけで再描画や IPC を待たずに編集対象を切り替え、選択中カードの版面枠ドラッグ・湾曲メッシュ確認・上部ページ別設定を操作できるようにする。
3. 大容量スキャン PDF でも、投機キャッシュ未命中時の PDF 読み込み・`split_pdf_bytes`・`hayro::Pdf` 解析を **1 パス** で済ませ、スライダ操作時のレイテンシと一時メモリを抑える。
4. 片面だけの個別設定変更時には、変更していないもう片面のフロントエンドキャッシュを保持して不要な再描画を避ける。

### 非目標
- 任意の 2 入力ページを見開き風に並べる閲覧機能
- 単面拡大専用トグルボタンの追加（既存のズーム・フィット・手のひら移動で対応）
- 2 面それぞれの版面枠を同時にドラッグ編集できる機能
- Before プレビュー表示（赤破線分割オーバーレイ・湾曲メッシュ編集）や CLI オプション仕様の変更

---

## 3. UI / UX・インタラクション仕様

### 3.1 空間配置（Before 完全対応）

Before と同じ空間位置にページカードを配置し、各カード下端に既存 `.side-label` と統一したバッジを表示する。

| 判定アクション / 出力順 | 配置方向 | スロット順序（先頭 → 末尾） | 各カードバッジ |
| --- | --- | --- | --- |
| `split`（左開き / LTR） | 横並び `row`（隙間 `16px`） | 左 → 右 | 左: `出力 N・左` / 右: `出力 N+1・右` |
| `split`（右開き / RTL） | 横並び `row`（隙間 `16px`） | 左 → 右 | 左: `出力 N+1・左` / 右: `出力 N・右` |
| `split_tb`（上 → 下 / `ttb`） | 縦並び `column`（隙間 `16px`） | 上 → 下 | 上: `出力 N・上` / 下: `出力 N+1・下` |
| `split_tb`（下 → 上 / `btt`） | 縦並び `column`（隙間 `16px`） | 上 → 下 | 上: `出力 N+1・上` / 下: `出力 N・下` |
| `left` / `right` / `top` / `bottom` | 単一 `single` | 残る 1 枚のみ | `出力 N・左` / `出力 N・右` / `出力 N・上` / `出力 N・下` |
| `keep` | 単一 `single` | 1 枚のみ | `出力 N` |
| `drop` | フォールバック | After 対象なしのため Before 表示へフォールバック | Before の削除表示に従う |

- `N` は `outputPagesForInputPage(item.inspection, pageInfo.pageNumber)` が返す 1 始まり出力ページ番号に基づく（ファイル先頭から数えた実出力ページ番号）。
- 従来の Before 表示（見開き 1 枚画像＋赤破線分割オーバーレイ＋編集可能湾曲メッシュ）は一切変更しない。

### 3.2 クリック選択・編集連動

- 2 枚表示時は、編集対象のカードに青い強調枠（`.is-selected`）を付与する。初期選択は **出力順の 1 枚目**（左開きなら左、右開きなら右、TTB なら上、BTT なら下）とする。
- もう片方のカードをクリックすると、**IPC・再描画なし（即時）** で以下を切り替える。
  - `state.selectedOutputPages["<path>::<inputPage>"]` の更新
  - 選択カードの `.is-selected` 枠の移動
  - `#clean-box-overlay`（4 辺版面枠ドラッグ）と `#dewarp-overlay`（読み取り専用湾曲メッシュ）の選択カードへの移動・再描画
  - 上部ページ別設定バー（`このページの無劣化清書を無効化` / `このページの白地化モード` / `このページの湾曲補正` / `版面枠をリセット` / `湾曲メッシュをリセット`）の同期
- 上部の `#output-page-select` は維持し、カードクリックと双方向同期させる。選択肢ラベルも空間方向付きの `出力 N・左` / `出力 N+1・右`（上下分割は `出力 N・上` / `出力 N+1・下`）へ統一する（Before 表示での湾曲メッシュ編集対象を識別する用途にも揃う）。
- **手のひらツール ON** または **Space キー押下中** のポインタ操作はパン移動を優先し、クリックによるカード選択切替を発火させない。
- 版面枠ハンドル（`.clean-box-handle`）のドラッグは常に選択中カードのみを対象とし、パン移動と競合させない。

### 3.3 ズーム・フィット・高解像度化

- **フィット表示（初期状態）**: 2 枚＋隙間（`16px`）の外接サイズから実比率フィット倍率を算出する。
  - `row`: 各カード幅の和 `w0 + w1` を `viewportWidth - padding * 2 - gapPx` に、高さの最大値 `max(h0, h1)` を `viewportHeight - padding * 2` に収める（`scale = min((availW - gapPx) / (w0 + w1), availH / max(h0, h1))`）。
  - `column`: 幅の最大値 `max(w0, w1)` を `viewportWidth - padding * 2` に、各カード高さの和 `h0 + h1` を `viewportHeight - padding * 2 - gapPx` に収める（`scale = min(availW / max(w0, w1), (availH - gapPx) / (h0 + h1))`）。
  - これにより Before ↔ After 切替時の縮尺ジャンプを最小化する。
- **実寸（100%）および手動ズーム（25〜400%）**: 各カードを `1pt = 96/72 CSS px` で個別の物理寸法に基づき同時スケーリングし、隙間は `gapPx`（CSS 16px 固定）で保つ。
- **高解像度化**: 既存の `previewResolutionBucket`（`960 / 1600 / 2400px`）をカードごとに判定し、表示幅に対して解像度が不足する未取得カードだけをデバウンス後に一括取得（1 回の `render_cleaned_pages_preview` IPC）して差し替える。

---

## 4. アーキテクチャ・データフロー・モジュール境界

### 4.1 Rust コア（単一パス複数ページ描画）

既存 1 ページ関数を複数ページ版へ委譲してロジック重複をゼロにする（不変条件 `I3` / `I5` 維持）。

1. **`src/clean/compose.rs`**
   - 追加: `pub(crate) fn apply_layer1_preview_pages(doc, output_layout, indices: &[usize], single_kept, clean, resolved_dewarp) -> Result<Vec<Option<CleanSkipReason>>>`
   - すべての `indices` についてスキップ判定（`UserOverride` / `Annotations` / `UserUnit` / `DewarpStatus::Applied`）を行い、解析が必要なページ群をまとめて既存の `analyze_pages_150dpi` に 1 回だけ渡す。`unified_target_size_for_layout` も 1 回だけ算出して各ページへ `compose_planned_page` を適用する。
   - 既存 `apply_layer1_preview_page` は `&[idx]` で `apply_layer1_preview_pages` を呼ぶ薄いラッパーへ変更する。
2. **`src/clean/enhance.rs`**
   - 追加: `pub(crate) fn apply_layer2_preview_pages(doc, output_layout, indices: &[usize], single_kept, clean, resolved_dewarp) -> Result<()>`
   - 入力された全 `idx` を範囲検証したうえで、既存の `apply_layer2_pages(doc, output_layout, indices, clean, single_kept, resolved_dewarp, None)` をそのまま呼び出す（重複処理なし）。
   - 既存 `apply_layer2_preview_page` は `&[idx]` で委譲する。
3. **`src/preview.rs`**
   - 追加: `pub(crate) fn render_pdf_bytes_to_previews(raw_bytes: Vec<u8>, page_numbers: &[usize], max_width: f32) -> Result<Vec<RenderedPreview>>`
     - `hayro::Pdf::new` の解析と `RenderCache::new()` を 1 回だけ共有し、`page_numbers` の要求順で `Vec<RenderedPreview>` を返す。空配列は空 `Vec`、`0` や範囲外は `ZeroPageNumber` / `PageOutOfRange` を返す。
     - 既存 `render_pdf_bytes_to_preview` は `&[page_number]` で委譲する。
   - 追加: `pub fn render_cleaned_pages_preview_png(input: &Path, output_page_numbers: &[usize], options: &SplitOptions, max_width: f32) -> Result<Vec<RenderedPreview>>` および `_bytes` 変種
     - 空配列は `Ok(Vec::new())` を返す。`0` を含めば即 `ZeroPageNumber`。
     - `raw_bytes` の読み込み、`split_pdf_bytes`、重複除去・ソートした `unique_indices` に対する `resolve_dewarp_for_pages` / `apply_layer1_preview_pages` / `apply_layer2_preview_pages`、`doc.save_to` をすべて **1 回だけ** 実行し、`render_pdf_bytes_to_previews` で元の要求順（RTL の逆順指定や重複指定を含む）のまま返す。
     - 既存 `render_cleaned_page_preview_png` / `_bytes` は `&[output_page_number]` で委譲する。

### 4.2 Tauri バックエンド（`gui/src-tauri/src/main.rs`）

- 新規コマンド `render_cleaned_pages_preview` を追加し、`tauri::generate_handler!` に登録する（既存 `render_cleaned_page_preview` は後方互換のため残す）。
  - 入力: `path: String`, `output_page_numbers: Vec<usize>`, `options: GuiSplitOptions`, `page_overrides: Option<BTreeMap<usize, String>>`, `clean_overrides: Option<GuiCleanFileOverrides>`, `max_width: Option<f32>`
  - 出力: `Result<Vec<PreviewResponse>, String>`（要求順と 1 対 1 で対応）
- 処理フロー:
  1. `SpeculativeKey::new(&p, &core_opts, None)` を 1 回計算する。
  2. 各 `output_page_number` について `manager.render_cached_preview(&key, num, target_w)` を参照する。
  3. 投機キャッシュ未命中ページだけをまとめて 1 回だけ `pdfukei::preview::render_cleaned_pages_preview_png` へ渡す。
  4. 命中分と描画分を元の要求順にマージし、`PreviewResponse` 配列（Base64 PNG＋物理寸法）を返す。

### 4.3 ゼロビルド GUI フロント（`gui/dist/*`、`I4` 厳守）

1. **`gui/dist/split_controls.js`（DOM 非依存）**
   - `afterPreviewSlots(pageInfo, outputPages, options = {}, { effectiveRtl = false } = {})` を追加する。
   - 戻り値: `{ layout: "row" | "column" | "single", slots: Array<{ outputPageNumber, side, label }> }`（`drop` または `outputPages` 空のときは `{ layout: "none", slots: [] }`）。
   - `side` は `"left" | "right" | "top" | "bottom" | "single"`。`label` は Before と同一の表現（例: `出力 4・左` / `出力 5・右` / `出力 4・上` / `出力 5・下` / `出力 4`）。
2. **`gui/dist/preview_view.js`（DOM 非依存）**
   - `PREVIEW_SPREAD_GAP_PX = 16`
   - `computeSpreadFitScale({ viewportWidth, viewportHeight, pages, layout, padding = 0, gap = PREVIEW_SPREAD_GAP_PX })` を追加。
   - `computeSpreadLayout({ pages, layout, zoomPercent, gap = PREVIEW_SPREAD_GAP_PX })` を追加し、各カードの CSS ピクセル寸法配列とコンテナ外接 CSS サイズ（`width`, `height`, `gap`）を返す。
   - 既存の `computeFitScale` / `pageCssSize` / `previewResolutionBucket` は変更しない。
3. **`gui/dist/index.html` / `gui/dist/styles.css`**
   - `#preview-canvas-wrap` 内に After 用の `#after-spread-wrap`（`class="after-spread-wrap"`, `hidden`）を追加する。
   - After 表示時は `#preview-canvas-wrap` に `.is-after-spread` を付与し、外枠・白背景・影は各 `.preview-page-card` が個別に持つようにする。
   - 各 `.preview-page-card` は `<img>` と下端バッジ `.side-label`（`data-output-page` 付き）を持つ。選択中カードは `.is-selected`（青い強調アウトライン＋影）で識別する。
   - `#clean-box-overlay` と `#dewarp-overlay` は、After 表示時は選択中 `.preview-page-card` 内に、Before 表示時は `#preview-canvas-wrap` 内に配置（reparent）する。これにより 1 枚時・2 枚時とも `position: absolute; inset: 0;` が対象画像と完全に一致し、座標ズレを構造的に防ぐ。
4. **`gui/dist/app.js`**
   - **出力ページ単位のキャッシュキー**: `cleanPreviewSignatureForPage(item, outputPageNumber)` はグローバル設定・`item.overrides`・`cleanOverrides.rotatePages`・`cleanOverrides.pageOverrides[outputPageNumber] ?? null` のみを含める。片面だけ版面枠や白地化モードを変更した際、変更のないもう片面のキャッシュをヒットさせ、変更面だけを 1 ページ再描画する。
   - **取得・描画**: After 表示で必要な全スロットのキャッシュを確認し、未取得分が 1 件以上あれば `render_cleaned_pages_preview` を 1 回だけ呼び出す（2 面とも未取得でも PDF 解析・分割は 1 回）。
   - **即時選択切替**: すでに After 表示中のカードをクリックしたとき（および `#output-page-select` を変更したとき）、パン操作中でなければ IPC なしで選択状態・オーバーレイ配置・上部ページ別設定バーだけを更新する。
   - **ドラッグ座標**: `.clean-box-handle` ドラッグ時は、選択中カードの `<img>`（`#preview-img` 固定ではなくアクティブなカードの画像要素）の `getBoundingClientRect()` を使って `[0, 1]` 正規化座標を計算する。
   - **レース防止**: 既存の `previewRequestSeq` と `state.previewBaseKey` で、ページ切替・設定変更後に遅れて到着した応答や高解像度化応答をすべて破棄する。

---

## 5. エラー処理・エッジケース

- **`drop` ページ**: `afterPreviewSlots` が `layout: "none"` を返し、After モード選択中でも安全に Before 表示へフォールバックする。
- **片面だけの個別設定変更**: 例として右面だけ `mode: "mono"` や `contentBox` を変更した場合、左面はキャッシュヒットし、右面のみ `output_page_numbers: [rightOut]` で取得される。
- **左右で物理寸法が異なる場合**（片面だけ無劣化清書オフ、または `keep-size` 時の余白差）: `max(h0, h1)` / `max(w0, w1)` ベースの外接計算により重なり・見切れを起こさず、各カードが自身の縦横比を維持する。
- **パン・ResizeObserver・Wheel**: `#preview-scroll` が `#preview-canvas-wrap` の合算外接サイズをスクロール対象とするため、2 本指スクロール・`Shift + ホイール`・手のひらツール・Space 押下ドラッグ・ウィンドウリサイズ追従がすべてそのまま動作する。
- **IPC 失敗**: 要求全体がエラーとなった場合は既存の `[プレビュー失敗]` ログ出力と空状態表示へフォールバックする。
- **後方互換**: 既存 `render_cleaned_page_preview` IPC およびコアの `render_cleaned_page_preview_png` / `_bytes` は署名を維持し、外部・既存テストを壊さない。

---

## 6. テスト戦略と不変条件

- **不変条件**:
  - `I3`: 純 Rust（外部 PDF ライブラリ・ネイティブ推論依存を追加しない）
  - `I4`: ゼロビルド GUI（`gui/` に `package.json` やバンドラを追加しない）
  - `I5`: CLI/GUI コア共有（描画・清書ロジックを GUI 側に複製しない）
  - `docs/guide.html` と `docs/en/guide.html` の `id` 属性完全一致（`tests/guards/docs_site.rs`）
- **テスト層**:
  - **Rust 単体・結合**: `src/preview.rs`（`render_cleaned_pages_preview_png_bytes` の空配列・`0`・範囲外・2 ページ単一パス・逆順/重複指定時の要求順保証）、`gui/src-tauri/src/main.rs`（`render_cleaned_pages_preview` 相当の投機キャッシュ部分命中＋未命中まとめ描画・要求順保持）。
  - **Node DOM 非依存単体**: `gui/tests/split_controls.test.mjs`（`afterPreviewSlots` の全アクション・LTR/RTL・TTB/BTT）、`gui/tests/preview_view.test.mjs`（`computeSpreadFitScale` / `computeSpreadLayout` の横並び・縦並び・異寸法・0 サイズ安全フォールバック）、`gui/tests/ux_features.test.mjs`（After 2 面カード DOM 契約・オーバーレイ reparent・クリック選択のパン優先・片面キャッシュキー分離）。
  - **検証ゲート**: `make ci` および `make e2e-app`。
