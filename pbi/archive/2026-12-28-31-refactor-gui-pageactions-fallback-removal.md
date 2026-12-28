# PBI: GUI pageActions フォールバック撤去とログ cap ヘルパの配置整理

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
GUI 保守担当として、到達不能な `line.includes("SPLIT")` フォールバックの撤去と、batch 機能モジュールから export されているログ cap ヘルパの中立モジュールへの移動をしたい、なぜならデッドコードと doc 競合・CLI ログ文言への暗黙結合は将来の変更で誤動作や誤解を招き、モジュール分散は import 解決失敗がアプリ全体の起動不能に直結するから

## 背景（レビュー確定事項）
検証時点: HEAD `ed64379`。

- `gui/dist/batch_controller.js:211-216` — pageActions 構造化経路に対する旧 `line.includes("SPLIT")` フォールバックが残存。Rust 側は `page_actions: Vec<PageAction>` を `skip_serializing_if` なしで常に serialize（`gui/src-tauri/src/batch.rs:228`、失敗時も空配列 `batch.rs:246`）のため、同梱配信では到達不能なデッドコード。`gui/src-tauri/src/batch.rs:899-902` の doc「the GUI never re-parses display text」とも競合する。`gui/dist/batch_controller.js:182-189` の doc コメントも legacy fallback に言及しており更新対象。
- 色分けの substring 判定は CLI ログ文言 `action_label()`（`src/detector/decision.rs:127` の "SPLIT"・`:132` の "SPLITV"）への暗黙結合のままで、横断テストがない。フォールバック撤去でこの結合は解消され、残る結合面は `pageActions.action`（`action_code()` 由来の `"split"` / `"split_tb"`）と `logKindForPageAction`（`gui/dist/batch_controller.js:178-180`）のみになる。
- `gui/dist/batch_controller.js:151`（`LOG_DOM_MAX_LINES`）・`:160-169`（`collectLogOverflow`）— アプリ全体のログ DOM 上限に関わる定数と純粋関数が batch 機能モジュールから export され、モジュール内では未使用。使用は `gui/dist/app.js`（`:43-44` で import、`:632-637` の `trimLogOverflow`）のみ。DOM 操作と 2 ファイル分散による結合保証は `gui/tests/log-cap.test.mjs:197-200` の import ブロック regex ピンのみで、batch ロジックの改名による import 解決失敗＝アプリ全体起動不能となる。

## ビジネス価値
- 到達不能分岐の撤去で GUI ログ色分けの正解経路を 1 本化し、CLI ログ文言（`action_label()`）の変更が GUI 色分けを壊す潜在経路をなくす
- ログ cap の定数と純粋関数を中立モジュールへ移し node --test から直接検証可能にし、import 経路の単一化で起動不能リスクを減らす（測定方法: 既存 node --test 全件が新 import 経路で green・JS の挙動と見た目は不変）

## BDD受け入れシナリオ

```gherkin
Scenario: pageActions 構造化経路の色分けは不変
  Given Rust バックエンドが pageActions を必ず同梱するバッチ結果がある
  When appendFileLogEntries でログ entry を生成する
  Then 各行の kind は pageActions の action から logKindForPageAction 経由で決定され従来と一致する
  And 表示文言に "SPLIT" を含む行も pageActions の指定どおりに色分けされる

Scenario: pageActions を同梱しない結果は防御として全行 keep になる
  Given pageActions フィールドを持たない結果オブジェクトを渡す
  When appendFileLogEntries を呼び出す
  Then すべての行は kind "keep" として扱われ substring 判定による split 色分けは発生しない

Scenario: ログ cap ヘルパは中立モジュールから直接検証できる
  Given LOG_DOM_MAX_LINES と collectLogOverflow は batch 機能モジュールから分離された新モジュールに存在する
  When node --test から当該モジュールを直接 import する
  Then 純粋関数の境界テストが batch 機能モジュールに依存せず成功する
```

## 受け入れ基準
- [x] `appendFileLogEntries` から `line.includes("SPLIT")` フォールバック分岐（`gui/dist/batch_controller.js:211-216`）を削除する。pageActions 非在時は全行 `kind: "keep"` の防御動作として処理される
- [x] `gui/dist/batch_controller.js:182-189` の doc コメントを現実に合わせ更新し、`gui/src-tauri/src/batch.rs:899-902` の doc と矛盾がなくなる（Rust コード・serialize 挙動自体は変更しない）
  - 実装メモ: 撤去により batch.rs の doc「the GUI never re-parses display text」が現実と一致したため、Rust 側は無変更で矛盾解消（doc 同期のみ可の範囲で不要と判断）
- [x] 撤去後の残存結合面（`pageActions.action` ↔ `logKindForPageAction`）を guard テストで pin する。または `action_label()` 文言との暗黙結合が解消されたことを doc かテストコメントで明記する
  - 実装メモ: 両方実施。pin テスト `logKindForPageAction pins the remaining coupling surface` に加え、`includes("SPLIT")` の不在を pin するソースガード（`appendFileLogEntries has no substring fallback left`）と `action_label()` 非依存を明記したテストコメントを追加
- [x] `LOG_DOM_MAX_LINES` と `collectLogOverflow` を中立モジュール（例: `gui/dist/log_overflow.js`・新規可・DOM 不使用）へ移動し、`batch_controller.js` からは削除する。`gui/dist/app.js` とテストは新モジュールから import する
  - 実装メモ: 878 byte の移動ブロック（doc コメント込み）は移動前後で byte 等価を機械検証済み。`batch_controller.js` からの定義消失と `log_overflow.js` の DOM-free は pin テスト化
- [x] node --test から新モジュールを直接 import して純粋関数の境界テスト（cap 未満・超過・0・非数・null・array-like）が成立する（app.js 側の regex ピンに依存しない）
  - 実装メモ: 既存 5 境界テスト（cap 未満・超過・0/負数・NaN/null/undefined・array-like・cap 模擬連続 append）は内容無変更で `../dist/log_overflow.js` からの直接 import に移行
- [x] JS 側の挙動・見た目・DOM 構造・ログ文言は不変である（デッドコード撤去とモジュール移動のみ。`batch_controller.js` の DOM-free も維持）
- [x] `RUSTC_WRAPPER="" make ci` が全緑であり、`make e2e-app` も成功する
  - 証跡: make ci = fmt/clippy(-D warnings)/JS 検査（node --check + node --test 315 件）/Rust 955 テスト（cargo-nextest `955 passed, 0 skipped`）まで完走。make e2e-app = `GUI E2E passed: dist/pdfukei.app`。なお release ビルドの Tauri 生成コンテキストに `log_overflow.js` の埋め込みアセットパスがあることを strings で確認（初回 make ci はコールドビルド 10 分でタイムアウトのため再実行して完走）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で GUI バックエンドを含む `.app` 起動とバッチ画面の結合動作を確認する（gui/dist を変更するため必須）。CLI E2E（`tests/e2e/e2e_cli.rs`）は変更対象外で、`RUSTC_WRAPPER="" make ci` の一環として既存どおり全緑を確認する

### 統合テスト
- `node --test gui/tests/log-cap.test.mjs gui/tests/batch_controller.test.mjs` — 新モジュール直接 import の境界テスト、`appendFileLogEntries` の構造化経路テスト（PBI 28 で是正済みの形を維持）、app.js wiring ピン（`gui/tests/log-cap.test.mjs:193-213` 付近）の新 import 経路向け更新版。PBI 28 適用後の最新ファイルを読んでから手を入れる

### 単体テスト
- `collectLogOverflow` の純粋関数テストは内容を維持したまま新 import 経路へ移す（テストの削減・緩和をしない）
- `logKindForPageAction` の pin テスト（`"split"` / `"split_tb"` → `"split"`、それ以外 → `"keep"`）で残存結合面を固定する

## 実装アプローチ
- **Outside-In**: まず「pageActions は常に同梱される」というバックエンド契約（`gui/src-tauri/src/batch.rs:228` / `:246`）に GUI を寄せる形で色分け経路を固定し、フォールバック撤去 → doc 同期 → モジュール移動の順に進める
- **Red-Green-Refactor**:
  1. ベースライン: `node --test gui/tests/` と `RUSTC_WRAPPER="" make ci` が全緑であることを記録
  2. RED: 「pageActions なし → 全行 keep」の契約を pin するテストを追加し、現行実装では substring により split 色分けされることを確認
  3. GREEN: `gui/dist/batch_controller.js:211-216` を削除し、pageActions 非在時を全行 keep に統一。`:182-189` の doc コメントを更新
  4. REFACTOR: `gui/dist/log_overflow.js`（新規可）へ `LOG_DOM_MAX_LINES` と `collectLogOverflow` を純移動 → `app.js` とテストの import を切替 → regex ピンを新経路向けに更新
  5. `RUSTC_WRAPPER="" make ci` + `make e2e-app`
  6. 対象ファイルを個別 add して `refactor(gui): 到達不能なSPLITフォールバックを撤去しログcapヘルパを分離する` 形式でコミット（Conventional Commits・日本語・本文には「なぜ」を書く）

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: **PBI 28 の後に実施すること**。PBI 28 が `gui/tests/log-cap.test.mjs` を書き換えるため、本 PBI での import 経路変更とテスト改修はその後でないと衝突する。また台帳どおり `gui/dist/batch_controller.js` を PBI 22 と共有するため直列化する（実施順は台帳の採番順: 22 → … → 28 → 31）
- テスタビリティ: 新モジュールは DOM 不使用・Node から直接 import 可能に保つ。`gui/dist/app.js` は Node で import 不可のため、app.js 側の wiring はテキスト pin（既存 `gui/tests/log-cap.test.mjs:193-213` 方式の更新版）で担保する
- 非機能要件: GUI はゼロビルド vanilla JS（ES モジュール）で新規依存・ビルドステップ禁止。IPC 上の stage 文字列値・`pageActions` の serialize 挙動・正常系の CLI/JSON 契約・出力バイトは不変。Rust 側は doc コメントの文言同期のみ可。ユーザー向けの挙動変更がないため README・CHANGELOG の更新は不要と判断する（判断根拠を PR 説明に記載する）

## 実装者向け注記

### 現状コードの確認（フェーズ0 2026-12-28・HEAD `ed64379` で実施済み）
実行した確認:
```bash
rg -n "includes\(\"SPLIT\"\)" gui/dist gui/tests
rg -n "page_actions|skip_serializing_if" gui/src-tauri/src/batch.rs
rg -n "LOG_DOM_MAX_LINES|collectLogOverflow" gui/dist gui/tests
rg -n "action_label|action_code" src/detector/decision.rs
```
確認結果:
- `gui/dist/batch_controller.js:211-216` に `line.includes("SPLIT")` フォールバック。構造化経路は `:194-210`、doc コメントの legacy 言及は `:182-189`
- `gui/src-tauri/src/batch.rs:228` は `page_actions` を `skip_serializing_if` なしで常に serialize、失敗時も `:246` で空配列。doc の「the GUI never re-parses display text」は `:899-902`
- `LOG_DOM_MAX_LINES`（`gui/dist/batch_controller.js:151`）と `collectLogOverflow`（`:160-169`）はモジュール内未使用で、import は `gui/dist/app.js:43-44`（使用 `:632-637`）と `gui/tests/log-cap.test.mjs:8-11` の 2 箇所のみ。regex ピンは `gui/tests/log-cap.test.mjs:197-200`
- `src/detector/decision.rs:127` が "SPLIT"、`:132` が "SPLITV"。GUI 側の substring 判定はこの文言へ暗黙依存している

### 実装手順
1. PBI 28 がマージ済みであることを確認し、`gui/tests/log-cap.test.mjs` の最新版を読む。ベースライン全緑を確認する
2. 「pageActions なし → 全行 keep」を pin する RED テストを追加し、現行実装で失敗することを確認する
3. `gui/dist/batch_controller.js` のフォールバック分岐（`:211-216`）を削除し、非在時は全行 keep の防御動作へ統一。doc コメント（`:182-189`）を更新して GREEN にする
4. `gui/src-tauri/src/batch.rs:899-902` の doc と矛盾がないか確認し、必要なら文言のみ同期する
5. `gui/dist/log_overflow.js`（新規可）へ `LOG_DOM_MAX_LINES` と `collectLogOverflow` を純移動し、`app.js` と `gui/tests/log-cap.test.mjs` の import を切替える。regex ピンを新 import 経路向けに更新する
6. 残存結合面の pin 方針（guard テスト追加 or 結合解消の明記）を決めて実装する
7. `RUSTC_WRAPPER="" make ci` と `make e2e-app` を実行し、対象ファイルを個別 add して Conventional Commits（日本語・本文に「なぜ」）でコミットする

### 落とし穴
- 空配列は truthy: `pageActions: []` は構造化経路に入る（その場合も action 指定なしなので全行 keep）。削除するのは substring 判定の分岐のみで、pageActions 非在時の防御処理自体は残す設計にする
- `logKindForPageAction`（`:178-180`、`:206` で使用中・`gui/tests/batch_controller.test.mjs` が import）は削除対象ではない。誤って一緒に消さない
- `gui/tests/log-cap.test.mjs:197-200` の import ブロック regex ピンは新経路に合わせ必ず更新する（放置すると red）。PBI 28 適用後の行番号は変わる前提で読み直す
- `batch_controller.js` の DOM-free pin（`assert.doesNotMatch(batchJs, /\bdocument\b/)`）は維持。新モジュールにも `document` を書かない
- モジュール移動は純移動。定数値 2000・関数シグネチャ・防御動作（非数 → 0、null → 空配列など）を変えない
- Rust 側は doc コメントの文言修正のみ。`page_actions` の serialize 挙動や IPC 契約に触れない
- `gui/dist/app.js` は Node で import できないため、新モジュールの単体検証は必ず直接 import で行う（app.js 経由の regex ピンだけに頼らない）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
  - Scenario 1（構造化経路の色分けは不変）: 既存テスト `structured pageActions color result logs without re-parsing display text`・`batch controller colors result logs from structured pageActions end to end` が無変更で green
  - Scenario 2（pageActions 非在時は全行 keep）: 新規テスト `missing pageActions keeps every line (defensive, no substring re-parsing)`（RED 確認済み）
  - Scenario 3（ログ cap ヘルパの中立モジュール直接検証）: log-cap.test.mjs の境界テスト群を `../dist/log_overflow.js` 直接 import に移行し green
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑（かつ `make e2e-app` 成功）
- [x] ドキュメント更新済み（ユーザー向け変更の有無を確認し、README.md・CHANGELOG.md の要否判断とその根拠を明記）
  - 判断: README.md・CHANGELOG.md は更新不要。理由: ユーザー向けの挙動変更がなく、到達不能デッドコードの撤去と内部モジュール移動のみで、ログの見た目・文言・DOM 構造・CLI/JSON 契約・出力バイトはすべて不変
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳のステータスを更新する
