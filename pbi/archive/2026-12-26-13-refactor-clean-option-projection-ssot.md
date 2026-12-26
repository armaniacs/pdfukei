# PBI: 清書オプションの有効化判定を SSOT 化しプレビュー変換を網羅的分解にする

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 8・lib 424 passed、clean 136 / preview 19 / parity green）

## ユーザーストーリー
清書機能の保守担当として、新しい清書オプションを追加したときに「有効判定やプレビュー変換への反映漏れ」がコンパイルエラーで即座に見つかってほしい、なぜなら現在は同種の判定が複製され、プレビュー用オプション再構築がフィールド列挙のため、追加フィールドが黙って無視されるから

## 優先度
- 順位: 8 / 10。RICE 2.98（Reach=7 / Impact=1 / Confidence=0.85 / Effort=2.0）
- 依存: なし（14 の前、`src/preview.rs` 共有）
- 対象: `src/clean/mod.rs`、`src/preview.rs`、`src/clean/plan.rs`、関連テスト

## 背景（レビュー実測）
- `page_needs_layer2_without_dewarp`（`src/clean/mod.rs:370-390`）と `is_layer2_enabled`（`:417-434`）が同じ Layer 2 有効化条件（`whiten`, `darken_ink`, `enhance_text && enhance_strength > 0.0`, `despeckle`, `super_res`, page override mode）を重複して持つ。
- `effective_dewarp_mode`（`:326-343`）の `no_clean` / `Off` 判定は `src/clean/plan.rs:50-62` でも再導出されている。
- `src/preview.rs:373-393`（`pre_layer2_comparison_options`）は `whiten`, `darken_ink`, `despeckle`, `enhance_text`, `mode`, page mode overrides を手動リセットし、`:547-557`（`pre_layer_split_options`）は `CleanOptions { auto_rotate, adaptive_gutter, rotate_pages, ..Default::default() }` で構築している。一方 `CleanOptions::fingerprint`（`src/clean/mod.rs:466-490`）はコメントで「新フィールド追加時にコンパイル失敗させる網羅的分解」を意図しており、プレビュー側だけ漏れを検出できない。

## BDD シナリオ
1. Given 任意の清書オプション組み合わせ、When `is_layer2_enabled` と全ページの `page_needs_layer2_without_dewarp` を評価する、Then 条件が矛盾しない（ページ別モード上書きがある場合の差異は既存仕様どおり）ことが単一 predicate から導かれる。
2. Given Before プレビュー用の分割前オプション、When `pre_layer_split_options` を生成する、Then 清書/回転/ガター系の既存フィールドは維持され、Layer 2/Layer 1 固有フィールドだけが既定値に戻る（既存出力バイトと一致）。
3. Given 比較プレビュー用オプション、When `pre_layer2_comparison_options` を生成する、Then Layer 2 フィルタとページ別 mode override だけがリセットされ、Layer 1 と回転などは維持される。

## 受け入れ基準
- [x] Layer 2 有効化条件を単一の predicate / ヘルパーに集約し、`is_layer2_enabled` と `page_needs_layer2_without_dewarp` が同じ SSOT を使う
- [x] `effective_dewarp_mode` と `plan.rs` の `no_clean`/`Off` 判定の重複を整理し、優先順位の規則を1箇所に固定する
- [x] `pre_layer2_comparison_options` / `pre_layer_split_options` を `CleanOptions` の網羅的分解（で構造体を再構築）に変更し、新フィールド追加時にコンパイルで漏れを検出できるようにする
- [x] 既存の分割・清書出力 PDF バイト、プレビュー結果、CLI JSON、エラー文言は不変（ガードテストで確認）
- [x] 判定と変換の回帰テストを追加し、`RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- `src/clean/mod.rs` / `src/preview.rs` の単体テストで全オプション代表値の有効判定とプレビュー変換結果を pin
- 既存の `tests/integration/clean_plan_parity.rs`、`tests/integration/clean_geometry_parity.rs`、`tests/guards/load_analyze_parity.rs` 等を回帰

## 実装アプローチ
- まずプレビュー変換の現行出力をテストで pin してから網羅的分解へ書き換える
- 既存の `fingerprint` の網羅的分解パターンを再利用する
- `plan.rs` の判定ロジックを `CleanOptions` のメソッドへ寄せるか、共用ヘルパー化し、優先順位コメント（`no_clean` > dewarp off > manual > auto）を維持

## 見積もり
- SP: 2
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
