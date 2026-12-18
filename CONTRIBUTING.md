# Contributing to pdfukei

`pdfukei` へのバグ報告、機能提案、Pull Request などの貢献を歓迎します。

## 開発環境

Rust 1.85 以降が必要です。OS 別の動作条件は [README.md](README.md) の対応環境表を参照してください。

## ビルドとインストール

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

### GUI の起動とビルド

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

### make の一覧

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

# 任意: 実機 Apple Intelligence を使う opt-in E2E（macOS 26+ で Apple Intelligence 有効時のみ）
make e2e-real-apple
```

## ローカル検証

PR 前に `make ci` が通ることを確認してください。

## Pull Request の方針

1. `main` ブランチからトピックブランチを作成してください。
2. コミットメッセージは Conventional Commits 形式を推奨します。
3. 新機能やバグ修正には可能な限りテストを追加してください（不変条件のガード: `tests/architecture_guard.rs`、`tests/cli_help_parity.rs`）。

## リリース

`v*` タグを push すると、GitHub Releases、Scoop、Homebrew Tap、crates.io へ公開します。Homebrew Tap の更新には Secrets の `HOMEBREW_TAP_TOKEN` が必要です。

crates.io の初回公開だけは手動です。

1. `cargo login` のあと `cargo publish --locked -p pdfukei` を実行する
2. crates.io の pdfukei の Settings、Trusted Publishing で、リポジトリ `armaniacs/pdfukei`、ワークフロー `release.yml` を登録する

### リリース前の OCR 性能記録

リリースごとに、前回リリースと今回リリースの release バイナリを同じ固定 PDF で計測し、結果を `docs/release-metrics/` に残します。手順と記録項目は [`docs/release-metrics/README.md`](docs/release-metrics/README.md) を参照してください。

```bash
python3 scripts/benchmark-ocr-release.py \
  --binary previous=/path/to/previous/pdfukei \
  --binary current=target/release/pdfukei \
  --out docs/release-metrics/vX.Y.Z.md \
  /path/to/fixed-samples/*.pdf
```

## ライセンス

本リポジトリへのコントリビューションは [Apache-2.0](LICENSE) の下で提供されるものとします。
