# Architecture

`pdfukei` の内部構造・見開き判定アルゴリズム・座標変換・GUI IPC の設計メモです。

## 1. クレート構成

```text
pdfukei (root workspace)
├── src/                # コアライブラリ & CLI バイナリ (`pdfukei`)
│   ├── cli.rs          # clap 引数解析・バリデーション
│   ├── geometry.rs     # PdfRect / Rotation / 左右 CropBox 計算
│   ├── detector.rs     # 2段階見開き自動判定 (hayro + rayon)
│   ├── splitter.rs     # lopdf 無劣化クロップ分割
│   ├── preview.rs      # 検査 API & PNG プレビュー生成
│   ├── lib.rs
│   └── main.rs
├── tests/              # 動的生成ダミー PDF による結合テスト
├── gui/
│   ├── dist/           # ゼロビルド Vanilla HTML/CSS/JS フロントエンド
│   └── src-tauri/      # Tauri v2 デスクトップ GUI バックエンド (`pdfukei-gui`: macOS / Windows)
└── scripts/            # アイコン生成 (png/icns/ico)・macOS .app バンドル作成・E2E 検証
```

CLI と GUI は両方ともルートクレート `pdfukei` のロジックを直接利用しており、判定結果や分割座標が完全に一致します。

## 2. 2段階見開き自動判定 (`src/detector.rs`)

### Step 1: アスペクト比ゲート
各ページの有効ボックス（`CropBox`、未設定時は `MediaBox`、親 `/Pages` からの継承属性も解決）と `/Rotate` から表示サイズ `(display_width, display_height)` を算出します。

- `display_width / display_height < ratio`（デフォルト `1.2`）→ **単ページ維持**
- `--no-visual` が指定されている場合は Step 2 をスキップして即座に **2分割**

### Step 2: 中央ノド画像認識判定
Step 1 を通過したページを `rayon` で並列に処理します。

1. `hayro` で `x_scale = 1.0, y_scale = 1.0`（72dpi 相当）にラスタライズし、白背景合成したグレースケール輝度配列 `L = 0.299R + 0.587G + 0.114B` を生成します。
2. ページ全体の輝度標準偏差が `10.0` 未満の場合は **白紙ページ** とみなし分割せず維持します。
3. 上下 10%（ヘッダ・ノンブル領域）を除外し、中央の縦帯（全幅の約 4%、最低 1 列）を抽出します。
4. 縦帯内の各列（column）について縦方向の輝度標準偏差を計算し、その最小値 `min_col_stddev` を求めます。
   - `min_col_stddev <= gutter_threshold`（デフォルト `18.0`）→ 白余白または一様なノド影あり → **見開き2分割**
   - `min_col_stddev > gutter_threshold` → 中央をまたぐ図表・イラストあり → **横長単ページ維持**

## 3. `/Rotate` 座標系と無劣化クロップ分割 (`src/geometry.rs`, `src/splitter.rs`)

PDF ユーザー空間（左下原点、`+X` 右、`+Y` 上）に対し、時計回り回転 `/Rotate` を考慮した視覚上の「左ページ」「右ページ」の `CropBox` は以下の通りです（`ov = display_width * overlap`）：

| `/Rotate` | 表示サイズ `(W, H)` | 視覚上の左ページ | 視覚上の右ページ |
| --- | --- | --- | --- |
| `0°` | `(w, h)` | `[x0, y0, mid_x + ov, y1]` | `[mid_x - ov, y0, x1, y1]` |
| `180°` | `(w, h)` | `[mid_x - ov, y0, x1, y1]` | `[x0, y0, mid_x + ov, y1]` |
| `90°` | `(h, w)` | `[x0, y0, x1, mid_y + ov]` | `[x0, mid_y - ov, x1, y1]` |
| `270°` | `(h, w)` | `[x0, mid_y - ov, x1, y1]` | `[x0, y0, x1, mid_y + ov]` |

- `--rtl` 指定時は出力順を `[右ページ, 左ページ]` に入れ替えます。
- 分割時は元ページの辞書を複製し、1 枚目に元の `ObjectId` を再利用、2 枚目を新規 `ObjectId` として追加します。`/Contents` や画像ストリームは間接参照のまま共有されるため、再圧縮による画質劣化は発生しません。
- 親 `/Pages` ノードから継承されていた `MediaBox` / `Resources` / `Rotate` はページ辞書へ実体化したうえでルート `/Pages` の `/Kids` と `/Count` を再構築します。

## 4. Tauri GUI IPC (`gui/src-tauri/src/main.rs`)

| コマンド / イベント | 方向 | 概要 |
| --- | --- | --- |
| `inspect_pdf_file(path, options)` | Frontend → Rust | 全ページの判定結果・サイズ・回転角を非同期 (`spawn_blocking`) で取得 |
| `render_page_preview(path, pageNumber, maxWidth)` | Frontend → Rust | 指定ページを `hayro` で PNG 化し Data URL として返却 |
| `process_batch(files, outputDir, options)` | Frontend → Rust | 複数 PDF を順次分割し、結果サマリーとページ別ログを返却 |
| `reveal_in_finder(path)` | Frontend → Rust | macOS の `open -R` / Windows の `explorer /select,` で出力ファイルをファイルマネージャ表示 |
| `pdfukei://progress` | Rust → Frontend | バッチ処理中のファイル単位進捗をリアルタイム通知 |
| `tauri://drag-drop` | Tauri → Frontend | Finder / エクスプローラーからの複数 PDF ドロップを受け取りキューへ追加 |
