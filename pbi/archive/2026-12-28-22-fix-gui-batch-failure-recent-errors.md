# PBI: バッチ失敗ログを recentErrors へ記録する（一括投入経路の回帰是正）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
レポートを作成するユーザーとして、バッチで全ファイルが失敗した直後にレポートダイアログへ直近のエラーが自動で添付される状態を保ちたい、なぜなら失敗原因の診断情報が消えると報告のためにエラー文を手動で再収集することになるから

## 背景（レビュー確定事項）
検証時点: HEAD `ed64379`（レビュー時に報告された行番号のうち失敗行 push の範囲を実測値へ訂正）。

- `gui/dist/batch_controller.js:272-275` — バッチ失敗行 `[失敗] ${fileRes.fileName}: ${fileRes.error}`（kind `"error"`）を entries に push し、`:278` の `appendBatchLogEntries`（`:231-240`）へ流す。注入済みの bulk コールバック（`gui/dist/app.js:386` で注入、定義 `app.js:641-653`・fragment 一括投入）は DOM への投入のみを行い、`state.recentErrors` は経由しない。
- `state.recentErrors` への push（20 件キャップ、`gui/dist/app.js:619-622`・state 定義 `app.js:91`）は `app.js:617-630` の `appendLog` にのみ存在する。bulk 経路はこの関数を通らない。
- 旧実装（origin/main の `gui/dist/batch_controller.js:172`）は失敗行を `appendLog` で直接描画しており recentErrors に記録されていた。現 HEAD では全失敗バッチ直後に `gui/dist/report_dialog.js:101` の `errors: state.recentErrors.slice(-5)` が空になり、レポートダイアログの診断情報が消える。
- `CHANGELOG.md:12`（Unreleased / Fixed）の「ログの文言・見た目・`recentErrors` の挙動は不変」という記述に反する回帰。
- 既存テスト（`gui/tests/log-cap.test.mjs` の bulk 経路テスト `:132-166`・フォールバック経路テスト `:168-191`、`gui/tests/batch_controller.test.mjs`）は recentErrors を模擬しておらず、この回帰は検出不能。

## ビジネス価値
- 全失敗バッチ直後のレポートダイアログに直近のエラー（最大 5 件）が再び自動添付され、障害報告の診断情報が復活する（測定方法: 全失敗バッチを模擬したテストで `state.recentErrors` に失敗行が記録されることを検証）
- ログの文言・見た目・DOM 構造・投入回数を変えず、`CHANGELOG.md` の「`recentErrors` の挙動は不変」の記述を実際の挙動と再び一致させる

## BDD受け入れシナリオ

```gherkin
Scenario: バッチ失敗行が一括投入経路でも最近のエラーに記録される
  Given 注入済みの bulk コールバック appendLogEntries でバッチコントローラを構築する
  When 成功 1 件と失敗 1 件を含むバッチ結果を runBatchSplit で受け取る
  Then 失敗行のテキストが state.recentErrors の末尾に文字列として追加される
  And ログ DOM への投入は文言・kind・行順を変えず 1 回の bulk 呼び出しで行われる

Scenario: recentErrors は 20 件を超えて増えない
  Given state.recentErrors にすでに 20 件のエラーが記録されている
  When bulk 経路でさらに失敗行を受け取る
  Then state.recentErrors は直近 20 件のみを保持し最古のエラーから順に削除される

Scenario: per-line フォールバック経路でも二重記録されない
  Given bulk コールバックを注入しないバッチコントローラを構築する
  When 失敗 1 件を含むバッチ結果を runBatchSplit で受け取る
  Then 失敗行は state.recentErrors に 1 回だけ記録される
  And 失敗行のログ DOM への描画結果は従来と同一である
```

## 受け入れ基準
- [x] `appendLogEntries`（bulk コールバック）経路でも `kind === "error"` の entry が `state.recentErrors` へ `String(text)` で記録される（`appendLog` 経路と同一の記録規約）
- [x] `state.recentErrors` の 20 件キャップの算術（`app.js:619-622` の `> 20` / `splice(0, length - 20)`）は変更せず、記録処理を共通化する場合はキャップロジックを 1 箇所に集約する（重複実装を作らない）
- [x] legacy per-line フォールバック経路（`appendLogEntries` 未注入）でも失敗行が `recentErrors` に 2 回記録されない
- [x] 失敗行の文言・kind・DOM クラス（`log-line log-error`）・行順・bulk 投入 1 回・scrollTop 更新回数は不変である
- [x] `gui/dist/report_dialog.js` は変更せず、全ファイル失敗のバッチ直後にレポートダイアログの診断情報へ直近 5 件のエラーが反映される
- [x] `gui/tests/`（node --test・fake DOM/state）に、bulk 経路で `recentErrors` が更新されることを検証するテストを追加する（既存テストの検証内容は緩和しない）
- [x] `RUSTC_WRAPPER="" make ci` が全緑であり、`make e2e-app` も成功する
- [x] `CHANGELOG.md` の `[Unreleased]` に本回帰の修正を記載する（「`recentErrors` の挙動は不変」の記述が実際の挙動と再び一致する）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で GUI バックエンドを含む `.app` 起動までを確認する（gui/dist を変更するため必須）。CLI E2E（`tests/e2e/e2e_cli.rs`）は変更対象外で、`RUSTC_WRAPPER="" make ci` の一環として既存どおり全緑を確認する

### 統合テスト
- `node --test gui/tests/batch_controller.test.mjs`（`gui/tests/log-cap.test.mjs` は PBI 28 が変更予定のため新規テストは避け、既存分のみ実行してリグレッション確認）— fake state（`recentErrors: []` を持つ）+ 注入済み bulk コールバックで `runBatchSplit` を実行し、entries の DOM 投入と `recentErrors` 更新の両面を検証する。追加テストは RED（現行実装では recentErrors が空のまま）→ GREEN（実装後）を明示的に確認する

### 単体テスト
- 記録処理を共通ヘルパへ抽出した場合は、そのヘルパ単体の境界テスト（20 件キャップ・最古削除・`String` 化・kind `"error"` 以外は記録しない）を node --test で追加する

## 実装アプローチ
- **Outside-In**: ユーザーが直面する振る舞い（全失敗バッチ直後のレポート診断情報が空にならない）を、その背後の契約（`recentErrors` 記録）として実経路（`runBatchSplit` → `appendBatchLogEntries` → 注入済み `appendLogEntries`）で駆動するテストから書く。モック経路ではなく注入済みコールバックを実際に通す
- **Red-Green-Refactor**:
  1. ベースライン: `node --test gui/tests/` と `RUSTC_WRAPPER="" make ci` が全緑であることを記録
  2. RED: fake state + bulk 注入で失敗 1 件のバッチを実行し `state.recentErrors` を assert するテストを追加して失敗を確認
  3. GREEN: 実装位置を選んで記録を追加する（案 A: `app.js` の `appendLogEntries` 内で `kind === "error"` を記録 / 案 B: `recordRecentError` 相当の小ヘルパを抽出し `appendLog` と `appendLogEntries` の双方から利用）。案 B はキャップロジックの重複を自然に防げる
  4. REFACTOR: 記録処理の共通化とテスト名の整理
  5. `RUSTC_WRAPPER="" make ci` + `make e2e-app`
  6. `CHANGELOG.md` 更新後、対象ファイルを個別 add して `fix(gui): バッチ失敗行をrecentErrorsへ記録する` 形式でコミット（Conventional Commits・日本語・本文には「なぜ」を書く。push・マージは実行者の運用に従う）

## 見積もり
1 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（台帳の並列候補）。ただし PBI 31 も `gui/dist/batch_controller.js` を触るため台帳どおり直列化する。新規テストは `gui/tests/batch_controller.test.mjs` に追加し、PBI 28 が書き換える `gui/tests/log-cap.test.mjs` との競合を避ける
- テスタビリティ: `gui/dist/batch_controller.js` は DOM-free・注入式のまま維持する。`recentErrors` は app.js の state に属するため、記録位置は app.js 側（注入先コールバック）か呼び出し側（新規コールバック注入）のどちらでもよく、実装者が選べるようにする。いずれも fake DOM/state で node --test から検証可能にする
- 非機能要件: GUI はゼロビルド vanilla JS（ES モジュール）で新規依存・ビルドステップ禁止。IPC 上の stage 文字列値・正常系の CLI/JSON 契約・エラー文言は不変。ログ DOM への bulk 投入 1 回・再レイアウト集約の性能特性も不変

## 実装者向け注記

### 現状コードの確認（フェーズ0 2026-12-28・HEAD `ed64379` で実施済み）
実行した確認:
```bash
rg -n "recentErrors" gui/dist gui/tests CHANGELOG.md
rg -n "appendBatchLogEntries|appendLogEntries" gui/dist/batch_controller.js gui/dist/app.js
rg -n "kind: \"error\"" gui/dist/batch_controller.js
git show origin/main:gui/dist/batch_controller.js | grep -n "失敗"
```
確認結果:
- 失敗行は `gui/dist/batch_controller.js:272-275` で entries に push（kind `"error"`）され、`:278` の `appendBatchLogEntries`（`:231-240`）から注入済み bulk コールバック（`gui/dist/app.js:386` 注入・`:641-653` 定義）へ流れる。`state.recentErrors` への push は `app.js:617-630` の `appendLog` のみ（state 定義 `app.js:91`・20 件キャップ `:619-622`）
- `gui/dist/report_dialog.js:101` が `state.recentErrors.slice(-5)` を診断情報へ渡す。全失敗バッチ直後は空になる
- `CHANGELOG.md:12`（Unreleased / Fixed）に「`recentErrors` の挙動は不変」の記述がある
- origin/main の batch_controller.js は失敗行を `appendLog` で直接描画（同ファイル 172 行目）しており recentErrors に記録されていた（回帰確定）
- 既存テスト（`gui/tests/log-cap.test.mjs`・`gui/tests/batch_controller.test.mjs`）は recentErrors を模擬しておらず検出不能

### 実装手順
1. ベースライン全緑を確認し、テスト一覧を記録する
2. `gui/tests/batch_controller.test.mjs` に RED テストを追加する: fake state（`recentErrors: []`）+ 注入済み `appendLogEntries` で失敗 1 件を含む `runBatchSplit` を実行し、`state.recentErrors` の末尾に `[失敗] ...` 行が追加されることを assert（現行実装では失敗することを確認）
3. 実装位置（案 A: app.js `appendLogEntries` 内 / 案 B: 共通ヘルパ抽出）を決めて記録を追加し、テストを GREEN にする
4. 20 件キャップの境界テストと、per-line フォールバック経路の二重記録なしテストを追加する
5. `RUSTC_WRAPPER="" make ci` と `make e2e-app` を実行する
6. `CHANGELOG.md` の `[Unreleased]` に修正を記載し、対象ファイルを個別 add して Conventional Commits（日本語・本文に「なぜ」）でコミットする

### 落とし穴
- 二重記録: per-line フォールバック経路は既存の `appendLog` が記録済み。batch_controller 側と app.js 側の双方に記録を入れると同一行が 2 回記録される。記録は 1 経路に絞る（bulk 側だけ足すのが最小差分）
- `recentErrors` は文字列配列（`String(text)`）。entry オブジェクトを push しない
- 既存のキャップ算術（`> 20` / `splice(0, length - 20)`、`app.js:619-622`）を「きれいに」書き直さない。挙動不変が契約
- `report_dialog.js`・`state.recentErrors` の初期値（`app.js:91`）には触れない
- bulk 投入 1 回・scrollTop 更新 1 回の pin（`gui/tests/log-cap.test.mjs:204-209` 付近・PBI 28 適用後は行番号が変わる）を壊さない
- catch 経由の `実行エラー: ...`（`batch_controller.js:283`）は `appendLog` を流れるため本 PBI では変更不要。batch 結果行の迂回のみを是正する
- `document.createDocumentFragment` 等の DOM API が Node に無いこと。fake DOM または記録処理の分離で node --test から検証できる設計にする

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑（かつ `make e2e-app` 成功）
- [x] ドキュメント更新済み（`CHANGELOG.md` を含む。README は CLI 変更がないため更新不要であることを確認済みのこと）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳のステータスを更新する
