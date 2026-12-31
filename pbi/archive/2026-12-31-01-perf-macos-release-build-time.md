# PBI: macOS リリースビルド時間およびローカル二重ビルドの最適化

## ユーザーストーリー
メンテナおよびリリース担当者として、macOS/Windows リリースビルドとローカル `make release` / `make install` を重複コンパイルや無効なキャッシュなしで並列実行できるようにしたい。なぜなら、`v0.10.6` の推論性能・バイナリサイズを維持したまま、リリース待ち時間（`40m50s`）と CI キャッシュ枠消費を大幅に削減できるから。

## ビジネス価値
- macOS リリース CI の wall 時間を `40m50s` から約 16〜18 分へ短縮（`-55〜60%` 推算）。
- Windows リリース CI の wall 時間を `19m30s` から約 11〜12 分へ短縮（`-38〜43%` 推算）。
- ローカル `make release` / `make install` のクリーンビルド時間を `683.2s` から `433.2s` へ短縮（`-36.6%`、実測済み）。
- タグ push で 100% ミスし再利用不能な約 3.2 GiB のキャッシュ保存を止め、`main` CI のキャッシュ枠（10 GiB）とジョブ終了時間を節約する。
- `[profile.release]`（`lto = "thin"`, `codegen-units = 1`）を維持するため、`v0.10.6` の OCR 速度・`-20%` バイナリサイズ・`preserve_order = false` を一切劣化させない。

## BDD受け入れシナリオ

```gherkin
Scenario: リリースワークフローが macOS 2 ジョブ並列・統一ビルド・タグキャッシュ無しで構成される
  Given .github/workflows/release.yml が読み込まれている
  When リリースビルドジョブ構成を検査する
  Then build-macos-arm64 と build-macos-x86_64 が独立ジョブとして定義されている
  And build-macos-arm64 は -p pdfukei -p pdfukei-gui を 1 回でビルドし build-macos-app.sh --skip-build を呼ぶ
  And build-macos-x86_64 は x86_64-apple-darwin 向けに pdfukei CLI をクロスコンパイルする
  And build-windows は -p pdfukei -p pdfukei-gui を 1 回でビルドする
  And publish-release は build-macos-arm64, build-macos-x86_64, build-windows, build-linux に依存する
  And release.yml 全体に Swatinem/rust-cache が含まれない

Scenario: ローカル統一ビルド後に build-macos-app.sh --skip-build で再ビルドなく .app を生成できる
  Given pdfukei と pdfukei-gui の release ビルドが単一コマンドで完了している
  When ./scripts/build-macos-app.sh --skip-build を実行する
  Then cargo build を再実行せずに dist/pdfukei.app を組み立ててモデルをステージングする
  And make build および make release は --workspace で単一 Cargo 呼び出しを行う
  And make install は release 実行後に ./scripts/build-macos-app.sh --skip-build を呼ぶ

Scenario: build-macos-app.sh が不正引数およびビルド済みバイナリ不在を即座に拒否する
  Given リリースバイナリが存在しない空の CARGO_TARGET_DIR が指定されている
  When ./scripts/build-macos-app.sh --skip-build を実行する
  Then cargo build を実行せずに終了コード 1 とエラーメッセージで終了する
  When ./scripts/build-macos-app.sh --bogus を実行する
  Then 終了コード 2 と unknown argument メッセージおよび usage を出力して終了する
```

## 受け入れ基準
- [x] `.github/workflows/release.yml` から旧単一ジョブ `build-macos` が置換され、`build-macos-arm64` と `build-macos-x86_64` の 2 並列ジョブになっている。
- [x] `build-macos-arm64` と `build-windows` が `cargo build --release -p pdfukei -p pdfukei-gui` の単一呼び出しになっている。
- [x] `release.yml` の全ジョブから `Swatinem/rust-cache@v2` が削除されている（`ci.yml` は変更しない）。
- [x] `publish-release` の `needs` が `[build-macos-arm64, build-macos-x86_64, build-windows, build-linux]` で、生成アセット 8 点の契約が変わらない。
- [x] `scripts/build-macos-app.sh` が `--skip-build`・`-h`/`--help`（exit 0）・未知引数（exit 2）・不在バイナリ（exit 1）を正しく扱う。
- [x] `scripts/build-macos-app.sh` を引数なしで呼んだ場合（`scripts/e2e-gui.sh` / `make app`）は従来どおりビルド込みで動作する。
- [x] `Makefile` の `build` / `release` / `install` が二重ビルドを発生させず、`build-cli` / `build-gui` / `release-cli` / `release-gui` / `install-cli` / `install-app` の単独互換を維持する。
- [x] `Cargo.toml` の `[profile.release]`（`lto = "thin"`, `codegen-units = 1`）と `tests/guards/architecture_guard.rs` は変更しない。
- [x] `make ci`、`make release && ./scripts/build-macos-app.sh --skip-build`、`make e2e-app` がすべて通過する。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `RUSTC_WRAPPER="" make release && ./scripts/build-macos-app.sh --skip-build` による実機統一ビルド＋`.app` 組み立て確認。
- `RUSTC_WRAPPER="" make e2e-app` による引数なし `build-macos-app.sh` 後方互換および `.app` バンドル整合性検証。

### 統合テスト
- `scripts/tests/test_render_package_manifests.py`: `release.yml` のジョブ構成・統一ビルドコマンド・`--skip-build` 配線・`publish-release` の `needs`・`Swatinem/rust-cache` 不在を検証。
- `scripts/tests/test_scripts_helpers.py`: `Makefile` の `--workspace` / `--skip-build` 配線を検証。

### 単体テスト
- `scripts/tests/test_scripts_helpers.py`: `build-macos-app.sh` の `-h` / `--help`、未知引数（exit 2）、`--skip-build` でのバイナリ不在エラー（exit 1、ビルド未実行）を検証。

## 実装アプローチ
- **Outside-In**: まず `test_render_package_manifests.py` と `test_scripts_helpers.py` を更新して RED を確認する。
- **Red-Green-Refactor**: `scripts/build-macos-app.sh` → `.github/workflows/release.yml` → `Makefile` の順に最小実装して GREEN にする。
- **検証**: `make ci`・YAML 構文チェック・`make release && ./scripts/build-macos-app.sh --skip-build`・`make e2e-app` を実行する。

## 見積もり
3 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`v0.10.6` / `aa8a55e` ベースで単独完結）。
- テスタビリティ: `build-macos-app.sh --skip-build` の異常系は空の `CARGO_TARGET_DIR` と `RUSTC_WRAPPER=""` を指定することで Cargo ビルドを起こさず高速・オフラインに検証できる。
- 非機能要件: `serde_json` `preserve_order = false` 維持、全 8 リリースアセット名・`SHA256SUMS.txt`・Attestation 不変。

## 実装者向け注記

### 現状コードの確認
着手前に以下を確認済み（2026-12-31、既実装なし・新規改善タスク）:
- `grep -rn "build-macos\|release\.yml\|rust-cache\|build-macos-app" tests/ scripts/`
  - 参照元は `scripts/e2e-gui.sh:18`、`scripts/tests/test_render_package_manifests.py:23,222,229`、`scripts/tests/test_scripts_helpers.py:168`。
- `cargo tree -p pdfukei -p pdfukei-gui` と `cargo tree -p pdfukei-gui` の feature 差分は 0 クレート。
- `scripts/build-macos-app.sh` は現在引数解析を持たず、`release.yml` は `build-macos` 単一ジョブで 3 ターゲット直列かつ全 5 ジョブに `Swatinem/rust-cache@v2` を持つ。
- `Makefile` の `build` / `release` は `-p pdfukei` と `-p pdfukei-gui` を別コマンドで直列実行している。

### 実装手順
1. `scripts/tests/test_render_package_manifests.py` と `scripts/tests/test_scripts_helpers.py` に受け入れテストを追加し、`python3 -m unittest` で RED を確認する。
2. `scripts/build-macos-app.sh` に `--skip-build` / `-h` / `--help` / 未知引数エラー処理を追加する。
3. `.github/workflows/release.yml` を macOS 2 ジョブ並列・統一ビルド・`Swatinem/rust-cache` 撤去へ更新する。
4. `Makefile` の `build` / `release` / `install` を統一ビルドと `--skip-build` へ切り替える。
5. `python3 -m unittest` で GREEN を確認し、YAML / shell 構文チェック・`make ci`・`make release && ./scripts/build-macos-app.sh --skip-build`・`make e2e-app` を通す。

### 落とし穴
- `scripts/tests/test_scripts_helpers.py` の `test_both_shell_scripts_source_shared_helper` が `source "$ROOT_DIR/scripts/_cargo-version.sh"` と `cargo_package_version "$ROOT_DIR/Cargo.toml"` の完全一致文字列を検査しているため、この 2 行の書式を変更しない。
- `scripts/tests/test_render_package_manifests.py` の `_extract_job_block` は 2 スペースインデントのジョブ名にマッチするため、`build-macos-arm64:` と `build-macos-x86_64:` のインデントを既存ジョブに厳密に揃える。
- `build-windows` の統合時、分離コマンド（`cargo build --release -p pdfukei` / `cargo build --release -p pdfukei-gui`）が残らないようにする。
- `.github/workflows/ci.yml` の `Swatinem/rust-cache@v2` はブランチ間キャッシュが有効なため削除しない。

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci`（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）がパスする
- [x] `RUSTC_WRAPPER="" make release && ./scripts/build-macos-app.sh --skip-build` と `RUSTC_WRAPPER="" make e2e-app` がパスする
- [x] 設計書・実装計画・PBI が CP932 文字種規約に適合している
- [ ] 次回リリース（`v0.10.7` 等）の実 CI 所要時間で改善効果を追跡確認できる状態になっている
