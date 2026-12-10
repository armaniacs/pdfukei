# 設計書: 原本テキスト層の表示と「残す／置き換える」選択

- 日付: 2026-12-10
- 対象リポジトリ: pdfukei（Rust CLI + Tauri GUI）
- 前提ラウンド: PBI-08〜12 完了（OCR抽出・透明テキスト埋め込み・AIメタデータ・GUI統合済み）
- 状態: ブレスト承認済み（セクション1〜5を個別承認）

## 背景と目的

`has_existing_text_operations()` によるテキスト層検出と `--force-ocr` による再埋め込みは既存だが、利用者からは見えない。GUI の force-ocr チェックボックスも手探りで使うしかない。本設計は「変換前PDFにテキスト層があるかを表示し、残すか置き換えるかを選択できる」ことを目的とする。

## 決定事項（ブレスト記録）

| # | 論点 | 選択 | 要旨 |
|---|------|------|------|
| 1 | 対象面 | B: GUI＋CLI両方 | CLI `--dry-run` にも出し、コア露出・GUIは拾うだけ（CLIファースト） |
| 2 | 置き換えの意味 | B: 置き換え（当初A→変更） | 古いテキスト層を取り除き新OCR結果だけにする。無劣化の定義は「画像が無劣化であればよい」に限定 |
| 3 | 表示粒度 | C: 両方 | ファイル単位サマリ＋ページ単位バッジ |
| 4 | 選択単位 | B: GUIはファイル別、CLIは全体指定 | GUIは `renameDecisions` 同型マップ、CLIは `--force-ocr` のまま |
| 5 | 実装形 | A': 検査同梱＋置換埋め込み | 対案C（三択維持）はYAGNIで棄却 |

## 1. コア: 検出露出・剥離・埋め込みモード

### 1.1 検出の露出

- 新設: `page_text_presence(doc, output_layout) -> Result<Vec<bool>>`（`src/pdf_text`）。既存 `has_existing_text_operations()` の薄いラッパー。
- CLI dry-run と GUI 検査コマンドは、どちらもインメモリ分割後にこれを呼ぶ。`split_pdf_bytes` は dict 操作のみで安価のため dry-run のコスト特性はほぼ不変。

### 1.2 剥離関数

- 新設: `strip_text_showing_operators(doc, page_id) -> Result<StrippedStats>`。
- テキスト描画命令（`Tj` / `TJ` / `'` / `"`）のみ除去して再エンコードする。残る空 `BT...ET` や `Tf` 等は無害な dead code として残し、最小除去に留める（座標系破壊の回避）。
- 古いフォント定義・ToUnicode は孤児リソースとして残る（将来の削減PBI候補として記録、本設計では対象外）。

### 1.3 埋め込みモード

- `force_ocr: bool` を `TextEmbedMode::{KeepExisting, ReplaceExisting}` に置換する。
- ページ単位の動作:
  - テキスト層なし → そのまま埋め込む（従来通り）
  - テキスト層あり＋OCR行あり → 剥離してから埋め込む（`stripped_pages` として集計。集計値は内部の `EmbedSummary` に留め、CLI の実出力 JSON には出さない）
  - テキスト層あり＋OCR行なし → **剥がさない**（唯一の文字情報を消さない安全弁）
- 画像 XObject には一切触れない。

## 2. CLI 表面

- `--dry-run`（テキスト）: 末尾に `Text layer: 3/10 output page(s) have embedded text (#2, #5, #7)` を追加。ゼロ件時も `Text layer: 0/10 output page(s) have embedded text` と出し、未検査との区別をつける。
- `--dry-run --format json`: トップレベルに `text_layer` オブジェクトを追加する。`pages` はテキスト層ありのページのみ列挙する。既存キーは不変（後方互換）。
  ```json
  "text_layer": {
    "pages_with_text": 3,
    "total_output_pages": 10,
    "pages": [
      {"output_page_number": 2, "source_input_page": 1, "has_text_layer": true}
    ]
  }
  ```
- `--force-ocr` の意味変更: ヘルプ文言を「既存テキスト層を除去してOCR透明テキストで置き換える」に変える。README・日英 `docs/cli.html` のオプション表も同期する。
- 実出力の JSON（`--format json`）に変更はない。

## 3. GUI 表面

- `inspect_pdf_file` の `InspectResponse` に `textLayer` を追加する（`{pagesWithText, totalOutputPages, pages: [{outputPageNumber, sourceInputPage, hasTextLayer}]}`、camelCase は既存DTOの慣例通り）。
- 表示2箇所:
  1. キューのファイル行: サマリバッジ「テキスト 3/10p」。
  2. プレビューパネル: ページ送り付近に「テキスト層あり」バッジ。
- 選択（ファイル単位）: `renameDecisions` と同型の `textDecisions[path] = 'keep' | 'replace' | 'auto'` を導入する。テキスト層ありファイルの行内にセレクト［全体設定｜残す｜置き換える］（既定 `auto`）。バッチ実行時に `force_ocr_overrides: {path: bool}` としてバックエンドに渡す。セッション限定・非永続（`allowOverwrite` と同じ扱い）。
- 全体チェックボックスの文言を「既存テキスト層を置き換える」に変える。`ai-network-status` 等の通信系イベントには触れない。

## 4. 不変条件・ドキュメント・破壊的変更の扱い

- I1（`tests/architecture_guard.rs`）のテストは無改修で通り続ける（無OCR経路のみ検証しているため）。変えるのは定義文のコメントで、「コンテンツストリームのバイト完全一致」→「**画像ストリームのバイト完全一致**（テキスト描画命令は置換モードで除去されうる）」に更新する。
- ドキュメント同期: README・日英 `docs/cli.html` の `--force-ocr` 行、日英 `docs/guide.html` の OCR・AI 節に1〜2文追加（`docs_site` の id・コマンド一致を維持）。
- 破壊的変更として CHANGELOG に明記する。以前の `--force-ocr` は上乗せであり、以降は置き換えになる。上乗せ動作の代替手段はない旨を正直に書く。
- `pbi/` へのバックログ起票は本設計の範囲外とし、フォローアップとして記録する。

## 5. テスト戦略

- 単体（コア）: 剥離フィルタ（`Tj` / `TJ` / `'` / `"` のみ除去・他opの順序保持）、空OCRページは剥がさない。
- 結合（`tests/pdf_text_embed.rs` 拡張）: 置換フロー全体（テキストありページ→剥離→埋め込み→ToUnicode往復で**新テキストのみ**復元・旧文字列なし）、維持パス不変、画像バイト完全一致、非テキストop列の意味的等価。
- CLI E2E: dry-run JSON の `text_layer` 契約、実出力で `--force-ocr` あり→旧テキスト消失＋新層あり／なし→旧テキスト保持＋テキストなしページのみ埋め込み。
- GUI: バックエンド単体（プロバイダ名解決・ファイル別 force 解決・DTO マッピング・日本語エラーの CLI 用語漏れ検査）、`gui/tests/*.test.mjs`（決定マップ・バッジテキスト・設定の秘密情報非永続）、`e2e-gui.sh` のバンドル検証は流用。
- 回帰ゲート: `make ci` 全緑（`cli_help_parity`・`docs_site`・`architecture_guard` を含む）がマージ条件。

## 非目標

- 上乗せ（新旧テキストの両立）モードの維持。要求は二択であり、第三の選択肢は YAGNI として棄却した。
- 孤児フォント・ToUnicode の削減（将来PBI候補）。
- `pbi/` バックログ起票（フォローアップ）。
