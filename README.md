# pdfukei

見開きページと単ページが混在するスキャンPDFを自動判別し、見開きページだけを無劣化で左右の単ページに分割する Rust 製 CLI & デスクトップ GUI（macOS / Windows）ツールです。

- Web サイト・GUI 利用ガイド (GitHub Pages): https://armaniacs.github.io/pdfukei/

名前は日本神話の「誓約（うけい）」に由来します。1つのページを受け取り、見開きか単ページかを見極めて分割し、新たな単ページ群を生み出します。

## 特徴

- 無劣化クロップ分割 (`lopdf`): 画像の再圧縮・再エンコードを一切行わず、元ページ辞書を複製して `CropBox`（未設定時は `MediaBox` にフォールバック）を書き換えることで画質劣化・ファイルサイズ増大を防ぎます。
- 2段階の見開き自動判定 (`hayro` + `rayon`)
  1. アスペクト比判定: `/Rotate`（0 / 90 / 180 / 270度）を考慮した表示アスペクト比（幅 ÷ 高さ）が `--ratio`（デフォルト `1.2`）未満なら単ページとして維持します。
  2. 中央ノド画像認識判定: ピュア Rust の PDF レンダラ `hayro` で 72dpi 相当のグレースケール画像を生成し、上下 10%（ヘッダ・ノンブル）を除外した中央縦帯（全幅の約 4%）の各列の輝度標準偏差を計算します。ノドの影や白い余白（最小標準偏差 `<= --gutter-threshold`）を検出した場合のみ分割し、中央をまたぐ横長図表や白紙ページは維持します。
- 外部システムライブラリ不要: ピュア Rust で完結しているため、`libpdfium` などの外部バイナリなしで単一バイナリとして動作します。
- 右開き（縦書き書籍・漫画）対応: `--rtl` オプションで右ページ → 左ページの順に出力できます。

## 対応環境・GitHub Releases 配布物

`pdfukei` は外部 PDF ライブラリ（`libpdfium` 等）に依存しないピュア Rust 構成です。GitHub Actions による検証対象とリリース配布物は以下の通りです。

| OS / アーキテクチャ | GitHub Releases 配布物 (`v*` タグ) | GitHub Actions CI | 動作条件・補足 |
| --- | --- | --- | --- |
| macOS (Apple Silicon / arm64) | `pdfukei-cli-macos-arm64.tar.gz`<br>`pdfukei-gui-macos-arm64.app.zip` | CLI + GUI | macOS 11 以降（標準 WKWebView）。Intel Mac はソースビルドに対応。未署名のため初回起動時は Gatekeeper の許可が必要です。 |
| Windows (x86_64) | `pdfukei-cli-windows-x86_64.zip`<br>`pdfukei-gui-windows-x86_64.zip` | CLI + GUI | Windows 10 / 11 (64-bit) + WebView2 Runtime（Windows 11 は標準搭載）。未署名のため初回は SmartScreen の確認が出る場合があります。 |
| Linux | （配布アーカイブなし・ソースビルドのみ） | CLI のみ | CLI はピュア Rust で単体動作。GUI をソースビルドする場合は WebKitGTK (`webkit2gtk-4.1` / `gtk3`) の開発パッケージが必要です。 |

### OS ごとの機能差

- PDF 自動判定・無劣化分割・プレビュー・PDF `/Producer` バージョン記録: macOS / Windows / Linux すべてで共通して動作します。
- 出力ファイルのフォルダ表示: macOS は Finder (`open -R`)、Windows はエクスプローラー (`explorer /select,`) に対応しています（Linux GUI は未対応）。
- OS 拡張メタデータの自動引き継ぎ: macOS のみ `kMDItemWhereFroms`（「入手先」）・Finder タグ・コメントを出力ファイルへ引き継ぎます（Windows / Linux ではスキップ）。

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

### crates.io (全 OS・Rust 1.85 以降)

```bash
# CLI を ~/.cargo/bin/pdfukei にインストール
cargo install pdfukei
```

なお、初回の crates.io 公開はオーナーによる手動 `cargo publish` と crates.io 側での Trusted Publishing 登録が必要です（2回目以降のリリースはタグ公開で自動化されます）。

### ビルド済みアーカイブ・ソースビルド

ソースからビルドする場合は Rust ツールチェーン（1.85 以降）が必要です。macOS (arm64) および Windows (x86_64) 向けのビルド済みアーカイブは [GitHub Releases](https://github.com/armaniacs/pdfukei/releases) からダウンロードできます。

```bash
# macOS / Linux: CLI を ~/.local/bin/pdfukei にインストール
make install-cli

# macOS: CLI (~/.local/bin/pdfukei) と macOS アプリ (/Applications/pdfukei.app) をまとめてインストール
make install

# インストール先を変更する場合
make install BIN_DIR="$HOME/.local/bin" APP_DIR="$HOME/Applications"

# 全 OS 共通: cargo install で CLI をインストール (~/.cargo/bin/pdfukei)
cargo install --path .
```

## 使い方

```bash
pdfukei [OPTIONS] <INPUT>
```

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `<INPUT>` | (必須) | 入力 PDF ファイルパス |
| `-o, --output <OUTPUT>` | `<入力名>_single.pdf` | 出力 PDF ファイルパス |
| `--direction <MODE>` | `auto` | ページ出力順（`auto`: 縦書き/横書きを自動検出、`rtl`: 右開き、`ltr`: 左開き） |
| `--rtl` | `false` | 右開きを強制指定（`--direction rtl` の短縮指定） |
| `--ratio <FLOAT>` | `1.2` | 見開き候補とみなすアスペクト比（表示幅 ÷ 表示高さ）のしきい値 |
| `--overlap <FLOAT>` | `0.0` | 中央ノドの重なり割合（例: `0.02` で全幅の 2% 分を左右両方に残す） |
| `--no-visual` | `false` | 画像認識をスキップし、アスペクト比のみで判定する |
| `--gutter-threshold <FLOAT>` | `18.0` | ノド判定の縦方向輝度標準偏差の上限値 |
| `--drop-blank` | `false` | ほぼ白紙のページおよび見開きのほぼ白紙な片面を自動削除する |
| `--keep-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を強制的に単ページ維持（例: `1,9`） |
| `--split-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を強制的に 2 分割（例: `2,5`） |
| `--drop-pages <PAGES>` | (なし) | カンマ区切り 1 始まりのページ番号を出力から強制削除（例: `1,10`） |
| `-q, --quiet` | `false` | ページごとの判定ログ出力を抑制する |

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

## デスクトップ GUI アプリ (Tauri: macOS / Windows)

`pdfukei-gui` として macOS および Windows 向けのデスクトップ GUI アプリを同梱しています。

### GUI の主な機能

- ドラッグ＆ドロップ & 複数 PDF 一括処理: 複数 PDF をドロップして順番に一括分割し、完了後はワンクリックで出力ファイルを Finder / エクスプローラーで表示
- 分割位置のビジュアルプレビュー: `hayro` でレンダリングしたページ画像上に、中央の分割ライン・`--overlap` 重なり帯・出力ページ順バッジ（`--rtl` 連動）をリアルタイムで表示
- オプション設定 UI: 右開き (`--rtl`)、画像認識 ON/OFF、`--ratio`、`--overlap`、`--gutter-threshold`、出力先フォルダを直感的に変更可能（前回の設定と出力先フォルダは自動保存・復元され、存在しない出力先は安全にリセット）
- ページ別判定ログ & リアルタイム進捗: 全ページの `SPLIT` / `KEEP` 判定理由と処理進捗を表示

### GUI の起動・ビルド

```bash
# 開発モードで直接起動 (macOS / Windows 共通)
cargo run -p pdfukei-gui

# Windows: リリースビルド (target/release/pdfukei-gui.exe)
cargo build --release -p pdfukei-gui

# macOS: .app バンドル (dist/pdfukei.app) を作成
./scripts/build-macos-app.sh
open dist/pdfukei.app

# Tauri CLI を使って各 OS のインストーラ等を生成する場合
npx @tauri-apps/cli build --config gui/src-tauri/tauri.conf.json
```

## 開発・テスト

`Makefile` からビルド・静的チェック・テスト・E2E・ローカルインストールを実行できます（`make help` で一覧表示）。

```bash
# デバッグビルド / リリースビルド
make build
make release

# フォーマット・Clippy・JS/シェルスクリプト構文チェック
make check

# ユニットテスト・結合テスト
make test

# E2E テスト（CLI 実バイナリ E2E + macOS .app バンドル E2E）
make e2e

# ローカル CI 一括実行 (check + test + e2e)
make ci
```

## ライセンス

[Apache License 2.0](LICENSE) © 2026 Yasuhiro ARAKI
