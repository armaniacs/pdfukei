# バックログ台帳: AI 命名・2 段階フォールバック（2027-01-02）

出所: 21 ページ日本語入試 PDF（`shakai-mondai.pdf`）で発生した Apple Intelligence のコンテキスト上限超過（`4099 tokens > 4096`）およびフォールバック品質・GUI UX 課題を契機とする設計（[2027-01-02-ai-naming-fallback-design.md](../docs/superpowers/specs/2027-01-02-ai-naming-fallback-design.md)）を垂直スライス 2 件に分割し RICE 採点したラウンド。

## RICE 表（全候補・同一基準）

基準: Reach = 1〜10（対象ユーザー到達率）、Impact = 1（中）/ 2（大）/ 3（最大・中核価値）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 | ステータス |
|---|---|---|---|---|---|---|---|---|
| 1 | [2027-01-02-01-fix-apple-intelligence-token-budget-retry.md](archive/2027-01-02-01-fix-apple-intelligence-token-budget-retry.md) | 8（macOS 26+ オンデバイス AI 利用者） | 3（最大：AI 命名の完走・超過リトライ・可用性判定） | 0.90 | 3 | 7.20 | なし（先頭） | DONE（PR #216・アーカイブ済み） |
| 2 | [2027-01-02-02-fix-ai-fallback-quality-and-gui-ux.md](archive/2027-01-02-02-fix-ai-fallback-quality-and-gui-ux.md) | 7（フォールバック発生時・長い日本語ファイル名確認利用者） | 2（大：年度重複解消・分かりやすい日本語案内・全文確認） | 0.95 | 2 | 6.65 | PBI 01（構造化エラーコード契約を共有） | DONE（PR #216・アーカイブ済み） |

## 実行順（最終）

**01 → 02**（`01`・`02` ともに DONE。**本ラウンド実装・検証完了**。）

## 依存マップとファイル所有権

- **PBI 01**: `build.rs`, `src/ai/apple_sdk_flags.rs`, `src/ai/apple_bridge.swift`, `src/ai/apple.rs`, `src/ai/mod.rs`, `src/ai/heuristic.rs`（蒸留関数追加）, `tests/e2e/e2e_ai_metadata.rs`, `Makefile`（`e2e-real-apple` フィルタ）
- **PBI 02**: `src/ai/heuristic.rs`（`strip_period_from_line` / `extract_cover_parts` 局所改善）, `gui/dist/ai_metadata.js`, `gui/dist/ocr_ai_controller.js`, `gui/dist/app.js`, `gui/dist/index.html`, `gui/dist/styles.css`, `gui/tests/ai_metadata.test.mjs`, `gui/tests/ocr_ai_controller.test.mjs`

`src/ai/heuristic.rs` および構造化エラーコード形式（`apple_(unavailable|failed): [<code>] <detail>`）を共有するため直列（`01 → 02`）で実施する。

## 設計・実装計画ドキュメント参照

- 設計書: [2027-01-02-ai-naming-fallback-design.md](../docs/superpowers/specs/2027-01-02-ai-naming-fallback-design.md)
- 実装計画: [2027-01-02-ai-naming-fallback.md](../docs/superpowers/plans/2027-01-02-ai-naming-fallback.md)
