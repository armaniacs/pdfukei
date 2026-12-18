# 調査メモ: 湾曲補正スパイク結果と閾値校正（PBI-30）

- 対象 PBI: [2026-12-18-30-feat-dewarp-spike.md](archive/2026-12-18-30-feat-dewarp-spike.md)
- 実施日: 2026-12-18
- 計測ツール: 会話外スクラッチクレート `dewarp_spike`（`pdfukei` + `hayro 0.10.0` + `lopdf 0.48.0` + `image 0.25.10` + `flate2 1.1.11`、製品コード `src/`・`gui/`・`Cargo.toml`・`Cargo.lock` 未変更、リポジトリ外）
- 実行環境: macOS arm64、リリースビルド（`RUSTC_WRAPPER="" cargo run --release --offline`）
- 検証データ注記: ワークスペースおよびサンドボックス内には実在の過去問スキャン原本・個人撮影写真原本が存在しなかったため、本スパイクでは**真の 3D ピンホールカメラ投影＋等長円筒紙曲げ（$\mathrm{d}X^2 + \mathrm{d}Z^2 = \mathrm{d}s^2$）＋台形パース（pitch / yaw / roll）による 8 種類の決定論的合成 PDF**（`1200×1700` px @ 300 DPI 相当、`FlateDecode` RGB）を構築して非循環（順投影 $\neq$ 逆スプライン）で検証した。実スキャン・実撮影サンプルでの最終微調整は PBI-32 実装時または実機検証で確認する。

---

## 1. 検証ケース一覧（8 種類の 3D 合成 PDF）

| ケース ID | 特徴 | 書字方向 | 暗背景枠 | 期待判定 | 3D 生成パラメータ |
|---|---|---|---|---|---|
| `Case1_Horizontal_GutterCurl` | 横書き見開きノド湾曲（左ノド） | 横書き | なし | `Apply` | 左ノド最大曲げ `55°`, 減衰 `0.22`, pitch `16°`, scale `0.94` |
| `Case2_Vertical_Japanese_GutterCurl` | 縦書き見開きノド湾曲（右ノド＋上下枠線） | 縦書き | なし | `Apply` | 右ノド最大曲げ `55°`, 減衰 `0.22`, pitch `16°`, scale `0.94` |
| `Case2b_Vertical_Japanese_NoRules` | 縦書き見開きノド湾曲（**上下枠線なし・文字柱のみ**） | 縦書き | なし | `Apply` | 右ノド最大曲げ `55°`, 減衰 `0.22`, pitch `16°`, scale `0.94` |
| `Case3_Photo_Perspective_Plus_Curl` | スマホ斜め撮影（台形パース＋湾曲＋机暗背景） | 横書き | あり | `Apply` | 左ノド `48°`, 減衰 `0.26`, pitch `18°`, yaw `7.5°`, scale `0.84` |
| `Case4_Flat_Normal_Scan` | 平坦な横書き通常スキャン | 横書き | なし | `FlatSkipped` | 曲げ `0°`, 傾き `0°` |
| `Case4b_Flat_Skewed_0_8deg` | 平坦＋剛体スキュー `0.8°` の通常スキャン | 横書き | なし | `FlatSkipped` | 曲げ `0°`, roll `0.8°`（Layer 1 `--deskew` 領分） |
| `Case5_Flat_Exam_AnswerSheet` | 平坦な解答用紙（外枠罫線＋5×6 格子） | — | なし | `FlatSkipped` | 曲げ `0°`, 傾き `0°` |
| `Case6_Blank_Gradient_Photo` | 白紙・放射状グラデーション写真（文字行なし） | — | なし | `FlatSkipped` | 曲げ `0°`, 傾き `0°` |

---

## 2. 円筒曲面モデルの数式仕様・往復精度・`depth_perception` 感度

### 2.1 数式仕様（Apache-2.0 クリーンルーム設計）

正規化表示空間（出力ページ左上原点 $[0, 1] \times [0, 1]$）上で、`DewarpMesh` を「上境界制御点列 $T_0 \dots T_{n-1}$」「下境界制御点列 $B_0 \dots B_{n-1}$（いずれも $x$ 狭義単調増加、$n \in [2..=5]$、標準 $n=5$）」「奥行き係数 $k_{\text{depth}}$（`depth_perception`）」で定義する。

1. **上下境界曲線（自然 3 次スプライン）**: 制御点列に自然 3 次スプライン $S_{\text{top}}(x), S_{\text{bot}}(x)$ を当てはめる（Tridiagonal Thomas 法、外部数値計算クレート不要）。全標本点で $S_{\text{bot}}(x_b) > S_{\text{top}}(x_t) + 0.02$ を満たすことを検証して交差を拒否する。
2. **4 隅ホモグラフィ $H$**: 単位正方形 $[0,1]^2 \to (T_0, T_{n-1}, B_{n-1}, B_0)$ の射影変換 $H$（$8 \times 8$ 部分ピボット付きガウス消去法）を構築し、左右辺の台形傾き（パースによる上下高さ比・遠近圧縮）を表現する。
3. **垂直射影補間比率 $\alpha(s, v)$**: 任意の水平パラメータ $s \in [0, 1]$ において $q_{\text{top}} = H(s, 0), q_{\text{bot}} = H(s, 1), q = H(s, v)$ から母線方向の射影内分比 $\alpha(s, v) = \operatorname{clamp}(((q - q_{\text{top}}) \cdot (q_{\text{bot}} - q_{\text{top}})) / \|q_{\text{bot}} - q_{\text{top}}\|^2, 0, 1)$ を求める。
4. **水平弧長テーブル $L(s)$（256 分割）**: $s_k = k/256$ ごとに局所縦スパン $h(s) = |S_{\text{bot}}(q_{\text{bot},x}) - S_{\text{top}}(q_{\text{top},x})|$ と中央弦たわみ勾配 $\mathrm{d}(\text{sag}_{\text{mid}})$ から
   $$\Delta l_k = \sqrt{(\Delta x \cdot \text{aspect})^2 + (k_{\text{depth}} \cdot \Delta\text{sag}_{\text{mid}})^2} \cdot \operatorname{clamp}\left(\frac{h_{\max}}{h(s_k)}, 0.75, 2.0\right)$$
   を累積正規化し、出力 $u \in [0, 1]$ から二分探索で $s(u)$ へ逆引きする。
5. **逆写像**: $P_{\text{src}}(u, v) = (1 - \alpha(s, v))\,(q_{\text{top},x}, S_{\text{top}}(q_{\text{top},x})) + \alpha(s, v)\,(q_{\text{bot},x}, S_{\text{bot}}(q_{\text{bot},x}))$。

### 2.2 恒等往復誤差と真値メッシュでの復元精度（300 DPI）

- **恒等メッシュ往復誤差**（`1200×1700`、$21 \times 21$ 格子点）: **`0.000000 px`**
- **真値メッシュでの `depth_perception` 感度表**:

| ケース | 元画像 全行中央 RMS (`max_dev`) | 元画像 ノド間隔比 | `depth` | 上下罫線 RMS (px) | 全行中央 RMS (`max`) (px) | 出力ノド間隔比（理想 `1.000`） |
|---|---:|---:|---:|---:|---:|---:|
| `Case1_Horizontal_GutterCurl` | `10.79 px` (`46.76 px`) | `1.400` | `1.0` | `(0.39, 0.90)` | `1.51` (`15.64`) | `1.049` |
| `Case1_Horizontal_GutterCurl` | 同上 | `1.400` | `1.5` | `(0.40, 0.90)` | `1.52` (`8.09`) | `1.062` |
| `Case1_Horizontal_GutterCurl` | 同上 | `1.400` | **`2.0`** | `(0.40, 0.89)` | **`1.52` (`7.50`)** | **`1.054`** |
| `Case1_Horizontal_GutterCurl` | 同上 | `1.400` | `2.5` | `(0.40, 0.89)` | `1.53` (`7.49`) | `1.059` |
| `Case1_Horizontal_GutterCurl` | 同上 | `1.400` | `3.0` | `(0.39, 0.88)` | `1.53` (`7.48`) | `1.053` |
| `Case2_Vertical_Japanese_GutterCurl` | `15.85 px` (`48.65 px`) | `1.419` | `1.0` | `(0.48, 1.22)` | `3.17` (`9.65`) | `1.047` |
| `Case2_Vertical_Japanese_GutterCurl` | 同上 | `1.419` | **`2.0`** | `(0.47, 1.22)` | `3.19` (`9.14`) | **`1.052`** |
| `Case2_Vertical_Japanese_GutterCurl` | 同上 | `1.419` | `3.0` | `(0.48, 1.21)` | `3.22` (`9.10`) | `1.054` |
| `Case2b_Vertical_Japanese_NoRules` | 枠線なし | `1.419` | **`2.0`** | — | — | **`1.052`** |
| `Case3_Photo_Perspective_Plus_Curl` | `4.81 px` (`24.04 px`) | `1.118` | `1.0` | `(0.32, 0.74)` | `1.12` (`11.99`) | `0.986` |
| `Case3_Photo_Perspective_Plus_Curl` | 同上 | `1.118` | **`2.0`** | `(0.33, 0.74)` | **`1.13` (`13.72`)** | **`0.996`** |
| `Case3_Photo_Perspective_Plus_Curl` | 同上 | `1.118` | `3.0` | `(0.33, 0.74)` | `1.13` (`11.38`) | `1.002` |

**結論**: 既定値 **`depth_perception = 2.0`**（許容範囲 `0.5..=5.0`）、制御点数 **標準 `5` 点（最小 `2`〜最大 `5` 点）**、弧長分割 **`256`** で、ノド側の文字間隔圧縮 `1.40x` が **`1.05x`（約 90% 復元）**、上下罫線残差が **`0.33〜1.22 px`（`1700 px` 高の `0.07%` 未満）** まで平坦化されることを確認した。

---

## 3. 150 DPI 自動推定・安全ガード校正（誤補正率 0% 実証）

### 3.1 スパイク中に発見・修正した 2 件の設計上の落とし穴

1. **縦書きページにおける垂直 RLSA と水平枠線の癒着（Case 2）**:
   - 初回実装では `max_gap = 0.025 * h` の垂直 RLSA をそのまま実行したため、縦書き文字柱が上下の枠線・柱線と結合して 1 つの巨大な矩形になり、縦書き行端包絡が 0 本になった。
   - **対策**: 水平曲線抽出で得た水平罫線・枠線画素をマスク除外した上で、垂直 RLSA ギャップを **`0.016 * h`** に絞ることで、枠線付き縦書き（`Case2`）および枠線なし縦書き（`Case2b`）の双方で安定して行頭・行末包絡を抽出できた。
2. **白地スキャンにおける端クランプによる曲線消失（Case 1 / 2）**:
   - 内容領域の境界 $(T_c(s), B_c(s))$ をページ端 $[0, 1]$ へ拡張する際、中央値基準でマージンを加算したうえで `clamp(0.0, 1.0)` すると、ノド湾曲で端より飛び出した側が平らに潰れて曲率が消えた。
   - **対策**: 全標本 $s \in [0, 1]$ に対する最小余裕比 $m_{\text{top}} = \min_s(T_c(s)/h_c(s)),\; m_{\text{bot}} = \min_s((1 - B_c(s))/h_c(s))$ を算出して拡張することで、$[0, 1]$ 範囲内に収めつつ曲率を 100% 保存した。

### 3.2 8 ケース自動推定実測表（150 DPI、長辺上限 `2048 px`）

| ケース | 期待 | 判定 | 縦書ヒント | 暗背景 | `sag_ratio` | `tilt_ratio` | 曲線数 | `fit_rms` | 制御点誤差 | 展開後中央 RMS |
|---|---|---|---|---|---:|---:|---:|---:|---:|---|
| `Case1_Horizontal_GutterCurl` | Apply | **`Applied`** | `false` | `false` | `0.01546` | `0.04149` | 20 | `0.00037` | `6.00%` | `2.42 px` (`max=17.82`) |
| `Case2_Vertical_Japanese_GutterCurl` | Apply | **`Applied`** | `true` | `false` | `0.01625` | `0.04242` | 4 | `0.00172` | `5.83%` | `6.60 px` (`max=23.20`) |
| `Case2b_Vertical_Japanese_NoRules` | Apply | **`Applied`** | `true` | `false` | `0.01322` | `0.03476` | 2 | `0.00996` | `5.89%` | 枠線なし（ratio `1.419→1.288`） |
| `Case3_Photo_Perspective_Plus_Curl` | Apply | **`Applied`** | `false` | `true` | `0.02596` | `0.07809` | 2 | `0.00034` | **`0.23%`** | **`0.98 px`** (`ratio=0.990`) |
| `Case4_Flat_Normal_Scan` | Skip | **`FlatSkipped`** | `false` | `false` | `0.00001` | `0.00001` | 20 | `0.00003` | `0.04%` | スキップ（無劣化保持） |
| `Case4b_Flat_Skewed_0_8deg` | Skip | **`FlatSkipped`** | `false` | `false` | `0.00002` | `0.00818` | 20 | `0.00025` | `0.78%` | スキップ（Layer 1 担当） |
| `Case5_Flat_Exam_AnswerSheet` | Skip | **`FlatSkipped`** | `false` | `false` | `0.00000` | `0.00000` | 0 | `0.00000` | — | スキップ（無劣化保持） |
| `Case6_Blank_Gradient_Photo` | Skip | **`FlatSkipped`** | `false` | `false` | `0.00000` | `0.00000` | 0 | `0.00000` | — | スキップ（無劣化保持） |

- **校正済み安全ガード確定値**（湾曲群の最小 `sag_ratio = 0.01322` 対 平坦群の最大 `0.00002` ＝ **660 倍の分離マージン**）:
  - `MIN_SAG_RATIO = 0.0045`（弦からの最大たわみ $\ge 0.45\%$ 頁高）
  - `MIN_TILT_RATIO = 0.015`（左右上下の**反対向き台形パース傾き**が $1.5\%$ 以上。同一符号の剛体傾き `Case4b` は Layer 1 `--deskew` に委ねてスキップ）
  - `MAX_RESIDUAL_NORM = 0.015`（ロバスト IRLS フィット RMS $\le 1.5\%$）
  - `MIN_CURVE_SPAN_V = 0.20`、`MIN_TOP_BOT_SEPARATION = 0.30`
  - **誤補正率**: 平坦・傾き・解答用紙・白紙グラデーション全 4 ケースで **`0%`（4/4 `FlatSkipped`）**、湾曲・撮影全 4 ケースで **`100%`（4/4 `Applied`）**。

---

## 4. 300 DPI リサンプリング速度・画質・メモリ比較

`u8` RGB 3ch バッファ（`Bilinear` 2×2 対 `Catmull-Rom` 4×4 双三次補間）をシングルスレッド `--release` で実測した。

| 解像度 | 補間方式 | 所要時間 (ms/頁) | エッジ勾配強度 | 明示画像バッファ (`src+dst`) | ヒープ増分 (`dst`) | 生存ヒープ (`live_heap`) |
|---|---|---:|---:|---:|---:|---:|
| A4 300 DPI (`2480×3508`) | `Bilinear` | `590.0 ms` | `116.82` | `49.8 MiB` | `+24.9 MiB` | `100.0 MiB` |
| A4 300 DPI (`2480×3508`) | `Catmull-Rom` | `1017.1 ms` | `104.00` | `49.8 MiB` | `+24.9 MiB` | `100.0 MiB` |
| 上限 (`2970×4200`) | `Bilinear` | `841.9 ms` | `116.91` | `71.4 MiB` | `+35.7 MiB` | `121.6 MiB` |
| 上限 (`2970×4200`) | `Catmull-Rom` | `1481.4 ms` | `103.86` | **`71.4 MiB`** | **`+35.7 MiB`** | `121.6 MiB` |

- **メモリ評価**: `u8` バッファのみを保持するため、長辺上限 `4200 px` ページでも画像バッファ合算は **`71.4 MiB`**（1 枚増分 **`35.7 MiB`**、`<= 80 MiB` 目安を余裕で達成）。`hayro` 描画用 `Pixmap` は `u8` RGB 抽出後に即 `drop` するため生存メモリを抑えられる。
- **補間選択と高速化**: PBI-31 本番出力は斜め曲線・斜めパースでのジャギー抑制を優先して **`Catmull-Rom`（双三次）を既定**とし、`rayon` による行並列化を適用して A4 `~200–350 ms/頁` 程度へ短縮する。なお GUI ドラッグ中ではなく最終 PNG 生成や軽量プレビューでは状況に応じ `Bilinear` 選択も許容できる設計とする。

---

## 5. Apache-2.0 クリーンルーム監査と `DewarpEstimator` 拡張境界

- **ライセンス監査（`cargo metadata --offline` 実測）**:
  - 新規追加クレートは **0 件**（自然 3 次スプライン・Thomas 法・$8\times 8$ ホモグラフィ・256 分割弧長 LUT・IRLS・RLSA・Catmull-Rom 補間はすべて純 Rust `std` で実装可能）。
  - 既存依存クレートもすべてパーミッシブライセンス（`pdfukei`: `Apache-2.0`、`hayro`: `Apache-2.0 OR MIT`、`lopdf`: `MIT`、`image`: `MIT OR Apache-2.0`、`fax`: `MIT`、`rayon`: `MIT OR Apache-2.0`、`nalgebra`: `BSD-3-Clause`、`imageproc`: `MIT`、`tract-onnx`: `MIT OR Apache-2.0`）。GPLv3 依存・原生 C/C++ PDF/推論依存なし（`tests/architecture_guard.rs` I3 準拠）。
- **`scantailor/scantailor` 非流用**: ソースコード参照・コピー・翻訳移植は一切行わず、公開幾何学（円筒投影・3 次スプライン・射影変換・RLSA）から独自実装した。
- **将来の ONNX 拡張境界（PBI-31 `src/clean/dewarp/mod.rs` へ導入）**:

```rust
pub trait DewarpEstimator: Send + Sync {
    /// Estimate a normalized cylindrical/projective mesh from an upright 150 DPI
    /// grayscale page buffer (`width * height` bytes, top-left origin).
    fn estimate(
        &self,
        gray: &[u8],
        width: usize,
        height: usize,
        cancel: Option<&AtomicBool>,
    ) -> Result<DewarpEstimate>;
}
```

---

## 6. PBI-31 / PBI-32 向け決定論的合成テスト PDF レシピ

外部バイナリや著作物をリポジトリへ持ち込まず CI で決定論的に再現するため、PBI-31 / PBI-32 のテストヘルパでは以下の手順で合成 PDF を生成する:

1. **PBI-31（手動メッシュ展開・I1/I2/OCR 統合）**:
   - **パターン A（既知円筒＋台形パース PDF）**: `600×850`（または `1200×1700`）白紙へ横 18 行・上下水平罫線を生成し、本スパイクの 3D 等長円筒曲げ（`curl_amp_deg=48°..55°`, `pitch=16°..18°`, `yaw=7.5°`）で順投影した RGB 画像を `FlateDecode` PDF 化。真値 `gt_top_pts` / `gt_bot_pts` を `--dewarp-mesh` へ渡して再描画後の上下罫線・全行 RMS `< 3.0 px` とノド間隔比改善（`1.40 -> <= 1.15`）を検証。
   - **パターン B（2 ページ混在無劣化＋`/Annots` スキップ）**: 1 ページ目に湾曲ページ、2 ページ目に無関係な通常スキャン（`FlateDecode` 画像ストリーム SHA-256 記録）を配置し、1 ページ目のみ `--dewarp-mesh` 指定時に 2 ページ目のストリーム SHA-256 が完全一致することを検証。
   - **パターン C（`/Rotate 90/270`・`--clean`・`--whiten`・`--ocr` 統合）**: 回転済み見開き／単ページに `--dewarp-mesh`＋`--clean`＋`--whiten` を適用し、事前クリップで四隅が欠けず平坦化後に白地化・枠カット・OCR 座標が整合することを検証。
2. **PBI-32（自動推定・安全ガード・平坦無劣化フォールバック）**:
   - **パターン D（4 種混在 PDF）**: (1) 横書き左ノド湾曲、`Case1` 相当、(2) 縦書き右ノド湾曲・枠線なし、`Case2b` 相当、(3) 暗背景スマホ撮影パース＋湾曲、`Case3` 相当、(4) 平坦通常スキャン／傾き `0.8°`／解答用紙外枠罫線／白紙グラデーション（`Case4/4b/5/6` 相当）を 1 文書または個別 PDF として生成し、`--dewarp` 実行後に湾曲 3 種のみ平坦化、平坦・傾き・解答枠・白紙ページが `FlatSkipped` かつ画像ストリーム SHA-256 不変であることを検証。
