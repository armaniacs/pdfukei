# PBI: 透明テキスト埋め込み経路の本番 `unwrap` を排除し、壊れた PDF で panic しないようにする

ステータス: READY

優先度: 順位10 / RICE 3.2（Reach 4 × Impact 2 × Conf 0.8 / Effort 2）
依存: なし（他と並列可）

## ユーザーストーリー

OCR・透明テキスト埋め込みを使う利用者として、ページ辞書や `/Contents` が壊れた PDF を渡しても panic せず理由つきのエラーになってほしい、なぜなら `pdf_text/mod.rs` の本番コードに `unwrap` / `expect` が残り、内部不変条件が崩れた入力でプロセスが落ちる余地があるから。

## ビジネス価値

- malformed PDF に対する OCR 後処理の堅牢性を上げ、CLI/GUI がエラーとして扱えるようにする。
- 借用の再取得など冗長な `get_dictionary(...).unwrap()` を整理し、コードの意図を明確にする。
- 測定方法: ページ辞書欠損や不正な `/Resources` を持つ文書で `Result::Err` が返り、panic しないことをテストで確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: ページ辞書が欠けた文書に透明テキストを埋め込む
  Given 出力レイアウトが指すページ ID が辞書として解決できない Document がある
  When  透明テキスト層を埋め込む
  Then  アプリは panic せず PdfStructure エラーを返す

Scenario: 壊れた /Resources や /Contents でもエラーになる
  Given ページの /Contents や /Resources が期待外の型である、または参照先が欠けている PDF がある
  When  既存テキストを置換・埋め込みする
  Then  panic せず、どのページ・オブジェクトが不正かを示すエラーを返す

Scenario: 正常な PDF では従来どおり透明テキストを埋め込める
  Given 有効なページ辞書と埋め込み先ページを持つ文書がある
  When  OCR 結果を埋め込む
  Then  従来どおりテキスト抽出で OCR テキストが読める
```

## 受け入れ基準

- [ ] `src/pdf_text/mod.rs` の本番コードにある `unwrap()` と到達可能な `expect()`（少なくとも 729, 792, 881, 888, 902, 914-915 付近）を `Result` 伝播または事前に取得した値の再利用に置き換える
- [ ] ページ辞書・`/Contents`・`/Resources` の取得失敗が `PdfukeiError::PdfStructure` になる
- [ ] 既存の `extracts_literal_tj_tj_and_utf16be_pages` やテキスト埋め込みテストが通る
- [ ] 異常系の単体テストを追加し、panic せずエラーを返すことを確認する
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の OCR 透明テキスト E2E（`tests/e2e_transparent_text.rs`, `tests/pdf_text_embed.rs`）を回帰として通す。

### 統合テスト
- OCR 結果を埋め込む公開 API に対して、壊れた Document を渡した場合のエラー種別を確認する。

### 単体テスト
- `embed_transparent_text_layer` にページ辞書欠損・`/Contents` 不正・`/Resources` 参照欠損の Document を渡し、`Err(PdfStructure(_))` を返すことを確認する。
- 正常系テストで出力 PDF の再読込とテキスト抽出が従来どおりであることを確認する。

## 実装アプローチ

- Outside-In: 壊れた Document を渡すテストを先に追加し、現状の panic または Red を確認する。
- Red-Green-Refactor: `?` と借用スコープの整理で Green にし、既存テストを維持する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし。
- `doc.get_dictionary(page_id).unwrap()` は `page_map` から取得した ID が辞書である前提。`load_and_analyze` を経由した文書では満たされやすいが、公開 API 経由で任意の Document が来る可能性があるためエラー化する。
- `Contents` の `match` で `get(b"Contents")` と `get_mut(b"Contents")` を二重に呼んでいる箇所は、先に所有権を取るか `get_mut` 1 回で `match` することで借用を単純化できる。
- `expect("overlay font is built from the same page text")` は同一ページテキストからフォントを構築しているため不変条件だが、可能なら `ok_or_else` でエラー化する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "unwrap\(|expect\(" src/pdf_text/mod.rs
sed -n '715,745p' src/pdf_text/mod.rs
sed -n '760,925p' src/pdf_text/mod.rs
```

確認時点の該当箇所:
- `src/pdf_text/mod.rs:729`: `doc.get_dictionary(page_id).unwrap().get(b"Resources")`
- `src/pdf_text/mod.rs:792`: `ocr.expect("checked above")`
- `src/pdf_text/mod.rs:881`: `page_dict.get(b"Contents").unwrap().clone()`
- `src/pdf_text/mod.rs:888`: `page_dict.get_mut(b"Contents").unwrap()`
- `src/pdf_text/mod.rs:902`: `doc.get_dictionary(page_id).unwrap().get(b"Resources")`
- `src/pdf_text/mod.rs:914-915`: `doc.get_dictionary_mut(page_id).unwrap().set(...)`
- `src/pdf_text/mod.rs:643`: `font_cids.get(&ch).copied().expect(...)`

### 実装手順

1. `src/pdf_text/mod.rs` の tests に、壊れた Document を渡すと `Err(PdfStructure(_))` になるテストを追加する。
2. 各 `unwrap` を `map_err(|_| PdfukeiError::PdfStructure(...))?` や `ok_or_else` に置き換える。
3. `Contents` 更新は `match page_dict.get_mut(b"Contents")` の 1 回にして、`Object::Reference` / `Object::Array` / その他を処理する。
4. フォント CID 参照は `ok_or_else` でエラーにする。
5. `cargo test`（特に `pdf_text` と E2E）と `make ci` を実行する。

### 落とし穴

- `get_mut` で `Object::Array(items)` を変更する場合、`items.push` 中に同じ辞書への可変借用を持ち続けるため、`match` のパターン内で完結させる。
- `Resources` が共有参照のキャッシュ (`resources_cache`) の挙動を変えない。ページごとに inline 辞書を書き換える既存コメントの理由を維持する。
- エラー文言にページ番号やオブジェクト ID を残し、既存のエラー包み込みテストを壊さない。
- `unwrap` を減らすためのリファクタでテキスト埋め込み結果のバイト列や抽出結果を変えない。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
