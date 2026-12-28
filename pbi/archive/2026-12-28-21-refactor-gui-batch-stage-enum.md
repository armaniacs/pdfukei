# PBI: GUI バッチ stage 語彙を enum 化し、ページ判定を構造化フィールド化する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
GUI ユーザーとして、バッチ処理の進捗表示とログ色分けが Rust 側の stage 語彙変更や CLI 表示文言の調整でサイレントに壊れないことを保証したい。なぜなら、表示の破壊は画面上で気づきにくく、分割結果の見落としや誤読につながるから。

## ビジネス価値
- 新しい stage 追加・typo による進捗表示のサイレント破壊が、コンパイル時（enum）と guard テスト（Rust↔JS 語彙一致）で自動検出されるようになる（現状は `&'static str` のため検出手段が存在しない）
- CLI 表示文言（`format_log`）の調整が GUI ログ色分けを壊す暗黙結合を排除し、CLI 側の表示改善を安全に行えるようにする
- ログ文言に "SPLIT" が偶発的に含まれることによる色分け誤分類を構造上排除する
- IPC 上の stage 文字列値とユーザー可視の挙動を一切変えないため、ユーザー影響ゼロのまま内部品質のみ向上する

## 優先度
- 順位: 7 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **1.07**（Reach=4 / Impact=1 / Confidence=0.8 / Effort=3.0 SP）
- 依存関係: PBI 15 完了後（gui/src-tauri/src/batch.rs 隣接のため Batch 3）。PBI 20 とはファイル非重複で並列可

## BDD受け入れシナリオ

```gherkin
Scenario: stage の enum 化で IPC 上の文字列値が変わらない
  Given GUI バッチの ProgressEvent.stage は "processing" / "ocr" / "model" / "ai" / "save" / "done" / "error" のいずれかの文字列として IPC に載っている
  When batch stage を as_str() 付きの Rust enum に置き換え、全発行点を variant 経由にする
  Then IPC 上の stage 文字列値は現行と完全同一である
  And gui/dist/batch_controller.js の stage 分岐（"done"/"error" 判定、ticker 起動 "ai"/"save"）は変更なしで引き続き動作する

Scenario: Rust 語彙と JS 既知 stage 集合の不一致を guard テストが検出する
  Given Rust 側の batch stage enum が stage 語彙の正本である
  And JS 側は既知 stage 集合を分岐として保持している
  When Rust enum に variant を追加し、JS 側の既知 stage 集合を更新しないまま guard テストを実行する
  Then Rust↔JS 語彙一致の guard テストが失敗し、JS 分岐からの漏れを検出する

Scenario: ログ色分けが構造化フィールドから取得される
  Given FileProcessResult はページ判定を人間表示 logs（format_log 由来の文字列）にのみ持つ
  And gui/dist/batch_controller.js は line.includes("SPLIT") の部分文字列判定で色分けしている
  When FileProcessResult に page_actions 構造化フィールド（camelCase・追加のみ）を追加し、JS の色分けを構造化フィールド参照に置き換える
  Then ページ判定行の色分けは page_actions の判定コードから決まる
  And logs は人間表示専用として維持され、文言は変更されない

Scenario: ログ文言中の "SPLIT" 部分文字列で色分けが誤判定しない
  Given ログ色分けは page_actions の構造化判定コードに基づく
  When logs の人間表示文言に偶発的に "SPLIT" という部分文字列が含まれる
  Then 色分け判定は logs の部分文字列に依存しないため誤分類しない
```

## 受け入れ基準
- [x] batch stage が `as_str()` 付きの Rust enum になり、`gui/src-tauri/src/batch.rs` の全発行点 9 箇所（`record_failure` / `process_batch_impl` 成功枝 / `SingleFileContext::prepare` / `SingleFileContext::load_split` のモデル DL・ページ進捗コールバック / `SingleFileContext::extract_ocr` のモデル DL・ページ進捗コールバック / `SingleFileContext::suggest_metadata` / `SingleFileContext::commit`）が variant 経由で stage を指定する
- [x] `ProgressEvent.stage` の IPC 上の文字列値は現行と完全同一（"processing" / "ocr" / "model" / "ai" / "save" / "done" / "error"）であり、`gui/dist/batch_controller.js` の既存分岐は無変更でも動作する
- [x] Rust enum 語彙と JS 既知 stage 集合の一致を検証する guard テストを追加する（`gui/tests/option_boundary.test.mjs` の Rust ソースパース家法に倣い、`node --test gui/tests/*.test.mjs` 経由で `make ci` から実行される）
- [x] `FileProcessResult`（GUI 専用 IPC 型）に `page_actions` 構造化フィールドを追加する（camelCase・追加のみ。既存フィールド・IPC 名は変更しない）。JS はフィールド欠落時にフォールバックする
- [x] GUI ログ色分け（`gui/dist/batch_controller.js` の `createBatchController.runBatchSplit`）が `line.includes("SPLIT")` の部分文字列判定から page_actions 参照に置き換わり、`logs` は人間表示専用として維持される
- [x] `src/detector/decision.rs` の `format_log`、CLI 表示出力、`tests/guards/decision_display_parity.rs` を変更しない（CLI JSON 契約にも触れない）
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] `make e2e-app` が全緑（GUI 変更を含むため）

## テスト戦略（t_wadaスタイル）

まず現行契約を pin するテスト（Red）を用意し、その pin を壊さない形で enum 化・構造化を進める。

### E2Eテスト
- `make e2e-app`（scripts/e2e-gui.sh によるリリース .app バンドルのビルドと整合検証）が通ることを確認する。stage enum 化・`page_actions` 追加はユーザー可視の振る舞い（進捗表示・ticker・ログ色分け・ログ文言）を変えないため、既存 E2E が回帰ネットとして機能する。

### 統合テスト
- `gui/src-tauri/src/tests.rs` の既存バッチ統合テスト（`process_batch_impl_emits_progress_and_commits_without_app_handle` 423 行付近、`record_failure_matches_batch_validation_and_processing_failures` 2596 行付近、`batch_progress_and_super_res_download_message` 2350 行付近）を enum 化後も通し、発行される `ProgressEvent` の stage 文字列値が現行と同一であることを pin する。
- `FileProcessResult` に `pageActions` が載ることを既存統合テストの延長で検証する。成功ファイルはページ判定分の構造化コードを持ち、失敗結果（`FileProcessResult::failed`）は既存の `logs: Vec::new()` と同様に空とする。

### 単体テスト
- Rust: stage enum の `as_str()` が現行 7 語彙と完全一致することを pin するテストを追加する。`compute_progress_percent` の既存テスト（`gui/src-tauri/src/tests.rs` 1181〜1259 行付近・stage 文字列を直接渡している）を enum 受けに更新し、上限挙動（"done"/"error" のみ 100、in-flight は 99）が不変であることを再 pin する。
- Rust: `ProgressEvent` の serde 直列化が camelCase であり、stage が enum の `as_str()` 値と一致することを検証する。
- JS: `gui/dist/batch_controller.js` は UI を注入可能な DOM フリー構造のため、`node --test`（gui/tests/*.test.mjs）で `createProgressController.update` の ticker 起動条件（"ai"/"save"）、`createBatchController.runBatchSplit` の page_actions 由来色分け、page_actions 欠落時のフォールバック、logs 文言に "SPLIT" を含む場合も誤分類しないことを検証する。
- Guard: Rust enum variant を batch.rs ソースからパースし、JS 既知 stage 集合と一致検証する guard テストを gui/tests/ 配下に追加する（ファイル名は例: `batch_stage_boundary.test.mjs`）。

## 実装アプローチ
Outside-In: ユーザー可視の契約（IPC 上の stage 文字列・ログ色分け挙動）を先に pin し、内部実装（enum 化・構造化フィールド追加）を外部契約不変のリファクタとして進める。Red-Green-Refactor の縦スライス順:

1. **Red（pin）**: 現行の stage 語彙 7 種と発行点 9 箇所、JS 分岐（batch_controller.js の 52 / 104 / 169 行付近）を確認し、enum `as_str()` 値の pin テストと `ProgressEvent` 直列化テストを先に書く。
2. **Green（enum 化）**: `BatchStage` enum（`as_str()` 付き・match で全 variant 網羅）を導入し、`compute_progress_percent` を enum 受けに、発行点を variant 経由に置換する。`ProgressEvent.stage` は IPC 契約維持のため `&'static str` のまま、`stage.as_str()` を IPC に載せる。
3. **Green（既存テスト更新）**: `gui/src-tauri/src/tests.rs` の stage 文字列テストを enum 受けに更新し、上限挙動が不変であることを確認して緑にする。
4. **Green（guard）**: `option_boundary.test.mjs` 家法で batch.rs ソースから enum variant をパースし、JS 既知 stage 集合との一致を検証する guard テストを追加する。
5. **Green（構造化）**: `FileProcessResult` に `page_actions`（camelCase・追加のみ）を追加する。値は `SplitDecision::action_code()` 由来の構造化コード（検査フローと同一の機械可読語彙）とし、JS の色分けを page_actions 参照に置き換える。page_actions 欠落時は構造化色分けを行わず既定表示へフォールバックする。
6. **Refactor**: 発行点に残った stage リテラルの直接指定を検査して除去し、`RUSTC_WRAPPER="" make ci`・`make e2e-app` を通す。`format_log`・CLI 出力・`logs` 文言の無変更を最終確認する。

## 見積もり
3.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 15（panic 閉じ込め・[2026-12-28-15-fix-batch-panic-containment.md](2026-12-28-15-fix-batch-panic-containment.md)）完了後に着手する。両 PBI が `gui/src-tauri/src/batch.rs` を変更するため Batch 3 配置。PBI 20（[2026-12-28-20-refactor-cli-report-render-aggregation.md](2026-12-28-20-refactor-cli-report-render-aggregation.md)）とはファイル非重複のため並列可。単一ファイル提案フロー（`gui/src-tauri/src/ai.rs`）の別 stage 語彙は本 PBI で変更しない（台帳送り・再検討トリガー: 提案フロー進捗表示の改修時）。
- テスタビリティ: stage 意味論が `compute_progress_percent` の match に集約され、enum 化により variant 網羅がコンパイル時に強制される。JS 側は UI 注入可能な既存構造により `node --test` で検証可能。guard テストは dto.rs ソースパースの家法（`option_boundary.test.mjs`）を踏襲する。
- 非機能要件: IPC 契約の文字列値不変（`ProgressEvent.stage` は `&'static str` 維持、`#[serde(rename_all = "camelCase")]` 維持）。CLI 側には一切触れない（`src/detector/decision.rs` の `format_log`、CLI 表示、CLI JSON 契約、`tests/guards/decision_display_parity.rs`）。GUI はゼロビルドのため新規依存追加禁止（gui/dist は vanilla JS・ES モジュールを維持）。`page_actions` は追加のみで破壊的変更なし。

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
行番号はレビュー時点の実測。実装時にはズレるため、必ず関数名で実コードを再確認すること。

**stage 語彙（Rust 側・gui/src-tauri/src/batch.rs）**

- `ProgressEvent`（58-70 行付近・`#[serde(rename_all = "camelCase")]`）: `stage: &'static str`（68 行付近）。stage 語彙の意味論は `compute_progress_percent`（78-103 行付近）の match（88-99 行付近）にのみ存在する。`"done" | "error"` は (1.0, 100)、`"ocr" | "model" | "processing"` はページ進捗比で上限 99、`"ai" | "save"` は (1.0, 99)、`_` は (0.0, 99)。
- 発行点 9 箇所（いずれも `ProgressEmitter::emit_progress` / `emit_with_pages` 経由・115-160 行付近）:
  - `record_failure`: "error"（306 行付近）
  - `process_batch_impl` 成功枝: "done"（420 行付近）
  - `SingleFileContext::prepare`: "processing"（528 行付近）
  - `SingleFileContext::load_split` 超解像モデル DL コールバック: "model"（582 行付近）
  - `SingleFileContext::load_split` 超解像ページ進捗コールバック: "processing"（614 行付近）
  - `SingleFileContext::extract_ocr` OCR モデル DL コールバック: "model"（673 行付近）
  - `SingleFileContext::extract_ocr` ページ進捗コールバック: "ocr"（693 行付近）
  - `SingleFileContext::suggest_metadata`: "ai"（737 行付近）
  - `SingleFileContext::commit`: "save"（781 行付近）
- 既存テスト: `gui/src-tauri/src/tests.rs` 1181-1259 行付近が stage 文字列を直接渡して `compute_progress_percent` の上限挙動を pin している。

**stage 分岐とログ色分け（JS 側・gui/dist/batch_controller.js）**

- `computeProgressPercent`（45-58 行付近）: 52 行付近で `payload.stage === "done" || payload.stage === "error"`（percent が数値でない場合のフォールバック経路）。
- `createProgressController.update`（96-107 行付近）: 104 行付近で stage が "ai" / "save" のとき `startTicker` を起動。
- `createBatchController.runBatchSplit`（141-185 行付近）: 168-169 行付近で `fileRes.logs` の各行を `line.includes("SPLIT") ? "split" : "keep"` で色分け。

**ログ行の再解析（parse, don't format 違反）**

- `build_logs`（batch.rs 827-849 行付近）: 834 行付近で `d.format_log()` の表示用文字列を logs に積み、IPC（`FileProcessResult.logs`・`FileProcessResult` は 163-178 行付近、`logs` は 176 行付近）に載せる。
- `format_log` は `src/detector/decision.rs` 372 行付近（`impl PageDetection`）で定義。`"Page {:>4}: {:<6}(ratio=...)"` 形式で、ラベルは `SplitDecision::action_label()`（125 行付近）。
- `tests/guards/decision_display_parity.rs` が全 variant の `format_log` 出力をバイト一致で pin（`format_log_output_is_pinned_for_every_variant`・156 行付近）。このため CLI 表示の文言調整が GUI 色分けを静かに壊しうる。

**別語彙（本 PBI の対象外・台帳送り）**

- 単一ファイル提案フロー `gui/src-tauri/src/ai.rs` の `suggest_metadata_impl`（125 行以降）: "prepare"（145 行付近）/ "ocr_model"（159・171 行付近）/ "ocr"（180 行付近）/ "extract_text"（201 行付近）/ "infer"（212 行付近）。batch の "model" と suggest の "ocr_model" は同一概念の不一致命名だが、本 PBI では触らない。台帳送り（トリガー: 提案フロー進捗表示の改修時）。

**正しい先例（同じコードベース内）**

- 検査フローは構造化済み: `src/preview/inspect.rs` 144-145 行付近が `SplitDecision::action_code()`（`src/detector/decision.rs` 111 行付近・`action_label()` とは別の機械可読コード）を DTO に載せ、`src/preview/dto.rs` の `PageInspectionDto`（14-35 行付近）は構造化コード（`action` / `auto_action` / `reason_code`・22-32 行付近）と人間表示（`log_line`・34 行付近）を別フィールドで持つ。JS は `gui/dist/queue.js` 59 行付近で `pg.action === "drop"` と構造化比較する。
- guard 家法: `gui/tests/option_boundary.test.mjs` 21 行付近で Rust ソース（dto.rs）を読み、`rustStructFields` で構造体フィールドをパースして JS↔Rust 契約を検証する。

### 実装手順
1. 現行 pin（Red）: stage 語彙 7 種・発行点 9 箇所・JS 分岐（52 / 104 / 169 行付近）を実コードで再確認し、enum `as_str()` 値の pin テストと `ProgressEvent` 直列化テストを先に書く。
2. `BatchStage` enum（`as_str()` 付き・match で全 variant 網羅）を導入し、`compute_progress_percent` を enum 受けに変更、発行点 9 箇所を variant 経由に置換する。`ProgressEvent.stage` は `&'static str` のまま `stage.as_str()` を IPC に載せる。
3. `gui/src-tauri/src/tests.rs` の既存 stage 文字列テスト（1181-1259 行付近）を enum 受けに更新し、上限挙動（"done"/"error" のみ 100）が不変であることを確認する（Green）。
4. JS↔Rust 語彙一致 guard テストを gui/tests/ 配下に新規追加する（batch.rs ソースから enum variant をパースし、JS 既知 stage 集合と等価検証）。variant 追加時に guard が失敗することを一度確認する。
5. `FileProcessResult` に `page_actions`（camelCase・追加のみ）を追加する。値は `SplitDecision::action_code()` 由来の構造化コードとし、`build_logs` が `report.detections` を積む順序・件数と対応させる。形状（配列か、`{ pageNumber, action }` の組か）は実装時に確定し、テストで pin する。失敗結果は `FileProcessResult::failed` が `logs: Vec::new()` と同様に空とする。
6. `createBatchController.runBatchSplit` の色分けを page_actions 参照に置換し、page_actions 欠落時は構造化色分けをスキップして既定表示にフォールバックする。ticker 起動条件・`computeProgressPercent` の stage 分岐は変更しない。JS テストを書く（Green）。
7. `RUSTC_WRAPPER="" make ci`・`make e2e-app` を実行し、`format_log`・CLI 出力・`logs` 文言の無変更を最終確認する（Refactor）。

### 落とし穴
- `ProgressEvent.stage` は IPC 契約維持のため `&'static str` のままにする（フィールドの型を enum に置き換えない）。enum は発行点と `compute_progress_percent` 内部でのみ使う。serde の camelCase rename も維持する。
- enum 化により Rust 側の typo・網羅漏れはコンパイル時に防げるが、JS 側の語彙一致は guard テストでしか検出できない。guard テストを必ず追加し、「variant を追加して JS を更新しないと失敗する」ことを手順 4 で確認する。
- suggest フロー（gui/src-tauri/src/ai.rs）の別語彙（"prepare" / "ocr_model" / "ocr" / "extract_text" / "infer"）は本 PBI で触らない。batch の "model" と suggest の "ocr_model" の統一は台帳送り（トリガー: 提案フロー進捗表示の改修時）。
- `build_logs` のログ文言は人間表示として維持する。文言変更は `tests/guards/decision_display_parity.rs`（バイト一致 pin）と CLI 表示に影響するため禁止。`format_log`・CLI 出力・CLI JSON 契約は一切変更しない。
- `page_actions` は追加フィールドのみ。既存 `FileProcessResult` フィールドの削除・型変更・IPC 名変更をしてはならない。JS 側はフィールド欠落時にフォールバックする（後方互換）。
- `page_actions` と `logs` のページ行対応の設計に注意する。`"Page N"` 接頭辞の再解析を JS に新たに導入すると本 PBI の目的（parse, don't format）に反する。page_actions 側にページ番号を持たせる等、構造化情報での対応付けを検討し、選択した契約を guard・JS テストで pin する。
- `compute_progress_percent` は現在 `_ => (0.0, 99)` の未知 stage フォールバックを持つ。enum 受けの match に置き換える際は既存テスト（tests.rs 1181-1259 行付近）の上限挙動（99 / 100 cap）を維持する。
- GUI はゼロビルド（gui/dist は vanilla JS・ES モジュール）。新規依存・ビルドステップの追加は禁止。
- PBI 15（panic 閉じ込め）が同じ `gui/src-tauri/src/batch.rs` を変更するため、着手前に PBI 15 の完了を確認する（Batch 3 前提）。

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] `make e2e-app` が全緑（GUI 変更を含むため）
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `gui/src-tauri/src/batch.rs`（`BatchStage` enum + `as_str`、発行点 9 箇所を variant 経由化、`FileProcessResult` へ `page_actions`（pageNumber / action / logIndex）追加）
- `gui/src-tauri/src/tests.rs`（stage enum 受け更新、`as_str` / serde pin テスト、pageActions 統合テスト拡張）
- `gui/dist/batch_controller.js`（`BATCH_STAGE` 定数 + TERMINAL/TICKER セット化、pageActions 由来の色分け、`logs` は人間表示専用に降格・欠落時フォールバック）
- `gui/tests/batch_controller.test.mjs`（構造化色分け・フォールバック・E2E 色分けテスト追加）
- 新規: `gui/tests/batch_stage_boundary.test.mjs`（Rust `as_str` 語彙 ↔ JS `BATCH_STAGE` 一致・ワイヤ契約 pin・生リテラル分岐禁止・action_code 網羅）

### 検証結果
- `cargo check -p pdfukei-gui`: OK／`cargo clippy -p pdfukei-gui --all-targets`: 違反 0
- `cargo test -p pdfukei-gui --bin pdfukei-gui`: 75 passed／`node --test gui/tests/*.test.mjs`: 301 passed（担当 2 ファイル 13 passed 含む）
- ガードの負の検証: Rust variant 追加時にガードが失敗することを実証後、元へ復元
- `RUSTC_WRAPPER="" make ci`: 全緑（940 tests passed）／`make e2e-app`: 全緑
