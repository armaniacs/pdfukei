# orono-tiny OCR エンジン 設計

## 目的

[orono-tiny](https://crates.io/crates/orono-tiny)（縦書き・横書き混在向けの軽量日本語 OCR、v0.2.6）を OCR エンジンとして追加し、既定かつ推奨エンジンにする。既存の `pp-ocrv6` は選択肢として残す。

## エンジン

- ID は `orono-tiny`、variant は `tiny` のみ（上流がモデルを 1 セットしか配布しないため）。
- `src/ocr/engines/orono_tiny.rs` に `DESCRIPTOR` と `OcrBackend` 実装を置き、`registry()` に登録する。`registry()` の先頭は既定エンジン（orono-tiny）とする。
- 各エンジンは自身の ID を専用の定数（`ENGINE_ID`）で持ち、`DEFAULT_ENGINE_ID` には依存しない。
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

- `orono-tiny = "=0.2.6"`（crates.io、既定の `tract` のみ）を通常依存に置く。モデルの digest を pdfukei 側にも持つため、バージョンは完全固定し、更新時に再確認する。
- `ort` / `download` feature は有効にしない。`tests/architecture_guard.rs` のネイティブ推論ランタイム禁止とピュア Rust の不変条件を守る。
- 上流のモデルマニフェストは非公開で、進捗通知付きの取得 API も無い。このため取得は自前の実装を使う。

## モデル取得

- `src/ocr/orono_model_store.rs` が次の 4 ファイルを扱う。PP-OCRv6 用の `model_store.rs` とは別ファイルで、ダウンロードの共通部品（進捗、HTTP エージェント、SHA-256）を共有する。
  - `koume_int8_light.onnx`
  - `kibinago_v_int8.onnx`
  - `kibinago_h_int8.onnx`
  - `vocab.json`
- 取得元は Hugging Face `Mori-kamiyama/orono-tiny` の固定リビジョン。SHA-256 は pdfukei 側に固定値として持つ。
- キャッシュ、`--ocr-model-dir`、プロキシ、進捗表示は PP-OCRv6 と同じ挙動にする。
- 取得後は `OronoOcr::from_dir` で読み込む。明示指定、環境変数、同梱のディレクトリは、`from_dir` が SHA-256 を検証する。
- `PDFUKEI_OCR_MODEL_DIR` はエンジン間で共有される。選んだエンジンのレイアウトと合わない場合は、エラーに `--ocr-engine` での切り替えを案内する。

## 既定エンジンと選択

- `DEFAULT_ENGINE_ID` は `orono-tiny`。`--ocr` のみの CLI 実行は orono-tiny を使う。
- 選択の優先順位は `--ocr-engine`、環境変数 `PDFUKEI_OCR_ENGINE`、既定値の順。`PDFUKEI_OCR_ENGINE` は `--ocr` 指定時だけ読む。
- `--help` と `--list-ocr-engines` で orono-tiny を推奨と表示する。
- GUI は初めて OCR を有効にしたときにエンジン選択ダイアログを出す。
  - 選択肢は orono-tiny（推奨）と pp-ocrv6。
  - 選択は GUI 設定の `ocr.engineChosen` とともに保存し、次回以降はダイアログを出さない。ドロップダウンでいつでも変更できる。
  - `engine` は未保存の設定にも既定値が補完されるため、選択の有無は `engine` では判別できない。判別には `engineChosen` を使う。
  - 旧形式の設定は、`ocr.enabled` が true なら選択済み、それ以外は未選択とみなす。
- GUI 配布物には orono-tiny のモデル（約 22 MB）を同梱する。PP-OCRv6 は初回選択時にダウンロードで取得する。

## テスト

- 単体: レジストリの内容、`TextLine` から `OcrRawLine` への変換、既定エンジン ID、同梱マニフェストと `ORONO_ASSETS` のパリティ。
- e2e: `tests/e2e_ocr_engine.rs` に `--ocr` のみで orono-tiny が選ばれる経路を追加する。モデルが無い環境ではスキップする。偽 ONNX（PP-OCRv6 用）を使うテストは `--ocr-engine pp-ocrv6` を明示する。
- ガード: `tests/architecture_guard.rs` でネイティブ依存が増えていないことを確認する。
- ドキュメント: README のオプション表と CHANGELOG を更新する（`tests/cli_help_parity.rs`）。既定エンジンの変更は CHANGELOG の変更項目に明記する。
- 検証は `make ci`。

## 対象外

- ルビ行のフィルタ。
- `ort` による高速化。
