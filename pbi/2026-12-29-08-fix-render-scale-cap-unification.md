# PBI: レンダースケール上限の統一（巨大 MediaBox が abort で panic 包囲を貫通する不均一是正）

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）― 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
異常なページジオメトリ（長辺数万〜数十万 pt）を含む PDF を処理する利用者として、1 ページの巨大ピクスマップ割り当てでアプリ全体が落ちないでほしい、なぜなら `vec!` 割当失敗は abort であり panic 包囲を貫通して CLI バッチ全体・GUI プロセスが落ち、これまでの処理結果がすべて捨てられるから

## 優先度
- 台帳: PBI 08（RICE 2.0: R2 I3 C1.0 E3 / 出所: 堅牢性レビュー テーマ1）
- 依存関係: **PBI 07 完了後**（チェーン B: 07 → 08 → 09 の中間。3 PBI とも preview/render.rs を触るため完全直列・PBI 07 のヘルパ基盤を共有）。バッチ B3
- 分類: fix

## 背景（レビュー確定事項・2026-12-29 実測）
- hayro の `render()` は `page.render_dimensions() × x_scale` を `as u16`（飽和）でピクセル寸法とし、`Pixmap::new` が `vec![…; width × height]` で一括確保する（hayro-0.10.0 src/lib.rs:273-292、vello_common-0.4.0 src/pixmap.rs:98-99）。`render_dimensions()` は untrusted な `/MediaBox`∩`/CropBox` 由来で下限クランプのみ・上限なし（hayro-syntax-0.10.0 src/page.rs:300-318）
- `vec!` の割り当て失敗は `handle_alloc_error` → **abort** であり、`catch_unwind` ベースの panic 包囲（src/panic_guard.rs）では捕捉できない。1 ページの異常ジオメトリが CLI バッチ全体・GUI プロセスを落とす、包囲体系の想定外の抜け道
- 上限なし経路 3 箇所:
  - src/preview/render.rs:752-757 `render_pdf_bytes_to_previews` ― `let scale = (target_w / base_w).clamp(0.4, 2.0)`。長辺 100,000 pt → 40,000 px（約 6.4 GB）、163,837 pt 超 → 65,535 px（約 17.2 GB）。GUI プレビュー全種（Before/After/比較・speculative キャッシュ経路 src/speculative.rs:680-685）が通る
  - src/clean/orientation.rs:253-255 `render_direction_vote` ― `PixmapSettings::default()`（x_scale 1.0 固定）。方向判定サンプル最大 6 ページ（src/clean/orientation.rs:27）を 1:1 描画し、65,536 pt 超（w/h とも飽和）で約 17.2 GB。既定（`--no-visual` なし・方向 auto）の CLI/GUI 解析フローで到達
  - src/ocr/render.rs:103-107 ― `(MAX_OCR_RENDER_DIM_PX / max_side).max(0.25)`。cap はあるが floor 0.25 で 16,384 pt 超から 4,096 px cap を超え、262,140 pt 超で飽和 65,535 px（約 17.2 GB）
- 正しい先例: src/clean/compose.rs:509-517 `analysis_render_scale`（`MAX_ANALYSIS_DIM_PX = 2048`、src/clean/enhance/mod.rs:37。floor が `1/max_side` なので巨大ページでも必ず cap を満たす。テスト `analysis_render_scale_enforces_long_side_cap_for_huge_pages`、src/clean/compose.rs:832-843）
- 到達条件は「長辺数万〜数十万 pt のページを含む PDF を開く」だけで、既定フロー（方向自動判定・プレビュー表示・OCR）で到達する。65,535×65,535 px の RGBA は約 17.2 GB で、実メモリが足りなければ thrash/OOM kill、仮想確保が成功しても実用にならない

## ビジネス価値
- 1 ページの異常ジオメトリで CLI バッチ全体・GUI プロセスが落ちなくなり、panic 包囲体系の想定外の抜け道が塞がれる（測定方法: 3 経路共通の境界テストで「長辺 px ≦ 上限」を assert）
- 異常ジオメトリのページだけが縮小描画され、正常ページの出力は現行と同一で劣化しない（測定方法: 正常ページ（A4〜数倍）の出力 PDF/PNG バイトが byte-identical であることを golden・既存テストで確認）

## BDD受け入れシナリオ

```gherkin
Scenario: 巨大 MediaBox のページが上限内のスケールで描画される
  Given 長辺が数万〜数十万 pt の異常ジオメトリ ページを含む PDF がある
  When プレビュー・方向判定・OCR のいずれかの経路で描画する
  Then 描画ピクスマップの長辺はその経路の上限 px 以内である
  And 割り当て失敗による abort でプロセスが落ちない

Scenario: 正常ページの出力は不変
  Given A4〜数倍の正常なページを含む PDF がある
  When 既定フロー（方向自動判定・プレビュー表示・OCR）を実行する
  Then 現行と同一のスケールで描画され出力 PDF/PNG バイトは不変である

Scenario: 極端なページの新失敗モードは低解像度解析のみ
  Given 極端に巨大なページを含む PDF がある
  When 解析を実行する
  Then エラーではなく低解像度で解析が続行される
  And エラー文言・CLI/JSON 契約・ログ文言は変更されない
```

## 受け入れ基準
- [ ] 3 経路（src/preview/render.rs:752-757・src/clean/orientation.rs:253-255・src/ocr/render.rs:103-107）が共有ヘルパ経由でスケール上限を適用する
- [ ] 共有ヘルパ（例: `render_scale_for(max_side_pt, base_scale, max_px) -> f32`）は `cap = (max_px / max_side).min(base_scale)` で、floor は `1.0/max_side_pt` のように cap を壊さない式である（compose.rs:509-517 `analysis_render_scale` の一般化・中立位置に配置）
- [ ] 正常ページ（A4〜数倍）では現行スケールがそのまま採用され出力バイトは byte-identical（orientation は 842 pt で cap=2.43 > 1.0 のため 1.0 維持・preview は cap を 2,400 px 以上に置けば影響ゼロ）
- [ ] 新失敗モードは「極端なページが低解像度で解析される」のみで、エラー文言・CLI/JSON 契約・ログ文言は不変
- [ ] 単体テストが compose.rs:832-843 の拡張として 3 経路共通の境界（16,384 / 65,536 / 262,140 pt 相当）で「長辺 px ≦ 上限」を assert する
- [ ] PBI 07 のヘルパ基盤の上に実装し、rendering 系ファイルの重複を避ける
- [ ] 既存テストの削減・緩和がない

## テスト戦略
- 単体: src/clean/compose.rs:832-843（`analysis_render_scale_enforces_long_side_cap_for_huge_pages`）の拡張として、共有ヘルパの境界テストを 3 経路共通で追加する（16,384 / 65,536 / 262,140 pt 相当で「長辺 px ≦ 上限」）
- 負の検証: 3 経路のうち 1 経路をヘルパ経由から外すと境界テストが落ちることを確認する（コミットには含めない）
- 統合 / e2e: 巨大 MediaBox fixture で abort 不発生を確認する（現行では panic 包囲を貫通する）。golden は正常系のみで byte-identical のまま
- GUI プレビューの回帰は `make e2e-app` で確認する

## 見積もり
- 3 SP（根拠: 3 経路のスケール計算の差異（clamp(0.4, 2.0) / 1.0 固定 / cap＋floor 0.25）を 1 つの共有ヘルパに統一する設計判断・各経路の cap 値決定（出力バイト不変の検証込み）・PBI 07 基盤との整合・3 経路分の回帰テスト）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため）
- [ ] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
