# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-04

### Added
- **CLI (`pdfukei`)**:
  - 2 段階の見開き自動判定（アスペクト比判定 + ピュア Rust PDF レンダラ `hayro` と `rayon` による 72dpi グレースケール中央ノド検出）
  - `lopdf` による無劣化 `CropBox` クロップ分割（`/Rotate` 0/90/180/270°、親 `/Pages` 継承属性、`--rtl` 右開き、`--overlap` ノド重なり対応）
  - 全 CLI オプション（`-o/--output`, `--rtl`, `--ratio`, `--overlap`, `--no-visual`, `--gutter-threshold`, `-q/--quiet`）
  - 混在ダミー PDF を動的生成するユニットテスト・結合テスト一式
- **macOS GUI (`pdfukei-gui`)**:
  - Tauri v2 + ゼロビルド Vanilla HTML/CSS/ES Modules デスクトップアプリ
  - 複数 PDF ドラッグ＆ドロップ一括処理、オプション設定 UI、分割ライン＆重なり帯ビジュアルプレビュー、ページ別判定ログ、リアルタイム進捗、Finder 表示
  - アプリアイコン生成スクリプト (`scripts/generate-icon.py`) および macOS `.app` バンドル作成スクリプト (`scripts/build-macos-app.sh`)
- **開発基盤**:
  - Apache-2.0 ライセンス、`AGENTS.md`、`CONTRIBUTING.md`、`docs/architecture.md`、GitHub Actions CI/Release ワークフロー
