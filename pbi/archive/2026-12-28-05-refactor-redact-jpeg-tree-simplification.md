# PBI: `redact` の JPEG マーカー走査・画像 dispatch・CCITT/色空間処理を整理する

> ステータス: **DONE**（2026-12-28 起票・挙動不変リファクタリング完了）

## ユーザーストーリー
墨消し機能の保守担当として、JPEG メタデータ解析と除去で重複するマーカー走査、画像ツリーの重複 dispatch、CCITT の不要 clone、配列 ColorSpace の再列挙を整理したい、なぜなら JPEG 境界条件の修正が 2 実装に分かれていると片方だけ直す取りこぼしが起きるから

## ビジネス価値
- JPEG マーカーの境界条件（0xFF 連続・長さ検証・SOI/EOI/RST）を 1 実装にし、墨消し漏れ・誤判定の修正漏れを防ぐ
- 可視ブロック判定の再計算と不要コピーをなくし、墨消し結果の決定性を読みやすく保つ
- 墨消し済み PDF の出力・除去されるメタデータ・エラー文言は完全に不変（測定方法: `redact_hidden*` 統合テスト全緑 + 新規単体テスト）

## 優先度
- 順位: 3 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **3.60**（Reach=6 / Impact=2 / Confidence=0.90 / Effort=3.0 SP）
- 依存関係: なし（Batch 1）

## BDD受け入れシナリオ

```gherkin
Scenario: 同一の JPEG が解析時と除去時で同じマーカー境界を認識する
  Given マーカー長・0xFF パディング・RST/SOI/EOI を含む複数の JPEG バイト列がある
  When 共有マーカー走査でメタデータ解析とメタデータ除去を行う
  Then 両者は同じセグメント列を認識し、除去後の画像データは変更前とバイト一致する

Scenario: 墨消し対象ブロックの可視判定が従来と一致する
  Given 境界にまたがる複数の墨消し矩形と 8x8 ブロックがある
  When JPEG 係数ブロックの可視判定と再エンコードを行う
  Then 可視/不可視ブロックの集合と出力係数は変更前と一致する

Scenario: ImageKind ごとの墨消しと SMask/Mask 処理が従来と同じ結果を返す
  Given CCITT・JPEG・raw 画像と SMask/Mask を持つページがある
  When 画像ツリーを墨消しする
  Then 各ストリームの墨消し・マスク処理・カラースペース解釈は変更前と同一である
```

## 受け入れ基準
- [x] `src/redact/jpeg.rs:40-64` `parse_jpeg_meta` と `399-430` `strip_jpeg_metadata_segments` の JPEG マーカー走査を共通のセグメントイテレータ/パーサへ統合する（マーカー列挙・長さ検証・エラー文言維持）
- [x] `src/redact/jpeg.rs:321-338`, `344-367`, `363` の可視ブロック判定を 8x8 の可視 bool 配列 1 回計算へ整理し、不要な `let _ = (nx, ny);` dead binding を除去する
- [x] `src/redact/tree.rs:52-64`, `94-107` の base / SMask・Mask dispatch 重複を `redact_stream_by_kind(...)` 等へ抽出する
- [x] `src/redact/ccitt.rs:113-123` の `rows.clone()` による全体差し替えを `rows.iter_mut()` の直接変更へ整理する（出力ビット列同一）
- [x] `src/redact/raster.rs:505-534`, `542-552` の配列 ColorSpace 分岐から `CalGray`/`CalRGB`/`Lab` の再列挙を外し、`color_space_name_components` の既存フォールバックへ委ねる（Indexed/ICCBased/DeviceN の特殊処理は維持）
- [x] キャンセル判定重複（`src/redact/mod.rs:79-81`, `89-91`）は PBI 03 の共有ヘルパへ委ね、本 PBI では触らない（03 未実施なら先に 03 を実施）
- [x] 画像データ・除去セグメント・エラー文言・ログを変更しない
- [x] JPEG マーカー境界、可視ブロック、ColorSpace フォールバックの単体テストを追加し、`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の `--redact-hidden` 関連既存ケースを変更なしで全緑にする

### 統合テスト
- `tests/integration/redact_hidden.rs`、`tests/integration/redact_hidden_slice2.rs` を変更なしで全緑にする（墨消し済み PDF のバイト/ページ内容検証）

### 単体テスト
- JPEG パーサ: 通常 APPn/COM、0xFF パディング、長さ不正、SOI/EOI/RST、空データ
- 可視ブロック: 矩形がブロック境界・画像外・複数矩形に跨るケース
- `redact_stream_by_kind` の ImageKind 全網羅（base とマスクで同一結果）
- CCITT の `iter_mut` 化前後で出力バイト一致、ColorSpace 名解決の各分岐

## 実装アプローチ
- **Outside-In**: 既存 `redact_hidden*` テストをベースライン green にし、JPEG 走査と可視ブロックの特性テストを先に固定
- **Red-Green-Refactor**: 共通パーサ抽出→呼び出し 2 箇所置換→単体テスト、を機能単位で実施
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `jpeg.rs` のマーカー走査統合・可視ブロック整理
  3. `tree.rs` の dispatch 抽出と `ccitt.rs`/`raster.rs` 整理
  4. 単体テスト追加 → `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（03 完了後だと `redact/mod.rs` の競合なし）
- テスタビリティ: JPEG 走査と可視判定は純粋関数として単体テスト可能
- 非機能要件: 墨消し漏れ防止が最優先。画像バイト・除去対象・ログ文言を変えない。`I3` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "fn parse_jpeg_meta|fn strip_jpeg_metadata_segments|let _ = \(nx, ny\)" src/redact/jpeg.rs
rg -n "ImageKind|redact_image" src/redact/tree.rs
rg -n "rows.clone\(\)" src/redact/ccitt.rs
rg -n "CalGray|CalRGB|Lab|color_space_name_components" src/redact/raster.rs
```
確認結果:
- JPEG マーカー走査は `parse_jpeg_meta` と `strip_jpeg_metadata_segments` に別実装で存在
- `redact_jpeg_coefficients` 内で可視判定ループが 2 回反復し、`let _ = (nx, ny);` が残存
- `redact_image_tree` の base/SMask dispatch が重複
- `ccitt_redact_stream` は `rows.clone()` 後に全体差し替え
- `raster.rs` の ColorSpace 分岐に `CalGray`/`CalRGB`/`Lab` の再列挙がある

### 実装手順
1. `redact_hidden*` とユニットテストのベースライン確認
2. JPEG マーカーセグメントの共通イテレータを実装し、解析/除去を移行（単体テスト追加）
3. 可視ブロック bool 配列化、dead binding 削除
4. `tree.rs` dispatch ヘルパ抽出、`ccitt.rs` `iter_mut` 化、`raster.rs` フォールバック化
5. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- JPEG マーカー走査は 0xFF の連続読み飛ばしと、RST0〜RST7・SOI/EOI に長さフィールドがない点が境界。エラー/途中終了時の扱いを旧実装と一致させる
- 墨消し結果は画像バイトに直結する。可視ブロック判定の `full_cx/full_cy` と `rects` 比較の不等号を変えない
- `raster.rs` の特殊 ColorSpace 処理順（Indexed/ICCBased/DeviceN）を壊さない
- `redact/mod.rs` のキャンセル判定は 03 の所有。重複変更を避ける

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（墨消し漏れ・除去対象不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）
- 変更ファイル:
  - `src/redact/jpeg.rs`: 共通 `JpegSegments`/`JpegSegment` を追加し `parse_jpeg_meta` と `strip_jpeg_metadata_segments` を移行（既存のエラー文言・0xFF パディング・SOI/EOI/RST/長さ検証を維持）。可視サンプル判定を `[[bool; 8]; 8]` で 1 回計算に統一し、dead binding を削除。JPEG 境界・可視ブロックの単体テストを追加。
  - `src/redact/tree.rs`: base / SMask・Mask の dispatch を `redact_stream_by_kind` に共通化。ImageKind 全網羅とマスク同一結果の単体テストを追加。
  - `src/redact/ccitt.rs`: `rows.clone()` を `rows.iter_mut()` の直接変更に変更。出力ビット列一致・決定性の単体テストを追加。
  - `src/redact/raster.rs`: 配列 ColorSpace の `CalGray`/`CalRGB`/`Lab` 分岐を削除して `color_space_name_components` へ委譲。Indexed/ICCBased/DeviceN は維持。ColorSpace 名解決と特殊分岐の単体テストを追加。
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` 全緑（nextest 816 passed / 0 failed、JS 255 passed、シェル・Python・JSON 検査 OK）。`src/redact/mod.rs` は未変更。
