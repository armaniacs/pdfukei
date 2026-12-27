# PBI: `src/ocr/model_store.rs` を責務別サブモジュールへ分割し I7 ネットワーク境界を厳格化する

> ステータス: **DONE（PR 作成済み・Post-Wave Sync 待ち）**（2026-12-27 実装・挙動不変リファクタリング）

## ユーザーストーリー
OCR・文書復元基盤の保守担当として、`src/ocr/model_store.rs`（総 2,735 行 / 本番 1,584 行 / テスト 1,151 行）に同居する環境解決・マニフェスト検証・原子的ダウンロード・ピン留めストア・PP-OCRv6 解決・テストを責務別サブモジュールへ分割し、HTTP クライアント利用を `download.rs` に閉じ込めたい、なぜなら現在は全ファイル中最大の次数（936 edges）を持つ共有ハブに 6 つの変更理由が混在し、ネットワーク境界もファイル全体へ広がっているから

## ビジネス価値
- PP-OCRv6 / Orono / SuperRes の共通ストア層の変更理由を分離し、ハッシュ検証やオフライン探索の変更時にダウンロード処理を触らずに済むようにする
- `ureq::` の許可対象を `src/ocr/model_store/download.rs` に限定することで、非ネットワーク層（環境解決・マニフェスト検証・ピン留め解決）への通信混入を既存の I7 ガードで自動検出できるようにする
- 利用者向けのモデル探索順・進捗通知・エラー文言・ダウンロード挙動は完全に不変（測定方法: 既存ガード・E2E・統合テストの無変更全緑と、各サブモジュール単位の単体テスト追加）

## 優先度
- 順位: 1 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **4.86**（Reach=9 / Impact=3 / Confidence=0.90 / Effort=5.0 SP）
- 根拠: リポジトリ最大のホットスポット（本番 1,584 行・135 nodes・936 edges）で 3 つのモデルストア（PP-OCRv6 / Orono / SuperRes）の基盤になっており、分割と同時に I7 ネットワーク境界の厳格化も得られるため最優先
- 依存関係: なし（実行バッチ: **Batch 1**・05/06/07 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後もモデル解決・検証・ダウンロードの既存契約が維持される
  Given 明示指定ディレクトリ・同梱ディレクトリ・ローカルキャッシュの 3 階層モデル環境
  When PP-OCRv6・Orono・SuperRes の各モデルパス解決およびローカル可用性確認を実行する
  Then 探索優先順位・SHA-256 検証結果・進捗通知・エラーバリアントと文言は分割前と一致し、既存呼び出し元の import パスも変更不要である

Scenario: マニフェスト検証とパス安全性チェックをネットワーク処理なしで単独検証できる
  Given 正常な SHA-256 マニフェストおよび不正な相対パスや symlink を含むテストディレクトリ
  When マニフェスト検証モジュールを単独で実行する
  Then 正常ケースは成功し、パストラバーサル・Windows ドライブ接頭辞・symlink・ハッシュ不一致は HTTP クライアントを参照せず拒否される

Scenario: I7 ネットワーク境界が download.rs のみに閉じ込められる
  Given 分割後の src/ocr/model_store/ サブモジュール群
  When アーキテクチャガードおよび HTTP エージェント構築ガードを実行する
  Then ureq の利用および Agent 生成は download.rs にのみ許可され、context.rs・manifest.rs・pinned.rs・ppocr.rs に通信コードがあればテストが失敗する
```

## 受け入れ基準
- [x] `src/ocr/model_store.rs` を `src/ocr/model_store/{mod,context,manifest,download,pinned,ppocr,tests}.rs` へ分割する（`test_support` は `#[cfg(test)]` 配下の `test_support.rs` または `tests.rs` に置く）
- [x] `mod.rs` から既存の `pub` / `pub(crate)` 全シンボル（`SharedStoreError`, `SharedResult`, `OcrModelVariant`, `OcrModelSource`, `ModelAsset`, `OfficialModelAsset`, `ResolvedModelPaths`, `ModelStoreContext`, `ModelDownloadProgress`, `ModelProgressFn`, `PinnedStoreDomain`, `PinnedStoreSpec`, `PinnedStoreContext`, `ResolvedPinnedModel`, `resolve_model_paths`, `resolve_model_paths_with_progress`, `resolve_pinned_store`, `is_pinned_store_available_locally`, `is_pp_ocr_model_available_locally`, `verify_optional_sha256_manifest`, `compute_file_sha256_hex`, `download_and_verify_atomic`, `default_bundled_candidate_dirs*`, `default_os_cache_dir*` 等）を再エクスポートし、外部呼び出し元のシグネチャ・import パスを一切変更しない
- [x] `tests/guards/architecture_guard.rs:512-517` の `allowed_network_files` における `"src/ocr/model_store.rs"` を `"src/ocr/model_store/download.rs"` のみへ更新し、他サブモジュールに `ureq::` が漏れないことを構造的に保証する
- [x] `src/net.rs:185-186` の `network_clients_build_agents_only_through_shared_builder` の `include_str!("ocr/model_store.rs")` を `include_str!("ocr/model_store/download.rs")` へ更新し、他サブモジュールが `Agent::new_with_config` / `Agent::config_builder` を呼ばない検査も維持・拡張する
- [x] `manifest.rs` にパストラバーサル防御（`resolve_manifest_relative_path`・`has_windows_drive_prefix`・symlink 拒否）、`download.rs` に `.part` 原子的リネーム・`MAX_MODEL_DOWNLOAD_BYTES` 上限・`PROGRESS_STEP_BYTES` 通知粒度を完全維持する
- [x] 既存テスト 25 件（`model_store` 内）に加え、`tests/guards/model_manifest_parity.rs`・`tests/e2e/e2e_orono_tiny.rs`・`tests/e2e/e2e_super_res.rs`・`tests/integration/ocr_sidecar.rs` が無変更で全緑である
- [x] 分割後の純粋境界（`manifest` 検証や `context` のパス候補解決）を確認する単体テストが各サブモジュールまたは `tests.rs` で動作する
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_orono_tiny.rs` と `tests/e2e/e2e_super_res.rs` を変更なしで通し、実モデルストア契約の挙動不変を確認する

### 統合テスト
- `tests/guards/model_manifest_parity.rs`・`tests/guards/architecture_guard.rs`・`tests/integration/ocr_sidecar.rs` を安全網として維持する
- `src/net.rs` の `network_clients_build_agents_only_through_shared_builder` を分割後パスに合わせて更新し、他サブモジュールからの直接 `ureq::Agent` 構築禁止も検証する

### 単体テスト
- 既存 `model_store` 内 `#[test]` 25 件を `tests.rs` へ移設し、全件 green を維持する
- `manifest.rs` の相対パス検証・Windows ドライブ接頭辞・symlink 拒否・SHA-256 不一致の境界テストを確認・補完する
- `context.rs` の環境変数・同梱候補・OS キャッシュパス計算と `pinned.rs` / `ppocr.rs` の優先順位テストを確認する

## 実装アプローチ
- **Outside-In**: まず既存ガード・統合・E2E・lib テストをベースライン green にし、I7 ガードと `src/net.rs` の参照先を確認してから段階的にモジュールを切る
- **Red-Green-Refactor**: ガード対象パス（`architecture_guard.rs` / `net.rs`）の契約と外部 import パスを崩さないよう、1 サブモジュールずつ抽出してその都度 `cargo test -p pdfukei --lib model_store` を通す
- 縦スライス順:
  1. ベースライン確認（`model_store`・`orono_model_store`・`super_res_model_store`・`model_manifest_parity`・`architecture_guard`）
  2. `src/ocr/model_store/` へ移行し、`mod.rs` に全再エクスポートを集約して `tests.rs` と `test_support` を分離
  3. 非ネットワーク層（`context.rs` → `manifest.rs` → `pinned.rs` → `ppocr.rs`）を切り出し、最後に HTTP を `download.rs` へ隔離
  4. `architecture_guard.rs` と `src/net.rs` を `download.rs` 参照へ厳格化し、`RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API 変更なし
- テスタビリティ: `download.rs` 以外に `ureq` 依存を持たない構成にし、`manifest` / `context` / `pinned` / `ppocr` を通信なしでテスト可能にする
- 非機能要件: `I3`（純 Rust）・`I7`（ネットワーク境界）を維持・強化。ダウンロード時のメモリ上限（`MAX_MODEL_DOWNLOAD_BYTES` 512MiB）と進捗通知ステップ（`PROGRESS_STEP_BYTES` 256KiB）を変更しない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl \|^mod " src/ocr/model_store.rs
git grep -n "model_store" src/ tests/ gui/src-tauri/src/
```
確認結果:
- `src/ocr/model_store.rs` は総 2,735 行（本番 1,584 行 + `mod tests` 1,151 行、`#[test]` 25 件）。`src/ocr/model_store/` ディレクトリは未作成
- 責務の境界は明確:
  - `SharedStoreError` / `OcrModelVariant` / `OcrModelSource` / `ModelAsset` / `ModelStoreContext` / `ProcessEnvDefaults` / `default_bundled_candidate_dirs*` / `default_os_cache_dir*`（1〜425 行付近）→ `context.rs`
  - `ModelDownloadProgress` / `ModelProgressFn` / `download_asset_with_progress` / `ensure_cached_asset*` / `download_and_verify_atomic*`（426〜684 行、1260〜1412 行付近）→ `download.rs`
  - `PinnedStoreDomain` / `PinnedStoreSpec` / `PinnedStoreContext` / `ResolvedPinnedModel` / `resolve_pinned_store` / `is_pinned_store_available_locally`（685〜942 行付近）→ `pinned.rs`
  - `resolve_model_paths*` / `pp_ocr_bundled_layout_if_valid` / `find_variant_layout_in_root` / `is_pp_ocr_model_available_locally` / `cached_official_assets_are_verified`（943〜1149 行付近）→ `ppocr.rs`
  - `verify_optional_sha256_manifest` / `resolve_manifest_relative_path` / `has_windows_drive_prefix` / `compute_file_sha256_hex*` / `bytes_to_lower_hex`（1150〜1259 行、1413〜1451 行付近）→ `manifest.rs`
  - `pub(crate) mod test_support`（1452 行付近）と `mod tests`（1586 行以降）→ テスト配下へ分離
- 外部参照: `src/ocr/mod.rs`、`src/ocr/orono_model_store.rs`、`src/clean/super_res_model_store.rs`、`src/ocr/engines/orono_tiny.rs`、`src/ocr/engines/pp_ocrv6.rs`、`src/clean/enhance/mod.rs`、`src/clean/super_res.rs`、`src/preview.rs`、`tests/e2e/e2e_orono_tiny.rs`、`tests/integration/ocr_sidecar.rs`
- ガード参照: `tests/guards/architecture_guard.rs:514`、`src/net.rs:186`

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib model_store`、`--lib orono_model_store`、`--lib super_res_model_store`、`--test guards model_manifest_parity`、`--test guards architecture_guard`
2. 既存 `src/ocr/model_store.rs` を `src/ocr/model_store/mod.rs` へ移し、`tests.rs` を先に切り出してコンパイル・全緑を確認する
3. `context.rs` → `manifest.rs` → `pinned.rs` → `ppocr.rs` → `download.rs` の順に責務を移動し、`mod.rs` から従来の `pub` / `pub(crate)` をすべて再エクスポートする
4. `tests/guards/architecture_guard.rs:512-517` の `allowed_network_files` と `src/net.rs:185-186` の `include_str!` を `download.rs` のみに更新し、非 `download.rs` サブモジュールに `ureq::` や `Agent::config_builder` がないことを確認する
5. `RUSTC_WRAPPER="" make ci` を実行して全緑を確認する

### 落とし穴
- `tests/guards/architecture_guard.rs:514` の `"src/ocr/model_store.rs"` を更新し忘れると、`"src/ocr/model_store/download.rs"` の `ureq::` でガードが落ちる。必ず `download.rs` のみへ置換すること（ディレクトリ全体や他サブモジュールを許可しない）
- `src/net.rs:186` は `include_str!("ocr/model_store.rs")` でファイルパスを直書きしている。移動と同時に `include_str!("ocr/model_store/download.rs")` へ更新し、他サブモジュールについても直接 `Agent::config_builder` / `Agent::new_with_config` を使わない検証を維持・拡張する
- `manifest.rs` の `resolve_manifest_relative_path`・`has_windows_drive_prefix`・symlink 拒否を緩めない
- `download.rs` の `.part` 一時ファイル作成 → SHA-256 検証 → 原子的リネームの順序と、`MAX_MODEL_DOWNLOAD_BYTES` 超過時エラー、`PROGRESS_STEP_BYTES` の通知頻度を変えない
- `pub(crate) mod test_support` を `orono_model_store.rs` や `super_res_model_store.rs` のユニットテストから参照しているため、`#[cfg(test)]` 可視性と再エクスポートパスを壊さない
- `SharedStoreError` から各ドメイン `PdfukeiError` への変換メッセージ文言を変更しない（`2026-12-26-15` の契約）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑（ガードのパス更新を除く）
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] コードレビュー完了（公開 API・エラー文言・I7 境界の厳格化を確認）
- [ ] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

## 実装結果メモ（2026-12-27）
- `src/ocr/model_store.rs` を `src/ocr/model_store/{mod,context,manifest,download,pinned,ppocr,test_support,tests}.rs` に分割した。
- `mod.rs` から既存の `pub` / `pub(crate)` シンボルをすべて再エクスポートし、外部呼び出し元は変更なし。
- `tests/guards/architecture_guard.rs` の `allowed_network_files` を `"src/ocr/model_store/download.rs"` のみへ更新し、`src/net.rs` の `network_clients_build_agents_only_through_shared_builder` も `download.rs` 以外（`mod.rs` / `context.rs` / `manifest.rs` / `pinned.rs` / `ppocr.rs`）が `ureq::` や `Agent::config_builder` / `Agent::new_with_config` / `build_http_agent(` を参照しないことを検査するよう拡張した。
- 既存 25 件に加え、`manifest` 検証ヘルパー・`context` バンドル候補生成・`resolve_tiered_source_labeled` の純粋単体テスト 3 件を `tests.rs` に追加した（`model_store::tests` 計 28 件）。
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` が exit 0（JS 240 passed / Python 20 passed）。共有 target での `cargo nextest` 並列実行時のログ確認を兼ねて `cargo test --workspace` を実行し、全 801 件緑（lib 442 / bin 2 / e2e 77 / guards 45 / integration 159 / gui 67 / doc-tests 9）。
