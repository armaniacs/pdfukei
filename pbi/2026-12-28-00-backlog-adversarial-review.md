# 台帳: アドバーサルコードレビュー是正ラウンド（2026-12-28）

## 背景

- 対象: `origin/main..HEAD`（大局的コード改善ラウンド5・7 PBI 分の実装差分）
- 方法: `/adversarial-code-review` — 発見 12 エージェント（6 チャンク × ハッカー/保守担当者視点）→ 反証 6 エージェントで全件裏取り。**SURVIVES 39・PARTIAL 5・REJECTED 0**（重複統合後 43 発見）。
- バイト契約そのもの（byte-identical 主張・純移動）は反証を得られず（70 シナリオ byte 比較・バイト一致比較で確認済み）。
- ユーザー承認（2026-12-28）: 「発見の全てに対応する。その後 /pbi-delivery-loop」＋ 13 件テーマ別グルーピング。
- 配信: `/pbi-delivery-loop`（PR-first）で消化。アーカイブ先は本リポジトリ慣習の `pbi/archive/`。

## 発見 → PBI トレーサビリティ

発見 ID はレビュー報告の反証バッチ（V1〜V6）準拠。行番号は検証時点（HEAD `ed64379`）のもの。

| PBI | 発見（ID: 要旨） |
|---|---|
| 22 fix(gui) バッチ失敗ログの recentErrors 迂回 | V5-1: 失敗行が一括投入経路を流れ `state.recentErrors` を通らず、レポートダイアログの診断情報が消える（CHANGELOG「recentErrors の挙動は不変」に反する・origin/main 比較で確定） |
| 23 fix(cli) バッチ dry-run の panic 包囲 | V1-1: dry-run 分岐のみ未包囲で panic 時 exit 101（実証）／V1-2: `panic_guard.rs`・`error.rs` の doc が実態より広く保証／V1-3: run_batch ループを検証しないテスト名／V5-2: GUI panic テストが実経路を通らず限界未記載／V2-2: dry-run×失敗の e2e ゼロ |
| 24 fix(cli) panic 包囲境界の単位整合 | V1-6: `run_single` 全体包囲で EPIPE panic が「unexpected panic while processing」と誤報告（条件付き実証）・バッチ側印刷は未包囲で生 panic exit 101 の不整合 |
| 25 fix(cli) apply-rename 幽霊予約・バックエンド再利用 | V1-4: `used_names.insert`（output_policy.rs:185）と実書き込み（main.rs:516）の間の panic で `_2` 接尾辞の幽霊予約／panic 後の OronoBackend 再利用の安全性検証ゼロ |
| 26 feat(cli) panic 失敗の機械可読識別 | V1-5: panic 失敗が通常失敗と同一スキーマ・サマリに件数区別なし／V1-7: 構造化エラーから panic 発生位置が失われる（stderr フックには残る）※JSON 契約を意図的拡張（docs/cli.html・golden 同期必須） |
| 27 test(guards) stage 語彙ガードの実効化 | V6-4: `impl BatchStage` ブロック全体走査でコメント誤検知・ワイルドカード素通し（実証）／V6-5+V5-6: `=== "split" \|\| === "keep"` 恒真 assert／V5-4: TERMINAL_STAGES 分類がガード網外／V6-3: stage リストの 4 箇所管理／V6-6: Set 式の完全一致テキストピン／V5-7: `&'static str` 型ピン |
| 28 test(gui) ログ cap 実経路検証とテスト衛生 | V6-1: cap 実経路（`trimLogOverflow` 呼び出し）を検証する assert ゼロ（鏡コードのみ）／V6-7: legacy フォールバック経路の誤認テスト／V6-8: 題目不一致・fixture 複製 |
| 29 test(guards) オプション値域ガードの精度 | V6-2: 拒否プローブ ±0.1 の 1 点のみ（5 フィールド中 4 フィールドで 0.1 未満の境界変更を素通り）／V6-9: 失敗メッセージが更新手順を示さない／V6-10: 派生同一データの二重 assert |
| 30 refactor(core) 互換 re-export 撤去と正本経路統一 | V3-1: 本 diff 内で report.rs:20・main.rs:10-12 が互換経路使用／V3-2: doctest が旧名前空間を循環ピン／V3-3: 利用者ゼロの re-export 3 件／V3-4: cli.rs:1114-1117 の二重テスト／V3-5: GUI 恒真パリティ pin と guard ヘッダ過大 |
| 31 refactor(gui) pageActions フォールバック撤去 | V5-3: `line.includes("SPLIT")` が到達不能デッドコード・`batch.rs:902` doc 競合・action_label 文言への無検証暗黙結合／V5-5: LOG_DOM_MAX_LINES・collectLogOverflow の配置（batch モジュール export・app.js 分散） |
| 32 refactor(metadata) 責務境界の文書化と重複解消 | V4-1: re-export 台帳規約の非文書化／V4-2: mod.rs 共有ヘルパの配置判断未記録／V4-3: xmp.rs doc と /Info 処理の不一致／V4-4: `minimal_doc` 二重化／V4-5: 非 macOS 分岐の実テストゼロ・暗黙 cfg 規律 |
| 33 refactor(report) 報告契約の境界整理 | V2-4: `BatchSummary.results` が Value を受け「1 モジュールで完結」が過大／V2-5: 中間 struct の非対称 API 化／V2-6: apply-rename note の第三経路 2 箇所重複／V2-7: `format!("{err:#}")` が main 側に残置 |
| 34 docs cli.html 同期 guard と golden/e2e 衛生 | V2-1: `docs/cli.html#json-output` が `text_layer`・`clean` を欠き無検査／V2-3: golden が detector テレメトリまで pin（9/11 影響）／V2-8: 文言の二層 pin／V2-9: @@TMP@@ の canonicalize 依存／V2-10: serde_json キー順が preserve_order 非有効化に依存 |

## 実行順と依存（delivery-loop への引き継ぎメモ）

- 実施予定順 = 採番順（fix 22-26 → test 27-29 → refactor/docs 30-34）。
- ファイル重複による直列化必須: `src/main.rs`（23,24,25,26,30,33）・`src/report.rs`（26,30,33）・`gui/dist/batch_controller.js`（22,31）・`gui/tests/log-cap.test.mjs`（28→31 の順）・`docs/cli.html`（26→34 の順）。
- 並列候補（非重複）: 27 / 29 / 32、および上記直列チェーンの間の空き（例: 22 は 23-26 と非重複）。
- 依存: 31 は 28 の後に実施（log-cap テストの import 経路が変わるため）。34 は 26・33 の後に実施。30 は 26 の後。

## ステータス

| PBI | ステータス | PR |
|---|---|---|
| 22 | DONE（2026-12-28 実装・検証完了） | #185 |
| 23 | DONE（同上） | #181 |
| 24 | DONE（同上） | #182 |
| 25 | DONE（同上） | #184 |
| 26 | DONE（同上・JSON 契約拡張は意図的変更） | #186 |
| 27 | DONE（同上） | #177 |
| 28 | DONE（同上） | #183 |
| 29 | DONE（同上） | #178 |
| 30 | DONE（同上） | #188 |
| 31 | DONE（同上） | #187 |
| 32 | DONE（同上） | #179 |
| 33 | DONE（同上） | #189 |
| 34 | DONE（同上） | #190 |

- 13 件すべて PR（#177〜#190）経由で main へ着地。各 PR で CI 全ジョブ緑・fix 型は負の検証（一時変更で新ガードが落ちることの実証）を記録済み。
- #180 は配信中に発覚した Windows CI の e2e golden 正規化修正（`@@TMP@@` が `/` 区切り前提で Windows のネイティブ区切り・JSON エスケープを正規化できなかった）。PBI 34 の V2-9 の一部を先行解消しており、PBI 34 では残りの `/var` 別名吸収と doc 化を実施。
