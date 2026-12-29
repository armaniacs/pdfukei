# PBI: レンダースケール上限の統一（巨大 MediaBox が abort で panic 包囲を貫通する不均一是正）

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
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
- [x] 3 経路（src/preview/render.rs:752-757・src/clean/orientation.rs:253-255・src/ocr/render.rs:103-107）が共有ヘルパ経由でスケール上限を適用する → 実装済み（コミット 0cf12aa）: preview（cap = 新設 MAX_PREVIEW_RENDER_DIM_PX = 2400px）・orientation（direction_vote_render_scale・cap = MAX_ANALYSIS_DIM_PX = 2048px・`render_page_scaled` 経由）・ocr（ocr_render_scale・cap = MAX_OCR_RENDER_DIM_PX = 4096px）
- [x] 共有ヘルパ（例: `render_scale_for(max_side_pt, base_scale, max_px) -> f32`）は `cap = (max_px / max_side).min(base_scale)` で、floor は `1.0/max_side_pt` のように cap を壊さない式である（compose.rs:509-517 `analysis_render_scale` の一般化・中立位置に配置） → `src/render_session.rs` に `render_scale_for(max_side_pt, base_scale, max_px) -> f32` を新設（`analysis_render_scale` の一般化・rendering 系の中立位置・モジュール doc に「pixmap を描く経路は本ヘルパを通る」不変条件）
- [x] 正常ページ（A4〜数倍）では現行スケールがそのまま採用され出力バイトは byte-identical（orientation は 842 pt で cap=2.43 > 1.0 のため 1.0 維持・preview は cap を 2,400 px 以上に置けば影響ゼロ） → byte-identical を確認: preview = `target_w = max_width.clamp(200.0, 2400.0)` の最大要求幅と一致・2400px 以下で描画されていたページは `min/max` が base_scale を演算なしでそのまま選択（842pt A4 で exact assert_eq!）／orientation = 842pt で cap = 2.43 > 1.0 → 1.0 維持・長辺 ≤ 2048pt でスケール厳密に 1.0／OCR = 旧式と長辺 ≤ 16,384pt の全域でスイープ等価（誤差 < 1e-6・境界 16,384pt は exact 0.25）。差異は 16,384pt 超（floor 0.25 が cap を壊していた領域）のみ
- [x] 新失敗モードは「極端なページが低解像度で解析される」のみで、エラー文言・CLI/JSON 契約・ログ文言は不変 → 極端なページはエラーではなく低解像度で解析続行・文言/契約の変更なし
- [x] 単体テストが compose.rs:832-843 の拡張として 3 経路共通の境界（16,384 / 65,536 / 262,140 pt 相当）で「長辺 px ≦ 上限」を assert する → テスト +7（render_session 1・compose 1・orientation 1・ocr 2・preview 2）。負の検証: 3 経路すべて bypass → preview「16384 pt page rendered 6553x6553 px (cap 2400)」・orientation「16384 pt page renders 16384 px long side」・OCR「65536 pt at base 0.5 renders 16384 px long side (cap 4096)」で FAIL → 復元後 PASS・ソースに残骸なし
- [x] PBI 07 のヘルパ基盤の上に実装し、rendering 系ファイルの重複を避ける → PBI 07（`2199ed4`）で新設された `src/render_session.rs` に `render_scale_for` を追加し、preview/clean/ocr 3 経路から共用・rendering 系ファイルの重複なし
- [x] 既存テストの削減・緩和がない → なし（+7 追加のみ・既存 `analysis_render_scale_enforces_long_side_cap_for_huge_pages` は無変更で通過）

## テスト戦略
- 単体: src/clean/compose.rs:832-843（`analysis_render_scale_enforces_long_side_cap_for_huge_pages`）の拡張として、共有ヘルパの境界テストを 3 経路共通で追加する（16,384 / 65,536 / 262,140 pt 相当で「長辺 px ≦ 上限」）
- 負の検証: 3 経路のうち 1 経路をヘルパ経由から外すと境界テストが落ちることを確認する（コミットには含めない）
- 統合 / e2e: 巨大 MediaBox fixture で abort 不発生を確認する（現行では panic 包囲を貫通する）。golden は正常系のみで byte-identical のまま
- GUI プレビューの回帰は `make e2e-app` で確認する

## 見積もり
- 3 SP（根拠: 3 経路のスケール計算の差異（clamp(0.4, 2.0) / 1.0 固定 / cap＋floor 0.25）を 1 つの共有ヘルパに統一する設計判断・各経路の cap 値決定（出力バイト不変の検証込み）・PBI 07 基盤との整合・3 経路分の回帰テスト）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（巨大 MediaBox が上限内で描画）= 共有ヘルパ `render_scale_for` の境界・cap テスト（+7 のうち render_session・compose・orientation・ocr・preview）＋負の検証（3 経路 bypass で FAIL → 復元後 PASS）。シナリオ 2（正常ページの出力は不変）= 842pt A4 の exact assert_eq!・OCR 旧式とのスイープ等価（誤差 < 1e-6）等の byte-identical 検証。シナリオ 3（低解像度で解析続行）= cap 適用によりエラーではなく縮小描画（文言・契約不変）
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → +7 追加のみ・削除/改変/緩和ゼロ（既存 `analysis_render_scale_enforces_long_side_cap_for_huge_pages` は無変更で通過）。ラウンド全体: make ci 969 → 1,001/1,001 passed
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため） → ci: 1,001/1,001 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討） → src/render_session.rs のモジュール doc に「pixmap を描く経路は本ヘルパを通る」不変条件を記載。新失敗モードは低解像度解析のみでエラー文言・CLI/JSON 契約・ログ文言不変（README/CHANGELOG に本 PBI 分の変更なしを確認）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

### 実装内容（コミット 0cf12aa）
- `src/render_session.rs` に共有ヘルパ `render_scale_for(max_side_pt, base_scale, max_px) -> f32` を新設（`analysis_render_scale` の一般化・モジュール doc に「pixmap を描く経路は本ヘルパを通る」不変条件）
- 3 経路に適用:
  - `src/preview/render.rs`: MAX_PREVIEW_RENDER_DIM_PX = 2400px 新設
  - `src/clean/orientation.rs`: direction_vote_render_scale（cap = MAX_ANALYSIS_DIM_PX = 2048px・`render_page_scaled` 経由・PixmapSettings::default() ≡ scale 1.0 は hayro-0.10.0 lib.rs:255-263 で確認）
  - `src/ocr/render.rs`: ocr_render_scale（cap = MAX_OCR_RENDER_DIM_PX = 4096px）

### byte-identical の根拠
- preview: `target_w = max_width.clamp(200.0, 2400.0)` の最大要求幅と一致・2400px 以下で描画されていたページは `min/max` が base_scale を演算なしでそのまま選択（842pt A4 で exact assert_eq!）
- orientation: 842pt で cap = 2.43 > 1.0 → 1.0 維持・長辺 ≤ 2048pt でスケール厳密に 1.0
- OCR: 旧式と長辺 ≤ 16,384pt の全域でスイープ等価（誤差 < 1e-6・境界 16,384pt は exact 0.25）。差異は 16,384pt 超（floor 0.25 が cap を壊していた領域）のみ

### テスト
- +7（render_session 1・compose 1・orientation 1・ocr 2・preview 2）・既存 `analysis_render_scale_enforces_long_side_cap_for_huge_pages` 無変更で通過・削除/改変/緩和ゼロ

### 負の検証
- 3 経路すべて bypass: preview「16384 pt page rendered 6553x6553 px (cap 2400)」で FAIL・orientation「16384 pt page renders 16384 px long side」で FAIL・OCR「65536 pt at base 0.5 renders 16384 px long side (cap 4096)」で FAIL → 復元後 PASS・ソースに残骸なし

### 検証
- `RUSTC_WRAPPER="" make ci`: 1,001/1,001 passed（ラウンド開始時 969 → +32・EXIT=0）・`make e2e-app`: GUI E2E passed（EXIT=0）。作業ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン
