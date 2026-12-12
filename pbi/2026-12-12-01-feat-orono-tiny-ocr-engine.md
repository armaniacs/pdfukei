# PBI: orono-tiny OCR エンジンを追加する

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## ユーザーストーリー

縦書き・横書きが混在する日本語スキャン PDF を扱うユーザーとして、`--ocr-engine orono-tiny` で orono-tiny を選んで OCR したい。なぜなら、縦横混在ページを純 Rust の軽量モデルで処理したいから。

## ビジネス価値

- 縦書き・横書き混在ページの OCR 手段が増える。
- 合計約 22 MB のモデルと純 Rust 推論（`tract`）のため、配布物にネイティブ依存を足さない。
- 測定方法: 縦書き・横書き・混在の各サンプルで、CLI から orono-tiny を選んで透明テキスト層が埋め込まれること。

## BDD受け入れシナリオ

```gherkin
Scenario: orono-tiny を指定して OCR する
  Given orono-tiny のモデルがキャッシュ済みである
  When  --ocr --ocr-engine orono-tiny を付けて縦書きの PDF を処理する
  Then  各出力ページに OCR の透明テキスト層が埋め込まれる
  And   --list-ocr-engines に orono-tiny と variant tiny が表示される

Scenario: モデルが無い状態で初回実行する
  Given orono-tiny のモデルがキャッシュに無い
  When  --ocr --ocr-engine orono-tiny を付けて処理する
  Then  モデル 4 ファイルが取得され SHA-256 が検証されてから OCR が実行される

Scenario: モデルのダイジェストが一致しない
  Given 取得したモデルファイルの SHA-256 がマニフェストと一致しない
  When  --ocr --ocr-engine orono-tiny を付けて処理する
  Then  OCR モデルの準備に失敗した旨のエラーで終了する
  And   破損したファイルはキャッシュに残らない

Scenario: 未対応の variant を指定する
  Given orono-tiny の variant は tiny のみである
  When  --ocr-engine orono-tiny --ocr-model large を指定する
  Then  対応 variant 一覧（tiny）を示すエラーで終了する
  And   GUI のエラー文言に pp-ocrv6 固有の「small / medium」が出ない
```

## 受け入れ基準

- [x] `registry()` に `orono-tiny`（variant `tiny`）が登録され、GUI のドロップダウンにも表示される（list_ocr_engines のテストで確認。GUI 実機は未確認）
- [x] 既定エンジンは `pp-ocrv6` のまま変わらない
- [x] `orono-tiny = "=0.1.1"` の既定 feature（`tract`）のみに依存し、`ort` / `download` を有効にしていない
- [x] `tract-onnx`・`image`・`sha2` が `Cargo.lock` 上で重複バージョンにならない
- [x] `--ocr-model-dir` で指定したディレクトリのモデルを SHA-256 検証のうえ使える（実モデルでの手動実行で確認。CI では PDFUKEI_TEST_ORONO_MODEL_DIR が無いとスキップ）
- [x] `--list-ocr-engines`、README の `--ocr-model` / `--ocr-model-dir` の行、GUI のエラー文言が両エンジンに対応している
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_ocr_engine.rs` に orono-tiny 経路のハッピーパスを追加する。
- 実モデル（約 22 MB）が必要なため、モデルが無い環境ではスキップする。`tests/common_ocr_model.rs` の偽 ONNX フィクスチャは PP-OCRv6 専用で、orono-tiny には流用できない。

### 統合テスト
- `model_store` が 4 ファイルを取得・検証・キャッシュすること（ローカル HTTP サーバーでのダウンロード、ダイジェスト不一致）。
- 固定ダイジェストのずれは、ダミーファイルを `OronoOcr::from_dir` に読ませて `ChecksumMismatch` の `expected` が検出器のダイジェストと一致することを確認するテストと、`orono-tiny = "=0.1.1"` の厳密固定で検出する。
- オンデマンド取得はローカルのテストサーバーで検証している。リリース前に、実バイナリで実サーバーから取得する単発のスモーク実行が別途必要。

### 単体テスト
- `TextLine` から `OcrRawLine` への変換（`quad`・`polygon`・`confidence`、縮退ポリゴン）。
- `warmup_once` が冪等で、引数の寸法を無視すること。
- レジストリの件数と variant の解決。
- `tests/architecture_guard.rs` でネイティブ依存が増えていないこと。

## 実装アプローチ

- Outside-In: E2E の失敗から始め、統合、単体の順に Red-Green-Refactor を回す。
- 変換ロジックは `TextLine` を直接組み立てて単体テストし、実モデルなしでも CI で検証できるようにする。

## 見積もり

8 ポイント（要チームでの見積もり）。`model_store` の一般化を含むため、5 ポイントより大きい。着手時にスパイクで 8 を超えると分かった場合は、「`model_store` の一般化」と「エンジン追加」に分割する。

## 技術的考慮事項

- 依存関係: なし。PBI 02（既定の切り替え）はこの PBI に依存する。
- `model_store` は PP-OCRv6 専用の作りになっている（`OcrModelVariant` が small / medium、`ResolvedModelPaths` が `det_dir` / `rec_dir`）。orono-tiny はフラットな 4 ファイルなので、エンジンごとに資産とパスの形を持てるよう一般化が必要。
- orono-tiny の `from_dir` は読み込み時に自前の公式マニフェストで SHA-256 を検証する。pdfukei 側でも検証すると二重になる。上流のマニフェストや定数を公開 API として使えるか、検証を省略できるか、着手時に確認する。
- 非機能要件: ピュア Rust・ゼロビルド GUI・CLI/GUI のロジック共有の不変条件（`tests/architecture_guard.rs`）を維持する。
- ライセンス: モデル重みは MIT。上流の NOTICE（学習データの来歴、日本国著作権法第 30 条の 4 に関する注記）を、配布物の NOTICE に反映するか確認する。このリポジトリに NOTICE ファイルは無く、モデル重みは同梱せず取得するため、現時点で NOTICE の変更は不要。

## 実装者向け注記

### 現状コードの確認

着手前に次を実行して、未実装であることを確認する。

```bash
grep -rni "orono" src/ gui/src-tauri/src/ tests/ Cargo.toml
```

2026-12-12 時点では該当なし（未実装）。エンジンのレジストリ（`src/ocr/engine.rs`）と選択 UI（CLI の `--ocr-engine`、GUI の `list_ocr_engines`）は実装済みで、登録するだけで選択可能になる。

### 実装手順

1. `tests/e2e_ocr_engine.rs` に orono-tiny 指定の e2e を書き、失敗を確認する。あわせて、エンジンが 1 つ前提の既存アサーション（`--list-ocr-engines` の出力、`available: pp-ocrv6`）と `src/ocr/engine.rs` の `default_build_registers_only_pp_ocrv6` を、2 エンジン前提に直す。
2. `model_store` のテストを書く（4 ファイルの取得、ダイジェスト不一致、`--ocr-model-dir`）。その後 `model_store` をエンジンごとの資産定義に一般化して通す。
3. 変換とウォームアップの単体テストを書く。その後 `src/ocr/engines/orono_tiny.rs` を実装し、`registry()` に登録する。
4. `Cargo.toml` に `orono-tiny = "=0.1.1"` を追加する。`architecture_guard` と `Cargo.lock` の重複バージョンを確認する。
5. GUI の variant エラーが `UnsupportedOcrModel`（エンジンが返す対応 variant 一覧つき）で報告され、`InvalidOcrModel` の文言（small / medium）に到達しないことを、`gui/src-tauri/src/main.rs` のテストで固定する。
6. README のオプション表と CHANGELOG を更新する（`tests/cli_help_parity.rs`）。

### 落とし穴

- Hugging Face のリビジョンは固定する。
- 検出器は 1024x1024 固定入力のため、`warmup_once` の寸法引数は使わない。
- `tract` の初回実行は遅い（上流の実測で約 1.2 秒のロードと約 2.4 秒/頁）。ウォームアップを初回ページ前に行う。
- ルビが独立した細い縦書き行として検出されることがある。今回はフィルタしない。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] README と CHANGELOG を更新済み
- [ ] `make ci` が通る
