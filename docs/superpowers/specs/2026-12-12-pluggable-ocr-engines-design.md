# OCR エンジンのプラガブル化 設計

## 目的

OCR 推論エンジンを `pure-onnx-ocr`（PP-OCRv6）に固定せず、CLI / GUI からエンジンとモデルバリアントを選択できる構造にする。Orono Tiny など別エンジンは、別リポジトリで実装したうえで、feature ゲートのアダプタとして後から追加する。

本 spec の対象は「エンジン選択レイヤ」のみ。PP-OCRv6 だけの状態で完結する。

## 設計判断

| 項目 | 決定 |
| --- | --- |
| 組み合わせの粒度 | エンジン単位の切替。検出と認識を別々に選ぶ構成は対象外（能力フラグを足せる形だけ残す） |
| 範囲 | CLI と GUI の両方 |
| CLI の表現 | `--ocr-engine <id>` を追加。`--ocr-model` は選択中エンジン内のバリアント名 |
| エンジンの有無 | コンパイル時の cargo feature で決定。実行時は組み込み済みエンジンから選択 |
| スキーマ | 後方互換の追加のみ |

## アーキテクチャ

推論境界は既存の `OcrBackend` トレイト（画像から `Vec<OcrRawLine>`）を維持する。その手前にエンジンのレジストリとファクトリを置き、CLI / GUI は具体型を直接扱わない。

```
CLI / GUI
   |  OcrOptions { engine, model: Option<String>, model_dir, min_score, dpi }
   v
engine registry --lookup(EngineId)--> EngineDescriptor
   |                                    - id ("pp-ocrv6")
   |                                    - variants / default variant
   |                                    - resolve_models(variant, ctx)
   |                                    - build(&OcrOptions) -> Box<dyn OcrBackend>
   v
Box<dyn OcrBackend> -> extract_ocr_on_* -> filter_and_sort_lines
```

### ユニット

- `src/ocr/engine.rs`: `EngineId`、`EngineDescriptor`、`registry()`、`build_backend(&OcrOptions) -> Result<Box<dyn OcrBackend>>`。依存先は `OcrBackend` と各エンジンのモジュールのみ。
- `src/ocr/engines/pp_ocrv6.rs`: `PureOnnxOcrBackend` を置く。`model_store.rs`（small / medium のアセット、SHA-256 検証付きダウンロード）は `src/ocr/` に残す。`OcrModelVariant` は PP-OCRv6 専用の型として残す。
- `OcrOptions.model`: `Option<String>`。`None` はエンジンの既定バリアント。`EngineDescriptor` のバリアント集合に対して検証し、不正な組み合わせは `InvalidOcrModel`。
- feature ゲート: `pp-ocrv6` は既定有効。将来のエンジンは `#[cfg(feature = "...")]` でレジストリに登録する。
- 呼び出し側: `src/main.rs` と GUI の `main.rs` は `Box<dyn OcrBackend>` を持ち回る。`warmup_count` / `run_count` はテスト用アクセサとして `PureOnnxOcrBackend` に残す。

## CLI

- `--ocr-engine <id>`: 既定 `pp-ocrv6`。`PDFUKEI_OCR_ENGINE` でも指定可。
- `--list-ocr-engines`: 組み込み済みエンジン、バリアント、既定バリアントを表示して終了（`INPUT` 不要）。
- `--ocr-model <variant>`: 文字列で受け、レジストリで検証。エラーには有効な候補を含める（例: `engine pp-ocrv6 supports: small, medium`）。
- `--ocr-model-dir`: 選択中エンジンのモデル置き場。明示指定が不正なら、バンドルやキャッシュにフォールバックしない。
- 既存コマンドは変更なしで動作する。README のオプション表を同期する。

## GUI

- OCR 設定に「エンジン」ドロップダウンを追加。選択肢は Tauri コマンドで取得した組み込み済みエンジン一覧。エンジンが 1 つだけなら非表示。
- 「モデル」ドロップダウンは選択中エンジンのバリアントに連動する。
- IPC は `ocr` オプションオブジェクト内に `engine`（camelCase・任意）を追加。省略時は `pp-ocrv6`。
- フロントは静的ファイルのまま（ゼロビルド GUI を維持）。

## 出力スキーマ

- `"ocr"` に `"engine"` を追加する。
- `"model"`（バリアント名）と `"model_source"` は現状のまま維持する。

## エラー

- 不明なエンジン ID（利用可能な ID を列挙し、他のエンジンは cargo feature 付きビルドが必要と明記）。
- エンジンに対して不正なバリアント。
- 既存の `OcrModel` / `OcrInference` はそのまま使う。

## テスト

- レジストリのユニットテスト: 既定ビルドで `pp-ocrv6` のみ登録、不明 ID（feature 未組み込みの案内を含むエラー文言）・不正バリアント、バリアント省略時の既定。
- ダミーエンジン登録テスト: `#[cfg(test)]` 専用のダミーエンジンをレジストリに差し込み、CLI 解決から `build_backend`、`extract_ocr_on_*` までがエンジン非依存で通ることと、JSON の `"engine"` 値を確認する。
- 回帰: `tests/e2e_ocr.rs`、`tests/common_ocr_model.rs`、`tests/model_manifest_parity.rs` は `--ocr-engine` 省略時の挙動不変を保証する。
- パリティ: `tests/cli_help_parity.rs` に `--ocr-engine` を反映。GUI IPC の `ocr.engine` 省略時と指定時のテストを追加。
- アーキテクチャガード: 既定ビルドの依存に `ort` などのネイティブ推論ランタイムが入らないことを `tests/architecture_guard.rs` に追加する。
- 検証コマンドは `make ci`。

## ドキュメント

README のオプション表、CHANGELOG、エンジン選択が見える GUI スナップショットを更新する。

## スコープ外

- Orono Tiny / Hayai OCR 自体の実装（別リポジトリ、後続）。
- 信頼度に応じたフォールバック連鎖（トレイトとレジストリの形は妨げない）。
- 検出と認識を別々に選ぶ構成。
- 動的プラグインロード。

## リスク

- `OcrOptions.model` の型変更は公開 API の破壊的変更。0.x のためマイナーバージョンを上げ、CHANGELOG に明記する。
- 将来のエンジンがネイティブ依存を持つ場合も、既定ビルドの純 Rust・ゼロビルド GUI は feature ゲートで保つ。
