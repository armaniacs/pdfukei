# バックログ台帳: 大局的コード改善ラウンド7（2026-12-31）

出所: 2026-12-31 ユーザー依頼 `/holistic-code-improvement`。holistic-code-review（DRY / SoC / 拡張性 / 堅牢性・セキュリティ・リソースの 4 観点をサブエージェント並列レビュー）の報告書は `.holistic-review-tmp/holistic-2026-12-31.md`（gitignore 済み）。差分スコープ: 2026-12-29 ラウンドでクローズ済みのテーマとトリガー未発火の台帳送りは除外。未コミットだった性能改善 PBI 03〜07 は先にコミット・アーカイブ済み（`d91dbd3` / `04ec116` / `fd233ae`）。

## スコープと不変条件

- 無劣化クロップ分割（I1）/ ピュア Rust（I3・外部 PDF ライブラリ禁止）/ ゼロビルド GUI（I4・vanilla JS ESM）/ CLI・GUI コアロジック共有（I5）/ CLI ファースト（I6）/ ネットワーク境界（I7）を厳守する。
- refactor 型は外部挙動・出力バイト・エラー文言・JSON キー順・DOM/IPC 契約を不変にする。fix 型は防御・失敗モードの改善を対象にし正常系出力は不変。
- `serde_json` の `preserve_order` 無効、`tract-onnx` `0.23.11` 単一、`orono-tiny = "=0.2.9"` / `doc-restoration = "=0.4.1"` の exact pin を維持。
- 既存の `ON HOLD` PBI（`2026-12-04-01` / `2026-12-04-02`）には介入しない。
- 未追跡・gitignore 対象の `graphify-out/` と `.holistic-review-tmp/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）、最終ゲートは `make ci` + `make build`。GUI 変更を含むバッチは最終確認で必要に応じ `make e2e-app`。

## RICE 表（実行順）

基準: Reach = 1〜10（今後 1 年の保守関与頻度）、Impact = 3 実害 / 2 大 / 1 中 / 0.5 小、Confidence = 1.0 コード確定 / 0.8 設計判断残存、Effort = SP。RICE = R×I×C/E。

| 実行順 | PBI | 候補# | タイトル | 依存 | R | I | C | E | RICE | 種別 | 状態 |
|---:|---|---|---|---|---:|---:|---:|---:|---:|---|---|
| 1 | [08](archive/2026-12-31-08-refactor-split-decision-meta-ssot.md) | 7 | SplitDecision meta SSOT 化と GUI JS アクション表の parity ガードを追加する | なし | 7 | 2 | 1.0 | 4 | 3.5 | refactor | `DONE`（ローカル検証済み） |
| 2 | [09](archive/2026-12-31-09-refactor-decision-counts-shared.md) | 8 | 判定件数集計を `DecisionCounts` に共有化する | 08（`decision.rs`） | 6 | 2 | 1.0 | 1 | 12.0 | refactor | `DONE`（ローカル検証済み） |
| 3 | [10](archive/2026-12-31-10-refactor-pdf-decode-limit-unification.md) | 10 | PDF ストリームの 512MiB デコード上限・エラー写像を `pdf_obj` に統一する | なし | 5 | 2 | 1.0 | 1 | 10.0 | refactor | `DONE`（ローカル検証済み） |
| 4 | [11](archive/2026-12-31-11-fix-layer2-worker-robustness.md) | 1 | Layer 2 ワーカー境界のキャンセル・panic 位置・バックプレッシャを堅牢化する | なし | 8 | 2 | 1.0 | 2 | 8.0 | fix | `DONE`（ローカル検証済み） |
| 5 | [12](archive/2026-12-31-12-refactor-option-exhaustiveness-guards.md) | 11a | CLI clean オプションと Gui OCR 既定値の網羅保護を追加する | なし | 6 | 1 | 1.0 | 1 | 6.0 | refactor | `DONE`（ローカル検証済み） |
| 6 | [13](archive/2026-12-31-13-refactor-ocr-engine-background-factory.md) | 4 | OCR EngineDescriptor に背景用 factory と variant-aware ready を追加する | なし | 5 | 2 | 1.0 | 2 | 5.0 | refactor | `DONE`（ローカル検証済み） |
| 7 | [14](archive/2026-12-31-14-refactor-ocr-lifecycle-core.md) | 5 | OCR バックエンドの再構築ライフサイクルを core へ共有化する | 13（チェーン） | 6 | 1 | 1.0 | 3 | 2.0 | refactor | `DONE`（ローカル検証済み） |
| 8 | [15](archive/2026-12-31-15-refactor-output-finalize-shared.md) | 6 | 出力予約・finalize protocol を共有 pipeline に集約する | 14（`main.rs`） | 7 | 2 | 1.0 | 3 | 4.67 | refactor | `DONE`（ローカル検証済み） |
| 9 | [16](archive/2026-12-31-16-fix-super-res-panic-reuse.md) | 3 | super-res バックエンドを包含 panic 後に無効化・再構築する | 15（`main.rs`） | 4 | 3 | 1.0 | 3 | 4.0 | fix | `DONE`（ローカル検証済み） |
| 10 | [17](archive/2026-12-31-17-fix-ai-comm-log-daily-cap.md) | 12 | AI 通信ログ DailyDir にサイズ上限と肥大化ファイル読込防御を追加する | なし | 4 | 2 | 1.0 | 2 | 4.0 | fix | `DONE`（ローカル検証済み） |
| 11 | [18](archive/2026-12-31-18-fix-layer2-filter-boundary-guards.md) | 13 | Layer 2 画素フィルタと参照テーブル入口の境界ガードを統一する | なし | 4 | 1 | 1.0 | 1 | 4.0 | fix | `DONE`（ローカル検証済み） |
| 12 | [19](archive/2026-12-31-19-refactor-layer2-plan-commit-shared.md) | 2 | Layer 2 直列/並列の計画・スロット・コミット・GC・DTO を共有化する | 11（`apply.rs`） | 8 | 2 | 1.0 | 5 | 3.2 | refactor | `DONE`（ローカル検証済み） |
| 13 | [20](archive/2026-12-31-20-refactor-ocr-ai-defaults-ssot.md) | 9 | OCR/AI 既定値を core 定数 SSOT 化し GUI JS parity を追加する | 12（`cli.rs`/`dto.rs`） | 6 | 1 | 1.0 | 2 | 3.0 | refactor | `DONE`（ローカル検証済み） |
| 14 | [21](archive/2026-12-31-21-refactor-clean-page-dto-exhaustive.md) | 11b | CleanPageDto の生成・マージを網羅保護する | 10（`compose.rs`）, 19（`apply.rs`） | 5 | 1 | 1.0 | 2 | 2.5 | refactor | `DONE`（ローカル検証済み） |
| 15 | [22](archive/2026-12-31-22-refactor-pixel-utils-shared.md) | 14 | 画素変換と双一次軸テーブルを中立モジュールへ集約する | 18（`raster.rs`/`protect.rs`） | 7 | 1 | 1.0 | 3 | 2.33 | refactor | `DONE`（ローカル検証済み） |

### 実行順の逸脱理由（純 RICE 順からの変更）
- `07→08`: 候補8（PBI 09, RICE 12.0）は `decision.rs` を共有する候補7（PBI 08）に依存するため先に 08。
- `4→5→6`: 候補4→5→6 は `main.rs` / OCR ライフサイクルの依存チェーン。PBI 14 は RICE 順位より前倒しして 15・16 の前に置く。
- `1→2→11b`: `apply.rs` を共有する PBI 11 → 19 → 21 の順。
- `13→14`: `raster.rs`/`protect.rs` を共有する PBI 18 → 22 の順。
- `11a→9`: `cli.rs`/`gui/dto.rs` を共有する PBI 12 → 20 の順。

## バッチ計画（ファイル排他・同一ディレクトリ戦略）

統合側（メインエージェント）が git・台帳・INDEX 相当を独占し、サブエージェントは担当ファイルのみ編集する。バッチ内境界は型検査 → lint → 担当範囲テスト、最終ゲートはフル `make ci` + `make build`。

| バッチ | 並列 PBI | 担当ファイル排他 |
|---|---|---|
| B1 | 08, 10, 11, 12, 13, 17, 18 | 08: decision.rs/gui JS/guard、10: compose/redact/pdf_obj、11: apply.rs/panic_guard、12: cli.rs/gui dto/tests、13: ocr engine/engines/speculative、17: ai comm_log/openai_compat、18: filters/raster/protect |
| B2 | 09, 14, 19, 20 | 09: decision/inspect/splitter、14: main.rs/ocr session、19: apply.rs/enhance mod、20: cli.rs/gui dto/ai/JS |
| B3 | 15, 22 | 15: pipeline/main/gui batch、22: pixel/raster/protect/detector/ocr render |
| B4 | 16, 21 | 16: super_res/main、21: clean/mod/compose/apply |

## 積み残し・台帳送り候補と再検討トリガー

- OCR `recognize_images` と streaming の契約統一（トリガー: 新エンジン追加時）
- `DewarpEstimator` / `FigureProtectionEstimator` trait の注入または削除（トリガー: ONNX 推定器採用時）
- GUI の split + super-res パイプライン入口共有化（トリガー: GUI バッチ分割配線の改修時）
- `SuperResBackend` の owner メソッド一本化（公開 trait 変更のため別判断）
- 既存台帳送り（AI プロバイダ語彙、単一ファイル提案 stage 語彙、`Layer2Job` seam、行数トリガー 4 ファイル、`gui/dist/app.js`、`clean_controls.js` 乖離、`speculative.rs` 分割シーム、`redact` の `dict_usize` 等、split DOM 結線替え）はトリガー未発火のため触らない。
- ON HOLD 2 PBI（`2026-12-04-01` / `2026-12-04-02`）は設計上の保留のため触らない。

## DoD 反映漏れの棚卸し（フェーズ0）

- `pbi/` 直下の未チェックは ON HOLD 2 件と当時未コミットだった性能改善 PBI 03〜07 のみ。03〜07 はローカル実装・検証済みだったため先にコミット・アーカイブした。実装済みなのに未更新のまま残っている PBI はなし。
- `pbi/` と `pbi/archive/` の同名重複はなし。


## 実行結果（2026-12-31）

全 15 PBI（08〜22）を 4 バッチ（B1: 7 並列、B2: 4 並列、B3: 2 並列、B4: 2 並列）で実装・検証し、`pbi/archive/` へアーカイブ済み。

- バッチ内境界: 各バッチ統合後に `RUSTC_WRAPPER="" make ci` を実行し、B1 1,063/1,063・B2 1,079/1,079・B3 1,089/1,089 を通過（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）。
- 最終ゲート: `RUSTC_WRAPPER="" make ci` **1,100/1,100 passed, 0 skipped**（テスト件数はラウンド開始時 1,031 から +69）、`RUSTC_WRAPPER="" make build` 成功、`make e2e-app` 成功（GUI E2E passed）。
- 主な成果:
  - PBI 08: SplitDecision の表示メタデータを単一 `meta()` 表へ集約し、GUI JS 単一表と Rust↔JS parity テストを追加（負の検証済み）。
  - PBI 09: `DecisionCounts::from_decisions` に判定件数集計を共有化し、inspect の非網羅 `matches!` を除去（ダミーバリアント E0004 の負の検証済み）。
  - PBI 10: PDF ストリームの 512MiB デコード上限・エラー写像を `pdf_obj` に統一（compose/redact のローカル重複を削除）。
  - PBI 11: Layer 2 直列 worker のキャンセル伝播・panic 位置引継ぎ・RAII join、並列 super-res の credit バックプレッシャ・panic 中断を実装。
  - PBI 12: CLI clean / GuiOcrOptions の全フィールド網羅保護と clean cliFlag guard を追加。
  - PBI 13: EngineDescriptor に背景 factory / variant-aware ready を追加し中央 ID 特例を削除。
  - PBI 14: RebuildingOcrBackend を `src/ocr/session.rs` へ移設し CLI の unwind 処理を単一ガードへ集約。
  - PBI 15: 出力予約・finalize protocol を `pipeline::finalize_output_with_reservation` に集約し CLI 単一/バッチ/GUI バッチから利用。
  - PBI 16: super-res の panic 包含後にキャッシュを無効化し次回ローカル再構築する wrapper を追加（負の検証済み）。
  - PBI 17: AI 通信ログ DailyDir に 8MiB 上限の原子 trim と肥大化ファイルの有界読込防御を追加。
  - PBI 18: Layer 2 画素フィルタ入口の `checked_rgb_len` 境界ガードと参照テーブル長ガードを統一。
  - PBI 19: Layer 2 直列/並列のスロット計画・PDF 直列化・GC・DTO/コミットを共有化（進捗順序の既存差異は明示コメントで維持）。
  - PBI 20: OCR/AI 既定値を core 定数 SSOT 化し GUI JS parity guard を追加（負の検証済み）。
  - PBI 21: CleanPageDto の生成・マージを網羅分解／構造体リテラル化（ダミーフィールド E0063/E0027 の負の検証済み）。
  - PBI 22: 画素変換と双一次軸テーブルを中立 `src/pixel.rs` へ集約し、clean→detector/ocr の画素変換逆流を解消（構造ガード追加）。
- コミット: PBI 08〜22 を PBI 単位でコミット（計 15 コミット＋台帳/PBI ドキュメント／アーカイブ削除コミット）。PR は未作成のため、PBI 内の「コードレビュー完了（PR で実施）」チェックは未チェックのまま。
- 追加の負の証明: PBI 11 は renderer の早期 cancel 確認を一時無効化して `serial_renderer_returns_cancelled_before_parsing` が FAILED（exit 101）を確認、PBI 12 は `CleanOptions` ダミー追加で E0063/E0027、`OcrOptions` ダミー追加で E0063、clean cliFlag 改変で option boundary テスト FAIL を確認し、すべて復元後に再パス。
- 未実施の確認: PR・3-OS CI・リリースタグは未実施。台帳送り候補は上記「積み残し・台帳送り候補と再検討トリガー」のとおり。
