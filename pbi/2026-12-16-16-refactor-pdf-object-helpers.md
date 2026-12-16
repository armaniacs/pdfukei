# PBI: PDF 低レベルオブジェクト操作ヘルパーを共通モジュールへ集約する

ステータス: READY

優先度: 順位1 / RICE 3.5（Reach 7 × Impact 1 × Conf 1.0 / Effort 2）
依存: なし

## ユーザーストーリー

保守担当として、PDF の参照解決・辞書取得・数値/矩形読み取りを 1 つの共通ヘルパーで行いたい。なぜなら今は `splitter` / `metadata` / `pdf_text` / `redact` がそれぞれ似た `deref_*` を実装し、壊れた参照の扱いも食い違っているからです。

## ビジネス価値

- 新しい PDF 機能を追加するとき、参照解決・型検査・エラー分類の重複実装を増やさない。
- 壊れた PDF に対する挙動をモジュール間で揃え、`deref_object` の実装差による暗黙のフォールバックをなくす。

## BDD受け入れシナリオ

```gherkin
Scenario: 壊れた参照を共通ヘルパーで一貫して扱う
  Given 存在しないオブジェクト ID への参照を含む辞書がある
  When  共通ヘルパーで参照を解決する
  Then  未解決であることが明示され、呼び出し側は同じ分類のエラーまたは None を扱える

Scenario: 既存の抽出・分割挙動を変えない
  Given 既存の PDF 分割・メタデータ埋め込み・透明テキスト抽出のテスト用 PDF がある
  When  共通ヘルパー経由に置き換えて処理する
  Then  出力とエラー文言は従来どおりで、既存のテストがすべて通る
```

## 受け入れ基準

- [ ] `src/pdf_obj.rs`（または同等の共通モジュール）に参照解決・辞書解決・数値/矩形取得・PDF テキスト文字列の encode/decode ヘルパーを集約する
- [ ] `src/splitter.rs`・`src/metadata.rs`・`src/pdf_text/mod.rs` の重複ヘルパーを共通ヘルパーへ置き換える
- [ ] `deref_object` の strict 版と best-effort 版の意図が型または名前で区別され、呼び出し側が暗黙にフォールバックしない
- [ ] 壊れた参照・欠損辞書・PDF 文字列 round-trip のテストを追加する
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI E2E と GUI バックエンドテストで挙動不変を確認する。

### 統合テスト
- splitter/metadata/pdf_text の既存テストをそのまま回帰として通す。

### 単体テスト
- `pdf_obj` の strict/best-effort 参照解決、欠損参照、辞書・数値・矩形・文字列変換を単体テストで固定する。

## 実装アプローチ

- 既存挙動をテストで pin してから共通ヘルパーへ置換する。
- エラー文言を変えない。strict と best-effort のどちらが必要かを呼び出し箇所ごとに確認する。
- Red-Green-Refactor。

## 見積もり

2 SP

## 技術的考慮事項

- `splitter.rs:586` の `deref_object` は `Result` で失敗を伝播する。
- `metadata.rs:570` は `Result<_, ()>` で失敗を握りつぶす best-effort 経路。
- `redact.rs:782` は未解決参照をそのまま `Object::Reference` として返す暗黙フォールバック（責務は PBI 18 で移行）。
- `pdf_text/mod.rs:175` の `deref_dict` と `metadata.rs:578-605` の PDF 文字列変換も対象。

## 実装者向け注記

### 現状コードの確認

```bash
grep -rn "fn deref_object\\|fn deref_dict" src/
grep -rn "fn parse_pdf_rect\\|decode_pdf_text_string\\|encode_pdf_text_string" src/
```

### 実装手順

1. 既存挙動をテストで pin する。
2. `src/pdf_obj.rs` に strict/best-effort ヘルパーを作る。
3. `splitter.rs`・`metadata.rs`・`pdf_text/mod.rs` を移行する（`redact.rs` は PBI 18 で移行）。
4. `make ci` を実行する。

### 落とし穴

- `metadata.rs` の大字/UTF-16BE 文字列 encode/decode は既存テストの期待値を変えない。
- 参照解決の失敗を `unwrap` や `unwrap_or(obj)` で握りつぶさない。
- 共有モジュール追加で `Cargo.lock` や公開 API を不要に変えない。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準の全項目を満たす
- [ ] `make ci` が通る
- [ ] ドキュメント（必要な場合）を更新済み
- [ ] コードレビュー完了
