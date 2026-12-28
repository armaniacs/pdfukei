# PBI: ログ cap の実経路検証と GUI ログテストの衛生

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
テスト保守担当として、GUI ログ DOM の cap（`LOG_DOM_MAX_LINES`）が本番の append 経路で実際に呼ばれていることをガードテストで検証したい、なぜなら現在のテストは trim ループをテスト内で再実装した鏡コードとテキスト一致のみで、`appendLog` から `trimLogOverflow()` 呼び出しを削除しても全テストが緑のままとなり、PBI 16 が直した DOM 無上限増加の回帰を検出できないから

## 背景（レビュー確定事項）
行番号は HEAD `ed64379` 時点で検証済み。主張の検証では論理再現を行った。

- `gui/tests/log-cap.test.mjs:114-130` — 「simulated appendLog」テストは trim ループをテスト内で再実装した鏡コード（コメント自身が "Mirrors the app.js append path"）。実経路の `trimLogOverflow()` 呼び出し（`gui/dist/app.js:628` appendLog 内・`:651` appendLogEntries 内）を検証する assert が一つもない。`:197-209` は import 文（`app.js:43-44` に `LOG_DOM_MAX_LINES`/`collectLogOverflow`）・`function appendLogEntries` 宣言・fragment・scrollTop のグローバル出現数（ちょうど 2・`app.js:629/652` が現状の 2 箇所）のテキスト一致のみ。
  - 主張（検証で論理再現済み）: appendLog から `trimLogOverflow()` 呼び出しを削除しても、import assert は `trimLogOverflow` 本体（`app.js:633-637`）が `collectLogOverflow` を参照し続けるため生き残り、`appendLogEntries` 側の呼び出し（`:651`）も残るため scrollTop カウントも 2 のまま。全テスト緑のまま、PBI 16 が直した DOM 無上限増加が再発しても検出不能。
- `gui/tests/batch_controller.test.mjs:255-267` — 「preserves result ordering...」テスト（題目 `:206`）は `appendLogEntries` を注入しないため本番では通らない legacy per-line フォールバック経路（`gui/dist/batch_controller.js:231-240`）のテストだが、題目・コメント未更新で本番経路の回帰テストに見える。検証済み: 本番 `gui/dist/app.js:382-386` は `appendLogEntries` を注入する（`:386`）。
- `gui/tests/log-cap.test.mjs:132-158` — 題目は「結果ログがバルク callback を 1 回通る」ルーティング契約なのに、`:150-158` の deepEqual が `[完了] a.pdf: 2p -> 3p (1見開き分割) -> /tmp/out/a_single.pdf` の表示文言を完全固定（生成元 `gui/dist/batch_controller.js:267`）。fixture（`:33-58`）は `gui/tests/batch_controller.test.mjs:228-253` のほぼ複製。

## ビジネス価値
- ログ cap の回帰（DOM 無上限増加 = 長時間バッチでの GUI 性能劣化）がテストで実際に検出されるようになる
- 「本番経路のテスト」と「legacy フォールバック経路のテスト」が題目で区別され、PBI 31（fallback 撤去）時の影響範囲が明確になる
- 表示文言の pin をルーティング契約のテストから分離し、文言変更時の修正箇所を 1 箇所に寄せる

## 優先度
- 順位: 7 / 13（ラウンド台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)、実施順は採番順）
- RICE スコア（ドラフト・要チームでの見積もり）: **1.80**（Reach=4 / Impact=1 / Confidence=0.90 / Effort=2.0 SP）
- 依存関係: **PBI 31（refactor gui）より先に実施必須**。31 が `gui/tests/log-cap.test.mjs` の import 経路を変更するため、台帳の直列化指定（`gui/tests/log-cap.test.mjs` は 28 → 31 の順）に従う。また PBI 27 も `gui/tests/batch_controller.test.mjs` を編集するため 27 とは並列にしない

## BDD受け入れシナリオ

```gherkin
Scenario: appendLog から trim 呼び出しを削除すると cap ガードが落ちる
  Given gui/dist/app.js の appendLog 関数本体から trimLogOverflow() 呼び出しを削除する
  When log cap 関連テストを実行する
  Then 実経路検証の assert が失敗し、DOM 無上限増加の回帰を検出する

Scenario: appendLogEntries から trim 呼び出しを削除しても同様に落ちる
  Given gui/dist/app.js の appendLogEntries 関数本体から trimLogOverflow() 呼び出しを削除する
  When log cap 関連テストを実行する
  Then bulk 経路の trim 実行を検証する assert が失敗する

Scenario: 無関係な関数への scrollTop 追加でガードが誤爆しない
  Given app.js の appendLog/appendLogEntries 以外の関数に scrollTop 更新を追加する
  When log cap 関連テストを実行する
  Then カウントが関数境界で行われるためガードは緑のままである

Scenario: legacy フォールバック経路のテストはその旨を題目で示す
  Given appendLogEntries を注入しない batch controller テストがある
  When テストを実行する
  Then 題目・コメントが legacy per-line フォールバック経路（本番非経路）の検証であることを明示する
```

## 受け入れ基準
- [x] `gui/tests/log-cap.test.mjs` に、appendLog 関数本体スコープ内の `trimLogOverflow()` 呼び出しを検出する構造的パース assert を追加する（app.js は DOM 依存で Node では import 不可のため、ソーステキストを関数境界で切り出して判定する。グローバル出現数ではなく関数本体で判定）。負の検証: appendLog から `trimLogOverflow()` 呼び出しを一時削除するとガードが落ちることを実証・記録する
- [x] appendLogEntries 関数本体スコープ内にも同様の `trimLogOverflow()` 呼び出し assert を設け、どちらか片方の削除でも落ちることを負の検証で実証・記録する
- [x] scrollTop 更新の pin を関数境界へ移す（appendLog 本体内にちょうど 1 箇所・appendLogEntries 本体内にちょうど 1 箇所）。無関係な関数への scrollTop 追加で誤爆しないことを負の検証（一時追加で緑であること）で実証・記録する
- [x] `gui/tests/batch_controller.test.mjs:206`（`:255-267` のコントローラ構築）のテスト題目・コメントを、appendLogEntries 未注入 = legacy per-line フォールバック経路（`gui/dist/batch_controller.js:231-240`、本番 `gui/dist/app.js:382-386` は bulk を注入）の検証である旨を明示する形へ更新する（テスト内容・期待値は変更しない）
- [x] `gui/tests/log-cap.test.mjs:132-158` の題目と assert の整合を修正する: 表示文言（`gui/dist/batch_controller.js:267` が生成）の完全固定 pin は batch_controller.test.mjs 側へ移すか、題目を検証内容（ルーティング契約）に合わせる。文言 assert は識別に必要な最小限（例: 先頭一致）へ緩め、fixture（`:33-58`）と `batch_controller.test.mjs:228-253` の重複は共有化または最小フィールド化で slim 化する
- [x] 変更は `gui/tests/**` に限定する（`gui/dist/**` は不変更。負の検証の一時変更は必ず revert）。`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` は変更対象外。`RUSTC_WRAPPER="" make ci` 全体の一環として既存どおり全緑であることのみ確認する

### 統合テスト
- `make ci` 内の `node --test gui/tests/*.test.mjs` で log-cap・batch_controller の全テストが通ることを確認する（既存テストの検証内容は削らず、実経路検証 assert を追加する形）

### 単体テスト
- `gui/tests/log-cap.test.mjs`: 関数境界パースの正確性（appendLog/appendLogEntries の本体切り出しが意図どおり効くこと・切り出し失敗時は落ちること）、本体内 trim 呼び出し・scrollTop の pin
- `gui/tests/batch_controller.test.mjs`: 題目・コメント更新（テスト内容自体は据え置き）、fixture の slim 化後も bulk ルーティング検証に必要なフィールド（`logs`・`pageActions` 有無・ok/failed 構成）を維持

## 実装アプローチ
- **Outside-In**: まず負の検証で「appendLog から trim 呼び出しを削除しても全緑」という穴を HEAD で再現して記録（赤の証拠）→ 実経路検証 assert 追加で落ちるようにする（緑）→ 題目・fixture の衛生（リファクタ）
- **Red-Green-Refactor**: 検証 assert ごとに「壊したら落ちる」ことを先に確認する
- 縦スライス順:
  1. ベースライン: `node --test gui/tests/*.test.mjs` 全緑を確認。appendLog の `trimLogOverflow()` 呼び出しを一時削除し、現行テストが素通しすることを記録して revert
  2. 関数境界パースヘルパ（appendLog/appendLogEntries 本体切り出し）を log-cap.test.mjs に追加し、本体内 trim 呼び出し assert を設ける。手順 1 の一時変更で今度は落ちることを確認して revert
  3. scrollTop pin を関数境界へ移す（グローバルカウント assert を置換）
  4. `batch_controller.test.mjs:206` の題目・コメントを fallback 経路明示へ更新
  5. `log-cap.test.mjs:132-158` の文言 pin 整理と fixture slim 化
  6. 全負の検証を再実行して一時変更を revert し、`RUSTC_WRAPPER="" make ci`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 31 の**前**に実施（台帳の直列化指定）。PBI 27 も `gui/tests/batch_controller.test.mjs` を編集するため並列にしない
- テスタビリティ: `gui/dist/app.js` は DOM 参照（`document`/`el`）を含み Node では import 不可。トップレベル関数の閉じ括弧（`\n}`、インデント 0）で本体を切り出せる。切り出し失敗は assert.ok で落とし「検知側に倒す」こと
- 非機能要件: 実行時コード（`src/**`・`gui/dist/**`・`gui/src-tauri/**`）は不変更。テストはソーステキストのパース中心で実行時間への影響は軽微

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "trimLogOverflow|collectLogOverflow|LOG_DOM_MAX_LINES" gui/dist/app.js
rg -n "scrollTop = el\.logContainer\.scrollHeight" gui/dist/app.js
rg -n "createBatchController|appendLogEntries" gui/dist/app.js
rg -n "simulated appendLog|Mirrors the app.js append path" gui/tests/log-cap.test.mjs
rg -n "appendLogEntries" gui/tests/batch_controller.test.mjs
```
確認結果:
- `trimLogOverflow()` の呼び出しは `app.js:628`（appendLog）と `:651`（appendLogEntries）の 2 箇所、定義は `:633-637`（`collectLogOverflow` は `:43-44` で import）
- scrollTop 更新は `app.js:629/652` の 2 箇所
- 本番 `app.js:382-386` は `createBatchController` へ `appendLogEntries` を注入（`:386`）→ `batch_controller.test.mjs:255-267` は未注入の fallback 経路テスト
- `log-cap.test.mjs:114-130` が鏡コードテスト、`:132-158` が bulk ルーティングテスト（`:152` に文言完全固定 pin）
- `node --test gui/tests/*.test.mjs` は現状全緑

### 実装手順
1. ベースライン全緑を確認し、appendLog からの trim 呼び出し一時削除で現行テストが素通しすること（= 穴）を記録して revert
2. 関数境界パースヘルパを追加し、appendLog/appendLogEntries 各本体内の `trimLogOverflow()` 呼び出しを assert する（存在しなければ落とす）
3. scrollTop の pin を関数境界へ移す（各本体内にちょうど 1 箇所）
4. `batch_controller.test.mjs:206` の題目・コメントを legacy フォールバック経路明示へ更新（期待値は不変更）
5. `log-cap.test.mjs:132-158` の文言 pin を最小化または移設し、fixture を slim 化（`batch_controller.test.mjs:228-253` との重複解消）
6. 全負の検証（trim 呼び出し削除で落ちる・無関係 scrollTop 追加で落ちない）を実施後、一時変更を revert（`git diff` で確認）。`RUSTC_WRAPPER="" make ci`

### 落とし穴
- `trimLogOverflow` の**定義**（`app.js:633-637`）は import assert を生かし続ける。検証対象は「定義がある」ではなく「appendLog/appendLogEntries 本体内の**呼び出し**がある」
- `batch_controller.test.mjs` の fallback 経路は PBI 31（fallback 撤去）で消える前提。本 PBI では題目・コメントの明示までとし、テストの撤去・統合は 31 側で行う
- fixture の slim 化で bulk ルーティング検証に必要なフィールド（`logs`・`pageActions` 有無・ok/failed 構成）を削りすぎない
- PBI 27 が同じ `gui/tests/batch_controller.test.mjs` を編集する。競合回避のため 27 と並列にしない
- 負の検証は一時的な手元変更で行い、実証後に必ず revert する（`git diff -- gui/dist/` で dist に差分が残っていないことまで確認）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす（負の検証の実証記録を含む。記録は PR 本文「検証証跡」参照）
- [x] `RUSTC_WRAPPER="" make ci` が全緑（2026-12-29 実行: check 全ステージ通過、Rust 943 passed / 0 skipped、node --test 306 pass / 0 fail）
- [ ] コードレビュー完了
- [ ] ユーザー向け変更の有無を判定し README.md・CHANGELOG.md を更新済み（テストのみの変更でユーザー向け動作変更がない場合はその判断を本 PBI へ記録）。完了後 `pbi/archive/` へアーカイブし、台帳のステータス表を更新する
  - ユーザー向け変更の判定（2026-12-29 実装時）: 本 PBI の変更は `gui/tests/log-cap.test.mjs` と `gui/tests/batch_controller.test.mjs` のテストコードのみで、`gui/dist/**`・`src/**`・`gui/src-tauri/**` などの実行時コードは不変更。ユーザー向け動作変更がないため README.md・CHANGELOG.md の更新は不要と判断した。`pbi/archive/` へのアーカイブと台帳ステータス表の更新は PR マージ後にコーディネータが実施する（本 PR では行わない）
