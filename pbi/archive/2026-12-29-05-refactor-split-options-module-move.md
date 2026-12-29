# PBI: `SplitOptions`（CLI/GUI 共有オプション SSOT 型）を splitter/options.rs へ純移動

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
CLI・GUI 両方のオプション型を改修する保守者として、`SplitOptions` を実行パイプラインから分離した `src/splitter/options.rs` に居住させたい、なぜなら オプション型の改修（GUI DTO・値域）と実行改修が同一ファイルで交差してコンフリクト面を常に持ち、2026-12-28 ラウンドで cli.rs と main.rs/batch.rs の隣接がバッチ回送を招いたのと同型の運用コストが続いているから

## 優先度
- 台帳: PBI 05（RICE 3.0: R3 I1 C1.0 E1 / 出所: SoC レビュー テーマ3）
- 依存関係: なし（実行順 5・バッチ B2）。ただし **PBI 11 が本 PBI に依存**（options.rs の土台で schema SSOT 化・`build_split_options` 構造体化を実施）。PBI 09 も splitter.rs が重複するため本 PBI を先に実施（チェーン A: 05 → 11）
- 分類: refactor（byte-identical・純移動 + re-export）

## 背景（レビュー確定事項・2026-12-29 実測）
- `SplitOptions` は CLI/GUI が共有するオプション境界型（SSOT）なのに、実行パイプライン（`load_and_analyze`・`plan_output_pages`・`materialize_planned_pages` / `apply_post_plan_stages` / `finalize_split_document`・PDF 継承解決・IO 縁辺）と同一ファイル `src/splitter.rs` に住んでいる
- 消費者: `src/output_policy.rs:16`（`build_split_options` の投影先）・`gui/src-tauri/src/dto.rs:18`（`GuiSplitOptions` の変換先）・`src/pipeline.rs:33`・`src/ocr/mod.rs:23`・`src/preview/render.rs:13`・`src/preview/inspect.rs:8`・`src/cli.rs:17`
- `src/splitter.rs:25-178` が SplitOptions 群で自己完結（約 160 行）: struct 本体 :27・`Default` 実装 :54・`resolved_direction_mode` :126・`validate` :145・`to_detector_config` :165
- PBI-07（2026-12-27-07）は後半 3 ステージ分離が主題で、Options 群の居住地は未処理
- `splitter.rs` 本番 973 行（`mod tests` は :975 から）は行数トリガー（1,100 行）に接近中
- `OutputPageLayout`（:182）・`SplitReport`（:195）は実行計画・結果と一体の型であり、本ファイルに残す（最小案は SplitOptions のみの移動）
- `src/lib.rs:8` のモジュール doc「[`splitter`]: Inheritance resolution and lossless `CropBox` rewriting via `lopdf`」と型の所在の整合を doc 1 行で追記する

## ビジネス価値
- オプション型の改修（GUI DTO・値域）と実行改修が別ファイルになり、並行 PR のコンフリクト面が解消される（測定方法: 本 PBI 完了後のオプション系・実行系 PR が `splitter.rs` と `options.rs` の別ファイルを触ることの確認）
- `splitter.rs` 本番が約 800 行に減り、行数トリガー（1,100 行）到達が先送りされる（測定方法: 移動後の `mod tests` 開始行の実測・1,100 行未達の記録）
- 「CLI/GUI 共有オプション型の所在」が視認可能になり、PBI 11（schema SSOT 化）の土台ができる（測定方法: `pdfukei::splitter::options::SplitOptions` パスの解決と既存パスの互換維持）

## BDD受け入れシナリオ

```gherkin
Scenario: 型パスの互換が維持される
  Given 既存の消費者（output_policy・gui dto・pipeline・ocr・preview・cli）が crate::splitter::SplitOptions / pdfukei::splitter::SplitOptions を import している
  When SplitOptions 群を src/splitter/options.rs へ純移動し splitter.rs から pub use する
  Then 消費者側の import 行は 1 行も変更されずにコンパイルとテストが通る
  And 新パス pdfukei::splitter::options::SplitOptions も解決される

Scenario: 分割挙動は byte-identical である
  Given /Rotate 0/90/180/270 の表示分割と --rtl 順序のテスト・CLI E2E golden が既存挙動を pin している
  When SplitOptions 群を純移動する
  Then 出力 PDF バイト・SplitReport の内容・エラー文言は 1 バイトも変わらない

Scenario: オプション改修と実行改修のファイルが分離される
  Given SplitOptions 群が src/splitter/options.rs に居住している
  When オプション型のみを改修する変更と実行パイプラインのみを改修する変更が同時に出る
  Then 両者は異なるファイルを触り splitter.rs でのコンフリクトが発生しない
```

## 受け入れ基準
- [x] `src/splitter/options.rs` が新設され、`SplitOptions` 群（struct + `Default` + `validate` + `resolved_direction_mode` + `to_detector_config`、src/splitter.rs:25-178）が純移動されている → コミット `6b27c4c`。options.rs を新設（169 行）し旧 splitter.rs:25-178 の SplitOptions 群（struct + `Default` + `direction_mode_fingerprint_code` + `fingerprint` + `resolved_direction_mode` + `validate` + `to_detector_config`）を純移動。`git show HEAD:src/splitter.rs` の 25-178 行目と移動区画の diff で完全一致（逐語移動）を確認
- [x] `splitter.rs` から `pub use options::{SplitOptions, ...};` で互換維持され、既存消費者（output_policy.rs:16・gui dto.rs:18・pipeline.rs:33・ocr/mod.rs:23・preview・cli.rs:17）の import が無変更で通る → splitter.rs 先頭に `pub mod options;` + `pub use options::SplitOptions;` を配置し不要 import 除去・detector import 再編。既存の `crate::splitter::SplitOptions` / `pdfukei::splitter::SplitOptions` パス不変・新パスも解決可能（既存消費者は import 無変更で全体 `make ci` 1,001/1,001 passed）
- [x] `OutputPageLayout`（:182）と `SplitReport`（:195）は `splitter.rs` に残る → 残置を確認（最小案どおり）
- [x] `lib.rs` の splitter モジュール doc に options.rs への所在追記（1 行）がある → ``Shared CLI/GUI options live in [`splitter::options::SplitOptions`].`` を追記
- [x] 出力 PDF バイト・CLI/JSON 契約・エラー文言・ログ文言が byte-identical（golden 無変更で green） → 逐語移動（diff 完全一致）+ golden 無変更で green（全体 `make ci` 1,001/1,001 passed・EXIT=0）
- [x] 移動後の `splitter.rs` 本番が約 800 行になり、行数トリガー（1,100 行）に未到達である → 本番 973 → 822 行（1,100 未到達）
- [x] 既存テストの削減・緩和がない（実施前後のテスト件数を記録） → splitter.rs の mod tests（現 823 行〜）は 1 行も変更せず。テスト 12 passed（before 12 = after 12）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み・EXIT=0）。`make e2e-app` も GUI E2E passed（EXIT=0）

## テスト戦略
- **parity/golden を先に pin してからリファクタする**: 変更前に既存全テストの green と golden 定数（CLI E2E golden・report golden）をベースライン記録する。純移動のため新規テストは原則不要で、移動の正しさは既存スイートで検証する
- **単体**: `src/geometry.rs` のテスト＋`SplitOptions` 付随の既存 unit テスト（validate・resolved_direction_mode・to_detector_config）が移動先 options.rs でそのまま通ること。移動に伴うテストコード自体の修正は最小（同じ crate 内 path 変更のみ・既存 assert の削減・緩和禁止）
- **統合/guard**: /Rotate 0/90/180/270 と `--rtl` の結合テスト、`tests/guards/architecture_guard.rs`（無劣化・ピュア Rust・CLI/GUI ロジック共有）が無変更で green。任意として architecture_guard に「SplitOptions は splitter::options に居住」の 1 assert を追加し所在を pin してもよい
- **byte-identical の検証方法**: golden 定数の無変更 + `make ci` 全緑。移動前後で `git diff --stat` が「splitter.rs 減・options.rs 増・lib.rs doc 1 行・splitter.rs の use/pub use 数行」に収束していることを確認する

## 見積もり
- 1 SP（約 160 行の自己完結区画の純移動 + re-export。依存追加・設計判断なし）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（型パス互換）= `pub use` により既存の `crate::splitter::SplitOptions` / `pdfukei::splitter::SplitOptions` パス不変・新パスも解決・消費者 import 無変更で通る・シナリオ 2（byte-identical）= 旧 25-178 行目との diff 完全一致（逐語移動）+ golden 無変更 + 全体 make ci 全緑・シナリオ 3（オプション改修と実行改修のファイル分離）= SplitOptions 群（169 行）が `options.rs` に居住し実行パイプライン（splitter.rs）と別ファイルに分離
- [x] 受け入れ基準をすべて満たす（上記 evidence・下記実装記録参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → テスト 12 passed（before 12 = after 12）・mod tests は 1 行も変更せず。ラウンド全体は 969 → 1,001 passed（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed・EXIT=0。`make e2e-app` GUI E2E passed・EXIT=0（いずれも 2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・内部 refactor でユーザー向け変更がなければ判断を記録） → `src/lib.rs` に splitter モジュール doc 1 行追記。byte-identical の内部 refactor でユーザー向け変更なし → README.md・CHANGELOG.md は更新なしと判断（下記実装記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- コミット: `6b27c4c`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- 移動内容: `src/splitter/options.rs` を新設（169 行）し SplitOptions 群（struct + `Default` + `direction_mode_fingerprint_code` + `fingerprint` + `resolved_direction_mode` + `validate` + `to_detector_config`・旧 splitter.rs:25-178）を純移動。splitter.rs はブロック削除（−161 行）+ 先頭に `pub mod options;` + `pub use options::SplitOptions;` + 不要 import 除去 + detector import 再編
- byte-identical 検証: `git show HEAD:src/splitter.rs` の 25-178 行目と options.rs の移動区画を diff → 完全一致（逐語移動）。`pub use` により既存の `crate::splitter::SplitOptions` / `pdfukei::splitter::SplitOptions` パス不変・新パスも解決可能
- テスト無変更: splitter.rs の mod tests（現 823 行〜）は 1 行も変更せず。options.rs の item 参照は `#[cfg(test)] use`（PageOverride・SplitAxisMode・Sha256/Digest）で解決。テスト 12 passed（before 12 = after 12・削減緩和なし）
- 残留配置: `OutputPageLayout`・`SplitReport` は splitter.rs に残置（最小案どおり）。splitter.rs 本番 973 → 822 行（行数トリガー 1,100 未到達）
- lib.rs: 本 PBI の splitter モジュール doc 1 行追記（``Shared CLI/GUI options live in [`splitter::options::SplitOptions`].``）。同ファイルの後続 PBI 07 分（`pub(crate) mod render_session;` 登録）は render_session コミットに帰属
- ドキュメント判断: byte-identical の内部 refactor でユーザー向け変更なし → README.md・CHANGELOG.md は更新なし
