# AGENTS.md

AI コーディングエージェントおよび開発者が `pdfukei` を継続開発するためのガイドラインです。

## プロジェクト概要

`pdfukei` は、見開きページと単ページが混在するスキャン PDF を自動判別し、見開きページだけを無劣化で左右の単ページに分割する Rust ワークスペースです。

### ワークスペース構成

- **`.` (`pdfukei`)**: コアライブラリ & CLI バイナリ
  - `src/cli.rs` — `clap` (derive) 引数定義・バリデーション・デフォルト出力パス解決
  - `src/geometry.rs` — `PdfRect` / `Rotation`（`/Rotate` 0/90/180/270° 考慮の表示サイズ・アスペクト比・左右 `CropBox` 分割計算）
  - `src/detector.rs` — 2 段階見開き判定（Step 1: アスペクト比、Step 2: `hayro` + `rayon` 72dpi グレースケール並列レンダリングと中央縦帯 4% の列別標準偏差判定）
  - `src/splitter.rs` — `lopdf` による無劣化クロップ分割（親 `/Pages` 継承属性の解決、`CropBox` 書き換え、`/Pages` フラット再構築）
  - `src/preview.rs` — GUI 向け検査 API（`inspect_pdf_file`）と PNG プレビュー生成（`render_page_preview_png`）
  - `tests/integration_test.rs` — `lopdf` で動的生成した混在ダミー PDF に対する結合テスト
  - `tests/e2e_cli.rs` — 実バイナリ `pdfukei` を別プロセス実行する CLI E2E テスト
- **`gui/src-tauri` (`pdfukei-gui`)**: Tauri v2 デスクトップ GUI バックエンド（macOS / Windows）
  - `gui/dist/` — ゼロビルドの Vanilla HTML / CSS / ES Modules フロントエンド（`index.html`, `styles.css`, `app.js`）
  - `gui/src-tauri/icons/` — アプリケーションアイコン（`scripts/generate-icon.py` で生成）
- **`scripts/`**:
  - `scripts/generate-icon.py` — 標準ライブラリのみで `icon.png`, `icon.icns`, `icon.ico` を生成
  - `scripts/build-macos-app.sh` — `dist/pdfukei.app` バンドルを組み立て
  - `scripts/e2e-gui.sh` — GUI バックエンドテスト＋`.app` バンドル整合性の E2E 検証
- **`Makefile`**: `build` / `release` / `check` / `test` / `e2e` / `ci` / `install`（`~/.local/bin` & `/Applications`）のタスク定義

## 設計上の不変条件（Invariants）

1. **完全無劣化クロップ分割**: 元ページの画像ストリームを再圧縮・再エンコードしてはならない。元ページ辞書を複製し、`CropBox`（未設定時は `MediaBox` をフォールバック）のみを書き換えて共有参照を維持すること。
2. **`/Rotate` 座標系の正確性**: 0° / 90° / 180° / 270°（負数・360° 超の正規化を含む）すべてで、表示サイズ・アスペクト比・視覚上の左右ページ分割と `--rtl` 出力順が一致すること。
3. **ピュア Rust 完結**: PDF レンダリングには `hayro` を使い、`libpdfium` などの外部システムライブラリに依存しないこと。
4. **ゼロビルド GUI フロントエンド**: `gui/dist/` はバンドラや `node_modules` を必要としない素の HTML/CSS/ES Modules として維持し、`cargo build -p pdfukei-gui` 単体でビルド可能に保つこと。
5. **CLI / GUI のロジック共有**: 判定・分割・プレビューのコアロジックはすべてルートクレート `pdfukei` に集約し、`pdfukei-gui` は薄い IPC ラッパーに留めること。

## 必須の検証コマンド

変更後は必ず以下をすべてパスさせること：

```bash
# フォーマット確認
cargo fmt --all -- --check

# Clippy（警告ゼロ）
cargo clippy --workspace --all-targets -- -D warnings

# ユニットテスト・結合テスト
cargo test --workspace

# フロントエンド JS・シェルスクリプト構文確認
node --check gui/dist/app.js
bash -n scripts/build-macos-app.sh
```

## コミット・ドキュメント規約

- コミットメッセージは Conventional Commits 形式（`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`）を使用する。
- ユーザー向け機能や CLI オプションを変更した場合は `README.md` と `CHANGELOG.md` をあわせて更新する。
- ライセンスは **Apache-2.0** とする。
