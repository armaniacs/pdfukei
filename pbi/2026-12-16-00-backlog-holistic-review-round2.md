# バックログ台帳: 大局的コードレビュー第2ラウンド（2026-12-16）

出所: `/holistic-code-review`（2026-12-16実施、改善テーマ3件）の候補をRICE採点しPBI化したラウンド。
前ラウンドまでの台帳は追記型で保持し、今回の候補は `2026-12-16-16`〜`18` として継続採番する。

## RICE表（全候補・同一基準）

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---|---|---|---|---|---|
| 1 | `2026-12-16-16-refactor-pdf-object-helpers.md` | 7（PDF機能追加のたびに参照解決を触る） | 1（中：重複削減・エラー挙動の統一） | 1.0 | 2 | 3.5 | なし |
| 2 | `2026-12-16-17-refactor-gui-queue-module.md` | 6（GUI の判定・テストを頻繁に触る） | 1（中：振る舞いテスト追加） | 1.0 | 2 | 3.0 | なし |
| 3 | `2026-12-16-18-refactor-redact-submodules.md` | 5（redact の Slice 2/3 拡張で必ず触る） | 1（中：SoC・保守性） | 1.0 | 2 | 2.5 | 16（共通 PDF ヘルパー利用） |

## 実行順（最終）

16 → 17 → 18（RICE降順。18 は 16 に依存。16と17はファイル非重複のため並列ウェーブ候補）。

## 実行結果

- Wave 1（並列 worktree）: PBI 16（PR #61, merge `98c4475`）と PBI 17（PR #60, merge `c50845b`）を CI green 確認後に main へマージ。
- Wave 2: PBI 18（PR #63, merge `c79c3e2`）を CI green 確認後に main へマージ。`src/redact.rs` を `src/redact/` 配下の責務別サブモジュール（`mod.rs` / `resources.rs` / `raster.rs` / `ccitt.rs` / `jpeg.rs` / `tree.rs` / `cleanup.rs`）へ分割し、`deref_object` を共通ヘルパーへ移行。ラウンド全3件完了。

## 依存マップとファイル所有権

- 16: `src/pdf_obj.rs`（新規）、`src/lib.rs`、`src/splitter.rs`、`src/metadata.rs`、`src/pdf_text/mod.rs`
- 17: `gui/dist/queue.js`（新規）、`gui/dist/app.js`、`gui/tests/queue.test.mjs`（新規）、`Makefile`
- 18: `src/redact/**`（`src/redact.rs` をモジュール分割）。16 の完了後に着手（`src/pdf_obj` を使う）。
- 16 と 17 はファイル非重複で並列実行可能。18 は 16 完了後に実行。

## 台帳送りと再検討トリガー

- 署名関連（`ON HOLD`）と `--redact-hidden` Slice 2/3（`pbi/2026-12-15-02-feat-redact-hidden-half.md`）は従来どおり対象外。
- なし（今回のレビュー候補3件はすべて実装・検証対象）。

## 積み残しセクション

なし（レビューは TOP 3 テーマに収束し、出力制限による積み残しなし）。
