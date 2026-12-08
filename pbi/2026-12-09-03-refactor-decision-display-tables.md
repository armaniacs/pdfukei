# PBI: Decision表示テーブルの重複集約

## 優先度

- 順位: 3位
- RICE: 3.0 (Reach 3 / Impact 1 / Confidence 1.0 / Effort 1)
- 分類: Quick Win
- 依存: C2の後に着手すること

## ユーザーストーリー

保守担当者として、同一 `SplitDecision` に対する表示分岐を一箇所に集約してほしい、なぜなら表示文言の変更時に複数箇所を同時に編集しなくて済むようにするためだから。

## 背景

以下は確認済み事実のみである。推測は含まない。

- `src/detector/mod.rs:294-383` の `PageDetection::format_log` と `src/preview.rs:272-355` の `describe_decision` は、同一の `SplitDecision` に対する2つの網羅 `match` である。
- `src/detector/mod.rs:116-129` の `FromStr for PageOverride` と `src/cli.rs:178-208` の `page_overrides` (5群手書きマップ) と `gui/src-tauri/src/main.rs:99-124` の `parse_page_overrides` ("auto" 素通し付き) は、三重実装である。
- `src/preview.rs:238-270` の `inspection_to_json` (手書き `json!`) と `gui/src-tauri/src/main.rs:150-182` の DTO structs と `src/main.rs:175-207` のバッチJSON組み立ては、3つの直列化契約である。
- `tests/architecture_guard.rs:187-202` に CLIフラグ網羅テストが存在する。

本PBIの変更対象は、上記のうち Decision 表示テーブル (`format_log` / `describe_decision`) の集約のみである。残りの2件 (`PageOverride` 解析の三重実装、直列化契約の3箇所) は本PBIの対象外であり、背景情報としてのみ記載する。

## ビジネス価値

表示文言の変更箇所が1箇所になることで、文言更新作業の編集範囲が缩小する。

## BDD受け入れシナリオ

```gherkin
Scenario: 単一ページ決定の表示が集約後も変わらない
  Given 単一ページに対する `SplitDecision` が存在する
  When  CLIログ表示とプレビュー説明表示を要求する
  Then  集約前と同一の文字列が両方に返る

Scenario: 見開き分割決定の表示が集約後も変わらない
  Given 見開き分割を示す `SplitDecision` が存在する
  When  CLIログ表示とプレビュー説明表示を要求する
  Then  集約前と同一の文字列が両方に返る

Scenario: 未対応バリアント追加時にコンパイルが失敗する
  Given `SplitDecision` に新しいバリアントが追加された
  When  プロジェクトをビルドする
  Then  表示テーブルの網羅漏れがコンパイルエラーとして検出される
```

## 受け入れ基準

- [ ] `SplitDecision` の表示文字列テーブルが単一の定義箇所に存在する
- [ ] `PageDetection::format_log` が当該テーブルを参照する
- [ ] `describe_decision` が当該テーブルを参照する
- [ ] 既存の表示出力が変更前とバイト単位で一致する
- [ ] `tests/architecture_guard.rs:187-202` の CLIフラグ網羅テストがパスする
- [ ] `PageOverride` 解析と直列化契約には手を加えない

## テスト戦略 (t_wadaスタイル)

### E2Eテスト

- CLIで対象PDFを処理し、ログ出力が変更前と一致することを確認する

### 統合テスト

- `format_log` と `describe_decision` が同一 `SplitDecision` に対して同一内容を返すことを確認する

### 単体テスト

- 集約された表示テーブルの全 `SplitDecision` バリアントに対する対応表テスト
- 新規バリアント追加時の網羅性テスト (コンパイル時検出の補助)

## 実装アプローチ

- **Outside-In**: E2Eの出力一致テストから開始し、失敗を確認してから実装
- **Red-Green-Refactor**: TDDサイクルを各レイヤーで適用
- **リファクタリング**: グリーンになるたびに品質改善
- **YAGNI遵守**: 変わる理由が同じ表示テーブルの集約だけを行い、`PageOverride` 解析と直列化契約の統合は行わない

## 見積もり

1SP (要チームでの見積もり)

## 技術的考慮事項

- 依存関係: C2完了後であること
- テスタビリティ: 表示テーブルは純粋関数または定数テーブルとして切り出し、単体テスト可能にすること
- 非機能要件: 出力のバイト単位互換性を維持すること

## 実装者向け注記

### 現状コードの確認

(着手前に必ず実行すること)

```bash
# Decision表示の重複箇所を探す
grep -rn "format_log\|describe_decision" src/
```

```bash
# 対象外の重複に手を加えていないことを確認する
grep -rn "PageOverride\|inspection_to_json" src/ gui/src-tauri/src/
```

### 実装手順

1. E2Eの出力一致テストを追加し、失敗を確認する
2. 統合テストで `format_log` と `describe_decision` の一致を確認し、失敗を確認する
3. 単一の表示テーブルを定義する
4. `format_log` と `describe_decision` を当該テーブル参照に書き換える
5. 全テストをグリーンにする

### 落とし穴

- `format_log` 側だけを修正して `describe_decision` 側を修正漏れにしないこと
- 出力文字列の空白や改行の差異を見落とさないこと
- 対象外である `PageOverride` 解析と直列化契約に手を加えないこと

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準の全項目を満たす
- [ ] `make ci` がパスする
- [ ] コードレビュー完了
- [ ] ドキュメント更新が不要であることを確認済みである
