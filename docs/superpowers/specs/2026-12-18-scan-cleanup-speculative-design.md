# 設計書: スキャン清書（無劣化幾何クリーンアップ＋オプトイン背景白地化）と GUI 投機実行

- 日付: 2026-12-18
- 対象リポジトリ: `pdfukei`（Rust CLI + Tauri GUI）
- 状態: ブレスト承認済み（セクション 1〜3 を個別承認）
- 詳細設計書: [2026-12-18-scan-cleanup-speculative-detailed-design.md](2026-12-18-scan-cleanup-speculative-detailed-design.md)
- バックログ台帳: [2026-12-18-00-backlog-scan-cleanup-speculative.md](../../../pbi/2026-12-18-00-backlog-scan-cleanup-speculative.md)

## 背景と目的

複合機・スキャナで取り込んだ見開き過去問 PDF（例: `asano-2010-shakai.pdf`）には、見開き分割だけでなく以下のスキャン特有の劣化が混在する。

- ページ外周の黒い帯（原稿サイズ外の影・原稿台押さえの黒枠）およびノド脇の影・細長いゴミ
- スキャン時のわずかな傾き（数度以内のスキュー）
- 黒枠の有無や原稿ズレによるページごとのサイズ・余白の不揃い
- レンズ／照明起因の周辺減光、ノド付近の暗いグラデーション、紙のグレー地色、裏写り

ScanTailor の 6 工程（1. Fix Orientation / 2. Split Pages / 3. Deskew / 4. Select Content / 5. Margins / 6. Output）を PDF の構造と `pdfukei` の不変条件に沿って整理すると、**工程 1〜5 は画像ストリームの再エンコードなし（完全無劣化）で実装でき、ピクセル再圧縮が必要なのは工程 6（背景白地化・色変換・ゴミ除去）だけ**である。

本設計では、デフォルトの完全無劣化方針を崩さずに以下 2 層を統合設計し、さらに日常的な利用実態（「PDF 登録後、AUTO 設定のまま即『分割を実行』を押す」）を踏まえた **GUI 投機実行** を組み込む。

1. **Layer 1（無劣化幾何クリーンアップ）**: 向き統一・ノド位置微調整・傾き補正・外周黒枠/ノド影カット・余白/ページサイズ統一を Form XObject + CTM + クリップパスで無劣化実装
2. **Layer 2（オプトイン背景白地化・清書）**: Layer 1 適用済み（または分割済み）ページを `hayro` で 1 回だけ高解像度ラスタライズし、周辺減光・地色・裏写りを純白化（元色空間保持を既定）して純 Rust エンコード
3. **GUI 投機実行（Phase 4）**: PDF 登録直後の待ち時間を使ってバックグラウンドで先読み計算し、「分割を実行」押下時の待ち時間を最小化

## 決定事項（ブレスト記録）

| # | 論点 | 選択 | 要旨 |
|---|------|------|------|
| 1 | 全体方針 | 案 A（2 層ハイブリッド） | Layer 1（無劣化幾何）＋ Layer 2（オプトイン白地化）を一体設計し、Phase 0〜4 で段階実装 |
| 2 | 操作モデル | A（全自動ベース＋失敗ページのみ簡易調整） | CLI/GUI とも既定は全自動。外れたページだけ GUI 簡易調整・CLI 上書きフラグで修正（CLI-first パリティ維持） |
| 3 | Layer 2 色・画質ポリシー | 1（元色空間保持ソフト白地化＋選択可） | 既定 `auto` はカラー/グレーを保ち背景のみ `#FFFFFF` 化（地図・写真・赤字保護）。`gray` / `mono`（CCITT G4）も選択・ページ上書き可 |
| 4 | Margins 既定 | 1（分割後基準サイズ統一＋実寸中央配置） | 分割後ページサイズ中央値を基準に統一し、版面は実寸 1:1（超過時のみ最小縮小）で中央配置 |
| 5 | GUI 応答性 | Phase 4 追加 | PDF 登録後・操作待ちの間にローカル処理のみ投機実行し、保存時に合流 |

---

## 1. 全体パイプラインとモジュール構成

### 1.1 処理パイプライン

既存の `src/splitter.rs` → `src/pipeline.rs` の流れに対し、オプトインの清書モジュール `src/clean/` を接続する。

```text
入力 PDF
  ├─ [Step 1] 向き修正 (Fix Orientation)
  │    入力ページの /Rotate を手動上書き (--rotate-pages) または自動判定 (--auto-rotate) で正規化
  ├─ [Step 2] 既存 splitter（見開き分割・白紙削除・必要時 --redact-hidden）
  │    ・--adaptive-gutter 指定時は中央 ±5% 帯から最適ノド列を採用
  │    ・clean / whiten 系オプション未指定時は現行とバイト完全一致（I1 維持）
  ├─ [Step 3] Layer 1: 無劣化幾何クリーンアップ (src/clean/compose)
  │    分割後ページごとに hayro（解析用 150 DPI）で解析:
  │      - 傾き角 θ 検出 (Deskew)
  │      - 外周黒枠 / ノド影を除外した版面矩形検出 (Select Content)
  │      - 統一ページサイズと中央配置オフセット計算 (Margins)
  │    元ページを Form XObject 化し、/Rotate 0 + CTM 回転/移動 + クリップパスで無劣化合成
  ├─ [Step 4] Layer 2: オプトイン白地化・清書 (src/clean/enhance -> encode)
  │    Step 3 適用済みページ（Layer 1 無効時は Step 2 出力）を hayro で 1 回だけ高解像度ラスタライズ
  │      - 背景照明面推定によるソフト白地化（auto 既定 / gray / mono）
  │      - 保守的デスペックル（句読点・濁点・ルビを保護）
  │      - 純 Rust エンコード（JPEG / CCITT G4）でページ画像ストリームを再構築
  └─ [Step 5] 既存後段 (--ocr / embed_transparent_text_layer / --suggest-metadata)
       Step 3/4 が OutputPageLayout（統一 CropBox, Rotation::Deg0）を更新して渡すため、
       OCR は清書済み正立画像を読み取り、透明テキスト埋め込み座標も無改造で整合する
```

### 1.2 `--redact-hidden` および `OutputPageLayout` との整合

- **`--redact-hidden` との相互作用**:
  - **Layer 1 のみ＋`--redact-hidden` 併用**: Step 2 で先に `src/redact/mod.rs` の `redact_pages` を実行して非表示側の画像データを削除・クロップした上で、Step 3 の Form XObject 合成へ渡す。これによりクリップ外の非表示データが PDF 内に残留しない。
  - **Layer 2（`--whiten`）併用**: Step 4 で出力ページを `CropBox` 範囲のみ再ラスタライズしてページを丸ごと差し替えるため、非表示側のピクセルおよび旧ページの未到達オブジェクトは物理的に除去される（Step 2 での重複 redaction は不要）。
- **`OutputPageLayout` の更新契約**:
  - Step 3 または Step 4 が適用された出力ページは、`OutputPageLayout.crop_box` を統一後の `CropBox` に、`OutputPageLayout.rotation` を `Rotation::Deg0` に更新する。
  - 既存の `extract_ocr_after_split` と `embed_ocr_text_layer` はこの更新済み `OutputPageLayout` をそのまま受け取るため、清書済みレイアウトと透明テキスト層が完全一致する。

### 1.3 `src/clean/` モジュール構成と主要データ型

```text
src/clean/
  mod.rs          # CleanOptions, CleanMode, MarginMode, PageCleanOverride, CleanReport, 調停入口
  orientation.rs  # 90°/270° 混在自動統一・入力ページ /Rotate 適用
  deskew.rs       # 150 DPI 粗密 2 段射影分散最大化による傾き角 θ 検出
  border.rs       # 外周暗連結成分マスク・ノド縦筋除去・版面矩形検出
  compose.rs      # Form XObject 化・CTM・クリップパス・統一 MediaBox/CropBox 合成（Layer 1）
  enhance.rs      # 照明面推定・ソフト白地化・保守的デスペックル（Layer 2 画像処理）
  encode.rs       # 彩度判定・純 Rust JPEG / CCITT G4 (fax) 再エンコードと未到達オブジェクト掃除
```

- `CleanOptions`:
  - Layer 1: `auto_rotate: bool`, `adaptive_gutter: bool`, `deskew: bool`, `crop_border: bool`, `unify_margins: bool`, `margin_mode: MarginMode`（`KeepSize` 既定 / `Trim` / `A4` / `B5`）
  - Layer 2: `whiten: bool`, `whiten_strength: f64`（`0.0..=1.0`, 既定 `0.5`）, `despeckle: bool`, `mode: CleanMode`（`Auto` 既定 / `Gray` / `Mono`）, `dpi: f32`（既定 `300.0`）
  - 上書き: `rotate_pages: BTreeMap<usize, Rotation>`（入力ページ 1-based）、`page_overrides: BTreeMap<usize, PageCleanOverride>`（出力ページ 1-based: `content_box: Option<NormalizedRect>`, `no_clean: bool`, `mode: Option<CleanMode>`）
- `CleanReport` / `PageCleanReport`:
  - 出力ページ単位の `skew_deg: f64`, `content_box: Option<NormalizedRect>`, `detected_color_space: ColorClass`（`Gray` / `Color`）, `effective_clean_mode: Option<CleanMode>`, `skipped_reason: Option<CleanSkipReason>`（`Annotations` / `UserOverride`）

---

## 2. アルゴリズム詳細と安全ガード

### 2.1 Fix Orientation（向き修正）

1. 手動指定（`--rotate-pages`）がある入力ページはその回転角を優先適用する。
2. `--auto-rotate` 有効時、未指定ページの表示向きを解析し、ドキュメント内の支配的なページ向きと `src/detector/direction.rs` の横書き/縦書き行方向スコアを用いて **90°/270° の混在のみを統一** する。
3. **安全ガード**: 上下反転（180°）は画像統計のみでは誤判定リスクが高いため自動反転の対象外とし、手動指定のみで扱う。

### 2.2 Adaptive Gutter Split（ノド位置微調整）

1. `--adaptive-gutter` 有効時、`src/detector/image.rs` の中央探索バンドを既定 ±2% から **±5%（表示幅の `0.45..0.55`）** に拡張する。
2. 上下各 10%（柱・ノンブル領域）を除外した列輝度標準偏差の連続最小位置（分散最小のノド谷）を分割位置 `split_frac` とし、左右の `CropBox` を算出する。
3. `--adaptive-gutter` 無効時は従来の厳密中央（`0.50`）を維持する。

### 2.3 Deskew（傾き検出・無劣化補正）

1. 分割後ページを `hayro` で解析用 **150 DPI** グレースケール画像としてラスタライズする。
2. 周囲 5% の黒枠・影の影響を避けるため内側領域を抽出し、画像回転後の **水平射影プロファイル分散＋垂直射影プロファイル分散の和** を最大化する角度 `θ` を探索する。
   - 粗探索: `-5.0° ..= +5.0°`（`0.5°` 刻み）
   - 精密探索: 粗探索ピーク周辺 `±0.6°`（`0.05°` 刻み）
   - 水平・垂直双方の射影を評価することで、横書き（社会・算数）と縦書き（国語）の両方を同一アルゴリズムで扱う。
3. **安全ガード**:
   - `|θ| < 0.15°` は補正しない（`0.0°` 扱い）。
   - 白紙や全面写真などピーク分散比が閾値未満のページは `0.0°` にフォールバックし、誤回転を防止する。

### 2.4 Select Content（外周黒枠・ノド影カット）

1. 検出済み `θ` で回転補正した解析画像に対し、局所明度に基づく適応しきい値で暗画素マップを作成する。
2. **2 段階の外周ゴミ除去**:
   - 画像 4 辺（外周境界）に直接接触している暗連結成分（原稿台押さえ・蓋の影・外周黒枠）を抽出して除外する。
   - 外周から最大 12% の帯域およびノド側境界付近で、暗画素密度が連続高水準の帯・縦長ノイズ（見開き分割直脇の切れ端など）を除外する。
3. **誤切りガード**:
   - 解答用紙の大きな外枠罫線などがページ端に触れている場合、**内側 15%〜85% の領域まで連続して入り込む連結成分は本文構造とみなして除外対象から保護** する。
   - 残存領域の面積がページ全体の 10% 未満（白紙や誤判定）になる場合は安全のためページ全体を有効領域にフォールバックする。
4. 残った有効インク（単発の極小ホコリを除く）の外接矩形に対し、**上下左右 2.5mm 相当の安全パディング** を加えてルビ・ノンブルの欠けを防ぎ、元ページ境界内にクランプしたものを版面矩形 `content_box` とする。

### 2.5 Margins & Form XObject 無劣化合成（Layer 1 出力）

1. **基準ページサイズ決定**:
   - `KeepSize`（既定）: 分割後ページ群の `(display_width, display_height)` の中央値を基準サイズ `(W_out, H_out)` とする。
   - `Trim`: 各ページの `content_box` ＋均一安全余白をページサイズとする。
   - `A4` / `B5`: 縦長 595×842pt / 516×729pt（出力ページの縦横に合わせる）を基準サイズとする。
2. **配置スケールとオフセット**:
   - 既定は **実寸 1:1** で基準サイズの中央（`content_box` の重心がページ中心に一致）へ配置する。
   - `content_box` が基準サイズからはみ出す場合のみ、収まる最小等比スケール `min(W_out / cw, H_out / ch)` を適用する。
3. **無劣化 PDF 合成**:
   - 元ページの既存 `/Contents` ストリーム群と `/Resources` を `/Subtype /Form` の XObject（`/BBox` = 分割後 `CropBox`）として包む（元の画像ストリームや圧縮符号は 1 バイトも再圧縮しない）。
   - 出力ページ辞書は `/Rotate 0`、`MediaBox = CropBox = [0, 0, W_out, H_out]` とし、コンテンツストリームに `q <clip_rect> re W n <matrix> cm /P0 Do Q`（元 `/Rotate` 打ち消し・`-θ` 回転・移動を含むアフィン行列）を書き込む。
4. **注釈 `/Annots` ページの安全処理**:
   - `/Annots` を持つページは Form XObject 化・CTM 変換で注釈座標がズレるのを防ぐため、該当ページのみ Layer 1 変換をスキップして元のまま保持し、警告ログおよび JSON レポートの `skipped_reason: "annotations"` に記録する。

### 2.6 Layer 2: 背景白地化・デスペックル・純 Rust 再エンコード

1. **1 パス高解像度ラスタライズ**:
   - Layer 1 合成済みドキュメント（Layer 1 無効時は Step 2 出力）を `hayro` でページごとに 1 回だけラスタライズする。
   - 既定解像度は `--clean-dpi`（既定 `300 DPI`）、長辺上限 `4200px` でメモリ上限を保護する。元ページ内の埋め込みラスタ画像から推定したネイティブ DPI が指定 DPI より十分低い場合は、無意味な拡大を防ぐため過大なアップスケールを抑制する。
2. **背景照明面推定とソフト白地化（`--whiten`）**:
   - 画像を 1/8 サイズへ縮小し、セパラブル大カーネルのモルフォロジー閉操作（Phase 0 スパイクで実データに対するカーネル半径を決定）で文字・線を除いた紙の地色マップ `B(x, y)` を推定し、元解像度へ双線形補間して `norm = clamp(pixel / B * 255)` で除算正規化する。これにより周辺減光とノド付近の暗いグラデーションを平坦化する。
   - `--whiten-strength`（`0.0..=1.0`, 既定 `0.5`）に応じたソフト白点・黒点トーンカーブを適用し、紙の地色や薄い裏写りを純白 `#FFFFFF`（`255`）へ引き上げる一方、中間調（地図の網掛け・資料写真・赤字）の階調を保持する。
3. **保守的デスペックル（`--despeckle`）**:
   - 300 DPI 基準で **外接 3×3px 以下かつ周囲 8px 近傍に他の暗画素が存在しない完全孤立黒点** のみを背景色で埋める。句読点（、。）、濁点・半濁点（゛゜）、小数点、ルビなど近傍に字画がある小点・連結要素は除去しない。
4. **出力色モード判定と純 Rust エンコード**:
   - `auto`（既定）: 補正前後の画素から彩度成分（RGB チャネル差が閾値を超える画素割合）を判定し、無彩色ページは 1ch グレースケール JPEG、カラー図版や赤字を含むページは RGB JPEG とする（`Cargo.toml` の `image` クレートに純 Rust `jpeg` feature を有効化して使用）。背景が `#FFFFFF` になるため JPEG 圧縮後の容量増加を抑えられる。
   - `gray`: 全ページを 1ch グレースケール JPEG として出力する。
   - `mono`: Sauvola 局所適応二値化（地図・写真のない文字主体の問題・解答向け）を適用し、既存の `fax` クレートで CCITT Group 4（1bit）へ可逆圧縮して出力する。
   - 差し替え後、元ページが参照していた旧画像・旧 Form XObject を含む未到達オブジェクトを `lopdf` の到達性走査で削除する。

---

## 3. CLI 契約（CLI-first パリティ）

GUI の全機能は CLI フラグから 100% 到達可能とし、`README.md` および `tests/cli_help_parity.rs` と同期する。

### 3.1 新規 CLI フラグ

| フェーズ | フラグ | 既定値 | 役割・ページ番号空間 |
|---|---|---|---|
| Phase 1 | `--clean` | `false` | `--deskew` + `--crop-border` + `--unify-margins` を一括有効化（無劣化） |
| Phase 1 | `--auto-rotate` | `false` | 90°/270° 混在ページの向きを自動統一 |
| Phase 1 | `--adaptive-gutter` | `false` | 中央 ±5% の範囲でノド位置を微調整して分割 |
| Phase 1 | `--deskew` | `false` | 傾き自動検出＋無劣化回転補正 |
| Phase 1 | `--crop-border` | `false` | 外周黒枠・ノド影を除外し版面クリップ |
| Phase 1 | `--unify-margins` | `false` | 統一ページサイズ＋中央配置 |
| Phase 1 | `--margin-mode <keep-size\|trim\|a4\|b5>` | `keep-size` | 余白・ページサイズ統一方式 |
| Phase 1 | `--rotate-pages <P:DEG,...>` | 空 | 指定 **入力ページ**（1-based）へ時計回りの追加回転（90 の倍数）を適用（例: `1:90,4:-90`） |
| Phase 1 | `--content-box <P:X0,Y0,X1,Y1;...>` | 空 | 指定 **出力ページ**（1-based）の版面正規化矩形 `[0..1]` を手動指定（`;` 区切りまたは複数回指定） |
| Phase 1 | `--no-clean-pages <P,...>` | 空 | 指定 **出力ページ**（1-based）で Layer 1 清書をスキップ |
| Phase 2 | `--whiten` | `false` | オプトイン背景白地化・周辺減光/裏写り軽減（再エンコード。単独指定時は `--clean` を強制せず Step 2 出力へ適用） |
| Phase 2 | `--whiten-strength <0.0..1.0>` | `0.5` | 白地化（白点引き上げ）の強さ |
| Phase 2 | `--despeckle` | `false` | 保守的な孤立小ゴミ除去を有効化 |
| Phase 2 | `--clean-mode <auto\|gray\|mono>` | `auto` | Layer 2 出力色・圧縮モード |
| Phase 2 | `--clean-dpi <DPI>` | `300` | Layer 2 ラスタライズ上限 DPI（正の有限値、`[72..600]` 検証） |
| Phase 2 | `--clean-mode-pages <P:auto\|gray\|mono\|off,...>` | 空 | 指定 **出力ページ**（1-based）の Layer 2 出力モードを上書き（`off` は該当ページのみ Layer 2 をスキップ） |

### 3.2 `--dry-run --format json` 拡張

- 既存の JSON 出力キーは完全互換を保つ。
- いずれかの清書オプションが有効な場合のみ、トップレベルに `clean` オブジェクトを追加する（未指定時はキーを追加しない）。

```json
"clean": {
  "layer1_enabled": true,
  "layer2_enabled": true,
  "pages": [
    {
      "output_page_number": 1,
      "source_input_page": 1,
      "skew_deg": -0.45,
      "content_box": [0.06, 0.05, 0.94, 0.95],
      "detected_color_space": "gray",
      "effective_clean_mode": "gray",
      "skipped_reason": null
    }
  ]
}
```

### 3.3 ドキュメント同期要件

- CLI フラグ追加のたびに `README.md` のオプション表（`tests/cli_help_parity.rs` が検査）と日英 `docs/cli.html`・`docs/guide.html`（`tests/docs_site.rs` が検査）を更新する。

---

## 4. GUI 契約（Phase 3：ゼロビルド `gui/dist/`）

`gui/dist/` はバンドラ無しの Vanilla HTML/CSS/ES Modules のまま拡張する。

### 4.1 サイドバー設定（「スキャン清書」セクション）

- `[ ] 黒枠・傾き・余白を整える（無劣化）`（CLI `--clean` に相当）
- `[ ] 背景を白地化する（周辺減光・裏写り軽減）`（CLI `--whiten` に相当）
- 展開式「清書詳細設定」:
  - 向き自動統一 (`--auto-rotate`) / ノド位置自動微調整 (`--adaptive-gutter`)
  - 余白揃えモード (`keep-size` / `trim` / `a4` / `b5`)
  - 白地化の強さスライダ (`0.0..1.0`) / 出力色モード (`auto` / `gray` / `mono`) / ゴミ除去 (`--despeckle`) / 解像度 (`--clean-dpi`)

### 4.2 プレビューと失敗ページ向け簡易調整

- プレビューヘッダに **Before / After 切替トグル** を追加（After 表示は Layer 1 / Layer 2 適用後レンダリングを表示）。
- 全自動が外れたページのみ直せるページ単位操作を配置し、裏側では Section 3.1 の CLI フラグと同じ `PageCleanOverride` / `rotate_pages` モデルへ書き込む:
  - 90° 左/右回転ボタン（入力ページ単位の `--rotate-pages` に対応）
  - 版面枠（`content_box`）の 4 辺ドラッグハンドル＋リセット（出力ページ単位の `--content-box` に対応）
  - このページの清書設定（Layer 1 幾何清書の有効/無効＝`--no-clean-pages`、および Layer 2 白地化モード `既定 / auto / gray / mono / オフ`＝`--clean-mode-pages` に対応）

---

## 5. Phase 4: GUI 投機実行（Speculative Execution）

利用者の大半が PDF を追加したあと細かい設定を変えず AUTO のまま「分割を実行」を押す実態に合わせ、PDF 登録後のアイドル時間に処理結果をバックグラウンドで先読み準備する。

### 5.1 トリガーとライフサイクル

```text
PDF ドロップ / 追加
  → inspect_pdf_file 完了（入力解析・サムネイル表示）
  → 300ms デバウンス（連続ファイル追加・設定操作中は待機）
  → バックグラウンド投機ワーカー起動:
       1. split_pdf_bytes（分割・必要時 redaction）
       2. Layer 1（無劣化清書）
       3. Layer 2（白地化有効時）
       4. ローカル OCR（--ocr 有効かつモデル既取得・ローカル完結時のみ）
  → メモリ / アプリ専用一時キャッシュに (Document, SplitReport, OcrResult) を保持
  → 「分割を実行」押下時:
       - 指紋一致かつ完了済み → 即座に save_split_document で原子的保存（待ち時間ゼロ）
       - 指紋一致かつ進行中   → やり直さず進行中ジョブへ合流（join）し、進捗 UI を引き継いで完了後保存
       - 指紋不一致           → 旧ジョブをキャンセルして通常実行
```

### 5.2 4 つの安全不変条件

1. **出力先フォルダへの副作用ゼロ**:
   - 投機実行中はユーザーの出力先フォルダにファイルや一時ファイルを一切生成しない。結果はプロセス内メモリ（または OS アプリ専用キャッシュ内のプライベート一時領域）にのみ保持し、「分割を実行」押下時に初めて `pipeline::save_document`（`save_split_document`）で原子的保存および既存ファイル上書きチェックを行う。
2. **外部通信を投機しない**:
   - `openai-compat` による外部 AI メタデータ呼び出しや、OCR モデルの初回自動ダウンロード（ネットワーク通信を伴う処理）は投機対象外とし、完全ローカル処理のみを実行する。
3. **設定指紋と協調キャンセル・途中合流**:
   - キャッシュキー（指紋）は `(正規化入力パス, ファイルサイズ, 更新時刻 mtime, SplitOptions/CleanOptions/OcrOptions 正規化ハッシュ)` とする。
   - ファイル変更、サイドバー設定変更、ページ手動上書き、キュー削除が発生したら共有の `Arc<AtomicBool>` キャンセルフラグを立てて進行中の投機ワーカーをページ境界で即停止・破棄し、300ms デバウンス後に新しい設定で再スケジュールする。
   - 同じ指紋のジョブが実行中のままユーザーが「分割を実行」を押した場合は、作業を捨てずに進行中タスクのハンドルへ合流して重複計算を防ぐ。
4. **リソース制限と解放**:
   - 投機ワーカーのスレッド並列度は通常実行より抑制（論理コア数の半分、最小 1）し、UI イベントとプレビュー操作の応答性を最優先する。
   - キャッシュ保持上限を **最大 2 ファイルまたは合計メモリ推定 256MB の LRU** に制限し、キューからのファイル削除・ウィンドウ終了時にキャッシュを即解放して進行中ジョブをキャンセルする。

### 5.3 Phase 3（After プレビュー）との統合

- 投機実行でページごとの Layer 1 / Layer 2 処理および描画画像が生成されている場合、プレビューパネルの「After 表示」はキャッシュ済み結果を直接参照し、プレビューのための二重計算を省く。

---

## 6. 既存不変条件（`tests/architecture_guard.rs` / `docs/domain-notes.md`）との整合

| 不変条件 | 本設計での保証 |
|---|---|
| **I1（無劣化クロップ分割）** | `CleanOptions` / `whiten` 未指定時の `split_pdf_bytes` は従来通り `CropBox` 書換のみでバイト完全一致を維持。Layer 1（`--clean`）は Form XObject + CTM で元画像ストリームを 1 バイトも再圧縮しない。画像再エンコードはオプトインの `--whiten` 指定時のみ発動する |
| **I2（`/Rotate` 0/90/180/270 と `--rtl` 整合）** | Step 1 の向き補正と Step 2 の分割は既存の `geometry.rs` 座標系を基準とし、Layer 1 合成時に `/Rotate` 打ち消し行列を含めて正立（`/Rotate 0`）へ正規化するため全回転角で破綻しない |
| **I3（Pure Rust PDF 処理）** | PDFium / MuPDF / Poppler / 原生 ONNX Runtime 等の外部ライブラリは追加しない。画像解析・加工・再圧縮は `hayro`・`image`（純 Rust `jpeg` / `png`）・`fax`・`lopdf` で完結する |
| **I4（ゼロビルド GUI）** | `gui/dist/` にバンドラや `package.json` を導入せず、Vanilla HTML/CSS/ES Modules でプレビュー調整 UI を実装する |
| **I5・I6（ロジック共有 & CLI ファースト）** | 清書ロジックと投機実行コア（またはキャンセル・指紋計算）はルート `pdfukei` クレートに置き、全操作を CLI フラグから到達可能にする。`pdfukei-gui` は Tauri IPC と投機スケジューリングのみを担う |
| **I7（匿名レポート・ネットワーク境界）** | 新規ネットワーク通信経路は追加しない。GUI 投機実行もローカル計算のみに限定する |

---

## 7. フェーズ分割（ロードマップ）

各フェーズは単独で価値を届けられる単位とし、フェーズごとに実装計画・テスト・`make ci` 通過・PR で完了させる。

| Phase | 対象 | 主な成果物 | 完了時の到達点 |
|---|---|---|---|
| **Phase 0** | 実 PDF スパイク | `pbi/` へのスパイク結果記録（`asano-2010-shakai.pdf` 等の埋め込み画像形式・DPI・傾き・黒枠幅・地色輝度分布を実測） | 閾値とメモリ上限の実データ裏付け完了 |
| **Phase 1** | Layer 1（無劣化幾何＋CLI） | `src/clean/{mod,orientation,deskew,border,compose}.rs`、CLI フラグ、`--dry-run --format json` 拡張 | 無劣化のまま向き・ノド微調整・傾き・黒枠カット・余白統一を CLI で利用可能 |
| **Phase 2** | Layer 2（背景白地化＋CLI） | `src/clean/{enhance,encode}.rs`、`--whiten` / `auto\|gray\|mono` / `--despeckle`、Layer 1+2 結合、OCR 連携確認 | 印刷・iPad 向けの純白背景 PDF を元色保持／グレースケール／白黒 CCITT G4 で出力可能 |
| **Phase 3** | GUI 統合 | サイドバー「スキャン清書」UI、Before/After プレビュー、回転・版面枠ドラッグ・ページ別モード切替 | GUI から目視確認と失敗ページの簡易手直しが可能 |
| **Phase 4** | GUI 投機実行 | バックグラウンド投機ワーカー、設定指紋 LRU キャッシュ、協調キャンセル・途中合流、After プレビュー流用 | PDF 登録後の「分割を実行」待ち時間を大幅短縮（副作用ゼロ・ローカル完結） |

---

## 8. テスト・検証戦略

- **Phase 1（決定論的合成 PDF テスト）**:
  - 既知傾き角（例: `+1.75°`, `-2.30°`）の横書き・縦書き合成 PDF で検出誤差 `< 0.2°`、および白紙ページの傾き誤検出なし（`0.0°`）。
  - 外周黒枠・ノド縦筋を含む合成 PDF での黒帯除去と、解答用紙外枠罫線保護の同時成立。
  - `/Rotate` 0/90/180/270 × Form XObject 化後の出力画像ストリーム SHA-256 完全一致（無劣化証明）。
  - `/Annots` を含むページでクラッシュ・座標破壊せず該当ページのみ安全スキップして `skipped_reason` を記録。
- **Phase 2（画像処理・OCR 連携テスト）**:
  - 周辺減光グラデーション＋薄いグレー地色＋カラー赤字・網掛け領域を含む合成画像で、背景画素が純白（輝度 >= 250）になり、かつ赤字彩度・中間調階調が保持されること。
  - 句読点（、。）、濁点、ルビを含む合成画像で `--despeckle` が文字要素を欠損させないこと（孤立 2×2 ノイズのみ除去）。
  - `auto` / `gray` / `mono`（CCITT G4）全モードでの PDF 生成・`hayro` 再描画・`--ocr`＋透明テキスト埋め込み位置整合。
- **Phase 3・4（GUI・投機実行テスト）**:
  - `gui/tests/*.test.mjs` で状態管理・CLI フラグマッピング・ページ上書きシリアライズを検証。
  - Rust 単体/結合テストで投機実行の 4 不変条件（出力先ディレクトリ未作成、指紋変更時キャンセル＆再実行、実行中ジョブへの合流で二重実行しない、LRU 上限超過・削除時解放）を検証。
- **常時ゲート**: 各フェーズ完了時に `make ci`（`fmt` / `clippy -D warnings` / 全テスト / `cli_help_parity` / `docs_site` / `architecture_guard` / E2E）が全緑であること。

---

## 9. 非目標（本設計スコープ外）

- 書籍見開きの中央湾曲補正（Dewarping / 射影メッシュ歪み補正）
- 画像統計のみによる 180° 上下反転の自動判定
- ScanTailor 型の工程ウィザード UI およびページ内の部分写真領域を手描きマスク指定する機能
- 外部ネットワーク通信（OpenAI 互換 API や初回モデルダウンロード）の投機実行
