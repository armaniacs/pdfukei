# PBI: GUI バッチの commit 失敗時ライフサイクル片落ち是正（speculative cache 復元＋改名幽霊予約解放）

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）― 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
大きなスキャン PDF を GUI バッチで処理する利用者として、保存（commit）が失敗した後に問題を解消して再実行したとき、split＋清書＋超解像の全工程をやり直したくない、なぜなら commit 失敗経路だけが speculative cache を復元しておらず、出力先競合やディスク満杯といった現実的な失敗のたびに数分単位の再処理を強いられるから

## 優先度
- 台帳: PBI 01（RICE 9.0: R3 I3 C1.0 E1 / 出所: 堅牢性レビュー テーマ3）
- 依存関係: なし（先行 PBI なし）。ただし (a) PBI 10 が本 PBI の主変更ファイル（gui/src-tauri/src/batch.rs）に依存するため、本 PBI を先に完了する、(b) PBI 02 とともに gui/src-tauri/src/tests.rs にテスト追加するため同一バッチにしない（台帳バッチ計画: 本 PBI は B2・PBI 02 は B1）
- 分類: fix

## 背景（レビュー確定事項・2026-12-29 実測）
- cache 復元の片落ち: gui/src-tauri/src/batch.rs:999-1006 ― `ctx.commit(...)?` が `?` で return し `restore_consumed_cache` が呼ばれない。対照として 3 つの失敗経路は restore 済み: :953-965（OCR 抽出失敗→restore）・:968-981（AI 提案失敗→restore）・:987-997（書き込み可能判定失敗→restore）
- 改名幽霊予約が GUI バッチに未適用: gui/src-tauri/src/batch.rs:819-833 ― `resolve_output_path` が resolve 時点で `used_names` に insert し（src/output_policy.rs:193）、その後 commit が失敗しても包囲 panic で中断しても予約が解放されない
- CLI では是正済み（PBI 25・`RenamedReservation`）: src/main.rs:378-394 が write を bracket し、Err/panic 時は Drop で予約を解放、保存成功後に `commit()` する
- src/output_policy.rs:207-231 の `RenamedReservation` doc は「The GUI batch currently keeps resolve-time reservations as-is on failure; adopting the guard there is a possible follow-up.」と GUI 未適用を明記しており、既知のまま残置されている
- 影響: (1) commit 失敗（出力先競合・ディスク満杯・権限等）後に再実行すると speculative cache は失われており、大容量スキャンの split＋清書＋超解像を全工程やり直しになる（3 失敗経路との設計不一致）。(2) 同一バッチ内の後続ファイルが同名提案で不要な `_2` を付けられる

## ビジネス価値
- commit 失敗からの再実行で speculative cache が生きるため、大容量スキャンの全工程やり直しがなくなる（測定方法: commit 失敗注入テストで `restore_consumed_cache` の呼び出しとキャッシュ保持を検証）
- 改名幽霊予約が消え、同一バッチ内の後続ファイルが不要な `_2` 接尾辞を付けられなくなる（測定方法: commit 失敗後の後続ファイル保存名を単体テストで pin）

## BDD受け入れシナリオ

```gherkin
Scenario: commit 失敗時に speculative cache が復元される
  Given speculative cache を消費済みのファイルを含む GUI バッチがある
  When commit が失敗する（出力先競合・ディスク満杯など）
  Then そのファイルは per-file エラーとして記録される
  And 消費済みの speculative cache が restore され、再実行時に全工程やり直しにならない

Scenario: commit 失敗時に改名予約が解放され後続ファイルが不要な _2 を付けない
  Given 同一提案名になる 2 件のファイルを含む GUI バッチがあり 1 件目の commit が失敗する
  When バッチが続行する
  Then 1 件目の改名予約は Drop で解放される
  And 2 件目は不要な _2 接尾辞なしの提案名で保存できる

Scenario: 保存成功時は現行契約のまま
  Given 正常に保存できるファイルを含む GUI バッチがある
  When バッチを実行する
  Then 保存名・_2 連番契約・出力 PDF バイトは現行と同一である
  And 保存成功後の改名予約は commit されて保持され、後続の同名提案には _2 が付く
```

## 受け入れ基準
- [ ] `ctx.commit(...)` を match し、Err 時に `restore_consumed_cache` を呼んでから per-file エラーとして return する（既存 3 失敗経路 batch.rs:953-965 / :968-981 / :987-997 と同一形・doc/report/ocr_result は既存ヘルパでそのまま復元できる）
- [ ] `suggest_metadata` 由来の `renamed` フラグ（FileMetadata.renamed・resolve_output_path が返す）と resolve 済み `final_output` を受けて、commit 直前に `RenamedReservation::acquire(renamed, &final_output, &mut used_names)` で bracket し、保存成功後に `commit()` する（CLI src/main.rs:378-394 と同一構成）
- [ ] commit 失敗・包囲 panic 中断のいずれでも Drop 経由で改名予約が解放され、同一バッチ内の後続ファイルが不要な `_2` を付けられない
- [ ] 正常系の保存名・`_2` 連番契約・出力 PDF バイトが現行と byte-identical である（本 PBI は失敗時挙動の追加のみ）
- [ ] CLI・JSON 契約・エラー文言・ログ文言を変更しない（CLI は非対象）
- [ ] src/output_policy.rs:207-231 の「GUI は resolve 時予約のまま / possible follow-up」doc を最新化する
- [ ] 既存テストの削減・緩和がない

## テスト戦略
- 単体（gui/src-tauri/src/tests.rs）: 「呼び出し点と同一構成」方式（tests.rs:2817-2824 と同型）で commit 失敗を注入し、(a) `restore_consumed_cache` の呼び出し、(b) 予約解放後の後続ファイル保存名（`_2` が付かないこと）を検証する。保存成功系の既存テストが正常系不変の回帰保護をする
- 負の検証: restore 呼び出しを一時無効化すると commit 失敗テストが落ちること、reservation bracket を一時無効化すると幽霊予約テストが落ちることを確認する（コミットには含めない）
- golden / 出力: 正常系出力 PDF バイトは byte-identical。golden への影響なし（GUI は CLI/JSON golden の対象外）
- e2e: `make e2e-app`（GUI 変更を含むため）

## 見積もり
- 1 SP（根拠: 既存 3 失敗経路と同一形の match への置き換え＋CLI で実装済みのガード型（PBI 25・`RenamedReservation`）の bracket 採用のみ。新規構造・新規依存なし）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（GUI 変更を含むため）
- [ ] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・fix の新失敗モードは CHANGELOG 記載を検討）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
