# PBI: OCR デッドチェーンの整理と `#[allow(dead_code)]` 恒久ブラインドスポットの解消

> **ステータス**: `TODO`（未実装）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の保守担当として、デッドコードが `#[allow(dead_code)]` で lint から隠れ続けないでほしい、なぜなら PBI 2026-12-29-09 で残したデッドチェーン root に付けた `#[allow(dead_code)]` は推移的に配下の未使用ヘルパまで警告を抑止し（rustc 挙動）、テスト専用の `extract_ocr_on_rendered_pages` も `cfg_attr` で非テストビルドに残り続けているため、将来のデッドコード混入を clippy `-D warnings` が検知できない恒久ブラインドスポットになっているから。

## 優先度
- 台帳: PBI 07（RICE 2.0: R2 I1 C1.0 E1 / 出所: PR #193 レビュー Suggestion 5）
- 依存関係: なし
- 分類: refactor（デッドコード削除・test ゲート化。生存関数の挙動・契約は不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `src/ocr/mod.rs:232-275`: `extract_ocr_from_pdf_file`（`:234` `#[allow(dead_code)]`）→ `extract_ocr_on_split_document`（`:258` `#[allow(dead_code)]`）は本番・テストとも呼び出し 0 の完全デッドチェーン（PBI 2026-12-29-09 で `pub(crate)` 降格＋「デッドチェーン root・削除候補」として doc 記録）
- rustc の `dead_code` 検査は、`#[allow(dead_code)]` が付いた関数の推移的な呼び出し先まで警告を抑止する（`#[allow(dead_code)] fn root(){ a(); } fn a(){ b(); } fn b(){}` が `-D warnings` で通る）
- `src/ocr/mod.rs:353-354`: `extract_ocr_on_rendered_pages` は ocr 内 inline 単体テストからのみ使用され、`#[cfg_attr(not(test), allow(dead_code))]` で非テストビルドの警告を抑止
- 生存する関連関数: `extract_ocr_on_split_document_with_progress`（`:278`）・`extract_ocr_on_split_document_with_progress_and_cancel`（`:297`）・`extract_ocr_on_rendered_pages_with_cancel`（`:365`）。`_with_cancel` は本番チェーン（`speculative.rs:780`・`pipeline.rs:47`・GUI `ocr.rs:120` 経由）から使われるため削除対象ではない

## ビジネス価値
- このチェーン由来の `#[allow(dead_code)]` / `cfg_attr(allow(dead_code))` が 0 件になり、`make ci`（clippy `-D warnings`）がデッドコード混入を再び検知できる（測定方法: ダミー dead helper を置いて clippy が検知することを負の検証で確認）
- 生存関数の契約・出力・テスト件数は不変で、コードベースから死んだ OCR バリアントが消える

## BDD受け入れシナリオ

```gherkin
Scenario: 完全デッドの OCR 関数チェーンが削除される
  Given extract_ocr_from_pdf_file と extract_ocr_on_split_document の呼び出しが本番・テストとも 0 件である
  When 両関数と不要な allow(dead_code) を削除する
  Then 全テストが green のまま、このチェーン由来の allow(dead_code) が 0 件になる

Scenario: テスト専用 OCR 関数が非テストビルドに残らない
  Given extract_ocr_on_rendered_pages は ocr の inline 単体テストからのみ呼ばれる
  When cfg(test) ゲートへ切り替える
  Then 非テストビルドで dead_code 警告なし・テストビルドで既存 inline 単体テストが green を維持する
```

## 受け入れ基準
- [ ] 再 grep で本番・テストとも呼び出し 0 を確認したうえで `extract_ocr_from_pdf_file`・`extract_ocr_on_split_document` を削除する
- [ ] このチェーン由来の `#[allow(dead_code)]` を削除する
- [ ] `extract_ocr_on_rendered_pages` の `#[cfg_attr(not(test), allow(dead_code))]` を `#[cfg(test)]`（または同等の限定）へ切り替え、inline 単体テストが green を維持する
- [ ] 生存関数（`extract_ocr_on_split_document_with_progress` / `_with_cancel`・`extract_ocr_on_rendered_pages_with_cancel`）の挙動・可視性・契約は不変
- [ ] 負の検証: ダミーの未使用ヘルパを置いて clippy `-D warnings` が dead_code を検知することを確認（allow ブラインドスポット解消の立証）→ 復元
- [ ] 既存テストの削減・緩和なし（テスト件数は不変）・`RUSTC_WRAPPER="" make ci` 全緑

## テスト戦略
- 型検査 / clippy: `cargo clippy -p pdfukei --all-targets -- -D warnings`（削除後に警告 0）と `cargo check -p pdfukei --lib --profile test`
- 回帰: `cargo test -p pdfukei --lib ocr::`（inline テスト含む）・統合テスト・`make ci` 全件が無変更で green
- 負の検証: 未使用ヘルパを一時的に配置 → clippy が `dead_code` を FAIL → 復元後 PASS（コミットには含めない）
- e2e: `make e2e-app`（最終ゲート）

## 見積もり
- 1 SP（根拠: デッド 2 関数の削除＋gate 切替＋不要 import 整理。新規構造なし）

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "extract_ocr_from_pdf_file\|extract_ocr_on_split_document\b" src/ gui/ tests/
grep -n "allow(dead_code)\|cfg_attr" src/ocr/mod.rs
grep -rn "extract_ocr_on_rendered_pages\b" src/ tests/
```
既実装確認済み（2026-12-30 実測）: デッドチェーンと `allow(dead_code)` が `src/ocr/mod.rs:234,258,353` に現存（未対処）。

### 実装手順
1. Outside-In: まず `cargo check` と `cargo test -p pdfukei --lib ocr::` の現状を確認し、削除対象の呼び出し 0 を grep で確定する
2. デッドチェーン（`extract_ocr_from_pdf_file`・`extract_ocr_on_split_document`）と不要 import を削除する
3. `extract_ocr_on_rendered_pages` を `#[cfg(test)]` ゲートへ変える（inline テストの参照箇所と import を確認）
4. clippy `-D warnings`・`make ci` を通す
5. 負の検証（ダミー dead helper で clippy 検知）を実施し記録する

### 落とし穴
- `extract_ocr_on_rendered_pages_with_cancel` は本番チェーンから呼ばれる。デッド扱いで削除しないこと
- デッドチェーンの削除で `use`（`OcrBackend`・`Path` 等）が未使用になる可能性がある。clippy で確認して整理する
- `#[cfg(test)]` にするとテストビルド以外で関数自体が存在しなくなる。inline テストが `#[cfg(test)]` 内にあることを確認する
- PBI 2026-12-29-09 のアーカイブ済み文書の「削除候補」記述は履歴として残す

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`）
- [ ] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
