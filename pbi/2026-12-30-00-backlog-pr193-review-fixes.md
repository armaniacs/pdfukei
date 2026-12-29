# バックログ台帳: PR #193 レビュー修正ラウンド（2026-12-30）

出所: 2026-12-30 に PR #193（https://github.com/armaniacs/pdfukei/pull/193・大局的コード改善ラウンド6）へ `/code-review` を実施し、4 観点（GUI/Tauri 並行・IPC / コア描画・ジオメトリ / ポリシー・pure move / 横断・セキュリティ）の並列レビューで抽出した指摘 13 件。レビュー判定は Request Changes（Critical 1・High 1・Medium 7・Low 4）。対象ブランチは `feat/holistic-improvement-2026-12-29`（PR #193 未マージ）で、本ラウンドは新規台帳として起票する。

## スコープと不変条件

- 無劣化クロップ分割（I1）/ ピュア Rust（I3・外部 PDF ライブラリ禁止）/ ゼロビルド GUI（I4・vanilla JS ESM）/ CLI・GUI コアロジック共有（I5）/ CLI ファースト（I6）/ ネットワーク境界（I7）を厳守する。
- fix 型 PBI は「新失敗モードの追加」のみ可（正常系・既存契約は不変）。test 型は実行時コード変更禁止。refactor 型は byte-identical（pure move・re-export・可視性変更・dead code 削除で達成）。docs 型は doc・記録のみ。
- CLI/JSON 契約、出力 PDF バイト、プレビュー PNG バイト、エラー文言、ログ文言、DOM ID/class、設定 JSON キー、IPC 名を変更しない（本ラウンドで新設する失敗モードは各 PBI の受け入れ基準に明記）。
- 既存の `ON HOLD` PBI（`2026-12-04-01` / `02`）は触らない。
- 未追跡・gitignore 対象の `graphify-out/` と `.holistic-review-tmp/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`。GUI（gui/dist・gui/src-tauri）変更を含む PBI は `make e2e-app` も実行する。
- 前ラウンドのアーカイブ済み PBI 文書（`pbi/archive/2026-12-29-*`）は履歴として編集しない（主張の訂正は本ラウンド台帳・code doc・新規テストで行う）。

## RICE 表（実行順）

基準（従来ラウンドと統一）: Reach = 1〜10、Impact = 3 実害 / 2 大 / 1 中 / 0.5 小、Confidence = 1.0 コード確定 / 0.8 設計判断残存、Effort = SP。RICE = R×I×C/E。実行順はレビュー重大度（Critical → High → Medium → Low）を基本とし、RICE は参考値。

| 実行順 | PBI | 候補 | 重大度 | R | I | C | E | RICE | 種別 | 出所 |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | [01](2026-12-30-01-fix-render-scale-nonfinite-degenerate.md) | `render_scale_for` 非有限・縮退入力硬化（MediaBox overflow の abort 貫通閉鎖） | Critical+Medium | 3 | 3 | 1.0 | 1 | 9.0 | fix | レビュー Critical #1 / Suggestion 2 |
| 2 | [02](2026-12-30-02-refactor-split-schema-app-wiring.md) | split オプション schema の app.js 結線替え＋source guard | High | 2 | 2 | 0.8 | 3 | 1.07 | refactor+test | レビュー Suggestion 1 |
| 3 | [03](2026-12-30-03-test-render-cap-claim-boundary.md) | render cap の byte-identical 主張訂正＋境界テスト | Medium | 2 | 1 | 1.0 | 1 | 2.0 | test+docs | レビュー Suggestion 3 |
| 4 | [04](2026-12-30-04-fix-gui-ocr-measurement-window.md) | GUI OCR 計測 elapsed 窓の旧契約復元 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | fix | レビュー Suggestion 4 |
| 5 | [05](2026-12-30-05-fix-gui-batch-cancel-slot-concurrency.md) | バッチ停止フラグスロットの並行安全（`process_batch` 直列化） | Medium | 2 | 1 | 1.0 | 1 | 2.0 | fix | レビュー Suggestion 8 |
| 6 | [06](2026-12-30-06-fix-gui-stop-label-race.md) | stopBatch 停止ラベル競合（`cancel_batch` の戻り値判定） | Medium | 2 | 0.5 | 1.0 | 1 | 1.0 | fix | レビュー Suggestion 9 |
| 7 | [07](2026-12-30-07-refactor-ocr-dead-chain-removal.md) | OCR デッドチェーン削除＋`allow(dead_code)` ブラインドスポット解消 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | refactor | レビュー Suggestion 5 |
| 8 | [08](2026-12-30-08-test-gui-import-guard-file-locality.md) | GUI `output_policy` import guard のファイル局所性復元 | Medium | 2 | 0.5 | 1.0 | 1 | 1.0 | test | レビュー Suggestion 7 |
| 9 | [09](2026-12-30-09-docs-public-api-downgrade-release-note.md) | 公開 API 降格 8 種のリリース記録 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | docs | レビュー Suggestion 6 |
| 10 | [10](2026-12-30-10-fix-resample-degenerate-guards.md) | `UprightRotation` 縮退入力ガード（0 次元・非有限 skew） | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | fix | レビュー Suggestion 10 |
| 11 | [11](2026-12-30-11-test-option-bounds-split-interior-probe.md) | option_bounds split 内部点 probe＋`out_of_core` 範囲外 assert | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | test | レビュー Suggestion 11 |
| 12 | [12](2026-12-30-12-refactor-take-or-join-diagnostics.md) | `take_or_join_cancellable` の Disconnected 診断・意図明示 | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | refactor | レビュー Suggestion 13 |
| 13 | [13](2026-12-30-13-docs-split-settings-guarantee-scope.md) | `SplitSettings` 保証スコープと `SplitOptions` 情報源 doc の整理 | Low | 2 | 0.5 | 1.0 | 1 | 1.0 | docs | レビュー Suggestion 12 |

## 依存マップと実行順の逸脱理由

- **01 → 03（直列）**: 03 は 01 と同じ rendering ファイル群（`src/render_session.rs`・`src/clean/orientation.rs`・`src/preview/render.rs`）の doc・境界テストを触るため、01 完了後に実施する。
- **02**: 前ラウンド PBI 2026-12-29-11 の後続（当該 PBI は完了・アーカイブ済み。新規依存はない）。前ラウンド台帳の積み残し「split 系 DOM 反映/読み取りの app.js 結線替え」を PBI 化して消化する。
- **05 / 08 / 12（+ 必要なら 04）は gui/src-tauri/src/tests.rs を共有しうる**ため同一バッチにしない。
- 実行順は重大度優先のため RICE 昇順とは一致しない（例: 02 は High のため実行順 2、RICE 1.07）。

## バッチ計画（フェーズE・同一ディレクトリ + ファイル排他）

| バッチ | PBI（並列） | 担当ファイルの排他根拠 |
|---|---|---|
| B1 | 01, 02, 07, 09, 10, 11, 13 | render 系コア/テスト・gui/dist/app.js+JS tests・src/ocr/mod.rs・docs・resample.rs・option_bounds_parity.rs・output_policy/options doc — 全排他 |
| B2 | 03, 06, 12 | 03 は 01 完了後（render 系 doc/テスト）・06 は batch_controller.js+JS tests・12 は batch.rs+tests.rs — 排他 |
| B3 | 04 | gui/src-tauri/src/ocr.rs（+tests.rs） — B2 の 12 完了後 |
| B4 | 05 | gui/src-tauri/src/main.rs（+tests.rs） — B3 完了後 |
| B5 | 08 | gui/src-tauri/src/tests.rs のみ — B4 完了後 |

- バッチ内境界: 型検査（cargo check）→ lint（clippy `-D warnings` 新規 error 0）→ 担当範囲の軽量テスト。サブエージェントは全体テストを実行しない（同ツリー並走の誤検知防止）。
- 最終ゲート: `RUSTC_WRAPPER="" make ci`（フルスイート）＋ `make e2e-app`（GUI 変更を含むため）。

## PBI 03 補正記録（PBI 2026-12-29-08 の byte-identical 主張の限定）

PBI 2026-12-29-08 の BDD シナリオ（`pbi/archive/2026-12-29-08-fix-render-scale-cap-unification.md:26,38`）の「正常ページ（A4〜数倍）は byte-identical」という文言は実際の不変条件より広い。実際の不変条件は「旧描画長辺（base-scaled）≤ 各経路の cap px」であり、上限を超えるページは fix PBI 08 の既知影響として cap へ縮小する（新失敗モードではない）:

- 方向判定（cap = `MAX_ANALYSIS_DIM_PX` = 2048 px・base 1.0）: 長辺 > 2048 pt のページは 1.0 ではなく `2048 / long_side` になる（例: A4×2 = 2380 pt → 0.8605）。842〜1190 pt 程度は従来どおり 1.0
- preview（cap = `MAX_PREVIEW_RENDER_DIM_PX` = 2400 px）: 旧描画長辺 > 2400 px のページで PNG が変わる（例: A3 1190×1684 pt を max_width 2400 で描画 → 旧 2.0 スケール 3368 px → 2400 px）
- OCR（cap = 4096 px）: 長辺 ≤ 16,384 pt は旧式と等価、超過分のみ縮小（PBI 08 のとおり）

同 PBI の受け入れ基準 evidence（`:52`）は「長辺 ≤ 2048 pt」「2400 px 以下」と正確に限定済みで整合。アーカイブ済み PBI 08 文書は履歴として編集せず、code doc（`src/clean/orientation.rs`・`src/preview/render.rs`・`src/render_session.rs`）を正確な文言へ統一し、各 cap の切替境界テストを追加した。

## 積み残しセクション

本ラウンドは PR #193 レビュー指摘への対処ラウンドであり、新規の積み残しテーマは追加しない。前ラウンドからの積み残しは [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md) を参照（本ラウンドの PBI 02 が「split 系 DOM 反映/読み取りの app.js 結線替え」を PBI 化して消化する）。

## DoD 反映漏れ・重複確認

フェーズ0（2026-12-30）で棚卸し済み: 本ラウンドの 13 指摘はすべて現行ブランチに未対処（grep 再実測）で、既存 PBI・アーカイブとの重複なし。`pbi/` 直下の 2026-12-30 ファイルは本台帳と 13 PBI のみ。
