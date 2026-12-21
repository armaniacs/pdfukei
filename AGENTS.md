# AGENTS.md

`pdfukei` — 見開き混在スキャン PDF を無劣化で左右単ページに分割する Rust CLI + Tauri GUI。

## 検証

変更後は必ず `make ci` を通すこと（fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査 / 全 Rust ユニット・統合・ガード・CLI E2E・GUI バックエンドテストを重複ゼロで実行。`cargo-nextest` 導入済み環境では自動利用し、未導入時は `cargo test` にフォールバック）。リリース前や `.app` バンドル構成変更時は `make e2e-app`（互換エイリアス `make e2e-gui`）も実行する。

## 不変条件（テストコードが正本）

- 無劣化クロップ分割のみ（再圧縮禁止）→ `tests/guards/architecture_guard.rs`
- `/Rotate` 0/90/180/270 の表示分割と `--rtl` 順序 → `src/geometry.rs` のテスト＋結合テスト
- ピュア Rust（外部 PDF ライブラリ禁止）・ゼロビルド GUI・CLI/GUI ロジック共有 → `tests/guards/architecture_guard.rs`
- CLI 変更時は README オプション表を同期 → `tests/guards/cli_help_parity.rs`

## 開発プロセス

- **長時間ジョブの進捗報告**: バックグラウンド処理や時間のかかる処理（学習、評価、ビルド、大規模なテスト、データ生成など）は、10 分ごとに進捗を報告する。報告には、ジョブ開始時刻、報告時刻、完了予定時刻（推定）を必ず含める。

## コミット

- Conventional Commits。ユーザー向け変更は `README.md`・`CHANGELOG.md` も更新。ライセンス: Apache-2.0。
