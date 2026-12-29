# PBI: `luma_rgb` / `MAX_ANALYSIS_DIM_PX` の detector へ純移動（detector ↔ clean 相互参照の解消）

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
リポジトリの保守担当として、パイプライン前段（detector）から後段（clean）への本番逆参照が 0 件の依存方向になっていてほしい、なぜなら前段が後段の実装を借用する相互参照は、どちらか一方の変更がもう一方に波及する面積を作り、依存の向きを読むたびに実コードを追うコストが発生するから。

## 優先度
- 台帳: PBI 06（RICE 2.0: R2 I1 C1.0 E1 / 出所: SoC レビュー テーマ4）
- 依存関係: なし（実行順 6・バッチ B1）。PBI 12 が enhance/raster.rs を共有するため 06 が先に実施される
- 分類: refactor（byte-identical・純移動 + use 張り替え + 互換 re-export）

## 背景（レビュー確定事項・2026-12-29 実測）

- パイプライン順は detector（検出）→ splitter（分割）→ clean（清書）で、clean → detector の依存（後段が前段の判定機能・型を利用）は正方向。ところが detector（前段）から `clean::enhance`（後段）への本番逆参照が 2 本あり、両モジュール間に循環気味の相互参照が成立している
- 逆参照 1: `src/detector/image.rs:1`（`use crate::clean::enhance::raster::luma_rgb;`）— Rec.601 輝度変換プリミティブの居住地が互い違い。detector 側の `rgba_premul_to_grayscale_on_white`（同ファイル）と同系の純粋色変換なのに clean 側に住んでいる
- 逆参照 2: `src/detector/analyze.rs:287`（`let max_render_dim = crate::clean::enhance::MAX_ANALYSIS_DIM_PX as f32;`）— 解析レンダ上限の定数（src/clean/enhance/mod.rs で定義・src/clean/compose.rs:509-517 の `analysis_render_scale` と src/clean/compose.rs:36 の `ANALYSIS_DPI` が契約を共有）
- clean → detector（正方向の実例）: `src/clean/compose.rs:13`・`src/clean/dewarp/mod.rs:25` が `crate::detector::rgba_premul_to_grayscale_on_white` を使用、`src/clean/dewarp/trace/mod.rs:19` が `analyze_writing_direction_vote` を使用
- 2026-12-27 graphify 台帳の再検討トリガー「本番コード同士で下位モジュールが上位モジュール型を逆参照する必要が生じたとき」が発火（実在を file:line で確認したため本ラウンドで処理）

## ビジネス価値
- detector ↔ clean の依存が一方向になり、`luma_rgb` に手を入れたときの波及が clean の re-export 参照のみで済む（測定方法: `src/detector/` 内の `crate::clean` 参照 grep が 0 件）
- 共有ヘルパの配置規約（共有 helper は clean → detector 正方向で配置）が確立し、将来の逆参照を新規に作らない（5 Whys の根本対策）

## BDD受け入れシナリオ

```gherkin
Scenario: detector から clean への本番逆参照が消える
  Given detector はパイプラインの前段で clean は後段である
  When luma_rgb と MAX_ANALYSIS_DIM_PX が detector 側の正しい居場所へ移動する
  Then src/detector/ 内に crate::clean 参照が 1 件も存在しない

Scenario: 既存の利用者コードは無変更で動作する
  Given clean/enhance の filters.rs・post_dewarp.rs・enhance/tests.rs が enhance::raster::luma_rgb を利用している
  When 定義が detector へ移動され enhance/raster.rs が互換 re-export を持つ
  Then 利用者コードは 1 行も変更せず、テストは green を維持する

Scenario: 定数と輝度式は単一定義のまま回帰しない
  Given Rec.601 輝度式と 2048px 解析上限は 2026-12-28-09 で単一ソースに統一済みである
  When 両者が detector へ純移動される
  Then 定義は 1 箇所のみで clean 側は re-export 参照となり、数値式・可視性・挙動は 1 バイトも変わらない
```

## 受け入れ基準
- [x] `luma_rgb` が `src/detector/image.rs`（`rgba_premul_to_grayscale_on_white` の隣）へ純移動される（同一 doc・同一本体・`#[inline]` 維持）→ src/detector/image.rs:6 に定義（コミット bbfe7f3 で逐語移動）
- [x] `MAX_ANALYSIS_DIM_PX` が `src/detector/analyze.rs` の const ブロックへ純移動され、`ANALYSIS_DPI`（compose.rs）との解析レンダ契約が doc に記録される → src/detector/analyze.rs:68 定義・:270 に契約 doc
- [x] `src/clean/enhance/raster.rs` が `pub(crate) use crate::detector::luma_rgb;` の互換 re-export を持ち、filters.rs・post_dewarp.rs・enhance/tests.rs は無変更で動く → raster.rs:12・enhance/mod.rs:38 に re-export、利用者コード無変更
- [x] `src/clean/compose.rs` の use が `crate::detector::{MAX_ANALYSIS_DIM_PX, rgba_premul_to_grayscale_on_white}` に張り替えられ、`src/clean/enhance/mod.rs` が const 定義から re-export に差し替えられる
- [x] `src/detector/` 内の `crate::clean` 本番参照が 0 件になる（grep で確認）→ 2026-12-29 統合時点で再実測 0 件
- [x] `src/clean/dewarp/*` が両シンボルを未使用であることを確認済みで無変更
- [x] byte-identical: 定義本体・数値式・可視性（pub(crate)）を完全維持（出力 PDF/PNG バイト・契約は不変）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（統合ゲート）→ 2026-12-29 統合ゲート 1,001/1,001 passed

## テスト戦略
- byte-identical は既存の detector/clean parity・guard テストが pin（アーキテクチャ guard は両シンボルの所在を pin していないことを実装時に確認済み）
- 型検査は `cargo check -p pdfukei --lib --profile test`（raster.rs テスト・enhance/tests.rs の glob import が re-export で解決されることを確認）
- 逆参照ゼロの正の検証を grep で実施

## 見積もり
- 1 SP（純移動 + use 張り替え + re-export・実装実績どおり）

## 実装記録（2026-12-29・バッチ B1）

- 変更ファイル: `src/detector/image.rs`（luma_rgb 純移動）・`src/detector/analyze.rs`（MAX_ANALYSIS_DIM_PX 純移動＋契約 doc）・`src/clean/enhance/raster.rs`（fn 定義 → 互換 re-export）・`src/clean/compose.rs`（use 張り替え）・`src/detector/mod.rs`（pub(crate) use 2 行の配管）・`src/clean/enhance/mod.rs`（const 定義 → re-export 差し替えの配管）
- `cargo check -p pdfukei`: エラー 0・警告 0（`--lib --profile test` も同様）
- `src/detector/` 内 `crate::clean` 参照: 0 件（grep 確認）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（逆参照消失）= `src/detector/` 内 `crate::clean` grep 0 件（tests/guards/architecture_guard.rs の依存方向 pin が既存のまま回帰保護）。シナリオ 2（利用者無変更）= filters.rs・post_dewarp.rs・enhance/tests.rs 未変更のまま `make ci` 全テスト green（re-export 解決）。シナリオ 3（単一定義）= 定義は detector 側 1 箇所のみ・clean 側は re-export（rg で二重定義なしを確認）
- [x] 受け入れ基準をすべて満たす（上記 8 項目・2026-12-29 統合時点で再実測）
- [x] 既存テストの削減・緩和がないことを確認（純移動のためテスト無変更・ラウンド全体で 969 → 1,001 件に増加）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（fmt/clippy `-D warnings`/JS 335 込み・EXIT=0）
- [x] ドキュメント更新判断済み（内部 refactor でユーザー向け変更なし → CHANGELOG/README 更新不要と判断）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
