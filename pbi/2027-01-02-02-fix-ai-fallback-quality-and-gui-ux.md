# PBI: フォールバック時の年度重複除去と日本語案内・2 行ファイル名入力欄を改善する

> **ステータス**: **DONE**（コミット: `ebfea18`）
> **ラウンド**: AI 命名・2 段階フォールバック（2027-01-02）— 台帳: [2027-01-02-00-backlog-ai-naming-fallback.md](2027-01-02-00-backlog-ai-naming-fallback.md)

## ユーザーストーリー
AI 提案の確認・承認を行う利用者として、万一ルールベースへフォールバックしても年度が重複しない読みやすいファイル名案が出て、フォールバック理由が行動可能な日本語で分かり、長い日本語ファイル名案を切らずに確認・編集したい、なぜなら現在は `2026年度_... 2026年度 ...` の重複や英語の生エラー露出、狭い 1 行入力欄での見切れが発生しているから

## ビジネス価値
- ルールベース縮退時の命名品質が向上し、ユーザーがファイル名を手直しする手間が減る（測定方法: `src/ai/heuristic.rs` の行中年度重複・空括弧・重複トークン単体テストが全件パスし、既存ゴールデン出力を壊さないこと）
- フォールバック時に「システム設定で有効化できる」「OCR をオンにする」など次の行動が分かる日本語案内を表示しつつ、`<details>` 内に原文を保持して調査可能性を保つ（測定方法: `gui/tests/ai_metadata.test.mjs` および `gui/tests/ocr_ai_controller.test.mjs`）
- 2 行折り返し `<textarea>`（改行自動除去＋`title` 全文同期）により、サイドバー幅でも長い日本語ファイル名案をそのまま確認・承認できる

## BDD 受け入れシナリオ

```gherkin
Scenario: ルールベース縮退時に行中の年度表記が重複せず整形される
  Given 表紙見出しに「江戸川学園取手中学校 2026年度 入学試験問題」とあり抽出年度が「2026年度」である
  When ルールベースエンジンがファイル名案を生成する
  Then ファイル名案に「2026年度」が重複して現れず余分な連続空白や空括弧が残らない

Scenario: 構造化フォールバック理由が日本語案内と折りたたみ原文で表示される
  Given 提案結果の fallbackReason に構造化コード付き文字列（例: apple_unavailable: [not_enabled] ...）が含まれる
  When GUI の提案カードを表示する
  Then 行動可能な日本語の説明文が表示され、詳細の折りたたみ内に原文がそのまま保持される
  And 未知フォーマットの文字列（例: fallback）でも後方互換で「フォールバック: fallback」が表示される

Scenario: 長い日本語ファイル名案を 2 行入力欄で全文確認・改行なしで承認できる
  Given 提案されたファイル名案がサイドバー 1 行幅を超える日本語文字列である
  When 提案カードを表示し、改行を含むテキストを入力して承認ボタンを押す
  Then 入力欄は 2 行表示かつ title 属性に全文を持ち、承認されるファイル名から改行文字が除去されている
```

## 受け入れ基準
- [x] `src/ai/heuristic.rs::strip_period_from_line` が行の任意位置（先頭・末尾・行中、全角数字/漢数字和暦の同値表現含む）の `period` を除去し、連続空白と空括弧 `()` / `（）` を整形する
- [x] `src/ai/heuristic.rs::extract_cover_parts` が連続空白・空括弧を整形し、正規化後同一となる重複トークンを除外する。既存ゴールデンテスト全件が変更なしでパスする
- [x] `gui/dist/ai_metadata.js` に純粋関数 `formatFallbackReason(reason)`（全 13 コード対応＋未知文字列後方互換）と `normalizeFilenameInput(value)` を追加する
- [x] `gui/dist/index.html`・`gui/dist/styles.css`・`gui/dist/ocr_ai_controller.js`・`gui/dist/app.js` を更新し、要約＋`<details>` 原文表示、2 行 `<textarea>` 化、`title` 同期、入力・承認時の改行除去を実装する
- [x] 既存の `gui/tests/ocr_ai_controller.test.mjs` の全アサーションが変更なしでパスし、新規テスト（13 コード＋未知文字列＋詳細折りたたみ＋`title` 同期＋改行除去）が追加・パスする
- [x] `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 make ci` がパスする

## テスト戦略（t_wada スタイル）

### E2E / コントローラテスト
- `gui/tests/ocr_ai_controller.test.mjs`: 構造化コード付き `fallbackReason` の要約・`<details>` 折りたたみ・原文表示、非フォールバック時のクリア、未知文字列 `"fallback"` の後方互換、`proposalFilename.title` 同期

### 単体テスト
- `src/ai/heuristic.rs`: 行中西暦年度、括弧内年度（空括弧除去）、全角・漢数字和暦の行中除去、重複トークン除外、既存ゴールデン維持
- `gui/tests/ai_metadata.test.mjs`: `formatFallbackReason` 全 13 コード・未知文字列・空/null、`normalizeFilenameInput` の `\n` / `\r\n` / 前後空白除去

## 実装アプローチ
- **Outside-In**: まず `heuristic.rs` と `gui/tests/` に失敗するテストを追加し、最小限の修正でグリーンにしてから整形する
- **後方互換**: `MetadataSuggestion` の JSON キー構成および `#proposal-fallback` サブ要素を持たないテスト用スタブへのフォールバックを維持する

## 見積もり
3 SP（`src/ai/heuristic.rs` 局所修正 + `gui/dist/` 5 ファイル + JS テスト 2 ファイル）

## 技術的考慮事項
- 依存関係: **PBI 01 完了後**（13 種の構造化エラーコード形式 `apple_(unavailable|failed): [<code>] <detail>` を共有）
- テスタビリティ: `formatFallbackReason` / `normalizeFilenameInput` は DOM 非依存の純粋関数として `gui/dist/ai_metadata.js` に配置する
- 非機能要件: ゼロビルド ES Modules 維持、外部依存追加なし、CSP/XSS 安全（`textContent` のみ使用し `innerHTML` 不使用）

## 実装者向け注記

### 現状コードの確認（着手前調査済み）
```text
src/ai/heuristic.rs:1060     strip_period_from_line は strip_prefix / strip_suffix のみ
src/ai/heuristic.rs:1143     extract_cover_parts の重複排除は完全一致のみ
gui/dist/index.html:406      <input type="text" id="proposal-filename">
gui/dist/index.html:413      <p id="proposal-fallback" hidden></p>
gui/dist/ocr_ai_controller.js:183 proposalFallback.textContent = `フォールバック: ${...}`
gui/tests/ocr_ai_controller.test.mjs:246 /^フォールバック: fallback$/ の既存アサーション
```
`formatFallbackReason`・`normalizeFilenameInput` は未実装であることを確認済み。

### 実装手順（縦スライス順）
1. `src/ai/heuristic.rs` に年度重複・空括弧・重複トークンの失敗テストを追加 → `strip_period_from_line` / `extract_cover_parts` を更新してグリーン確認
2. `gui/tests/ai_metadata.test.mjs` / `gui/tests/ocr_ai_controller.test.mjs` に失敗テストを追加
3. `gui/dist/ai_metadata.js` → `gui/dist/index.html` / `gui/dist/styles.css` → `gui/dist/ocr_ai_controller.js` / `gui/dist/app.js` を更新してグリーン確認

### 落とし穴
- `gui/dist/ocr_ai_controller.js` では `el.proposalFallbackSummary` が存在しないスタブ（既存テスト `makeEl()` 等）では `el.proposalFallback.textContent = formatted.summary` にフォールバックし、既存テストを壊さないこと
- `normalize_era_kanji` は全角数字を半角へ変換するが、`（第1回）` のような全角括弧は維持される。既存の `2023年度_〇〇学園中学校_入学試験問題（第1回）_社会` テストがそのまま通ることを必ず確認すること
- `innerHTML` は使わず、必ず `textContent` で描画すること

## 検証記録（2027-01-02）
- `node --test gui/tests/*.test.mjs`: 360 passed, 0 failed
- `cargo test -p pdfukei --lib ai::heuristic::tests`: 21 passed, 0 failed
- `RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 CLANG_MODULE_CACHE_PATH=/tmp/pdfukei-clang-module-cache make ci`: exit 0
- `RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 CLANG_MODULE_CACHE_PATH=/tmp/pdfukei-clang-module-cache TEST_RUNNER=cargo-test make test`: 計 1,127 passed, 0 failed, 0 ignored

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 既存ゴールデンテストおよび GUI テストが削減・緩和なしでパスする
- [x] `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1 make ci` がパスする
- [ ] コードレビューおよびリファクタリング確認完了（PR レビュー待ち）
- [x] `CHANGELOG.md` および本 PBI ステータス更新済み
