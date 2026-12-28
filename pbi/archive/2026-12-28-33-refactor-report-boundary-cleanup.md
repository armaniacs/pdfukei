# PBI: report 報告契約の境界整理（note 経路統一とエラー組立の report 側移設）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
CLI 報告まわりの保守担当として、Text/JSON への描画契約を `src/report.rs` に集約したい。なぜなら apply-rename note が第三の表示経路として 2 箇所で同一 `eprintln!` を重複し、JSON error 文字列の組立が main 側に残っており、新形式追加時に「形式追加は 1 モジュールで完結」というモジュール doc の約束が実態と裏切られるから

## 背景（レビュー確定事項）

台帳の発見 V2-4〜V2-7。行番号は HEAD `ed64379` で裏取り済み。

- **V2-4（doc の過大主張と Value 受け）**: `src/report.rs:3-5` のモジュール doc「形式追加は 1 モジュールで完結」が過大。実際は `RenderedReport`（`src/report.rs:88-96`）に加え `src/main.rs:275-289`（`emit_report_now` / `emit_batch_entry`）の 2 match に新アームが必須になる（非網羅でコンパイルエラー）。さらに `BatchSummary.results` が描画済み `serde_json::Value`（`src/report.rs:80`）を受け、要約時点で typed な outcome は失われ、JSON が interchange として凍結されている
- **V2-5（中間 struct の非対称が API 化）**: `src/report.rs:42-48` vs `:29`・`:242` — `clean` は dry-run 側トップレベル（`:47`）なのに実 run 側は `SplitReport.clean` の中（`:29`）、`text_layer` は dry-run 専用で `run_entry_json` が None をハードコード（`:242`）。構築箇所も 2 つ（`src/main.rs:245`・`:527`）。旧実装の偶然の非対称を API 化した状態。※JSON 出力に現れる形の違いは契約のため変更不可。`Batch*` 名の struct が単一実行でも使われる名前虚偽もある
- **V2-6（note の第三経路）**: `src/report.rs:113-121` × `src/main.rs:201-203`・`:462-466` — apply-rename note だけ `ReportEvent` / `RenderedReport` を経由しない第三の表示経路（`Option<&'static str>` 返却と呼び出し側 `eprintln!`）で 2 箇所が同一 `eprintln!` を重複。`src/report.rs:5-6` の「callers only emit what it returns」と矛盾
- **V2-7（error 文字列の組立が report.rs の外）**: `src/main.rs:485`・`:556` — `format!("{err:#}")` による JSON error 文字列の組み立てが main 側に残り（anyhow チェーン形式）、報告契約の半分が report.rs の外で決まっている

## ビジネス価値
- 新しい報告項目・形式の追加時に触るべき場所がモジュール doc の約束どおり `report.rs` の契約に集約される（測定方法: note 経路と error 組立が `ReportEvent` / `render_report` 経路に統一され、main 側の直接 `eprintln!` と `format!` 組立が撤去される）
- 表示経路の重複解消により note 文言の変更が 1 箇所で完結する
- 出力契約を一切変更しない安全な refactor である（測定方法: `tests/e2e/e2e_cli.rs` golden が無編集で全件パス）

## 優先度
- 順位: 33（採番順。実施順は台帳「実行順と依存」に従う）
- 依存関係: **PBI 30 の後に実施**（`src/report.rs`・`src/main.rs` を共有するため台帳により直列化必須）。PBI 34 は本 PBI の後に実施
- 台帳の発見: V2-4 〜 V2-7

## BDD受け入れシナリオ

```gherkin
Scenario: apply-rename note も ReportEvent 経路で描画される
  Given --dry-run で AI によるリネーム提案が要求されている
  When Text モード（非 quiet）で dry-run を実行する
  Then note は render_report の ReportEvent から描画され 文言・出力先・出力タイミングは変更前と 1 バイトも一致する

Scenario: バッチ失敗の JSON error 文字列は report.rs 契約側で組み立てられる
  Given バッチ実行で 1 ファイルが失敗した
  When 失敗イベントを報告契約へ渡す
  Then error 文字列は report.rs 側で anyhow チェーン形式のまま組み立てられ main.rs は event を渡すだけである

Scenario: 報告契約の境界整理は出力を 1 バイトも変えない
  Given CLI の Text/JSON 出力を pin する golden テストが存在する
  When note 経路の統合と error 組立の移設を適用する
  Then tests/e2e/e2e_cli.rs は無編集で全件パスする
```

## 受け入れ基準
- [x] apply-rename note を `ReportEvent` / `render_report` / `RenderedReport` 経路へ統合し、`src/main.rs:201-203`・`:462-466` の直接 `eprintln!` を撤去する（文言・出力先・出力タイミングは現行と完全に同じ。`src/report.rs:5-6` の doc と実態が一致する状態にする）
  → **達成（2026-12-29・HEAD 056d8d9 時点の現位置で実施）**: `ReportEvent::SingleDryRun` / `BatchDryRunFile` に `apply_rename_requested: bool` を追加し、`render_report` が同一フラグメントの stderr 先頭に note を付加。main.rs の直接 `eprintln!` 2 箇所（旧 :338-340・:632-636）を撤去。`apply_rename_dry_run_note` は非公開述語（`format == Text && !quiet && rename_requested` を維持）となり doc と実態が一致。e2e golden（`e2e_cli_golden_apply_rename_dry_run_note_bytes_are_pinned` 含む 94 件）無編集で全パス
- [x] `format!("{err:#}")` による JSON error 文字列の組立を `src/report.rs` 側ヘルパへ移設し、`src/main.rs:485`・`:556` は event にエラーを渡すだけにする（anyhow チェーン形式の出力は byte-identical。anyhow は lib 側 `[dependencies]` に既存のため Cargo.toml 変更は不要）
  → **達成**: report.rs に非公開ヘルパ `error_chain_message`（`format!("{err:#}")` 専用・チェーン形式 pin テスト付き）を追加。失敗系 `ReportEvent` は `&'a anyhow::Error` を受け、main.rs `run_batch_files` の Err アームは `let error = format!("{err:#}")` を撤去して `error: &err` を渡すだけに変更。e2e 94 件無編集で全パス（byte-identical）
- [x] `src/report.rs:3-14` のモジュール doc を実態に一致させ正確化する: 新アーム追加時に main.rs 側 match（`emit_report_now` / `emit_batch_entry`・`src/main.rs:275-289`）へも波及すること、`BatchSummary.results` が描画済み `serde_json::Value` を受け要約時点で typed な outcome は失われることと JSON interchange として凍結されている理由
  → **達成**: モジュール doc に 2 つの残存境界（`RenderedReport` 新 variant 時の 2 match 波及と網羅性によるコンパイラ指摘・`BatchSummary.results` の描画済み Value 受けによる typed 情報の喪失と interchange 凍結）を明記
- [x] 中間 struct の非対称（dry-run 側トップレベル `clean` `src/report.rs:47` vs 実 run 側 `SplitReport.clean` の中 `:29`、dry-run 専用 `text_layer` と `run_entry_json` の None ハードコード `:242`、構築箇所 2 つ `src/main.rs:245`・`:527`）について doc comment で JSON 契約由来の理由を明記する（JSON 出力に現れる形は契約のため変更しない）
  → **達成**: `DryRunOutcome`（旧 `BatchDryRunOutcome`）の doc に clean トップレベルの理由（best-effort in-memory split 由来で SplitReport を経由しない）・`text_layer` 専用の理由・同一トップレベル JSON キーへのレンダリングと契約凍結（symmetrize 禁止）を明記。`RunOutcome`（旧 `BatchFileOutcome`）の doc に clean が `SplitReport.clean` 内の理由（splitter が split と一体生成）と JSON キー同一性を明記。`run_entry_json` の doc に `text_layer: None` ハードコードの契約理由を明記
- [x] `Batch*` 名の名前虚偽（単一実行でも `BatchFileOutcome` / `BatchDryRunOutcome` を使用）を doc comment またはリネームで解消する（リネームする場合は JSON キー名を不変とし、互換エイリアスを残さない）
  → **達成（リネームで解消）**: 利用者 grep の結果、利用は crate 内（src/main.rs・src/report.rs とそのテスト）のみで GUI・tests・docs は利用なし → `RunOutcome` / `DryRunOutcome` へリネーム。JSON キー名不変・互換エイリアスなし（PBI 30 の前例どおり）。判断の詳細は下記「リネーム判断」節
- [x] `tests/e2e/e2e_cli.rs` が無編集で全件パスする（出力 byte-identical の証明）
  → **達成**: `git diff main -- tests/` で tests/ 系は未変更を確認。e2e 94 件全パス（make ci 内）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である
  → **達成**: 最終ゲートで全緑（966 tests passed・0 skipped。ベースライン 962 からの差分 +4 は新規 pin テスト）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs`（dry-run の Text/JSON・実 run・batch summary・失敗系を含む）は変更対象外。golden 無編集での全緑を byte-identical の証明とする

### 統合テスト
- `tests/integration/*` と `tests/guards/*` は変更せず、全体実行でリグレッションがないことを確認する。`batch_error_json` / `split_summary_json` の JSON 契約は `docs/cli.html`（`#json-output`）と対になっているため構造変更を行わない

### 単体テスト
- `src/report.rs` 内の既存単体テスト（render/JSON 組立）に note 経路・error 組立ヘルパのケースを追加する（Text かつ非 quiet かつ rename 要求という現行の述語は純関数として維持し単体テスト可能に保つ）
- note の「dry-run レポート直前・batch ではファイルごとの成功時に出る」タイミングと順序、および JSON モードでは出力されないことを pin するテストを追加する

## 実装アプローチ
- **Outside-In**: 呼び出し側（main.rs）から event 化して受け側（report.rs）で描画する。各ステップで golden と e2e を回し出力 byte を比較する
- **Red-Green-Refactor**: 先に現行出力の golden を固定して green ベースラインを確認 → note 統合 → error 組立移設 → doc 正確化の順に 1 ステップずつ、各ステップ後に出力 byte を比較して進める
- 縦スライス順:
  1. ベースライン: テスト一覧を保存し `RUSTC_WRAPPER="" make ci` 全緑を確認
  2. `ReportEvent` へ note を含める設計（dry-run 系アームの Text 描画の stderr 先頭に note 行を付加するか、独立アームを追加するか）を決め、現行のタイミング・byte を保ったまま統合
  3. error 組立を report.rs 側へ移設（`ReportEvent` が `&anyhow::Error` を受けるか report.rs 側ヘルパ経由にするかは byte-identical を優先して実装時に決める）
  4. report.rs のモジュール doc と struct doc を正確化
  5. `RUSTC_WRAPPER="" make ci` 全緑を確認

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 30 の後（`src/report.rs`・`src/main.rs` を共有）。PBI 34 は本 PBI の後に実施する
- テスタビリティ: note 条件（Text かつ非 quiet かつ rename 要求）は純述語として残る。anyhow は lib の依存に既存（`Cargo.toml` `[dependencies]`）で lib 内コードは未使用のため、report.rs への移設で新依存は発生しない
- 非機能要件: byte-identical 絶対（JSON キー順を含む）。serde_json の preserve_order 非有効化依存（V2-10）と `docs/cli.html#json-output` の同期（V2-1）は PBI 34 の領域なので本 PBI では踏み込まない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "apply_rename_dry_run_note" src tests --glob '*.rs'
rg -n '\{err:#\}' src --glob '*.rs'
rg -n "BatchFileOutcome|BatchDryRunOutcome" src gui/src-tauri/src --glob '*.rs'
```
確認結果:
- note は `src/report.rs:113-121` が `Option<&'static str>` を返し、`src/main.rs:201-203` と `:462-466` が同一の `eprintln!("{note}")` を重複（report.rs:5-6 の doc と矛盾する第三経路）
- `format!("{err:#}")` は `src/main.rs:485`・`:556` の 2 箇所で JSON error 文字列を組み立てている
- `BatchFileOutcome` の構築は 2 箇所（`src/main.rs:245` 単一実行・`:527` バッチ実行）。GUI は同型を利用していないため名前の影響は crate 内に閉じる（ただし `report` モジュールは `pub`〔src/lib.rs:52〕で公開型）
- `src/report.rs:42-48` と `:29`・`:242` の非対称、`src/main.rs:275-289` の 2 match、`BatchSummary.results` の Value 受け（`src/report.rs:80`）は「背景」のとおり

### 実装手順
1. `cargo test --workspace -- --list` 等でテスト一覧を保存し、ベースラインの `RUSTC_WRAPPER="" make ci` 全緑を確認
2. note を `ReportEvent` / `render_report` 経路へ統合し `src/main.rs:201-203`・`:462-466` の `eprintln!` を撤去（出力 byte を現行と比較）
3. error 組立を `src/report.rs` 側へ移設し `src/main.rs:485`・`:556` を event を渡すだけに変更（出力 byte を現行と比較）
4. `src/report.rs` のモジュール doc（`:3-14`）と struct doc を正確化
5. `RUSTC_WRAPPER="" make ci` 全緑を確認
6. 対象ファイルを git 個別 add し Conventional Commits（`refactor: ...` 日本語・本文は「なぜ」）でコミット

### 落とし穴
- note のタイミング: 現行は dry-run 結果の描画直前に `eprintln!` される。`RenderedReport::Text` は stderr を stdout より先に流す（`src/main.rs:263-280`）ため、note を同一フラグメントの stderr 先頭に置けば「note → 本文」の順序は保たれる。stdout 側への格納など相対順序を壊す配置は不可
- batch dry-run の note はファイルごとの成功時に出る（`src/main.rs:462-466`）。複数ファイルで複数回出る現行挙動を維持する（1 バッチ 1 回へのまとめは出力変更になる）
- JSON モードでは note は出力されない（`src/report.rs:119` の述語 `format == OutputFormat::Text`）。統合後もこの述語を維持する
- `{err:#}` は anyhow の alternate Display（チェーンを `": "` 連結）。ヘルパ化の際に `to_string()` や別実装へ置き換えない（byte-identical の崩壊）
- golden テスト（`tests/e2e/e2e_cli.rs`）は絶対に編集しない。出力が変わった場合は実装側の誤りを疑う
- リネームを行う場合、`BatchFileOutcome` / `BatchDryRunOutcome` は公開クレートの公開型（crates.io 公開）である。互換エイリアスの残留は互換 re-export の再発（V3 系の教訓）なのでしない。JSON キー名（`clean` / `text_layer` 等の出力形）は不変
- PBI 30 と直列（`src/report.rs`・`src/main.rs` を共有）。PBI 30 完着後の HEAD に対して作業する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
  → シナリオ 1（note が ReportEvent 経路で描画）: `dry_run_note_leads_the_stderr_of_the_fragment_it_precedes` + e2e note golden。シナリオ 2（error 文字列を report.rs 側で組立）: `error_chain_message_keeps_the_anyhow_alternate_chain_format` + e2e 失敗系 golden。シナリオ 3（出力 1 バイト不変）: e2e 94 件無編集全パス
- [x] 受け入れ基準をすべて満たす（上記の根拠つき）
- [x] `RUSTC_WRAPPER="" make ci` が全緑（966 tests passed / 0 skipped）
- [x] ドキュメント更新済み（**README.md は更新不要**: CLI の引数・オプション表・ユーザー向け出力が 1 バイトも変わらないため。**CHANGELOG.md は更新した**: `pdfukei::report` の公開面変更（`RunOutcome` / `DryRunOutcome` リネーム・`apply_rename_dry_run_note` 非公開化）はライブラリ利用者に向けた変更であり、PBI 30（互換 re-export 撤去）と同様に [Unreleased] Changed に記録）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳（2026-12-28-00-backlog-adversarial-review.md）のステータスを更新する（コーディネータ作業）

## 実装記録（2026-12-29・HEAD 056d8d9 ベース）

### 起票後の着地変更への追従
PBI の行番号は HEAD `ed64379` 時点。PBI 23〜26・30 着地後の現位置へ grep で張り替えて実施した:
- note 第三経路: `src/report.rs:131-139`（`Option<&'static str>` 返却）× `src/main.rs:338-340`（run_single）・`:632-636`（run_batch_files の `Ok(DryRun)` アーム）の同一 `eprintln!`
- error 組立: `src/main.rs:678`（run_batch_files Err アームの `let error = format!("{err:#}")`）。`:83` の `{err:#}` は `RebuildingOcrBackend::ensure_backend` のエラー生成（PBI 25 由来）であり報告契約外のため対象外
- `RenderedReport` の 2 match: `emit_report_now`（`:429`）・`emit_batch_entry`（`:438`）

### 実装内容（縦スライス順）
1. **note 統合**: `ReportEvent::SingleDryRun` / `BatchDryRunFile` に `apply_rename_requested: bool` を追加し、`render_report` が Text フラグメントの stderr 先頭に note を付加（`RenderedReport::Text` は stderr → stdout の順で流れるため「note → 本文」の相対順序が構造的に保持される）。main.rs は `apply_rename_requested`（`SuggestAndRename` のみ true、単体テスト付き private ヘルパ）を event に渡すだけ。JSON モードは JSON 分岐が Text 行を描画しないため note は構造的に出ない（述語 `format == OutputFormat::Text && !quiet && rename_requested` は純関数として維持）。batch は成功ファイルごとに event が発行されるため note も複数回出る現行挙動を維持
2. **error 組立移設**: 失敗系 `ReportEvent` の `error` を `&'a anyhow::Error` に変更し、report.rs 側 `error_chain_message`（`format!("{err:#}")` そのもの）で JSON `error` 値と Text `Failed:` 行の両方を組立。main.rs は `error: &err` を渡すだけ
3. **doc 正確化**: モジュール doc（2 つの残存境界を明記）・`RunOutcome` / `DryRunOutcome`（非対称の JSON 契約由来）・`run_entry_json`（None ハードコードの理由）・`BatchSummary`（Value 受け）を更新
4. **リネーム**: `BatchFileOutcome` → `RunOutcome`、`BatchDryRunOutcome` → `DryRunOutcome`

### リネーム判断
`rg "BatchFileOutcome|BatchDryRunOutcome"`（src・gui/src-tauri/src・tests・docs 全体）の結果、利用者は **crate 内のみ**（`src/main.rs`: import + 構築 2 箇所 + `BatchWorkOutcome`、`src/report.rs`: 定義 + event + ヘルパ + 単体テスト）。GUI は同型を利用せず、tests/・docs・README にも出現しない。公開 API（`pdfukei::report` は `pub`）だが crate 外利用者はリポジトリ内に存在しないため、doc comment による言い訳よりもリネームで虚偽を解消する方が健全と判断。**JSON キー名は不変・互換エイリアスは残留させない**（V3 系の教訓・PBI 30 前例）。main.rs の `BatchWorkOutcome` は batch ループ専用（run_single は不使用）で名前が正しいため変更しない

### 負の検証（コミット外・復元済み・記録は PR 本文）
- **回帰 A（note を旧経路＝フラグメント外の直接 `eprintln!` へ戻す）**: `render_report` から note 付加を撤去し main.rs 側に直接 `eprintln!` を復元 → `dry_run_note_leads_the_stderr_of_the_fragment_it_precedes` が **FAIL**（stderr 先頭が clean warning になり検出）して復元
- **回帰 B（JSON モードへ note 漏洩）**: `render_report` の JSON 分岐でフォーマットゲートを落として note を JSON 値に混入 → `dry_run_note_is_never_rendered_in_json_mode` が **FAIL**（`the apply-rename note must not reach JSON output` で検出）して復元
- 補足: 回帰 B の初回シミュレーション（述語の format ゲートを保持したまま JSON 値へ付加を試みる形）では pin が失敗しなかった。述語の `format == Text` ゲート自体が JSON 漏洩を防ぐ二層防御になっていることを確認（pin は文書内容の漏洩を捕捉する層を担当）
- **golden 無編集証明**: `git diff main -- tests/` で tests/ は 1 行も変更なし。e2e 94 件・integration・guards・GUI を含むワークスペース全 966 件が無編集でパス

### テスト件数差分
- ベースライン: `RUSTC_WRAPPER="" make ci` → **962 tests passed**（cargo-nextest・0 skipped）
- 実装後: **966 tests passed**（差分 **+4** = 新規 pin のみ: `apply_rename_requested_covers_the_rename_variant_only` / `dry_run_note_leads_the_stderr_of_the_fragment_it_precedes` / `dry_run_note_is_never_rendered_in_json_mode` / `error_chain_message_keeps_the_anyhow_alternate_chain_format`）
- 既存テストの改変は event 契約変更（`&str` → `&anyhow::Error`・フラグ追加）への追従のみで、アサーションは同等以上の強度を維持（失敗行の期待値は `format!` 再計算からリテラル期待値へ強化）

### スコープ内の判断
- `docs/cli.html#json-output`・serde_json キー順・golden 衛生には踏み込まない（PBI 34 の領域）
- main.rs の `:83`（`RebuildingOcrBackend` の rebuild 失敗メッセージ）は報告契約の JSON error 組立ではなく PBI 25 のエラー生成のため対象外とした
