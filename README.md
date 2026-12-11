# pdfukei

見開きページと単ページが混在するスキャンPDFを自動判別し、見開きページだけを無劣化で左右の単ページに分割する Rust 製 CLI & デスクトップ GUI（macOS / Windows）ツールです。

- 概要とダウンロード: https://armaniacs.github.io/pdfukei/
- アプリの利用ガイド: https://armaniacs.github.io/pdfukei/guide.html
- CLI の説明: https://armaniacs.github.io/pdfukei/cli.html

名前は日本神話の「誓約（うけい）」に由来します。1つのページを受け取り、見開きか単ページかを見極めて分割し、新たな単ページ群を生み出します。

## 特徴

- 無劣化クロップ分割 (`lopdf`): 画像の再圧縮・再エンコードを一切行わず、元ページ辞書を複製して `CropBox`（未設定時は `MediaBox` にフォールバック）を書き換えることで画質劣化・ファイルサイズ増大を防ぎます。
- 2段階の見開き自動判定 (`hayro` + `rayon`)
  1. アスペクト比判定: `/Rotate`（0 / 90 / 180 / 270度）を考慮した表示アスペクト比（幅 ÷ 高さ）が `--ratio`（デフォルト `1.2`）未満なら単ページとして維持します。
  2. 中央ノド画像認識判定: ピュア Rust の PDF レンダラ `hayro` で 72dpi 相当のグレースケール画像を生成し、上下 10%（ヘッダ・ノンブル）を除外した中央縦帯（全幅の約 4%）の各列の輝度標準偏差を計算します。ノドの影や白い余白（最小標準偏差 `<= --gutter-threshold`）を検出した場合のみ分割し、中央をまたぐ横長図表や白紙ページは維持します。
- 外部システムライブラリ不要: ピュア Rust で完結しているため、`libpdfium` などの外部バイナリなしで単一バイナリとして動作します。
- 右開き（縦書き書籍・漫画）対応: `--rtl` オプションで右ページ → 左ページの順に出力できます。
- 縦書き・横書きの自動判定: PDF の設定やスキャン画像の行の向きから、ページの出力順を決めます。
- 解答用紙の保護: 原稿用紙のマス目や罫線のあるページは、横長でも分割しません。
- 白紙の削除: `--drop-blank` で、ほぼ白紙のページと見開きの白紙の片面を取り除きます。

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

macOS (arm64)・macOS (Intel)・Linux (x86_64 / arm64)・Windows (x86_64) 向けのビルド済みアーカイブは [GitHub Releases](https://github.com/armaniacs/pdfukei/releases/latest) からダウンロードできます（Linux / Intel Mac の CLI 配布は次回リリース以降）。ソースからのビルドは [CONTRIBUTING](https://github.com/armaniacs/pdfukei/blob/main/CONTRIBUTING.md) を参照してください。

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
| `--left-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を左半分のみ残す（例: `2,5`） |
| `--right-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を右半分のみ残す（例: `2,5`） |
| `--drop-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を出力から強制削除（例: `1,10`） |
| `--no-split` | `false` | 見開きの自動分割を行わず単ページ維持（単ページスキャンの OCR 用） |
| `--ocr` | `false` | オンデバイス日本語 OCR（PP-OCRv6）を各出力ページに実行（`--dry-run --format json` で抽出結果を確認可） |
| `--ocr-model <VARIANT>` | `medium` | OCR モデル（`medium`: 約139MB・既定の高精度 / `small`: 約31MB・軽量） |
| `--ocr-model-dir <DIR>` | (なし) | PP-OCRv6 の ONNX モデル入りディレクトリを明示指定（未指定時は同梱→OS標準キャッシュの順に探索） |
| `--ocr-min-score <FLOAT>` | `0.5` | OCR テキスト行を採用する信頼度のしきい値（範囲 `0.0..=1.0`、未満は除外） |
| `--force-ocr` | `false` | 既存テキスト層を除去して OCR 透明テキストに置き換える（未指定時は既存テキスト層を保持） |
| `--suggest-metadata` | `false` | AIメタデータ提案（ファイル名案・カテゴリ・要約）を出力し、実出力 PDF の XMP（`dc:subject` / `dc:description` / `pdf:Keywords`）と `/Info`（`/Keywords` / `/Subject`）にも埋め込む（`--dry-run --format json` の `metadata` オブジェクトでも確認可） |
| `--apply-rename` | `false` | 出力ファイル名を提案ファイル名に変更する（入力は変更しない。要 `--suggest-metadata`） |
| `--ai-provider <PROVIDER>` | `auto` | メタデータ生成元（`auto`: Apple Intelligence（対応環境）→ヒューリスティック / `apple` / `heuristic`）。外部通信なし |
| `--no-ai-heuristic` | `false` | AI プロバイダ（`apple` / `openai-compat`）の出力に対するヒューリスティック補正（漢数字和暦→算用数字変換・表紙年度の補完など）を無効にする |
| `--ai-base-url <URL>` | (なし) | OpenAI互換エンドポイントのベースURL（`--ai-provider openai-compat` 専用。環境変数 `PDFUKEI_AI_BASE_URL` も可。`http(s)://` のみ） |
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
```

## 対応環境・GitHub Releases 配布物

`pdfukei` は外部 PDF ライブラリ（`libpdfium` 等）に依存しないピュア Rust 構成です。GitHub Actions による検証対象とリリース配布物は以下の通りです。

| OS / アーキテクチャ | GitHub Releases 配布物 (`v*` タグ) | GitHub Actions CI | 動作条件・補足 |
| --- | --- | --- | --- |
| macOS (Apple Silicon / arm64) | `pdfukei-cli-macos-arm64.tar.gz`<br>`pdfukei-gui-macos-arm64.app.zip` | CLI + GUI | macOS 11 以降（標準 WKWebView）。未署名のため初回起動時は Gatekeeper の許可が必要です。 |
| macOS (Intel / x86_64) | `pdfukei-cli-macos-x86_64.tar.gz` | CLI のみ（次回リリース以降） | GUI はソースビルドに対応しています。 |
| Windows (x86_64) | `pdfukei-cli-windows-x86_64.zip`<br>`pdfukei-gui-windows-x86_64.zip` | CLI + GUI | Windows 10 / 11 (64-bit) + WebView2 Runtime（Windows 11 は標準搭載）。未署名のため初回は SmartScreen の確認が出る場合があります。 |
| Linux (x86_64 / aarch64) | `pdfukei-cli-linux-x86_64.tar.gz`<br>`pdfukei-cli-linux-aarch64.tar.gz`（いずれも次回リリース以降、glibc 2.35 以降） | CLI のみ | CLI はピュア Rust で単体動作。GUI をソースビルドする場合は WebKitGTK (`webkit2gtk-4.1` / `gtk3`) の開発パッケージが必要です。 |

### OS ごとの機能差

- PDF 自動判定・無劣化分割・プレビュー・PDF `/Producer` バージョン記録: macOS / Windows / Linux すべてで共通して動作します。
- 出力ファイルのフォルダ表示: macOS は Finder (`open -R`)、Windows はエクスプローラー (`explorer /select,`) に対応しています（Linux GUI は未対応）。
- OS 拡張メタデータの自動引き継ぎ: macOS のみ `kMDItemWhereFroms`（「入手先」）・Finder タグ・コメントを出力ファイルへ引き継ぎます（Windows / Linux ではスキップ）。

## デスクトップ GUI アプリ (macOS / Windows)

ドラッグ＆ドロップで複数の PDF を処理でき、分割位置と判定をページごとに確認して直せます。使い方は[利用ガイド](https://armaniacs.github.io/pdfukei/guide.html)を参照してください。

### OCR・AI 支援（GUI・ベータ）

OCR・AI機能はベータ版です。認識結果や提案内容を必ずご確認のうえご利用ください。

- 「透明テキストOCRを埋め込む」で日本語の検索可能テキストを埋め込みます（PP-OCRv6 `small` を同梱し初回からオフライン動作。`medium` は初回実行時に検証付きで取得）。
- 「AIでファイル名・分類・要約を提案」で内容に応じた提案カードを表示し、承認／却下をファイルごとに選べます。実出力時にはカテゴリと要約を出力 PDF の XMP（`dc:subject` / `dc:description` / `pdf:Keywords`）と `/Info`（`/Keywords` / `/Subject`）にも埋め込みます。承認・提案に従う出力名変更は「提案ファイル名で出力する」で有効化（元PDF不変）。
- AIプロバイダ「自動」は対応Macでオンデバイス推論、それ以外は内蔵ルール（通信なし）。「OpenAI互換」選択時は通信中バッジと7日間保存のマスク済み通信ログ（「通信ログを開く」）で可視化します。APIキーは画面のメモリ専用欄か環境変数名で指定し、保存されません。

## 要望・不具合

アプリの「要望・不具合を送る」ボタンから、版・OS・設定・直近の判定・直近のエラー（最大 5 件）を自動添付した GitHub issue
の下書きを開けます。本文は送信前に確認・編集でき、ファイル名やパス・ユーザー名は自動で伏せます。「GitHubを開く」を押すまでブラウザは開かず、アプリ自身はネットワーク通信をしません。本文が長すぎる場合やブラウザを開けない場合は、本文をクリップボードにコピーして issue 画面への貼り付け案内を表示します。

手動で送る場合は [GitHub issue](https://github.com/armaniacs/pdfukei/issues) で受け付けています。版、OS、指定したオプション、起きたことを添えてください。issue は公開されるので、ファイル名などの公開したくない情報は書かないでください。

## ライセンス

[Apache License 2.0](https://github.com/armaniacs/pdfukei/blob/main/LICENSE) © 2026 Yasuhiro ARAKI
