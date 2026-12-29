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

| 実行順 | PBI | 候補 | 重大度 | R | I | C | E | RICE | 種別 | 出所 | 状態 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | [01](archive/2026-12-30-01-fix-render-scale-nonfinite-degenerate.md) | `render_scale_for` 非有限・縮退入力硬化（MediaBox overflow の abort 貫通閉鎖） | Critical+Medium | 3 | 3 | 1.0 | 1 | 9.0 | fix | レビュー Critical #1 / Suggestion 2 | **DONE** |
| 2 | [02](archive/2026-12-30-02-refactor-split-schema-app-wiring.md) | split オプション schema の app.js 結線替え＋source guard | High | 2 | 2 | 0.8 | 3 | 1.07 | refactor+test | レビュー Suggestion 1 | **DONE** |
| 3 | [03](archive/2026-12-30-03-test-render-cap-claim-boundary.md) | render cap の byte-identical 主張訂正＋境界テスト | Medium | 2 | 1 | 1.0 | 1 | 2.0 | test+docs | レビュー Suggestion 3 | **DONE** |
| 4 | [04](archive/2026-12-30-04-fix-gui-ocr-measurement-window.md) | GUI OCR 計測 elapsed 窓の旧契約復元 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | fix | レビュー Suggestion 4 | **DONE** |
| 5 | [05](archive/2026-12-30-05-fix-gui-batch-cancel-slot-concurrency.md) | バッチ停止フラグスロットの並行安全（`process_batch` 直列化） | Medium | 2 | 1 | 1.0 | 1 | 2.0 | fix | レビュー Suggestion 8 | **DONE** |
| 6 | [06](archive/2026-12-30-06-fix-gui-stop-label-race.md) | stopBatch 停止ラベル競合（`cancel_batch` の戻り値判定） | Medium | 2 | 0.5 | 1.0 | 1 | 1.0 | fix | レビュー Suggestion 9 | **DONE** |
| 7 | [07](archive/2026-12-30-07-refactor-ocr-dead-chain-removal.md) | OCR デッドチェーン削除＋`allow(dead_code)` ブラインドスポット解消 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | refactor | レビュー Suggestion 5 | **DONE** |
| 8 | [08](archive/2026-12-30-08-test-gui-import-guard-file-locality.md) | GUI `output_policy` import guard のファイル局所性復元 | Medium | 2 | 0.5 | 1.0 | 1 | 1.0 | test | レビュー Suggestion 7 | **DONE** |
| 9 | [09](archive/2026-12-30-09-docs-public-api-downgrade-release-note.md) | 公開 API 降格 8 種のリリース記録 | Medium | 2 | 1 | 1.0 | 1 | 2.0 | docs | レビュー Suggestion 6 | **DONE** |
| 10 | [10](archive/2026-12-30-10-fix-resample-degenerate-guards.md) | `UprightRotation` 縮退入力ガード（0 次元・非有限 skew） | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | fix | レビュー Suggestion 10 | **DONE** |
| 11 | [11](archive/2026-12-30-11-test-option-bounds-split-interior-probe.md) | option_bounds split 内部点 probe＋`out_of_core` 範囲外 assert | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | test | レビュー Suggestion 11 | **DONE** |
| 12 | [12](archive/2026-12-30-12-refactor-take-or-join-diagnostics.md) | `take_or_join_cancellable` の Disconnected 診断・意図明示 | Low | 1 | 0.5 | 1.0 | 1 | 0.5 | refactor | レビュー Suggestion 13 | **DONE** |
| 13 | [13](archive/2026-12-30-13-docs-split-settings-guarantee-scope.md) | `SplitSettings` 保証スコープと `SplitOptions` 情報源 doc の整理 | Low | 2 | 0.5 | 1.0 | 1 | 1.0 | docs | レビュー Suggestion 12 | **DONE** |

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

## 実行結果（2026-12-30）

全 13 PBI を重大度順に実装・統合検証し完了。最終ゲート: `make ci` **1,011/1,011 passed**（PR #193 時点 1,001 → **+10**・fmt/clippy `-D warnings`/JS 347〔+12〕/shell/JSON 込み）＋ `make e2e-app` **GUI E2E passed**。既存テストの削除・緩和は 0 件。負の検証は 11 件（01/02/03/04/05/06/07/08/10/11/12）で RED→復元 PASS を確認（09/13 は docs のみ）。

- **01（fix・`62de1fc`）**: `render_page_scaled` を `Result<Pixmap>` 化し入口で寸法・スケール・scaled dims（上限 `MAX_PIXMAP_SIDE_PX = 8192`）を検証。`render_scale_for` の非有限/非正入力は `0.0` 返却へ（旧: `base_scale` 漏洩）、`max_px < 1` の 1px floor を無効化。4 経路＋dewarp/apply へ `?` 伝播、detector 独自描画経路にも同種検査。テスト +3（40 桁 MediaBox fixture 回帰含む）。負の検証: 非有限分支を `return base_scale` 戻しで縮退テスト FAIL → PASS
- **02（refactor+test・`d37a664`）**: app.js の split DOM 反映/読み取り/change 登録を `SPLIT_OPTION_FIELDS` ループ＋生成関数へ結線（el 13 束縛削除・`SPLIT_FIELD_COMMIT` 9 フィールドで per-element 意味論保持・方向ラジオ名も schema 由来）。pin 先行 4 件（旧手書き結線で Green 確認）＋ guard/behavior 6 件（`gui/tests/split_schema_binding.test.mjs` 計 10）。prune/redact/simplification_contract の app.js pin を新契約へ更新。負の検証: schema ダミーフィールドで 2 guard FAIL。JS 335→347
- **03（test+docs・`3f3edc6`）**: orientation/preview/render_session の doc を正確な不変条件（旧描画長辺 ≤ cap px）へ統一し、台帳に PBI 08 主張の補正記録を追記。境界テスト +3（2048/2400/4096 の丁度・+ε・代表例）。負の検証: cap 2399 変更で preview 境界テスト FAIL
- **04（fix・`1efd52a`）**: `Instant::now()` を `build_backend_with_progress` 後へ戻し OCR elapsed 窓を旧 `extract_ocr_after_split` と同一に。順序の source pin テスト +1。負の検証: タイマー前移動で FAIL
- **05（fix・`d43707e`）**: `BatchCancelState` に `running: AtomicBool` と RAII `BatchRunGuard` を導入し並行 `process_batch` を新失敗モード「別のバッチ処理が実行中です」で拒否、全終了経路でスロット解放。`cancel_batch` は `request_stop` 委譲（IPC 名・型不変）。テスト +1。負の検証: ガードバイパスで FAIL
- **06（fix・`3ac605b`）**: `stopBatch` が `cancel_batch` の戻り値 true のときのみ停止ラベル/ログを立てるよう修正。JS テスト +2（false 返却・例外）。負の検証: 戻り値無視で FAIL
- **07（refactor・`7f18395`）**: デッドチェーン 2 関数削除＋不要 import 整理、`extract_ocr_on_rendered_pages` を `#[cfg(test)]` ゲート化。`allow(dead_code)` 0 件。負の検証: ダミー dead fn で clippy FAIL
- **08（test・`ffd307c`）**: `output_policy_import_block` を新設し 4 関数 import 検査を `batch.rs` 単体に限定。負の検証: `dto.rs` re-export＋`batch.rs` の `use crate::dto::...` 迂回で FAIL → PASS
- **09（docs・`e99849f`）**: `CHANGELOG.md` `[Unreleased] ### Changed` に公開 API 降格 8 種（preview 4・ocr 4〔削除 2 含む〕）と互換方針を記録
- **10（fix・`29f567b`）**: `UprightRotation::new` に debug_assert、`coords` に `saturating_sub` と非有限座標 `None` 扱い。テスト +1。負の検証: 旧 unchecked 境界で FAIL
- **11（test・`f0612dd`）**: split 受理プローブを 5 サンプル（端点+25/50/75%）へ拡張、`out_of_core` の範囲外 assert 追加。負の検証: validate の内部拒否一時変更で FAIL
- **12（refactor・`69e1b8c`）**: `wait_join_channel`/`WaitJoinOutcome` に分離し `Disconnected` を停止と区別、doc に detached ヘルパー設計と意味を明記。テスト +1。負の検証: Disconnected→Stopped 誤報で FAIL
- **13（docs・`d466760`）**: `SplitSettings` 網羅的分解の保証範囲（`SplitSettings` フィールドのみ）と `SplitOptions` との役割分担を doc に明記

補足: 台帳・PBI 13 件の起票コミット `96b78b1`。テスト件数内訳: lib 601・guards 9+・統合・gui 86（83→+3）・JS 347（335→+12）。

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
