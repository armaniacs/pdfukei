# PBI: 出力ページ計画（OutputPagePlan）を core に集約し splitter と preview の判断を単一化する

優先度: 実行順位7 / RICE 3.73（Reach 7 × Impact 2 × Conf 0.8 / Effort 3）
依存: PBI-23 完了後（preview と splitter の即時差分修正後に共通化するため）

## ユーザーストーリー

保守担当者・利用者として、分割判断から出力ページ・CropBox・redaction 対象を決める計画ロジックを一箇所に置き、preview と本体出力が常に同じページ計画を使うようにしてほしい。なぜなら現在は splitter と preview が同じ `SplitDecision` 分岐を別々に実装しており、`SplitDecision` に判断種別やスキップ条件が追加されるたびに両方の同期が必要で、preview と本体出力が食い違うリスクが残り続けるから。

## 背景（確認済み事実）

- `src/splitter.rs:363-523` の `split_pdf_bytes_with_cancel` ループが `SplitDecision` からページ辞書複製・CropBox 設定・`OutputPageLayout`・`RedactPageTarget` を直接構築している。
- `src/preview.rs:184-263` の `text_layer_summary_from_loaded` が同じ `SplitDecision` 分岐を独自実装して `output_sources` と `redact_targets` を作る（PBI-23 で条件差分は修正予定だが、実装重複自体は残る）。
- `SplitDecision` に判断種別やスキップ条件（Layer 2, `/Annots`, `--redact-hidden`, `--no-clean-pages` 等）が追加されるたびに両方の同期が必要。特に `layer2_replaces_page` や `page_has_non_empty_annots` の判定は splitter 側にのみ存在し、preview 側の redaction 対象判断と条件がずれやすい。

## ビジネス価値

- preview/本体判断の恒久的な一致
- 出力計画の単体テスト可能性
- redaction/layout 変更の波及削減

## BDD受け入れシナリオ

```gherkin
Scenario: splitter と preview が同一の出力ページ計画を得る
  Given SplitDecision と page_infos と SplitOptions を含む合成 PDF の分析結果がある
  When   splitter と preview がそれぞれ出力ページ計画を生成する
  Then   出力ページ順列・各ページの source_input_page・CropBox・rotation・redaction 対象（page_id / original_box / kept_box）が完全に一致する

Scenario: Layer2・redact-hidden・Annots・no-clean-pages の組み合わせで既存出力が変わらない
  Given /Annots 付きページ・見開きページ・単ページ混在の合成 PDF がある
  When   --redact-hidden・--no-clean-pages・Layer 2 の各組み合わせで分割・清書を実行する
  Then   出力 PDF のページ構成・CropBox・バイト同一性（既存の golden/parity 契約の範囲）がリファクタリング前後で変化しない
```

## 受け入れ基準

- [x] `SplitDecision`・ページ情報・`SplitOptions` から副作用なしで出力ページ計画を返す純粋関数/構造体（例: `PlannedOutput { source_index, output_page_number, crop_box, rotation, redaction }`）を core（`splitter.rs` または新モジュール）へ抽出する
- [x] `split_pdf_bytes_with_cancel` はその計画を適用するだけにし、出力ページ辞書・`OutputPageLayout`・redaction 対象の判断を重複実装しない
- [x] `preview::text_layer_summary_from_loaded` も同じ計画関数を使う
- [x] 既存の `SplitDecision` 5種（Split/Drop/LeftOnly/RightOnly/KeepSingle）および RTL 順序、overlap、Layer1/Layer2 スキップ、redaction の挙動を維持する
- [x] 計画関数の単体テストと、splitter/preview パリティの統合テストを追加する
- [x] `tests/load_analyze_parity.rs` / `tests/redact_hidden.rs` / `tests/e2e_cli.rs` / `make ci` がパス
- [x] `CHANGELOG.md` 更新（挙動変更なしのリファクタリングとして記載）

## テスト戦略（t_wadaスタイル）

### E2Eテスト

- `tests/e2e_cli.rs` の既存シナリオ（`--redact-hidden`、`--no-clean-pages`、RTL 等の組み合わせ）がリファクタリング前後で同一の終了コード・出力ページ構成・CropBox を示すことを確認する。

### 統合テスト

- `tests/load_analyze_parity.rs` / `tests/redact_hidden.rs` を拡張し、同じ合成 PDF とオプションで splitter の出力計画（出力ページ列・CropBox・redaction 対象）と preview の `text_layer_summary_from_loaded` 由来の計画が一致するパリティテストを追加する。
- Layer 2 有効/無効、`--redact-hidden`、`/Annots` の有無、`--no-clean-pages` の組み合わせをテーブル駆動で網羅する。

### 単体テスト

- `OutputPagePlan`（仮称）の純粋関数について、5 種の `SplitDecision`、RTL、overlap、Layer 2 スキップ、`/Annots`、redaction 対象有無の各入力に対する返り値を単体テストする。
- redaction 対象の `page_id`・`original_box`・`kept_box` が組み立て順や `split_frac` 既定値（0.5）で正しいことを確認する。

## 実装アプローチ

- **リファクタリング**: 既存の出力と計画を parity/golden テストで固定してから抽出する（characterization test を先に通す）。
- **Outside-In**: まず splitter と preview の計画パリティを検証する統合テストを追加し、現状で preview 側の条件差分（PBI-23 未適用なら redaction 条件、適用後なら重複）を可視化する。
- **Red-Green-Refactor**: 純粋な計画関数を core に抽出し、`split_pdf_bytes_with_cancel` と `text_layer_summary_from_loaded` の両方をそこへ委譲する。根本の挙動は変えない。
- `SplitDecision` の判断種別・スキップ条件（Layer 2, `/Annots`, `--redact-hidden`, `--no-clean-pages` 等）の分岐を計画関数に集約し、splitter 側は計画適用のみとする。

## 見積もり

3 SP

## 技術的考慮事項

- RTL と CropBox 順序: `SplitSpread` では `effective_rtl` に応じて `[right_box, left_box]` / `[left_box, right_box]` の順に並べる。`KeepLeftOnly`/`KeepRightOnly` では split_frac 既定値 0.5 を使い、RTL による左右の意味を混同しないこと。
- `redact_targets` の page_id/box: `RedactPageTarget { page_id, page_number, original_box: info.effective_box, kept_box }` の組み立てを計画関数で一元化する。`layer2_replaces_page` と `page_has_non_empty_annots` の判定条件を splitter 側と共有し、preview と一致させる。
- キャンセル検査は適用側に残す: `check_split_cancel(cancel)` を含むループ内キャンセルチェックは計画関数に混ぜず、呼び出し側（splitter の適用ループ）に残す。計画関数は副作用なしの純粋関数とする。
- preview は読み取り専用: `text_layer_summary_from_loaded` は `loaded.doc` を読み取り、redaction を適用する場合も複製または既存の `redact_pages` 経路を壊さずに計画を使う。preview 側で `doc` を書き換える副作用を増やさない。
- `OutputPageLayout` との変換: 計画構造体から `OutputPageLayout { output_page_number, source_input_page, crop_box, rotation }` への明示的な変換関数を用意し、出力ページ番号の採番（1始まり、`new_kids.len()` 相当）を単一化する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "SplitDecision\|OutputPageLayout\|RedactPageTarget\|layer2_replaces_page\|page_has_non_empty_annots" src/splitter.rs src/preview.rs
grep -n "fn text_layer_summary_from_loaded\|fn split_pdf_bytes_with_cancel" src/preview.rs src/splitter.rs
```

### 確認済み事実

- `src/splitter.rs:363-523` の `split_pdf_bytes_with_cancel` が `SplitDecision` の各分岐で `base_dict` 複製・`CropBox` 設定・`OutputPageLayout` push・`RedactPageTarget` 構築を行っている。
- `src/preview.rs:184-263` の `text_layer_summary_from_loaded` が独立に `output_sources` と `redact_targets` を構築している。
- splitter 側の redaction 対象判定は `options.redact_hidden && !layer2_replaces_page(&options.clean, out_num, page_has_annots)`、preview 側は `options.redact_hidden` のみで Layer 2 / `/Annots` 判定を持たない（PBI-23 で修正予定）。

### 実装手順

1. 既存の出力と計画を固定する parity/golden テスト（splitter vs preview、および既存 `tests/load_analyze_parity.rs` / `tests/redact_hidden.rs` / `tests/e2e_cli.rs`）を先に確認・補強する。
2. PBI-23 の差分取り込み後に、`OutputPagePlan` 相当の純粋関数/構造体を `splitter.rs` または新モジュールへ抽出する。
3. `split_pdf_bytes_with_cancel` を計画適用に書き換え、ページ辞書複製・CropBox 設定・`OutputPageLayout`・`RedactPageTarget` の判断を計画側へ寄せる。
4. `text_layer_summary_from_loaded` も同じ計画関数を使うよう書き換える。
5. 単体テスト・統合パリティテストを追加し、`CHANGELOG.md` に挙動変更なしのリファクタリングとして記載する。
6. `make ci`（fmt / clippy `-D warnings` / test / e2e）を通す。

### 落とし穴

- `new_kids.len()` を使った出力ページ番号の採番タイミングを計画と適用でずらさない。計画の `output_page_number` は 1 始まりで一意にする。
- `DropPage` の早期 `continue`（dropped_count/dropped_page_ids 更新）と `KeepLeftOnly`/`KeepRightOnly` の dropped_count 加算を計画側の集計と取り違えないこと。既存カウントの意味を維持する。
- preview 側の redaction は `redact_pages` で別ドキュメント複製に対して行われる。計画関数が `doc` を参照する場合（`/Annots` 判定等）は副作用のない読み取りに限定する。
- `base_dict` の inherited attribute 複製（MediaBox/Resources/Rotate）は splitter の適用責務として残す。計画関数に渡す入力に `page_has_annots` 等の事前計算値を含めるか、純粋判定に必要な情報を渡す設計にする。
- 挙動変更ゼロを厳守する。PBI-23 の修正範囲と本 PBI のリファクタリングを同一 PR に混ぜず、差分を分離する。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md` / 設計書・README の該当箇所）
