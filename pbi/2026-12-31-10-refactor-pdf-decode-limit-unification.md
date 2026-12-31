# PBI: PDF ストリームの 512MiB デコード上限・エラー写像を `pdf_obj` に統一する

> **ステータス**: `READY`
> **作成日**: 2026-12-31
> **実行順**: 3
> **RICE**: 10.0（R5 I2 C1.0 E1）
> **種別**: refactor
> **依存**: なし
> **出所**: 大局的コード改善ラウンド7（2026-12-31）候補10 ― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
pdfukei の保守担当として、PDF ストリームのデコード上限（512MiB）と境界拒否のロジックを `pdf_obj` の共有ヘルパー 1 本に統一してほしい、なぜなら現在は clean のページコンテンツ、redaction のページコンテンツ、redaction の画像データがそれぞれ独自に上限・呼び出し・エラー写像を持ち、上限値を変更したときに一部の経路だけ同期漏れする危険があるから。

## ビジネス価値
- 上限値・境界チェック（圧縮ストリーム／未圧縮ストリーム双方）の変更点が `src/pdf_obj.rs` の 1 箇所に集約され、保守時の同期漏れリスクがなくなる。
- 出力 PDF・エラー型・エラー文言は現行と完全に同一で、利用者向け挙動は変わらない（測定方法: 既存の clean / redaction / pdf_text テストと新規境界テスト、`RUSTC_WRAPPER="" make ci` 全件）。
- 未圧縮 `/Contents` の上限超過を含む境界テストが共有ヘルパー側に揃い、各経路呼び出し側の文言維持もテストで固定される。

## 背景（現状と file:line）

- 共有ヘルパー（正）: `src/pdf_obj.rs:17-36`
  - `MAX_DECOMPRESSED_BYTES = 512 * 1024 * 1024`（`:21`）
  - `decode_stream_with_limit(stream, max_bytes)`（`:28-36`）は `stream.decompressed_content_with_limit(max_bytes)` を呼び、エラーを `PdfukeiError::PdfStructure("Failed to decode PDF stream (limit {max_bytes} bytes): {e}")` に写像する。
  - 利用側は `src/pdf_text/extract.rs:8,64`、`src/pdf_text/cmap.rs:7,98`、`src/metadata/xmp.rs:12,120`。`pdf_obj.rs:355-358` のテストが圧縮・未圧縮の境界を固定している。
  - lopdf `0.48` の `decompressed_content_with_limit` は `/Filter` 無しの未圧縮ストリームでも `content.len() > max_output` を検査し、`DecompressError::MemoryLimitExceeded` を返す（`lopdf-0.48.0/src/object.rs:923-954`）。
- clean 側のローカル再定義: `src/clean/compose.rs:36,528-579`
  - `const MAX_DECOMPRESSED_PAGE_BYTES: usize = 512 * 1024 * 1024;`（`:36`）が共有定数と同値を重複定義。
  - `decode_stream`（`:558-560`）→ ローカル `decode_stream_with_limit`（`:562-579`）。`/Filter` ありは `decompressed_content_with_limit` に「Failed to decode page stream (limit {max_bytes} bytes): {e}」、`/Filter` なしは独自に長さ検査して「Page content stream exceeds limit ({max_bytes} bytes)」を返す。未圧縮分岐が独自実装になっている。
  - ローカル境界テスト `decode_stream_with_limit_rejects_expansion_beyond_limit`（`:795-805`）も共有テストと重複。
- redaction ページコンテンツ: `src/redact/mod.rs:36,201-208`
  - `MAX_DECOMPRESSED_BYTES` を `pdf_obj` から import（`:36`）しているが、`decompressed_content_with_limit` を直接呼び、「cannot decode page content (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}」を `err(page_number, ...)` で包む（`:201-208`）。
- redaction 画像データ: `src/redact/raster.rs:7,732-739`
  - `super::MAX_DECOMPRESSED_BYTES` を再経由で参照し、`decompressed_content_with_limit` を直接呼んで「cannot decode image data (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}」を `err(page_number, ...)` で包む（`:732-739`）。
- 問題: 上限変更時に `MAX_DECOMPRESSED_BYTES` と compose のローカル定数・独自未圧縮分岐が同期されず、redaction の 2 箇所も共有ヘルパーの写像契約から外れている。

## BDD受け入れシナリオ

```gherkin
Scenario: 共有ヘルパーが圧縮・未圧縮ストリームの 512MiB 上限と境界を一貫して強制する
  Given 圧縮ストリームと未圧縮ストリームを任意の上限 max_bytes で用意する
  When decode_stream_with_limit が max_bytes ちょうど／max_bytes+1 の出力で呼ばれる
  Then ちょうどは成功して全バイトを返し、+1 は PdfukeiError::PdfStructure で失敗し上限値を含む
  And compose はローカル定数・ローカル decode_stream_with_limit を持たず共有ヘルパーを呼ぶ

Scenario: clean のページコンテンツデコードは既存のエラー文言と出力を維持する
  Given /Filter あり／なしの /Contents ストリームで上限を超える PDF がある
  When clean のページコンテンツ読み込みが上限超過を検出する
  Then /Filter ありは "Failed to decode page stream (limit N bytes): ..." を含む PdfStructure が返る
  And /Filter なしは "Page content stream exceeds limit (N bytes)" を含む PdfStructure が返る
  And 正常なページの clean 出力 PDF は変更前とバイト一致する

Scenario: redaction のページコンテンツ・画像デコードは既存のエラー写像を維持する
  Given redaction 対象ページのコンテンツストリームまたは画像ストリームが上限を超える
  When --redact-hidden のデコード処理が失敗する
  Then ページ番号付きで "cannot decode page content (limit 536870912 bytes): ..." または "cannot decode image data (limit 536870912 bytes): ..." が返る
  And 正常な redaction 出力 PDF の隠し側除去結果は変更前とバイト一致する
```

## 受け入れ基準
- [ ] `src/clean/compose.rs` のローカル `MAX_DECOMPRESSED_PAGE_BYTES` とローカル `decode_stream_with_limit`（独自未圧縮分岐を含む）を削除し、`src/pdf_obj.rs` の共有定数・共有ヘルパーを利用している
- [ ] 共有デコードヘルパーが上限値・圧縮／未圧縮の境界検査を 1 箇所で担い、呼び出し側は既存のエラー文言・エラー型（`PdfukeiError::PdfStructure`、redaction の `err(page_number, ...)`）を変えずに写像できる（caller 側 `map_err` または共有の構造化エラーで維持）
- [ ] `src/redact/mod.rs:201-208` と `src/redact/raster.rs:732-739` の `decompressed_content_with_limit` 直接呼び出しを共有ヘルパー経由に統一し、既存のページ番号付きエラー文言を維持している
- [ ] `MAX_DECOMPRESSED_BYTES` は 512MiB（`512 * 1024 * 1024`）のまま 1 定義のみで、`pdf_obj` の既存境界テストに加え compose の未圧縮超過文言・redaction の 2 文言を固定するテストがある
- [ ] 正常系の clean / redaction 出力 PDF が変更前とバイト一致し、既存テストの削減・緩和がない
- [ ] `RUSTC_WRAPPER="" make ci` が全件パスする

## テスト戦略（t_wadaスタイル）
### 単体テスト
- `src/pdf_obj.rs`: 既存 `decode_stream_with_limit_enforces_boundary_and_reports_limit`（圧縮境界・未圧縮境界・512MiB 定数）を維持。共有ヘルパーの写像が呼び出し側の文言を壊さないことを検証するケースを必要に応じ追加。
- `src/clean/compose.rs`: ローカル境界テストを共有ヘルパー直接テストへ整理しつつ、`collect_page_content_bytes` 経由で `/Filter` あり上限超過（"Failed to decode page stream (limit ... bytes)"）と `/Filter` なし上限超過（"Page content stream exceeds limit (... bytes)"）の文言を pin するテストを置く（上限を小さく指定できるテスト用入口を使う）。
- `src/redact/mod.rs` / `src/redact/raster.rs`: 上限超過時にページ番号付き既存文言が返ることを直接 pin する（既存テストがあれば維持、なければ追加）。

### 統合・E2Eテスト
- 既存の clean / redaction 統合テスト・E2E（`make ci` に含まれる全件）が無変更でパスし、正常系出力不変を確認する。

### 負の検証
- 共有ヘルパーか compose の未圧縮分岐の上限比較を緩めると境界テストが FAIL することを一時変更で確認（コミットには含めない）。
- エラー文言を変える変更で pin テストが FAIL することを確認。

## 実装アプローチ
- **Outside-In / Red-Green-Refactor**: 先に compose の未圧縮超過文言と redaction の 2 文言、共有ヘルパーの境界テストが通ることを確認（必要なら現状で RED にならないことを整理）→ 共有ヘルパーの錯誤マッピング API を確定 → compose / redact を共有ヘルパーへ寄せてグリーンにする。
- 共有ヘルパーの設計案: `pdf_obj` に lopdf エラーをそのまま返す／呼び出し側のコールバックで写像する下位ヘルパー（例: `decompress_stream_with_limit` と既存 `decode_stream_with_limit` の薄いラッパー）を置き、既存の `decode_stream_with_limit` の文言と挙動は他利用者のため不変に保つ。未圧縮上限超過とフィルタデコード失敗を呼び出し側が区別できるよう、必要な場合は構造化した失敗種別（例: 上限超過かデコード失敗か、ストリームが未圧縮か）を返す。
- compose は共有ヘルパーを使い、`/Filter` ありは「Failed to decode page stream (limit N bytes): {e}」、`/Filter` なしは「Page content stream exceeds limit (N bytes)」（既存どおり末尾の `: {e}` なし）へ `map_err` で写像する。
- redact の 2 箇所は共有ヘルパー + 既存 `err(page_number, ...)` の文言で写像する。

## 見積もり
1 ストーリーポイント（根拠: 定数・ヘルパー整理と 3 呼び出し側の置換、文言 pin テストの追加。設計判断は既存文言維持のみで小）

## 技術的考慮事項
- 上限は **512MiB（`512 * 1024 * 1024` bytes）** を維持し、`MAX_DECOMPRESSED_BYTES` の 1 定義に統一する（compose のローカル定数は削除）。
- エラー文言は外部契約として不変:
  - `pdf_obj::decode_stream_with_limit`: `Failed to decode PDF stream (limit {max_bytes} bytes): {e}`
  - clean `/Filter` あり: `Failed to decode page stream (limit {max_bytes} bytes): {e}`
  - clean `/Filter` なし: `Page content stream exceeds limit ({max_bytes} bytes)`（サフィックスなし）
  - redact コンテンツ: `cannot decode page content (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}`（ページ番号付き）
  - redact 画像: `cannot decode image data (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}`（ページ番号付き）
- **未圧縮分岐**を共有化する際も、lopdf の `MemoryLimitExceeded` をそのまま compose の未圧縮文言へ流さないこと（現行文言はサフィックスなしで異なる）。境界条件は `len == max_bytes` 成功、`len == max_bytes + 1` 失敗を維持する。
- 正常系出力（clean の Layer 1 出力 PDF、redaction の再エンコード結果）・JSON・IPC 契約はバイト不変。依存クレート（lopdf `0.48`）や exact pin は変更しない。
- `decode_stream_with_limit` の他利用者（`pdf_text/extract.rs`, `pdf_text/cmap.rs`, `metadata/xmp.rs`）の挙動・エラー文言は変えない。

## 実装者向け注記

### 現状コードの確認（2026-12-31 時点）
```bash
sed -n '17,36p' src/pdf_obj.rs
sed -n '34,37p;528,579p;795,805p' src/clean/compose.rs
sed -n '34,37p;201,208p' src/redact/mod.rs
sed -n '1,10p;724,740p' src/redact/raster.rs
```
確認結果:
- `src/pdf_obj.rs:21` に `MAX_DECOMPRESSED_BYTES`、`:28-36` に共有 `decode_stream_with_limit`（`PdfStructure` でラップ）。
- `src/clean/compose.rs:36` に重複定数、`:558-579` にローカル実装（`:571-578` が未圧縮独自分岐）、`:795-805` に重複テスト。
- `src/redact/mod.rs:36` で `MAX_DECOMPRESSED_BYTES` import、`:201-208` で直接呼び出し。
- `src/redact/raster.rs:7` で `super::MAX_DECOMPRESSED_BYTES` を利用、`:732-739` で直接呼び出し。

### 実装手順
1. `src/pdf_obj.rs` に呼び出し側が既存文言へ写像できる共有デコード API（構造化失敗またはクロージャ写像）を用意し、既存 `decode_stream_with_limit` はその薄いラッパーとして文言を維持する。
2. `src/clean/compose.rs` のローカル定数・ローカル `decode_stream_with_limit`・未圧縮分岐を削除し、共有ヘルパー + 既存文言の `map_err` に置換する。重複テストは共有ヘルパーに対する文言 pin テストへ整理する。
3. `src/redact/mod.rs` と `src/redact/raster.rs` の直接呼び出しを共有ヘルパー経由にし、既存の `err(page_number, ...)` 文言を維持する。
4. `RUSTC_WRAPPER="" make ci` を実行し、全件パスと正常系出力不変を確認する。

### 落とし穴
- 共有ヘルパーの既存 `decode_stream_with_limit` のエラー文言を変えると `pdf_text` / `metadata` 側の既存契約が変わる。既存画面・テストの文言は維持すること。
- 未圧縮分岐の文言（"Page content stream exceeds limit (...)"）は filtered 側と異なるため、単純に共有ヘルパーのエラー文字列をそのまま `map_err` で展開すると文言が変わる。
- `/Contents` 配列の結合（`:535-550`）や空ストリーム、`Object::Null` の扱いは変えない。ストリーム 1 本ごとの上限適用タイミングを維持する。
- 容量境界の比較は `>` のまま（`== max_bytes` は成功）。オフバイワン化しない。

## Definition of Done
- [ ] 全 BDD シナリオがテストで検証されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` が全件パスする
- [ ] ドキュメント更新判断済み（内部リファクタでユーザー向け挙動・契約は不変。README/CHANGELOG 更新要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
