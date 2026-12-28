# PBI: metadata.rs を責務別サブモジュールへ純移動する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
保守担当として、`src/metadata.rs` を「PDF /Info スタンプ」「XMP 合成」「OS 拡張属性保持」の 3 責務に分かれた `metadata/` サブモジュールへ整理したい、なぜなら変更理由の異なる 3 つの責務が 1 ファイルに同居し、XMP 項目を追加するたびに手書き XML の文字列手術が成長してリグレッション確認面が広がり続けているから

## ビジネス価値
- XMP 項目追加（例: `suggested_filename → dc:title`、日付系プロパティ）時の変更・レビュー対象が `metadata/xmp.rs` に限定され、/Info・OS 属性コードへ差分が波及しなくなる（測定: 項目追加時の変更対象ファイル数が 1 つに収まる）
- AI メタデータ契約（/Info と XMP の両マッピング）・XMP 合成・xattr 保持がそれぞれ独立したテストモジュールを持ち、XMP 項目追加時の回帰確認が xmp のみで完結する（測定: inline テストの責務別移動完了）
- 公開 API・PDF 出力・エラー文言が完全に不変であることを既存テストで担保し、無劣化分割の品質保証を損なわない（測定: E2E・統合・ガードテストを無変更で全緑）

## 優先度
- 順位: 5 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **2.00**（Reach=4 / Impact=1 / Confidence=1.0 / Effort=2.0 SP）
- 依存関係: なし（Batch 2 並列・他 PBI とファイル非重複。`src/metadata.rs` は PBI 15/18 が触らない）

## BDD受け入れシナリオ

```gherkin
Scenario: AI メタデータ埋め込みが移動後も同じ PDF を生成する
  Given 単一ページのテスト PDF と MetadataSuggestion（カテゴリ・要約・提案ファイル名）がある
  When embed_ai_metadata 経由でメタデータを埋め込む
  Then /Info（/Producer・/Keywords・/Subject）と XMP の内容は移動前と完全に一致し、PDF 出力内容は不変である

Scenario: 既存 XMP を持つ PDF への合成が移動後も同じ結果になる
  Given 既存の XMP（dc:subject・dc:description を含む）を持つ PDF がある
  When merge_into_existing_xmp 経由でカテゴリと要約を合成する
  Then 既存プロパティの維持・重複排除・XML エスケープの結果は移動前と一致し、XMP バイト列は不変である

Scenario: OS 拡張属性の保持が移動後も同じ挙動になる
  Given 拡張属性を持つ入力ファイルがある（macOS）
  When preserve_file_metadata 経由で入力から出力へ拡張属性を引き継ぐ
  Then 拡張属性の保持結果は移動前と一致する（非 macOS では何もしない挙動も不変である）
```

## 受け入れ基準
- [x] `src/metadata.rs`（非テスト 694 行）を `src/metadata/mod.rs`（re-export と共通部分）+ `src/metadata/info.rs`（/Info スタンプ）+ `src/metadata/xmp.rs`（XMP 読み書き + XML ユーティリティ）+ `src/metadata/os_attrs.rs`（xattr 保持）の 4 ファイルへ純移動で分割する。新規ロジック追加・シグネチャ変更・リネームはしない
- [x] 純移動であり、関数本体・ドキュメントコメント・属性・エラー文言は変更しない。公開 API（use パスを除く呼び出し側コード）は無変更である
- [x] `mod.rs` が既存の公開 API（`embed_ai_metadata` / `embed_document_keywords_and_summary` / `pdfukei_producer_tag` / `read_xmp_metadata` / `read_info_metadata_string` / `preserve_file_metadata` / `stamp_pdfukei_producer` 等）を re-export し、呼び出し側（`src/splitter.rs`・`src/pipeline.rs`）の `crate::metadata::…` パスが無変更で解決する
- [x] inline `#[cfg(test)]` テストは属する関数と一緒に対応するサブモジュールへ移動し、テスト内容（アサーション・対象関数）は変更しない
- [x] `#[cfg(target_os = "macos")]` / `#[cfg(not(target_os = "macos"))]` の cfg 属性（`preserve_file_metadata`・`macos_xattr` FFI モジュール・macOS 専用テスト）は移動後も維持される
- [x] XML ユーティリティ（`find_open_tag`・`strip_xml_element`・`xml_escape` 等の private 関数群）は crate 切り出しなどの一般化をせず `metadata/xmp.rs` 内に留める（YAGNI）
- [x] `src/lib.rs` の `pub mod metadata;` 宣言を変更しない（ディレクトリ化で `src/metadata/mod.rs` に解決される）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_ai_metadata.rs`（AI メタデータ埋め込みの CLI E2E）を無変更で全緑にする。移動で E2E の観測結果（PDF 出力・メタデータ内容）が変わらないことを確認する

### 統合テスト
- `tests/integration/integration_test.rs`・`tests/integration/redact_hidden_slice3.rs`（メタデータ経路を通る既存ケース）を無変更で全緑にする
- ガードテスト（`tests/guards/`）を含む `make ci` 全体が移動前後で同じ結果になることを確認する

### 単体テスト
- `src/metadata.rs` の inline `#[cfg(test)] mod tests`（695 行目以降・2026-12-28 時点）を info / xmp / os_attrs の各サブモジュールへ移動する。`encode_pdf_text_string` / `decode_pdf_text_string` のラウンドトリップ、XMP 新規書き込みと既存 XMP 合成、/Info スタンプ、macOS xattr（`#[cfg(target_os = "macos")]` テストを含む）の各テストが移動後も同じ内容でパスする
- 既存テストの追加・削除・変更はしない（移動のみ）。必要であれば移動完了後に純移動の確認用として既存ケースの再実行結果を記録する

## 実装アプローチ
- 縦スライス順（番号付き手順）:
  1. ベースライン計測: `RUSTC_WRAPPER="" make ci` を実行して現状全緑を確認し、`src/metadata.rs` の公開 API 一覧とテスト一覧を記録する
  2. ディレクトリ化と移動: `src/metadata.rs` を削除し `src/metadata/` を作成、info / xmp / os_attrs の順に純移動する（詳細は「実装手順」）
  3. 移動後の全検証: `RUSTC_WRAPPER="" make ci` を実行して全緑を確認し、差分が移動のみであること（ロジック・シグネチャ・エラー文言の変更ゼロ）を確認する

## 見積もり
2.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。Batch 2（並列）で PBI 18 と同時進行可能。`src/metadata.rs` は他 PBI（15・18）が触らないため競合しない
- テスタビリティ: 責務ごとにテストモジュールが分かれるため、XMP 項目追加時に xmp のテストだけで回帰確認が完結し、info / os_attrs との相互影響を読み切る必要がなくなる
- 非機能要件: **外部契約不変**。PDF 出力内容（/Info・XMP の書き込み結果）、エラー文言、公開 API シグネチャ、macOS での拡張属性保持挙動（および非 macOS の no-op 挙動）を一切変えない。`make ci` の検証（fmt / clippy `-D warnings` / 全テスト）は移動後も全緑を維持する

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
実行した確認:
```bash
wc -l src/metadata.rs
grep -n "^\(pub \)\?fn \|^mod \|^struct " src/metadata.rs
grep -n "metadata::" src/splitter.rs src/pipeline.rs
```
確認結果（行番号は 2026-12-28 時点の実測。実装時はズレるため関数名で探すこと）:
- `src/metadata.rs` は計 1,020 行。非テストは 694 行（`#[cfg(test)]` が 695 行目、`mod tests` が 696 行目から）
- **15-90 行付近（/Info + /Producer スタンプ）**: `pdfukei_producer_tag`（15 行目）・`ensure_info_dict_id`（21 行目）・`read_info_dict_string`（38 行目）・`read_info_string`（45 行目）・`stamp_pdfukei_producer`（52 行目）
- **92-244 行付近（AI メタデータ埋め込み）**: `embed_ai_metadata`（92 行目）・`embed_document_keywords_and_summary`（97 行目）・`read_xmp_metadata`（169 行目）・`read_info_metadata_string`（183 行目）・`split_keywords`（190 行目）・`merge_subject_list`（198 行目）・`build_or_merge_xmp`（220 行目）
- **245-285 行付近（既存 XMP の文字列レベル合成）**: `merge_into_existing_xmp`（245 行目）
- **286-576 行付近（手書き XML ツール群）**: `build_pdfukei_rdf_description`（286 行目）・`OpenTag` 構造体（333 行目）・`find_open_tag`（349 行目）・`extract_dc_subject_items`（372 行目）・`strip_xml_element`（412 行目）・`strip_xml_attribute`（442 行目）・`skip_ascii_whitespace`（467 行目）・`strip_attr_in_tag`（474 行目）・`xml_escape`（518 行目）・`xml_unescape`（538 行目）
- **578-601 行付近（OS 依存・macOS のみ実体）**: `preserve_file_metadata`（583 行目、584 行目に `#[cfg(target_os = "macos")]`・597 行目に `#[cfg(not(target_os = "macos"))]`）
- **603-694 行付近（FFI モジュール）**: 603 行目に `#[cfg(target_os = "macos")]`、604 行目に `mod macos_xattr`（約 90 行）
- **呼び出し側**: `src/splitter.rs:20-21` が `pub use crate::metadata::pdfukei_producer_tag;` と `use crate::metadata::{preserve_file_metadata, stamp_pdfukei_producer};`、`src/pipeline.rs:18` が `use crate::metadata::embed_ai_metadata;`。いずれも `crate::metadata::…` パス
- `src/lib.rs:41` に `pub mod metadata;`
- 3 責務は「同じ理由で同時に変わる」関係にない: (1) AI メタデータ契約（項目追加で /Info・XMP の両マッピングが変わる）、(2) XMP 合成の成長（次に追加したくなるのは `suggested_filename → dc:title` や日付系プロパティ。現状の dc:subject/dc:description 2 プロパティで既に OpenTag スキャン + strip 系 6 関数の文字列手術が必要で、項目増加ごとにリグレッション面が線形に広がる）、(3) OS 依存の xattr 保持（Windows 対応検討時に別理由で変わる）
- 行数トリガー（非テスト 1,100 行）では発火しないが、責務基準では分割適格

### 実装手順
1. ベースライン: `RUSTC_WRAPPER="" make ci` を実行して全緑を確認する。`src/metadata.rs` の公開 API・private 関数・inline テストの一覧を記録する
2. `src/metadata.rs` を削除し、`src/metadata/` ディレクトリを作成する
3. `info.rs` を作成し、/Info + /Producer 関係（`pdfukei_producer_tag`・`ensure_info_dict_id`・`read_info_dict_string`・`read_info_string`・`stamp_pdfukei_producer` と対応するテスト）を移動する
4. `xmp.rs` を作成し、AI メタデータ埋め込み・XMP 読み書き・文字列レベル合成・XML ユーティリティ（92-576 行付近の関数群と対応するテスト）を移動する
5. `os_attrs.rs` を作成し、`preserve_file_metadata` と `mod macos_xattr`（cfg 属性ごと）と対応するテストを移動する
6. `mod.rs` に `mod` 宣言と既存公開 API の `pub use` re-export を書く。`lopdf`・`crate::ai::MetadataSuggestion`・`crate::pdf_obj` の use を各ファイルへ配分する
7. `RUSTC_WRAPPER="" make ci` を実行して全緑を確認し、差分が移動のみであること（新規ロジック・シグネチャ変更・リネーム・エラー文言変更ゼロ）を確認する

### 落とし穴
- `src/lib.rs:41` の `pub mod metadata;` 宣言は変更不要。`src/metadata.rs` を `src/metadata/mod.rs` にディレクトリ化すれば同じパスで解決される
- 呼び出し側の use パス（`src/splitter.rs:20-21`・`src/pipeline.rs:18`）は変更しない。`mod.rs` の re-export で解決する。特に `src/splitter.rs:20` は `pub use` で外部向けに `pdfukei_producer_tag` を再公開しているため、re-export の連鎖を途切れさせると公開 API が壊れる
- `#[cfg(target_os = "macos")]` / `#[cfg(not(target_os = "macos"))]` の cfg 属性は関数・モジュールと一緒に移動し、脱落させない（`preserve_file_metadata`・`mod macos_xattr`・macOS 専用テストの 3 箇所）
- inline テストは現状 1 つの `mod tests`（696 行目以降）が `use super::*;` で全領域の関数を参照している。責務ごとに分割して移動すると `super::` の指す先が変わるため、移動先モジュールごとに use を解決する（テストのアサーション・対象自体は変更しない）
- `use crate::pdf_obj::{…}` は複数の責務から参照されるため、配分漏れや余分な import があると clippy `-D warnings` でエラー化する。移動後に必ず clippy を通す
- XML ユーティリティ（`find_open_tag`・`strip_xml_element` 等の private 関数群）は `xmp.rs` 内に private のまま留める。crate 共通化・汎用化はしない（YAGNI）
- 純移動のため、関数本体・ドキュメントコメント・属性は原則そのままコピーする。意図しない書き換え（引数名の変更、コメントの要約等）を行うと「純移動」の保証が崩れる

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `src/metadata.rs`（削除）→ 新規: `src/metadata/mod.rs`（re-export + 共通 /Info ヘルパ）・`src/metadata/info.rs`・`src/metadata/xmp.rs`・`src/metadata/os_attrs.rs`（純移動）

### 検証結果
- `cargo check -p pdfukei`: 警告 0
- `cargo test -p pdfukei --lib`: 553 passed（metadata inline 9 テスト含む・名前指定で全パス確認）
- `cargo test -p pdfukei --test integration`: 160 passed
- `RUSTC_WRAPPER="" make ci`: 全緑（921 tests passed）

### 注記（実装上の判断）
- `ensure_info_dict_id` / `read_info_dict_string` / `read_info_string` は info・xmp 両責務から参照されるため、可視性を private のまま保つべく `mod.rs` 共通部分に配置
- `minimal_doc` テストヘルパのみ info.rs と xmp.rs の両テストモジュールに重複（純移動の制約内。アサーション・対象は無変更）
- `os_attrs.rs` のテスト use は Windows CI での未使用警告を避けるため cfg 付き
- `pub(crate)` 項目の再公開は実効可視性を正確に保つため `pub(crate) use` を使用
