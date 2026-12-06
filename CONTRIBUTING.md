# Contributing to pdfukei

`pdfukei` へのバグ報告、機能提案、Pull Request などの貢献を歓迎します。

## 開発環境

Rust 1.85 以降が必要です。OS 別の動作条件は [README.md](README.md) の対応環境表を参照してください。

## ローカル検証

PR 前に `make ci` が通ることを確認してください。

## Pull Request の方針

1. `main` ブランチからトピックブランチを作成してください。
2. コミットメッセージは Conventional Commits 形式を推奨します。
3. 新機能やバグ修正には可能な限りテストを追加してください（不変条件のガード: `tests/architecture_guard.rs`、`tests/cli_help_parity.rs`）。

## ライセンス

本リポジトリへのコントリビューションは [Apache-2.0](LICENSE) の下で提供されるものとします。
