# 写真・図版の自動保護（連続保護マップ）設計

## 1. 背景と実測課題

理科・社会のスキャン過去問 PDF（`/Users/yaar/Documents/2026/四谷大塚過去問` 配下の `rika-mondai` / `shakai-mondai` 群）は、文字と写真・グラフ・図版が同一ページに混在する。既存の Layer 2 補正（`--whiten` / `--darken-ink`）はページ全体に一律のトーンカーブを掛けるため、文字を濃く読みやすくしようとすると写真や淡色図版が潰れ・白飛びする。

### 参照コーパスで確認された 4 類型

| 類型 | 構造（例） | 課題と方針 |
| --- | --- | --- |
| **Type 1（主対象）** | 150〜200 dpi 単一全面 `gray` / `rgb` JPEG 見開き（例: `浅野/rika-mondai (6).pdf`, `(10).pdf`, `shakai-mondai (6).pdf`, `(10).pdf`） | 紙地はすでに白に近い（輝度 `~254`）が、文字インクが薄い（`p1 = 110..145`）。`--darken-ink` で文字だけを濃くし、写真・淡色図・カラー図を守る必要がある。 |
| **Type 2（スキャナ生成 MRC）** | `300 dpi` 1-bit CCITT `stencil`（文字・線）＋ `150 dpi` `gray` / `rgb` JPEG 背景（例: `浅野/rika-mondai (1)-(5),(7),(8).pdf`, `高輪/rika-mondai (1)-(5).pdf`, `栄東/shakai-mondai.pdf`） | 文字はすでに濃い stencil で、カラー／グレー図版だけが 150 dpi JPEG 背景に置かれる。`--whiten` 適用時に図版を白飛び・色抜けさせず、文字側を退行させない。 |
| **Type 3（タイル分割画像）** | ~180〜194 dpi の複数タイル `gray` / `rgb` JPEG/Flate（例: `開智/rika-mondai (1).pdf`） | `hayro` で再ラスタライズ後の統合画素空間で保護マップを生成するため、タイル境界を意識せず同一アルゴリズムで扱える。 |
| **Type 4（全面 1-bit 二値）** | 200〜300 dpi 1-bit CCITT G4（例: `浅野/rika-mondai (11)-(18).pdf`, `芝/rika-mondai (10).pdf`） | すでに二値（`black_point = 0`）。補正量 0・非退行を維持する。 |

### 実測された二重破綻（`浅野/rika-mondai (6).pdf` p.4 見開き）

p.4 見開きを左半分（`-4-`: 純テキスト）と右半分（`-5-`: 薄い文字＋暗褐色の昆虫写真）に分けて輝度分布を実測すると、以下の差が出ている。

| 領域 | `p0.1` | `p0.5` | `p1` | `p2` | `p5` | `p10` | `p50` | 非白率（`<230`） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 左半分（純テキスト） | 81 | 106 | 126 | 162 | — | — | 254 | 4.81% |
| 右半分（全体: 文字＋昆虫写真） | 78 | 87 | 94 | 108 | — | — | 254 | 5.20% |
| 右半分上部（文字のみ） | 84 | 115 | 144 | 192 | — | — | 254 | 3.07% |
| 右半分中央（昆虫写真領域） | 71 | 77 | 80 | — | 89 | 97 | — | 35.20% |

現行の `darken_ink_rgb_in_place`（[enhance.rs](file:///Users/yaar/Playground/pdfukei/src/clean/enhance.rs#L929-L985)）を右半分へ掛けると、**暗部 1% タイルが写真に引きずられて `black_point` が `144` から `94`（`trust = 0.646`, `knee = 142`）へ落ちる**。その結果:

1. **写真の黒潰れ**: 昆虫写真のシャドウ（`71..97`）がさらに 0 側へ引き下げられ、階調が潰れる。
2. **左右ページの文字濃度ズレ**: 右半分の薄い文字（`115..192`）の大半が `knee = 142` 以上に残り、左半分（`-4-`）より薄いままになる。
3. **疎テキストページの白紙ドリフト懸念**: 仮に写真領域を黒点推定から除外しても、残り領域の非白率が 3% 未満の疎なページでは、全画素に対する固定 1% タイルが紙地（`>= 240`、上限クランプ `160`）へ漂うリスクがある。スパイク（PBI-07）でこのドリフト防止ガードを検証・校正する。

### 実サンプルから整理した「保護対象」と「非保護対象」

`浅野/rika-mondai (6).pdf` p.3〜5, 9〜10 および `浅野/rika-mondai (1).pdf` p.8 で確認された 5 パターン:

- **保護すべき対象（潰れ・白飛び・色抜けを防ぐ）**
  1. **自然写真（カラー・モノクロ）および網点（ハーフトーン）写真**: 白背景上の昆虫写真など。彩度がない白黒・網点写真も含む。
  2. **淡い灰色の塗りつぶし図・立体陰影図**: 輝度 `~190–215` 程度の魚えら模式図や立体陰影など。`--whiten`（`white_point = 250 - 30 * strength`）で白飛びしやすい。
  3. **高輝度・高彩度のカラー図表**: 黄／赤／紫の虹アーチ、青矢印、橙の切断線、シアンの等高線河川、赤い地図ルートなど。[enhance.rs](file:///Users/yaar/Playground/pdfukei/src/clean/enhance.rs#L911-L914) の `y_out > 238` ハイライト無彩色化ブレンドで明るい黄色等の彩度が飛ぶ恐れがある。
- **過保護してはいけない対象（文字と一緒に読みやすくする）**
  4. **白黒の細線・破線の線画図**: 光学プリズム、光線経路、水滴の屈折図など。
  5. **150 dpi の極小文字・記号・赤字**: ふりがな（ルビ）、`°`、丸数字、化学式の添字、赤い文字。

## 2. 方針と設計決定一覧

| 項目 | 決定 |
| --- | --- |
| スコープ | まずは「写真・図版の保護（巻き添え防止＋黒点推定からの除外）」に集中する。写真側への積極補正（CLAHE 等）は対象外とする。 |
| 技術制約 | ピュア Rust・追加モデル 0 MB・外部ネイティブ依存なし（`I3` / `I6` 厳守）。 |
| 有効化方式 | `--darken-ink` または `--whiten` が有効なときは既定で自動保護する（`CleanOptions::protect_figures = true`）。解除フラグ `--no-protect-figures` と GUI チェックボックスを提供する。 |
| 既定無劣化の維持 | `protect_figures = true` 単独では `is_layer2_enabled()` / `page_needs_layer2_without_dewarp()` / `is_any_enabled()` を `true` にしない。 |
| 保護表現 | ハードな矩形（0/1）切り貼りではなく、DPI 比例の低解像度グリッド上の連続重み `protect(x, y) ∈ [0.0, 1.0]`（`FigureProtectionMap`）で表現する。 |
| パイプライン配置 | [enhance.rs](file:///Users/yaar/Playground/pdfukei/src/clean/enhance.rs#L348-L386) の `apply_layer2_pages` において、`dewarp` + `post_dewarp_layer1` の直後、`whiten_rgb_in_place` の直前で 1 回だけ生成し、`whiten` と `darken_ink` の双方で共有する。 |
| 黒点推定 | 保護重み `p < 0.5` の非保護画素のみで黒点を推定し、暗い写真による黒点乗っ取りを防ぐ。疎テキスト時の白紙ドリフト防止ガードをスパイク（PBI-07）で校正する。 |
| `whiten` 統合 | 境界ハローを抑えるブレンド方式（`lerp(orig, whitened, 1.0 - p)` 対 強さ減衰）と、`y_out > 238` 高輝度黄色などの無彩色化回避をスパイク（PBI-07）で比較・確定する。 |
| `darken_ink` 統合 | 画素ごとの輝度補正量を `delta * (1.0 - p)` で滑らかに減衰させる。保護中心（`p = 1.0`）は無改変とし、色相保存の等加算方式は維持する。 |
| 文字専用ページ高速パス | `FigureProtectionMap::is_empty()` が `true` のページは保護ブレンドをスキップし、従来の `--whiten` / `--darken-ink` 挙動と負荷を保つ。 |
| `CleanMode::Mono` の扱い | 前段で保護マップ自体は同様に適用するが、最終 CCITT G4 1-bit 符号化で階調は二値化される旨をドキュメントに明記する（写真混在ページは `auto` / `gray` 推奨）。 |
| 観測性 | `--dry-run --format json` の `clean.pages[]` に `figure_protected_ratio`（`0.0..=1.0`）を追加する。スキップ・保護無効・Layer 2 非適用時は省略（`None`）。 |
| 将来拡張境界 | `src/clean/dewarp/mod.rs` の `DewarpEstimator` と同じ流儀で `pub trait FigureProtectionEstimator` を定義し、既定実装を `SignalFigureProtectionEstimator` とする。 |

## 3. アーキテクチャ詳細

### 新規モジュール `src/clean/protect.rs`

```text
render
  -> dewarp -> post_dewarp_layer1
  -> [NEW] SignalFigureProtectionEstimator::estimate(&rgb, w, h, target_dpi)
       └─ FigureProtectionMap { grid_w, grid_h, values, protected_ratio }
  -> whiten_rgb_in_place(..., protection)      // 保護重みで減衰 + 高輝度彩度保護
  -> darken_ink_rgb_in_place(..., protection)  // 非保護画素のみで黒点推定 + delta*(1-p)
  -> despeckle -> classify_color -> encode (auto / gray / mono)
```

主要公開型（`src/clean/mod.rs` から必要範囲を再エクスポート）:

- `pub trait FigureProtectionEstimator: Send + Sync`: RGB バッファと `target_dpi` を受け取り `FigureProtectionMap` を返す差し替え可能な境界（`src/clean/dewarp/mod.rs` の `DewarpEstimator` に揃える）。
- `pub struct SignalFigureProtectionEstimator`: 追加モデルなしの純 Rust 既定実装。
- `pub struct FigureProtectionMap`:
  - `grid_w: usize`, `grid_h: usize`
  - `values: Vec<f32>`（各要素 `[0.0, 1.0]`）
  - `protected_ratio: f64`（`p >= 0.5` のセル比率、`0.0..=1.0`）
  - `sample_bilinear(&self, x: usize, y: usize, width: usize, height: usize) -> f32`
  - `is_empty(&self) -> bool`

### 推定ステージ（詳細は PBI-07 スパイクで数値確定）

1. **マルチスケール縮小（DPI 不変・網点対応）**: `target_dpi` に比例した物理一定解像度（目安 75〜100 DPI 相当）へ縮小し、300 dpi の網点印刷（ハーフトーン）をローパスで連続中間調として扱う。
2. **タイル単位の複合信号特徴量**:
   - 中間調エントロピー／非二峰性（白黒写真・網点写真を、紙地＋黒線の二峰性テキストや一様な網掛け表セルから区別）。
   - 淡灰面・塗りつぶし密度（輝度 `~190–215` の淡色図版や立体陰影を検出）。
   - 面的な彩色密度（カラー写真・カラー図表を検出しつつ、疎な赤字・赤線・ルビは誤保護しない）。
   - 細線・高コントラスト黒線抑制（白黒の光学プリズムや破線図の過保護を防ぐ）。
3. **空間コヒーレンス＆物理フェザリング**: 孤立タイル（画数の多い漢字・裏写り断片）を最小面積フィルタで除去し、物理半径（2〜3 mm 相当）の平滑化で境界ハローを抑える。

### 性能・メモリ目標

- 処理時間: 300 DPI で `< 50 ms/page`、150 DPI プレビューで `< 20 ms/page`
- ピーク追加メモリ: `<= 16 MiB/page`（縮小グリッド中心のため数 MB 以内に収まる見込み）

## 4. CLI / GUI / JSON 契約と後方互換

| レイヤ | 追加・変更項目 | 既定値・契約 |
| --- | --- | --- |
| Core (`src/clean/mod.rs`) | `CleanOptions::protect_figures: bool` | 既定 `true`。`fingerprint()` の網羅分解に必ず含める（投機キャッシュ誤ヒット防止）。単独では Layer 2 を有効化しない。 |
| Telemetry (`src/clean/mod.rs`) | `CleanPageDto::figure_protected_ratio: Option<f64>` | `#[serde(skip_serializing_if = "Option::is_none")]`。`0.0..=1.0`。スキップ・`--no-protect-figures`・`whiten`/`darken_ink` 双方オフ時は `None`。 |
| CLI (`src/cli.rs`) | `--no-protect-figures`（`bool`） | `opts.clean.protect_figures = !self.no_protect_figures`。既存の `--no-visual` / `--no-ai-heuristic` と命名統一。内部閾値フラグは露出しない。 |
| JSON (`--dry-run --format json`) | `clean.pages[].figure_protected_ratio` | 既存キーは変更・削除しない。 |
| Tauri (`gui/src-tauri/src/main.rs`) | `GuiCleanOptions.protectFigures: bool` | `#[serde(default = "default_true")]` で旧保存 JSON を `true` 補完。`to_core()` で `CleanOptions::protect_figures` へそのまま渡す（`I5`）。 |
| GUI (`gui/dist/settings.js`, `index.html`, `app.js`) | チェックボックス `写真・図を保護する` | `DEFAULT_CLEAN_OPTIONS.protectFigures = true`。`sanitizeCleanOptions` で boolean 以外を `true` 補完。`whiten || darkenInk` のときのみ活性。変更時は After プレビュー更新・`変更あり` バッジ点灯・投機実行のキャンセル／再スケジュールを連動。 |

### 後方互換への影響

- `whiten` と `darken_ink` がともに `false` の既定実行は、保護マップ生成自体が走らず無劣化分割・出力バイト列が完全に変わらない。
- `--no-protect-figures` を付けた場合は従来の `--whiten` / `--darken-ink` 経路を通るため、比較・切り戻しがいつでも可能。

## 5. 採用しなかった案

- **ONNX レイアウト検出モデル（DocLayout 系等）の先行導入**: モデル配布サイズ・`tract` CPU 推論遅延・GUI プレビュー応答性の負荷が大きく、まずは追加モデル 0 MB の純 Rust 信号方式でどこまで解けるかを検証すべき。将来の差し替え余地は `FigureProtectionEstimator` トレイトで確保する。
- **ハードな bbox 切り貼り＋写真側 CLAHE の初期同梱**: 矩形境界のハローと、CLAHE によるノイズ増幅・色味変化の副作用が重く、「文字を濃くしても写真が潰れない」主課題に対して過剰。
- **内部しきい値の CLI オプション露出**: 利用者が求めるのは「文字は濃く、でも写真・図は潰さない」の 1 点であり、パラメータ調整の負荷を負わせない。
- **GUI 上の保護領域オーバーレイ可視化の初期同梱**: MVP では診断 JSON（`figure_protected_ratio`）と Before/After プレビューで十分とし、可視化は実運用で必要になった場合に別スライスで検討する。

## 6. 垂直分割と検証方針

著作権・プライバシー保護のため、実過去問 PDF や抽出画像は `tests/fixtures/`・リポジトリへ一切コミットしない。スパイク（PBI-07）で実コーパスを計測する場合はリポジトリ外のスクラッチ領域のみを使い、CI で回す自動テストは決定論的合成フィクスチャ（薄文字・暗写真・モノクロ網点・淡灰図・高輝度カラー図・細線光学図・網掛け表セル・赤字・裏写り）で数値契約を固定する。

| 順序 | PBI | 単独で届く価値（縦スライス） | 見積り |
| --- | --- | --- | --- |
| 01 / 03 | [2026-12-19-07-feat-figure-protection-spike.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-07-feat-figure-protection-spike.md) | 特徴量・黒点推定＆疎テキストガード・`whiten` 境界ハロー・高輝度彩度保護・速度/メモリを実測校正し、合成テストレシピを確定する | 2 SP |
| 02 / 03 | [2026-12-19-08-feat-figure-protection-core-and-cli.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-08-feat-figure-protection-core-and-cli.md) | `src/clean/protect.rs` 実装、`whiten`/`darken_ink` 統合、`--no-protect-figures`、JSON 診断、`fingerprint()`、自動テスト一式 | 5 SP |
| 03 / 03 | [2026-12-19-09-feat-gui-figure-protection.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-09-feat-gui-figure-protection.md) | GUI `写真・図を保護する` チェックボックス・旧 JSON `default_true` 補完・After プレビュー連動・投機キャッシュ更新 | 3 SP |
