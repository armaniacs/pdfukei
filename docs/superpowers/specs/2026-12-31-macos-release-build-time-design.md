# macOS リリースビルド時間およびローカル二重ビルド最適化 設計書

- 作成日: 2026-12-31
- 対象バージョン: `v0.10.7` 以降（ベース: `v0.10.6` / `aa8a55e`）
- 関連 PBI: `pbi/2026-12-31-01-perf-macos-release-build-time.md`
- 関連実装計画: `docs/superpowers/plans/2026-12-31-macos-release-build-time.md`

## 1. 背景と Phase 1 実測データ

`v0.10.6` リリース（GitHub Actions run `52869133808`）において、`Build macOS CLI & .app Bundle` が `40m50s` を要し、`v0.10.5`（`26m48s`）比で `+14m02s (+52%)` 増加した。`v0.10.4` / `v0.10.5` / `v0.10.6` の実リリースログ・`Cargo.toml`・`Makefile`・`cargo tree` を照合し、以下の 4 要因を特定した。

### 1.1 実リリースジョブ所要時間（GitHub Actions `macos-26-arm64`）

| ステップ | v0.10.4 (`default`) | v0.10.5 (`default`) | v0.10.6 (`thin` + `cgu=1`) | 増分 (`0.10.5→0.10.6`) |
|---|---:|---:|---:|---:|
| `Run Swatinem/rust-cache@v2` | `1s` (`No cache`) | `1s` (`No cache`) | `1s` (`No cache`) | 毎回ミス |
| 1. `Build CLI release binary` (arm64) | `8m02s` | `7m34s` | `14m30s` (末尾待機 `5m51s`) | `+6m56s` |
| 2. `Cross-compile Intel Mac CLI` (x86_64) | `8m22s` | `8m01s` | `12m03s` (末尾待機 `4m32s`) | `+4m02s` |
| 3. `Build macOS .app bundle` (arm64 GUI) | `9m07s` | `9m53s` | `12m38s` (末尾待機 `5m30s`) | `+2m45s` |
| ジョブ合計 | `26m49s` | `26m48s` | `40m50s` | `+14m02s (+52%)` |

### 1.2 4 つの根本原因

1. **arm64 CLI と arm64 GUI 間の 138 クレート完全二重コンパイル**（Windows は 147 クレート）
   - `-p pdfukei` と `-p pdfukei-gui` で 13 クレートの feature unification が異なる（`serde` `+rc`、`serde_json` `+alloc, +raw_value, +unbounded_depth` ※ `preserve_order` は無効のまま、`bitflags`、`memchr` 等）。
   - `pdfukei-gui` が `pdfukei` に依存するため、`-p pdfukei -p pdfukei-gui` と `-p pdfukei-gui` の feature 解決結果は完全一致（差分 0 クレート）。
   - 単独 2 段階実行により、`tract-*` 全 9 クレート・`orono-tiny`・`doc-restoration`・`hayro-*`・`image`・`ravif`・`lopdf`・`pdfukei` が丸ごと再コンパイルされていた。
   - ローカルの `Makefile`（`build` / `release` / `install`）でも同じ二重ビルドが発生していた。
2. **単一 `macos-latest` ジョブでの 3 ターゲット完全直列実行**
   - Linux が `x86_64` / `aarch64` の 2 ジョブ並列（`8m14s`）であるのに対し、macOS はターゲット共有ゼロの `x86_64-apple-darwin` クロスコンパイルまで同一ジョブで直列実行していた。
3. **`[profile.release]` の `codegen-units = 1` による単スレッド codegen / ThinLTO コスト**
   - `v0.10.6` ログ末尾待機合計は `15m53s`（`5m51s + 4m32s + 5m30s`）。ただし `tract-core` は `+66.6s` から並列実行されており、他クレート（`+520.1s`）の背後に隠れていた。
4. **タグ push 時の `Swatinem/rust-cache@v2` 100% ミスと無駄保存**
   - GitHub Actions のキャッシュスコープ制約により、`refs/tags/v0.10.6` は過去タグのキャッシュを参照できず、`v0.10.4`〜`v0.10.6` すべて `No cache found.` だった。
   - 次タグから読めない計約 3.2 GiB（`build-macos` 1,022 MiB、`build-windows` 888 MiB、`build-linux` 419+407 MiB、`publish-crates-io` 487 MiB）を毎回アップロードし、`main` CI キャッシュ枠（10 GiB）を圧迫していた。

> 補足（別件・本設計の対象外）: `v0.10.6` の `macos-26-arm64` ログで `src/ai/apple_bridge.swift:96:40` が `samplingMode:` ラベル不整合で `swiftc` 失敗し Apple Intelligence が stub 化されていた。ビルド時間最適化とは関心事が異なるため別タスクとして扱う。

## 2. Phase 3 ローカル実測結果（Apple M1 / 8 コア / 統一ビルド）

### 2.1 `baseline-cgu1`（現行維持） vs `cgu4`（検証案）

| 指標 | `baseline-cgu1` (`lto=thin, cgu=1`) | `cgu4` (`lto=thin, cgu=4`) | 差分 |
|---|---:|---:|---|
| 統一クリーンビルド wall | `433.2s`（旧 2 段階 `683.2s` 比 `-36.6%`） | `369.6s` | `-14.7%` |
| 総 CPU 時間（`user`） | `1865.2s` | `2274.4s` | `+21.9%`（3 vCPU CI で逆効果） |
| `pdfukei-gui` bin リンク | `205.9s` | `202.9s` | `-3.0s`（ほぼ不変） |
| `tract-core` 単体 | `188.3s` | `128.8s` | `-59.5s` |
| CLI / GUI バイナリサイズ | `42.6 MiB` (`44,710,768 B`) / `53.4 MiB` (`55,967,712 B`) | `53.0 MiB` (`55,570,768 B`) / `66.6 MiB` (`69,866,448 B`) | `+24.3% / +24.8%` 肥大 |
| `ocr-1p` 中央値（3 回） | `1.793s` | `1.817s` | `+1.3%` 悪化 |
| `ocr-16p` 中央値（3 回） | `7.854s` | `8.039s` | `+2.4%` 悪化 |
| `sr-1p` 中央値（3 回） | `3.565s` | `3.595s` | `+0.8%` 悪化 |

- 統一ビルド直後の `cargo build --release -p pdfukei-gui` は `1.14s`（再ビルド 0 クレート）。
- 統一ビルド CLI バイナリの `--dry-run --format json` 全キーが厳密に BTreeMap 昇順（`preserve_order = false` 維持）。
- 統一ビルド CLI サイズは単独ビルド比 `+0.04%`（`+19.5 KiB`）。

## 3. 採否判断

### 採用（本設計の対象）
1. **統一ビルド化**: `.github/workflows/release.yml`（macOS arm64 / Windows）および `Makefile`（`build` / `release` / `install`）で CLI+GUI を単一 Cargo 呼び出しに統合し、138/147 クレートの二重コンパイルを根絶する。
2. **macOS 2 ジョブ並列化**: `build-macos` を `build-macos-arm64` と `build-macos-x86_64` に分割する。
3. **`release.yml` の不要なタグキャッシュ撤去**: 全 5 ジョブから `Swatinem/rust-cache@v2` を削除し、毎回約 45〜60 秒の無駄保存と `main` キャッシュ枠圧迫を解消する。

### 不採用
1. **`[profile.release] codegen-units = 4`（および部分 `cgu` 変更）**: バイナリサイズが `+24.3% / +24.8%` 肥大化して `v0.10.6` の `-20%` 削減が失われ、OCR が `+1.3% / +2.4%` 悪化、さらに総 CPU 時間が `+21.9%` 増加するため不採用。`[profile.release]` は `lto = "thin"`, `codegen-units = 1` を維持する。
2. **`main` 側でのリリースキャッシュ事前ウォーム**: 定期実行で macOS / Windows ランナーと 10 GiB キャッシュ枠を常時消費し、リリース頻度に対して複雑さ過多（YAGNI）のため不採用。

## 4. 詳細設計

### 4.1 `scripts/build-macos-app.sh`
- 引数解析を追加（`ROOT_DIR` 解決直後、重い処理より前）:
  - `--skip-build`: `SKIP_BUILD=1` を設定し、`cargo build --release -p pdfukei-gui` をスキップする。ビルド済み `$TARGET_DIR/release/pdfukei-gui` が存在しない場合は即エラー終了（exit 1）。
  - `-h` / `--help`: `usage: build-macos-app.sh [--skip-build]` を stdout に出力し exit 0。
  - 未知引数: `unknown argument: <arg>` と usage を stderr に出力し exit 2（サイレント無視しない）。
- 引数未指定時は従来どおり `cargo build --release -p pdfukei-gui` を実行し、`scripts/e2e-gui.sh` や `make app` の単独利用と完全後方互換を保つ。
- `source "$ROOT_DIR/scripts/_cargo-version.sh"` と `cargo_package_version "$ROOT_DIR/Cargo.toml"` の既存行は変更しない（既存ヘルパーテスト互換）。

### 4.2 `.github/workflows/release.yml`
- 冒頭コメントで「タグ push 時はキャッシュスコープ制約のため `Swatinem/rust-cache` を使わないこと」「CLI+GUI は統一ビルドで二重コンパイルを防ぐこと」を明記。
- `build-macos` を 2 並列ジョブへ分割:
  - `build-macos-arm64`（`runs-on: macos-latest`）:
    - `cargo build --release -p pdfukei -p pdfukei-gui`
    - `./scripts/build-macos-app.sh --skip-build`
    - `pdfukei-cli-macos-arm64.tar.gz` と `pdfukei-gui-macos-arm64.app.zip` を `release-macos-arm64` としてアップロード。
  - `build-macos-x86_64`（`runs-on: macos-latest`）:
    - `dtolnay/rust-toolchain@stable`（`targets: x86_64-apple-darwin`）
    - `cargo build --release --target x86_64-apple-darwin -p pdfukei`
    - `pdfukei-cli-macos-x86_64.tar.gz` を `release-macos-x86_64` としてアップロード。
- `build-windows`: `cargo build --release -p pdfukei -p pdfukei-gui` の単一ステップへ統合。
- `build-macos-arm64` / `build-macos-x86_64` / `build-windows` / `build-linux` / `publish-crates-io` から `Swatinem/rust-cache@v2` を削除（`ci.yml` のブランチキャッシュは維持）。
- `publish-release` の `needs` を `[build-macos-arm64, build-macos-x86_64, build-windows, build-linux]` へ更新。`actions/download-artifact@v8`（`merge-multiple: true`）で全 7 アーカイブを統合する。

### 4.3 `Makefile`
- `build`: `$(CARGO) build --workspace`（`build-cli` / `build-gui` は単体維持）。
- `release`: `$(CARGO) build --release --workspace`（`release-cli` / `release-gui` は単体維持）。
- `install`: `release` に依存し、`$(TARGET_DIR)/release/pdfukei` を `$(BIN_DIR)` へインストール後、`./scripts/build-macos-app.sh --skip-build` を実行して `dist/$(APP_NAME)` を `$(APP_DIR)` へコピー（`install-cli` / `install-app` は単体維持）。

## 5. 不変条件と契約

- 全 8 リリースアセット名（7 アーカイブ + `SHA256SUMS.txt`）は不変。
- `publish-release` の Build Provenance Attestation、`publish-crates-io`、`update-scoop-bucket`、`update-homebrew-tap` は不変。
- `[profile.release]`（`lto = "thin"`, `codegen-units = 1`）および `tests/guards/architecture_guard.rs` は不変。
- `serde_json` の `preserve_order` は無効のまま（統一ビルドでも BTreeMap 昇順を維持）。
- `crates.io` パッケージ構成・`Cargo.toml` 依存ピン（`orono-tiny = "=0.2.9"`, `doc-restoration = "=0.4.1"`, `tract-onnx = 0.23.11` 単一）は不変。

## 6. テスト戦略

1. **`scripts/tests/test_render_package_manifests.py`**:
   - `build-macos-arm64` / `build-macos-x86_64` 分割、統一ビルドコマンド、`--skip-build` 利用、旧 `build-macos` 撤去、`build-windows` 統一ビルド、`publish-release` の `needs`、および `release.yml` 全体に `Swatinem/rust-cache` が存在しないことを検証。
2. **`scripts/tests/test_scripts_helpers.py`**:
   - `build-macos-app.sh` の `-h`/`--help`、未知引数（exit 2）、`--skip-build` 時のバイナリ不在エラー（exit 1、ビルド非実行）、および `Makefile` の `--workspace` / `--skip-build` 配線を検証。
3. **実機検証**:
   - `make ci`（fmt / clippy / JS / shell / Python / JSON / 全 Rust テスト）
   - `RUSTC_WRAPPER="" make release && ./scripts/build-macos-app.sh --skip-build`
   - `RUSTC_WRAPPER="" make e2e-app`

## 7. 期待効果（実測ベース推算）

- macOS リリース CI wall 時間: `40m50s` → 約 16〜18 分（`-55〜60%`）
- Windows リリース CI wall 時間: `19m30s` → 約 11〜12 分（`-38〜43%`）
- ローカル `make release` / `make install`: `683.2s` → `433.2s`（`-36.6%`）
- 推論速度・バイナリサイズ（`-20%`）・8 アセット契約: 完全維持
- `main` CI 用 GitHub Actions キャッシュ枠の圧迫削減（リリースごとに約 3.2 GiB 節約）
