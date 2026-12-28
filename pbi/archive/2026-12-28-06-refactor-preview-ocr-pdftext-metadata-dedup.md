# PBI: `preview`/`ocr`/`pdf_text`/`metadata` の重複ヘルパと薄いラッパを整理する

> ステータス: **DONE**（2026-12-28 実装完了・挙動不変リファクタリング）

## ユーザーストーリー
OCR・テキスト埋め込み・プレビュー保守担当として、sidecar の定数/エスケープ/commit 重複、エンジン `build_backend*` の二重実装、model_store 可用性判定、`pdf_text` の座標/CMap/埋め込み重複、`metadata` の Info/XML 走査、`preview` 要求生成の重複を整理したい、なぜなら OCR/テキスト/プレビュー契約の変更が複数コピーに分散して検証コストが増えているから

## ビジネス価値
- sidecar・OCR エンジン・テキスト層・メタデータ・プレビューの同型処理を 1 箇所に集約し、契約変更時の追従漏れを防ぐ
- 既存の出力 Markdown/HTML/PDF/PNG、ログ、エラー文言は完全に不変（測定方法: 既存 OCR/E2E/統合テスト全緑 + 追加単体テスト）

## 優先度
- 順位: 4 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **3.15**（Reach=7 / Impact=2 / Confidence=0.90 / Effort=4.0 SP）
- 依存関係: PBI 03 完了後推奨（`src/ocr/mod.rs` のキャンセル判定を 03 が触るため）

## BDD受け入れシナリオ

```gherkin
Scenario: OCR sidecar の Markdown/HTML が従来と同じ内容とコミット挙動を保つ
  Given OCR 結果と既存の出力ファイルがある
  When sidecar を生成・ステージ・コミットし、途中で失敗させる
  Then 文言・エスケープ・ロールバック結果は変更前と一致し、共通定数/ヘルパ由来の差分はない

Scenario: OCR エンジン選択がローカル専用/ダウンロード許可で従来どおり動く
  Given pp-ocrv6 と orono-tiny の各オプションがある
  When build_backend と build_backend_local を呼ぶ
  Then 解決するモデルパス・エラー・variant の扱いは変更前と一致する

Scenario: テキスト埋め込み抽出・メタデータ読取・プレビュー要求生成が従来と同じ結果を返す
  Given PDF の /Info・XMP・フォント CMap・透明テキスト層・プレビュー要求がある
  When 各共有ヘルパ経由で抽出・埋め込み・要求生成する
  Then 抽出文字列・PDF 出力・メタデータ・生成プレビューは変更前と一致する
```

## 受け入れ基準
- [x] `src/ocr/sidecar.rs:22-23` の同一文字列 `SIDECAR_NOTE_MD`/`SIDECAR_NOTE_HTML` を単一定数へ統合し、`469-475` と `528-533` の要確認警告文重複を共通フォーマット関数/定数にする
- [x] `src/ocr/sidecar.rs:288-332` の `escape_html`/`escape_markdown` 共通前置エスケープを整理し、`216-251` の `is_numeric_grid` の正規化あり/なしの xs/ys/tolerance 二重計算を 1 回の `(sx, sy)` 決定に整理する
- [x] `src/ocr/sidecar.rs:684-715` の md/html 同一 commit ブロックをループまたはヘルパに統合し、`736-740` の単一用途 `write_pair_temp` を `stage` へ整理する
- [x] `src/ocr/engines/pp_ocrv6.rs:39-60` と `src/ocr/engines/orono_tiny.rs:37-62` の `build_backend`/`build_backend_local` を `allow_download` 引数付き共通ヘルパに統合する
- [x] `src/ocr/mod.rs:377-412` のバッチ/逐次ページ蓄積ループの重複を共通 push ヘルパへ寄せる（03 のキャンセル共有ヘルパと整合）
- [x] `src/ocr/model_store/ppocr.rs:131-151` と `pinned.rs:254-274` のローカル可用性 tier 判定を解決ロジックと共有し、`download.rs:175-180` と `pinned.rs:37-48` のキャッシュ欠落メッセージを共通化する（文言は同一）
- [x] `src/pdf_text/coords.rs:43-53`, `66-76` の px→display pt スケール計算を `display_scale(...)` 等に抽出する
- [x] `src/pdf_text/cmap.rs:26-69` の `prefer_two_byte` 逆順分岐と `238-366` の `beginbfchar`/`beginbfrange`/`begincodespacerange` 走査ループの反復を整理する
- [x] `src/pdf_text/embed.rs:204-259` の `font_cids` 構築と `src/pdf_text/font.rs:32-38` `GlyphlessFont::cid_of` の二重マッピングを片方に統一し、`embed_transparent_text_layer`（`156-330`）からフォント構築ブロックを切り出す
- [x] `src/metadata.rs:44-50` と `185-192` の `/Info` 文字列読取を共通ヘルパに統一し、`21-41` の `ensure_info_dict_id` の二段 `Option`/`match` を単一分岐に整理する
- [x] `src/metadata.rs:336-433` の `extract_dc_subject_items` と `strip_xml_element` のタグ走査を共通スキャナに抽出し、`strip_attr_in_tag:467-509` の空白スキップ反復を整理する
- [x] `src/preview/render.rs:54-86` の `CleanPreviewRequest::from_path`/`from_bytes` 共通コンストラクタ化と、`665-701` の `estimate_cleaned_page_dewarp_bytes` と `125-141` の対象ページ解決重複を共通ヘルパにする
- [x] 公開 API シグネチャ・出力 PDF/Markdown/HTML/PNG・エラー文言・ログを変更しない
- [x] 各領域の単体テストを追加し、`RUSTC_WRAPPER="" make ci` が全緑である（OCR E2E を含む）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_ocr.rs`、`tests/e2e/e2e_transparent_text.rs`、`tests/e2e/e2e_cli.rs` の OCR/テキスト/メタデータ関連既存シナリオを変更なしで全緑にする

### 統合テスト
- `tests/integration/pdf_text_embed.rs`、既存 OCR 関連統合テスト、`src/preview/tests.rs` の既存ケースを全緑にする

### 単体テスト
- sidecar: エスケープ、`is_numeric_grid` の正規化あり/なし、commit 失敗時ロールバック、警告文出力
- OCR: 両エンジンで `allow_download` の差だけが効くこと、model_store 可用性 tier 優先順位、キャッシュ欠落文言
- `pdf_text`: 座標変換の等価、CMap の 1byte/2byte 優先順位、cid マッピングの一致
- `metadata`: `/Info` 直参照/間接参照、XMP 要素抽出/strip の境界（self-closing・属性・複数要素）
- `preview`: path/bytes 要求の等価、対象ページ解決の一致

## 実装アプローチ
- **Outside-In**: 既存 OCR/pdf_text/preview テストをベースライン green にし、領域ごとに特性テストを追加
- **Red-Green-Refactor**: sidecar → OCR → pdf_text → metadata → preview の順で 1 領域ずつ置換
- 縦スライス順:
  1. ベースライン確認
  2. `ocr/sidecar.rs` の定数・エスケープ・commit 整理
  3. OCR engines/model_store/`ocr/mod.rs` の重複整理
  4. `pdf_text` の coords/cmap/embed 整理
  5. `metadata` の Info/XML ヘルパ整理
  6. `preview/render.rs` の要求生成整理
  7. 単体テスト追加 → `RUSTC_WRAPPER="" make ci`

## 見積もり
4 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 03（`ocr/mod.rs` のキャンセル判定共有）
- テスタビリティ: 各ヘルパは純粋関数または小さな構造体としてテスト可能。E2E OCR はモデル同梱有無に依存するため既存テストの前提を維持
- 非機能要件: 出力 Markdown/HTML の空白・エスケープ順、PDF バイト、メタデータ、エラー文言を変えない。`I3`・`I7` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "SIDECAR_NOTE_|fn escape_html|fn escape_markdown|fn is_numeric_grid|write_pair_temp" src/ocr/sidecar.rs
rg -n "fn build_backend|fn build_backend_local" src/ocr/engines/
rg -n "is_pp_ocr_model_available_locally|is_pinned_store_available_locally|tier" src/ocr/model_store/
rg -n "px_to_pdf_user_space|quad_to_display_bbox|prefer_two_byte|font_cids|cid_of" src/pdf_text/
rg -n "fn read_info_string|fn read_info_metadata_string|fn extract_dc_subject_items|fn strip_xml_element|ensure_info_dict_id" src/metadata.rs
rg -n "from_path|from_bytes|estimate_cleaned_page_dewarp_bytes" src/preview/render.rs
```
確認結果:
- `SIDECAR_NOTE_MD` と `SIDECAR_NOTE_HTML` は完全同文
- 両 OCR エンジンの `build_backend`/`build_backend_local` は `allow_download = false` の 1 行以外同一
- model_store の可用性判定が解決ロジックと別に tier 順を手書きしている
- `font_cids` マップと `GlyphlessFont::cid_of` が二重定義（`cid_of` はテストのみ参照）
- `metadata.rs` の Info 読取と XML タグ走査がそれぞれ 2 実装
- `preview/render.rs` の `from_path`/`from_bytes` は `source` 以外同一

### 実装手順
1. ベースライン確認と各領域の特性テスト追加
2. `sidecar.rs` の定数・エスケープ・commit 整理
3. OCR engine/model_store/`ocr/mod.rs` の整理
4. `pdf_text` coords/cmap/embed の整理（`cid_of` の公開/テスト参照を確認してから統一）
5. `metadata.rs` の Info/XML 整理
6. `preview/render.rs` の要求生成整理
7. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- sidecar の Markdown/HTML は空白・改行・エスケープ順がゴールデン比較対象。`escape_markdown` は `"://"` 無害化など HTML と異なる追加規則がある
- `embed.rs` の `cid_of` はテスト専用参照。テストを壊さず片方に寄せる
- `metadata.rs` の XMP は自己閉じタグ・属性・複数要素の境界が難しい。既存 `extract_dc_subject_items` の挙動を特性テストで固定する
- `preview/render.rs` の `estimate_cleaned_page_dewarp_bytes` は推定専用で出力 PNG を返さない。ページ解決ロジックだけ共有する
- `ocr/mod.rs` は 03 の変更と競合するため 03 完了後に着手する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（sidecar/PDF/メタデータ出力不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

- `src/ocr/sidecar.rs`: `SIDECAR_NOTE` 単一定数化、要確認警告文の共通フォーマット関数化、HTML/Markdown 共通エスケープ前置処理、`is_numeric_grid` のスケール決定を 1 回の `(sx, sy)` に整理、commit を共通ループ化、`write_pair_temp` を `stage` へ統合。エスケープ・要確認警告・グリッド判定（正規化あり/なし）の単体テストを追加
- `src/ocr/engines/pp_ocrv6.rs`, `src/ocr/engines/orono_tiny.rs`: `build_backend`/`build_backend_local` を `allow_download` 引数付きの共通ヘルパへ統合（環境由来のオフライン方針は狭める方向のみ）。差が `allow_download` のみであることを検証する単体テストを追加
- `src/ocr/mod.rs`: バッチ/逐次共通の `OcrPageAccumulator::push_page` を導入
- `src/ocr/model_store/context.rs`, `ppocr.rs`, `pinned.rs`, `download.rs`: ローカル可用性 tier 判定を `is_tiered_source_available_locally` に集約し、キャッシュ欠落メッセージを `cached_model_missing_message` に共通化（文言不変）。tier 優先順位・欠落文言の単体テストを追加
- `src/pdf_text/coords.rs`: `display_scale` を抽出し座標変換と display bbox で共有。スケール/等価性の単体テストを追加
- `src/pdf_text/cmap.rs`: `decode` の 1byte/2byte 優先分岐を整理し、directive 走査を `scan_cmap_block` に集約。優先順位・未閉ブロックの単体テストを追加
- `src/pdf_text/embed.rs`, `font.rs`: CID マッピングを `GlyphlessFont::cid_of` に一本化し、フォントオブジェクト構築を `add_shared_overlay_font` に切り出し。CID 一致テストを追加（既存テストは新シグネチャへ追従）
- `src/metadata.rs`: `/Info` 文字列読取を `read_info_dict_string` に統一、`ensure_info_dict_id` を単一 match 化、XMP タグ走査を `OpenTag`/`find_open_tag` に共通化、`strip_attr_in_tag` の空白スキップを `skip_ascii_whitespace` に整理。Info/XML 境界の単体テストを追加
- `src/preview/render.rs`: `CleanPreviewRequest` の共通コンストラクタ `new` と `resolve_target_page_indices` を抽出。path/bytes 等価性・ページ解決一致のテストを `src/preview/tests.rs` に追加
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` 全緑（fmt / clippy `-D warnings` / 各種検査 / Rust 841 tests、0 failed）
