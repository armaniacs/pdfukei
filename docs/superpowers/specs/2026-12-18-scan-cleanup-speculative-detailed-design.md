# 詳細設計書: スキャン清書（無劣化幾何クリーンアップ＋オプトイン背景白地化）と GUI 投機実行

- 日付: 2026-12-18
- 対象リポジトリ: `pdfukei`（Rust CLI + Tauri GUI）
- 概要設計書: [2026-12-18-scan-cleanup-speculative-design.md](2026-12-18-scan-cleanup-speculative-design.md)
- バックログ台帳: [2026-12-18-00-backlog-scan-cleanup-speculative.md](../../../pbi/2026-12-18-00-backlog-scan-cleanup-speculative.md)
- 状態: 実装着手前（詳細設計確定・PBI 化済み）

本文書は概要設計書の合意事項を、Rust コア・CLI・Tauri GUI の型契約、座標行列、Pure Rust 画像処理アルゴリズム、ステートマシン、および検証条件のレベルまで具体化した実装仕様である。

---

## 1. クレート境界とモジュール配置

`src/lib.rs` に以下の 2 モジュールを追加する（既存モジュールの責務・公開境界は維持する）。

- `pub mod clean;`（Phase 1〜2）:
  - `mod.rs`: `CleanOptions`, `CleanReport`, `PageCleanReport`, `clean_split_document`, `analyze_clean_dry_run`
  - `orientation.rs`: 入力 `/Rotate` の手動強制・90°/270° 混在自動統一
  - `deskew.rs`: 150 DPI 解析画像での粗密 2 段射影分散最大化による傾き角検出
  - `border.rs`: 外周暗連結成分マスク・解答用紙外枠保護・ノド縦筋除外・版面矩形 `content_box` 検出
  - `compose.rs`: Form XObject 化・CTM 合成・軸平行クリップ・統一ページサイズ出力（Layer 1）
  - `enhance.rs`: 1/8 縮小単調キュー閉操作による照明面推定・ソフト白地化・保守的デスペックル・彩度判定・Sauvola 二値化（Layer 2）
  - `encode.rs`: 純 Rust JPEG / `fax` CCITT G4 ページ再構築・未到達オブジェクト除去
- `pub mod speculative;`（Phase 4）:
  - 入力ファイル指紋・LRU キャッシュ・`AtomicBool` 協調キャンセル・途中合流ハンドル・抑制並列プール（GUI とユニットテストの双方から利用可能な純コア層）

既存モジュールへの最小変更点:
- `src/geometry.rs`: `PdfRect::split_visual_left_right_at(self, rotation: Rotation, split_frac: f64, overlap: f64)` を新設（既存 `split_visual_left_right` は `split_frac = 0.5` を渡すラッパー）。
- `src/detector/image.rs`: `find_adaptive_gutter_split(gray: &[f64], width: usize, height: usize, gutter_threshold: f64) -> Option<f64>` を追加。
- `src/splitter.rs`: `SplitOptions` に `pub clean: CleanOptions`（既定全無効）を追加し、`split_pdf_bytes_with_cancel` および `load_and_analyze` 前段の入力向き補正を接続。
- `src/error.rs`: 清書設定バリデーション・キャンセル・エンコード失敗の `PdfukeiError` バリアントを追加。

---

## 2. Rust コア型契約・バリデーション・JSON DTO

### 2.1 オプション型と境界値（`src/clean/mod.rs`）

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarginMode {
    #[default]
    KeepSize,
    Trim,
    A4,
    B5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CleanMode {
    #[default]
    Auto,
    Gray,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageCleanModeOverride {
    Auto,
    Gray,
    Mono,
    Off,
}

/// 表示空間（左上原点、幅・高さで正規化 `[0.0, 1.0]`）の版面矩形。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NormalizedRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// 1-based 出力ページ単位の清書上書き。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PageCleanOverride {
    pub content_box: Option<NormalizedRect>,
    pub no_clean: bool,
    pub mode: Option<PageCleanModeOverride>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CleanOptions {
    pub auto_rotate: bool,
    pub adaptive_gutter: bool,
    pub deskew: bool,
    pub crop_border: bool,
    pub unify_margins: bool,
    pub margin_mode: MarginMode,
    pub whiten: bool,
    pub whiten_strength: f64, // default 0.5, [0.0, 1.0]
    pub despeckle: bool,
    pub mode: CleanMode,
    pub dpi: f32,             // default 300.0, [72.0, 600.0]
    /// 1-based 入力ページ番号 -> 既存 `/Rotate` に加算する時計回り追加回転角（90 の倍数）。
    pub rotate_pages: BTreeMap<usize, Rotation>,
    /// 1-based 出力ページ番号 -> 清書上書き。
    pub page_overrides: BTreeMap<usize, PageCleanOverride>,
}
```

バリデーション規則（`CleanOptions::validate(&self) -> Result<()>`）:
1. `whiten_strength`: `self.whiten_strength.is_finite() && (0.0..=1.0).contains(&self.whiten_strength)` 以外は `PdfukeiError::InvalidWhitenStrength`。
2. `dpi`: `self.dpi.is_finite() && (72.0..=600.0).contains(&self.dpi)` 以外は `PdfukeiError::InvalidCleanDpi`。
3. `rotate_pages.contains_key(&0)` なら `PdfukeiError::ZeroPageNumber { flag: "--rotate-pages" }`。
4. `page_overrides.contains_key(&0)` なら `PdfukeiError::ZeroPageNumber { flag: "clean_page_overrides" }`。
5. 各 `NormalizedRect`: 4 値すべて有限かつ `0.0 <= x0 < x1 <= 1.0 && 0.0 <= y0 < y1 <= 1.0` を満たさない場合 `PdfukeiError::InvalidContentBoxSpec`。

ヘルパ述語:
- `is_layer1_enabled()`: `self.deskew || self.crop_border || self.unify_margins || self.page_overrides.values().any(|o| o.content_box.is_some())`
- `is_layer2_enabled()`: `self.whiten || self.despeckle || self.page_overrides.values().any(|o| matches!(o.mode, Some(PageCleanModeOverride::Auto | PageCleanModeOverride::Gray | PageCleanModeOverride::Mono)))`
- `is_any_enabled()`: `self.auto_rotate || self.adaptive_gutter || !self.rotate_pages.is_empty() || self.is_layer1_enabled() || self.is_layer2_enabled()`

### 2.2 `src/error.rs` への追加バリアント

- `InvalidWhitenStrength(f64)`
- `InvalidCleanDpi(f32)`
- `InvalidMarginMode(String)`
- `InvalidCleanMode(String)`
- `InvalidRotatePageSpec(String)`
- `InvalidContentBoxSpec(String)`
- `InvalidCleanModePageSpec(String)`
- `CleanCancelled`（投機実行・キャンセル境界での協調中断）
- `CleanEncode(String)`（Layer 2 再エンコード失敗）

### 2.3 レポート型と JSON DTO 単一定義（`src/json_contract.rs` 準拠）

既存の `preview.rs` + `json_contract::snake_case_keys` パターンを踏襲し、camelCase の `CleanSummaryDto` / `CleanPageDto` を 1 か所に定義して GUI IPC はそのまま、CLI `--dry-run --format json` は `snake_case_keys` 変換で出力する。

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorClass {
    Gray,
    Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanSkipReason {
    Annotations,
    UserOverride,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanPageDto {
    pub output_page_number: usize,
    pub source_input_page: usize,
    pub skew_deg: f64,
    pub content_box: Option<[f64; 4]>, // [x0, y0, x1, y1] normalized top-left
    pub detected_color_space: Option<ColorClass>,
    pub effective_clean_mode: Option<CleanMode>,
    pub skipped_reason: Option<CleanSkipReason>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanSummaryDto {
    pub layer1_enabled: bool,
    pub layer2_enabled: bool,
    pub pages: Vec<CleanPageDto>,
}
```

### 2.4 パイプライン統合と `--redact-hidden` 相互作用

`SplitOptions` は `pub clean: CleanOptions` を保持し、`cli::build_split_options`（GUI/CLI 共通構築関数）が同じ `CleanOptions` を組み立てる。

1. **Step 1（入力向き修正）**: `load_and_analyze` 内で全入力ページの `ResolvedPageInfo` 構築後、`analyze_document` 実行前に `clean::orientation::apply_input_orientation(&mut doc, &mut page_infos, &mut metrics, &options.clean)` を実行する。ここで `/Rotate` の更新と `page_infos` / `metrics` の `display_width`・`display_height` 同期を行うため、後続の見開き判定・RTL 判定は補正後の正立向きを基準に動作する。
2. **Step 2（分割・適応ノド・redaction）**:
   - `detector::image::analyze_grayscale_gutter` の通常判定で見開き確定後、`options.clean.adaptive_gutter` が有効なページのみ `find_adaptive_gutter_split` で `split_frac ∈ [0.45, 0.55]` を決定し、`PdfRect::split_visual_left_right_at(..., split_frac, options.overlap)` を呼ぶ。
   - `--redact-hidden` が有効な場合、当該ページが **Layer 2 対象外**（`!options.clean.whiten`、または `--clean-mode-pages` で `off` 指定）のときのみ `redact_targets` に積んで `redact_pages` を実行する。Layer 2 が実行されるページ（かつ注釈等でスキップされないページ）は Step 4 で対象領域のみ再ラスタライズ＋旧オブジェクト掃除されるため重複 redaction を省略する（ただし `/Annots` 等で Layer 2 スキップが予想されるページは安全のため Step 2 で redaction を実行するか明示エラーとする）。
3. **Step 3（Layer 1 合成）**: `options.clean.is_layer1_enabled()` が真なら `clean::compose::apply_layer1_clean(&mut doc, &mut output_layout, &options.clean, cancel, progress)` を実行し、`OutputPageLayout.crop_box` と `OutputPageLayout.rotation = Rotation::Deg0` を更新する。
4. **Step 4（Layer 2 白地化）**: `options.clean.is_layer2_enabled()` が真なら `clean::enhance::apply_layer2_whiten(&mut doc, &mut output_layout, &options.clean, cancel, progress)` を実行し、ページ辞書と `OutputPageLayout` を更新、未到達オブジェクトを掃除する。
5. **Step 5（OCR / 透明テキスト / AI メタデータ）**: 既存の `pipeline::extract_ocr_after_split` と `pipeline::embed_ocr_text_layer` は更新済み `output_layout` に対してそのまま動作する。

---

## 3. Layer 1 座標数学と Form XObject 無劣化合成

PDF の座標変換行列 `cm = [a, b, c, d, e, f]` は **行ベクトル右乗算** `[x', y', 1] = [x, y, 1] * M` で定義される:

```text
      [ a  b  0 ]
M  =  [ c  d  0 ]     x' = a*x + c*y + e
      [ e  f  1 ]     y' = b*x + d*y + f
```

したがって、元 Form 座標 `p_form` に「① 正立化 `M_upright` → ② 傾き補正 `M_deskew` → ③ 統一ページ中央配置 `M_place`」の順で変換を適用する合成行列は **左から順に掛ける** `M_total = M_upright * M_deskew * M_place` となる。

### 3.1 元 `/Rotate` と非ゼロ原点 `CropBox` の正立化行列 `M_upright`

分割後出力ページの `CropBox = [x0, y0, x1, y1]`、表示サイズ `(W_disp, H_disp) = crop_box.display_size(rot)` とする。`src/pdf_text/coords.rs` の `pdf_user_to_display_pt`（左上原点 `(dx, dy)`）に対し、PDF 正立座標（左下原点、`x' = dx`, `y' = H_disp - dy`）へ写像する行列 `M_upright = [a, b, c, d, e, f]` は以下の 4 通りで厳密に一致する。

| 元 `/Rotate` | `(W_disp, H_disp)` | `x'` | `y'` | `M_upright = [a, b, c, d, e, f]` |
|---|---|---|---|---|
| `Deg0` | `(x1 - x0, y1 - y0)` | `x - x0` | `y - y0` | `[1, 0, 0, 1, -x0, -y0]` |
| `Deg90` | `(y1 - y0, x1 - x0)` | `y - y0` | `x1 - x` | `[0, -1, 1, 0, -y0, x1]` |
| `Deg180` | `(x1 - x0, y1 - y0)` | `x1 - x` | `y1 - y` | `[-1, 0, 0, -1, x1, y1]` |
| `Deg270` | `(y1 - y0, x1 - x0)` | `y1 - y` | `x - x0` | `[0, 1, -1, 0, y1, -x0]` |

### 3.2 傾き定義・回転行列 `M_deskew`・配置行列 `M_place`・クリップ

- **傾き角 `θ` の符号規約**:
  - 正立表示画像（左上原点・`+X` 右・`+Y` 下）上での水平線分の傾き角、および PDF 正立空間（左下原点・`+X` 右・`+Y` 上）での対応関係を次で固定する:
    - 画像上で右上がりに傾いた行を水平に直すには、PDF 正立空間で回転角 `φ = -θ`（反時計回り正）を適用し、画像配列上で水平にする際は角度 `α` の補間サンプリングを行う。単体テストでは既知角 `+2.0°` 回転した合成 PDF に対し `detect_skew_deg` と `M_deskew` を通した再描画画像が傾き `0.0° ± 0.2°` に戻ることを往復検証する。
- **傾き回転 `M_deskew`**（正立領域中心 `(cx, cy) = (W_disp / 2, H_disp / 2)` 中心、`φ` rad 回転）:
  - `T(-cx, -cy) * R(φ) * T(cx, cy)` を展開:
    `c = cos(φ)`, `s = sin(φ)`
    `M_deskew = [c, s, -s, c, cx - c*cx + s*cy, cy - s*cx - c*cy]`
- **版面矩形と配置行列 `M_place`**:
  - `content_box = NormalizedRect { x0, y0, x1, y1 }`（左上原点 `[0..1]`）を PDF 正立座標（左下原点）へ変換:
    - `bx0 = x0 * W_disp`, `bx1 = x1 * W_disp`
    - `by0 = (1.0 - y1) * H_disp`, `by1 = (1.0 - y0) * H_disp`
    - `cw = bx1 - bx0`, `ch = by1 - by0`
  - 出力ページ統一サイズ `(W_out, H_out)` に対し、`--unify-margins` 有効時は:
    - `scale = if cw > W_out || ch > H_out { (W_out / cw).min(H_out / ch) } else { 1.0 }`
    - `ox = (W_out - cw * scale) * 0.5 - bx0 * scale`
    - `oy = (H_out - ch * scale) * 0.5 - by0 * scale`
    - `M_place = [scale, 0, 0, scale, ox, oy]`
  - `--unify-margins` 無効時（`--crop-border` のみ等）は `W_out = W_disp`, `H_out = H_disp`, `scale = 1.0`, `ox = 0.0`, `oy = 0.0`（版面を元位置のまま黒枠のみクリップ、または `MarginMode::Trim` 時は `W_out = cw + 2*pad`, `H_out = ch + 2*pad`）。
- **出力ページコンテンツと辞書構築**:
  - クリップ矩形（配置後座標、常に軸平行）: `[cx0, cy0, cw * scale, ch * scale]`（ここで `cx0 = (W_out - cw * scale) * 0.5`, `cy0 = (H_out - ch * scale) * 0.5`）。
  - コンテンツストリーム: `q <cx0> <cy0> <cw*scale> <ch*scale> re W n <a b c d e f> cm /P0 Do Q`
  - 元ページの `/Contents`（単一ストリームまたはストリーム配列）は内容を結合した上で `/Type /XObject`, `/Subtype /Form`, `/FormType 1`, `/BBox [crop_box.x0, crop_box.y0, crop_box.x1, crop_box.y1]`, `/Resources <元ページResources>` として追加し、元ページの画像・フォント XObject の `ObjectId` 参照をそのまま維持する（再圧縮ゼロ）。
  - 出力ページ辞書は `/Rotate 0`, `/MediaBox [0, 0, W_out, H_out]`, `/CropBox [0, 0, W_out, H_out]` とし、`/Thumb` / `/TrimBox` / `/BleedBox` / `/ArtBox` は削除する。
  - `/Annots` が非空配列または非空参照として存在するページは当該ページのみ Form XObject 化をスキップし、`CleanSkipReason::Annotations` を記録して元ページ構造を保つ。

---

## 4. 画像処理アルゴリズム詳細仕様（Pure Rust）

### 4.1 向き判定と適応ノド分割（Phase 1a: `orientation.rs`, `detector/image.rs`）

- **向き修正 (`orientation.rs`)**:
  1. `clean.rotate_pages` に指定された入力ページへ、既存 `/Rotate` に加算する時計回り追加回転 `new_rot = (orig_rot + delta).rem_euclid(360)` を適用する。
  2. `clean.auto_rotate` 有効時、未指定ページの有効表示アスペクト比 `(display_width >= display_height)` の多数決でドキュメント主体（横長見開き主体 vs 縦長単ページ主体）を判定する。
  3. 多数派から 90° ズレた孤立ページについて、`detector::analyze_writing_direction_vote` の水平/垂直行スコアを比較し、90° 回転時に主体レイアウト・行方向と一致する向き（+90° または +270°）へ正規化する。180° 反転は自動実行しない。
- **適応ノド分割 (`detector/image.rs`)**:
  - `find_adaptive_gutter_split`:
    - `y_start = (0.10 * height).round()`, `y_end = (0.90 * height).round()`
    - `x_start = (0.45 * width).round()`, `x_end = (0.55 * width).round()`
    - 各列 `x ∈ [x_start..x_end)` の輝度標準偏差 `col_stddev` を計算し、`col_stddev <= gutter_threshold` の最長連続区間のうち最小分散列（同値なら中央に最も近い列）の中心を `split_frac = (x as f64 + 0.5) / width as f64` として返す。該当列がなければ `None`（従来の `0.5` フォールバック）。

### 4.2 傾き検出（Phase 1b: `deskew.rs`）

1. 分割後ページを `hayro` で `150 DPI`（長辺最大 `2048px`）の `u8`/`f32` グレースケール配列として描画する。
2. 外周 5% を除外した内側領域で平均・標準偏差に基づく局所しきい値（`v < mean - 0.5 * stddev.max(12.0)` かつ `v < 220.0`）により暗画素座標 `(px - cx, py - cy)` のリスト `dark_pts` を抽出する。
3. **安全ガード 1**: `dark_pts.len() < (inner_area * 0.005)`（白紙・極薄ページ）なら `0.0°` を即返す。
4. 角度 `α` ごとの評価関数 `dominant_projection_variance(dark_pts, α)`（[スパイク実測結果](../../../pbi/2026-12-18-01-scan-cleanup-spike-results.md) により校正）:
   - 回転座標 `rx = dx * cos(α) - dy * sin(α)`, `ry = dx * sin(α) + dy * cos(α)` を量子化ビン（`2px` 幅）で水平・垂直ヒストグラム `H[ry]`, `V[rx]` に加算し、`α = 0°` 時点で分散が大きい主軸（横書きなら `var(H)`、縦書きなら `var(V)`）を評価する。単純和 `var(H)+var(V)` による希釈を防ぎ、計算量は `O(|dark_pts|)` に保つ。
   - 粗探索: `-5.0°..=5.0°`（`0.5°` 刻み 21 点）→ 最良角 `α_coarse` 周辺 `[α_coarse - 0.6°, α_coarse + 0.6°]`（`0.05°` 刻み 25 点）で `α_best` を決定。
5. **安全ガード 2**: `|α_best| < 0.20°` または `score(α_best) / score(0.0).max(1e-9) < 1.05`（[スパイク実測結果](../../../pbi/2026-12-18-01-scan-cleanup-spike-results.md) に基づく校正値）なら `0.0°` を返す。

### 4.3 外周黒枠除去・版面抽出（Phase 1b: `border.rs`）

1. Deskew 済み 150 DPI 画像（`|θ| < 0.20°` のときは追加回転せず再利用、補正時のみ解析用 150 DPI 配列を双線形回転）から適応二値マスク `is_dark[y * w + x]` を作成する。
2. 4 近傍 BFS で連結成分を抽出し、各成分の `(area, min_x, min_y, max_x, max_y, touches_border, inner_cnt)` を算出する。
3. **外周黒枠・ノド縦筋除外**（[スパイク実測結果](../../../pbi/2026-12-18-01-scan-cleanup-spike-results.md) により校正）:
   - `touches_border == true` の成分のうち、`inner_frac = inner_cnt / area`・`fill = area / (bw * bh)` を計算し、解答用紙の大きな外枠罫線保護条件 **`inner_frac > 0.35 && fill < 0.25`** に該当**しない**成分を黒枠・影として除外する（実スキャンの U/L 字黒枠は `fill <= 0.023, inner_frac = 0.000` であるため外接矩形サイズではなく `inner_frac` で識別し誤保護を防ぐ）。
   - さらに外周 12% 帯域で行または列の暗画素密度 `> 0.60` が連続する黒帯、および左右ノド側 5% 帯域にある縦長成分（`bh >= 0.08*h && bh > 6 * bw`）を除外する。
4. **版面外接矩形と安全パディング**:
   - 残った非ノイズ成分（`area > 8px` 相当、かつ外周 4% 帯域内の孤立点 `area <= 16px` を除外）をすべて包含する最小矩形 `[bx0, by0, bx1, by1]` を求める。
   - 残存面積 `(bx1 - bx0) * (by1 - by0) < 0.10 * w * h` なら `[0.0, 0.0, 1.0, 1.0]` へフォールバック。
   - 2.5mm 相当パディング（`pad_px = 2.5 / 25.4 * effective_dpi`）を 4 辺へ加算して `[0, w] × [0, h]` にクランプし、正規化矩形 `NormalizedRect` を返す。

### 4.4 Layer 2 白地化・デスペックル・エンコード（Phase 2a/2b: `enhance.rs`, `encode.rs`）

1. **過剰拡大抑制＋省メモリ 1 パスラスタライズ**:
   - Layer 1 済み（または未指定時は Step 2 済み）ページ内の最大画像 XObject から推定ネイティブ解像度 `native_dpi = (img_px_max / drawn_pt_max) * 72.0` を算出。
   - 描画 DPI `target_dpi = if native_dpi >= 150.0 { options.dpi.min(native_dpi * 1.15) } else { options.dpi }`、さらに長辺 `<= 4200px` でクランプする。
   - [スパイク実測結果](../../../pbi/2026-12-18-01-scan-cleanup-spike-results.md) の知見に基づき、`hayro::RenderCache` は複数文書間で保持せず 1 ドキュメント処理完了ごとに破棄し、本番画像バッファも `f64` 全画素配列を作らず `u8` バッファ（`~25〜36 MiB`）と 1/8 縮小マップ（`< 0.5 MiB`）のみでインプレース処理する。
2. **背景照明面推定（厳密 O(W×H) 単調キュー閉操作）**:
   - `u8` RGB/Gray 画像から輝度 `Y = 0.299 R + 0.587 G + 0.114 B` の 8×8 平均縮小マップ `(w8, h8)` を生成する（1 頁あたり実測 `32〜100ms`）。
   - 1 次元スライディング最大値フィルタ（水平→垂直）＋ 1 次元スライディング最小値フィルタ（水平→垂直）を単調デキュー（`VecDeque`）で適用する（ウィンドウ半径 `r = ((w8 as f64) * 0.025).round().max(2.0) as usize`）。
   - 正規化ループ内で `ero` 1/8 縮小マップから双線形補間値 `B(x, y)` をオンザフライ計算して除算正規化する（フル解像度 `B` バッファを別途確保しない）。
3. **除算正規化＋色相保持ソフト白地化**:
   - `white_point = 250.0 - 30.0 * strength`, `black_point = 15.0 * strength`（`strength ∈ [0.0, 1.0]`）
   - `Y_norm = (Y * 255.0 / B_y.max(32.0)).min(255.0)`
   - `Y_out = ((Y_norm - black_point) / (white_point - black_point)).clamp(0.0, 1.0) * 255.0`
   - カラー画素補正: `gain = Y_out / Y_norm.max(1.0)` で `(r', g', b') = (R * 255/B_y * gain, ...)` を求め、さらに `Y_out > 238.0` の領域では係数 `t = ((Y_out - 238.0) / 17.0).clamp(0.0, 1.0)` で純無彩色 `(Y_out, Y_out, Y_out)` へ滑らかに寄せる（薄い紙の色カブリを純白 `#FFFFFF` に落としつつ赤字・地図・写真の色を保持）。
4. **彩度判定（`CleanMode::Auto`）**:
   - `(max(R,G,B) - min(R,G,B)) > 24 && min(R,G,B) < 220` を満たす有彩色画素の全体比率が `>= 0.001`（0.1%）なら `ColorClass::Color`、未満なら `ColorClass::Gray`。
5. **保守的デスペックル（`--despeckle`）**:
   - `scale = (target_dpi / 300.0).max(0.5)`、許容最大バウンディングサイズ `max_dim = (3.0 * scale).round() as usize`。
   - 適応二値化した暗画素の 4 近傍連結成分のうち `bw <= max_dim && bh <= max_dim` かつ外接矩形の周囲 1px〜`ring`（約 `2.5mm` の 1/3、`((8.0 * scale).round() as usize).max(4)` px）以内に他の暗画素が存在しない完全孤立成分のみを `255`（純白）で埋める。これにより句読点（、。）、濁点・半濁点（゛゜）、小数点、ルビは隣接インク近傍にあるため除去されない。
6. **Sauvola 適応二値化（`CleanMode::Mono`）＋エンコード (`encode.rs`)**:
   - 積分画像 `I` と二乗積分画像 `I2` を構築し、窓半径 `win_r = (15.0 * target_dpi / 300.0).round().max(5.0) as usize`、`k = 0.25`, `R = 128.0` で `T(x, y) = mean * (1 + k * (stddev / R - 1))` を計算、`O(W×H)` で 1bit パックビットマップ化（白=`1`→黒=`1` の PDF `/BlackIs1 false` 規約に合わせる）。
   - `fax::encoder::Encoder::encode` で CCITT Group 4 ストリーム（`/Filter /CCITTFaxDecode`, `/DecodeParms << /K -1 /Columns W /Rows H /BlackIs1 false >>`, `/ColorSpace /DeviceGray`, `/BitsPerComponent 1`）を生成。
   - `Gray` / `Color` は `image` クレートの純 Rust `jpeg` エンコーダ（品質 85）で `/Filter /DCTDecode`（`/DeviceGray` または `/DeviceRGB`）ストリームを生成。
   - 出力ページの `/Contents` を `q <W_pt> 0 0 <H_pt> 0 0 cm /Im0 Do Q` に置換し、`lopdf` の到達性走査（`redact::cleanup::reachable_objects` 相当を共通化）で旧 Form/画像オブジェクトを破棄する。

---

## 5. CLI フラグ構文とテストガード（CLI-first パリティ）

### 5.1 新規フラグ定義とパーサ規則（`src/cli.rs`）

概要設計 Section 3.1 の 16 フラグをすべて `Cli` 構造体へ定義する。個別書式パーサの厳密仕様:
- `--rotate-pages <P:DEG,...>`: 各要素は `<1-based page>:<deg>`。`deg` は `0`, `90`, `180`, `270`, `-90` 等 90 の倍数のみ許可し、入力ページ既存 `/Rotate` への時計回り追加回転角として `Rotation::from_degrees` で正規化する。非 90 の倍数や重複ページ衝突は `PdfukeiError::InvalidRotatePageSpec`。
- `--content-box <P:X0,Y0,X1,Y1,...>`: `;` または空白は使わず、カンマ区切りを崩さないよう **セミコロンまたは繰り返しか複数値対応** に注意する。
  - **重要（`clap` カンマ衝突の回避）**: `P:X0,Y0,X1,Y1` の中に `,` を含むため、`clap` の `value_delimiter = ','` は使えない。そのため `--content-box` は `action = clap::ArgAction::Append`（複数回指定または `;` 区切り：`--content-box 1:0.05,0.05,0.95,0.95;2:0.08,0.04,0.92,0.96`）をサポートする！この仕様をここで確定して `cli.rs` と `README.md` で統一する。
- `--clean-mode-pages <P:auto|gray|mono|off,...>`: カンマ区切り（値内にカンマがないため既存の `value_delimiter = ','` と統一）。同一ページ重複で異なるモード指定時はエラー。
- `--no-clean-pages <P,...>`: 既存の `--keep-pages` 等と同じ `value_delimiter = ','`、0 ページは `ZeroPageNumber`。

### 5.2 アーキテクチャガード拡張（`tests/architecture_guard.rs`）

既存の `cli_flags_cover_every_page_override_action` と同じく、以下をガードテスト化する:
- `CleanMode` / `PageCleanModeOverride` のすべてのバリアントが `--clean-mode` / `--clean-mode-pages` の値として CLI から到達可能であること。
- `MarginMode` の全バリアントが `--margin-mode` の値として CLI から到達可能であること。
- `CleanOptions::default()` 時は従来 `split_pdf_bytes` とバイト完全一致（I1 維持）。
- `Cargo.lock` に C 依存の画像/PDF ライブラリが追加されていないこと（Pure Rust `image/jpeg` 確認）。

---

## 6. GUI 契約（Phase 3）と投機実行エンジン（Phase 4）

### 6.1 GUI 設定永続化と JS モジュール境界（`gui/dist/`）

- `gui/dist/settings.js`:
  - `DEFAULT_OPTIONS` に後方互換で `clean` ネストオブジェクトを追加:
    ```js
    clean: {
      enabled: false,         // --clean
      autoRotate: false,      // --auto-rotate
      adaptiveGutter: false,  // --adaptive-gutter
      marginMode: "keep-size",// --margin-mode
      whiten: false,          // --whiten
      whitenStrength: 0.5,    // --whiten-strength
      despeckle: false,       // --despeckle
      cleanMode: "auto",      // --clean-mode
      cleanDpi: 300,          // --clean-dpi
    }
    ```
  - 旧バージョン（`clean` キー欠落）の `localStorage` JSON 読み込み時も `sanitizeOptions` が安全に既定値を補完する。
- 新設 `gui/dist/clean_controls.js`:
  - ページ単位オーバーライドの純粋状態管理（`rotatePages[filePath][inputPage]`, `contentBoxes[filePath][outputPage]`, `cleanModePages[filePath][outputPage]`, `noCleanPages[filePath]`）と 4 辺ドラッグ座標クランプ（最小版面幅/高さ `>= 0.05` 保証、範囲 `[0, 1]` クランプ）を純粋 JS 関数として切り出し、`node --test gui/tests/clean_controls.test.mjs` で単体検証できるようにする。

### 6.2 Phase 4: 投機実行コア（`src/speculative.rs` + Tauri State）

```text
[Idle]
  │ schedule_speculative_job(key, options, ocr_opts, ai_opts)
  ▼ (300ms デバウンス後、非ネットワーク条件判定)
[Running(job_id, cancel_flag, shared_future)]
  ├── 設定/ファイル変更・削除・終了 ─▶ cancel_flag.store(true) ─▶ [Cancelled] (破棄・再スケジュール)
  ├── 完了（成功）───────────────────▶ LRUキャッシュ格納(最大2件 / 256MB) ─▶ [Ready]
  └── 実行ボタン押下（指紋一致）──────▶ take_or_join() で実行中ハンドル合流 ─▶ 完了後保存
```

詳細契約:
1. **指紋 `SpeculativeKey`**:
   - `(canonical_input_path: PathBuf, file_size: u64, modified_ns: u128, options_digest: [u8; 32])`
   - `options_digest` には `SplitOptions`（`page_overrides` 含む）・`CleanOptions`・ローカル実行時の `OcrOptions`（`engine`, `model`, `model_dir`, `min_score`, `force_ocr`）を正規化シリアライズして SHA-256 化した値を入れる。**`output_dir`, `force`, `ai` 設定は処理結果の PDF 内容自体（メタデータ埋め込み前）を左右しない場合のみ分離するか、安全のため `ai` が `Auto`/`Heuristic` 完結なら含め、`OpenAiCompat` 指定時は「ローカル分割＋清書＋OCR 結果のみキャッシュ」として外部 API 呼び出しは保存時のみ実行する**。
2. **外部通信ゼロ保証**:
   - 投機タスク起動前に `ocr_model_ready_locally(&ocr_options)` をチェックし、未取得でダウンロードが必要な場合、または `ai_provider == OpenAiCompat` の場合は**ネットワークを伴う段を投機対象から外す**（ローカルで完結する `split + clean`（＋モデル既取得時のみ `ocr`）まで先読みして完了とする）。
3. **途中合流（Join）プロトコル**:
   - `SpeculativeManager`（`Arc<Mutex<...>>` + `Condvar` または `tokio::sync::watch`）が実行中ジョブの `(SpeculativeKey, Arc<AtomicBool>, JoinHandle / SharedResult)` を管理する。
   - `process_batch` 実行時にキーが一致する `Ready` エントリがあればキャッシュから取り出し（`Document` を移動・消費し即保存）、`Running` エントリがあれば新規実行せず進行中タスクの完了を待って合流する。別ファイル・不一致キーは通常通り実行する。
4. **抑制並列プールと LRU 上限**:
   - 専用 `rayon::ThreadPoolBuilder::new().num_threads((available_parallelism / 2).max(1))` 上で投機処理を実行し、メイン UI スレッドやプレビュー描画とリソースを奪い合わない。
   - `SpeculativeCache` は `approx_bytes`（入力生バイト長＋ラスタ画像・ドキュメント推定サイズ）合計 `<= 256 * 1024 * 1024` かつエントリ数 `<= 2` に保ち、超過時は最古参照エントリを即時破棄する。
5. **After プレビューへのキャッシュ流用**:
   - `render_cleaned_page_preview(path, output_page_number, options, ...)` はまず `SpeculativeCache` の `Ready` 結果（または生成済みプレビュー PNG マップ）を参照し、ヒット時は `hayro` 再描画またはキャッシュ PNG を即返却して二重計算を防ぐ。
