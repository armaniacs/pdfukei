# PBI: report 報告契約の境界整理（note 経路統一とエラー組立の report 側移設）

> ステータス: **READY**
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
- [ ] apply-rename note を `ReportEvent` / `render_report` / `RenderedReport` 経路へ統合し、`src/main.rs:201-203`・`:462-466` の直接 `eprintln!` を撤去する（文言・出力先・出力タイミングは現行と完全に同じ。`src/report.rs:5-6` の doc と実態が一致する状態にする）
- [ ] `format!("{err:#}")` による JSON error 文字列の組立を `src/report.rs` 側ヘルパへ移設し、`src/main.rs:485`・`:556` は event にエラーを渡すだけにする（anyhow チェーン形式の出力は byte-identical。anyhow は lib 側 `[dependencies]` に既存のため Cargo.toml 変更は不要）
- [ ] `src/report.rs:3-14` のモジュール doc を実態に一致させ正確化する: 新アーム追加時に main.rs 側 match（`emit_report_now` / `emit_batch_entry`・`src/main.rs:275-289`）へも波及すること、`BatchSummary.results` が描画済み `serde_json::Value` を受け要約時点で typed な outcome は失われることと JSON interchange として凍結されている理由
- [ ] 中間 struct の非対称（dry-run 側トップレベル `clean` `src/report.rs:47` vs 実 run 側 `SplitReport.clean` の中 `:29`、dry-run 専用 `text_layer` と `run_entry_json` の None ハードコード `:242`、構築箇所 2 つ `src/main.rs:245`・`:527`）について doc comment で JSON 契約由来の理由を明記する（JSON 出力に現れる形は契約のため変更しない）
- [ ] `Batch*` 名の名前虚偽（単一実行でも `BatchFileOutcome` / `BatchDryRunOutcome` を使用）を doc comment またはリネームで解消する（リネームする場合は JSON キー名を不変とし、互換エイリアスを残さない）
- [ ] `tests/e2e/e2e_cli.rs` が無編集で全件パスする（出力 byte-identical の証明）
- [ ] `RUSTC_WRAPPER="" make ci` が全緑である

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
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] ドキュメント更新済み（README.md・CHANGELOG.md の更新要否を判定し、必要箇所を更新・不要ならその理由を本 PBI に記録）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳（2026-12-28-00-backlog-adversarial-review.md）のステータスを更新する
