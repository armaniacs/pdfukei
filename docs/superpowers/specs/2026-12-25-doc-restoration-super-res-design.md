# `doc-restoration = "=0.2.0"` 2x 超解像＋紙地白化 導入設計書

作成日: 2026-12-25
ステータス: **設計承認済み・実装 PBI 分割済み（`pdfukei` 0.10.0 以降）**
親構想 PBI: [2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md](../../../pbi/archive/2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md)
実装 PBI（垂直スライス）:
- Slice 1（Core + モデルストア + CLI）: [2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md](../../../pbi/archive/2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md)（DONE）
- Slice 2（GUI + After プレビュー + 同梱）: [2026-12-25-02-feat-gui-super-res-toggle-and-bundle.md](../../../pbi/archive/2026-12-25-02-feat-gui-super-res-toggle-and-bundle.md)（DONE）

---

## 1. 背景・目的・スコープ

独立公開クレート `doc-restoration = "=0.2.0"`（純 Rust `tract-onnx = "=0.23.11"`、ライセンス `MIT OR Apache-2.0`）を `pdfukei` に opt-in 機能として導入し、低解像度・ぼやけたスキャン PDF の文字視認性を 2x 超解像＋印刷向け紙地白化（`BackgroundPolicy::WhitenPaper`）で改善する。

### 対象スコープ
- **2x 超解像の ON/OFF**: 既定モデル `text-first-2x-t128-v0.1.0` を用いた文字優先＋図版保護 2x 超解像
- **印刷向け紙地白化の既定有効化**: `doc-restoration 0.2.0` 既定の `BackgroundPolicy::WhitenPaper` を有効にし、既存 `--whiten` 併用時は二重白化を回避
- **4 層モデル解決＋GUI 同梱**: `orono-tiny` と同型の解決順序（明示パス → 環境変数 → GUI 同梱 → OS キャッシュ）で扱い、GUI パッケージのみ約 567 KB の公式モデルを同梱
- **CLI・GUI・After プレビューの一貫提供**: CLI は `--super-res` / `--super-res-model-dir`、GUI は「スキャン清書」トップレベルの ON/OFF トグル（`opt-clean-super-res`）と表示ページ限定 After プレビューを提供
- **既存不変条件の完全維持**: 未指定時の出力 PDF バイト一致（`I1`）、純 Rust・ネイティブ推論ランタイム禁止（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI-first（`I6`）、ネットワーク境界（`I7`）

### 非目標（スコープ外）
- 1x 復元モデルや `text-first-2x-t256-v0.1.0` の切替 UI・CLI モデル ID 指定
- `BackgroundPolicy::WhitenPaper` を個別に OFF にする専用トグルや CLI フラグ
- `ort` / `ort-sys` / `onnxruntime` 等のネイティブ推論ランタイム導入
- CLI 単体配布アーカイブおよび crates.io tarball への ONNX モデル同梱
- 推論ロジック・前処理・保護マスク・マニフェスト検証の `pdfukei` 側での再実装
- `CleanSummaryDto` / `CleanPageDto` の既存 `--dry-run --format json` スキーマ変更

---

## 2. 採用アーキテクチャ

### 採用: 案 C — Layer 2 単一パス統合 ＋ 事前解決バックエンド注入（ハイブリッド）

| 案 | 概要 | 採否と理由 |
| --- | --- | --- |
| 案 A: Layer 2 内部完結型 | `apply_layer2_pages` 内でモデル解決〜推論まで完結 | 不採用。`split_pdf_bytes` 内にネットワーク通信・モデル I/O が暗黙混入し、fail-fast・進捗通知・オフラインテスト差し替えが難しい |
| 案 B: 独立ポストパス | `pipeline.rs` で分割後 PDF を再ラスタライズして超解像 | 不採用。`--dewarp` / `--clean-mode` 併用時に二重ラスタライズ・JPEG 二重劣化が起き、ページスキップと After プレビューも二重実装になる |
| **案 C: ハイブリッド（採用）** | 画像変換は Layer 2 単一パスに統合し、モデル解決・SHA-256 検証・初回取得・`warmup` は前段で実行して `SuperResBackend` トレイトで注入 | **採用**。1 回ラスタライズ・1 回エンコードで品質劣化を防ぎつつ、PDF 処理前の fail-fast、GUI のモデル取得/ページ進捗通知、モック注入による高速・オフライン CI を両立できる |

---

## 3. 依存関係・モデルストア・薄いアダプタ

### 3.1 `Cargo.toml` 依存とビルド設定
- `doc-restoration = "=0.2.0"` を exact pin・既定 feature のみ（`tract` -> `tract-onnx = "=0.23.11"`、`download` feature は未使用）で追加する。
- `orono-tiny = "=0.2.6"` および `pure-onnx-ocr = "0.3.2"` と同じ `tract-onnx 0.23.11` 系列であり、ネイティブ推論ランタイム（`ort` / `ort-sys` / `onnxruntime`）を含まない。
- `[profile.dev.package.doc-restoration] opt-level = 2` を追加し、dev/test ビルドでの推論・前処理劣化を防ぐ。
- `tests/guards/architecture_guard.rs` で `doc-restoration` が exact pin・既定 feature のみ・ネイティブランタイム非混入であることを維持・強制する。

### 3.2 公式 2x モデル資産（リリース `v0.1.0`・クレート `0.2.0` 完全互換）

| 項目 | 値 |
| --- | --- |
| `id` | `text-first-2x-t128-v0.1.0` |
| `filename` | `doc-restoration-2x-textfirst-t128-v0.1.0.onnx` |
| `scale` | `ScaleMode::X2` |
| `tile_size` / `overlap` | `128` / `16` |
| `opset` | `17` |
| `size_bytes` | `567351`（約 567 KB） |
| `sha256` | `65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3` |
| `license` | `MIT OR Apache-2.0` |
| `recommended_region` | `text-first` |
| `base_url` | `https://github.com/armaniacs/doc-restoration-rs/releases/download/v0.1.0` |
| `url` | `https://github.com/armaniacs/doc-restoration-rs/releases/download/v0.1.0/doc-restoration-2x-textfirst-t128-v0.1.0.onnx` |

定数は `doc_restoration::ModelManifest::official()` と完全一致することを単体テストおよび `tests/guards/model_manifest_parity.rs` で強制する。

### 3.3 モデルストア（新規 `src/clean/super_res_model_store.rs`）

`src/ocr/model_store.rs` の共通ヘルパ（`resolve_tiered_source` / `ensure_cached_assets` / `ModelDownloadProgress`）を再利用し、重複実装なしで以下の 4 層解決を行う。

1. 明示 `--super-res-model-dir`（strict: 欠落・破損・サイズ/SHA-256 不一致時はフォールバックせず即エラー）
2. 環境変数 `PDFUKEI_SUPER_RES_MODEL_DIR`（strict）
3. GUI 同梱ディレクトリ `restoration-models/doc-restoration`（macOS `.app/Contents/Resources/` または実行ファイル横）
4. OS 標準ユーザーキャッシュ `restoration-models/doc-restoration`（初回のみ固定 GitHub Release URL から `.part` へ取得し、SHA-256 検証後に原子リネーム。検証失敗時は一時ファイル・最終ファイルを残さず削除）

環境変数とオフライン規則:
- `PDFUKEI_SUPER_RES_MODEL_DIR`: 明示ディレクトリ指定（CLI フラグ未指定時）
- `PDFUKEI_SUPER_RES_MODEL_BASE_URL`: ダウンロードベース URL の差し替え（ミラーおよびテスト用）
- `PDFUKEI_SUPER_RES_OFFLINE=1` または `PDFUKEI_OCR_OFFLINE=1`: ダウンロードを禁止し、ローカル未配置時は明示エラーを返却
- `tests/guards/architecture_guard.rs` の `allowed_network_files` に `src/clean/super_res_model_store.rs` を明示登録し、それ以外からの通信を禁止する（`I7`）。

### 3.4 薄いアダプタとエラー型（新規 `src/clean/super_res.rs`・`src/error.rs`）

- `SuperResBackend` トレイト: `upscale_2x_rgb(&self, rgb: &[u8], width: usize, height: usize, protect_figures: bool) -> Result<(Vec<u8>, usize, usize)>`
  - Layer 2 から推論実装を切り離し、通常 CI では高速・完全オフラインのモック実装を注入できるようにする。
- `DocRestorationBackend`（本番実装）:
  - `ModelManifest::official()?` → `manifest.get("text-first-2x-t128-v0.1.0")` → `entry.to_model_spec_in_dir(dir)?`（ネットワーク通信なしで `min_crate_version`・パストラバーサル拒否・ファイル存在・サイズ完全一致・SHA-256 完全一致を検証）
  - `Restorer::new(RestorerConfig { threads: 0, use_plan_cache: true, ..RestorerConfig::default() })?` と `restorer.warmup(&spec)?` を初期化時に実行する。
  - `RestoreRequest::new(ScaleMode::X2, RestorationMethod::OnnxModel(spec), region)` を使用する（`doc-restoration 0.2.0` 既定により `BackgroundPolicy::WhitenPaper` が有効）。
  - `region` は `protect_figures == true` のとき `RegionPolicy::TextPrioritized(TextRegionConfig::default())`、`false`（`--no-protect-figures`）のとき `RegionPolicy::FullPage` を渡す。
- プロセス内キャッシュ: 解決済みディレクトリをキーに `Arc<DocRestorationBackend>` をキャッシュし、After プレビューのページ切替やバッチ内の複数ファイル処理でモデル再ロード・再 `warmup` を繰り返さない。
- エラー型（`src/error.rs`）:
  - `PdfukeiError::SuperResModel(String)`: モデル解決・欠落・破損・サイズ/SHA-256 不一致・オフライン・バージョン不整合
  - `PdfukeiError::SuperResInference(String)`: 初期化・推論・出力寸法検証失敗
  - `gui/src-tauri/src/main.rs` の `format_gui_error` は網羅 `match` のため、Slice 1 で両バリアントの日本語メッセージを追加してワークスペースビルドを緑に保つ。

---

## 4. Layer 2 パイプライン統合・解像度予算・既存清書との相互作用

### 4.1 `CleanOptions` 拡張（`src/clean/mod.rs`）
- 追加フィールド:
  - `pub super_res: bool`（既定 `false`）
  - `pub super_res_model_dir: Option<PathBuf>`（既定 `None`）
- `is_layer2_enabled()` および `page_needs_layer2_without_dewarp(out_num)` に `self.super_res` を組み込む。
- 既存の `--no-clean-pages` および `--clean-mode-pages P:off` は従来どおり優先され、除外ページは超解像せず無劣化のまま保持する。
- `super_res == false` のときはモデル解決も Layer 2 発動も行わず、既存出力と完全バイト一致する（`I1`）。
- 網羅 `fingerprint()` に `super_res` を含める。`CleanSummaryDto` / `CleanPageDto` の既存 `--dry-run --format json` スキーマには新規キーを追加せず不変とする。

### 4.2 2x 解像度予算と物理寸法維持（`src/clean/enhance.rs`）
- `ScaleMode::X2` で縦横ピクセルが 2 倍になるため、超解像適用ページの `hayro` レンダリング目標 DPI は **`clean.dpi / 2.0`（既定 150 DPI → 出力 300 DPI）** とする。
- 推定 `native_dpi` が判明している場合は `requested_in_dpi.min(native_dpi * 1.15)`（下限 `36.0` DPI）にクランプし、低解像度スキャンを `hayro` で先にぼやけ拡大してから 2x 処理する無駄を防ぐ。
- 入力長辺上限は `MAX_RENDER_LONG_SIDE_PX / 2.0 = 2100.0 px`（`--dewarp` 後の寸法にも同一上限を適用）とし、2x 出力が既存の `4200 px` 上限を超えないようにする。
- ページ置換時は既存の `replace_page_with_image(doc, page_id, disp_w, disp_h, &encoded)` で元ページの物理寸法（`MediaBox` pt）を維持したまま 2 倍画素を埋め込むため、A4 等の物理サイズを変えず実効 DPI を 2 倍にする。

### 4.3 単一パス内の処理順と併用規則
```text
hayro レンダリング（1/2 DPI・長辺 <= 2100px）
  → [任意] --dewarp ＋ post-dewarp Layer 1（長辺 <= 2100px）
  → --super-res 2x（BackgroundPolicy::WhitenPaper ＋ 図版保護連動）
  → [任意] --darken-ink（--whiten 併用時でも whiten_rgb_* はスキップ）
  → [任意] --enhance-text
  → [任意] --despeckle
  → --clean-mode（auto / gray / mono）単一エンコード・物理寸法維持で置換
```

- **二重白化回避**: `super_res == true` のときは `doc-restoration 0.2.0` の `BackgroundPolicy::WhitenPaper` が紙地白化を担うため、既存の `whiten_rgb_*` パスは実行しない（`--whiten --darken-ink` 併用時は `darken_ink` 単独パスのみ適用）。
- **図版保護連動**: `--no-protect-figures` OFF（既定・保護あり）→ `RegionPolicy::TextPrioritized(TextRegionConfig::default())`、ON → `RegionPolicy::FullPage`。
- **事前解決バックエンド注入**: `split_pdf_bytes_with_cancel_and_super_res` / `apply_layer2_pages` が `Option<&dyn SuperResBackend>` と任意のページ進捗コールバックを受け取る形にする。既存シグネチャ（`split_pdf_bytes` 等）は `None` 渡しラッパとして互換維持し、CLI/GUI 本実行では PDF 処理前にモデル解決・検証（fail-fast）を行う。

---

## 5. CLI・GUI・プレビュー・パッケージ同梱

### 5.1 CLI 契約（`src/cli.rs`・`src/main.rs`）
- `--super-res`: オプトインの Layer 2 2x 超解像＋紙地白化（`doc-restoration` `text-first-2x-t128-v0.1.0`、物理寸法維持、再エンコード）。既定 `false`。
- `--super-res-model-dir <DIR>`: モデルディレクトリの明示指定（`PDFUKEI_SUPER_RES_MODEL_DIR`・同梱・キャッシュより優先、不正時はフォールバックせず即エラー）。
- `--no-protect-figures`: ヘルプ文言に `--super-res` を追記。
- `--dry-run`: 書き出しなし・既存 JSON 契約不変。`--super-res` 指定時はモデル解決・検証を前段で実行し、不備があれば非ゼロ終了で即時エラーを返す。
- 出力先ガード（入力と同一禁止・既存出力は `--force` なし拒否）および原子的保存により、失敗時に出力 PDF・一時ファイルを残さない。

### 5.2 GUI 設計（`gui/dist/`・`gui/src-tauri/`）
- **UI 配置**: `gui/dist/index.html` の `#scan-cleanup-section` トップレベル（`opt-clean-dewarp` 直下、`#clean-advanced-options` 直前）にチェックボックス `id="opt-clean-super-res"`（「超解像で文字をくっきりさせる（2x・背景白化）」、既定 OFF）を配置する。背景白化の個別 OFF トグルは追加しない。
- **設定 SSOT**: `gui/dist/settings.js` の `CLEAN_OPTION_FIELDS` に `superRes`（既定 `false`、`domId: "opt-clean-super-res"`、`cliFlag: "--super-res"`）を登録し、旧設定 JSON 補完・DOM 同期・変更検知・CLI 引数変換を自動連動させる。`protectFigures.enabledWhen` に `c.superRes` を加える。
- **バックエンド変換**: `gui/src-tauri/src/main.rs` の `GuiCleanOptions` に `super_res: bool`（`#[serde(default)]`）を追加し、コア `CleanOptions` へ渡す。
- **After プレビュー**: 既存 `render_cleaned_pages_preview_png` → `apply_layer2_preview_pages` 経路で表示中ページだけを超解像・描画する。プロセス内 `Arc<DocRestorationBackend>` キャッシュにより 2 ページ目以降はモデル再ロードなしで応答する。
- **投機実行回避**: `schedule_speculative_impl` および `run_local_speculative_stage`（`src/speculative.rs`）で `clean.super_res == true` の場合はバックグラウンド全頁投機実行をスキップし、CPU 占有や意図しない通信を防ぐ。
- **進捗通知**: `gui/src-tauri/src/batch.rs` の既存 `ProgressEvent` を用い、初回モデル取得時のみ `stage: "model"`（`model_download_units` 相当）、処理中はページ単位の `page_done` / `page_total` を通知する。
- **エラー日本語化**: `format_gui_error` の `SuperResModel` / `SuperResInference` を日本語メッセージへ変換し、エラー時は途中出力を残さない。

### 5.3 GUI パッケージ同梱（約 567 KB・CLI/crates.io 非同梱）
- 新規マニフェスト `scripts/restoration-models-doc-restoration.json`:
  - `root_subdir`: `"restoration-models"`
  - `target_subdir`: `"doc-restoration"`
  - `base_url`: `"https://github.com/armaniacs/doc-restoration-rs/releases/download/v0.1.0"`
  - `assets`: `doc-restoration-2x-textfirst-t128-v0.1.0.onnx`（SHA-256 固定）
- `scripts/stage-ocr-models.py`: マニフェストの任意フィールド `root_subdir`（既定 `"ocr-models"`）を参照するよう最小拡張し、既存 `orono-tiny` テストと完全互換を保つ。
- `scripts/build-macos-app.sh` / `.github/workflows/release.yml`（macOS / Windows GUI ビルドのみ）: `--manifest scripts/restoration-models-doc-restoration.json` を追加実行する。CLI アーカイブおよび crates.io tarball（`Cargo.toml` の `exclude`）には同梱しない。
- `scripts/e2e-gui.sh`: `.app/Contents/Resources/restoration-models/doc-restoration/doc-restoration-2x-textfirst-t128-v0.1.0.onnx` の存在検証を追加する。

---

## 6. テスト・ガード・ドキュメント同期・垂直 PBI 分割

### テストとガード
- **単体テスト（高速・オフライン）**:
  - `src/clean/super_res_model_store.rs`: `ModelManifest::official()` 一致、4 層優先順位、明示パス不備時の非フォールバック、SHA-256 不一致時の残骸なし失敗、オフラインエラー、モック HTTP サーバでのダウンロードと進捗、キャッシュヒット無通信
  - `src/clean/super_res.rs` / `src/clean/mod.rs` / `src/clean/enhance.rs`: モック `SuperResBackend` 注入による 2x 埋め込み・`MediaBox` pt 維持・DPI 予算（1/2・`native_dpi` 上限・長辺 2100px 上限）・`--whiten` 二重白化スキップ・`--no-protect-figures` 連動・ページ除外・`--clean-mode gray|mono` 併用・キャンセル・`fingerprint()` 変化
  - GUI: `GuiCleanOptions` 後方互換、`format_gui_error` 日本語化、`super_res = true` 時の投機実行スキップ、`gui/tests/{settings,clean_controls}.test.mjs`
  - Python: `scripts/tests/test_stage_ocr_models.py` の `root_subdir` 対応・新マニフェスト検証
- **統合テスト・E2E・ガード**:
  - `--super-res` 未指定時の出力 PDF バイト一致・既存 `--enhance-text` / `--whiten` / `--ocr` / `--ocr-sidecar` 回帰不変
  - 欠落・破損・改ざんモデルでの非ゼロ終了と出力残骸なし、`--force` 上書きガード、`--dry-run` 非書き出し・JSON 契約不変
  - `tests/guards/architecture_guard.rs`（exact pin・既定 feature のみ・ネイティブランタイム非混入・`allowed_network_files`）
  - `tests/guards/model_manifest_parity.rs`（JSON マニフェスト × `super_res_model_store.rs` 定数 × `ModelManifest::official()` の三者一致）
  - `tests/guards/cli_help_parity.rs` / `tests/guards/docs_site.rs`（`README.md`・`docs/cli.html`・`docs/en/cli.html`・`docs/guide.html`・`docs/en/guide.html` 日英 `id` 一致）
- **実モデル opt-in テスト**: `PDFUKEI_REAL_SUPER_RES_MODEL_DIR` 指定時のみ実 ONNX モデルで合成ぼけ PDF の 2x 復元を検証し、通常 CI はオフライン・高速に保つ。

### 垂直スライス PBI マップ

| 順番 | PBI | 見積 | 主な価値と検証 |
| --- | --- | ---: | --- |
| 01 | [2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md](../../../pbi/archive/2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md) | 5 SP | `doc-restoration = "=0.2.0"` 依存、4 層モデルストア、薄いアダプタ、Layer 2 単一パス統合、CLI `--super-res` / `--super-res-model-dir`、ガード・CLI ドキュメント同期、`RUSTC_WRAPPER="" make ci`（DONE） |
| 02 | [2026-12-25-02-feat-gui-super-res-toggle-and-bundle.md](../../../pbi/archive/2026-12-25-02-feat-gui-super-res-toggle-and-bundle.md) | 3 SP | GUI トップレベル `opt-clean-super-res` トグル、After プレビュー表示ページ反映、投機実行スキップ、進捗/日本語エラー、567 KB モデル同梱、日英ガイド・`CHANGELOG.md`、`RUSTC_WRAPPER="" make ci` + `make e2e-app`（DONE） |

既存 [PBI-26](../../../pbi/archive/2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md) は `doc-restoration` 公開前の構想・受け入れ基準の記録として保持し、実装はこの 2 本の垂直 PBI で進める。
