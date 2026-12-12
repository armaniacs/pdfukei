# orono-tiny OCR エンジン 設計

## 目的

[orono-tiny](https://crates.io/crates/orono-tiny)（縦書き・横書き混在向けの軽量日本語 OCR、v0.1.1）を OCR エンジンとして追加し、既定かつ推奨エンジンにする。既存の `pp-ocrv6` は選択肢として残す。

## エンジン

- ID は `orono-tiny`、variant は `tiny` のみ（上流がモデルを 1 セットしか配布しないため）。
- `src/ocr/engines/orono_tiny.rs` に `DESCRIPTOR` と `OcrBackend` 実装を置き、`registry()` に登録する。
- `orono_tiny::TextLine` を `OcrRawLine` へ変換する。

| `OcrRawLine` | `TextLine` |
|---|---|
| `text` | `text` |
| `confidence` | `recognition_confidence` を `f64` 化 |
| `quad` | `quad` を `f64` 化 |
| `polygon` | `polygon` を `f64` 化 |

- `warmup_once(width, height)` は引数を無視し、初回のみ `OronoOcr::warmup()` を実行する。検出器が 1024x1024 固定入力のため。
- 読み順整序は pdfukei 既存の `reading_order` が担う。ルビ行のフィルタは行わない。

## 依存

- `orono-tiny = "0.1.1"`（crates.io、既定の `tract` のみ）を通常依存に追加する。
- `ort` / `download` feature は有効にしない。`tests/architecture_guard.rs` のネイティブ推論ランタイム禁止とピュア Rust の不変条件を守る。

## モデル取得

- `model_store` を拡張し、次の 4 ファイルを扱う。
  - `koume_int8_light.onnx`
  - `kibinago_v_int8.onnx`
  - `kibinago_h_int8.onnx`
  - `vocab.json`
- 取得元は Hugging Face `Mori-kamiyama/orono-tiny` の固定リビジョン。SHA-256 は pdfukei 側のマニフェストに固定値として持つ。
- キャッシュ、`--ocr-model-dir`、プロキシ、進捗表示は PP-OCRv6 と同じ挙動にする。
- 取得後は `OronoOcr::from_dir` で読み込む。

## 既定エンジンと選択

- `DEFAULT_ENGINE_ID` を `orono-tiny` にする。`--ocr` のみの CLI 実行は orono-tiny を使う。
- 選択の優先順位は `--ocr-engine`、環境変数 `PDFUKEI_OCR_ENGINE`、既定値の順。
- `--help` と `--list-ocr-engines` で orono-tiny を推奨と表示する。
- GUI は初めて OCR を有効にしたときにエンジン選択ダイアログを出す。
  - 選択肢は orono-tiny（推奨）と pp-ocrv6。
  - 選択は GUI 設定に保存し、次回以降はダイアログを出さない。ドロップダウンでいつでも変更できる。
  - 設定に `engine` が保存済みの場合はその値を尊重し、ダイアログを出さない。

## テスト

- 単体: レジストリの内容、`TextLine` から `OcrRawLine` への変換、既定エンジン ID、マニフェストの SHA-256 パリティ（`tests/model_manifest_parity.rs`）。
- e2e: `tests/e2e_ocr_engine.rs` に orono-tiny の経路を追加する。モデルが無い環境ではスキップする。
- ガード: `tests/architecture_guard.rs` でネイティブ依存が増えていないことを確認する。
- ドキュメント: README のオプション表と CHANGELOG を更新する（`tests/cli_help_parity.rs`）。既定エンジンの変更は CHANGELOG の変更項目に明記する。
- 検証は `make ci`。

## 対象外

- ルビ行のフィルタ。
- `ort` による高速化。
