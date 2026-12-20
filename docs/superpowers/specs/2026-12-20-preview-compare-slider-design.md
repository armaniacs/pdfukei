# GUI プレビュー 清書前後スライダー比較 設計書

作成日: 2026-12-20
対象 PBI: [2026-12-20-14-feat-preview-compare-slider.md](../../../pbi/2026-12-20-14-feat-preview-compare-slider.md)
ステータス: 設計完了・**実装は `pdfukei` 0.10.0 以降**（main の PBI として復活済み・0.9.9 では未実装）
前提: PBI-15（`--enhance-text` / `--enhance-strength`）と PBI-20（`--ocr-sidecar`）は main に実装済み。比較対象の Before 派生では `clean.enhance_text = false` も必ず OFF にする。

---

## 1. 背景と課題

- 現行のプレビュー表示は `Before | After` の2択セグメントで、`Before` は入力見開き全体（分割線・削除マスク・版面枠・湾曲ハンドルの編集可）、`After` は清書後の出力ページ（PBI-10 で見開き2分割時は2枚カード表示）である。
- 清書の白地化・文字濃化・写真/図版保護の効き目を確認するには `Before` と `After` を行き来する必要があり、同じページの同じ位置で「加工前と加工後」を見比べられない。
- クリエイティブツールや Web では、1枚のステージ上に Before / After を重ね、ドラッグ可能な縦スライダーで左右に開示する比較 UI が一般的だが、本アプリには未実装である。
- 現行の Before 画像と After 画像は形状が一致しないケースがある（入力見開き vs 分割・回転・湾曲補正・余白統一後の出力ページ）。単純に現在の2画像を重ねると比較スライダーとして破綻する。

## 2. 設計目標と非目標

### 目標
1. 選択中出力ページについて、**分割・`/Rotate`・湾曲補正・Layer1（傾き・黒枠・余白統一）を共通ジオメトリ**とし、**Layer2トーン（白地化・文字濃化・デスペックル・出力モード）の適用前後**を同一形状のままスライダー比較できるようにする。
2. 既存の `Before`（編集用）と `After`（2ページカード表示・選択）はそのまま残し、3モード `Before | 比較 | After` として提供する。
3. 比較スライダーはマウスドラッグに加え、キーボード操作・フォーカスリング・ARIA ラベルを備える。
4. 2分割ページでは既存の `出力ページ` セレクタで選択中の出力ページを比較対象にし、選択変更に追従する。
5. 既存のズーム（フィット・実寸・25〜400%）・高解像度差し替え・キャッシュ・古い応答破棄の仕組みと整合させる。

### 非目標
- CLI オプション・既存 JSON 契約の変更（GUI専用のプレビュー機能）
- 入力見開き全体と出力ページ群を重ねる比較
- Layer1幾何補正（deskew・crop-border・unify-margins）の前後比較
- 比較モードでの分割線・版面枠・湾曲ハンドル編集
- スライダー位置の localStorage 永続化
- バックエンド投機キャッシュ（`SpeculativeManager`）への比較ペア保存

---

## 3. UI / UX 仕様

### 3.1 プレビュー表示モード

`#preview-mode-group` のラジオを3択にする。

| 値 | 表示ラベル | 役割 |
|---|---|---|
| `before`（既定） | Before | 入力見開き全体。分割線・削除マスク・版面枠・湾曲ハンドル編集可（現状不変） |
| `compare`（新規） | 比較 | 選択中出力ページの清書前後を1枚ステージでスライダー比較（閲覧専用） |
| `after` | After | 清書後の出力ページ。2分割時は2枚カード、カード選択・読み取り専用オーバーレイ（現状不変） |

### 3.2 比較ステージ

- 1枚の `#preview-canvas-wrap` 上に `#comparison-wrap` を重ね、ページの物理寸法に合わせて既存のフィット／ズーム／スクロール機構で表示する。
- **左側 = Before（Layer2前） / 右側 = After（Layer2後）**。中央の縦ラインと丸いつまみが仕切り。
- 初期位置は **50%**。セッション中の `state.previewComparePos`（0〜100）として保持し、ページ切替・モード切替・設定変更でも維持する。localStorage には保存しない。
- 操作:
  - ステージ全面に透明なネイティブ `<input type="range" id="comparison-range" min="0" max="100" step="1" value="50">` を重ね、ドラッグ／クリック位置へ即時追従（`input` イベント）。
  - キーボードは range のネイティブ操作（←→ / PageUp / PageDown / Home / End）に従う。
  - 入力値は `clampComparisonPercent` で 0〜100 にクランプ。非数値・NaN は 50 にフォールバック。
  - フォーカス可視時はつまみにフォーカスリングを表示する。
- 上部に `Before`（左上）／`After`（右上）の小バッジを表示する。
- 2分割ページ（`split` / `split_tb`等）では既存 `#output-page-select` で選択中の出力ページを比較する。`selectedOutputPages` の状態をそのまま利用し、セレクタ変更で比較ペアを再取得する。
- 比較モードは閲覧専用:
  - `#split-overlay`、`#drop-mask`、`#crop-mark-*`、`#badge-*` は非表示
  - `#clean-box-overlay` と `#dewarp-overlay` も非表示（編集は Before / After で継続）
  - `#page-verdict-banner`、ページ別回転・モード・湾曲 override、`#output-page-select` は操作可能のまま（変更で比較ペアを再取得）
- パンとスライダーの競合:
  - 比較モード中は手のひらツールボタンを無効化（`disabled`）し、ポインターのパン処理を発火させない。
  - Space 押下中のパンも比較モードでは無効化する。
  - ホイールスクロール、ズームバーの拡大／縮小／実寸／フィット、スクロールバーは引き続き利用可能。比較位置を変えずに拡大して細部を確認できる。

### 3.3 清書オプション変更時の自動切替

- 既存の `ensureAfterPreviewForCleanEdit()` を **`ensureComparisonPreviewForCleanEdit()`** に置き換える。
- サイドバーの清書オプション（`onCleanOptionChange` が扱うチェックボックス・セレクト・強さスライダー・初期化）を変更したとき、現在のモードが `compare` でなければ `state.previewMode = "compare"` とし、対応ラジオをチェックする。
- 既に `compare` の場合は選択した出力ページのまま再取得する。
- 版面枠ドラッグ・湾曲ハンドルのドラッグ・ページ別 override は既存のまま Before / After の編集フローを維持し、強制的に比較モードへ切り替えない（`refreshAfterCleanOverride` 経由）。

---

## 4. 比較対象の定義（レイヤ境界）

比較は **同一出力ページ・同一ピクセル寸法** で行う。`SplitOptions` から Before 用オプションを次の規則で派生させる（`pre_layer2_comparison_options`）。

### 4.1 Before で OFF にするもの（Layer2トーン／出力処理）
- `clean.whiten = false`
- `clean.darken_ink = false`
- `clean.despeckle = false`
- `clean.enhance_text = false`（PBI-15 の `--enhance-text`。強度 `enhance_strength` は保持してよい）
- `clean.mode = CleanMode::Auto`
- `clean.page_overrides[*].mode` のうち `Auto | Gray | Mono` を `None` に戻す

### 4.2 Before でも保持するもの（共通ジオメトリ・保護・無効化指定）
- 分割に関わる設定: `page_overrides`（分割アクション）、`direction_mode`、`split_axis`、`vertical_order`、`drop_blank_pages`、`redact_hidden` 等の `SplitOptions` 側全般
- 分割前の向き・ノド: `clean.auto_rotate`、`clean.adaptive_gutter`、`clean.rotate_pages`
- 幾何 Layer1: `clean.deskew`、`clean.crop_border`、`clean.unify_margins`、`clean.margin_mode`
- 湾曲補正: `clean.dewarp`、`clean.dewarp_depth`、`clean.page_overrides[*].dewarp_mesh` / `dewarp_mode`
- 版面枠: `clean.page_overrides[*].content_box`
- 無効化・スキップ指定: `clean.page_overrides[*].no_clean`、`clean.page_overrides[*].mode == Some(PageCleanModeOverride::Off)` は**変更しない**
- `protect_figures` 等の Layer2 設定値は保持してよい（tone が OFF なので効果なし）

> 重要: `CleanOptions::is_layer2_enabled()` は `is_dewarp_enabled()` を含む。Before で `dewarp` を残すことで、湾曲補正ありページも Before / After の両方で同じ湾曲ジオメトリを通る。`whiten` / `darken_ink` / `despeckle` / `enhance_text` だけを OFF にする実装にすること（Layer2 全体を安易にスキップすると dewarp の形状が消える）。PBI-15 の `enhance_text` は強度 > 0 のとき Layer2 を有効にするため、`enhance_text = false` を忘れると Before に文字明瞭化が残る。

> 重要: ページ別 override の `Off` を `None` に変えると `effective_dewarp_mode` が変わってしまうため、`Auto | Gray | Mono` のみを解除対象にする。`no_clean` / `Off` はそのまま保持する。

### 4.3 結果
- Layer2 の白地化・文字濃化・デスペックル・グレー/モノ化が OFF の Before と、フルの After が同一ページ寸法で得られる。
- 白地化等が無効なページでは Before と After は同じ画像になる（機能上は正常）。
- `render_cleaned_pages_preview_png_bytes` の既存挙動・出力は変更しない。

---

## 5. アーキテクチャ・データフロー

### 5.1 Rust コア `src/preview.rs`

追加する公開 API:
```rust
#[derive(Debug, Clone)]
pub struct RenderedComparisonPreview {
    pub before: RenderedPreview,
    pub after: RenderedPreview,
}

pub fn render_cleaned_comparison_page_preview_png(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedComparisonPreview>;

pub fn render_cleaned_comparison_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedComparisonPreview>;

pub(crate) fn pre_layer2_comparison_options(options: &SplitOptions) -> SplitOptions;
```

実装方針:
1. `output_page_number == 0` は既存どおり `PdfukeiError::ZeroPageNumber { flag: "output_page_number" }`、`options.validate()` を呼ぶ。
2. ファイル版は入力 PDF を1回だけ読み込み、`_bytes` 版へ渡す。
3. `_bytes` 版は `pre_layer2_comparison_options` で Before 用オプションを作り、`raw_bytes` をクローンして既存 `render_cleaned_page_preview_png_bytes` を Before／After の2回実行する。既存の分割・回転・湾曲・Layer1・Layer2パイプラインをそのまま再利用し、重複ロジックを作らない。
4. 取得した2つの `RenderedPreview` について `width` / `height` / `width_pt` / `height_pt` が一致することを検証し、不一致なら `PdfukeiError::VisualRender(...)` で fail-closed エラーにする（片方だけ別形状のまま UI に返さない）。
5. 既存の `render_cleaned_pages_preview_png` / `_bytes` / `render_cleaned_page_preview_png` / `_bytes` / `render_pdf_bytes_to_previews` は変更しない。

### 5.2 Tauri バックエンド `gui/src-tauri/src/main.rs`

追加するレスポンス DTO:
```rust
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComparisonPreviewResponse {
    page_number: usize,
    before: PreviewResponse,
    after: PreviewResponse,
}
```
追加コマンド:
```rust
#[tauri::command]
async fn render_cleaned_comparison_preview(
    path: String,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: Option<f32>,
) -> Result<ComparisonPreviewResponse, String>
```
- 既存 `render_cleaned_page_preview` と同じく `parse_page_overrides`、`options.to_core`、`clean_overrides.apply_to`、`spawn_blocking` を使う。
- コア `render_cleaned_comparison_page_preview_png` を呼び、`PreviewResponse` への base64 PNG 変換を再利用して `before` / `after` を返す。
- `tauri::generate_handler!` に `render_cleaned_comparison_preview` を登録する。
- 既存の `render_cleaned_page_preview` / `render_cleaned_pages_preview` の引数・応答・キャッシュ挙動は変更しない。
- 比較コマンドでは投機キャッシュ（`SpeculativeManager`）は参照・更新しない（フロントエンドのペアキャッシュで管理）。

### 5.3 フロントエンド

#### `gui/dist/preview_view.js`（DOM 非依存）
```js
export function clampComparisonPercent(value, fallback = 50) {
  if (
    (typeof value !== "number" && (typeof value !== "string" || value.trim() === "")) ||
    (typeof value === "number" && !Number.isFinite(value))
  ) {
    return fallback;
  }
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(100, n));
}
```
- range の入力値を常にこの関数経由で正規化する（`null` / `undefined` / 空文字 / `NaN` / `Infinity` は 50、範囲外は 0〜100 にクランプ）。

#### `gui/dist/index.html`
- `#preview-mode-group` に `input[name="preview-mode"][value="compare"]` と `span` の「比較」を `before` と `after` の間に追加。初期チェックは `before` のまま。
- `#preview-canvas-wrap` 内に以下を追加（既定 `hidden`）:
  - `#comparison-wrap.comparison-wrap`（`--compare-pos: 50%`）
  - `#comparison-before` / `#comparison-after`: `img.comparison-img`、`draggable="false"`、`alt` に Before/After プレビュー
  - `.comparison-badge.comparison-badge-before`（Before）／`.comparison-badge.comparison-badge-after`（After）
  - `#comparison-range.comparison-range`（`type="range" min="0" max="100" step="1" value="50"`、`aria-label="Before/After 比較スライダー"`）
  - `#comparison-divider.comparison-divider`（内部に `.comparison-handle`、`aria-hidden="true"`）
- 既存の `#preview-img` / `#after-spread-wrap` / `#split-overlay` / `#clean-box-overlay` / `#dewarp-overlay` / `#preview-zoom-bar` は維持。

#### `gui/dist/styles.css`
- `.comparison-wrap { position: absolute; inset: 0; overflow: hidden; --compare-pos: 50%; }`
- `.comparison-wrap[hidden] { display: none; }`
- `.comparison-img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; pointer-events: none; user-select: none; -webkit-user-select: none; -webkit-user-drag: none; }`
- `.comparison-img-after { clip-path: inset(0 0 0 var(--compare-pos)); }`（左=Beforeを全面表示し、右側だけAfterを重ねる）
- `.comparison-divider { position: absolute; top: 0; bottom: 0; left: var(--compare-pos); width: 0; pointer-events: none; z-index: 3; }` に縦ライン（白＋影の二重線）と中央の丸いつまみ `.comparison-handle` を配置
- `.comparison-range { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; cursor: ew-resize; z-index: 4; appearance: none; }`
- `.comparison-range:focus-visible + .comparison-divider .comparison-handle` にフォーカスリング（`outline` 等）を表示
- `.comparison-badge` は既存の `side-label` と調和する半透明背景・小さなタブ表示。左端/右端に配置し `z-index: 2`、`pointer-events: none`
- ライト／ダークテーマは既存 CSS 変数と `light-dark()` を使い、既存の `.preview-page-card` 等のスタイルを壊さない

#### `gui/dist/app.js`
- 状態:
  - `state.previewMode`: `"before" | "compare" | "after"`（コメント更新）
  - `state.previewComparePos: 50`
- DOM 参照を追加: `comparisonWrap`, `comparisonBefore`, `comparisonAfter`, `comparisonRange`, `comparisonDivider`（必要ならバッジ）
- 比較ベースキー:
  ```js
  `${item.path}::${pageInfo.pageNumber}::compare::${outputPage}::${cleanPreviewSignatureForPage(item, outputPage)}`
  ```
  解像度バケットを付けて `state.previewCache` にレスポンスを保持する。既存の `${path}::` プレフィックスによるキャッシュ一括削除と整合させる。
- `updateComparisonPosition(percent)`:
  - `const pos = clampComparisonPercent(percent);`
  - `state.previewComparePos = pos;`
  - `comparisonWrap.style.setProperty("--compare-pos", `${pos}%`)`; `comparisonRange.value = String(pos)`
- `comparison-range` の `input` イベントで `updateComparisonPosition(el.comparisonRange.value)` を呼ぶ。
- `loadCurrentPagePreview`:
  - `modeAtRequest === "compare"` の場合、`selectedOutputPageFor(item, pageInfo)` を取得できなければ既存どおり Before へフォールバック。
  - キャッシュヒット時は即 `showComparisonResponse`。未命中時はローディング表示→ `invoke("render_cleaned_comparison_preview", { path, outputPageNumber, options, pageOverrides, cleanOverrides, maxWidth: initialBucket })`。
  - 応答適用条件は `requestSeq === previewRequestSeq && selectedPath === requestedPath && currentPage === requestedPage && state.previewMode === modeAtRequest`。古い応答は破棄。
  - エラー時は既存と同様にローディング解除・空表示フォールバック・`appendLog("[プレビュー失敗] ...")`。
- `showComparisonResponse(res, item, pageInfo)`:
  - `state.previewAfterState = null`;
  - `state.previewPageSize = resolvePreviewPageSize({ pageWidthPt: res.after.pageWidthPt, pageHeightPt: res.after.pageHeightPt, renderedWidth: res.after.width, renderedHeight: res.after.height })`（before/after は同一寸法）
  - `comparisonBefore.src = res.before.dataUrl; comparisonAfter.src = res.after.dataUrl;`
  - `previewCanvasWrap.classList.remove("is-after-spread")`; `previewImg.hidden = true`; `afterSpreadWrap.hidden = true; afterSpreadWrap.replaceChildren()`;
  - `comparisonWrap.hidden = false`; `splitOverlay.hidden = true`; clean-box/dewarp 非表示; `previewLoading.hidden = true`; `previewCanvasWrap.hidden = false`;
  - `updateComparisonPosition(state.previewComparePos)`;
  - `applyPreviewLayout({ resetScroll, preserveCenter: !resetScroll })`; `updateCleanPageControls(item, pageInfo)`; `updatePreviewZoomControls()`.
- `showPreviewResponse` / `showAfterSpreadResponse`:
  - 開始時に `comparisonWrap.hidden = true`、画像 `src` はクリアしないでも良いが非表示にする（メモリ節約のため `removeAttribute("src")` してもよい）。
- 高解像度化:
  - `schedulePreviewHighRes` に compare 分岐を追加。`previewResolutionBucket` で必要バケットを算出し、キャッシュ未命中なら 180ms デバウンスで `render_cleaned_comparison_preview` を `maxWidth: needed` で呼ぶ。
  - 応答時は `state.previewBaseKey === baseKey`、`state.previewMode === "compare"`、`requestSeq` 等を検証し、両画像とページ寸法・キャッシュを更新して `applyPreviewLayout({ preserveCenter: true })` する。古い応答は無視。
- モード変更ハンドラ:
  - `e.target.value` を `"before" | "compare" | "after"` として検証し、未知値は `"before"` にフォールバック。
  - モード切替時に既存オーバーレイの表示・選択を更新して `loadCurrentPagePreview()`。
- `ensureComparisonPreviewForCleanEdit()`:
  - `state.previewMode === "compare"` なら何もしない。
  - それ以外は `state.previewMode = "compare"` とし、`input[name="preview-mode"][value="compare"]` を `checked = true` にする。
  - `onCleanOptionChange`、白地化強さ・文字濃化強さの `input`、`btnResetClean` から呼ぶ（既存の `ensureAfterPreviewForCleanEdit` 呼び出しを置換）。
- オーバーレイ・操作のモード判定:
  - `updateSplitOverlay`: `state.previewMode === "before"` 以外は隠す（`after` だけでなく `compare` も隠す）。
  - `updateCleanBoxOverlay` / `activeCleanBoxTargetImg` / `.clean-box-handle` ドラッグ: 既存どおり `after` のみ有効。
  - `drawDewarpOverlay` / `refreshDewarpOverlay`: `before` 以外（`after` / `compare`）では編集用メッシュを出さない（`compare` で Before 用オーバーレイが誤表示されないよう明示的に分岐）。既存 After の読み取り専用表示は維持。
  - `afterSpreadWrap` のカードクリック、`.clean-box-handle`、`.dewarp-handle` のドラッグは `after` / `before` 限定のまま。
  - `updatePreviewZoomControls`: `compare` では手のひらボタンを `disabled` にし、`aria-pressed` は状態に合わせる。`previewStage` のパン pointerdown ハンドラと Space 一時パンの処理は `compare` では無効化する。
  - `previewStage.is-hand-tool` クラスは compare では付けない。
- クリア・エラー:
  - `clearPreview()` および新規ファイル選択時は `previewComparePos` を 50 にリセットする。同一ファイル内のページ切替・出力ページ切替・モード切替・清書設定変更では保持する。
  - `previewCanvasWrap` を隠す失敗パスでは `comparisonWrap.hidden = true` にして古い画像を出さない。

---

## 6. エラー・境界・非機能要件

- ページ番号 `0` / 範囲外 / PDF 読み込み失敗 / フォント不要・追加依存なし。
- Before/After の寸法不一致はバックエンドでエラーにし、フロントエンドは既存のプレビューエラー表示（ログ + 空表示）にフォールバックする。
- Layer2 が無効なページ・`no_clean` ページ・`Off` ページ: 比較しても両画像が同一でよく、エラーにしない。
- 2分割ページで選択出力ページが存在しない/削除ページ: `selectedOutputPageFor` が null なら Before にフォールバック。
- 非同期競合: ページ切替・出力ページ切替・モード切替・清書設定変更・高解像度取得が重なっても、`requestSeq` と `previewBaseKey` とモード照合で古い応答を破棄する。
- パフォーマンス: 比較は選択中1出力ページのみを対象に、Before/Afterを各1回レンダリングする。既存の1ページプレビューと同等オーダー（2回分）で、デバウンス・キャッシュ（解像度バケット付き）によりモード切替やページ再訪時の再計算を抑える。XMLHttp/外部通信なし。
- ゼロビルド GUI 不変（`gui/package.json`・バンドラ・`node_modules` 追加なし、`tests/guards/architecture_guard.rs` I4）。
- CLI/GUI 共有コア不変（`I5`）、無劣化分割既定不変（`I1`）、純Rust（`I3`）。

---

## 7. テスト戦略

### Rust 単体・統合（`src/preview.rs` の `#[cfg(test)]`）
- `pre_layer2_comparison_options`:
  - `whiten` / `darken_ink` / `despeckle` / `enhance_text` / `clean.mode` / page override の `Auto|Gray|Mono` が解除されること
  - `deskew` / `crop_border` / `unify_margins` / `margin_mode` / `dewarp` / `dewarp_depth` / `rotate_pages` / `auto_rotate` / `adaptive_gutter` / page override の `content_box` / `dewarp_mesh` / `dewarp_mode` / `no_clean` / `Off` が保持されること
  - 元の `options` が変更されないこと
- `render_cleaned_comparison_page_preview_png_bytes`:
  - 分割＋`--whiten`＋`--darken-ink`＋`--clean`（crop/deskew等）の合成見開きで Before/After の `width` / `height` / `width_pt` / `height_pt` が一致し、内容（画素）が異なること
  - 2分割の出力ページ 1 / 2 それぞれで対象ページが正しく描画されること
  - Layer2 無効時は Before と After が同一画像になること
  - 0ページ・範囲外で既存エラー型が返ること
- 既存の `render_cleaned_pages_preview_png_bytes` 系テストがすべて回帰なく通ること

### Tauri バックエンド（`gui/src-tauri/src/main.rs`）
- `ComparisonPreviewResponse` の camelCase シリアライズと `PreviewResponse` のネスト
- `render_cleaned_comparison_preview` のオプション変換・ページ0/範囲外/不正オプションのエラー日本語化
- `generate_handler!` への登録

### DOM 非依存・DOM 契約テスト（`gui/tests/`）
- `gui/tests/preview_view.test.mjs`: `clampComparisonPercent` の範囲外・NaN・負値・100超・文字列・fallback
- `gui/tests/preview_compare.test.mjs`（新規）:
  - HTML に3モード（`before` / `compare` / `after`）、`comparison-wrap`、Before/After画像、ラベル、`comparison-range`（min/max/step/value/aria-label）、`comparison-divider`
  - CSS に `.comparison-wrap`、`.comparison-img-after` の `clip-path: inset(...)`、`.comparison-divider`、`.comparison-range`、focus-visible のつまみリング、`[hidden]` 非表示
  - `app.js` に `comparison-wrap`/画像/range/divider の参照、`clampComparisonPercent` の利用、比較ベースキー、`render_cleaned_comparison_preview` 呼び出し、`showComparisonResponse`、高解像度分岐、モード判定（`compare`）の配線
  - `sidebar_ux.test.mjs` を `ensureComparisonPreviewForCleanEdit` / `state.previewMode = "compare"` / `value="compare"` に更新
- 既存の `after_spread_preview.test.mjs`、`preview_zoom_dom.test.mjs`、`clean_controls.test.mjs` 等が回帰なく通ること

### E2E・品質ゲート
- `make ci`（Rust 全テスト、clippy、fmt、Node テスト、docs/CLI ガード）全緑
- `make e2e-app` 全緑（GUI .app バンドルのビルド・起動整合。ビルド環境が無い場合は実装者向け注記を参照）

---

## 8. ドキュメント更新

- **実装時期**: 本設計の実装は `pdfukei` 0.10.0 以降（0.9.9 では未実装）。main に取り込むのは PBI 本体と本設計書のみ。
- `README.md`: 主な GUI 機能に「清書前後スライダー比較（`Before | 比較 | After`）」を追記。CLI オプション表は変更しない。
- `docs/guide.html` / `docs/en/guide.html`: プレビュー節に3モードと操作・制約（閲覧専用、比較中は手のひらパン無効、清書変更時は自動で比較へ）を追記。日英 `id` 属性一致を維持（新規 id を追加する場合は両方に同じ id を記載）。
- `CHANGELOG.md`: `### Added` に GUI プレビュー比較スライダーを追記。
- 設計書: 本ファイル。PBI: `pbi/2026-12-20-14-feat-preview-compare-slider.md`。

---

## 9. 実装順序（Outside-In）

1. 失敗テストを追加:
   - `src/preview.rs` の比較オプション／比較レンダリングテスト
   - `gui/tests/preview_compare.test.mjs`、`preview_view.test.mjs` の純関数テスト、`sidebar_ux.test.mjs` の更新
2. Rust コア `pre_layer2_comparison_options` と `render_cleaned_comparison_page_preview_png[_bytes]` を実装して Rust テストをグリーンに。
3. Tauri `render_cleaned_comparison_preview` と `ComparisonPreviewResponse` を追加・登録。
4. `index.html` → `styles.css` → `app.js` の順で比較ステージを配線し、Node 契約テストをグリーンに。
5. README / docs / CHANGELOG を更新。
6. `RUSTC_WRAPPER="" make ci`、環境が許せば `make e2e-app` を実行して全緑を確認する。
