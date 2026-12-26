# PBI: PDF ストリーム展開に共通のサイズ上限を適用する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 1・`cargo test -p pdfukei --lib` 417 passed、Node 188 passed、Python 20 passed）

## ユーザーストーリー
OCR・dry-run・メタデータ抽出を実行する利用者として、信頼できない PDF の圧縮ストリームが巨大化していてもメモリを使い切らずに明確なエラーで止まってほしい、なぜなら検査や提案の段階で無制限展開が起きるとアプリや CLI が応答不能になるから

## 優先度
- 順位: 1 / 10。RICE 12.15（Reach=9 / Impact=3 / Confidence=0.90 / Effort=2.0）
- 依存: なし
- 対象: `src/pdf_text/mod.rs`、`src/metadata.rs`、`src/pdf_obj.rs`（共通ヘルパー）

## 背景（レビュー実測）
- `src/pdf_text/mod.rs:84`（`has_existing_text_operations`）、`:126`（`strip_text_showing_operators`）、`:195`（`extract_document_text`）は `stream.decode_content()` を上限なしで呼ぶ。
- `src/pdf_text/mod.rs:319-321`（`page_to_unicode_maps`）と `src/metadata.rs:173-175`（`read_xmp_metadata`）は `decompressed_content()` を上限なしで呼び、失敗時は `stream.content.clone()` で生バイトを複製する。
- 既存の上限例: `src/redact/mod.rs:67-68,196` の `MAX_DECOMPRESSED_BYTES` / `decompressed_content_with_limit`、`src/clean/compose.rs:593`、`src/redact/raster.rs:735`。
- 影響: 小さい圧縮 `/Contents` や `/ToUnicode` で展開後メモリを枯渇させられる。`--dry-run` や単なる inspect でも発生する。

## BDD シナリオ
1. Given 展開後サイズが上限を超える圧縮 `/Contents` ストリームを持つ PDF、When `--dry-run` または OCR 抽出を実行する、Then プロセスはクラッシュせず上限超過を示す `PdfukeiError` を返す。
2. Given 展開後サイズが上限を超える `/ToUnicode` ストリーム、When `--ocr` またはメタデータ抽出を実行する、Then 無制限展開は行われず、Result を返す API は上限超過エラー、best-effort API（`read_xmp_metadata` 等）は安全に None/空を返し、生バイト複製や panic は発生しない。
3. Given 通常サイズの圧縮ストリームと非圧縮ストリーム、When OCR・テキスト抽出・メタデータ抽出を実行する、Then 既存の出力テキスト・PDF バイト・CLI JSON は変化しない。

## 受け入れ基準
- [x] 展開上限付きの共通ヘルパー（例: `pdf_obj`）を導入し、`pdf_text` / `metadata` / `redact` の既存上限付き展開と規則を共有する
- [x] `pdf_text/mod.rs` の4箇所と `metadata.rs` の1箇所がすべて上限付き展開を使い、無制限 `decode_content` / `decompressed_content` と生バイト全複製フォールバックを除去する
- [x] 上限超過時は panic せず決定的に扱う（Result を返す API は上限値を含むエラー、Option/Vec を返す best-effort API は無制限展開せず安全にスキップ）
- [x] 回帰テスト: 上限超過ストリーム（`/Contents` と `/ToUnicode` / XMP）でエラー、上限境界付近で成功、通常 PDF の既存テストが全て不変
- [x] `src/redact` の既存テストを含め `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- lopdf で巨大な展開後内容（例: 上限+1 バイトの繰り返し）を持つ圧縮ストリームを生成する単体テストを追加
- 圧縮爆弾相当（小さい入力から上限超過へ膨らむ）ケースで、展開前に上限判定されることを確認
- 既存の `tests/integration/ocr_sidecar.rs`、`tests/integration/pdf_text_embed.rs`、`tests/e2e/e2e_ocr.rs` を回帰

## 実装アプローチ
- `redact` の `decompressed_content_with_limit` 相当を `pdf_obj` の共通関数へ引き上げ、`MAX_DECOMPRESSED_BYTES` を単一の定数にする
- 失敗時に raw bytes を返していたフォールバックは、上限内の raw bytes のみ扱うか明示的エラーへ寄せる。既存の挙動差はテストで pin してから変更する
- エラーは既存の `PdfStructure` 等の適切なバリアントを使い、CLI JSON 契約を増やさない

## 見積もり
- SP: 2
- Definition of Done:
  - [x] 受け入れ基準を満たし、回帰テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
