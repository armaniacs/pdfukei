# PBI: preview の text-layer 要約で Layer 2 置換ページの redaction 条件を splitter と一致させる

優先度: 実行順位4 / RICE 11.40（Reach 6 × Impact 2 × Conf 0.95 / Effort 1）
依存: なし（並列可）

## ユーザーストーリー

GUI/CLI の検査利用者として、`inspect_pdf_file_with_text_layer` のテキスト層要約が実際の分割・清書結果と同じ redaction/スキップ判断を使ってほしい。なぜなら現在の `text_layer_summary_from_loaded` は `--redact-hidden` 指定時に Layer 2 置換を考慮せず redaction を試み、実際の分割とは異なる判断（余分な処理や `None` 化）をし得るから。

## ビジネス価値

- preview の text-layer 要約と本体出力（`split_pdf_bytes`）の判断が一致し、`--redact-hidden --whiten` 併用時などに検査だけが予期せず失敗するのを防ぐ。
- redaction 対象の判定条件が単一の共通ロジックになり、将来スキップ条件（`--no-clean-pages` や `/Annots` 以外）を追加した際の preview/splitter 間の drift を防ぐ。
- 測定方法: Layer 2 有効＋`--redact-hidden` の合成 PDF で、preview の text-layer 要約と本体分割出力のページ数・テキスト層検出が一致すること。

## 背景（確認済み事実）

- `src/splitter.rs:363-523` の分割ループは `SplitDecision` から出力ページと `RedactPageTarget` を構築する。
- `src/splitter.rs:401-405` で `redact_hidden && clean.is_layer2_enabled()` の場合に `/Annots` を確認し、`src/splitter.rs:466`・`src/splitter.rs:495` で `layer2_replaces_page(&options.clean, out_num, page_has_annots)` が true のページは Step 2 redaction 対象から外す。`src/splitter.rs:621-629` に `layer2_replaces_page` がある（`!is_layer2_enabled() || page_has_annots` なら false、出力ページ番号の `page_overrides` が `no_clean` または `PageCleanModeOverride::Off` なら false、それ以外は true）。
- 一方 `src/preview.rs:184-263` の `text_layer_summary_from_loaded` は同じ `SplitDecision` 分岐を独自実装しており、`src/preview.rs:203-216`（`KeepLeftOnly`）・`src/preview.rs:220-232`（`KeepRightOnly`）は `options.redact_hidden` なら Layer 2 置換を考慮せず無条件に `RedactPageTarget` を追加し、`src/preview.rs:243-247` で `redact_pages` を実行する。
- そのため同じ入力でも preview の text-layer 要約側だけ余分な redaction を行い、結果が `None` になったり実際の分割と異なる判断になる可能性がある。

## BDD受け入れシナリオ

```gherkin
Scenario: Layer 2 有効 + --redact-hidden で preview が redaction をスキップし本体と一致する
  Given 画像のみのページを含む合成 PDF がある（Layer 2 置換対象で /Annots なし）
  And   --redact-hidden と Layer 2 を有効にするオプションを指定する
  When  inspect_pdf_bytes_with_text_layer と split_pdf_bytes を同じ入力・オプションで実行する
  Then  preview の text_layer は None ではなく Some の要約を返す
  And   出力ページ数・テキスト層有無が本体出力と一致する

Scenario: Layer 2 無効なら従来どおり redaction 対象（既存挙動維持）
  Given KeepLeftOnly / KeepRightOnly になるページを含む合成 PDF がある
  And   --redact-hidden を指定し Layer 2 は無効にする
  When  inspect_pdf_bytes_with_text_layer を実行する
  Then  text_layer_summary_from_loaded は従来どおり redaction を実行する
  And   既存の text-layer 要約結果が変わらない

Scenario: /Annots 付きスキップページでは既存どおり redaction と保護が維持される
  Given Layer 2 有効ページに非空の /Annots がある、または --no-clean-pages や --clean-mode-pages P:off で Layer 2 置換をスキップするページがある
  When  --redact-hidden と Layer 2 有効で preview と本体出力を実行する
  Then  layer2_replaces_page は false を返し、preview はそのページの redaction を実行する
  And   本体出力と判断が一致する
```

## 受け入れ基準

- [x] `preview::text_layer_summary_from_loaded` の redaction 対象条件が splitter と同じ判定（`layer2_replaces_page` 相当、`/Annots` 確認と出力ページ番号基準の `page_overrides` 判定を含む）になる
- [x] 判定ロジックは可能な限り共通化する（または少なくとも条件重複をなくし、片方変更で drift しない構造にする）
- [x] Layer 2 有効時の preview 回帰テストを合成 PDF で追加し、同じ入力に対する本体出力と text-layer 要約の整合を固定する
- [x] 既存の `tests/load_analyze_parity.rs` / `tests/redact_hidden.rs` / `tests/clean_layer2.rs` / `make ci` がパスする
- [x] `CHANGELOG.md` に修正を記載する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成 PDF に対し、`--redact-hidden` と Layer 2（`--whiten` など）を併用した split 実行と preview の text-layer 要約が同じページ構成・テキスト層有無になることを確認する。必要なら CLI 統合テストで `inspect` 経路の JSON 出力も確認する。

### 統合テスト
- `tests/load_analyze_parity.rs` または `tests/clean_layer2.rs` に、Layer 2 有効・`/Annots` なし・`--redact-hidden` の合成 PDF を追加し、`inspect_pdf_bytes_with_text_layer` が `Some(...)` を返し、`split_pdf_bytes` の出力とページ数・テキスト層検出が一致することを固定する。
- `/Annots` あり、`--no-clean-pages`、`--clean-mode-pages P:off` の各ケースで `layer2_replaces_page` が false になり、preview が redaction をスキップしないことを確認する。

### 単体テスト
- 共通化した判定ヘルパー（`layer2_replaces_page` 相当）の単体テストで、Layer 2 無効・`/Annots` あり・`no_clean`・`PageCleanModeOverride::Off`・通常置換ページの各分岐を検証する。
- `src/preview.rs` の既存 `combined_inspect_matches_inspect_plus_split_for_text_and_scanned_pdfs` 等が引き続きパスすることを確認する。

## 実装アプローチ

- **Outside-In**: 先に Layer 2 有効＋`--redact-hidden` で preview と本体出力が食い違うことを再現する RED テストを合成 PDF で追加する。
- **Red-Green-Refactor**: splitter と preview で共有できる形に `layer2_replaces_page`（および必要なら `/Annots` 確認を含む判定）を公開・共通化し、preview の redaction 追加条件を splitter と同一にする。テストがグリーンになった後、重複した条件分岐を整理する。

## 見積もり

1 SP

## 技術的考慮事項

- 既存挙動維持: Layer 2 無効時・`/Annots` あり・`--no-clean-pages`・`--clean-mode-pages P:off` の各スキップ条件では、preview は従来どおり redaction 対象とする（`layer2_replaces_page` が false）。
- `layer2_replaces_page` の可視性: 現在 `src/splitter.rs:621` は private 関数。`pub(crate)` 化するか、判定を共通モジュール／`CleanOptions` 側のメソッドへ移して preview から利用する。公開 API を増やしすぎないこと。
- preview は読み取り専用: `text_layer_summary_from_loaded` は `loaded.doc` へ redaction を適用してテキスト有無を判定する best-effort 経路であり、ファイル書き込みは行わない。redaction をスキップしても要約の読み取り専用契約は維持される。
- キャンセルなし経路: preview の `text_layer_summary_from_loaded` はキャンセルトークンを受け取らない既存シグネチャを維持する。splitter 側の `check_split_cancel` とは独立。
- Layer 2 で物理置換されるページの意味: Layer 2 は Step 4 でページを物理的に置換するため、Step 2 redaction を省いても実際の出力では置換後のページが使われる。preview が redaction を省くことは本体出力と整合する。ただし `/Annots` や上書きでスキップされたページは Layer 2 が置換しないため redaction が必要になる。
- 出力ページ番号: `layer2_replaces_page` の `out_num` は `new_kids.len()`（1 始まりの出力ページ番号）。preview では `output_sources` の長さから同じ番号を算出する必要があり、`SplitSpread` が 2 ページを積む点にも注意する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "fn layer2_replaces_page\|page_has_non_empty_annots\|redact_targets.push" src/splitter.rs src/preview.rs
grep -n "text_layer_summary_from_loaded\|inspect_pdf_bytes_with_text_layer" src/preview.rs
grep -n "layer2_replaces_page\|clean_mode_pages\|no_clean" src/splitter.rs src/clean/*.rs
```

確認済みの事実:
- `src/splitter.rs:401-405` は `options.redact_hidden && options.clean.is_layer2_enabled()` のときだけ `page_has_non_empty_annots(&doc, info.page_id)?` を呼ぶ。
- `src/splitter.rs:466`・`src/splitter.rs:495` は `options.redact_hidden && !layer2_replaces_page(&options.clean, out_num, page_has_annots)` のときだけ `RedactPageTarget` を追加する。
- `src/preview.rs:203-216`・`src/preview.rs:220-232` は `options.redact_hidden` のみで `RedactPageTarget` を追加し、Layer 2 や `/Annots` を見ていない。
- `src/preview.rs:243-247` は `redact_targets` が空でなく `redact_pages` が `Err` の場合に `None` を返す。

### 実装手順

1. RED テストとして、Layer 2 有効＋`--redact-hidden` の合成 PDF で preview と本体出力の不一致（または preview 側の余分な redaction）を再現する統合テストを追加する。
2. splitter と preview で共有できる判定ヘルパーを用意する（`layer2_replaces_page` を `pub(crate)` 化、または `CleanOptions` 側へ移動し、`/Annots` 確認との組み合わせを共通化する）。
3. `text_layer_summary_from_loaded` の `KeepLeftOnly` / `KeepRightOnly` 分岐で、`options.redact_hidden` に加えて `!layer2_replaces_page(...)` を条件にし、必要な場合のみ `page_has_non_empty_annots` で `/Annots` を確認する。出力ページ番号は splitter の `out_num` と同義になるよう算出する。
4. 単体・統合・E2E テストをグリーンにし、`CHANGELOG.md` の Unreleased Fixed に追記して `make ci` を通す。

### 落とし穴

- preview の `output_sources.len()` ベースの出力番号と splitter の `new_kids.len()` の対応をずらさないこと（`SplitSpread` は 2 ページ、`DropPage` は 0 ページ）。
- `/Annots` 確認は `redact_hidden && is_layer2_enabled()` のときだけ行う splitter の条件を踏襲し、不要なドキュメント走査やエラーを増やさないこと。
- `redaction` をスキップしたページでも `output_sources` からの text-layer 検出は従来どおり行い、要約のページ数・順序を変えないこと。
- `preview.rs` の best-effort 契約（`None` を返すのは全ページドロップ等の分割レベル失敗、ページ単位のテキスト検出失敗は `Some(empty summary)`）を壊さないこと。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md` の該当箇所）
