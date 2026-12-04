# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Windows 版アプリ用アイコン生成 (`gui/src-tauri/icons/icon.ico`)
- Windows GUI での出力 PDF エクスプローラー表示対応 (`explorer /select,`)
- GitHub Actions CI (`check-workspace-windows`) および Release (`build-windows`) の Windows 自動ビルド対応

## [0.9.0] - 2026-12-04

### Added
- PDF 全体の縦書き（右開き）/ 横書き（左開き）自動検出（`/ViewerPreferences`・縦書き CMap フォント・スキャン画像プロジェクション異方性解析）および CLI `--direction <auto|ltr|rtl>`
- 日本の試験問題・解答用紙（原稿用紙マス目グリッド・中央横断罫線・狭い隙間）を単ページとして自動維持する高度判定ロジック
- 特定ページの「分割する / 分割しない」手動オーバーライド機能（GUI プレビュー上の切替コントロールおよび CLI `--keep-pages` / `--split-pages` / `--drop-pages`）
- ほぼ白紙のページおよび見開きのほぼ白紙な片面（表紙＋白紙裏表紙など）の自動検出・自動削除機能（GUI「ほぼ白紙のページ・片面を自動削除」・プレビュー斜線削除マスク・左のみ/右のみ/削除切替、CLI `--drop-blank`）
- 分割後 PDF への `pdfukei <version>` メタデータ記録（PDF `/Info` `/Producer` に既存値を保持して追記）および macOS 拡張属性（`kMDItemWhereFroms`「入手先」・Finder タグ・Finder コメント）の自動引き継ぎ
- GUI ヘッダー（タイトル横）へのバージョン番号表示（`get_app_version` コマンド経由で `CARGO_PKG_VERSION` を自動反映）
- 日英バイリンガル対応の GitHub Pages サイト（`docs/index.html`・`docs/guide.html`、合成サンプル PDF から撮影した GUI スナップショット 5 シーン付きの完全利用ガイド）
- `Makefile`（`build`/`release` 分離、`check`、`test`、`e2e`、`ci`、`~/.local/bin` への `install-cli`、`/Applications` への `install-app`、`uninstall`）
- CLI 実バイナリ E2E テスト (`tests/e2e_cli.rs`)、GUI バックエンドテスト、macOS `.app` バンドル E2E 検証スクリプト (`scripts/e2e-gui.sh`)

### Changed
- macOS GUI (`gui/dist/`) を製本・印刷所の校正台テーマに刷新（ネストカード廃止、厳格な 3 段階タイポグラフィ、印刷トンボ付き分割ガイド、セグメントラジオ絞り込み）

### Fixed
- GUI プレビューステージで `hidden` 属性が CSS の `display: flex` に上書きされ、待機画面・ローディング・プレビュー画像が同時に並んでいた表示不具合を修正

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
