# 設計書: 上下 2 分割（Top/Bottom Split）対応

- 日付: 2026-12-19
- 対象リポジトリ: `pdfukei`（Rust CLI + Tauri GUI）
- 状態: ブレスト承認済み（セクション 1・2 承認）

## 背景と目的

現行の `pdfukei` は横長見開き（左右 2 分割）のみを想定しており、上綴じ冊子や縦長 2-up プリントのような「上下に 2 分割すべきページ」に対応できていない。

### 具体例（動機となった実 PDF）

- `kokugo-mondai (6).pdf` P.2: `842×1190pt`（A3 縦、アスペクト比 `0.71`、`/Rotate 90°`）
- 上半分は白紙、中央に水平方向の折り目・ホッチキス跡、下半分に正立した縦書き入試問題の表紙が配置されている
- 現行バージョンでは横長候補（`display_width / display_height >= 1.2`）のみが自動検出対象であり、手動オーバーライドも `split / keep / left / right / drop` の左右前提しかないため、自動・手動のどちらでも上下分割できなかった

### 幾何学上の本質的な課題

A3 縦（`842×1190pt`）や B4 縦（`729×1032pt`）の上下見開きは、**通常の A4 縦単ページ（`595×842pt`）や B5 縦単ページ（`516×729pt`）とアスペクト比が完全に同一（`0.71`）**である。そのため単純に縦横比の逆数（`display_height / display_width >= 1.2`）だけで全縦長ページを自動検出すると、問題間の余白や章末後半の白紙を持つ通常の A4 縦単ページを誤って上下 2 分割する危険が高い。

## 決定事項（ブレスト記録）

| # | 論点 | 選択 | 要旨 |
|---|---|---|---|
| 1 | 対象パターン | 混在 PDF＋自動/手動両対応 | ファイル内で通常ページ・左右見開き・上下見開きが混在しうる前提で、自動検出とページ単位手動指定の両方に対応する |
| 2 | 自動検出の安全方針 | 既定 ON（安全条件つき） | 大判縦長（B4/A3 縦等）・同ファイル内 2 倍サイズ整合・超縦長のみ既定で水平ノド判定し、通常 A4 縦の誤分割を防ぐ。`--split-axis tb` で A4 縦 2-up 等の自動検出にも対応 |
| 3 | 出力順・片面保持 | `ttb` 既定＋`btt` 切替・片面同等対応 | 既定は上→下（`ttb`）、下→上（`btt`）も切替可。上のみ／下のみ保持・白紙片面自動削除・`--redact-hidden`・`--adaptive-gutter`・`--overlap` を左右分割と同等対応 |
| 4 | 設計アプローチ | 案 A（`SplitAxis`＋転置 CV） | `SplitAxis::{LeftRight, TopBottom}` を導入し既存左右バリアントは 100% 後方互換を維持。グレースケール画像を転置して既存 CV 判定・解答用紙保護・適応ノド・片面白紙判定を重複ゼロで再利用する |

## 不変条件との整合

本設計は `docs/domain-notes.md` および `tests/guards/` の全不変条件を維持する。

- **I1（無劣化クロップ分割）**: 画像ストリームを再圧縮せず、`CropBox` の書き換えとコンテンツストリーム共有のみで分割する（`--redact-hidden` および Layer 2 白地化・湾曲補正は従来どおり明示オプトイン）。
- **I2（`/Rotate` 0/90/180/270 正確性）**: 表示座標系の上下分割と出力順を 4 回転すべてで厳密に一致させる。
- **I3（ピュア Rust）**: 外部システム PDF ライブラリを導入しない。
- **I4（ゼロビルド GUI）**: `gui/dist/` はバンドラ不使用のバニラ HTML/CSS/ES Modules を維持する。
- **I5・I6（コア共有・CLI-first パリティ）**: 検出・分割・プレビュー・投機キャッシュ指紋はすべてルート `pdfukei` クレートに実装し、CLI 契約を先に確定してから Tauri GUI を薄いラッパーとして接続する。
- **後方互換性**: 既存の左右分割バリアント・ログ出力（`tests/guards/decision_display_parity.rs`）・CLI JSON の既存キー・GUI `localStorage` 保存設定の互換性を壊さない。

## 1. 幾何計算（`src/geometry.rs`）

「水平（Horizontal）／垂直（Vertical）」は「分割線の向き」と「ページ配列の向き」で意味が逆転しやすく誤読を招くため、公開型名は `SplitAxis` のバリアントとして方向が自明な **`LeftRight` / `TopBottom`** を採用する。

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    LeftRight,
    TopBottom,
}
```

`PdfRect` に以下の 2 メソッドを追加する。`split_frac` は**表示上端からの比率**（`[0.001, 0.999]` にクランプ、非有限値・`NaN` は `0.5` にフォールバック）、`overlap` は表示高さに対する比率（`[0.0, 0.499]` にクランプ）とする。

- `pub fn split_visual_top_bottom(self, rotation: Rotation, overlap: f64) -> (PdfRect, PdfRect)`
  - `self.split_visual_top_bottom_at(rotation, 0.5, overlap)` を呼ぶ。
- `pub fn split_visual_top_bottom_at(self, rotation: Rotation, split_frac: f64, overlap: f64) -> (PdfRect, PdfRect)`

### 4 回転の厳密な座標変換式

戻り値は `(top_rect, bottom_rect)`。`w = self.width()`、`h = self.height()`。

| `/Rotate` | 表示上端 | `cut` | `ov` | `top_rect` | `bottom_rect` |
|---:|---|---|---|---|---|
| `Deg0` | `+Y`（`y1`） | `y1 - h * split_frac` | `h * overlap` | `[x0, (cut - ov).max(y0), x1, y1]` | `[x0, y0, x1, (cut + ov).min(y1)]` |
| `Deg90` | `-X`（`x0`） | `x0 + w * split_frac` | `w * overlap` | `[x0, y0, (cut + ov).min(x1), y1]` | `[(cut - ov).max(x0), y0, x1, y1]` |
| `Deg180` | `-Y`（`y0`） | `y0 + h * split_frac` | `h * overlap` | `[x0, y0, x1, (cut + ov).min(y1)]` | `[x0, (cut - ov).max(y0), x1, y1]` |
| `Deg270` | `+X`（`x1`） | `x1 - w * split_frac` | `w * overlap` | `[(cut - ov).max(x0), y0, x1, y1]` | `[x0, y0, (cut + ov).min(x1), y1]` |

### 数学的検証恒等式

ページを反時計回りに 90°（`rot - 90°`）回すと「表示の上」が「表示の左」、「表示の下」が「表示の右」に移るため、全 4 回転・任意の非ゼロ原点矩形・非対称 `split_frac`・`overlap` に対して次式が恒等的に成立する。

```rust
rect.split_visual_top_bottom_at(rot, frac, ov)
    == rect.split_visual_left_right_at(Rotation::from_degrees(rot.degrees() - 90), frac, ov)
```

単体テストでこの恒等式を検証し、符号・辺取り違いバグを構造的に排除する。

### 実例検証（`kokugo-mondai (6).pdf` P.2）

- 生座標（ユーザー空間）: `[0, 0, 1190, 842]`、`/Rotate 90`、表示サイズ: `842×1190pt`
- `split_frac = 0.5, overlap = 0.0` の場合:
  - `cut = 0 + 1190 * 0.5 = 595`
  - `top_rect = [0, 0, 595, 842]`（表示上半分: 白紙、表示サイズ `842×595pt`）
  - `bottom_rect = [595, 0, 1190, 842]`（表示下半分: 縦書き表紙、表示サイズ `842×595pt`）

## 2. 型モデルと後方互換（`src/detector/mod.rs`, `src/splitter.rs`, `src/preview.rs`）

### 新規オプション型

- `SplitAxisMode`: `Auto`（`"auto"`、既定）/ `LeftRight`（`"lr"`）/ `TopBottom`（`"tb"`）
- `VerticalOrder`: `TopToBottom`（`"ttb"`、既定）/ `BottomToTop`（`"btt"`）
- いずれも `FromStr` / コード文字列変換を持ち、`SplitOptions` と `DetectorConfig` の両方に `split_axis: SplitAxisMode` と `vertical_order: VerticalOrder` を追加する。
- `SplitOptions::fingerprint()` の網羅分解に `split_axis` と `vertical_order` を必ず組み込み（および `page_overrides` の新 `as_code()` をそのままハッシュ化）、`SpeculativeKey` が全設定変更を正確に検知できるようにする。

### `PageOverride` の拡張

既存の 5 バリアント（`ForceSplit` / `ForceKeep` / `ForceLeftOnly` / `ForceRightOnly` / `ForceDrop`）は無変更で維持し、3 バリアントを追加する。

| バリアント | 文字列コード（`as_code()`） | 意味 |
|---|---|---|
| `ForceSplitTopBottom` | `"split_tb"` | 手動で上下 2 分割 |
| `ForceTopOnly` | `"top"` | 手動で上半分のみ出力（下半分削除） |
| `ForceBottomOnly` | `"bottom"` | 手動で下半分のみ出力（上半分削除） |

### `SplitDecision` の拡張と表示テーブル

既存の 5 バリアントの `format_log()`・`action_code()`・`action_label()`・`reason_code()`・`reason_text()` は 1 文字も変更しない（`tests/guards/decision_display_parity.rs` 厳守）。追加する 3 バリアントは以下のとおり。

| バリアント | `should_split()` | 出力枚数 | `action_code()` | `action_label()` | `split_axis()` | `reason_code()` | `reason_text()`（日本語） |
|---|---:|---:|---|---|---|---|---|
| `SplitVerticalSpread(SplitReason::AspectRatioOnly)` | `true` | `2` | `"split_tb"` | `"SPLTV"` | `Some(TopBottom)` | `"split_tb_ratio"` | `上下見開き分割（アスペクト比判定のみ）` |
| `SplitVerticalSpread(SplitReason::VisualGutter { min_col_stddev, page_stddev })` | `true` | `2` | `"split_tb"` | `"SPLTV"` | `Some(TopBottom)` | `"split_tb_gutter"` | `上下見開き分割（水平ノド検出: 最小行σ={min_col_stddev:.1}, 全体σ={page_stddev:.1}）` |
| `SplitVerticalSpread(SplitReason::ManualOverride)` | `true` | `2` | `"split_tb"` | `"SPLTV"` | `Some(TopBottom)` | `"split_tb_manual"` | `手動指定により上下2分割` |
| `KeepTopOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev })` | `false` | `1` | `"top"` | `"TOP"` | `Some(TopBottom)` | `"top_blank_bottom"` | `上ページのみ出力（下半分がほぼ白紙: σ={blank_half_stddev:.1}）` |
| `KeepTopOnly(HalfKeepReason::ManualOverride)` | `false` | `1` | `"top"` | `"TOP"` | `Some(TopBottom)` | `"top_manual"` | `手動指定により上半分のみ出力（下半分を削除）` |
| `KeepBottomOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev })` | `false` | `1` | `"bottom"` | `"BOT"` | `Some(TopBottom)` | `"bottom_blank_top"` | `下ページのみ出力（上半分がほぼ白紙: σ={blank_half_stddev:.1}）` |
| `KeepBottomOnly(HalfKeepReason::ManualOverride)` | `false` | `1` | `"bottom"` | `"BOT"` | `Some(TopBottom)` | `"bottom_manual"` | `手動指定により下半分のみ出力（上半分を削除）` |

既存バリアントの `split_axis()` は、`SplitSpread` / `KeepLeftOnly` / `KeepRightOnly` が `Some(SplitAxis::LeftRight)`、`KeepSingle` / `DropPage` が `None` を返す。`log_detail()` の英語表現は左右の文言を踏襲しつつ軸が分かる形式（例: `horizontal gutter detected: min_row_stddev=..., page_stddev=...`, `bottom half nearly blank: stddev=...`, `top half nearly blank: stddev=...`）とする。

### `PageDetection` / `PageInspection` / `PageInspectionDto`

- `PageDetection`: `top_half_blank: bool` と `bottom_half_blank: bool` を追加する。`split_frac: Option<f64>` は左右分割では表示左端からの比率、上下分割では表示上端からの比率を表す。
- `PageInspection` および `PageInspectionDto`（GUI は camelCase、CLI `--dry-run --format json` は既存 `snake_case_keys` 経由で自動変換）に以下を追記する（既存キーは一切変更・削除しない）。
  - `topHalfBlank` / `top_half_blank`: `bool`
  - `bottomHalfBlank` / `bottom_half_blank`: `bool`
  - `splitAxis` / `split_axis`: `Option<&'static str>`（`"lr"` / `"tb"` / `null`）
  - `splitFrac` / `split_frac`: `Option<f64>`

## 3. 安全条件つき自動検出と転置ベース共通 CV（`src/detector/mod.rs`, `src/detector/image.rs`）

### 軸別の候補選定ルール

各ページについて表示サイズ `(w, h) = (display_width, display_height)`、短辺 `short_side = w.min(h)`、長辺 `long_side = w.max(h)` を求める。

1. **左右候補**: `split_axis != SplitAxisMode::TopBottom && w / h >= config.ratio`（従来どおり）。
2. **上下候補**: `split_axis != SplitAxisMode::LeftRight && h / w >= config.ratio` かつ以下の安全条件を満たすこと。
   - `split_axis == SplitAxisMode::TopBottom`: 無条件に候補化（A4 縦 2-up・B5 縦 2-up 等の明示対応）。
   - `split_axis == SplitAxisMode::Auto`: 次の **いずれか 1 つ** を満たす場合のみ候補化する。
     1. **大判縦長**: `short_side >= 680.0 && long_side >= 950.0`
        - 対象例: B4 縦（`729×1032pt`）、A3 縦（`842×1191pt`）、Tabloid 縦（`792×1224pt`）
        - 除外例: A4 縦（`595×842pt`）、B5 縦（`516×729pt`）、Letter 縦（`612×792pt`）、US Legal 縦（`612×1008pt`、`short_side = 612 < 680`）
     2. **同ファイル内 2 倍サイズ整合**: 同じ PDF 内に `(w, h / 2.0)` または 90° 回転した `(h / 2.0, w)` と両辺 `±15%` 以内で一致するページが存在する（縮小スキャン混在 PDF に対応。付箋のような極小ページだけで誤一致しないよう、比較対象は両辺がともに一致することを要求する）。
     3. **超縦長**: `h / w >= 1.85`（US Legal の `1.647` を明確に上回り、A4 縦 2 枚縦積み `2.83` 等を捕捉）。

`config.ratio` の既定値 `1.2` の下で左右候補と上下候補が同時に真になることはない（`w / h >= 1.2` と `h / w >= 1.2` は排他）。`ratio == 1.0` の正方形境界では左右候補を優先する。

### `--no-visual` 併用時の安全規則

- `split_axis == SplitAxisMode::Auto` かつ `--no-visual`: 縦長候補は自動分割しない（視覚検査なしで A3/B4 ポスター等の単ページを誤分割しないため）。
- `split_axis == SplitAxisMode::TopBottom` かつ `--no-visual`: 利用者の明示指定を尊重し、比率のみで `SplitVerticalSpread(SplitReason::AspectRatioOnly)` とする。

### 転置ベース共通 CV 解析

上下候補（および `adaptive_gutter` 有効時の手動上下オーバーライド）では、`transpose_grayscale(gray, width, height)` により `(x, y)` を `(y, x)` に配置した `(height, width)` バッファを作成する。これにより以下が自動的に対応づく。

- 元画像の水平帯（行 `y`）↔ 転置画像の垂直帯（列 `x' = y`）
- 元画像の表示上半分（`y < h/2`）↔ 転置画像の左半分（`x' < h/2`）
- 元画像の表示下半分（`y >= h/2`）↔ 転置画像の右半分（`x' >= h/2`）
- 元画像の表示上端からの `split_frac` ↔ 転置画像の表示左端からの `split_frac`

転置バッファに対して既存の `analyze_grayscale_gutter` / `analyze_grayscale_gutter_adaptive`・`analyze_grid_structure`（解答用紙・罫線グリッド保護）・`find_adaptive_gutter_split`（`±5%` 適応ノド探索）・`analyze_spread_halves_blankness_at`（片面白紙判定）を**ロジック重複ゼロでそのまま呼び出し**、結果の左右を上下へ写像する（`SplitSpread` → `SplitVerticalSpread`、`KeepLeftOnly` → `KeepTopOnly`、`KeepRightOnly` → `KeepBottomOnly`、`left_half_blank` → `top_half_blank`、`right_half_blank` → `bottom_half_blank`）。

### 書字方向投票・視覚レンダリング判定・`--auto-rotate` との整合

- **書字方向投票**: `analyze_writing_direction_vote` は**必ず非転置の元画像**に対して実行する（転置すると縦書き・横書きが逆転するため）。上下見開きページでは水平ノドによる行ノイズを避けるため、非転置画像でそのまま評価するか `is_spread = false` で渡す（縦書き冊子の書字方向判定を壊さない）。
- **`needs_visual_spread` の更新**: `analyze_document_with_cancel` で `hayro` PDF をパースする条件に、上記安全条件を満たす上下候補ページと、`adaptive_gutter == true` 時の `ForceSplitTopBottom` / `ForceTopOnly` / `ForceBottomOnly` を必ず含める。
- **`--auto-rotate` との整合**: `src/clean/orientation.rs` はすでに `TextAxis` 優勢度で 90°/270° 回転対象を判定している。縦書き混在文書で正立した縦長上下見開きページが誤って 90° 回転されないことを統合テストで確認する。

## 4. 下流パイプライン連携（`src/splitter.rs`, `src/redact/mod.rs`, `src/clean/`, `src/speculative.rs`）

- **`plan_output_pages`**:
  - `SplitDecision::SplitVerticalSpread(_)`: `info.effective_box.split_visual_top_bottom_at(info.rotation, split_frac, options.overlap)` を呼び出し、`options.vertical_order` が `TopToBottom` なら `[top_box, bottom_box]`、`BottomToTop` なら `[bottom_box, top_box]` の順で 2 ページ計画を生成する。
  - `SplitDecision::KeepTopOnly(_) | SplitDecision::KeepBottomOnly(_)`: `top_box` または `bottom_box` を `crop_box` に設定する。`options.redact_hidden` 有効かつ Layer 2 置換対象外の場合は、既存と同じ `RedactPageTarget { page_id, page_number, original_box, kept_box }` をそのまま生成する（`src/redact/` 自体は矩形ベースで動作するため無変更で上下片面除去に対応する）。
- **集計式の一致**: `splitter.rs` と `preview.rs`（`tests/guards/load_analyze_parity.rs`）の双方で、`split_count` は `SplitSpread | SplitVerticalSpread`、`dropped_count` は `DropPage | KeepLeftOnly | KeepRightOnly | KeepTopOnly | KeepBottomOnly` を計上する。
- **清書・湾曲補正・OCR・削除オブジェクト掃除**: すべて分割後の `OutputPageLayout` 上で動作するため、上下分割ページにも透過的に適用される。

## 5. CLI・JSON 契約（`src/cli.rs`, `src/main.rs`, `README.md`, `docs/**/cli.html`）

### 新規 CLI フラグ

| フラグ | 値・既定値 | 説明 |
|---|---|---|
| `--split-axis` | `<auto\|lr\|tb>`（既定 `auto`） | 自動検出する分割軸（`auto`: 安全条件つき両軸、`lr`: 左右のみ、`tb`: A4 縦 2-up 含む縦長全体も対象） |
| `--vertical-order` | `<ttb\|btt>`（既定 `ttb`） | 上下分割時の出力順（`ttb`: 上→下、`btt`: 下→上） |
| `--split-tb-pages` | `<P,...>` | 1 始まりページ番号指定で上下 2 分割を強制 |
| `--top-pages` | `<P,...>` | 1 始まりページ番号指定で上半分のみ出力を強制 |
| `--bottom-pages` | `<P,...>` | 1 始まりページ番号指定で下半分のみ出力を強制 |

- 既存の 5 オーバーライド（`--keep-pages` / `--split-pages` / `--left-pages` / `--right-pages` / `--drop-pages`）と新規 3 オーバーライドを合わせた全 8 フラグ間で、同一ページの重複指定時は `PdfukeiError::ConflictingPageOverride(page)`、0 指定時は `PdfukeiError::ZeroPageNumber { flag }` で即時エラーとする。
- `--help`・`README.md` オプション表・`docs/cli.html`・`docs/en/cli.html` を完全同期し、`tests/guards/cli_help_parity.rs` と `tests/guards/docs_site.rs` を通す。

### JSON 契約（`--dry-run --format json` / GUI IPC）

- `action` / `auto_action` の値域に `"split_tb"`, `"top"`, `"bottom"` を追加する。
- `top_half_blank` / `bottom_half_blank` / `split_axis`（`"lr" | "tb" | null`）/ `split_frac` を追加する（既存キーは不変）。

## 6. GUI プレビュー・手動切替・詳細設定（`gui/`）

- **Tauri バックエンド（`gui/src-tauri/src/main.rs`）**:
  - `GuiSplitOptions` に `splitAxis`（`"auto" | "lr" | "tb"`）と `verticalOrder`（`"ttb" | "btt"`）を追加してコア `SplitOptions` へ変換する。
  - `parse_page_overrides` で `"split_tb"`, `"top"`, `"bottom"` を受理する（不正値・0 ページ番号は既存どおりエラー）。
- **設定永続化（`gui/dist/settings.js`）**:
  - `DEFAULT_OPTIONS` と `sanitizeOptions` に `splitAxis: "auto"`, `verticalOrder: "ttb"` を追加する。旧バージョンの `localStorage` JSON に両キーがなくても安全に既定値を補完する。
- **サイドバー「詳細設定」（`gui/dist/index.html`）**:
  - `分割方向`（`自動 | 左右のみ | 上下`）と `上下分割の出力順`（`上 → 下 | 下 → 上`）を追加し、既定値から変更された場合に既存の `変更あり` バッジを点灯させる。
  - `--redact-hidden` のチェックボックス文言を「片面出力（左/右/上/下のみ）で外した側の画像データを除去（再符号化・未対応形式はエラー）」へ更新する。
- **ページ判定バーの手動切替（`gui/dist/index.html`, `gui/dist/app.js`, 純粋ヘルパ ES Module）**:
  - 9 択の横長化を避け、既存 6 択セグメントの隣にコンパクトな **`左右 | 上下`** 軸トグルを配置する（初期値は自動判定軸 `pageInfo.splitAxis`、未分割ページは縦横比から推定）。
  - 選択軸に応じて 6 択のラベルと送信値を切り替える:
    - `左右`: `自動 | 2分割 | 単ページ | 左のみ | 右のみ | 削除`（送信値: `auto | split | keep | left | right | drop`）
    - `上下`: `自動 | 上下2分割 | 単ページ | 上のみ | 下のみ | 削除`（送信値: `auto | split_tb | keep | top | bottom | drop`）
  - 軸切替・オーバーライド正規化・オーバーレイ状態計算は DOM 非依存の純粋 ES Module（例: `gui/dist/split_controls.js`）に切り出し、`node --test gui/tests/*.test.mjs` で単体検証する。
- **Before プレビューオーバーレイ（`gui/dist/app.js`, `gui/dist/styles.css`）**:
  - `action` が `"split_tb" | "top" | "bottom"` のとき `.split-overlay.is-vertical` を付与し、以下を描画する。
    - 赤い水平破線（位置は `top: ${(pageInfo.splitFrac ?? 0.5) * 100}%`）
    - 左右端の水平トンボ
    - 上下オーバーラップ帯（`overlap * 2 * 100%` の高さ、最大 95%）
    - 削除マスク（`.mask-top` / `.mask-bottom`）
    - 上下出力バッジ（`出力 1・上` / `出力 2・下`、`btt` 時は逆順、片面時は `出力・下` / `削除・上` または `出力・上` / `削除・下`）
  - 既存の左右アクション時は `left: ${(pageInfo.splitFrac ?? 0.5) * 100}%`（未指定時は中央 50%）と従来スタイルを維持する。
- **ページ絞り込み**: 「分割のみ」フィルタは `action === "split" || action === "split_tb"` を対象にする。
- **投機実行キャッシュ**: `src/speculative.rs` の指紋（`SplitOptions::fingerprint()`）を通じて、`splitAxis`・`verticalOrder`・上下オーバーライド変更時に進行中ジョブをキャンセル・破棄する。

## 7. 垂直スライス PBI 分割と検証方針

全体規模は約 15 SP かつ独立した 3 価値単位に分割できるため、CLI-first パリティ不変条件（I5 / I6）に沿って次の 3 本の垂直スライス PBI に分割する。

| 順番 | PBI | 見積もり | 価値単位 |
|---|---|---:|---|
| 1 | `pbi/archive/2026-12-19-01-feat-top-bottom-split-core-and-cli.md` | 5 SP | CLI / ライブラリから任意ページ（`/Rotate` 0/90/180/270 含む）を無劣化で上下 2 分割・上のみ・下のみ出力（出力順・重なり・適応ノド・隠れ側除去・JSON 契約込み） |
| 2 | `pbi/archive/2026-12-19-02-feat-top-bottom-auto-detection.md` | 5 SP | 混在 PDF で大判縦長・2 倍サイズ整合・超縦長の上下見開きを安全条件つきで自動検出・水平ノド分割・解答用紙保護・白紙片面自動削除（`--split-axis auto\|lr\|tb`） |
| 3 | `pbi/archive/2026-12-19-03-feat-gui-top-bottom-split-preview.md` | 5 SP | デスクトップ GUI で水平分割線・上下マスク・バッジのプレビュー、軸トグル付き手動切替、詳細設定永続化、After プレビュー、投機実行連携まで完結 |

### 検証ゲート

- 各 PBI 完了時: `make ci`（`fmt` / `clippy -D warnings` / JS・Python・shell・JSON 検査 / 全 Rust ユニット・統合・ガード・CLI E2E・GUI バックエンドテスト）が全緑。
- PBI-03 完了時および `.app` バンドル確認時: `make e2e-app` も実行してバンドル整合を確認する。
