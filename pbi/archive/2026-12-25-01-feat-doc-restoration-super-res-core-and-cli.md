# PBI: `doc-restoration` 0.2.0 による 2x 超解像＋紙地白化 コア・モデルストア・CLI（`--super-res`）

> ステータス: **DONE（2026-12-25・`pdfukei` 0.10.0 向け Slice 1 / 2 完了・アーカイブ済み）**
> 設計書: [2026-12-25-doc-restoration-super-res-design.md](../../docs/superpowers/specs/2026-12-25-doc-restoration-super-res-design.md)
> 親構想 PBI: [2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md](../2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md)

## ユーザーストーリー
低解像度・ぼやけたスキャン PDF を扱う `pdfukei` の CLI 利用者として、`--super-res` オプションひとつで文字優先の 2x 超解像と図版保護つき紙地白化を適用した PDF を得たい、なぜなら既存の古典的処理だけでは改善しきれない低解像度スキャンの文字視認性を、物理ページサイズを壊さず・既定の無劣化出力に影響を与えずに向上させたいから

## 優先度
- 順位: 01 / 02（Slice 2 GUI + 同梱の前提）
- RICE 目安: 8.10（Reach=9 / Impact=3.0 / Confidence=0.90 / Effort=3.0）
- 根拠: 独立クレート `doc-restoration = "=0.2.0"` が公開済みであり、推論を `pdfukei` 側に複製せず `orono-tiny` と同じ exact pin・モデルストア・薄いアダプタ構成で CLI から完結する価値単位を最初に届ける（`I5` / `I6` CLI-first 遵守）

## ビジネス価値
- CLI 単体で 2x 超解像＋印刷向け紙地白化（`BackgroundPolicy::WhitenPaper`）を利用でき、既定オフ・未指定時バイト一致で既存ユーザーへの回帰リスクがゼロになる
- `SuperResBackend` トレイト注入と 4 層モデルストアにより、通常 CI をオフライン・高速に保ったままモデル検証・fail-fast・エラー原子性を保証できる
- 測定方法: 未指定時バイト一致回帰、モック注入統合テスト（物理寸法・DPI 予算・二重白化回避・図版保護・除外・`--clean-mode`）、モデルストア 4 層単体テスト、欠落/破損/改ざん/オフライン CLI E2E、`tests/guards/` 全種、`RUSTC_WRAPPER="" make ci` 全緑（実モデル品質・速度は `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` opt-in で確認）

## BDD受け入れシナリオ

```gherkin
Scenario: --super-res 指定時に物理ページ寸法を維持したまま 2x 超解像と紙地白化が適用される
  Given 合成スキャン PDF と検証済みの公式 2x モデル `text-first-2x-t128-v0.1.0` がローカルに存在する
  When  pdfukei を --super-res 付きで実行する
  Then  `doc-restoration` の `ScaleMode::X2` と `BackgroundPolicy::WhitenPaper` 経由で処理された出力 PDF が生成される
  And   出力ページの物理寸法（MediaBox pt）は元ページ値を維持したまま画像解像度が 2 倍（既定入力目標 150 DPI → 出力 300 DPI、長辺 2100px 入力上限）になり、入力 PDF は不変である

Scenario: --super-res 未指定時は既存出力と完全バイト一致し純 Rust 制約を維持する
  Given 既存の分割・`--enhance-text`・`--whiten`・`--ocr`・`--ocr-sidecar` 実行の基準出力がある
  When  pdfukei を --super-res を付けずに実行する
  Then  出力 PDF は本変更前と完全にバイト一致し、モデル解決や Layer 2 発動は行われない
  And   `Cargo.toml` は `doc-restoration = "=0.2.0"` を既定 feature のみで exact pin し、`Cargo.lock` に `ort`/`onnxruntime` 等のネイティブランタイムが混入しない

Scenario: 既存清書オプションと併用しても二重白化や保護破綻が起きない
  Given 合成スキャン PDF と `--super-res` 用のローカルモデル（またはモックバックエンド）がある
  When  pdfukei を `--super-res --whiten --darken-ink --no-clean-pages 2 --clean-mode mono` 付きで実行する
  Then  1 ページ目は `whiten_rgb_*` をスキップして二重白化を避けつつ、超解像 → `darken_ink` → Sauvola 二値化が単一パスで適用される
  And   2 ページ目は除外され無劣化のまま保持され、`--no-protect-figures` 未指定時は `TextPrioritized`、指定時は `FullPage` がアダプタへ渡される

Scenario: モデル欠落・破損・SHA-256 不一致・オフライン時は出力を残さず fail-fast で失敗する
  Given 指定されたモデルディレクトリが空、ファイルサイズが不一致、SHA-256 が改ざん済み、またはオフライン環境でローカルキャッシュが無い
  When  pdfukei を `--super-res --super-res-model-dir <DIR>` 付きで実行する（`--dry-run` 指定時も含む）
  Then  非ゼロ終了コードで明確なモデルエラーを返し、他層モデルへのフォールバックや出力 PDF・`.part` 一時ファイルの残骸を作らない
```

## 受け入れ基準
- [x] **依存関係・純 Rust ガード**:
  - `Cargo.toml` に `doc-restoration = "=0.2.0"`（exact pin・既定 feature のみ・`download` 未使用）と `[profile.dev.package.doc-restoration] opt-level = 2` を追加する
  - `Cargo.lock` に `ort` / `ort-sys` / `onnxruntime` 等のネイティブランタイムが混入せず、`tests/guards/architecture_guard.rs` で exact pin・既定 feature のみ・許可ネットワークファイル `src/clean/super_res_model_store.rs` を強制する
- [x] **4 層モデルストア（`src/clean/super_res_model_store.rs`）**:
  - 公式 2x モデル `text-first-2x-t128-v0.1.0`（`doc-restoration-2x-textfirst-t128-v0.1.0.onnx` / `567351` B / SHA-256 `65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3` / Release `v0.1.0` / `MIT OR Apache-2.0`）を定数定義し、`doc_restoration::ModelManifest::official()` と完全一致することをテストする
  - `src/ocr/model_store.rs` の共通ヘルパ（`resolve_tiered_source` / `ensure_cached_assets` / `ModelDownloadProgress`）を再利用し、`--super-res-model-dir`（strict）→ `PDFUKEI_SUPER_RES_MODEL_DIR`（strict）→ 同梱 `restoration-models/doc-restoration` → OS キャッシュ `restoration-models/doc-restoration`（初回取得＋SHA-256 検証＋`.part` 原子リネーム）の 4 層解決を実装する
  - `PDFUKEI_SUPER_RES_MODEL_BASE_URL` 差し替えおよび `PDFUKEI_SUPER_RES_OFFLINE=1` / `PDFUKEI_OCR_OFFLINE=1` のオフライン明示エラーを実装する
- [x] **薄いアダプタ・キャッシュ・エラー型（`src/clean/super_res.rs`・`src/error.rs`）**:
  - `SuperResBackend` トレイトと本番実装 `DocRestorationBackend` を追加し、推論ロジック・前処理・マニフェスト検証を複製せず `ModelManifest::official()` → `entry.to_model_spec_in_dir(dir)` → `Restorer` + `warmup` → `restore_image` のみを呼ぶ
  - `RestoreRequest` は `ScaleMode::X2` + `BackgroundPolicy::WhitenPaper`、`protect_figures == true` で `RegionPolicy::TextPrioritized(TextRegionConfig::default())`、`false` で `RegionPolicy::FullPage` を渡す
  - 解決済みディレクトリをキーに `Arc<DocRestorationBackend>` をプロセス内キャッシュする
  - `PdfukeiError::SuperResModel(String)` と `PdfukeiError::SuperResInference(String)` を追加し、`gui/src-tauri/src/main.rs` の網羅 `match`（`format_gui_error`）に両バリアントの日本語メッセージを先行追加してワークスペースビルドを緑に保つ
- [x] **Layer 2 単一パス統合・解像度予算（`src/clean/mod.rs`・`src/clean/enhance.rs`・`src/splitter.rs`）**:
  - `CleanOptions` に `super_res: bool`（既定 `false`）と `super_res_model_dir: Option<PathBuf>`（既定 `None`）を追加し、`is_layer2_enabled()`・`page_needs_layer2_without_dewarp()`・網羅 `fingerprint()` を更新する
  - 2x 時の入力レンダリング目標を `clean.dpi / 2.0`（既定 `150.0` DPI、`native_dpi` 判明時は `requested_in_dpi.min(native_dpi * 1.15)`、下限 `36.0` DPI）、入力長辺上限を `2100.0 px`（dewarp 後も含む）とし、出力置換時は元ページの物理寸法（`MediaBox` pt）を維持する
  - 処理順 `hayro` → `[--dewarp + post-dewarp Layer 1]` → `--super-res` → `[--darken-ink（whiten_rgb_* スキップ）]` → `[--enhance-text]` → `[--despeckle]` → `--clean-mode` 単一エンコードを実装する
  - `split_pdf_bytes_with_cancel_and_super_res` / `apply_layer2_pages` へ `Option<&dyn SuperResBackend>` と進捗コールバックを注入可能にし、既存公開関数は互換ラッパとして維持する
- [x] **CLI 契約・ドキュメント同期**:
  - `src/cli.rs` に `--super-res` と `--super-res-model-dir <DIR>` を追加し、`--no-protect-figures` ヘルプに `--super-res` を追記する
  - `src/main.rs` で `--super-res` 指定時に PDF 処理前（`--dry-run` を含む）にモデル検証（fail-fast）を実行し、`--dry-run --format json` の既存 `CleanSummaryDto` / `CleanPageDto` スキーマは不変のまま書き出しなしで完了する
  - `README.md`（オプション表・ライセンス/モデル配布注記）・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新し、`tests/guards/{cli_help_parity,docs_site}.rs` を通す
  - `RUSTC_WRAPPER="" make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/`（CLI バイナリ、オフライン・高速）:
  - `--super-res --super-res-model-dir <空/破損/SHA-256不一致ディレクトリ>` で非ゼロ終了し、出力 PDF および一時ファイルを残さないこと
  - `PDFUKEI_SUPER_RES_OFFLINE=1` でローカルキャッシュ未配置時に明示エラーで終了すること
  - `--super-res --dry-run --format json` で書き出しが発生せず既存 JSON キー契約が不変であること、モデル不備時は `--dry-run` でも非ゼロ終了すること
  - `--force` なし既存出力拒否と入力同一パス拒否が従来どおり機能すること
- **opt-in 実モデルテスト**（通常 `make ci` ではスキップ）:
  - `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` 指定時のみ実 `doc-restoration-2x-textfirst-t128-v0.1.0.onnx` で合成ぼけ PDF を 2x 復元し、出力寸法（2x・`MediaBox` pt 維持）・白地化・非クラッシュを検証する

### 統合テスト
- モック `SuperResBackend` 注入による Layer 2 統合テスト:
  - 2x 出力画像が元ページの `MediaBox`（pt）を保ったまま 2 倍解像度で埋め込まれること
  - `--super-res --whiten` および `--super-res --whiten --darken-ink` で `whiten_rgb_*` がスキップされ二重白化しないこと
  - `--no-protect-figures` 未指定で `protect_figures = true`（`TextPrioritized`）、指定で `false`（`FullPage`）が渡ること
  - `--no-clean-pages` / `--clean-mode-pages P:off` 除外ページが超解像されず無劣化保持されること
  - `--clean-mode auto|gray|mono`、`--enhance-text`、`--despeckle`、`--dewarp` 併用およびキャンセルが破綻しないこと
  - `--super-res` 未指定時の既存出力 PDF バイト一致（`--enhance-text` / `--whiten` / `--ocr` / `--ocr-sidecar` / 既定分割）
- ガードテスト:
  - `tests/guards/architecture_guard.rs`（exact pin・既定 feature・ネイティブランタイム禁止・`allowed_network_files`）
  - `tests/guards/cli_help_parity.rs`・`tests/guards/docs_site.rs`

### 単体テスト
- `src/clean/super_res_model_store.rs`:
  - `ModelManifest::official()` との定数完全一致
  - 4 層解決の優先順位（`explicit > env > bundled > cache`）
  - 明示パス/環境変数パスの不備時に下位層へフォールバックしないこと
  - SHA-256 不一致時に `.part`・最終ファイルが残らないこと
  - `src/net.rs` 共通モック HTTP サーバでの取得・進捗通知・キャッシュヒット時無通信
- `src/clean/super_res.rs`:
  - 出力サイズ検証（厳密に `2x` でない不正出力の拒否）・エラー変換・プロセス内キャッシュ再利用
- `src/clean/mod.rs` / `src/clean/enhance.rs`:
  - 2x 入力 DPI 予算（`clean.dpi / 2.0`、`native_dpi * 1.15` クランプ、下限 `36.0`、長辺 `2100.0 px` 上限）
  - `is_layer2_enabled()`・`page_needs_layer2_without_dewarp()`・`fingerprint()` が `super_res` に反応すること
- `src/cli.rs`:
  - `--super-res` / `--super-res-model-dir` の既定値・解析・ヘルプ文言

## 実装アプローチ
- **Outside-In**: まず「未指定時バイト一致」と「モデル欠落/破損/改ざんで fail-fast・残骸なし」の CLI E2E テストと、モックバックエンド注入による「2x 物理寸法維持」統合テストを先に書いて失敗を確認する
- **Red-Green-Refactor**: モデルストア単体テスト → 薄いアダプタ → Layer 2 単一パス統合 → CLI 配線 → ガード/ドキュメントの順に小さな縦サイクルで緑にし、各サイクル後に `src/ocr/model_store.rs` との重複がないか整理する
- **互換性優先**: 既定出力 PDF・既存 JSON スキーマ・`format_gui_error` 網羅 `match` を壊さないことを最優先する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: `doc-restoration = "=0.2.0"`（exact pin・既定 feature `tract` -> `tract-onnx = "=0.23.11"`・`MIT OR Apache-2.0`）。外部 PDF ライブラリ・ネイティブ推論ランタイムは追加しない。
- **テスタビリティ**: `SuperResBackend` トレイトにより、通常 CI では実 ONNX 推論なしで全 Layer 2 経路を検証する。モック HTTP サーバは `src/net.rs` の既存非ブロッキングヘルパのみ使用する（`architecture_guard.rs` 遵守）。
- **非機能要件**:
  - 性能・メモリ: 入力長辺 `<= 2100px` 制限により 2x 出力が `<= 4200px` に収まり、プロセス内 `Arc<DocRestorationBackend>` キャッシュでバッチ時のモデル再ロードを回避する。
  - セキュリティ: 固定 HTTPS Release URL＋サイズ/SHA-256 完全検証＋パストラバーサル拒否（クレート側 `to_model_spec_in_dir` 再利用）＋`.part` 原子リネーム＋`allowed_network_files` 境界。
  - ライセンス: `doc-restoration` クレートおよび公式モデル資産はともに `MIT OR Apache-2.0`。CLI パッケージ・crates.io tarball へ ONNX バイナリは含めない。

## 実装者向け注記

### 現状コードの確認
2026-12-25 フェーズ 0 確認済み:
```bash
grep -rn "doc_restoration\|doc-restoration\|super_res\|super-res\|restoration-models" Cargo.toml src/ gui/ scripts/
```
- 上記検索結果は 0 件（未実装）。
- 既存再利用元:
  - `src/ocr/model_store.rs`: `resolve_tiered_source`, `ensure_cached_assets`, `ModelAsset`, `ModelDownloadProgress`
  - `src/ocr/orono_model_store.rs`: 4 層解決・テスト構成の先例
  - `src/clean/mod.rs`: `CleanOptions`（`fingerprint()` 網羅分解あり）
  - `src/clean/enhance.rs`: `apply_layer2_pages`, `effective_target_dpi`, `replace_page_with_image`
  - `src/cli.rs`: `--no-protect-figures` ヘルプ、`build_split_options`
  - `gui/src-tauri/src/main.rs`: `format_gui_error`（網羅 `match`）
  - `tests/guards/{architecture_guard,cli_help_parity,docs_site}.rs`

### 実装手順（Outside-In 縦スライス順）
1. **失敗する外側テストと不変性の固定**: `--super-res` 未指定時のバイト一致回帰テスト、モデル不備時の fail-fast E2E テスト、モック `SuperResBackend` で 2x `MediaBox` pt 維持を期待する統合テストを作成する。
2. **最小縦スライス（依存・エラー・モデルストア・アダプタ）**: `Cargo.toml` に `doc-restoration = "=0.2.0"` と `[profile.dev.package.doc-restoration] opt-level = 2` を追加し、`PdfukeiError::{SuperResModel, SuperResInference}`（および `format_gui_error` の最小日本語アーム）、`src/clean/super_res_model_store.rs`、`src/clean/super_res.rs` を TDD で実装する。
3. **Layer 2 単一パス統合と CLI 配線**: `CleanOptions`・`enhance.rs`（1/2 DPI 予算・長辺 `2100px`・二重白化回避・図版保護連動）・`splitter.rs`・`src/cli.rs`・`src/main.rs`（`--dry-run` 含む fail-fast 検証）を接続し、Step 1 のテストを緑にする。
4. **併用・境界ケース・ガード強化**: `--whiten` / `--darken-ink` / `--enhance-text` / `--despeckle` / `--dewarp` / `--no-clean-pages` / `--clean-mode mono` / オフライン / SHA-256 改ざんのテストを追加し、`tests/guards/architecture_guard.rs` を更新する。
5. **ドキュメント同期と総合検証**: `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`RUSTC_WRAPPER="" make ci` を全緑にする（手元に公式モデルがある場合は `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` の opt-in テストも実行して記録する）。

### 落とし穴
- **300 DPI のまま 2x 実行すると 600 DPI / `>4200px` に膨らむ**: 超解像ページは必ず入力目標を `clean.dpi / 2.0`（既定 150 DPI）・入力長辺上限 `2100px`（dewarp 後含む）に制限すること。
- **`--whiten` 併用時の二重白化**: `doc-restoration 0.2.0` は既定で `BackgroundPolicy::WhitenPaper` が有効なため、`super_res == true` では `whiten_rgb_*` を必ずスキップする。
- **`format_gui_error` 網羅 `match` のコンパイルエラー**: `make ci` は `clippy --workspace --all-targets` を実行するため、Slice 1 で `PdfukeiError` にバリアントを追加する際は同時に `gui/src-tauri/src/main.rs` の `format_gui_error` にも日本語アームを追加する必要がある（GUI の UI/プレビュー/同梱本体は Slice 2）。
- **`CleanOptions::fingerprint()` の追加漏れ**: 網羅 destructuring でコンパイルエラーになるため `super_res` を忘れず含める（`super_res_model_dir` は出力内容を変えない解決先ヒントとして除外可か確認して整合させる）。
- **`allowed_network_files` 漏れ**: `src/clean/super_res_model_store.rs` を `tests/guards/architecture_guard.rs` に登録しないとガードテストが失敗する。
- **モデルダウンロード失敗時の残骸**: `.part` ファイルや空の出力 PDF を残さないよう、既存 `ensure_cached_assets` と `src/main.rs` の前段 fail-fast を必ず通す。
- **`docs_site.rs` の日英整合**: `docs/cli.html` と `docs/en/cli.html` の `id` とコマンドブロック、`options` テーブル内の全 `--long-flag` が完全一致しないとガードが落ちる。

## Definition of Done
- [x] 全 BDD シナリオが自動テスト（E2E/統合/単体）として実装されパスしている（実 ONNX 推論テストは `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` opt-in 分離。本環境での実モデル実行は未実施）
- [x] `doc-restoration = "=0.2.0"` が exact pin・既定 feature のみで追加され、`Cargo.lock` にネイティブ推論ランタイムが含まれない
- [x] `--super-res` 未指定時の出力バイト一致と既存機能回帰が維持されている
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` が同期され、`tests/guards/` 全種がパスしている
- [x] `RUSTC_WRAPPER="" make ci` が全緑で完了し、リファクタリング・コードレビューが完了している
