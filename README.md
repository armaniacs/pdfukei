# pdfukei

見開きページと単ページが混在するスキャンPDFを自動判別し、見開きページだけを無劣化で単ページに分割する Rust 製 CLI & デスクトップ GUI（macOS / Windows）ツールです。無劣化分割を土台に、スキャン清書（黒枠・傾き・余白、背景白地化、文字濃度・明瞭化、湾曲補正、2x 超解像＋紙地白化）と GUI の Before / 比較 / After スライダー確認、オフライン OCR の透明テキスト・構造化 sidecar、AI メタデータ支援まで端末内で一気通貫に備えています。

- 概要とダウンロード: https://armaniacs.github.io/pdfukei/
- アプリの利用ガイド: https://armaniacs.github.io/pdfukei/guide.html
- CLI の説明: https://armaniacs.github.io/pdfukei/cli.html
- 更新情報（v0.10.0）: https://armaniacs.github.io/pdfukei/updates.html

名前は日本神話の「誓約（うけい）」に由来します。1つのページを受け取り、見開きか単ページかを見極めて分割し、新たな単ページ群を生み出します。

## 特徴

- 無劣化クロップ分割 (`lopdf`): 画像の再圧縮・再エンコードを一切行わず、元ページ辞書を複製して `CropBox`（未設定時は `MediaBox` にフォールバック）を書き換えることで画質劣化・ファイルサイズ増大を防ぎます。ただし「左のみ／右のみ」（`--left-pages` / `--right-pages` と、白紙側を落とす自動判定）は `CropBox` を書き換えるだけで、表示されない側の画像データは PDF に残ります。PDF の表示と通常の印刷には出ませんが、画像抽出などで取り出せる場合があります。見える範囲を機密として配布する用途には使わないでください。
- 2段階の見開き自動判定 (`hayro` + `rayon`)
  1. アスペクト比判定: `/Rotate`（0 / 90 / 180 / 270度）を考慮した表示アスペクト比（幅 ÷ 高さ）が `--ratio`（デフォルト `1.2`）未満なら単ページとして維持します。
  2. 中央ノド画像認識判定: ピュア Rust の PDF レンダラ `hayro` で 72dpi 相当のグレースケール画像を生成し、上下 10%（ヘッダ・ノンブル）を除外した中央縦帯（全幅の約 4%）の各列の輝度標準偏差を計算します。ノドの影や白い余白（最小標準偏差 `<= --gutter-threshold`）を検出した場合のみ分割し、中央をまたぐ横長図表や白紙ページは維持します。
- 外部システムライブラリ不要: ピュア Rust で完結しているため、`libpdfium` などの外部バイナリなしで単一バイナリとして動作します。
- 右開き（縦書き書籍・漫画）対応: `--rtl` オプションで右ページ → 左ページの順に出力できます。
- 縦書き・横書きの自動判定: PDF の設定やスキャン画像の行の向きから、ページの出力順を決めます。
- 解答用紙の保護: 局所適応二値化と方向別モルフォロジー細線抽出により、薄色・点線の解答欄や左右2段組の解答用紙、中央を跨ぐ原稿用紙・訂正枠は横長でも分割しません（地図や棒グラフを含む問題見開きとは区別します）。
- 白紙の削除: `--drop-blank` で、ほぼ白紙のページと見開きの白紙の片面を取り除きます（片面表紙の見開きは左右独立に判定し、疎な表紙や記述問題の誤削除を防ぎます）。
- 削除ページの完全除去: `--drop-pages` / `--drop-blank` 等で削除したページをファイルから物理的に除去する場合は `--prune-dropped-pages` を併用します（ページ本体・画像・未参照オブジェクトを出力 PDF から除去）。
- 非表示側の画像データ除去: `--redact-hidden` を付けると、`--left-pages` / `--right-pages`・`--top-pages` / `--bottom-pages` や白紙片面の自動削除で外した側の画像データを PDF から除去します。Flate 系（Gray/RGB/CMYK/Indexed/ICCBased、1/2/4/8/16 bit）・CCITT G4・JPEG baseline を可逆再符号化（JPEG の境界ブロックのみ非可逆再エンコード）し、ページの `/Thumb` と `/Metadata` も除去します。progressive JPEG / CMYK JPEG / JPEG 2000 / JBIG2 / CCITT G3、既存テキスト層（OCR 透明テキストを含む）、注釈など未対応の形式・配置・残留経路は理由つきのエラーで失敗します（黙って成功扱いにしません）。既定オフであり、未指定時は従来どおり CropBox のみを書き換えます。
- 上下 2 分割と安全な自動検出: `--split-axis <auto|lr|tb>` で縦長ページの水平ノドを判定し、大判・同ファイル内の半分サイズ・高さ/幅 1.85 以上のページだけを上下分割します（通常の A4/B5 単ページは分割しません）。`--split-tb-pages` / `--top-pages` / `--bottom-pages` / `--vertical-order` で手動指定・片面保持・出力順を制御でき、`/Rotate` 0/90/180/270° に対応します。
- 無劣化のスキャン清書（Layer 1）: `--clean`（`--deskew` + `--crop-border` + `--unify-margins` の短縮）、`--margin-mode`、`--content-box`、`--no-clean-pages`。元画像ストリームを再圧縮せず Form XObject・CTM・クリップパスで傾き・外周黒枠・余白を整えます。`--auto-rotate` / `--rotate-pages` / `--adaptive-gutter` でページの向きとノド位置も補正できます。
- スキャン清書（Layer 2）: `--whiten` / `--whiten-strength` の背景白地化、`--darken-ink` / `--ink-strength` の文字濃度補正、`--enhance-text` / `--enhance-strength` の古典的文字明瞭化、`--super-res` / `--super-res-model-dir` の 2x 超解像＋紙地白化（`doc-restoration = "=0.4.3"`、`MIT OR Apache-2.0`、モデルは別配布・GUI のみ同梱・CLI 単体アーカイブと crates.io tarball には非同梱）、`--clean-mode <auto|gray|mono>`（mono は Sauvola 二値化 + CCITT Group 4）、`--clean-dpi`（72..600、既定 300）、`--despeckle`、`--clean-mode-pages` のページ別上書き。白地化・文字濃化・明瞭化・超解像では写真・図版を既定で保護し、`--no-protect-figures` で無効化できます。
- 湾曲補正: `--dewarp` / `--dewarp-pages` の自動推定（平坦ページ・解答枠・白紙は無劣化保持）と、`--dewarp-mesh` / `--dewarp-depth` の手動円筒曲面メッシュ指定。
- 構造化テキスト sidecar: `--ocr --ocr-sidecar <DIR>`、または GUI の「OCR結果をMarkdown / HTMLでも保存（出力先フォルダ）」で、既存 OCR 結果から `<入力名>.md` / `.html` を生成します。信頼度 0.85 未満・表グリッド・数式は省略して警告し、ルビ・色・図版は捏造せず原本 PDF を正本とする補助テキストです。

解答用紙の保護と白紙の削除は、画像認識を使います（`--no-visual` では働きません）。

## インストール

### Homebrew (macOS Apple Silicon)

[armaniacs/homebrew-pdfukei](https://github.com/armaniacs/homebrew-pdfukei) から CLI とデスクトップ GUI（`.app`）の両方をインストールできます。

```bash
# CLI (pdfukei)
brew install armaniacs/pdfukei/pdfukei

# デスクトップ GUI (/Applications/pdfukei.app)
brew install --cask armaniacs/pdfukei/pdfukei
```

Homebrew 7.0 以降で未信頼 Tap のエラーが表示された場合は、初回のみ `brew trust armaniacs/pdfukei` を実行してください。

### Scoop (Windows x86_64)

このリポジトリの `bucket/` を Scoop bucket として登録できます（GUI バイナリは CLI と PATH が衝突しないよう `pdfukei-gui` としてシム登録されます）。

```powershell
scoop bucket add pdfukei https://github.com/armaniacs/pdfukei

# CLI (pdfukei.exe)
scoop install pdfukei/pdfukei

# デスクトップ GUI (スタートメニュー登録 + pdfukei-gui コマンド)
scoop install pdfukei/pdfukei-gui
```

### crates.io (Rust 1.85 以降)

```bash
cargo install pdfukei
```

### ビルド済みアーカイブ

macOS (arm64)・macOS (Intel)・Linux (x86_64 / arm64)・Windows (x86_64) 向けのビルド済みアーカイブは [GitHub Releases](https://github.com/armaniacs/pdfukei/releases/latest) からダウンロードできます。ソースからのビルドは [CONTRIBUTING](https://github.com/armaniacs/pdfukei/blob/main/CONTRIBUTING.md) を参照してください。

## 使い方

```bash
pdfukei [OPTIONS] <INPUT>...
```

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `<INPUT>...` | (必須) | 入力 PDF ファイルパス（複数指定で一括処理。`-o` との併用は不可） |
| `-o, --output <OUTPUT>` | `<入力名>_single.pdf` | 単一入力時の出力 PDF ファイルパス（既存ファイルへの上書きは `--force` が必要） |
| `--output-dir <DIR>` | (なし) | 一括処理時の出力ディレクトリ（省略時は各入力と同じ場所） |
| `--direction <MODE>` | `auto` | ページ出力順（`auto`: 縦書き/横書きを自動検出、`rtl`: 右開き、`ltr`: 左開き） |
| `--rtl` | `false` | 右開きを強制指定（`--direction rtl` の短縮指定） |
| `--ratio <FLOAT>` | `1.2` | 見開き候補とみなすアスペクト比（表示幅 ÷ 表示高さ）のしきい値 |
| `--overlap <FLOAT>` | `0.0` | 中央ノドの重なり割合（例: `0.02` で全幅の 2% 分を左右両方に残す） |
| `--no-visual` | `false` | 画像認識をスキップし、アスペクト比のみで判定する |
| `--gutter-threshold <FLOAT>` | `18.0` | ノド判定の縦方向輝度標準偏差の上限値 |
| `--drop-blank` | `false` | ほぼ白紙のページおよび見開きのほぼ白紙な片面を自動削除する |
| `--keep-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を強制的に単ページ維持（例: `1,9`） |
| `--split-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を強制的に 2 分割（例: `2,5`） |
| `--left-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を左半分のみ残す（例: `2,5`）。`CropBox` を書き換えるだけで、右半分の画像データは PDF に残る（表示・通常の印刷には出ないが、画像抽出などで取り出せる場合がある）。見える範囲を機密として配布する用途には使わないこと |
| `--right-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を右半分のみ残す（例: `2,5`）。`CropBox` を書き換えるだけで、左半分の画像データは PDF に残る（表示・通常の印刷には出ないが、画像抽出などで取り出せる場合がある）。見える範囲を機密として配布する用途には使わないこと |
| `--split-tb-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を上下 2 分割（例: `2,5`）。出力順は `--vertical-order` で指定 |
| `--top-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を上半分のみ残す（例: `2,5`）。`CropBox` を書き換えるだけで、下半分の画像データは PDF に残る。除去するには `--redact-hidden` を併用 |
| `--bottom-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を下半分のみ残す（例: `2,5`）。`CropBox` を書き換えるだけで、上半分の画像データは PDF に残る。除去するには `--redact-hidden` を併用 |
| `--split-axis <AXIS>` | `auto` | 自動検出の分割軸。`auto`: 横長は左右、縦長は大判（短辺 680pt 以上かつ長辺 950pt 以上）・同ファイル内に半分サイズのページがある・高さ/幅 1.85 以上のいずれかを満たすページだけ水平ノドを判定して上下分割（`--no-visual` 時は縦長を分割しない）。`lr`: 左右のみ。`tb`: 上書きされていない全ページを上下で判定（`--no-visual` では比率のみで分割） |
| `--vertical-order <ORDER>` | `ttb` | 上下 2 分割ページの出力順（`ttb`: 上 → 下、`btt`: 下 → 上） |
| `--drop-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を出力から強制削除（例: `1,10`） |
| `--prune-dropped-pages` | `false` | `--drop-pages` / `--drop-blank` 等で削除したページのオブジェクトと未参照オブジェクトを出力 PDF から物理的に除去する（未指定時はページツリーから外すだけでデータはファイルに残る） |
| `--redact-hidden` | `false` | `--left-pages` / `--right-pages` や白紙側自動削除で「左のみ／右のみ」になったページの非表示側画像データを除去する。可逆再符号化（JPEG は境界ブロックのみ非可逆再エンコード）とページ `/Thumb`・`/Metadata` の除去を行う。未対応の画像形式（progressive/CMYK JPEG・JPEG 2000・JBIG2・CCITT G3）・配置・既存テキスト層（OCR 透明テキストを含む）・注釈などは理由つきエラーになる。GUI の同項目と同じ core オプション |
| `--auto-rotate` | `false` | 見開き判定の前段階で、90°/270° 横倒しになった孤立ページを多数派の向き・文字方向に合わせて自動回転する（180° 自動反転は行わない） |
| `--rotate-pages <P:DEG,...>` | (なし) | カンマ区切り 1 始まりの入力ページ番号に対し、既存 `/Rotate` へ 90 の倍数の時計回り追加回転を適用する（例: `1:90,3:-90`）。`--auto-rotate` より優先 |
| `--adaptive-gutter` | `false` | 分割位置を中央 `0.50` 固定ではなく中央 `±5%`（`0.45..0.55`）から輝度分散最小のノド谷へ自動微調整する |
| `--clean` | `false` | Layer 1 無劣化清書を一括有効化する（`--deskew` + `--crop-border` + `--unify-margins` の短縮指定） |
| `--deskew` | `false` | 150 DPI 解析でページの傾きを自動検出し、Form XObject の CTM で画像を再圧縮せず水平・垂直に補正する |
| `--crop-border` | `false` | 外周の黒いスキャナ枠・ノド縦筋を版面外へ無劣化クリップする（解答用紙の大きな外枠罫線は保護） |
| `--unify-margins` | `false` | 出力ページの寸法を `--margin-mode` の基準サイズへ揃え、版面を実寸 1:1（超過時のみ縮小）で中央配置する。既定 `keep-size` では単ページ維持（`KeepSingle`）のページは元のサイズを保持し、分割由来ページのみ中央値サイズへ揃える |
| `--margin-mode <MODE>` | `keep-size` | Layer 1 余白統一の基準サイズ方式（`keep-size`: 分割後ページ中央値 / `trim`: 版面周囲へトリム / `a4`: A4 / `b5`: JIS B5） |
| `--content-box <P:X0,Y0,X1,Y1>` | (なし) | 1 始まりの出力ページ番号に対する表示空間の版面正規化矩形 `[0..1]`（`;` 区切りまたは複数回指定、自動検出より優先） |
| `--no-clean-pages <PAGES>` | (なし) | カンマ区切り 1 始まりの出力ページ番号で `--clean` 等の Form XObject 清書をスキップする（例: `1,3`） |
| `--whiten` | `false` | オプトインの Layer 2 背景白地化（周辺減光・ノド影・グレー地色を純白へ平坦化。ページ画像を純 Rust JPEG で再エンコードし、旧画像・未到達オブジェクトは除去。単独指定時は Step 2 分割結果へ適用） |
| `--whiten-strength <FLOAT>` | `0.5` | `--whiten` の白点引き上げの強さ（範囲 `0.0..=1.0`、大きいほど背景を純白へ寄せる） |
| `--darken-ink` | `false` | オプトインの Layer 2 文字濃度補正（薄いスキャン文字の黒点をページごとに自動推定し、照明正規化後の輝度だけを 0 側へ引き下げる。色相は保持し、ページ画像を純 Rust JPEG で再エンコード。単独指定時は Step 2 分割結果へ適用） |
| `--ink-strength <FLOAT>` | `0.5` | `--darken-ink` の補正の強さ（範囲 `0.0..=1.0`、`0.0` は恒等、大きいほど薄い文字を黒へ寄せる） |
| `--enhance-text` | `false` | オプトインの Layer 2 文字明瞭化（軽いぼやけ・薄い印字・低コントラスト向け。推定紙地背景で照明正規化した輝度へ多スケール非対称 USM を適用し、紙地超えの白ハローを出さずに細線・ルビの芯とエッジを改善。色相を保持し、保護マップ・彩度ゲートを共有。単独指定時は Step 2 分割結果へ適用） |
| `--enhance-strength <FLOAT>` | `0.5` | `--enhance-text` の強さ（範囲 `0.0..=1.0`、`0.0` は恒等、`--enhance-text` 未指定時は出力不変） |
| `--super-res` | `false` | オプトインの Layer 2 2x 超解像＋印刷向け紙地白化（純 Rust `doc-restoration` `text-first-2x-t128-v0.1.0`、`MIT OR Apache-2.0`。物理ページ寸法を維持し、入力目標は `--clean-dpi` の 1/2・長辺上限 2100px で 2x 出力を 4200px 以内に収める。`--whiten` 併用時は二重白化を避け、再エンコードを実行） |
| `--super-res-model-dir <DIR>` | (なし) | `doc-restoration-2x-textfirst-t128-v0.1.0.onnx` を配置したディレクトリを明示指定（直接または `doc-restoration/` 配下。`PDFUKEI_SUPER_RES_MODEL_DIR`・同梱・OS キャッシュより優先し、不備時はフォールバックせず即エラー。未指定時は初回のみ GitHub Release `v0.1.0` から取得して SHA-256 検証、`PDFUKEI_SUPER_RES_OFFLINE=1` でオフライン強制） |
| `--no-protect-figures` | `false` | Layer 2（`--whiten` / `--darken-ink` / `--enhance-text` / `--super-res`）の既定の写真・図版自動保護を無効化する（`--super-res` 時は `FullPage` 適用、`--clean-mode mono` は最終 1-bit 二値化で階調が失われるため、写真混在ページは `auto` / `gray` 推奨） |
| `--clean-mode <MODE>` | `auto` | Layer 2 出力モード（`auto`: 無彩色ページはグレースケール JPEG・カラー要素を含むページは RGB JPEG / `gray`: 全ページをグレースケール JPEG / `mono`: Sauvola 局所適応二値化＋CCITT Group 4 1bit） |
| `--clean-dpi <DPI>` | `300` | Layer 2 ラスタライズ上限 DPI（正の有限値、範囲 `72..=600`、長辺上限 4200px で過剰拡大を抑制） |
| `--despeckle` | `false` | 300 DPI 換算で外形 3×3 px 以下の完全孤立した黒点ゴミのみを除去する保守的デスペックル（句読点・濁点・ルビは近傍に字画があるため保護） |
| `--clean-mode-pages <P:MODE,...>` | (なし) | カンマ区切り 1 始まりの出力ページ番号ごとの Layer 2 モード上書き（`auto` / `gray` / `mono` / `off`。`off` はそのページのみ Layer 2 をスキップし、`--redact-hidden` 併用時は Step 2 で非表示側を除去） |
| `--dewarp` | `false` | 150 DPI 解析画像からページ上下端エッジ追跡および縦書き/横書き日本語文字行曲線トレースによりノド湾曲・カメラ台形パースを自動推定して平坦化（曲率・パースがしきい値未満の平坦ページ・解答枠ページ・白紙ページは再エンコードせず無劣化保持。`--dry-run --format json` で推定メッシュと `dewarp_status` / `dewarp_curvature` / `dewarp_mesh` を出力） |
| `--dewarp-pages <P:MODE,...>` | (なし) | カンマ区切り 1 始まりの出力ページ番号ごとの自動湾曲補正上書き（`auto` / `off`。手動 `--dewarp-mesh` は `auto` より優先、`off` はそのページの湾曲補正のみスキップ） |
| `--dewarp-mesh <P:SPEC>` | (なし) | 出力ページ単位の手動円筒曲面メッシュ指定（`<P:top x0,y0,...|bot x0,y0,...[|depth]>`、左上原点正規化座標 `[0,1]^2`、`;` 区切りまたは複数回指定可。対象ページのみ純 Rust Catmull-Rom で湾曲補正し、対象外ページは無劣化維持） |
| `--dewarp-depth <FLOAT>` | `2.0` | `--dewarp` および `--dewarp-mesh`（ページ個別の `depth` 省略時）で使う円筒曲面の奥行き係数（範囲 `0.5..=5.0`） |
| `--no-split` | `false` | 見開きの自動分割を行わず単ページ維持（単ページスキャンの OCR 用） |
| `--ocr` | `false` | オンデバイス日本語 OCR を各出力ページに実行（エンジンは `--ocr-engine`。`--dry-run --format json` で抽出結果を確認可） |
| `--ocr-sidecar <DIR>` | (なし) | `--ocr` 必須。既存 OCR 結果だけから構造化 Markdown / HTML sidecar を `<DIR>/<入力ファイル名の拡張子を除いた名前>.md` と `.html` に出力（原本 PDF・画像 XObject・OCR JSON・透明テキスト埋め込みは無変更）。信頼度 0.85 未満・3×3 以上の短い数値セル表・ASCII 数式/括弧/バックスラッシュ行（高信頼度の純数値等式を除く）は省略して警告注記と原本参照を明記。HTML はエスケープ済みで `<script>`・外部リンクなし。`--dry-run` 時は生成せず、既存 sidecar は `--force` なしで拒否 |
| `--ocr-engine <ID>` | `orono-tiny`（推奨） | OCR エンジン ID。`orono-tiny` は縦書き・横書き混在向けの既定エンジン（環境変数 `PDFUKEI_OCR_ENGINE` でも指定可。一覧は `--list-ocr-engines`） |
| `--ocr-report` | `false` | `--ocr` と併用。処理後に匿名の計測記録（エンジン、ページ数、行数、平均信頼度、1 ページあたりの秒数、ピーク RSS）を stderr に Markdown で出力する。認識テキスト・ファイル名・パスは含まず、何も送信しない。issue への貼り付け用 |
| `--list-ocr-engines` | (なし) | このビルドに組み込まれた OCR エンジンとそのバリアント・既定バリアントを一覧表示して終了（INPUT 不要） |
| `--ocr-model <VARIANT>` | エンジン既定 | 選択したエンジン内のモデルバリアント（`pp-ocrv6` は `medium`: 約139MB・既定の高精度 / `small`: 約31MB・軽量。`orono-tiny` は `tiny` のみ: 約22MB・縦書き横書き混在向け） |
| `--ocr-model-dir <DIR>` | (なし) | 選択中エンジンの ONNX モデル入りディレクトリを明示指定（`pp-ocrv6` は `det/` と `rec/`、`orono-tiny` は 4 ファイル（`koume_int8_light.onnx` `kibinago_v_int8.onnx` `kibinago_h_int8.onnx` `vocab.json`）を直接、または `orono-tiny/` 配下に配置。未指定時は同梱→OS標準キャッシュの順に探索し、初回はダウンロードして SHA-256 を検証） |
| `--ocr-min-score <FLOAT>` | `0.5` | OCR テキスト行を採用する信頼度のしきい値（範囲 `0.0..=1.0`、未満は除外） |
| `--force-ocr` | `false` | 既存テキスト層を除去して OCR 透明テキストに置き換える（未指定時は既存テキスト層を保持） |
| `--suggest-metadata` | `false` | AIメタデータ提案（ファイル名案・カテゴリ・要約）を出力し、実出力 PDF の XMP（`dc:subject` / `dc:description` / `pdf:Keywords`）と `/Info`（`/Keywords` / `/Subject`）にも埋め込む（`--dry-run --format json` の `metadata` オブジェクトでも確認可） |
| `--apply-rename` | `false` | 出力ファイル名を提案ファイル名に変更する（入力は変更しない。要 `--suggest-metadata`） |
| `--ai-provider <PROVIDER>` | `auto` | メタデータ生成元（`auto`: Apple Intelligence（対応環境）→ヒューリスティック / `apple` / `heuristic` / `openai-compat`）。`openai-compat` 以外は外部通信なし |
| `--no-ai-heuristic` | `false` | AI プロバイダ（`apple` / `openai-compat`）の出力に対するヒューリスティック補正（漢数字和暦→算用数字変換・表紙年度の補完など）を無効にする |
| `--ai-base-url <URL>` | (なし) | OpenAI互換エンドポイントのベースURL（`--ai-provider openai-compat` 専用。環境変数 `PDFUKEI_AI_BASE_URL` も可。`https://` 必須、ローカル開発用に `http://localhost`・`http://127.0.0.1`・`http://[::1]` のみ許可。URL の userinfo・query・fragment は使用不可） |
| `--ai-model <MODEL>` | (なし) | OpenAI互換のモデル名（`--ai-provider openai-compat` 専用。環境変数 `PDFUKEI_AI_MODEL` も可） |
| `--ai-api-key-env <ENV_VAR>` | `PDFUKEI_AI_API_KEY` | APIキーを保持する環境変数名（キー平文のCLI引数は設けない） |
| `--ai-comm-log <PATH>` | (なし) | 通信ログの単一ファイル保存先（未指定時はOS標準データディレクトリの日次ファイル。いずれも7日保持＋自動パージ、APIキー完全マスク） |
| `--ai-timeout-secs <SECS>` | `30` | OpenAI互換リクエストのタイムアウト秒数 |
| `-q, --quiet` | `false` | ページごとの判定ログ出力を抑制する |
| `--force` | `false` | 既存の出力ファイルへの上書きを許可する（入力と同じパスの指定は常に拒否） |
| `--dry-run` | `false` | 出力ファイルを作らず判定だけ表示する（分割前の確認用） |
| `--format <FORMAT>` | `text` | `--dry-run` の出力形式（`text`: 人間可読 / `json`: 機械可読） |

### 使用例

```bash
# 基本実行（出力は book_single.pdf）
pdfukei book.pdf

# 縦書き書籍・漫画（右開き）で中央に 2% の重なりを残して分割
pdfukei --rtl --overlap 0.02 manga.pdf -o manga_out.pdf

# 画像認識をスキップしてアスペクト比のみで高速分割
pdfukei --no-visual --ratio 1.3 scan.pdf

# ログ出力を抑制してバッチ処理
pdfukei -q input.pdf -o output.pdf

# 1 と 10 ページを出力から強制削除
pdfukei --drop-pages 1,10 input.pdf -o output.pdf

# 削除対象のページを出力PDFから物理的に削除
pdfukei --drop-pages 1,10 --prune-dropped-pages input.pdf -o output.pdf
```

### ページの削除

無駄なページを削除するオプションは 2 つあります。

- `--drop-pages <PAGES>`: 指定したページ番号を出力から強制削除します（カンマ区切り 1 始まり。例: `--drop-pages 1,10`）
- `--drop-blank`: ほぼ白紙のページと、見開きのほぼ白紙な片面を自動削除します。画像認識で判定するため `--no-visual` では働きません

ページ番号は元の入力 PDF のページ番号です。`--dry-run --format json` を使うと、削除対象のページ（`action` / `dropped_count` など）を出力前に確認できます。

`--left-pages` / `--right-pages` は表示範囲の切り替え（`CropBox` の変更）であり、非表示側の画像データは PDF に残るため、ページの削除用途には向きません。

`--drop-pages` / `--drop-blank` 等でページ単位で削除したページは、既定ではページツリーから外すだけでページ本体や画像データが PDF ファイル内に残ります。`--prune-dropped-pages` を付けると、削除したページのオブジェクトと未参照オブジェクトを出力 PDF から除去します。`--left-pages` / `--right-pages` や、白紙側を落とす自動判定による非表示側は CropBox の書き換えのみで、このオプションの対象外です。非表示側の画像データも除去したい場合は `--redact-hidden` を併用します（既定オフ）。

## 対応環境・GitHub Releases 配布物

`pdfukei` は外部 PDF ライブラリ（`libpdfium` 等）に依存しないピュア Rust 構成です。GitHub Actions による検証対象とリリース配布物は以下の通りです。

| OS / アーキテクチャ | GitHub Releases 配布物 (`v*` タグ) | GitHub Actions CI | 動作条件・補足 |
| --- | --- | --- | --- |
| macOS (Apple Silicon / arm64) | `pdfukei-cli-macos-arm64.tar.gz`<br>`pdfukei-gui-macos-arm64.app.zip` | CLI + GUI | macOS 11 以降（標準 WKWebView）。未署名のため初回起動時は Gatekeeper の許可が必要です。 |
| macOS (Intel / x86_64) | `pdfukei-cli-macos-x86_64.tar.gz` | CLI のみ | GUI はソースビルドに対応しています。 |
| Windows (x86_64) | `pdfukei-cli-windows-x86_64.zip`<br>`pdfukei-gui-windows-x86_64.zip` | CLI + GUI | Windows 10 / 11 (64-bit) + WebView2 Runtime（Windows 11 は標準搭載）。未署名のため初回は SmartScreen の確認が出る場合があります。 |
| Linux (x86_64 / aarch64) | `pdfukei-cli-linux-x86_64.tar.gz`<br>`pdfukei-cli-linux-aarch64.tar.gz`（glibc 2.35 以降） | CLI のみ | CLI はピュア Rust で単体動作。GUI をソースビルドする場合は WebKitGTK (`webkit2gtk-4.1` / `gtk3`) の開発パッケージが必要です。 |

### OS ごとの機能差

- PDF 自動判定・無劣化分割・プレビュー・PDF `/Producer` バージョン記録: macOS / Windows / Linux すべてで共通して動作します。
- 出力ファイルのフォルダ表示: macOS は Finder (`open -R`)、Windows はエクスプローラー (`explorer /select,`) に対応しています（Linux GUI は未対応）。
- OS 拡張メタデータの自動引き継ぎ: macOS のみ `kMDItemWhereFroms`（「入手先」）・Finder タグ・コメントを出力ファイルへ引き継ぎます（Windows / Linux ではスキップ）。

## デスクトップ GUI アプリ (macOS / Windows)

ドラッグ＆ドロップで複数の PDF を一括処理でき、分割位置・出力順・白紙削除・解答用紙保護をページごとにプレビュー確認して上書き指定できます。最新の画面スナップショットつき手順は[利用ガイド](https://armaniacs.github.io/pdfukei/guide.html)を参照してください。

### 主な GUI 機能

- **プレビュー＆ページ別手動切替**: 裁断ライン・ノド重なり帯・白紙削除マスク・出力順バッジを確認しながら、6 択（自動 / 2分割 / 単ページ / 左のみ / 右のみ / 削除）で即時調整できます。判定バーの「左右 | 上下」トグルで上下 2 分割（上下2分割 / 上のみ / 下のみ）へ切り替えられ、After プレビューでは左右・上下分割の 2 ページをカードで同時表示し、クリックした面だけ回転・版面枠調整・清書オフ・白地化モード上書きができます。
- **清書前後スライダー比較（Before / 比較 / After）**: プレビュー上部の表示切替を 3 択に拡張し、「比較」では選択中出力ページの清書前（Layer 2 の白地化・文字濃化・文字明瞭化・デスペックル・出力モードを OFF にし、分割・回転・湾曲・Layer 1 の形状は共通）と清書後を 1 枚のステージに重ねて、中央のスライダーをドラッグまたはキーボード操作して左右に開示できます。初期位置は 50% で、ページ・出力ページ・モードを切り替えても保持し、新規ファイル選択やクリアで 50% に戻ります。比較中は閲覧専用で、分割線・削除マスク・版面枠・湾曲ハンドル・手のひらパン（Space 一時パンを含む）を無効化し、ズーム・実寸・フィット・ホイールスクロール・高解像度差し替えは利用できます。清書オプションや強さスライダーを変更すると「比較」へ自動で切り替わります。
- **スキャン清書と湾曲補正**: サイドバーの「スキャン清書」から、黒枠・傾き・余白を画像再圧縮なしで整える Layer 1、背景白地化・文字濃度補正・古典的文字明瞭化・写真/図版保護・モノクロ CCITT G4・デスペックルを行う Layer 2、ノド湾曲・撮影歪みを自動推定して青いメッシュと赤い制御点で微調整できる湾曲補正を操作できます。超解像（`doc-restoration`）は時間がかかるため、トグル直下に「超解像処理は時間がかかります」と断り書きを表示します。近くの「超解像モデルを取得」ボタンでモデルを事前に取得・準備でき、取得中は進捗と状態を表示します。プレビューで未取得モデルが必要になった場合も自動取得を維持しつつ、進捗を表示します（オフラインや失敗時は日本語のエラーを表示）。Before / After で効果を確認でき、変更は投機実行と出力 PDF に反映されます。
- **プレビューのズーム・パン・高解像度表示**: 実寸（1pt = 96/72 CSS px の 100%）・25〜400% プリセット・フィット・手のひら移動、2 本指スクロール、Shift + ホイールの横スクロール、Space 押下中のドラッグ移動に対応し、高倍率時は 960 / 1600 / 2400px の高解像度プレビューへ自動で差し替えます。
- **自動先読み（投機実行）**: 「清書詳細設定」の「画像処理を投機的にバックグラウンドで実行する」（既定 ON）がオンのとき、設定変更から約 10 秒操作がない場合に、ローカル分割・清書（ローカルにモデルがある場合の超解像、および取得済みモデルのローカル OCR を含む）をバックグラウンドで先読みします。OFF のときは先読みせず、実行中の先読みジョブもキャンセルします。「分割を実行」はキャッシュ再利用または実行中ジョブへの合流で二重計算を避け、実行前には出力先へファイルを作成しません。外部通信や未取得モデルのダウンロードは先読みしません（最大 2 ファイル・推定 256MB の LRU）。
- **削除ページの完全除去**: 「削除対象のページを出力PDFから完全に削除」をオンにすると、白紙削除や手動削除で外したページのオブジェクトと未参照オブジェクトを出力 PDF から除去します（既定はオフで、外したページは出力ページ一覧から消えるだけです）。片面出力の非表示側データは「片面出力（左/右/上/下のみ）で外した側の画像データを除去」で別途除去でき、未対応形式はエラーになります。
- **変換後ファイル名表示＆出力フォルダ連携**: 一括変換の完了後は、対象ファイル一覧で元ファイル名の隣に `元.pdf → 変換後.pdf` を表示（長い AI リネーム名も折り返し＋ホバーでフルパス表示）。`Finder`（macOS）/ `Explorer`（Windows）リンクから出力先をすぐ開けます。
- **既存テキスト層の可視化とファイル別切替**: 既にテキスト層を含む PDF にはプレビューの「テキスト層あり」バッジと一覧の `テキスト Np` 表示が付き、ファイル単位で `全体設定に従う` / `残す` / `置き換える` を選べます。
- **上書き保護とリアルタイム進捗**: 既存出力ファイルの上書きは既定で拒否され、必要なときだけ「既存の出力ファイルを上書きする」（セッション限定・保存されない）をオンにできます。実行中はファイル単位・OCR ページ単位の進捗率と AI 提案ステージを正確に表示します。

### OCR・AI 支援（GUI・ベータ）

OCR・AI機能はベータ版です。認識結果や提案内容を必ずご確認のうえご利用ください。

- **透明テキスト OCR（日本語・オフライン）**: 「透明テキストOCRを埋め込む」で元画像を再圧縮せず検索・コピー可能な透明テキストを埋め込みます。既定エンジン `orono-tiny` 0.2.10（縦書き・横書き混在向け、約22MB・アプリ同梱で初回から完全オフライン、複数ページ並列 OCR 対応）に加え、`pp-ocrv6` の `medium`（約139MB）と `small`（約31MB）を初回自動取得（SHA-256検証）で選択できます。初めて OCR をオンにしたときにエンジン選択ダイアログ（orono-tiny を推奨表示）が一度だけ出て、選択は保存されます。「OCRの計測記録を送る…」から、認識テキスト・ファイル名・パスを含まない計測記録を確認・編集したうえで issue に送れます（自動送信なし）。「既存テキスト層を置き換える」で既存テキスト層の再 OCR 置換にも対応します。「OCR結果をMarkdown / HTMLでも保存（出力先フォルダ）」をオンにすると、出力先フォルダ（未指定なら元PDFと同じフォルダ）へ `<入力名>.md` / `<入力名>.html` の補助テキストを保存します（低信頼度・表・数式は省略して警告し、原本 PDF を正本とします）。
- **段階進捗つき AI 提案カード**: 「選択中の提案を確認」実行中はスピナーと処理ステップ（PDF 解析 → OCR モデル準備 → ページ別 OCR 進捗バー → AI 推論）を表示し、完了後にファイル名案（編集可）・**固定 12 カテゴリ**・使用プロバイダ・要約を提案カードに表示します。ファイルごとに「承認して出力名に使う」／「却下」を選べ、「提案ファイル名で出力する（元PDFは不変）」で出力名へ反映できます。
- **XMP / `/Info` メタデータ埋め込み**: AI 提案を有効にして書き出すと、固定 12 カテゴリ（`試験・評価` / `教材・学習資料` / `契約・法務` / `会計・経理` / `公的・行政・手続き` / `業務・企画・会議` / `マニュアル・仕様書・手順書` / `論文・調査レポート` / `一般書籍` / `技術書` / `漫画・コミック` / `その他・一時保管`）を XMP `dc:subject`（`<rdf:Bag>` 先頭）・`pdf:Keywords`・`/Info` `/Keywords` へ、要約を `dc:description`・`/Info` `/Subject` へ自動埋め込みします。
- **プロバイダ選択とヒューリスティック補正**: AI プロバイダは「自動（オンデバイス）」（macOS 26+ Apple Intelligence → 内蔵ルール自動フォールバック・通信なし）、「ルールベース」（完全オフライン）、「OpenAI互換」から選べます。既定オンの「AI提案にヒューリスティック補正を適用」により、漢数字和暦→算用数字変換や表紙年度補完も自動適用されます（オフにすることも可能）。「OpenAI互換」選択時は通信中バッジと 7 日間保存のマスク済み通信ログ（「通信ログを開く」）で通信を可視化し、API キーはメモリ専用欄または環境変数名で扱い一切保存しません。

## 要望・不具合

アプリの「要望・不具合を送る」ボタンから、版・OS・設定・直近の判定・直近のエラー（最大 5 件）を自動添付した GitHub issue
の下書きを開けます。本文は送信前に確認・編集でき、ファイル名やパス・ユーザー名は自動で伏せます。「GitHubを開く」を押すまでブラウザは開かず、アプリ自身はネットワーク通信をしません。本文が長すぎる場合やブラウザを開けない場合は、本文をクリップボードにコピーして issue 画面への貼り付け案内を表示します。

手動で送る場合は [GitHub issue](https://github.com/armaniacs/pdfukei/issues) で受け付けています。版、OS、指定したオプション、起きたことを添えてください。issue は公開されるので、ファイル名などの公開したくない情報は書かないでください。

## ライセンス

[Apache License 2.0](https://github.com/armaniacs/pdfukei/blob/main/LICENSE) © 2026 Yasuhiro ARAKI
