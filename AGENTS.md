# AGENTS.md

`pdfukei` — 見開き混在スキャン PDF を無劣化で左右単ページに分割する Rust CLI + Tauri GUI。

## 検証

変更後は必ず `make ci` を通すこと（fmt / clippy `-D warnings` / test / e2e を含む）。

## 不変条件（テストコードが正本）

- 無劣化クロップ分割のみ（再圧縮禁止）→ `tests/architecture_guard.rs`
- `/Rotate` 0/90/180/270 の表示分割と `--rtl` 順序 → `src/geometry.rs` のテスト＋結合テスト
- ピュア Rust（外部 PDF ライブラリ禁止）・ゼロビルド GUI・CLI/GUI ロジック共有 → `tests/architecture_guard.rs`
- CLI 変更時は README オプション表を同期 → `tests/cli_help_parity.rs`

## コミット

- Conventional Commits。ユーザー向け変更は `README.md`・`CHANGELOG.md` も更新。ライセンス: Apache-2.0。
