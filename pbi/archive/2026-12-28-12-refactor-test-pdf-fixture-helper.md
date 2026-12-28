# PBI: テストの PDF フィクスチャ生成ヘルパを共有化する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
テスト保守担当として、複数のユニットテストモジュールに重複する Page/Pages/Catalog からなる最小 PDF Document 構築コードを共有テストヘルパへ寄せたい、なぜなら同じフィクスチャ生成が散在し、テスト追加時にコピーが増え続けてテストコードの本質が埋もれるから

## ビジネス価値
- 最小 PDF ドキュメント生成を 1 箇所にし、テスト追加時のボイラープレートを削減する
- 既存テストの検証内容・テスト数・アサーションは変更せず、テストの保守性のみを改善する（測定方法: 全 Rust テストが同数以上で全緑）

## 優先度
- 順位: 10 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **1.80**（Reach=4 / Impact=1 / Confidence=0.90 / Effort=2.0 SP）
- 依存関係: なし（Batch 2。テストのみの変更で本体ファイルとは原則非干渉）

## BDD受け入れシナリオ

```gherkin
Scenario: 共有フィクスチャが各テストの従来の最小 PDF と同じ構造を持つ
  Given ページサイズ・内容ストリーム・リソース有無を指定する
  When 共有ヘルパで Document を生成する
  Then Catalog→Pages→Page の参照構造と MediaBox/Contents/Resources は従来の各テストの構築結果と一致する

Scenario: 共有フィクスチャ移行後も既存テストの検証力が変わらない
  Given 最小 PDF を自前で構築していたユニットテスト群がある
  When 共有ヘルパ利用へ置き換えてテストスイートを実行する
  Then テスト件数・アサーション・テスト名は削減されず、全件が従来どおり成功する
```

## 受け入れ基準
- [x] ユニットテスト用の共有フィクスチャヘルパ（例: `src/test_support.rs` を `#[cfg(test)]` で公開、または既存テスト支援モジュール）を追加し、最小 PDF Document 構築（ページサイズ・内容・リソース・カタログ/Pages 接続・保存バイト化）を 1 箇所に集約する
- [x] 以下の重複構築を共有ヘルパへ移行する（テスト内容・期待値は変えない）: `src/metadata.rs:696` `minimal_doc`、`src/splitter.rs:996` `tiny_doc`、`src/splitter.rs:1133` `single_page_pdf_bytes`、`src/clean/enhance/apply.rs:584` `session_test_doc`、および調査で確認した `src/clean/encode.rs` 付近・`src/clean/compose.rs`・`src/pdf_text/tests.rs`・`src/clean/plan.rs`・`src/preview/tests.rs`・`src/pdf_obj.rs` 等の同型構築
- [x] 各テスト固有の差分（Rotate、透明グループ、TrimBox/BleedBox/ArtBox、UserUnit、複数ページ等）は引数またはヘルパ利用後の上書きで表現し、無理に 1 関数へ詰め込まない
- [x] 統合/E2E テスト用の既存 `tests/common` ヘルパと重複しない配置にする（ユニットテストは crate 内 `#[cfg(test)]`、統合は `tests/common`）
- [x] テスト件数・テスト名・アサーションを削減・緩和しない
- [x] 共有ヘルパ自体の単体テスト（1 ページ/複数ページ・内容あり/なし・保存ラウンドトリップ）を追加し、`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` は変更対象外だが、`RUSTC_WRAPPER="" make ci` 全体の一環として既存どおり全緑を確認する

### 統合テスト
- `tests/integration/*` は既存ヘルパ（`tests/common/`）を使い続け、変更しない。リグレッションがないことを全体実行で確認する

### 単体テスト
- 共有ヘルパの生成物: Catalog/Pages/Page の参照、MediaBox、Contents、Resources、`save_to` のラウンドトリップ
- 移行対象各モジュールの既存テストが同数・同内容で green であること（テスト一覧の差分確認）

## 実装アプローチ
- **Outside-In**: 変更前後で `cargo test --workspace` のテスト件数と名前を記録してから移行
- **Red-Green-Refactor**: ヘルパとヘルパ自身のテストを追加 → 1 モジュールずつ移行 → モジュール単位でテスト実行
- 縦スライス順:
  1. ベースラインのテスト件数/名前を取得し `cargo test --workspace` green を確認
  2. `#[cfg(test)]` 共有フィクスチャモジュールを追加し自己テストを追加
  3. `metadata.rs` → `splitter.rs` → `clean/enhance/apply.rs` → 残りの同型構築を順次移行
  4. `RUSTC_WRAPPER="" make ci`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: `lopdf` は既に dev/通常依存。`#[cfg(test)]` で本番バイナリに含めない
- 非機能要件: テストのみの変更で本番コードの挙動・公開 API・バイナリサイズに影響しない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "fn (minimal_doc|tiny_doc|single_page_pdf_bytes|session_test_doc)" src tests --glob '*.rs'
rg -n "Document::with_version" src --glob '*.rs'
```
確認結果:
- 上記 4 つの名前付きヘルパが各テストモジュールに重複
- `Document::with_version` を使う同型構築が `src/pdf_text/tests.rs`（12 箇所）ほか複数テストファイルに存在
- `tests/common` は統合/E2E 用で、ユニットテストからは直接共有されていない

### 実装手順
1. `cargo test --workspace -- --list` 等でテスト一覧を保存し、ベースライン全緑を確認
2. `src/test_support.rs`（または既存の test 用モジュール）に最小 PDF 生成ヘルパを追加し `lib.rs` へ `#[cfg(test)] mod test_support;` を登録
3. `metadata.rs` の `minimal_doc` から置換し、固有フィールドは上書きで表現
4. `splitter.rs` の `tiny_doc` / `single_page_pdf_bytes`、`enhance/apply.rs` の `session_test_doc`、その他同型箇所を移行
5. 変更前後でテスト一覧・件数を比較し、`RUSTC_WRAPPER="" make ci`

### 落とし穴
- 各フィクスチャは微妙にページサイズや `/Contents`・`/Resources` の有無が違う。共有ヘルパの既定値に寄せてテスト入力を変えない
- テスト名・アサーションを変更しない。移行は「構築コード」だけに限定する
- `#[cfg(test)]` モジュールは統合テスト（`tests/` から見える公開 crate）では利用できない。統合テストは `tests/common` のままにする
- テストヘルパの追加で未使用警告が出ないよう、実際に使う箇所だけを定義する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] テスト件数・内容が削減されていないことを確認
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- 新設: `src/test_support.rs`（`#[cfg(test)]` 共有ヘルパ + 自己テスト 3 件）
- 登録: `src/lib.rs`（`#[cfg(test)] mod test_support;` のみ追加）
- 移行: `src/metadata.rs`, `src/splitter.rs`, `src/clean/enhance/apply.rs`, `src/clean/enhance/tests.rs`, `src/clean/encode.rs`, `src/clean/compose.rs`, `src/clean/plan.rs`, `src/clean/orientation.rs`, `src/pdf_text/tests.rs`, `src/preview/tests.rs`, `src/pdf_obj.rs`, `src/pipeline.rs`, `src/ocr/render.rs`, `src/speculative.rs`, `src/detector/direction.rs`
- 更新: 本 PBI ファイルのみ（本番ロジック・公開 API・`tests/common`・他 PBI は未変更）

### ヘルパ構成
- `PageSpec` / `PdfBuilder`: ページサイズ（整数/実数/明示 MediaBox）、内容ストリーム（なし/空/バイト/Stream/既存 ID）、Resources（なし/空/辞書/任意オブジェクト）、Parent 省略、任意の追加辞書項目を指定可能
- `document_with_pages` / `single_page_document` / `single_page_document_bytes` / `empty_document` / `document_bytes`: Catalog→Pages→Page 接続と保存を集約
- 固有差分（Rotate/Group/TrimBox/BleedBox/ArtBox/UserUnit/Annots/Metadata 等）は `PageSpec::extra` または構築後の上書きで表現

### テスト結果
- ベースライン（移行前）: lib ユニットテスト 493 件
- 移行後: lib ユニットテスト 496 件（既存 493 件の名前・アサーションは全て維持、ヘルパ自己テスト 3 件を追加）
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: 全緑（850 tests passed, 0 skipped。fmt / clippy -D warnings / 各種検査含む）
- `pbi/archive/` へのアーカイブと台帳更新は、本タスクの編集禁止範囲（他 PBI・archive 非編集）に従い未実施
