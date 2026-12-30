# PBI: ワークスペースの残り Rust 依存クレートを互換最新安定版へ更新する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: PBI 15（`pbi/2026-12-30-15-feat-upgrade-doc-restoration-0-4-1.md`）

## ユーザーストーリー
`pdfukei` の保守担当者・利用者として、`orono-tiny`・`doc-restoration` 以外の直接・推移的 Rust 依存クレートも互換最新安定版へ揃えたい、なぜなら 0.10.5 リリース前にバグ修正・セキュリティ修正・性能改善を取り込みつつ、禁止依存や破壊的変更の混入を防げるから

## ビジネス価値
- `thiserror`・`ureq`・`flate2` などの直接依存および推移的依存クレートを最新安定版に揃え、古いクレートに起因する既知不具合や警告の蓄積を防ぐ。
- プレリリース版や禁止 feature（`serde_json/preserve_order`、`ort` 系、`ureq` の不要混入）の非混入を機械的に検証してから 0.10.5 をリリースできる。
- 測定方法: `git diff Cargo.lock` の監査、`cargo tree`、`make ci`、`cargo publish -p pdfukei --dry-run --locked`、両実モデル E2E 通過。

## BDD受け入れシナリオ

```gherkin
Scenario: ワークスペースの依存クレートが互換最新安定版に更新され全検証が通る
  Given orono-tiny = "=0.2.9" と doc-restoration = "=0.4.1" が固定されている
  When cargo update で残りの直接・推移的依存クレートを互換最新安定版へ更新する
  Then make ci と両実モデル E2E（orono-tiny / doc-restoration）と dry-run publish がすべて成功する
  And 更新されたクレート一覧と件数が CHANGELOG.md の Unreleased に記録される

Scenario: 禁止依存・重複バージョン・プレリリース版の混入がない
  Given cargo update 後の Cargo.lock が存在する
  When 依存ツリーとガードテストを検証する
  Then orono-tiny は 0.2.9、doc-restoration は 0.4.1、tract-onnx は 0.23.11 単一バージョンを維持している
  And serde_json に preserve_order がなく、ort 系ネイティブ依存や orono-tiny/doc-restoration からの ureq 依存が存在しない
```

## 受け入れ基準
- [x] `cargo update` により `Cargo.lock` 内の互換最新安定版依存が更新されている（プレリリース版 `rustls 0.24.0-dev.*`・`tauri 3.0.0-alpha.*` へは上げない）
- [x] `orono-tiny` が `0.2.9`、`doc-restoration` が `0.4.1`、`tract-*` が `0.23.11` 単一バージョンを維持している
- [x] `serde_json` に `preserve_order` が有効化されていない
- [x] `ort` / `ort-sys` / `onnxruntime` / 外部 PDF C ライブラリ、および `orono-tiny` / `doc-restoration` の `ureq` 依存が混入していない
- [x] `CHANGELOG.md` の `## [Unreleased]` に主な更新クレート名・バージョンと更新件数が記載されている
- [x] `make ci`、`cargo package --list -p pdfukei --locked`、`cargo publish -p pdfukei --dry-run --locked`、および両実モデル E2E が全件パスする（`cargo package`/`publish --dry-run` はコミット直後のクリーンツリーおよび CI で検証）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 両実モデル E2E（`e2e_orono_tiny`・`e2e_super_res`）および `cargo publish -p pdfukei --dry-run --locked` を実行し、更新後の推移的依存（画像・crypto・HTTP・tract 系）と実推論・パッケージングの整合を確認する

### 統合テスト
- `tests/guards/architecture_guard.rs`（exact pin・lockfile 禁止依存・ネットワーク境界・無劣化）
- `tests/guards/model_manifest_parity.rs`、`tests/guards/load_analyze_parity.rs`、`tests/e2e/e2e_cli.rs`（golden JSON バイト一致）

### 単体テスト
- `make ci` に含まれる全ワークスペース（`pdfukei` + `pdfukei-gui`）ユニットテスト・clippy `-D warnings`・JS/Python/shell/JSON 検査

## 実装アプローチ
- **Outside-In**: `cargo update` で最新化した後に、`git diff Cargo.lock` 監査・`cargo tree` 不変条件確認・`make ci`・`cargo publish --dry-run --locked`・両実モデル E2E を順に実行し、最後に `CHANGELOG.md` を更新する
- **Red-Green-Refactor**: 失敗するテスト・clippy 警告があれば原因を切り分け、互換性破壊クレートが出た場合は勝手に回避せず再計画する

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 15（`Cargo.toml`・`Cargo.lock`・`CHANGELOG.md` を共有するため直列）
- テスタビリティ: すべて既存テストハーネス＋`cargo tree`＋`cargo package`/`publish --dry-run` で検証可能
- 非機能要件: `Cargo.toml` のバージョン指定は最新安定メジャー・マイナー系列（`anyhow 1`・`clap 4`・`image 0.25`・`lopdf 0.48`・`rustls 0.23`・`tauri 2` 等）を維持し、不要な破壊的ジャンプを行わない
- 0.10.6 への申し送り: 依存最新化後の追加リファクタリングや性能チューニングは 0.10.6 で行う

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -E '^(name|version) =' Cargo.lock | paste - - | head -n 40
```
確認結果:
- 2026-12-30 時点で crates.io の最新安定版は、`thiserror 2.0.27`（現行 `2.0.24`）・`ureq 3.6.1`（現行 `3.6.0`）・dev `flate2 1.2.0`（現行 `1.1.11`）等の互換更新がある。
- `Cargo.toml` / `gui/src-tauri/Cargo.toml` の全直接依存（`orono-tiny`・`doc-restoration` を除く）は既に最新安定メジャー・マイナー系列上にある（`rustls 0.24.0-dev.4` と `tauri 3.0.0-alpha.7` はプレリリースのため対象外）。

### 実装手順
1. PBI 15 完了後の最新 `main` から `chore/update-rust-workspace-deps` ブランチを切る
2. `cargo update` を実行して `Cargo.lock` を更新する
3. `git diff Cargo.lock` を集計し、更新されたクレート名・旧版→新版・総件数を記録する
4. 以下を検証する:
   - `orono-tiny` == `0.2.9`、`doc-restoration` == `0.4.1`、`tract-onnx` == `0.23.11` 単一
   - `cargo tree -e features -i serde_json` に `preserve_order` がないこと
   - 禁止クレート（`ort`/`ort-sys`/`onnxruntime`）がないこと
5. `CHANGELOG.md` の `## [Unreleased]` に更新内容を追記する（`v0.10.1` の書式に揃える）
6. `make ci`、`cargo package --list -p pdfukei --locked`、`cargo publish -p pdfukei --dry-run --locked`、および両実モデル E2E を実行する

### 落とし穴
- `cargo update` 後に clippy `-D warnings` が新警告を出した場合や、`Cargo.lock` で `tract-onnx` が 2 バージョンに分岐した場合・`serde_json/preserve_order` が有効化された場合は、無理に回避せず再計画する
- `cargo package --list` に `docs/`・`gui/`・`pbi/`・`scripts/`・`bucket/`・`.github/`・`.config/`・`tests/guards/` が含まれないことを確認する
- 0.10.5 のバージョン番号変更と golden FNV-1a 再計算は本 PBI ではなく、後続のリリース PR（`chore/release-0-10-5`）で実施する

## Definition of Done
- [x] 全BDDシナリオの検証（`git diff Cargo.lock` 監査・`cargo tree`・`make ci`・`cargo publish --dry-run --locked`・両実モデル E2E）がパスする
- [x] `CHANGELOG.md` の `[Unreleased]` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳にラウンド完了と 0.10.6 申し送りを記録済み
- [ ] PR 経由で CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
