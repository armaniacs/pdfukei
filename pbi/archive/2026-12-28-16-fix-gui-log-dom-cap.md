# PBI: GUI ログ DOM に上限を設け、一括追加を最適化する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
大量のスキャン PDF を一括分割するユーザーとして、バッチ完了後に UI が固まらずすぐ次の操作に移りたい、なぜなら数百ファイル・数千ページ規模のバッチでもアプリを快適に使い続けたいから。

## ビジネス価値
- 1,000 ページ規模のスキャンを数十〜数百ファイルのバッチで分割した際、完了後のログ出力ループによる UI ブロック（フリーズのように見える時間）をなくし、完了直後から操作可能にする
- ログ DOM の子要素数を定数化した上限（直近 1,000〜2,000 行）に収め、長時間バッチでのメモリ増大を抑える
- バッチ完了後の一括追加で forced reflow（`scrollTop = scrollHeight` の強制更新）を 1 回に削減し、ログ 1 行あたりの再レイアウト費用が DOM 成長に比例して増える現状の劣化を止める

## 優先度
- 順位: 2 / 7（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **5.00**（Reach=5 / Impact=2 / Confidence=1.0 / Effort=2.0 SP）
- 依存関係: なし（Batch 1 並列）

## BDD受け入れシナリオ

```gherkin
Scenario: ログ行が上限を超えると最も古い行から削除される
  Given ログパネルの DOM 子要素数が上限未満である
  When 上限を超える件数のログ行が連続で追加される
  Then DOM 子要素数は上限を超えず直近のログ行のみが残る
  かつ 削除は最も古い行（firstChild）から順に行われる

Scenario: バッチ完了後のログ一括追加が 1 回の DOM 反映で済む
  Given 複数ファイルのバッチ分割が完了した直後である
  When 結果ログが完了処理ループでまとめて追加される
  Then 追加は DocumentFragment に集約して 1 回の append として DOM に反映される
  かつ スクロール位置の更新は最後に 1 回だけ実行される
  かつ ログの文言・クラス・行の順序は変更前と同一である

Scenario: エラー履歴の保持件数は従来どおりである
  Given state.recentErrors は既存の 20 件キャップで動作している
  When error 種別のログが 21 回以上追加される
  Then state.recentErrors は直近 20 件のみを保持し挙動は変わらない
```

## 受け入れ基準
- [x] `appendLog`（`gui/dist/app.js`）が DOM 子要素数を名前付き定数化した上限（直近 1,000〜2,000 行）に保ち、超過分を先頭（`firstChild`）から削除する
- [x] 上限値はマジックナンバーではなく定数として 1 箇所に定義されている
- [x] バッチ完了後のログ一括追加（`gui/dist/batch_controller.js` の `runBatchSplit`）は `DocumentFragment` にまとめて 1 回 append し、`scrollTop` 更新は最後に 1 回だけ行う
- [x] 通常の単発 `appendLog` の文言・クラス（`log-line log-*`）・行順は変更前と同一である
- [x] `state.recentErrors` の 20 件キャップの挙動は変更されない
- [x] Rust 側（`build_logs`・IPC 契約）は一切変更されない
- [x] cap 判定ロジックは純粋関数として抽出され、node --test（`gui/tests/`）で自動テストされる
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app`（GUI 変更を含むため必須）でバンドル構成・GUI 起動・バッチ分割の一連の動作を確認し、ログ表示が崩れないことを検証する

### 統合テスト
- 既存 `gui/tests/batch_controller.test.mjs` を拡張する。`createBatchController` は `appendLog` を DI で受けるため、呼び出しを記録する fake を注入し、バッチ完了後の結果ログが一括追加経路（fragment 経由の 1 回 append・`scrollTop` 更新 1 回）に流れることを検証する
- fake 要素（子配列を持つオブジェクト）を用い、上限超過時に先頭から削除される経路を GUI モジュール全体で確認する

### 単体テスト
- `appendLog` の cap 判定は純粋関数（子要素配列と上限を受け取り削除数を返す、例: `trimLogChildren` 相当）として `app.js` から抽出し、`gui/tests/` の node --test で検証する。上限未満・ちょうど・超過の境界ケースを含める

## 実装アプローチ
- Outside-In / Red-Green-Refactor の観点と縦スライス順:
  1. まず `appendLog` の cap 判定を純粋関数として抽出し、そのテストを node --test で書く（Red）
  2. 抽出関数を `appendLog` に組み込み、上限定数を定義して Green にする（縦スライス 1: DOM 上限）
  3. `runBatchSplit` のバッチ完了ループを結果収集 → 一括追加（`DocumentFragment`・`scrollTop` 更新 1 回）に改修し、テストを書く（Red → Green）（縦スライス 2: 一括追加の最適化）
  4. Refactor: 定数命名・重複排除・文言とクラス不変の再確認
  5. `RUSTC_WRAPPER="" make ci` → `make e2e-app` で全緑を確認する

## 見積もり
2.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（Batch 1 並列）。Rust 側に変更を入れないため IPC 契約への影響もない
- テスタビリティ: `batch_controller.js` は先頭コメントどおり "DOM-free except injected UI callbacks" の設計で UI コールバック（`appendLog` 等）が DI 注入されており、既存テストの拡張で検証可能。`app.js` は DOM 依存が強いため cap 判定ロジックを純粋関数として抽出してテストする
- 非機能要件: ログの文言・見た目（クラス名・行順）は不変。`state.recentErrors` の挙動は不変。Rust 側 `build_logs` と IPC 契約は不変。GUI はゼロビルド（vanilla JS・ES モジュール）で新規依存追加禁止を遵守する。`DocumentFragment` は標準 API であり依存追加に当たらない

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
- `gui/dist/app.js` 614-626 行付近 `appendLog`: `el.logContainer.appendChild(div)` を毎回実行し、DOM 子には上限がない
- 同関数内 616-619 行付近 `appendLog`: `state.recentErrors` は 20 件にキャップ済み。データ側だけ規律があり DOM 側に欠ける非対称
- `gui/dist/app.js` 625 行付近 `appendLog`: `el.logContainer.scrollTop = el.logContainer.scrollHeight` を毎回実行し、DOM が伸びるほど 1 行あたりの再レイアウト費用が増加する
- `gui/dist/app.js` 799 行付近: `el.logContainer.innerHTML = ""` の手動クリアがログ DOM の唯一の削除経路
- `gui/src-tauri/src/batch.rs` 827-849 行付近 `build_logs`: `report.detections` のページ単位検出（`d.format_log()`）を 1 行/ページで返し、Direction 行と OCR/sidecar 行を加えた約 `detections + 3` 行を 1 ファイル分の `logs` として返す
- `gui/dist/batch_controller.js` 155-174 行付近 `runBatchSplit`: バッチ完了後、`for` ループで同期逐次 `appendLog` を呼ぶ（1 ファイル完了ごとに `[完了]` 行＋`fileRes.logs` のページ数分の詳細行）
- `gui/dist/batch_controller.js` 132-140 行付近 `createBatchController`: `appendLog` は DI で注入される（ファイル先頭のコメントに "DOM-free except injected UI callbacks" と明記）
- `gui/tests/batch_controller.test.mjs`: node --test で `createBatchController` を DI 付きで検証する既存テストがある
- `DocumentFragment` は現状どの GUI JS でも未使用（grep で確認済み）

### 実装手順
1. `app.js` の `appendLog` から cap 判定を純粋関数（子要素配列と上限から削除数を返す）として抽出し、そのテストを `gui/tests/` に新規作成する（Red）
2. 抽出関数を `appendLog` に組み込み、DOM 子上限の定数（直近 1,000〜2,000 行の間で決定）を 1 箇所に定義して Green にする
3. `batch_controller.js` の `runBatchSplit` 完了ループを「結果エントリの収集 → 一括追加」に改修する。DOM-free 規約を守るため、fragment の生成と 1 回 append・最後の 1 回 `scrollTop` 更新は DI された UI コールバック側（`app.js` 側に新設する一括追加用 I/F）に寄せる
4. `batch_controller.test.mjs` に fake コールバックを注入した統合テストを追加し、完了ループが一括追加経路 1 回で完結することを検証する
5. Refactor: 定数命名の整理、単発/一括両経路での文言・クラス不変の再確認
6. `RUSTC_WRAPPER="" make ci` → `make e2e-app` で全緑を確認する

### 落とし穴
- `childNodes` のライブリストをループ中に削除すると index がずれて意図しない行が残る。削除数を先に静的に計算するか `firstChild` の while 削除で実装する
- `scrollTop` 更新を一括追加経路に集約する際、単発 `appendLog` の「追記後に最下部へスクロール」の挙動を壊さない。単発経路は従来どおりでよい
- `appendLog` のシグネチャ変更で既存呼び出し全体に波及しないよう、一括追加はオプション引数か別 I/F で最小差分にする
- `batch_controller.js` に `document` を直接参照させない。fragment 生成は UI コールバック側に置くのが既存設計規約に合う
- ログ文言・クラス名（`log-line` / `log-heading` / `log-split` / `log-error` / `log-keep`）・行順を変えると見た目が変わる。変えない
- `state.recentErrors` の 20 件キャップ（`app.js` 616-619 行付近）を「ついでに」変更しない。確定事項どおり挙動不変とする
- Rust 側 `build_logs`（`batch.rs` 827-849 行付近）と IPC 契約には触れない。触れると他 PBI と競合する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] `make e2e-app` が全緑（GUI 変更を含むため）
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `gui/dist/app.js`（`appendLog` に DOM 子上限（`LOG_DOM_MAX_LINES` = 2000）超過分の先頭削除を追加）
- `gui/dist/batch_controller.js`（純粋関数 `collectLogOverflow` を追加。バッチ完了ループの一括追加を DocumentFragment 化し scrollTop 更新を最後に 1 回）
- 新規: `gui/tests/log-cap.test.mjs`（9 テスト）

### 検証結果
- `node --test gui/tests/log-cap.test.mjs`: 9/9 pass／`node --test gui/tests/batch_controller.test.mjs`: 5/5 pass（回帰）
- `node --test gui/tests/*.test.mjs`: 293/293 pass
- `RUSTC_WRAPPER="" make ci`: 全緑（920 tests passed）／`make e2e-app`: 全緑

### 注記（実装上の判断）
- 純粋関数 `collectLogOverflow` と上限定数は `app.js`（Node で import 不可）ではなく `batch_controller.js` に配置（テスト可能性のため。受入基準の「純粋関数抽出＋node --test」は満たす）
