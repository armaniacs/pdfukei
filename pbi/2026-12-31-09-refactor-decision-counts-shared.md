# PBI: 判定件数集計を `DecisionCounts` に共有化する

> ステータス: **READY**（2026-12-31 作成・未着手）
> 種別: **refactor** / 実行順: **2** / 依頼元: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)（候補 8）

## ユーザーストーリー
CLI と GUI を使う利用者として、dry-run 検査（`inspect` / GUI プレビュー）と実際の分割（`split` / バッチ処理）が返す `split_count` / `dropped_count` / `output_pages` が、判定種別の追加・変更後も常に完全一致してほしい。なぜなら、dry-run の件数と実分割の結果が静かにずれると、出力ページ数の見積もりや削除ページの確認を誤るから。
また、保守担当者として、新しい `SplitDecision` バリアントを追加したときに、片方の集計だけが取りこぼす状態をコンパイルエラーで防ぎたい。

## ビジネス価値
- 判定の集計ルールが `src/detector/decision.rs` の網羅 `match` 1 箇所に集約され、新バリアント追加時に `inspect` 側が黙って取りこぼすサイレント不整合をコンパイル時に検出できる（現状は `inspect.rs` の非網羅 `matches!` で検出不能）
- dry-run と実分割の件数一致（既存パリティ契約）が、二重実装の偶然ではなく構造的に保たれるようになる
- CLI JSON・レポート出力・GUI 表示の値と契約は一切変わらないため、ユーザー影響ゼロのまま内部品質と将来の拡張安全性が上がる

## 優先度
- 実行順: 2 / 15（ラウンド台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)）
- RICE スコア: **12.0**（Reach=6 / Impact=2 / Confidence=1.0 / Effort=1 SP）
- 依存関係: PBI 08（[2026-12-31-08-refactor-split-decision-meta-ssot.md](2026-12-31-08-refactor-split-decision-meta-ssot.md)）完了後。両 PBI が `src/detector/decision.rs` を変更するため直列。PBI 08 の `SplitDecision` meta SSOT 表と同じファイルに `DecisionCounts` を追加する。並列バッチ B2 内では PBI 14 / 19 / 20 とファイル非重複

## 背景（現状と file:line）
判定件数（分割数・削除数・出力ページ数）の集計が 2 箇所に二重実装されている。

- **dry-run 検査側（非網羅 `matches!`）**: `src/preview/inspect.rs:106-175` の `inspection_from_loaded`
  - `split_count` は `det.decision.should_split()` で加算（`:119-122`）
  - `dropped_count` は `matches!(det.decision, SplitDecision::DropPage(_) | SplitDecision::KeepLeftOnly(_) | SplitDecision::KeepRightOnly(_) | SplitDecision::KeepTopOnly(_) | SplitDecision::KeepBottomOnly(_))` の非網羅 `matches!` で加算（`:123-132`）
  - `output_pages` は `det.decision.output_page_count()` の合計（`:133`）
  - 新 `SplitDecision` バリアントを追加しても `matches!` はコンパイルエラーにならず、`dropped_count` から静かに漏れる
- **実分割側（網羅 `match`）**: `src/splitter.rs:421-538` の `materialize_planned_pages`
  - `SplitDecision::DropPage(_)` は早期分岐で `dropped_count += 1`（`:439-442`）
  - 残りの判定は網羅 `match`（`:473-485`）で `SplitSpread | SplitVerticalSpread` → `split_count += 1`、`KeepLeftOnly | KeepRightOnly | KeepTopOnly | KeepBottomOnly` → `dropped_count += 1`、`KeepSingle` → なし、`DropPage` → `unreachable!`
  - 集計結果は `MaterializedSplit`（`:403-410`）→ `SplitReport`（`src/splitter.rs:44-55`, `finalize_split_document` `:624-635`）へ流れる
- **出力ページ数の定義**: `SplitDecision::output_page_count`（`src/detector/decision.rs:98-108`）が 0/1/2 を網羅 `match` で返しており、両経路が利用済み
- **一致契約の既存 pin**: `tests/guards/load_analyze_parity.rs:180-212` の `dry_run_and_split_decisions_agree` が `inspection.split_count / dropped_count / output_pages` と `report.*` の一致を検証
- **JSON / レポート pin**: CLI dry-run の JSON ゴールデンが `tests/e2e/e2e_cli.rs:2662-2745` 付近にあり、`split_count` / `dropped_count` / `output_pages` のキー順・値を固定。`PdfInspection` は `InspectionDto`（`src/preview/dto.rs:88-125`）で camelCase に変換され、`src/preview/tests.rs:74-75` が `split_count` / `dropped_count` を確認
- **公開面**: `src/detector/mod.rs:15-17` が `decision` の公開型を re-export している

## BDD受け入れシナリオ

```gherkin
Scenario: 既存構造の値と JSON 契約が不変のまま集計が共有化される
  Given dry-run 検査と実分割は同じ判定列から split_count / dropped_count / output_pages を算出している
  When 集計を decision.rs の網羅 match を持つ DecisionCounts に集約し、inspect と splitter の両方がそれを参照する
  Then dry-run の split_count / dropped_count / output_pages は従来と完全同一の値になる
  And Inspect の JSON キー順（split_count / dropped_count / output_pages）と CLI ゴールデン JSON・レポート値は変わらない

Scenario: 新しい判定バリアントを追加すると集計側がコンパイルエラーになる
  Given DecisionCounts の集計は SplitDecision の全バリアントを列挙する網羅 match で書かれている
  And inspect.rs の判定集計は非網羅 matches! を持たない
  When SplitDecision に新しいバリアントを追加し、集計側を更新しないままビルドする
  Then DecisionCounts の網羅 match が E0004（非網羅パターン）でコンパイル失敗する
  And inspect.rs 側で静かに取りこぼすことはない

Scenario: 半ページ維持とページ削除の件数定義が両経路で一致する
  Given 入力に KeepLeftOnly / KeepRightOnly / KeepTopOnly / KeepBottomOnly / DropPage が混在する PDF がある
  When inspect と split を同じオプションで実行する
  Then 両方の dropped_count は半ページ維持・ページ削除の判定数を合算した同数になる
  And 両方の output_pages は output_page_count の合計（0/1/2）と一致し、split_count は分割判定数と一致する
```

## 受け入れ基準
- [ ] `src/detector/decision.rs` に `DecisionCounts`（`split_count` / `dropped_count` / `output_pages` を保持）と、判定列から集計する `DecisionCounts::from_decisions`（または同等の網羅 `match` 集計入口）が追加され、`SplitDecision` の全バリアントを明示列挙する網羅 `match` で件数を算出する
- [ ] 集計は `should_split()`・`output_page_count()` を再利用し、`dropped_count` の対象（`DropPage` / `KeepLeftOnly` / `KeepRightOnly` / `KeepTopOnly` / `KeepBottomOnly`）の定義を単一箇所に持つ。`src/detector/mod.rs` の公開 re-export に `DecisionCounts` を追加する（必要なら `pub(crate)` でよいが、公開面の選択をテストで固定する）
- [ ] `src/preview/inspect.rs` の `inspection_from_loaded` は非網羅 `matches!` による判定列挙を削除し、`DecisionCounts` から `split_count` / `dropped_count` / `output_pages` を取得する
- [ ] `src/splitter.rs` の `materialize_planned_pages` は判定種別ごとの `split_count` / `dropped_count` の手書き集計を廃止し、`DecisionCounts`（共有集計）を利用する。`dropped_page_ids`・`DropPage` の早期処理・`AllPagesDropped` 判定・`unreachable!` 相当の挙動と誤差は変えない
- [ ] 既存の `tests/guards/load_analyze_parity.rs::dry_run_and_split_decisions_agree`、`tests/e2e/e2e_cli.rs` のゴールデン JSON、`src/preview/tests.rs` が無変更で通る（JSON キー順・値・レポート値不変）
- [ ] 新規単体テストが `DecisionCounts` について全バリアント網羅の集計結果（`DropPage` = output 0 / dropped 1、`Split*` = split 1 / output 2、`Keep*Only` = dropped 1 / output 1、`KeepSingle` = output 1）を pin し、半ページ系と `DropPage` の混在ケースでも `inspect` と `split` の件数一致を確認する
- [ ] 負の検証として、`SplitDecision` にダミーバリアントを一時追加すると集計側（`decision.rs`）が E0004 でコンパイル失敗することを確認し、元へ復元する（手順を実装結果メモに記録）
- [ ] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略（t_wadaスタイル）
現行契約を pin してから共有化し、出力・JSON・レポートが不変であることを確認する。

### 単体テスト
- `src/detector/decision.rs` のテストモジュールに `DecisionCounts::from_decisions` の全バリアント pin を追加する（長さ節点：`KeepSingle` / `SplitSpread` / `KeepLeftOnly` / `KeepRightOnly` / `DropPage` / `SplitVerticalSpread` / `KeepTopOnly` / `KeepBottomOnly` を最低 1 件ずつ、半ページ系と `DropPage` の混在列）。
- `SplitDecision::output_page_count`（`decision.rs:98-108`）の既存 doctest と整合することを確認する。件数定義の説明を doc コメントに明記する。
- `src/preview/tests.rs` の `split_count` / `dropped_count` JSON 確認（`:74-75`）を維持する。`PdfInspection` の構造・シリアライズは変えない。

### 統合テスト / Guard
- `tests/guards/load_analyze_parity.rs:180-212` の `dry_run_and_split_decisions_agree` を無変更で通す。必要なら同ファイルに「半ページ維持・ページ削除を含む PDF で `inspection.dropped_count == report.dropped_count` かつ `output_pages` 一致」を追加してもよいが、既存 fixture の golden を壊さない。
- `tests/e2e/e2e_cli.rs:2662-2745` 付近の `GOLDEN_*_JSON`（single / dry-run / batch）が無変更で通ることを確認する。これが CLI JSON のキー順・値の回帰ネットになる。
- 負の検証: `SplitDecision` へ一時的にダミーバリアントを追加して `cargo check` が `DecisionCounts` の網羅 match で失敗すること（E0004）。確認後は完全に revert し、差分に残さない。

## 実装アプローチ
Outside-In: 既存の dry-run ↔ 実分割パリティと CLI JSON ゴールデンを pin したまま、集計ロジックを `decision.rs` へ寄せる。

1. **Red（pin 確認）**: 現行の `inspect` / `splitter` の件数と既存テスト（`load_analyze_parity.rs`、`src/preview/tests.rs`、CLI ゴールデン）を実行し、基準状態を確認する。`DecisionCounts::from_decisions` の全バリアント pin テストを先に書く（未実装で Red）。
2. **Green（共有集計）**: `src/detector/decision.rs` に `DecisionCounts`（`Debug, Clone, Copy, Default, PartialEq, Eq` 等）と `from_decisions` を追加。`SplitDecision` の全 8 バリアントを網羅 `match`（`SplitSpread | SplitVerticalSpread` → split+1・output+2、`KeepSingle` → output+1、`KeepLeftOnly | KeepRightOnly | KeepTopOnly | KeepBottomOnly` → dropped+1・output+1、`DropPage` → dropped+1、output 0）で集計する。`should_split` / `output_page_count` の挙動と一致させる。`src/detector/mod.rs` で re-export。
3. **Green（inspect 置換）**: `inspection_from_loaded`（`src/preview/inspect.rs:106-175`）の `split_count` / `dropped_count` / `output_pages` の手書き集計と非網羅 `matches!` を削除し、`DecisionCounts::from_decisions(analysis.detections.iter().map(|d| &d.decision))` から値を受け取る。`PageInspection` 生成ループの他フィールドと出力順は変えない。
4. **Green（splitter 置換）**: `materialize_planned_pages`（`src/splitter.rs:421-538`）の判定種別カウントを `DecisionCounts` 由来に置き換える。`DropPage` の早期 `continue`（`dropped_page_ids` 収集・ページ辞書処理）は維持し、`split_count` / `dropped_count` の加算箇所は集計結果の代入に一本化する。`Match` 内の `unreachable!` は早期分岐と整合する形で残すか除去するかを実装時に決め、挙動（`DropPage` はページ出力なし）をテストで固定する。`MaterializedSplit` と `SplitReport` のフィールド・値は不変。
5. **Refactor / 検証**: `SplitDecision` にダミーバリアントを追加して E0004 を確認後 revert。`RUSTC_WRAPPER="" make ci` を実行し、既存 parity・CLI ゴールデン・全テストが緑であることを確認する。`decision.rs` の PBI 08 変更（meta 表）と競合しないよう、関数追加は既存表の定義ブロック外に置く。

## 見積もり
1.0 SP（RICE 表の Effort=1。`DecisionCounts` 追加と 2 呼び出し点の置換のみで、外部契約の変更を伴わない）

## 技術的考慮事項
- **値・契約の不変性**: `split_count` / `dropped_count` / `output_pages` の CLI JSON（`src/report.rs` の出力）、GUI `InspectionDto` / `PdfInspection` のシリアライズ（`src/preview/dto.rs:88-125`）、`SplitReport`（`src/splitter.rs:44-55`）、CLI ログ・レポート値は一切変更しない。`serde_json` のキー順は構造体定義順で決まるため、構造体フィールドの追加・並べ替え・改名をしない。
- **非網羅 `matches!` の除去**: `src/preview/inspect.rs:123-132` の `matches!` を残してはならない。残すと本 PBI の目的（新バリアント追加時に集計漏れをコンパイル時に検出）が達成されない。`SplitDecision` の判定列挙を集計目的で再発明しない。
- **既存 e2e parity 維持**: `tests/guards/load_analyze_parity.rs` の `dry_run_and_split_decisions_agree`、`tests/e2e/e2e_cli.rs` のゴールデン JSON（`:2662-2745` 付近）、`src/preview/tests.rs` の JSON テストを無変更で通す。ゴールデン JSON の更新は禁止。
- **依存 PBI 08**: PBI 08 が `src/detector/decision.rs` の `action_code` / `action_label` / `log_detail` / `reason_code` / `reason_text` を `meta()` に集約する。本 PBI は同じファイルへ `DecisionCounts` を追加するため、08 完了後に着手し、08 の `meta` 表を壊さないこと。08 と 09 を同一ブランチで同時編集しない（バッチ B2 では 08 完了後に 09 を実行）。
- **splitter の早期 `DropPage` 処理**: `materialize_planned_pages` は `DropPage` をページ辞書構築前に `continue` している（`src/splitter.rs:439-442`）。この制御フローを維持したうえでカウントだけ共有化する。`output_pages` は従来どおり `new_kids.len()`（`:521`）だが、`DecisionCounts` の `output_pages` 合計と一致することをテストで pin する（DropPage は 0、他は 1/2）。
- **公開 API**: `DecisionCounts` を `src/detector/mod.rs` で公開するか `pub(crate)` にするかは実装時に選ぶが、`inspect`（crate 内）と `splitter`（crate 内）から利用でき、将来の外部利用・テストで使える形にする。既存の `SplitDecision` / `PageDetection` の公開 API と doc は変更しない。
- **性能**: 判定列の走査が 1 回増える程度。`inspect` はページごとに既に走査しており、`SplitDecision` の参照走査は軽量。追加依存なし。

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-31）
行番号はレビュー時点の実測。実装時にはズレるため、必ず関数名で実コードを再確認すること。

- **`src/preview/inspect.rs`**
  - `PdfInspection`（`:43-52`）: `split_count` / `dropped_count` / `output_pages` を保持。
  - `inspection_from_loaded`（`:106-175`）: `:108-110` で 3 カウンタ初期化、`:119-122` で `should_split` 加算、`:123-132` が非網羅 `matches!` による `dropped_count` 加算、`:133` が `output_page_count` 加算。`:163-174` で `PdfInspection` を構築。
  - 注意: `should_split` は `PageInspection.should_split` にも使われる（`:119`, `:143`）。集計用と表示用を同じ意味で維持すること。
- **`src/splitter.rs`**
  - `SplitReport`（`:44-55`）: `split_count` / `dropped_count` / `output_pages` の公開フィールド。
  - `MaterializedSplit`（`:403-410`）: `output_pages` / `split_count` / `dropped_count` など。
  - `materialize_planned_pages`（`:421-538`）: `:431-432` カウンタ初期化、`:439-442` `DropPage` 早期分岐、`:473-485` 網羅 `match` で `split_count` / `dropped_count` 加算（`DropPage` は `unreachable!`）、`:521` `output_pages = new_kids.len()`、`:530-537` 返却。
  - `finalize_split_document`（`:604-636`）: `materialized` のカウンタを `SplitReport` へそのまま移す（`:626-628`）。
- **`src/detector/decision.rs`**
  - `SplitDecision`（`:61-71`）: 全 8 バリアント（`KeepSingle` / `SplitSpread` / `KeepLeftOnly` / `KeepRightOnly` / `DropPage` / `SplitVerticalSpread` / `KeepTopOnly` / `KeepBottomOnly`）。
  - `should_split`（`:74-77`）、`axis`（`:79-87`）、`output_page_count`（`:98-108`）、`action_code`（`:110-122`）、`action_label`（`:124-136`）、`log_detail`（`:138-217`）、`reason_code`（`:219-248`）、`reason_text`（`:250-339`）。PBI 08 はこのうち 5 メソッドを `meta()` へ集約するが、本 PBI は `output_page_count` / `should_split` の既存挙動を利用するだけで変更しない。
  - `PageDetection`（`:342-364`）。
- **`src/detector/mod.rs`**: `:15-17` の `pub use decision::{ ... }` に `DecisionCounts` を追加する。
- **既存パリティ / ゴールデン**
  - `tests/guards/load_analyze_parity.rs:180-212` `dry_run_and_split_decisions_agree`: `inspection` と `report` の 4 カウンタ一致を検証（`:187-190`）。
  - `tests/e2e/e2e_cli.rs:2662-2745`: `GOLDEN_SINGLE_RUN_JSON` / `GOLDEN_SINGLE_DRY_RUN_JSON` / `GOLDEN_BATCH_*_JSON` に `split_count` / `dropped_count` / `output_pages` が固定文字列で入っている。
  - `src/preview/tests.rs:74-75`: `split_count` / `dropped_count` の JSON 値を確認。

### 実装手順
1. PBI 08 が完了し `src/detector/decision.rs` に `meta()` 表が入っていることを確認する（未完了なら着手しない）。
2. 既存の `dry_run_and_split_decisions_agree`、`src/preview/tests.rs`、CLI ゴールデンテストを実行して基準を確認する。
3. `DecisionCounts` と `DecisionCounts::from_decisions` を `decision.rs` に追加し、全 8 バリアント網羅の単体テストを書く（Red → Green）。
4. `inspect.rs` の 3 カウンタ集計を `DecisionCounts` に置換し、非網羅 `matches!` を削除する。
5. `splitter.rs` の `materialize_planned_pages` の `split_count` / `dropped_count` 加算を `DecisionCounts` に置換する。`DropPage` の早期 `continue` と `dropped_page_ids` 収集は残す。
6. ダミーバリアント追加で E0004 を確認 → revert。`RUSTC_WRAPPER="" make ci` を実行する。

### 落とし穴
- `inspect.rs` の `matches!` を別の形（例: `!matches!(..., KeepSingle | SplitSpread | SplitVerticalSpread)` のような除外形）で残すと網羅性は得られない。`DecisionCounts` 側の網羅 `match` へ一本化すること。
- `decision.rs` の既存件数定義: `DropPage` は `output_page_count` が 0 だが `dropped_count` にも数える。半ページ維持（`Keep*Only`）は `output_pages` 1 かつ `dropped_count` 1。この非対称な定義を両経路で揃えること。
- `splitter.rs` の `output_pages` は実際に生成したページ数（`new_kids.len()`）で、`DecisionCounts.output_pages` は `output_page_count` 合計。実装では一方を他方に無理に置き換えず、両者が一致することをテストで確認する。`MaterializedSplit.output_pages` は戻り値契約・レポート値なので変更しない。
- PBI 08 と `decision.rs` を共有する。08 の編集途中のツリーで 09 を開始しない。`meta()` の表や既存メソッドのシグネチャを壊さない。
- 追加したテストは既存の金メッキ（`tests/e2e/e2e_cli.rs` のゴールデン文字列）を更新してはならない。もし差分が必要なら実装ミスを疑う。
- `PdfInspection` / `InspectionDto` / `SplitReport` の構造体フィールド順・型・名前は変更しない（JSON キー順・IPC 契約不変）。

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 負の検証（`SplitDecision` ダミー追加で E0004）を実施し、実装結果メモに記録した
- [ ] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する
