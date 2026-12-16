# PBI: 検査・メタデータの直列化 DTO を core に一本化し、フロントエンド定数の一致をテストで固定する

優先度: 順位3 / RICE 3.5（Reach 7 × Impact 1 × Conf 1.0 / Effort 2）
依存: なし

## ユーザーストーリー

保守担当として、PDF 検査結果やメタデータ提案にフィールドを追加したとき、CLI・GUI・フロントエンドの JSON 契約を 1 箇所の変更で揃えたい。なぜなら今は同じ内容を 3 箇所に手書きしており、同期漏れが静かに起きるからだ。

## 背景

- 検査結果の項目は `src/preview.rs:212` の `inspection_to_json`、`gui/src-tauri/src/main.rs:383`〜`:432` の `PageInspectionDto` / `InspectResponse`、`:588`〜`:643` の手作業マッピングに三重定義されている。
- テキスト層サマリーも `src/main.rs:596` の `text_layer_json` と GUI の `TextLayerPageDto` / `TextLayerSummaryDto`（`:420`〜`:432`、`:614`〜`:629`）で二重定義。
- メタデータ提案も `src/ai/mod.rs:49` の `MetadataSuggestion::to_json` と GUI の `MetadataDto`（`:214`〜`:236`）で二重定義。
- クロス言語の定数も手動同期: `gui/src-tauri/src/main.rs:55` の `MAX_ENCODED_BODY_LEN` と `gui/dist/report.js:9` の `MAX_ENCODED_BODY_LENGTH`、`src/ocr/engine.rs` の `DEFAULT_ENGINE_ID` と `gui/dist/ai_metadata.js:10` の既定エンジン。同期を検査するテストがない。

## BDD 受け入れシナリオ

```gherkin
Scenario: core の検査 DTO が GUI の応答を決める
  Given 任意の PDF を検査する
  When  GUI の inspect_pdf_file が応答を返す
  Then  ページ項目と文書項目は core の DTO から生成され、GUI 側に手作業のフィールド列挙がない

Scenario: CLI の JSON 契約が変わらない
  Given --dry-run --format json で検査する
  When  JSON を読む
  Then  既存の snake_case キー集合と値が従来どおりである

Scenario: フロントエンド定数が Rust の定数と一致する
  Given フロントエンドの定数ファイルと Rust のソースがある
  When  node の契約テストを実行する
  Then  issue URL・本文長上限・既定 OCR エンジンが Rust 側と一致する
```

## 受け入れ基準

- [x] GUI の検査・テキスト層・メタデータ DTO を core の単一定義（Serialize 付き DTO または変換関数）から生成し、GUI 側の手作業フィールド列挙を削除する
- [x] `inspection_to_json` と CLI の `text_layer_json` の出力キー集合・値は従来と同一で、既存テストが通る
- [x] メタデータ提案の GUI 応答は `MetadataSuggestion` から直接導出し、`MetadataDto` の重複定義をなくす
- [x] GUI の JSON は camelCase 契約を維持している
- [x] issue URL・`MAX_ENCODED_BODY_LEN`・既定 OCR エンジンについて、JS と Rust の一致を確認する自動テストを追加する
- [x] `make ci` が通る

## テスト戦略

- 単体テスト（Rust）: core DTO の snake_case / camelCase 契約と、新フィールド追加時にマッピング漏れをコンパイルエラーにする構造。
- 単体テスト（Node）: 定数パリティテストを `gui/tests/` に追加。
- 既存の `preview.rs` と `gui` の DTO テストを維持。

## 見積もり

2 SP

## 技術的考慮事項

- core に `serde` の derive を追加する（既に依存ツリーに存在し、ピュア Rust 制約に影響しない）。
- CLI の JSON 契約は `docs/cli.html` に文書化されているため、snake_case のキー名・キー集合を変えない。
- Tauri の `Command` 戻り値は `Serialize` を満たせばそのまま返せる。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準の全項目を満たす
- [x] コードレビュー完了
- [x] `make ci` が通る
