# Contributing to pdfukei

`pdfukei` への貢献を歓迎します！バグ報告、機能提案、Pull Request のいずれも大歓迎です。

## 開発環境の準備

- **Rust**: 1.85 以降（Rust 2024 edition）
- **macOS GUI ビルド**: macOS 11 以降（Xcode Command Line Tools）
- **Windows GUI ビルド**: Windows 10 / 11 (x86_64 MSVC ツールチェーン + WebView2 Runtime)
- **Linux**: CLI はピュア Rust でそのままビルド可。GUI をソースビルドする場合は WebKitGTK (`webkit2gtk-4.1` / `gtk3`) 等のシステムパッケージが必要
- **Node.js**（任意）: `gui/dist/app.js` の構文チェックや Tauri CLI 実行用

PDF 処理コアに外部システムライブラリ（`libpdfium` 等）は不要です。

## ローカル検証手順

変更をコミット・PR 作成する前に、以下がすべて通ることを確認してください：

```bash
# フォーマット
cargo fmt --all

# Clippy（警告ゼロ）
cargo clippy --workspace --all-targets -- -D warnings

# テスト実行
cargo test --workspace

# フロントエンド JS・ビルドスクリプトの構文チェック
node --check gui/dist/app.js
bash -n scripts/build-macos-app.sh
```

## Pull Request の方針

1. `main` ブランチからトピックブランチを作成してください。
2. コミットメッセージは Conventional Commits 形式（`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`）を推奨します。
3. 新機能やバグ修正には可能な限りユニットテストまたは `tests/integration_test.rs` の結合テストを追加してください。
4. 設計方針や不変条件については [AGENTS.md](AGENTS.md) および [docs/architecture.md](docs/architecture.md) を参照してください。

## ライセンス

本リポジトリへのコントリビューションは [Apache-2.0](LICENSE) ライセンスの下で提供されるものとします。
