# PBI: `src/pdf_text/mod.rs` を ToUnicode CMap・抽出/除去・透明テキスト埋め込みへ分離する

> ステータス: **DONE**（2026-12-27 実装・挙動不変リファクタリング・アーカイブ済み）

## ユーザーストーリー
透明テキスト層・テキスト抽出機能の保守担当として、`src/pdf_text/mod.rs`（総 1,732 行 / 本番 976 行 / テスト 756 行）を既存の `coords.rs` / `font.rs` と並べて、ToUnicode CMap 字句解析・パーサ（`cmap.rs`）・コンテンツ抽出/テキスト除去（`extract.rs`）・透明テキスト埋め込み（`embed.rs`）・テスト（`tests.rs`）へ分割したい、なぜなら低レベル CMap パーサと PDF 辞書書き換え・フォント埋め込みが 1 ファイルに同居しており、境界テストとストリーム上限確認の見通しが悪いから

## ビジネス価値
- CMap 字句解析・範囲展開という純粋ロジックを PDF コンテンツ操作やフォント埋め込みから切り離し、独立した保守と境界テスト追加を容易にする
- `2026-12-26-06` で導入したストリーム展開サイズ上限（512MiB）と `resources_cache` のインライン辞書安全性制約を、対応モジュール内で一目で見渡せるようにする
- テキスト抽出結果・除去結果・透明テキスト埋め込み PDF 構造は完全に不変（測定方法: `pdf_text_embed` / `e2e_transparent_text` / `e2e_ocr` / `pdf_text` 単体テストの全緑）

## 優先度
- 順位: 7 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](../2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **1.80**（Reach=6 / Impact=1 / Confidence=0.90 / Effort=3.0 SP）
- 根拠: 責務の境界は綺麗だが本番 976 行（テスト 756 行）と他候補より過密度がやや低く、影響範囲も局所的なため Batch 2 の最後に配置
- 依存関係: なし（実行バッチ: **Batch 2**・08/09 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後もテキスト抽出・除去・透明テキスト埋め込みの挙動が不変である
  Given 既存テキストを持つ PDF および OCR 結果ページ群
  When テキスト抽出・テキスト描画演算子除去・透明テキスト埋め込み（KeepExisting / ReplaceExisting）を実行する
  Then 抽出文字列・除去統計・埋め込みサマリ・生成 PDF の構造と表示結果は分割前と一致し、外部 import パスも変更不要である

Scenario: ToUnicode CMap の字句解析と範囲展開を PDF 辞書なしで単独検証できる
  Given bfchar や bfrange を含む ToUnicode CMap のバイト列と不正トークン境界
  When cmap.rs のトークナイザとパーサを単独で実行する
  Then 有効なコード対応は UTF-16BE から正しく復号され、不正入力はパニックせず安全に処理される

Scenario: ストリーム展開上限とインライン Resources 非再利用の安全性制約が維持される
  Given 展開上限を超えるストリーム、および別々の XObject 画像を持つインライン Resources 辞書の複数ページ
  When テキスト検査・除去・抽出・透明テキスト埋め込みを実行する
  Then Result 境界は展開上限エラーを返し best-effort 抽出は安全にスキップし、インライン Resources はページごとに書き換えられて別ページの画像を孤立させない
```

## 受け入れ基準
- [x] `src/pdf_text/mod.rs` を既存の `coords.rs` / `font.rs` と並置する以下の構成へ分割する:
  - `src/pdf_text/cmap.rs`: `ToUnicodeMap`, `CmapToken`, `tokenize_cmap`, `hex_val`, `decode_utf16be_hex`, `bytes_to_code`, `parse_to_unicode_cmap`, `decode_text_with_cmap`, `decode_text_bytes`, `page_to_unicode_maps_with_limit`, `resolve_inherited_resources`
  - `src/pdf_text/extract.rs`: `page_content_ids`, `output_page_id`, `decode_content_stream_with_limit`, `decode_page_content_stream`, `has_existing_text_operations*`, `StrippedStats`, `strip_text_showing_operators*`, `extract_document_text*`, `TextLayerPage`, `page_text_presence`
  - `src/pdf_text/embed.rs`: `OVERLAY_FONT_RESOURCE_NAME`, `OVERLAY_BASE_FONT_NAME`, `EmbedSummary`, `TextEmbedMode`, `fmt_num`, `build_overlay_stream`, `rewrite_resources_with_overlay_font`, `embed_transparent_text_layer`
  - `src/pdf_text/mod.rs`: 既存公開 API を 100% 再エクスポートする薄いファサード
  - `src/pdf_text/tests.rs`: 既存 756 行（14 件）のテスト移設＋CMap 字句解析・境界値テスト追加
- [x] `2026-12-26-06` で統一した `pdf_obj::decode_stream_with_limit` / `MAX_DECOMPRESSED_BYTES`（512MiB）の上限適用を 4 箇所すべて維持する（Result 境界はエラー、best-effort の `extract_document_text` / `page_to_unicode_maps_with_limit` は安全スキップ）
- [x] `embed_transparent_text_layer` の `resources_cache` 制約（間接参照 `Object::Reference` の `/Resources` のみ再利用し、インライン辞書 `/Resources` は必ずページごとに書き換えて別ページの `/XObject` 画像を孤立させない）を厳守する
- [x] `tests/integration/pdf_text_embed.rs`・`tests/e2e/e2e_transparent_text.rs`・`tests/e2e/e2e_ocr.rs` が無変更で全緑である
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_transparent_text.rs` と `tests/e2e/e2e_ocr.rs` を無変更で通し、透明テキスト埋め込みと検索可能性の挙動不変を確認する

### 統合テスト
- `tests/integration/pdf_text_embed.rs` を変更なしで全緑維持し、ストリーム展開上限・インライン `/Resources`・`KeepExisting` / `ReplaceExisting` の契約を確認する

### 単体テスト
- 既存 14 件（756 行）を `src/pdf_text/tests.rs` へ移設し全件 green を維持する
- `cmap.rs` の `tokenize_cmap` / `parse_to_unicode_cmap` に対する境界値テスト（不正 16 進・奇数バイト UTF-16BE・空 CMap・`bfrange` 境界）を追加する

## 実装アプローチ
- **Outside-In**: まず `--lib pdf_text`・`pdf_text_embed`・`e2e_transparent_text` をベースライン green にする
- **Red-Green-Refactor**: `mod.rs` の再エクスポート互換を維持したまま `tests.rs` → `cmap.rs` → `extract.rs` → `embed.rs` の順に切り出し、最後に CMap 境界テストを追加する
- 縦スライス順:
  1. ベースライン確認（`--lib pdf_text`・`pdf_text_embed`・`e2e_transparent_text`・`e2e_ocr`）
  2. `tests.rs` を分離してコンパイル・全緑を確認
  3. `cmap.rs` を切り出し、CMap 境界値テストを追加
  4. `extract.rs` と `embed.rs` を切り出し、`mod.rs` を再エクスポート専用ファサードへ整理
  5. `RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API 変更なし
- テスタビリティ: `cmap.rs` の字句解析・復号ロジックは `lopdf::Document` を構築せずにバイト列のみで単体テスト可能
- 非機能要件: `I1`（無劣化分割時の本文ストリーム非改変）と `2026-12-26-06` の展開サイズ上限防御（512MiB）を完全維持する

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl " src/pdf_text/mod.rs
```
確認結果:
- `src/pdf_text/mod.rs` は総 1,732 行（本番 976 行 + `mod tests` 756 行、`#[test]` 14 件）
- 既存サブモジュール: `coords.rs`、`font.rs`。`cmap.rs` / `extract.rs` / `embed.rs` / `tests.rs` は未作成
- 本番内訳:
  - ストリーム・テキスト抽出/除去（41〜290 行、737〜767 行付近）→ `extract.rs`
  - ToUnicode CMap 字句解析・復号（291〜669 行付近）→ `cmap.rs`
  - 透明テキスト埋め込み（30〜40 行、204〜224 行、670〜736 行、768〜975 行付近）→ `embed.rs`

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib pdf_text`、`--test integration pdf_text_embed`、`--test e2e e2e_transparent_text`、`--test e2e e2e_ocr`
2. `src/pdf_text/tests.rs` を切り出し、既存 14 件の通過を確認する
3. `src/pdf_text/cmap.rs` を作成して ToUnicode CMap 解析・復号関数群を移動し、境界値テストを追加する
4. `src/pdf_text/extract.rs` と `src/pdf_text/embed.rs` を作成して残る責務を移動し、`mod.rs` を薄いファサードにする
5. `RUSTC_WRAPPER="" make ci` を実行して全緑を確認する

### 落とし穴
- `pdf_obj::decode_stream_with_limit` と `MAX_DECOMPRESSED_BYTES`（512MiB）の呼び出し 4 箇所を誤って無制限展開へ戻さない。`extract_document_text` と `page_to_unicode_maps_with_limit` の best-effort スキップ動作も変更しない
- `embed_transparent_text_layer` 内の `resources_cache` は**間接参照 `Object::Reference` の `/Resources` のみ**再利用する。インライン辞書 `/Resources` をキャッシュすると別ページの `/XObject` 画像が孤立して白紙ページになるため、元コメントごと厳守する
- no-op 時（埋め込み対象 0 ページ）にフォントオブジェクトを追加しない早期 return 契約を維持する
- `coords.rs` と `font.rs` の公開モジュールパス・関数は変更しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（展開上限 4 箇所・インライン Resources 非再利用を確認）
- [x] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

## 実装結果メモ（2026-12-27）
- `src/pdf_text/mod.rs`（1,732 行）をファサード（27 行）へ縮小し、`cmap.rs`・`extract.rs`・`embed.rs`・`tests.rs` へ分割した（`coords.rs`・`font.rs` は無変更）。
- `pdf_obj::decode_stream_with_limit` / `MAX_DECOMPRESSED_BYTES`（512MiB）の上限適用 4 箇所（`extract.rs` 3 箇所＋`cmap.rs` 1 箇所）および `embed.rs` のインライン `/Resources` 非再利用ルールと元コメントをそのまま維持した。
- 既存単体テスト 14 件を `tests.rs` へ移設し、`cmap_tokenizer_and_parser_handle_malformed_and_boundary_inputs`（空 CMap・コメント/奇数桁 16 進/非 16 進混入・奇数長 UTF-16BE・反転/不一致 `bfrange`）を追加した。
