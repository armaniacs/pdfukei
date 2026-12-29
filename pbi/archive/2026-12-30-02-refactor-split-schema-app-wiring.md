# PBI: split オプション schema の app.js 結線替えと source guard 追加（PBI 2026-12-29-11 後続）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の保守担当として、split オプションを追加・DOM ID を変更したときに schema の 1 表が唯一の変更点であってほしい、なぜなら 現在 `SPLIT_OPTION_FIELDS` と生成関数（`applySplitOptionsToDom` / `readSplitOptionsFromDom`）は存在するのに実ランタイムの app.js は手書きの DOM 結線のまま残っており、schema を変更しても app.js の drift を CI が検知できず、オプション追加の DOM 結線コストも減っていないから。

## 優先度
- 台帳: PBI 02（RICE 1.07: R2 I2 C0.8 E3 / 出所: PR #193 レビュー Suggestion 1）
- 依存関係: なし（前ラウンド PBI 2026-12-29-11 の後続・当該 PBI は完了済みアーカイブ）。前ラウンド台帳の積み残し「split 系 DOM 反映/読み取りの app.js 結線替え」を消化する
- 分類: refactor + test（byte-identical: DOM ID/class・イベント種別・設定 JSON キー・IPC 名・保存値・sanitize 結果は不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/dist/settings.js:109-153` に `SPLIT_OPTION_FIELDS`、`:352-415` に生成関数 `applySplitOptionsToDom` / `readSplitOptionsFromDom` が存在し、JS テスト（`gui/tests/settings.test.mjs` 等）で検証済み
- しかし実ランタイムの `gui/dist/app.js:189-196,659-663,711-714,1003,1033` は split 系 DOM（`el.optRatio` 等）を hand-written でバインド・反映・読み取り・change 処理しており、生成関数は app.js から呼ばれていない（grep で app.js に参照 0）
- 前ラウンド（2026-12-29）は「split の change ハンドラが per-element 意味論（`commitSplitOptionChange` のフラグ違い・投機プレビュー即時適用）で一括読み取り経路が存在しない」として結線替えを見送り、台帳の積み残し + PBI 11 の実装記録に後続タスクとして記録した
- 現在の guard 範囲: `gui/tests/option_boundary.test.mjs` は HTML slider の min/max と README の CLI flag を `SPLIT_OPTION_FIELDS` と突き合わせるが、app.js の split DOM ID・イベント結線は未 pin。schema の `domId` を変えても app.js が古い ID を参照したままなら、`node --test` も `make ci` も緑のまま
- 前ラウンド PBI 2026-12-29-11 の受け入れ基準「DOM 反映/読み取りを 1 表から生成する」は settings.js レベルで満たしたが、ランタイム経路まで含むと未達（レビュー Suggestion 1 の指摘）

## ビジネス価値
- split オプションの DOM 結線・参照が `SPLIT_OPTION_FIELDS` から駆動され、オプション追加・domId 変更時に app.js の更新漏れを CI が fail-closed で検知する（測定方法: schema にダミー domId を追加した guard テストの負の検証）
- GUI の split オプション操作（DOM 反映・読み取り・change 再計算・保存）が現行と完全に等価である（測定方法: pin 先行の行動テスト＋既存 `make ci` / `make e2e-app` 全緑）

## BDD受け入れシナリオ

```gherkin
Scenario: app.js の split DOM 結線が schema と一致する
  Given SPLIT_OPTION_FIELDS と index.html がある
  When app.js の split DOM 結線を検査する
  Then schema の各 domId / radioName / outputId / rowId が app.js の結線に現れ、app.js に schema 外の split DOM ID 参照が残らない

Scenario: app.js の split 操作挙動が不変である
  Given 既存の split 設定（directionMode / ratio / overlap / noVisual / gutterThreshold / dropBlankPages / pruneDroppedPages / redactHidden / splitAxis / verticalOrder）がある
  When 各 control を変更して保存・再読込する
  Then DOM 反映・sanitize・投機プレビュー再スケジュール・保存値が現行と同一である

Scenario: schema だけ更新して app.js が追従しない場合に guard が落ちる
  Given 新規 domId を追加した拡張 SPLIT_OPTION_FIELDS がある
  When guard テストを実行する
  Then app.js に結線が無いことを理由に失敗する
```

## 受け入れ基準
- [x] 現行挙動の pin を先行追加する（app.js から split 結線関数を抽出して mock DOM で駆動する行動 pin または同等の source pin。リファクタ前に Green を確認） → 新規 `gui/tests/split_schema_binding.test.mjs` の行動 pin 4 件（wiring 集合・per-field commit 効果列・方向ラジオ列・reset click）をリファクタ前の手書き app.js に対して Green を確認してから置換
- [x] app.js の split DOM 反映／読み取り／change ハンドラが `SPLIT_OPTION_FIELDS` 駆動（生成関数 `applySplitOptionsToDom` / `readSplitOptionsFromDom` または schema ループ）へ結線される。per-element の `commitSplitOptionChange` フラグ意味論・投機プレビュー即時適用・`noVisual` 逆転チェックボックス・overlap パーセント表示・gutter 行 disabled を保持する → `SPLIT_OPTION_FIELDS` / `applySplitOptionsToDom` / `readSplitOptionsFromDom` を settings.js から import。`SPLIT_FIELD_COMMIT` 表（非ラジオ 9 フィールド→`commitSplitOptionChange` 引数）で旧ハンドラの per-element 意味論を保持（ratio/noVisual/gutterThreshold={syncLabels:true}、overlap/verticalOrder={syncLabels:true,reschedule:true,refreshOverlay:true}、dropBlankPages={}、pruneDroppedPages/redactHidden={reschedule:true}、splitAxis={syncLabels:true,cancelForPath:true}）。`registerSplitOptionEvents` は schema ループで `field.kind === "number" ? "input" : "change"` に登録、方向ラジオは `SPLIT_OPTION_FIELDS.find((field) => field.radioName)?.radioName` と `readSplitOptionsFromDom().directionMode` を使用。`el` から split 13 エントリを削除、`applyOptionsToDom` は `applySplitOptionsToDom` 経由、`syncOptionLabels` は `applySplitOptionsToDom(state.options)`＋badge 判定＋`updateDirectionStatus()`
- [x] source guard テストを追加する: app.js の split DOM ID・radio name の参照集合と `SPLIT_OPTION_FIELDS` の domId/outputId/rowId/radioName の 1:1 一致（fail-closed） → 置換後に guard/behavior 6 件を追加（無リテラル ID＋生成関数使用・SPLIT_FIELD_COMMIT keys ≡ 非ラジオ schema keys・全 schema id の index.html 存在・applyOptionsToDom の schema 経由 DOM 反映・syncOptionLabels のラベル/gutter/badge・schema 1 行追加の自動配線）
- [x] 負の検証: schema にダミー domId を追加（または app.js の 1 参照を削除）→ guard FAIL → 復元後 PASS（コミットには含めない） → `SPLIT_OPTION_FIELDS` にダミー boolean フィールド `pbi02Dummy` を一時追加 → `SPLIT_FIELD_COMMIT covers exactly...` と `every split schema id exists in index.html` の 2 テスト FAIL（pass 8/fail 2）→ 復元後 PASS
- [x] byte-identical: DOM ID/class・イベント種別・設定 JSON キー・IPC 名・保存値・sanitize 結果は不変 → 旧ハンドラの per-element 意味論・イベント種別・生成関数の DOM 反映をそのまま保持し、`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed・`make e2e-app` GUI E2E passed で回帰なし
- [x] 既存 JS テスト（settings / option_boundary / sidebar_ux / batch_cancel 等）の削減・緩和なし → JS `node --test gui/tests/*.test.mjs` 335→347 passed（split_schema_binding 10 件 + batch_cancel 2 件は PBI 06 分）。既存 pin は新契約へ更新（`simplification_contract.test.mjs` の split ハンドラテストは commitSplitOptionChange 呼び出し 10→2 = helper 定義 + schema loop の正規表現 assert へ、`prune.test.mjs` / `redact_hidden.test.mjs` の結線 assert は schema loop / SPLIT_FIELD_COMMIT 形式へ。アサーション意図は維持・強化）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist 変更のため） → ci: 1,011/1,011 passed（EXIT=0、fmt/clippy `-D warnings`/JS/shell/JSON 込み）・e2e-app: GUI E2E passed（EXIT=0）

## テスト戦略
- pin 先行: PBI 2026-12-29-13（`gui/tests/clean_binding.test.mjs` 8 件）の前例に倣い、app.js から split 結線コードを抽出して mock DOM で実行する行動テストを作る。リファクタ前の手書き実装に対して Green を確認してから置換する
- guard: app.js の split DOM ID 参照と `SPLIT_OPTION_FIELDS` の集合一致（`gui/tests/option_boundary.test.mjs` か新規テストファイル）
- 負の検証: 上記 2 系統で FAIL → 復元後 PASS
- 回帰 / e2e: 既存 JS テスト全件＋`make e2e-app`（GUI バンドル検証・実 DOM 動作）

## 見積もり
- 3 SP（根拠: app.js の split 結線 3 断面（反映・読み取り・change）の置換＋挙動 pin と source guard。per-element フラグの意味論保持に設計判断が残るため C0.8）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "SPLIT_OPTION_FIELDS\|applySplitOptionsToDom\|readSplitOptionsFromDom" gui/dist/settings.js gui/dist/app.js gui/tests/*.mjs
grep -n "optRatio\|optOverlap\|optGutter\|direction-mode\|val-ratio\|val-overlap\|val-gutter" gui/dist/app.js
grep -n "commitSplitOptionChange\|updateSplitOptionDisplays\|scheduleReinspect" gui/dist/app.js
```
既実装確認済み（2026-12-30 実測）: app.js は生成関数を参照しておらず、手書き結線が現存（未対処）。

### 実装手順
1. Outside-In: 現行 app.js の split 結線（DOM 反映・読み取り・change ハンドラ）を mock DOM で駆動する行動 pin を先に書き、現行実装で Green を確認する（対象は `SPLIT_OPTION_FIELDS` の 10 フィールドの反映・読み取り・change の再計算/投機プレビュー）
2. app.js の change ハンドラを読み、オプションごとの per-element フラグ対応表（どの変更が何を再スケジュールするか）を作る
3. 生成関数（`applySplitOptionsToDom` / `readSplitOptionsFromDom`）または schema ループへ結線を差し替える。一括読み取りで挙動が変わる箇所は per-change の意味論を保持する
4. 参照 0 を確認した `el.opt*` split 束縛を削除する（PBI 2026-12-29-13 の clean 前例どおり、他箇所からの参照を grep で確認してから）
5. source guard テストと負の検証を追加する
6. `node --test gui/tests/*.test.mjs` → `make ci` → `make e2e-app`

### 落とし穴
- split の change ハンドラは per-element 意味論で、オプションごとに `commitSplitOptionChange` のフラグ（再計算・投機プレビュー・再検査のどれを起こすか）が異なる。`readSplitOptionsFromDom()` 一括置換だけで済ませると挙動が変わる
- `applySplitOptionsToDom` は `querySelector` ベース（clean の `getElementById` ベースと異なる）で、`directionMode` は `radioName` 経由。`noVisual` は反転表示（`checkedUnlessTrue`）・`overlap` はパーセント表示（`outputPercent`）
- 生成関数の `readSplitOptionsFromDom` は `clean` を含まない（`sanitizeOptions` の `clean` は default）。clean を扱う既存経路と混ぜない
- `gui/tests/sidebar_ux.test.mjs` が app.js の結線を正規表現 pin している場合は新契約へ更新する（アサーション強度は維持・強化）
- `make e2e-app` はバンドル実機検証を含むため必須

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（schema と結線の一致）＝ `split_schema_binding.test.mjs` の guard/behavior 6 件。シナリオ 2（split 操作挙動が不変）＝ リファクタ前 Green の行動 pin 4 件＋置換後の guard/behavior 6 件。シナリオ 3（schema だけ更新して追従しないと落ちる）＝ ダミー `pbi02Dummy` 追加で 2 テスト FAIL を確認
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準の各 evidence 参照（コミット `d37a664`）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → JS 335→347 passed（+12: split_schema_binding 10 件、batch_cancel 2 件は PBI 06 分）。既存 pin 3 ファイルは新契約へ更新しアサーション意図を維持・強化、削除・緩和なし。最終 make ci 1,011/1,011 passed（PR #193 レビュー時 1,001 から +10）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑 → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録） → 判断: 分類 refactor+test・byte-identical（DOM ID/class・イベント種別・設定 JSON キー・IPC 名・保存値・sanitize 結果不変）でユーザー向け変更なし。README/CHANGELOG 更新不要
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット d37a664）
- `gui/dist/app.js`（+113 行）: `SPLIT_OPTION_FIELDS` / `applySplitOptionsToDom` / `readSplitOptionsFromDom` を settings.js から import。`el` から split 13 エントリ（optVisual/optDropBlank/optPruneDroppedPages/optRedactHidden/optRatio/optOverlap/optGutter/gutterRow/valRatio/valOverlap/valGutter/optSplitAxis/optVerticalOrder）を削除
- `SPLIT_FIELD_COMMIT` 表（非ラジオ 9 フィールド→`commitSplitOptionChange` 引数。旧ハンドラの per-element 意味論を保持）: ratio/noVisual/gutterThreshold={syncLabels:true}、overlap/verticalOrder={syncLabels:true,reschedule:true,refreshOverlay:true}、dropBlankPages={}、pruneDroppedPages/redactHidden={reschedule:true}、splitAxis={syncLabels:true,cancelForPath:true}
- `registerSplitOptionEvents`: 非ラジオは `for (const field of SPLIT_OPTION_FIELDS)` ループで `document.getElementById(field.domId)` し `field.kind === "number" ? "input" : "change"` に登録。change 時は `readSplitOptionsFromDom()` を読み対象 `field.key` のみ state へ反映し `commitSplitOptionChange(SPLIT_FIELD_COMMIT[field.key])`。方向ラジオは group の change ハンドラで `SPLIT_OPTION_FIELDS.find((field) => field.radioName)?.radioName` と `readSplitOptionsFromDom().directionMode` を使用（リテラル `"direction-mode"` を app.js から除去）
- `applyOptionsToDom()` は `applySplitOptionsToDom(state.options); applyCleanOptionsToDom(); syncOptionLabels();`、`syncOptionLabels()` は `applySplitOptionsToDom(state.options)` でラベル・gutter disabled → badge 判定 → `updateDirectionStatus()`

### テスト
- pin 先行: 新規 `gui/tests/split_schema_binding.test.mjs` の行動 pin 4 件（wiring 集合・per-field commit 効果列・方向ラジオ列・reset click）をリファクタ前の手書き app.js に対して Green を確認してから置換
- 置換後に guard/behavior 6 件を追加: 無リテラル ID＋生成関数使用・SPLIT_FIELD_COMMIT keys ≡ 非ラジオ schema keys・全 schema id の index.html 存在・applyOptionsToDom の schema 経由 DOM 反映・syncOptionLabels のラベル/gutter/badge・schema 1 行追加の自動配線
- 既存 pin 更新: `gui/tests/simplification_contract.test.mjs` の split ハンドラテスト（commitSplitOptionChange 呼び出し 10→2 = helper 定義 + schema loop へ置換し schema loop の正規表現 assert へ）、`gui/tests/prune.test.mjs` と `gui/tests/redact_hidden.test.mjs` の app.js 結線 assert を schema loop / SPLIT_FIELD_COMMIT 形式へ更新（アサーション意図は維持・強化）

### 負の検証
- `SPLIT_OPTION_FIELDS` にダミー boolean フィールド `pbi02Dummy` を一時追加 → `SPLIT_FIELD_COMMIT covers exactly...` と `every split schema id exists in index.html` の 2 テスト FAIL（pass 8/fail 2）→ 復元後 PASS

### 検証
- JS `node --test gui/tests/*.test.mjs`: 335→347 passed（split_schema_binding 10 件 + batch_cancel 2 件は PBI 06 分）
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0）・`make e2e-app`: GUI E2E passed（EXIT=0）
