# PBI: GUI 超解像 ON/OFF トグル・After プレビュー・進捗表示・567 KB モデル同梱

> ステータス: **DONE（2026-12-25・`pdfukei` 0.10.0 向け Slice 2 / 2 完了・アーカイブ済み・依存: [Slice 1](2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md) DONE）**
> 設計書: [2026-12-25-doc-restoration-super-res-design.md](../../docs/superpowers/specs/2026-12-25-doc-restoration-super-res-design.md)
> 親構想 PBI: [2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md](../2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md)

## ユーザーストーリー
`pdfukei` デスクトップ GUI の利用者として、「スキャン清書」パネルの ON/OFF トグルひとつで 2x 超解像＋背景白化を切り替え、処理前に表示ページで仕上がりをプレビューし、追加ダウンロード待ちなしですぐに変換を実行したい、なぜなら CLI やモデル配置を意識せずに、低解像度・ぼやけたスキャンの文字をくっきり読みやすくしたいから

## 優先度
- 順位: 02 / 02（Slice 1 完了後に着手）
- RICE 目安: 7.20（Reach=8 / Impact=3.0 / Confidence=0.90 / Effort=3.0）
- 根拠: Slice 1 で整備されたコア・4 層モデルストア・CLI 契約をそのまま共有しつつ、約 567 KB の軽量公式モデルを GUI パッケージに同梱することで、ゼロ設定・オフライン即利用とプレビュー体験を完結させる（`I4` / `I5` / `I6` 遵守）

## ビジネス価値
- GUI 利用者が「スキャン清書」トップレベルのチェックボックス 1 つで 2x 超解像＋紙地白化を有効化でき、After プレビューで表示ページの効果を事前確認してから一括変換できる
- 投機実行スキップにより、トグル ON 時にバックグラウンド全頁推論で CPU を占有したり意図しない通信を発生させたりしない
- 測定方法: JS `node --test`・Rust GUI 単体テスト・Python ステージングテスト・`tests/guards/model_manifest_parity.rs`・`tests/guards/docs_site.rs`・`RUSTC_WRAPPER="" make ci`・`make e2e-app` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: スキャン清書トップレベルの ON/OFF トグルで設定保存・後方互換・図版保護連動が機能する
  Given 旧バージョン（`superRes` キーなし）の GUI 設定 JSON が保存されている
  When  GUI を起動して「超解像で文字をくっきりさせる（2x・背景白化）」を ON にする
  Then  初期状態は後方互換で OFF として読み込まれ、ON 変更後は設定に保存され CLI 変換結果に `--super-res` が含まれる
  And   「写真・図を保護する」コントロールが有効化され、既存の個別背景白化トグルは増えない

Scenario: 超解像 ON 時は After プレビューが表示ページだけを更新し、バックグラウンド投機実行はスキップされる
  Given PDF を GUI で開き「超解像で文字をくっきりさせる（2x・背景白化）」を ON にしている
  When  After プレビューの表示ページを描画する
  Then  表示中ページのみが超解像パイプライン経由で描画され、2 ページ目以降はプロセス内キャッシュによりモデル再ロードなしで応答する
  And   バックグラウンドの投機実行（`schedule_speculative_impl` / `run_local_speculative_stage`）は全頁推論を行わずスキップされる

Scenario: 同梱 567 KB モデルでオフラインのまま一括変換と進捗通知が完了する
  Given GUI パッケージの `restoration-models/doc-restoration/` に SHA-256 検証済みモデルが同梱されている
  When  ネットワーク無効状態で超解像 ON のバッチ変換を実行する
  Then  外部ダウンロードを発生させずに変換が完了し、進捗イベントでページ単位の `page_done` / `page_total`（未同梱初回取得時のみ `stage: "model"`）が通知される
  And   CLI 単体配布アーカイブおよび crates.io tarball には ONNX モデルが含まれない

Scenario: モデル欠落・破損・推論失敗時は日本語エラーが表示され途中出力が残らない
  Given 同梱モデルが欠落・破損・SHA-256 不一致、または推論が失敗する状態である
  When  GUI から超解像 ON でバッチ変換を実行する
  Then  `format_gui_error` を通じた日本語のエラーメッセージが表示される
  And   出力先ディレクトリに不完全な PDF や一時ファイルが残らない
```

## 受け入れ基準
- [x] **GUI トグル・設定 SSOT・バックエンド変換**:
  - `gui/dist/index.html` の `#scan-cleanup-section` トップレベル（`opt-clean-dewarp` 直下、`#clean-advanced-options` 直前）にチェックボックス `id="opt-clean-super-res"`（「超解像で文字をくっきりさせる（2x・背景白化）」、既定 OFF）を配置する
  - `gui/dist/settings.js` の `CLEAN_OPTION_FIELDS` に `superRes`（既定 `false`、`domId: "opt-clean-super-res"`、`cliFlag: "--super-res"`）を追加し、`protectFigures.enabledWhen` に `c.superRes` を組み込む
  - `gui/src-tauri/src/main.rs` の `GuiCleanOptions` に `super_res: bool`（`#[serde(default)]`）を追加し、コア `CleanOptions` へ変換する
- [x] **After プレビュー・投機実行スキップ・進捗・エラー**:
  - 既存の `render_cleaned_pages_preview_png` → `apply_layer2_preview_pages` 経路で、表示ページのみに超解像を適用して After プレビューを描画する（プロセス内 `Arc<DocRestorationBackend>` キャッシュ再利用）
  - `schedule_speculative_impl`（`gui/src-tauri/src/main.rs`）および `run_local_speculative_stage`（`src/speculative.rs`）で `clean.super_res == true` のときバックグラウンド全頁投機実行をスキップする
  - `gui/src-tauri/src/batch.rs` で、初回モデル取得時のみ `stage: "model"` の進捗、処理中はページ単位の `page_done` / `page_total` を既存 `ProgressEvent` で通知する
  - `format_gui_error` の `SuperResModel` / `SuperResInference` 日本語エラーメッセージと、失敗時に途中出力を残さない挙動をテストで検証する
- [x] **567 KB モデル同梱ステージング・パリティガード**:
  - `scripts/restoration-models-doc-restoration.json`（`root_subdir: "restoration-models"`, `target_subdir: "doc-restoration"`, Release `v0.1.0` 固定 URL・SHA-256 `65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3`）を追加する
  - `scripts/stage-ocr-models.py` が任意フィールド `root_subdir`（既定 `"ocr-models"`）を参照するよう最小拡張し、既存 `orono-tiny` ステージング挙動を維持する
  - `scripts/build-macos-app.sh` および `.github/workflows/release.yml`（macOS / Windows GUI ビルドのみ）で `--manifest scripts/restoration-models-doc-restoration.json` を追加実行する（CLI アーカイブおよび crates.io tarball には同梱しない）
  - `scripts/e2e-gui.sh` に `.app/Contents/Resources/restoration-models/doc-restoration/doc-restoration-2x-textfirst-t128-v0.1.0.onnx` の存在検証を追加する
  - `tests/guards/model_manifest_parity.rs` を拡張し、`scripts/restoration-models-doc-restoration.json` × `src/clean/super_res_model_store.rs` 定数 × `doc_restoration::ModelManifest::official()` の三者一致を強制する
- [x] **ドキュメント・総合検証**:
  - `docs/guide.html` / `docs/en/guide.html`（日英 `id` 一致）、`CHANGELOG.md`（必要に応じ `README.md` のモデル配布・ライセンス表記）を更新し、`tests/guards/docs_site.rs` を通す
  - `RUSTC_WRAPPER="" make ci` および `make e2e-app` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（`scripts/e2e-gui.sh`）:
  - リリース `.app` バンドル内に `restoration-models/doc-restoration/doc-restoration-2x-textfirst-t128-v0.1.0.onnx` が同梱され、GUI バイナリと共存して起動・整合チェックを通ること
- バッチ実行 E2E / 統合（モックまたはローカルモデル）:
  - モデル欠落・破損・SHA-256 不一致時に日本語エラーが返り、出力 PDF・一時ファイルが残らないこと

### 統合テスト
- `tests/guards/model_manifest_parity.rs`:
  - `scripts/restoration-models-doc-restoration.json`・`src/clean/super_res_model_store.rs`・`ModelManifest::official()` の URL/リビジョン/subdir/ファイル名/SHA-256 三者一致
- `gui/src-tauri/src/main.rs`（Rust GUI バックエンドテスト）:
  - `super_res = true` で `schedule_speculative_impl` および `run_local_speculative_stage` が投機実行をスキップすること
  - After プレビューが `render_cleaned_pages_preview_impl` 経由で表示ページだけを処理すること（モックバックエンド等）
  - `format_gui_error` が `SuperResModel` / `SuperResInference` を日本語で返すこと
- `tests/guards/docs_site.rs`: 日英 `guide.html` の `id`・リンク整合

### 単体テスト
- `gui/tests/settings.test.mjs` / `gui/tests/clean_controls.test.mjs`:
  - 旧設定 JSON（`superRes` 欠落）が `false` で補完されること
  - `superRes` のサニタイズ・`isCleanOptionsModified`・`cleanOptionsToCliArgs`（`--super-res` 出力）・`protectFigures` 有効化条件連動
- `gui/src-tauri/src/main.rs`:
  - `GuiCleanOptions` の旧 JSON デシリアライズ（`super_res = false`）と `to_core()` 変換パリティ
- `scripts/tests/test_stage_ocr_models.py`:
  - `root_subdir` 省略時の既定 `"ocr-models"` 後方互換、`root_subdir: "restoration-models"` でのステージング、`scripts/restoration-models-doc-restoration.json` のスキーマ検証・SHA-256 不一致拒否

## 実装アプローチ
- **Outside-In**: まず「`superRes` の設定補完・CLI 引数変換」「`super_res = true` の投機スキップ」「マニフェスト三者一致ガード」「ステージング `root_subdir` テスト」の失敗テストを先に書く
- **Red-Green-Refactor**: `gui/dist/settings.js` の SSOT 定義を軸に `index.html`・`GuiCleanOptions`・投機スキップ・`batch.rs` 進捗・ステージング/ワークフロー・ドキュメントを最小変更で接続し、ゼロビルド構成（`I4`）を保つ
- **互換性優先**: 既存の `orono-tiny` 同梱フローと設定 JSON・After プレビューの通常経路を壊さない

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: Slice 1（[2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md](2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md)）で導入する `CleanOptions::super_res`、`super_res_model_store`、`PdfukeiError::{SuperResModel, SuperResInference}` に依存。
- **テスタビリティ**: Tauri `AppHandle` 非依存の `batch.rs` / `preview.rs` / `settings.js` / `scripts/tests/` で全契約を単体・統合テスト可能。
- **非機能要件**:
  - ゼロビルド GUI（`I4`）を維持し、`package.json`・バンドラを `gui/` に持ち込まない。
  - 同梱増分は約 567 KB のみ（`MIT OR Apache-2.0`）。CLI 単体アーカイブ・crates.io tarball へは絶対に含めない。
  - 投機実行スキップにより、トグル ON 時の不要な CPU 負荷・ネットワーク取得を防ぐ。

## 実装者向け注記

### 現状コードの確認
2026-12-25 フェーズ 0 確認済み:
```bash
grep -rn "doc_restoration\|doc-restoration\|super_res\|super-res\|restoration-models" Cargo.toml src/ gui/ scripts/
```
- 上記検索結果は 0 件（未実装）。
- 既存配線箇所:
  - `gui/dist/index.html`: `#scan-cleanup-section` の `opt-clean-dewarp` 直下・`#clean-advanced-options` 直前
  - `gui/dist/settings.js`: `CLEAN_OPTION_FIELDS`（DOM 同期・検証・変更検知・CLI 引数変換・`protectFigures.enabledWhen` の SSOT）
  - `gui/src-tauri/src/main.rs`: `GuiCleanOptions`, `schedule_speculative_impl`, `format_gui_error`
  - `src/speculative.rs`: `run_local_speculative_stage`
  - `gui/src-tauri/src/batch.rs`: `ProgressEvent`, `compute_progress_percent`
  - `scripts/stage-ocr-models.py` / `scripts/tests/test_stage_ocr_models.py` / `scripts/build-macos-app.sh` / `.github/workflows/release.yml` / `scripts/e2e-gui.sh`
  - `tests/guards/model_manifest_parity.rs`

### 実装手順（Outside-In 縦スライス順）
1. **失敗テスト先行**: `gui/tests/{settings,clean_controls}.test.mjs`、`GuiCleanOptions` デシリアライズテスト、`super_res = true` 時の投機実行スキップテスト、`scripts/tests/test_stage_ocr_models.py`（`root_subdir`）、`tests/guards/model_manifest_parity.rs`（三者一致）を追加して失敗を確認する。
2. **UI・設定・バックエンド配線**: `gui/dist/settings.js`（`CLEAN_OPTION_FIELDS` + `protectFigures.enabledWhen`）・`gui/dist/index.html`（`opt-clean-super-res`）・`gui/src-tauri/src/main.rs`（`GuiCleanOptions` + `schedule_speculative_impl` スキップ）・`src/speculative.rs`（`run_local_speculative_stage` スキップ）・`gui/src-tauri/src/batch.rs`（モデル/ページ進捗）を実装して緑にする。
3. **567 KB モデル同梱配線**: `scripts/restoration-models-doc-restoration.json` を追加し、`scripts/stage-ocr-models.py`（任意 `root_subdir`）・`scripts/build-macos-app.sh`・`.github/workflows/release.yml`（macOS/Windows GUI のみ）・`scripts/e2e-gui.sh` を更新して Python テスト・マニフェストガードを緑にする。
4. **ガイド同期と総合検証**: `docs/guide.html` / `docs/en/guide.html`（日英 `id` 一致）・`CHANGELOG.md`（必要に応じ `README.md`）を更新し、`RUSTC_WRAPPER="" make ci` と `make e2e-app` を実行する。

### 落とし穴
- **投機実行による CPU 占有・暗黙通信**: `schedule_speculative_impl` だけでなくコア側の `run_local_speculative_stage` でも `clean.super_res == true` をスキップしないと、別経路からバックグラウンド全頁超解像が走る恐れがある。
- **`protectFigures` 連動漏れ**: `CLEAN_OPTION_FIELDS` の `protectFigures.enabledWhen` に `c.superRes` を入れ忘れると、超解像単独 ON 時に「写真・図を保護する」チェックボックスが無効のまま見える。
- **`scripts/stage-ocr-models.py` の既存互換**: `root_subdir` は必ず `spec.get("root_subdir", "ocr-models")` として既定値を保ち、`scripts/ocr-models-orono-tiny.json` や既存テストを壊さない。
- **CLI アーカイブへのモデル混入**: `.github/workflows/release.yml` でステージングを実行するのは GUI ビルド工程のみとし、CLI 用 tar.gz/zip および crates.io tarball（`Cargo.toml` の `exclude`）に含めない。
- **日英 `guide.html` の `id` 不一致**: 新規セクションや見出しに `id` を付ける場合は `docs/guide.html` と `docs/en/guide.html` で完全に一致させないと `tests/guards/docs_site.rs` が失敗する。
- **余計なトグル追加の回避**: 印刷向け背景白化（`WhitenPaper`）の個別 OFF チェックボックスは設計上スコープ外。GUI は ON/OFF チェックボックス 1 つに保つ。

## Definition of Done
- [x] 全 BDD シナリオが自動テスト（JS/Rust/Python/E2E/ガード）として実装されパスしている（実 ONNX モデルでの GUI ウィンドウ目視・After プレビュー手動操作は未実施。`.app` への実モデル同梱検証とバッチ欠落エラー/進捗/投機スキップ/設定・マニフェストガードは自動検証済み）
- [x] GUI「スキャン清書」トップレベルの `opt-clean-super-res` トグル・設定保存・後方互換・After プレビュー・投機スキップ・進捗・日本語エラーが動作する（`src/clean/enhance.rs` 経由の `resolve_cached_backend` 共有、`schedule_speculative_impl` / `run_local_speculative_stage` スキップ、`batch.rs` の `stage: "model"` / `page_done`・`page_total` 進捗を配線済み）
- [x] macOS `.app` および Windows GUI リリースワークフローで 567 KB モデルが SHA-256 検証付きで同梱され、CLI アーカイブ・crates.io tarball には含まれない
- [x] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` が同期され、`RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である
- [x] リファクタリング・コードレビューが完了している
