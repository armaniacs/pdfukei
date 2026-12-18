# PBI: 入力解析（向き補正・文書解析）と redaction のページ境界にも協調キャンセルを伝播する

優先度: 順位9 / RICE 5.95（Reach 7 × Impact 2 × Conf 0.85 / Effort 2）
依存: なし（並列可）

## ユーザーストーリー

大きな PDF を GUI で扱い、処理中に設定変更やファイル削除でキャンセルする利用者として、向き補正・文書解析・redaction の途中でも速やかに処理が止まり、古い結果のための計算を続けてほしいくない。なぜなら現在の `split_pdf_bytes_with_cancel` はページ分割ループと Layer 1/2・OCR にはキャンセルを伝えるが、`load_and_analyze`（向き補正・全ページ解析）と `redact_pages` には `AtomicBool` が渡らず、大きな文書ではキャンセル後も長時間処理が継続するから。

## ビジネス価値

- 設定変更・ファイル削除・ウィンドウ終了時の投機キャンセルが、解析・redaction を含む全段階で速やかに効く。
- キャンセルされた古い設定の解析結果が後からキャッシュへ入り込む競合を減らす。
- 測定方法: 複数ページ PDF の向き補正・文書解析・redaction 中各段階でキャンセルフラグを立てたとき、ページ境界で `PdfukeiError::CleanCancelled` が返り、残りページの処理を継続しないこと。

## BDD受け入れシナリオ

```gherkin
Scenario: 向き補正・文書解析の途中でキャンセルするとページ境界で中断する
  Given 複数ページの合成 PDF に対し --auto-rotate または通常解析を実行する
  When  解析のページ境界でキャンセルフラグが立てられる（テスト用フックまたは別スレッド）
  Then  残りのページ解析を完了せず PdfukeiError::CleanCancelled が返る
  And    出力ファイルは書き出されず、キャッシュにも保存されない

Scenario: --redact-hidden の redaction 中にキャンセルすると途中で中断する
  Given --left-pages で左のみ保持し --redact-hidden を指定した複数ページ PDF がある
  When  redaction 対象ページの処理境界でキャンセルフラグが立てられる
  Then  redaction 完了を待たず CleanCancelled が返り、後続ページの redaction を実行しない

Scenario: キャンセルフラグが立っていなければ従来どおり全処理が完了する
  Given キャンセルフラグが false の状態で同じ PDF を処理する
  When  split_pdf_bytes_with_cancel を None または false のフラグで実行する
  Then  既存の分割・清書・redaction 結果とバイト/ページ構成が一致する
```

## 受け入れ基準

- [ ] `load_and_analyze` 相当の入力段階（`apply_input_orientation`、`detect`/`analyze_document` のページ走査）が `Option<&AtomicBool>` を受け取り、ページ境界で `PdfukeiError::CleanCancelled` を返す
- [ ] `redact_pages`（または `_with_cancel` 派生 API）が redaction 対象ページ境界でキャンセルを検査し、キャンセル時は `CleanCancelled` を返す
- [ ] 既存の公開 API `split_pdf_bytes` と `split_pdf_bytes_with_cancel` の互換性を維持し、キャンセルなし経路の結果が変わらない
- [ ] 解析中・redaction 中のキャンセルを検証する決定的テストが追加され、キャンセル時に非対象ページの処理がスキップされることを確認している
- [ ] 既存の `tests/redact_hidden.rs`・投機キャンセルテスト・`tests/speculative.rs` がすべてパスする
- [ ] `CHANGELOG.md` に修正を記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI 単体ではキャンセルフラグを外部から途中操作しにくいため、GUI/投機ジョブ経由のキャンセルテスト（`tests/speculative.rs`）と、テスト用の決定的フックまたは複数ページ合成 PDF を用いたライブラリ結合テストで検証する。

### 統合テスト
- 複数ページ合成 PDF（向き補正対象や redaction 対象を含む）を用意し、キャンセルフラグを途中で立てるテスト用コールバック/ページ境界フックで `split_pdf_bytes_with_cancel` が `CleanCancelled` を返し、残りページの処理回数が増えないことを検証する。
- false フラグ時は既存結果と一致する回帰テストを追加する。

### 単体テスト
- 各ページ境界チェックヘルパー（`check_cancel` 相当）が true で `CleanCancelled`、false/None で `Ok(())` を返すことを検証する。
- `apply_input_orientation` のページループ、`analyze_document` のページ処理、`redact_pages` の対象ページループに検査が入っていることをテストまたはコード構造ガードで固定する。

## 実装アプローチ

- **Outside-In**: キャンセルフラグを途中で立てる統合テストを先に書き、現状はキャンセル後も解析/redaction が完了してしまう（またはキャンセルが伝わらない）ことを確認する。
- **Red-Green-Refactor**: `load_and_analyze` / `apply_input_orientation` / detector 解析 / `redact_pages` に `cancel: Option<&AtomicBool>` を追加（既存呼び出しは None を渡すラッパーを維持）し、ページ境界で検査して早期リターンする。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし（ファイル所有権は `splitter.rs` / `clean/orientation.rs` / `detector/mod.rs` / `redact/mod.rs` で他 PBI と非重複、並列可）。
- API 互換: 既存の `split_pdf_bytes` / `redact_pages` はそのまま残し、`_with_cancel` 派生を追加して CLI/GUI の既存呼び出しを壊さない。
- テスタビリティ: 「途中で立てる」ことを決定的にするため、ページ境界ごとに呼ばれるテスト用フック（`#[cfg(test)]` または公開の progress/cancel コールバック）を検討する。壁時計依存の flaky テストにしない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "pub(crate) fn load_and_analyze\|apply_input_orientation\|analyze_document\|fn redact_pages\|split_pdf_bytes_with_cancel" src/splitter.rs src/clean/orientation.rs src/detector/mod.rs src/redact/mod.rs
```

確認済みの事実:
- `src/splitter.rs:181`: `load_and_analyze` は `cancel` を受け取らず、`apply_input_orientation` と `analyze_document` を呼んでいる。
- `src/clean/orientation.rs:33-69`: `apply_input_orientation` と `apply_auto_rotate` にキャンセル検査がない。
- `src/splitter.rs:334` 付近: `split_pdf_bytes_with_cancel` は `load_and_analyze` 完了後に初めて `check_split_cancel` を呼ぶ。
- `src/redact/mod.rs` の `redact_pages` は `cancel` 引数を持たず、`redact_targets` を全件処理する。既存の Layer 1/2・OCR には `Option<&AtomicBool>` が既に配線されている。

### 実装手順

1. 途中キャンセルを決定的に発生させるテスト用フック（例: ページ境界コールバック）をテストに追加し、現状キャンセルが解析/redaction に伝わらないことを確認する。
2. `load_and_analyze` / `apply_input_orientation` / `apply_auto_rotate` / `analyze_document` のページループに `cancel` 引数を追加して検査する（公開 API は `None` を渡すラッパーを維持）。
3. `redact_pages_with_cancel`（作業用に追加）で対象ページごとにキャンセルを検査し、`split_pdf_bytes_with_cancel` から渡す。既存の `redact_pages` は `None` で委譲する。
4. 既存テストと新規テストを実行し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- `analyze_document` は画像解析に `RenderCache` を使うため、キャンセル時にキャッシュや doc を残さず Err で返すこと。
- redaction は `doc` を途中まで変更してから失敗する可能性があるが、呼び出し元（投機ジョブ・通常処理）は Err 時に doc を破棄する契約を確認する。
- public API のシグネチャを直接壊すと他テスト・GUI がコンパイルできないため、既存関数名は互換ラッパーとして残す。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`）
