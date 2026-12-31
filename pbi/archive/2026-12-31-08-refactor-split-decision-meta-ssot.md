# PBI: SplitDecision meta SSOT 化と GUI JS アクション表の parity ガードを追加する

> **ステータス**: **READY**（2026-12-31 起票・未実施）
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）— 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)
> **出所**: `.holistic-review-tmp/holistic-2026-12-31.md` 08（候補7）

## ユーザーストーリー
pdfukei の保守担当者として、`SplitDecision` の表示・理由メタデータと GUI JS のアクション語彙をそれぞれ単一の表に集約し、Rust と JS の面間パリティをテストで固定したい、なぜなら現在は判定の action code・ラベル・理由文が Rust 側の 5 つの独立した網羅 match と GUI JS の複数モジュールに複製され、片方だけ更新された drift を既存テストでは検知できないから

## 優先度
- 台帳: 実行順 1（PBI 08 / 候補7）
- RICE: **3.5**（R7 I2 C1.0 E4）
- 依存関係: なし（PBI 09 が本 PBI の `src/detector/decision.rs` 変更を前提とするため後続）
- 分類: refactor（外部挙動・文言・IPC/JSON 契約は不変）
- Confidence 1.0 の根拠: 現状の全表示値は既存テストで pin 済みであり、集約先の表と既存メソッドの対応は一意に決まる

## 背景（現状と根拠）

### Rust 側: 5 つの独立した網羅 match
`src/detector/decision.rs:1` は「single-source display/reason formatting table」と謳っているが、実体は `SplitDecision` の各メソッドがそれぞれ 24 ケース（8 判定 × 理由）を網羅 match しており、単一表になっていない。

- `action_code()`: `src/detector/decision.rs:111-122`（`"split"` / `"keep"` / `"left"` / `"right"` / `"drop"` / `"split_tb"` / `"top"` / `"bottom"`）
- `action_label()`: `src/detector/decision.rs:125-136`（`SPLIT` / `KEEP` / `LEFT` / `RIGHT` / `DROP` / `SPLITV` / `TOP` / `BOTTOM`）
- `log_detail()`: `src/detector/decision.rs:140-217`
- `reason_code()`: `src/detector/decision.rs:221-248`
- `reason_text()`: `src/detector/decision.rs:252-339`
- `PageDetection::format_log()`（`src/detector/decision.rs:372-379`）は `action_label()` と `log_detail()` を参照するのみ

同じ判定に対する 5 つの match が別々に存在するため、新バリアントや新理由の追加時にどれか 1 つを漏らすと compile error にはなるが、値の対応関係（例: 同じ `ManualOverride` の理由文とコード、縦分割の表記）が表として一望できない。

### GUI JS 側: アクション語彙と手動上書き理由文の複製
- `gui/dist/page_controls.js:40-48` `VERDICT_STATUS`（7 アクションの CSS class と表示文言。`keep` は `verdictDisplayModel` `:76-79` の fallback で「単ページ維持」）
- `gui/dist/page_controls.js:50-59` `MANUAL_OVERRIDE_REASONS`（8 アクションの手動上書き理由文。`verdictDisplayModel` `:82-83` が参照）
- `gui/dist/queue.js:8-17` `MANUAL_OVERRIDES`（8 アクションの Set）、`:18` `HALF_ACTIONS`、`:81-100` `actionShortLabel`（7 アクション＋default「単ページ」）
- `gui/dist/split_controls.js:7-9` `TB_ACTIONS` / `SPLIT_ACTIONS` / `CUT_ACTIONS`、`:32-52` `overrideChoices`（「2分割」「上下2分割」「左のみ」「右のみ」「上のみ」「下のみ」「削除」等のラベルを保持）、`:59-65` `MASK_BY_ACTION`、`:67-112` `labelsFor`、`:138-143` `SINGLE_SIDE_LABEL`、`:152-214` `afterPreviewSlots`
- `gui/dist/page_controls.js:29-35` は `queue.js` の `actionShortLabel` 等を、`:36` は `split_controls.js` のヘルパを import しており、アクション語彙の定義元が 3 ファイルに分散している

### パリティガードの欠落
- Rust 単面 pin: `tests/guards/decision_display_parity.rs:28-160` が 24 ケースの `format_log` 出力、`:162-318` が `reason_code` / `reason_text` を pin しているが、`action_code` / `action_label` / `log_detail` 単体の値と、JS 側との面間一致は検査していない
- JS 単面 pin: `gui/tests/page_controls.test.mjs:321-360`（`VERDICT_STATUS`・`verdictDisplayModel`）、`gui/tests/queue.test.mjs:164-174`（`actionShortLabel`）、`gui/tests/split_controls.test.mjs:27-44`（`overrideChoices`）等。Rust ソースや表と JS 表の一致を読むテストは存在しない（`gui/tests/ai_metadata.test.mjs:524-534` のような Rust ソース読み取り型 guard は OCR 既定値にのみ存在）
- JS 側モジュール制約: `gui/tests/app_module_boundaries.test.mjs:113-124` が相対 `./` + `.js` の ES module import・`require` 禁止・export 必須を要求。`gui/tests/after_spread_preview.test.mjs:45-53` は `page_controls.js` ソース内に `afterPreviewSlots` 等のシンボルが残ることを検査している
- 契約の消費箇所: `src/preview/inspect.rs:135`（`reason_code`/`reason_text`）、`:144-145`（`action_code`）、`:157-158`、`gui/src-tauri/src/batch.rs:1103`（`action_code`）、`tests/e2e/e2e_cli.rs:290-301` と golden（`:2679`, `:2745`）が JSON キー・文言を pin している

## ビジネス価値
- 判定表示の変更・追加が Rust 側は `SplitDecision::meta()` の 1 箇所、JS 側は `gui/dist/page_actions.js` の 1 表に集約され、編集点が明確になる（測定方法: 新バリアント追加時／ラベル変更時に触る定義箇所数）
- Rust と JS のアクション語彙・手動上書き理由文の drift が CI の parity テストで検出される（測定方法: 片方のラベル/理由文を意図的に変えて parity テストが落ちることの負の検証）
- 外部挙動（CLI ログ・検査 JSON・GUI 表示文言・IPC）は完全に不変で、既存 pin テストが無変更で通る（測定方法: 既存テスト無変更 Green ＋ `make ci`）

## BDD受け入れシナリオ

```gherkin
Scenario: SplitDecision の全表示メソッドが単一メタデータ表から同一値を返す
  Given SplitDecision の全 24 ケース（8 判定 × 理由）の入力がある
  When meta() と既存の action_code / action_label / log_detail / reason_code / reason_text を呼ぶ
  Then すべての値はリファクタ前の pin 値と完全に一致し、既存 pin テストは無変更で通る

Scenario: GUI JS のアクション語彙が単一表に集約され表示挙動が不変である
  Given 8 アクション（split / split_tb / keep / left / right / top / bottom / drop）と未知アクションの入力がある
  When verdictDisplayModel・actionShortLabel・overrideChoices・overlayState・afterPreviewSlots を実行する
  Then 返り値のクラス・文言・選択肢順・オーバーレイラベルは変更前と完全に一致する

Scenario: Rust のアクション語彙と手動上書き理由文が JS 表と一致する
  Given src/detector/decision.rs のメタデータ表と gui/dist/page_actions.js の単一表がある
  When GUI の parity テストが Rust ソースと JS 表を読み取って比較する
  Then action code 集合と手動上書き理由文（8 アクション）が全件一致する
  And JS 表のいずれかの理由文だけを書き換えると parity テストが失敗する
```

## 受け入れ基準
- [x] `src/detector/decision.rs` に `SplitDecision::meta()`（または同等の公開メソッド）を追加し、`action_code` / `action_label` / `log_detail` / `reason_code` / `reason_text` の全 24 ケースを単一の網羅 match（表）に集約する。既存 5 メソッドは薄い委譲として公開シグネチャを維持する
- [x] 新バリアント／新理由の追加時にメタデータ表の網羅漏れがコンパイルエラーになり、値の二重定義が残らないことを確認する
- [x] `gui/dist/page_actions.js` を新設し、GUI のアクション語彙（action code 集合、判定ステータス文言/class、短縮ラベル、手動上書き理由文、軸/分割/半ページ分類、オーバーレイのマスク・ラベル定義）を単一表として定義する
- [x] `gui/dist/page_controls.js`・`gui/dist/queue.js`・`gui/dist/split_controls.js` が `page_actions.js` の表を参照するよう置換し、既存の公開 export（`VERDICT_STATUS` / `MANUAL_OVERRIDE_REASONS` / `actionShortLabel` 等）と関数の返り値・キー順・fallback 挙動を維持する
- [x] `gui/tests/` に Rust ソース（`src/detector/decision.rs` の表）と `gui/dist/page_actions.js` を照合する parity テストを追加する（action code 集合・手動上書き理由文 8 件を最低限カバーし、片方だけの改変で失敗すること）
- [x] ゼロビルド ES module 制約（`I4`: 相対 `.js` import のみ・`require` なし・新規ビルド工程なし）を維持し、既存の JS 単体テスト・契約テストを削除・緩和せず全緑にする
- [x] 外部挙動・文言・契約が不変である: CLI ログ、`--dry-run` / 検査 JSON のキーと値、`reason_code` / `reason_text`、GUI 表示文言と DOM class、IPC 名・引数・戻り値、エラー文言を変更しない
- [x] `RUSTC_WRAPPER="" make ci`（fmt / clippy `-D warnings` / JS・shell・Python・JSON 検査 / 全 Rust テスト）と `make e2e-app` が全緑である（gui/dist を変更するため）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で `.app` バンドル構築・同梱 JS の整合を確認する
- 既存の CLI E2E（`tests/e2e/e2e_cli.rs` の dry-run 検査 JSON・golden 文字列 :2679 / :2745、`:290-301` の reason_code / reason_text）が無変更で通ることを確認する

### 統合テスト
- `tests/guards/decision_display_parity.rs`（全 24 ケースの `format_log`・`reason_code`・`reason_text` pin）を無変更で通す
- `gui/tests/*.test.mjs`（`page_controls` / `queue` / `split_controls` / `app_module_boundaries` / `after_spread_preview` 等）を無変更で通す
- 新設の Rust↔JS parity テスト（例: `gui/tests/decision_meta_parity.test.mjs`）を追加し、Rust ソースの表と JS 表を照合する
- Rust 側に `meta()` の全ケース値・既存メソッドとの委譲一致を確認する単体／guard テストを追加する

### 単体テスト
- `gui/tests/page_actions.test.mjs`（または既存テスト拡充）で単一表のアクション語彙・理由文・分類・fallback を直接検証する
- 既存テスト（`gui/tests/page_controls.test.mjs:321-360`、`gui/tests/queue.test.mjs:164-174`、`gui/tests/split_controls.test.mjs:27-44`）の pin は残す
- 負の検証（コミットに含めない）: JS 表の手動上書き理由文 1 件だけを変更して parity テストが赤くなることを確認する

## 実装アプローチ（Outside-In / Refactor）
- **Outside-In**: まず `RUSTC_WRAPPER="" make ci` のベースライン Green と既存 pin テストの存在を確認し、parity テスト（Red）を先に書く
- **Red-Green-Refactor**:
  1. Rust: `SplitDecision::meta()` の形（構造体／内部表＋フォーマッタ）を決め、既存 5 メソッドを委譲へ置換。`tests/guards/decision_display_parity.rs` 無変更 Green を確認
  2. JS: `gui/dist/page_actions.js` に単一表を作成し、`page_controls.js` / `queue.js` / `split_controls.js` を表参照へ置換（既存 export は再 export で維持）
  3. parity テストを実装し、負の検証で検知力を確認
  4. `node --check gui/dist/*.js` → `node --test gui/tests/*.test.mjs` → `RUSTC_WRAPPER="" make ci` → `make e2e-app`
- 縦スライス順: Rust meta 集約 → JS 表集約 → 面間 parity guard → 全体検証

## 見積もり
4 SP（Rust 5 match の単一表化・JS 3 モジュールの語彙統合・Rust ソース読み取り parity テスト・既存 pin 維持の等価確認を含む）

## 技術的考慮事項
- **外部挙動・文言不変**: `action_code` / `action_label` / `log_detail` / `reason_code` / `reason_text` の全 24 ケース値、CLI ログ形式（`PageDetection::format_log()`）、検査 JSON のキー順・値、GUI の status class・statusText・reasonText・選択肢順・fallback「単ページ」/「単ページ維持」を変えない
- **IPC/JSON 契約不変**: `src/preview/inspect.rs:135,144-145,157-158` が DTO へ渡す `action` / `reason_code` / `reason_text`、`gui/src-tauri/src/batch.rs:1103` の `action_code()` 利用、Tauri IPC のコマンド名・DTO 形状を変更しない。Rust の公開メソッドシグネチャは維持する
- **既存テスト維持**: `tests/guards/decision_display_parity.rs` と GUI の既存 Node テストは削除・緩和しない。既存 export を消さない（テストが `VERDICT_STATUS` を `page_controls.js` から import しているため再 export を残す）
- **ゼロビルド制約**: `page_actions.js` は相対 `./` + `.js` import のみ、`require` なし、export 必須（`gui/tests/app_module_boundaries.test.mjs:113-124`）
- **reason_text の表現差**: Rust の `reason_text`（例: 「見開き分割（ノド検出: …）」）と JS の `VERDICT_STATUS` statusText（例: 「2分割対象」）は元々別文言であり、一致させる対象ではない。parity で同一性を要求するのは action code 集合と `MANUAL_OVERRIDE_REASONS`（Rust の `reason_text` の `ManualOverride` 8 件と完全一致することを確認済み）に限る

## 実装者向け注記

### 現状コードの確認（2026-12-31 確認済み）
- `src/detector/decision.rs` の 5 メソッドはそれぞれ独立した 24 ケース網羅 match（`:111-122`, `:125-136`, `:140-217`, `:221-248`, `:252-339`）。ファイル冒頭 `:1` の doc コメントは single-source と書かれているが実装は未集約
- `gui/dist/page_controls.js:40-59` の `VERDICT_STATUS`・`MANUAL_OVERRIDE_REASONS`、`gui/dist/queue.js:8-18,81-100`、`gui/dist/split_controls.js:7-9,59-65,67-112,138-143` に語彙・ラベルが分散
- 既存 pin: `tests/guards/decision_display_parity.rs:28-160,162-318`、`gui/tests/page_controls.test.mjs:321-360`、`gui/tests/queue.test.mjs:164-174`、`gui/tests/split_controls.test.mjs:27-44`
- Rust ソースを読む JS guard の前例: `gui/tests/ai_metadata.test.mjs:524-534`（`readFileSync` で `src/` を読み regex 抽出）。parity テストも同じ方式（リポジトリルートを `gui/tests/` から相対解決）で書ける

### 実装手順
1. ベースライン: `RUSTC_WRAPPER="" make ci` と `node --test gui/tests/*.test.mjs` を Green で記録
2. Rust: `SplitDecision` にメタデータ型と `meta()` を導入し、5 メソッドを委譲へ。`cargo test -p pdfukei --test guards decision_display_parity` 等で無変更 Green を確認
3. JS: `gui/dist/page_actions.js` を作成し、各モジュールのローカル定義を置換。既存 export を残す。`split_controls.js` の `overrideChoices` の順序（auto → cut1 → keep → cut2 → drop）と `labelsFor` の default（lr split の RTL/LTR 分岐）を崩さない
4. parity テスト追加（Red→Green）と負の検証
5. `node --check gui/dist/*.js`、`node --test gui/tests/*.test.mjs`、`RUSTC_WRAPPER="" make ci`、`make e2e-app` を実行

### 落とし穴
- `VERDICT_STATUS` は `keep` をキーに持たず `verdictDisplayModel` の fallback（`page_controls.js:76-79`）で「単ページ維持」を返す。表へ `keep` を追加する場合も返り値を変えず、既存の Map 取得挙動（`VERDICT_STATUS.get("keep")` が undefined であることを前提にしたコード・テストがないか grep 確認）に注意する
- `actionShortLabel` は未知アクションと `undefined` で「単ページ」を返す（`queue.js:97-98`）。表引きに置換しても default fallback を維持し、`Object.prototype` 由来のキーに引っかからないよう `Object.hasOwn` 等を使う
- `split_controls.js` の `labelsFor` は default 分岐が左右分割（`split` と `keep` 等）を兼ね、`split_tb` は別分岐。表化で `split_tb` の縦順序（`ttb`/`btt`）と RTL 時の出力番号入替を変えない
- `gui/tests/after_spread_preview.test.mjs:45-53` は `page_controls.js` ソース文字列に `afterPreviewSlots` が含まれることを検査する。import 行を残せば満たせるが、シンボルを別モジュールの再 export に移しても文字列自体は残す
- `gui/tests/app_module_boundaries.test.mjs:14-23` の `moduleNames` は 5 ファイル固定。`page_actions.js` を追加する場合は相対 `.js` import と export 要件を満たすこと（一覧への追加は任意）
- Rust の `log_detail` / `reason_text` は `format!` を含むため、静的 `&str` だけの表にすると数値引数の組み立てが漏れる。メタデータ型にフォーマッタ（関数ポインタまたは enum 経由の書式）を持たせるか、leaf ごとの値表＋整形を一元化し、既存の書式（小数桁 `.2` / `.1`、σ 表記、全角括弧）を 1 文字も変えない
- `tests/e2e/e2e_cli.rs` の golden JSON はリテラル文字列で `reason_text` を pin しているため、表化後に差分が出れば即座に検出される。golden を更新して通すのではなく実装側を直す
- 本 PBI は PBI 09（`DecisionCounts` 共有化）と `decision.rs` を共有するが、実行順 1 の本 PBI が先。`DecisionCounts` の追加は行わない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] 既存テストの削除・緩和がないことを確認（実施前後のテスト件数を記録）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist を変更するため）
- [x] ドキュメント更新済み（ユーザー向け変更なしのため README.md・CHANGELOG.md は確認の上で判断を記録）
- [ ] コードレビュー完了（PR で実施）
- [x] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
