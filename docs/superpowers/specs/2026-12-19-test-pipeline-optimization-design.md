# 設計書: テストパイプライン高速化・最適化とハング根絶

- 日付: 2026-12-19
- 対象リポジトリ: `pdfukei`（Rust CLI + Tauri GUI）
- 対象ブランチ: `chore/optimize-test-pipeline`（`main` `cb93a25` 起点）
- 状態: ブレスト承認済み（実測ベースライン反映・セクション 1〜3 承認）
- 退避済み作業: PBI-31 の未完了差分は `feat/dewarp-core-manual-mesh-cli`（コミット `119fffe`）に退避済み

## 背景と目的

湾曲補正ラウンド（PBI-31 / PBI-32 / PBI-33）の実装反復に入る前に、テスト実行時に以下の構造的問題が顕在化した。

1. **ローカルループバック HTTP テストの無期限ハング**: `src/net.rs`・`src/ai/openai_compat.rs`・`src/ocr/model_store.rs`・`tests/e2e_ai_provider.rs` の 4 箇所で、モックサーバ用スレッドがタイムアウトなしのブロッキング `TcpListener::accept()` を待機しており、クライアント側が接続前に失敗・中断すると `handle.join().unwrap()` が永久停止する。
2. **デバッグ実行時の画像処理・OCR 推論の低速性**: `hayro`・`image`・`flate2`・`pure-onnx-ocr`（`tract-*`）等の計算系依存クレートが `-O0` で実行されており、6 件の OCR テストだけで全 CPU 時間の 44.4% を消費している。
3. **26 本の独立統合テストバイナリと重複実行**: `tests/` 直下に 26 個の `.rs` ファイル（うち `tests/common_ocr_model.rs` はテスト 0 件の空バイナリ）が存在し、`src/lib.rs` 変更ごとに 26 回のリンクが走る。また `make ci` が `cargo test --workspace` 後に `e2e_cli`・`pdfukei-gui` テスト・GUI JS テストを再実行し、さらに `--release` の `.app` バンドル生成まで毎回実行している。
4. **ローカル `make check` の PyYAML 依存**: `scripts/tests/test_render_package_manifests.py` の 1 テストのみが `import yaml` を要求するため、PyYAML 未導入の素の macOS 環境で `make check` / `make ci` が完走しない。
5. **GitHub Actions CI の直列実行と検証ギャップ**: 3 OS ジョブすべてが `cargo test` を直列実行しており、一方で `node --test` と `scripts/tests` は CI 上で実行されていない。

### 実測ベースライン（2026-12-19 計測）

#### ローカル計測（`cargo nextest run --workspace`、ウォームビルド `0.51s`、PBI-31 WIP 含む 537 テスト）

| 指標 | 実測値 | 備考 |
|---|---:|---|
| テスト実行壁時計（suite） | `33.89s` | 537 件中 1s 以上＝34 件、2s 以上＝17 件、5s 以上＝10 件 |
| 累計 CPU 時間 | `204.39s` | 上位 6 件の OCR テストで `90.85s`（`44.4%`）を占有 |
| 最長単体テスト | `21.26s` | `clean_layer2::cli_clean_whiten_with_ocr_embeds_transparent_text_within_unified_page` |
| その他ホットスポット | `8.70s` | `clean_layer2::huge_mediabox_page_render_is_capped_at_4200px`（`100_000 x 100_000 pt` を `4200x4200` で `-O0` 処理） |
| PBI-31 追加 E2E（参考） | `6.98s` | `e2e_cli::cli_dewarp_mesh_dry_run_json_writes_output_and_rejects_invalid_specs` |
| `node --test`（11 回個別起動） | `2.81s` | 一括実行（`node --test gui/tests/*.test.mjs`）は `0.28s`（10 倍高速） |
| `cargo fmt --all -- --check` | `0.69s` | ウォーム実行 |
| `cargo clippy --workspace --all-targets -- -D warnings` | `1.38s` | ウォーム実行 |
| `cargo metadata --format-version 1 --no-deps` | `0.03s` | `Makefile` の `:=` 即時評価で毎回起動 |

上位 6 件の OCR テスト内訳:

| 実行時間 | テスト名 |
|---:|---|
| `21.26s` | `clean_layer2::cli_clean_whiten_with_ocr_embeds_transparent_text_within_unified_page` |
| `20.87s` | `e2e_ocr::e2e_cli_ocr_dry_run_json_splits_spread_and_extracts_japanese_lines` |
| `13.89s` | `e2e_ai_metadata::e2e_ocr_text_feeds_japanese_suggestion` |
| `12.90s` | `e2e_ocr::e2e_cli_ocr_report_goes_to_stderr_and_omits_text_and_paths` |
| `11.32s` | `e2e_transparent_text::e2e_cli_ocr_embeds_searchable_text_without_touching_source_art` |
| `10.61s` | `e2e_transparent_text::e2e_cli_ocr_skips_text_pages_unless_force_ocr` |

#### GitHub Actions CI 実測（直近 2 回: PR #104 `50276839485` / PR #106 `50301558299`）

| ジョブ | 合計 | rust-cache | Clippy | Test | publish dry-run |
|---|---:|---:|---:|---:|---:|
| `Core CLI (Linux)` | `166〜176s` | `32〜38s` | `6s` | `107〜109s` | `7〜9s` |
| `Workspace CLI + Tauri GUI (macOS)` | `141〜274s` | `15〜34s` | `16〜30s` | `102〜193s` | - |
| `Workspace CLI + Tauri GUI (Windows)`（律速） | `299〜379s` | `93〜98s` | `53〜100s` | `136〜163s` | - |

## 決定事項（ブレスト記録）

| # | 論点 | 選択 | 要旨 |
|---|------|------|------|
| 1 | 対象スコープ | ローカル＋CI の両方 | `cargo test` / `make ci` と GitHub Actions CI（3 OS）を一貫最適化する |
| 2 | 着手順序 | 本 PR を先行マージ | PBI-31 を `feat/dewarp-core-manual-mesh-cli` に WIP 退避し、本設計を `main` へ先行マージしてから PBI-31 / 32 へ戻る |
| 3 | 採用アプローチ | アプローチ A＋実測修正 | 3 ハーネス統合・計算系依存のみ `opt-level = 2`・`cargo-nextest`・RAII `TestTcpServer`・`Makefile`/CI 刷新を単一 PR で実施 |
| 4 | 網羅性方針 | 100% 維持 | テスト削除・間引き・既定スキップは一切行わず、構造最適化のみで高速化する |

## 1. テストハーネス統合とビルド・デバッグ実行の最適化

### 1-1. `tests/` の 26 独立バイナリを 3 ハーネス＋`tests/common/` へ統合

Cargo 標準の `tests/<name>/main.rs` 規約に従い、`main` 上の 26 個の `.rs` ファイルを以下の 3 実行バイナリと 1 共有ディレクトリへ再編する。

| 出力バイナリ | エントリポイント | 収録モジュール |
|---|---|---|
| `guards` | `tests/guards/main.rs` | `architecture_guard`, `cli_help_parity`, `docs_site`, `model_manifest_parity`, `decision_display_parity`, `load_analyze_parity`, `output_policy_unification` |
| `integration` | `tests/integration/main.rs` | `integration_test`, `clean_layer1_attributes`, `clean_layer2`, `clean_mono_despeckle`, `clean_single_page_size`, `redact_hidden`, `redact_hidden_slice2`, `redact_hidden_slice3`, `pdf_text_embed`, `speculative`, `batch_input_validation`（PBI-31 復帰時に `clean_dewarp` をここへ追加） |
| `e2e` | `tests/e2e/main.rs` | `e2e_cli`, `e2e_ocr`, `e2e_ocr_engine`, `e2e_orono_tiny`, `e2e_transparent_text`, `e2e_ai_metadata`, `e2e_ai_provider` |
| （非バイナリ） | `tests/common/mod.rs` | `ocr_model.rs`（旧 `tests/common_ocr_model.rs` を移設し 0 テスト空バイナリと 5 箇所の重複コンパイルを解消）、`test_server.rs`（E2E 用 RAII `TestTcpServer`） |

#### 移行時のパス・共有キャッシュ規則

- `tests/integration/redact_hidden.rs` の `include_bytes!("fixtures/...")` は `include_bytes!("../fixtures/...")` へ更新する。
- `tests/guards/architecture_guard.rs` 等が `env!("CARGO_MANIFEST_DIR")` 基準でリポジトリファイルを参照する箇所は相対階層の変化がないことを確認する。
- 複数テストが繰り返し生成する不変の合成 PDF バイト列（例: `build_spread_scan_pdf`）は `std::sync::OnceLock<Vec<u8>>` でメモリ上にのみ 1 プロセス内キャッシュする。`TempDir` を `OnceLock` に保持すると終了時に `Drop` が走らず `/tmp` に残留するため、一時ディレクトリは必ず各テスト内で作成・破棄する。
- 個別実行は `cargo nextest run <module>` または `cargo test --test integration clean_layer2` で従来どおりモジュール単位に絞り込める。

### 1-2. 計算系依存クレートのみの `opt-level = 2`（`Cargo.toml`）

`[profile.dev.package."*"]` にするとテスト実行に無関係な `tauri`・`wry`・`syn`・`clap`・`windows-sys` 等まで最適化コンパイルされ、初回ビルドと Windows / macOS の CI キャッシュ再構築が悪化する。実測ホットパスを担う以下の 42 クレート（`Cargo.lock` 実在名）に限定して `opt-level = 2` を指定し、`pdfukei` / `pdfukei-gui` 本体は `-O0` のままインクリメンタルコンパイル最速を維持する。

- PDF 描画・ベクトル・フォント: `hayro`, `hayro-ccitt`, `hayro-cmap`, `hayro-font`, `hayro-interpret`, `hayro-jbig2`, `hayro-jpeg2000`, `hayro-postscript`, `hayro-syntax`, `kurbo`, `skrifa`, `vello_common`, `vello_cpu`
- PDF 構造・画像圧縮・エンコード: `dct-io`, `fax`, `fdeflate`, `flate2`, `image`, `image-webp`, `imageproc`, `lopdf`, `miniz_oxide`, `png`, `weezl`, `zune-core`, `zune-inflate`, `zune-jpeg`
- OCR 推論・線形代数: `matrixmultiply`, `ndarray`, `orono-tiny`, `pure-onnx-ocr`, `tract-core`, `tract-data`, `tract-extra`, `tract-hir`, `tract-linalg`, `tract-nnef`, `tract-onnx`, `tract-onnx-opl`, `tract-transformers`
- 暗号・ハッシュ: `ring`, `sha2`

あわせて `Cargo.toml` の `exclude` について、旧 `"tests/docs_site.rs"` を `"tests/guards/"` に置き換え、`".config/"` を追加して `cargo publish -p pdfukei --dry-run --locked` の整合性を保つ。

### 1-3. ピンポイント高速化（検証範囲不変）

- `clean_layer2::huge_mediabox_page_render_is_capped_at_4200px` の入力ページを `100_000 x 100_000 pt` から `100_000 x 10_000 pt` に変更し、`width == 4200` かつ `height > 0 && height <= 4200` を検証する。長辺上限 4200px の境界条件はそのままに、処理画素数を 1/10（1,760 万画素 → 176 万画素）へ削減する。
- `tests/integration/clean_layer2.rs` 内の `cli_clean_whiten_with_ocr_embeds_transparent_text_within_unified_page` を含む OCR テスト 6 件は、テスト内容を変えずに計算系依存 `opt-level = 2` の恩恵で短縮する。

## 2. ハング根絶と二段構えのタイムアウト防御

### 2-1. RAII `TestTcpServer` への全面統一

プロダクションの公開 API にはテストコードを一切露出させず、以下の 2 箇所のみに `TcpListener::bind` を閉じ込める。

- **ユニットテスト共通**: `src/net.rs` 内の `#[cfg(test)] pub(crate) mod test_server`。`src/net.rs`・`src/ai/openai_compat.rs`・`src/ocr/model_store.rs`・`src/ocr/orono_model_store.rs` の全モック HTTP サーバがこれを利用する。
- **E2E テスト共通**: `tests/common/test_server.rs`。`tests/e2e/e2e_ai_provider.rs` がこれを利用する。

#### `TestTcpServer` 動作仕様

1. `TcpListener::bind("127.0.0.1:0")` 後に `listener.set_nonblocking(true)` を設定し、`addr()` でバインド済み `SocketAddr` を公開する。
2. ワーカースレッドは `accept()` をループ実行し、`ErrorKind::WouldBlock` の間は `stop: Arc<AtomicBool>` と絶対デッドライン（既定 `5s`）を確認して `2ms` スリープする。
3. 接続を受理した `TcpStream` には `set_nonblocking(false)` と `set_read_timeout(Some(5s))` および `set_write_timeout(Some(5s))` を必ず設定する。これにより不完全なリクエストだけでなく、受信途中切断（例: `download_rejects_stream_without_content_length_when_limit_exceeded`）による `write_all` のカーネルバッファ詰まりも防ぐ。
4. `finish(self)` および `Drop` で必ず `stop.store(true, Ordering::Release)` を実行し、`JoinHandle::join()` で回収する。クライアント側が未接続のまま早期エラーや panic を起こしても `100ms` 未満で確実に終了する。
5. 単体テストとして「クライアントが一度も接続せずに `TestTcpServer` を `drop` した際、`100ms` 未満で回収完了する」ことを `src/net.rs` で検証する。

### 2-2. 再帰ディレクトリ走査によるセルフガード

`tests/guards/architecture_guard.rs` に再帰ディレクトリ走査テストを追加し、以下の許可リスト以外で `src/` または `tests/` 内に `TcpListener::bind` が現れたらテストを失敗させる。

- `src/` 許可: `src/net.rs`（1 箇所のみ）
- `tests/` 許可: `tests/common/test_server.rs`（1 箇所のみ）

既存の `src/ocr/model_store.rs` の `single_test_http_server_implementation_is_shared`（2 ファイル限定の `include_str!` 検査）は、本再帰ガードへ発展的統合したうえで削除する。`src/net.rs` の `network_clients_build_agents_only_through_shared_builder` はそのまま維持する。

### 2-3. `.config/nextest.toml` によるテスト単位並列化と強制終了

```toml
[profile.default]
slow-timeout = { period = "20s", terminate-after = 3 } # 20s で警告、60s で強制終了
final-status-level = "slow"

[profile.ci]
fail-fast = false
retries = 0
slow-timeout = { period = "30s", terminate-after = 3 } # 30s で警告、90s で強制終了
final-status-level = "slow"
```

- バイナリ単位の直列実行を解消し、全 CPU コアへテスト関数単位で同時スケジューリングする。
- 万一将来の変更で別の無限待ちが発生しても、ローカル `60s` / CI `90s` で確実に強制終了する。
- `final-status-level = "slow"` で毎回遅いテストを末尾に出力し、性能回帰を即座に検知する。

## 3. `Makefile`・ローカル検証・GitHub Actions CI の整理

### 3-1. `Makefile` と `scripts/` の重複排除・PyYAML 解消

| ターゲット | 実行内容 | 設計意図 |
|---|---|---|
| `make check` | `cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `node --check gui/dist/*.js` / `node --test gui/tests/*.test.mjs`（1 プロセス一括）/ `bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh` / `python3 -m py_compile ...` / `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` / Python 1 呼び出しでの `bucket/*.json` 検証 | 静的検査・JS/Python/JSON を重複ゼロで実行（ウォーム目標 `< 3s`） |
| `make test` | `cargo-nextest` 導入時は `cargo nextest run --workspace`、未導入時は `cargo test --workspace`（`TEST_RUNNER` 変数で明示切替可） | 全ユニット・3 ハーネス・`pdfukei-gui` を並列 1 回で網羅 |
| `make e2e-cli` | `$(TEST_RUNNER_E2E)`（`e2e` ハーネス実行） | CLI E2E の単独再実行用 |
| `make e2e-app` | `./scripts/e2e-gui.sh`（互換エイリアス `e2e-gui: e2e-app` を維持） | `scripts/e2e-gui.sh` から重複 JS テスト・`cargo test -p pdfukei-gui` を除去し、`--release` `.app` バンドル生成＋整合性検証専任にする |
| `make ci` | `check test` | 日常開発の必須ゲート。全 Rust / JS / Python / shell / JSON テストを重複ゼロで 100% 網羅 |

- `Makefile` の `TARGET_DIR` は `:=` から遅延評価 `=` に変更し、`make check` / `make test` 起動時の不要な `cargo metadata` サブプロセスを省く。
- `scripts/tests/test_render_package_manifests.py` の `TestReleaseWorkflowWiring.test_linux_and_intel_jobs_wired` における `import yaml` を、標準ライブラリのみでの YAML 構造チェック（`jobs` 配下の `build-linux` matrix targets/archives、`build-macos` の Intel ステップ、`publish-release.needs` の 3 OS 参照を検証）に置き換え、PyYAML 未導入の素の macOS でも `make check` / `make ci` が 100% 緑で通るようにする。
- `AGENTS.md` の検証規約を更新し、`make ci`（全チェック＋全テスト、重複ゼロ）とリリース・バンドル変更時の `make e2e-app` の使い分けを明記する。

### 3-2. GitHub Actions CI（`.github/workflows/ci.yml`）最適化

既存の 3 ジョブ名（`Core CLI (Linux)`・`Workspace CLI + Tauri GUI (macOS)`・`Workspace CLI + Tauri GUI (Windows)`）は維持し、以下を適用する。

1. 3 OS すべてに `taiki-e/install-action@nextest` を追加し、`cargo test` を `cargo nextest run --profile ci` へ置換する。
   - **Windows 逆転ガード**: Windows ランナーはプロセス生成コストが重いため、PR 実測で `cargo nextest run --profile ci` が旧 `Test (workspace)` 実測値（`136〜163s`）より遅くなる場合は、Windows ジョブのみ `cargo test --workspace` へ戻す。
2. 3 ハーネス統合により `target/` 内のテストバイナリ数が削減され、Windows の `Swatinem/rust-cache@v2`（現状 `93〜98s`）および `Clippy (workspace)`（現状 `53〜100s`）の短縮も見込む。
3. `Workspace CLI + Tauri GUI (macOS)` ジョブに `node --test gui/tests/*.test.mjs` と `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`（計 `< 1s`）を追加し、ローカル `make check` と CI の検証ギャップを解消する。
4. `Core CLI (Linux)` の `Dry-run publish to crates.io` は実測 `7〜9s` であり、別ジョブ化すると VM 起動＋キャッシュ復元コスト約 `40s` が純増するため同一ジョブ内に残す。

## 4. 成功基準と PBI-31 / PBI-32 への復帰計画

### 完了判定ゲート（PR 実測で確認）

- **網羅性**: `main` の全 Rust テスト（加えて新規の `TestTcpServer` 終了テストおよび再帰 `TcpListener::bind` セルフガード）、GUI JS テスト 86 件、Python テスト全件が 100% パスし、テスト削除ゼロであること。
- **ローカル性能目標**:
  - `cargo nextest run --workspace` 壁時計: `33.89s → 10s 未満`
  - `cargo nextest run --workspace` 累計 CPU: `204.39s → 40s 未満`
  - `make check`（ウォーム実行）: `3s 未満`
  - PyYAML 未導入環境での `make ci`: 100% 緑（重複実行ゼロ）
  - `TestTcpServer`: クライアント未接続ドロップ時の回収時間 `100ms 未満`
- **CI 性能目標**: PR 上で 3 OS ジョブ（`Core CLI (Linux)`・`Workspace CLI + Tauri GUI (macOS)`・`Workspace CLI + Tauri GUI (Windows)`）の各ステップ実測時間を記録し、旧実測値と比較する。
- **パッケージ整合性**: `cargo package --list -p pdfukei --locked` に `docs/`・`gui/`・`pbi/`・`dist/`・`scripts/`・`bucket/`・`.github/`・`.config/`・`tests/guards/` が含まれず、`cargo publish -p pdfukei --dry-run --locked` が成功すること。

### PBI-31 / PBI-32 への復帰手順

1. 本設計の実装 PR を `main` へマージする。
2. `feat/dewarp-core-manual-mesh-cli` を新 `main` 上へリベースする。
3. PBI-31 のテストを新構成（`clean_dewarp` を `tests/integration/` へ、`cli_dewarp_mesh_*` を `tests/e2e/e2e_cli.rs` へ配置し、必要なら `--clean-dpi` 調整）へ合わせ、高速化された `make ci` と GitHub Actions CI を通してマージ・アーカイブする。
4. そのまま同じ高速パイプライン上で PBI-32（湾曲自動推定）および PBI-33（GUI 青い曲面メッシュ編集）へ進む。
