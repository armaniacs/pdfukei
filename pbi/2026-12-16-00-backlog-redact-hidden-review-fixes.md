# バックログ台帳: --redact-hidden コードレビュー指摘の修正（2026-12-16）

出所: `/code-review` による `--redact-hidden` Slice 1（`b3186d8`）のレビュー結果。Critical 3件・Suggestions 7件をすべて PBI 化し、同ラウンドで修正・回帰テスト追加・アーカイブした。

## RICE表（全候補・同一基準）

| 順位 | PBI | 内容 | Reach | Impact | Conf. | Effort | RICE |
|---|---|---|---|---|---|---|---|
| 1 | `2026-12-16-06-fix-redact-hidden-fail-closed-resources.md` | Pattern/ExtGState/追加XObjectのfail-closed | 8 | 3 | 1.0 | 2 | 12.0 |
| 2 | `2026-12-16-07-fix-redact-hidden-old-object-cleanup.md` | 旧リソース配下のunreachable object削除 | 8 | 3 | 1.0 | 2 | 12.0 |
| 3 | `2026-12-16-08-fix-redact-hidden-bounded-decompression.md` | ストリーム展開の上限 | 5 | 2 | 1.0 | 1 | 10.0 |
| 4 | `2026-12-16-13-test-redact-hidden-coverage.md` | 配置行列・失敗ケース等の回帰テスト | 6 | 1 | 1.0 | 1 | 6.0 |
| 5 | `2026-12-16-11-fix-redact-jpeg-metadata-strip.md` | JPEG APPn/COM除去 | 5 | 2 | 1.0 | 1 | 10.0 |
| 6 | `2026-12-16-09-fix-redact-jpeg-dimension-validation.md` | JPEG寸法不一致の拒否 | 3 | 1 | 1.0 | 1 | 3.0 |
| 7 | `2026-12-16-10-fix-redact-ccitt-decode-parms.md` | CCITT DecodeParms検証・BlackIs1保持 | 2 | 1 | 1.0 | 1 | 2.0 |
| 8 | `2026-12-16-12-fix-redact-object-traversal-depth.md` | 走査の深さ上限 | 2 | 1 | 1.0 | 0.5 | 4.0 |
| 9 | `2026-12-16-14-docs-redact-fixtures-generation.md` | フィクスチャ生成手順 | 1 | 0.5 | 1.0 | 0.5 | 1.0 |
| 10 | `2026-12-16-15-fix-redact-error-message-wrapping.md` | エラー二重ラップ解消 | 2 | 0.5 | 1.0 | 0.5 | 2.0 |

## 実行順（最終）

06 → 07 → 08 → 09 → 10 → 11 → 12 → 13 → 14 → 15（すべて同一ラウンドで実装・検証済み。Critical 3件を優先し、動作変更のある Suggestions を続け、最後にテスト・ドキュメント・エラー文言を整備）。

## 台帳送りと再検討トリガー

- なし（Review で発見した 10 件はすべて対応済み）。
- これまでからの保留（署名2件、`--redact-hidden` Slice 2/3）は従来の台帳どおり。

## 積み残しセクション

- Slice 2/3（部分描画・インライン・複数画像・ステンシル、JPEG progressive/JPEG 2000/JBIG2、OCRテキスト等）は `pbi/2026-12-15-02-feat-redact-hidden-half.md` の残項目。
