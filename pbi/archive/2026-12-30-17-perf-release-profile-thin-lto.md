# PBI: `[profile.release]` に thin LTO と `codegen-units = 1` を設定する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: なし

## ユーザーストーリー
CLI / GUI で `pdfukei` を配布・利用する利用者として、より軽量かつ高速なリリースバイナリを使いたい、なぜならダウンロード・起動サイズを約 20% 削減しつつ OCR・PDF 分割・超解像の推論・処理時間を追加のランタイム複雑性なしに短縮できるから

## ビジネス価値
- Stage 1 実測（`v0.10.5` ソース・同一環境）で、CLI バイナリ `53.4 → 42.5 MiB`（-20.5%）、GUI バイナリ `67.4 → 53.2 MiB`（-21.0%）、OCR 1p `1.887 → 1.726s`（-8.5%）、OCR 16p `9.128 → 8.486s`（-7.0%）、split 1p `0.0143 → 0.0122s`（-14.7%）、SR 1p `3.559 → 3.408s`（-4.2%）を達成。
- 測定方法: `tests/guards/architecture_guard.rs` の設定ガード、`make ci`、3-OS CI、PBI 20 での最終リリースバイナリ実測比較。

## BDD受け入れシナリオ

```gherkin
Scenario: リリースビルドプロファイルに thin LTO と codegen-units = 1 が固定される
  Given Cargo.toml に [profile.release] セクションが定義されている
  When architecture_guard のリリースプロファイル検査を実行する
  Then lto = "thin" および codegen-units = 1 が設定されていることが検証される
  And Cargo.lock の依存関係不変条件（tract-onnx 0.23.11 単一・preserve_order 無効）は変化しない

Scenario: ビルドプロファイル変更後もパッケージ公開検証と全テストが通る
  Given [profile.release] に lto = "thin" と codegen-units = 1 が設定されている
  When make ci および cargo publish -p pdfukei --dry-run --locked を実行する
  Then 全ユニット・統合・ガード・CLI E2E テストがエラーなく通過する
  And publish dry-run がエラーなく完了する
```

## 受け入れ基準
- [x] `Cargo.toml` の `[profile.dev]` 直後に `[profile.release]`（`lto = "thin"`, `codegen-units = 1`）と簡潔なコメントが追加されている
- [x] `tests/guards/architecture_guard.rs` に `release_profile_keeps_thin_lto_and_single_codegen_unit` ガードテストが追加され、設定削除時に失敗することを確認済み
- [x] `cargo tree -i tract-onnx` が `0.23.11` 単一、`cargo tree -e features -i serde_json` に `preserve_order` が含まれない
- [x] `cargo publish -p pdfukei --dry-run --locked` が成功する
- [x] `CHANGELOG.md` の `[Unreleased]` -> `### Changed` が更新されている
- [x] `make ci` が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- PBI 20 にてリリースバイナリをビルドして `v0.10.4` / `v0.10.5` / `v0.10.6` を同一条件比較する（本 PR では CI の 3-OS release/test ビルド時間への影響も観測する）

### 統合テスト
- `tests/guards/architecture_guard.rs`: `release_profile_keeps_thin_lto_and_single_codegen_unit`（`Cargo.toml` をパースして `[profile.release]` の `lto` / `codegen-units` を検証）
- `cargo publish -p pdfukei --dry-run --locked`

### 単体テスト
- 既存全テストが `make ci` で退行なくパスすることを確認する

## 実装アプローチ
- **Outside-In**: まず `tests/guards/architecture_guard.rs` にガードを追加して RED を確認し、`Cargo.toml` を編集して GREEN にする
- **Red-Green-Refactor**: テスト失敗（RED）→ `[profile.release]` 追加（GREEN）→ 差分確認
- **リファクタリング**: 変更最小化のため他プロファイル設定（`[profile.dev]` 等）は変更しない

## 見積もり
1 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`17 → 18 → 19 → 20` の先頭）
- テスタビリティ: `architecture_guard.rs` で TOML 構造を検証するため高速に回帰検出可能
- 非機能要件: ビルド wall 時間はローカル M1 で CLI `214.31 → 319.15s`（+49%）・GUI `236.34 → 364.09s`（+54%）増えるが、user CPU 時間は減少（`1451.9 → 1186.0s`）。`lto = "thin"` 単体（`cgu = 16`）は改善ゼロ＋サイズ増のため不採用。`lto = "fat"` は規則に従い計測スキップ。

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -n "profile\." Cargo.toml
```
確認結果:
- `Cargo.toml` 63 行に `[profile.dev]` および `[profile.dev.package.*]` が定義されているが、`[profile.release]` は**未定義**（Cargo 既定 `lto = false`, `codegen-units = 16`）。

### 実装手順
1. `tests/guards/architecture_guard.rs` に `release_profile_keeps_thin_lto_and_single_codegen_unit` を追加し、`RUSTC_WRAPPER="" cargo test -p pdfukei --test guards release_profile_keeps_thin_lto` で RED を確認する
2. `Cargo.toml` の `[profile.dev]` ブロック直後に `[profile.release]`（`lto = "thin"`, `codegen-units = 1`）を追加する
3. `CHANGELOG.md` の `## [Unreleased]` に変更点を追記する
4. `RUSTC_WRAPPER="" make ci`、`cargo tree -i tract-onnx`、`cargo tree -e features -i serde_json`、`cargo publish -p pdfukei --dry-run --locked` を確認する
5. 本 PBI を `DONE` として `pbi/archive/` へ移動し、台帳を更新する

### 落とし穴
- `[profile.release]` はワークスペースルート（`Cargo.toml`）に配置すること（サブクレート側には書かない）
- `lto = "thin"` のみで `codegen-units = 1` を落とすと効果が出ないため、ガードテストで両方を検証する
- `strip = true` など未計測の設定は混ぜない

## Definition of Done
- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] `make ci`・依存不変条件・`cargo publish --dry-run --locked` が全件パスする
- [x] `CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
