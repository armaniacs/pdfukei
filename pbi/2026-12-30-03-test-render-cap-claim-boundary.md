# PBI: render cap の byte-identical 主張の限定と境界テスト追加（2048 / 2400 / 4096 px）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の保守担当として、「どのページまで byte-identical か」を code doc・記録・テストの 3 者で一致させたい、なぜなら PBI 2026-12-29-08 の BDD シナリオは「正常ページ（A4〜数倍）」を byte-identical と主張する一方、方向判定は 2048 pt 超・preview は旧描画長辺 2400 px 超でスケールが変わるため、上限をまたぐページの挙動が未文書化・未 pin のまま残っているから。

## 優先度
- 台帳: PBI 03（RICE 2.0: R2 I1 C1.0 E1 / 出所: PR #193 レビュー Suggestion 3）
- 依存関係: PBI 01 完了後に実施（`src/render_session.rs`・`src/clean/orientation.rs`・`src/preview/render.rs` の doc・テストを共有するため）
- 分類: test + docs（既定方針: 実挙動の cap は維持し、主張を「旧描画長辺 ≤ 各 cap px」に正確化＋境界テストを追加。cap 引き上げを選ぶ場合は根拠を記録する）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- PBI 2026-12-29-08 の BDD シナリオ（`pbi/archive/2026-12-29-08-fix-render-scale-cap-unification.md:38`）とビジネス価値（`:26`）は「正常ページ（A4〜数倍）の出力 PDF/PNG バイトは byte-identical」と主張する
- 実際の不変条件は狭い:
  - **方向判定**（`src/clean/orientation.rs:243-251`・`direction_vote_render_scale`）は固定 1.0 を `MAX_ANALYSIS_DIM_PX = 2048` で cap するため、長辺 > 2048 pt のページ（例: A4 縦 2 倍 = 1684×2380 pt）でスケールが 1.0 → 0.8605 に変わり、`analyze_writing_direction_vote` の入力ラスタが変わる（自動回転／右開き判定に影響し得る）
  - **preview**（`src/preview/render.rs:742,767`）は `MAX_PREVIEW_RENDER_DIM_PX = 2400` のため、旧描画長辺 > 2400 px のページ（例: `max_width = 2400` 時の A3（1684 pt 長辺 × scale 2.0）・縦長ページ）で PNG バイトが変わる
  - 一方、PBI 08 の受け入れ基準 evidence（`:52`）は「長辺 ≤ 2048 pt で厳密に 1.0」「2400 px 以下で描画されていたページは base_scale 維持」「OCR は長辺 ≤ 16,384 pt で等価」と正確に限定しており、code doc（`orientation.rs:245-247`・`render_session.rs:99-103`）も上限内を指す。過大なのは BDD シナリオ／ビジネス価値の文言
- 既存の境界テストは限定的: `orientation.rs:393-408` は 842/1190/2048 pt まで、`src/preview/tests.rs:222-231` は 600×800 pt / max_width 480 のみ。2048 / 2400 / 4096 の切替境界（ちょうど・+ε）は pin されていない
- ラウンド 6 のアーカイブ済み PBI 08 文書は履歴として編集しない（訂正はコード doc・本ラウンド台帳・新規テストで行う）

## ビジネス価値
- 不変条件が「旧描画長辺 ≤ 各 cap px のページは byte-identical、超過ページは cap 内へ縮小（fix の既知影響）」と code doc・記録・テストで一致し、将来の cap 変更や新規参入者が挙動を誤読しない（測定方法: 3 経路の境界テスト＋doc 文言の確認）
- cap の切替境界がテストで固定され、cap 値のうっかり変更を CI が検知する（測定方法: 負の検証で cap を 1px ずらすと境界テストが FAIL）

## BDD受け入れシナリオ

```gherkin
Scenario: cap の切替境界がテストで固定される
  Given 方向判定 cap 2048 px・preview cap 2400 px・OCR cap 4096 px がある
  When 長辺が上限丁度と上限超過のページで各経路のスケールを計算する
  Then 上限以内は base_scale と厳密一致し、上限超過は cap px 以内に収まる

Scenario: 過大な byte-identical 主張が正確な文言へ訂正される
  Given 「正常ページ（A4〜数倍）」という主張がある
  When code doc とラウンド記録（補記）を確認する
  Then 不変条件が「旧描画長辺 ≤ 各 cap px」であることが明記されている
```

## 受け入れ基準
- [x] 方向判定 / preview / OCR の cap 切替境界テストを追加する（ちょうど cap・cap+ε・代表超過例。方向判定 2048pt・preview 2400px・OCR 4096px） → `direction_vote_scale_switches_to_cap_above_2048_pt`（`src/clean/orientation.rs`: 2048.0 丁度=1.0・2048.5<1.0・2380pt=2048/2380）・`render_previews_cap_boundary_switches_at_2400_px`（`src/preview/tests.rs`: 1200pt 丁度=2400px 維持・1202pt 縮小・A3 1190×1684pt で height=2400px）・`ocr_render_scale_switches_at_4096_px_boundary`（`src/ocr/render.rs`: base 1.0 で 4096pt 丁度 1.0・4097 縮小、base 4.0 で 1024pt 丁度 4.0・1025 縮小）を追加
- [x] 上限超過ページの現挙動（方向判定 2048pt 超でスケール縮小・preview 旧描画長辺 2400px 超で縮小）を境界テストで固定する。実挙動を変えない場合は fix PBI 08 の既知影響（新失敗モードではない）として記録する。cap 引き上げを選ぶ場合は PBI 08 の主張を満たす根拠を実測で記録する → 実挙動は変えず（実行時ロジックは PBI 01 以外未変更）、境界テストで固定。台帳に「PBI 03 補正記録（PBI 2026-12-29-08 の byte-identical 主張の限定）」を追記し、既知影響として記録
- [x] `src/clean/orientation.rs`・`src/preview/render.rs`・`src/render_session.rs` の doc コメントの不変条件を正確な文言（旧描画長辺 ≤ 各 cap px）で統一する → `direction_vote_render_scale` doc（2048 pt 超は `2048/long_side`、A4×2 2380pt → 0.8605 例）・`MAX_PREVIEW_RENDER_DIM_PX` doc（旧描画長辺 ≤ 2400 px のページのみ byte-identical、A3 例）・`render_scale_for` doc（base-scaled long side ≤ max_px）を正確な文言に統一
- [x] 本ラウンド台帳に PBI 2026-12-29-08 の主張補正の記録を追記する（アーカイブ済み PBI 08 文書自体は編集しない） → `pbi/2026-12-30-00-backlog-pr193-review-fixes.md` に「PBI 03 補正記録（PBI 2026-12-29-08 の byte-identical 主張の限定）」セクションを追記。アーカイブ済み PBI 08 は編集せず、BDD 文言の過大さと実際の不変条件・既知影響を記録
- [x] 上限内ページの出力・スケールは不変（既存 parity pin・golden 無変更で通過） → 既存テスト無変更で通過（実行時ロジックは PBI 01 以外未変更）
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑 → 既存テスト無変更・削減なし、テスト +3。`RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0）

## テスト戦略
- 単体: cap 境界の表駆動テスト（`render_scale_for`・`direction_vote_render_scale`・preview の `render_pdf_bytes_to_previews` 相当のスケール算出）。ちょうど cap は base_scale 一致、+ε は cap 以下
- 回帰: 既存 `orientation.rs:393-408`・`preview/tests.rs:222-231`・`ocr/render.rs:154,174` のテストを無変更で通過させる
- 負の検証: cap 定数を 1px 下げる / 上げる → 境界テストが FAIL → 復元後 PASS（コミットには含めない）
- 文書: doc 更新のみ。`make e2e-app`（最終ゲート）

## 見積もり
- 1 SP（根拠: 境界テスト追加＋doc 文言統一。既定方針では実行時ロジック変更なし）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "MAX_ANALYSIS_DIM_PX\|direction_vote_render_scale\|render_scale_for" src/clean/orientation.rs src/render_session.rs
grep -n "MAX_PREVIEW_RENDER_DIM_PX\|render_scale_for\|base_scale" src/preview/render.rs
grep -n "MAX_OCR_RENDER_DIM_PX\|ocr_render_scale" src/ocr/render.rs
grep -n "A4〜数倍\|byte-identical" pbi/archive/2026-12-29-08-fix-render-scale-cap-unification.md
```
既実装確認済み（2026-12-30 実測）: 2048 / 2400 / 4096 の境界テストは未存在（未対処）。

### 実装手順
1. Outside-In: 3 経路の cap 切替境界（ちょうど・+ε）の失敗テストを先に書き、現行実装で RED を確認する（境界が未 pin の穴を示す）
2. 境界テストを実装へ合わせる形で固定し、必要なら doc コメントの文言を正確化する
3. 判断（cap 維持＋主張限定 が既定）を台帳へ記録する。cap 引き上げを検討する場合は `make ci`・`make e2e-app`・既存 golden で byte-identical が成り立つ根拠を示す
4. 既存テスト無変更で green を確認

### 落とし穴
- `direction_vote_render_scale` の上限超過ページのスケール変化は研究方向判定の入力解像度を下げる（挙動は壊れていない）。テストはスケール計算レベルで固定し、投票結果の反転を pin しないこと（入力データ依存）
- preview の `base_scale` は `(target_w / base_w).clamp(0.4, 2.0)`。`target_w` の既定は GUI 側で 960（`DEFAULT_PREVIEW_MAX_WIDTH`）。境界テストの計算式を現行式から書き起こす
- PBI 08 のアーカイブ済み文書は履歴。修正はコード doc・本ラウンド台帳・新規テストへ
- PBI 01 の変更と同一ファイルを触るため、01 完了後のツリーで作業する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（cap の切替境界）= `direction_vote_scale_switches_to_cap_above_2048_pt`・`render_previews_cap_boundary_switches_at_2400_px`・`ocr_render_scale_switches_at_4096_px_boundary`。シナリオ 2（過大な byte-identical 主張の訂正）= 3 ファイルの doc 文言統一＋台帳の「PBI 03 補正記録（PBI 2026-12-29-08 の byte-identical 主張の限定）」
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存テストは無変更（削減・緩和なし）、テスト +3。ラウンド最終 `make ci` は PR #193 レビュー時 1,001 → 1,011/1,011 passed（+10・EXIT=0）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）・`make e2e-app`: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（doc 文言の訂正・台帳補記を実施） → `src/clean/orientation.rs`・`src/preview/render.rs`・`src/render_session.rs` の doc を正確な文言に統一し、台帳へ PBI 2026-12-29-08 の主張補正記録を追記（アーカイブ済み PBI 08 は編集せず）。実行時ロジック・CLI/JSON 契約・IPC 名は不変
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット `3f3edc6`）
- doc 訂正: `src/clean/orientation.rs` の `direction_vote_render_scale` doc（2048 pt 超は `2048/long_side`、A4×2 2380pt → 0.8605 例）・`src/preview/render.rs` の `MAX_PREVIEW_RENDER_DIM_PX` doc（旧描画長辺 ≤ 2400 px のページのみ byte-identical、A3 例）・`src/render_session.rs` の `render_scale_for` doc（base-scaled long side ≤ max_px）を正確な文言に統一
- 台帳 `pbi/2026-12-30-00-backlog-pr193-review-fixes.md` に「PBI 03 補正記録（PBI 2026-12-29-08 の byte-identical 主張の限定）」セクションを追記（アーカイブ済み PBI 08 は編集せず、BDD 文言の過大さと実際の不変条件・既知影響を記録）
- 実行時ロジックは PBI 01 以外未変更。既存テスト無変更で通過

### テスト
- `direction_vote_scale_switches_to_cap_above_2048_pt`（新規・`src/clean/orientation.rs`）: 2048.0 丁度=1.0・2048.5<1.0・2380pt=2048/2380
- `render_previews_cap_boundary_switches_at_2400_px`（新規・`src/preview/tests.rs`）: 1200pt 丁度=2400px 維持・1202pt 縮小・A3 1190×1684pt で height=2400px
- `ocr_render_scale_switches_at_4096_px_boundary`（新規・`src/ocr/render.rs`）: base 1.0 で 4096pt 丁度 1.0・4097 縮小、base 4.0 で 1024pt 丁度 4.0・1025 縮小

### 負の検証
- `MAX_PREVIEW_RENDER_DIM_PX` を 2400 → 2399 に一時変更 → preview 境界テスト FAIL → 復元後 PASS

### 検証
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）
- `make e2e-app`: GUI E2E passed（EXIT=0）
