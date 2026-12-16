# PBI: GUI の PDF 検査で二重のファイル読込・分割パースを 1 回にまとめる

ステータス: READY

優先度: 順位12 / RICE 2.5（Reach 5 × Impact 1 × Conf 1.0 / Effort 2）
依存: なし（他と並列可）

## ユーザーストーリー

GUI 利用者として、PDF を選択・検査したときの応答を速くし、大きなスキャン PDF でも無駄な読み込みや解析を待たされたくない、なぜなら現在の GUI 検査はコアの検査処理とは別に同じファイルをもう一度読んで分割パースしているから。

## ビジネス価値

- 検査 1 回あたりのファイル I/O と PDF 解析（`split_pdf_bytes`）が半分になり、大きな PDF の GUI 応答が改善する。
- 検査結果とテキスト層サマリが同じ解析結果から作られ、2 つのパース間で結果がずれる可能性をなくす。
- 測定方法: GUI 検査経路がファイルを 1 回だけ読むことと、テキスト層サマリの既存契約が維持されることをテスト/コード検査で確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: GUI で PDF を検査すると既存と同じ検査結果とテキスト層サマリが返る
  Given テキスト層のある PDF とない PDF がある
  When  GUI の検査コマンド相当の処理を実行する
  Then  ページ判定・分割数・向きの結果は従来と同じである
  And   テキスト層の有無サマリも従来と同じである

Scenario: 検査時のファイル読込と解析が 1 回で済む
  Given GUI が PDF を検査する
  When  コアの検査処理が PDF を読み込んで解析する
  Then  GUI 側が同じファイルを再度 std::fs::read したり split_pdf_bytes を再度呼んだりしない
```

## 受け入れ基準

- [ ] コア（`src/preview.rs` または `src/splitter.rs` 付近）に、検査結果とテキスト層サマリ（または解析済み Document）を 1 回の読込・解析で返す API を追加または既存 API を拡張する
- [ ] `gui/src-tauri/src/main.rs:557-584` の `inspect_pdf_file` が二重の `std::fs::read` / `split_pdf_bytes` をやめ、その共通 API を使う
- [ ] 既存の GUI バックエンドテストと CLI の dry-run / 検査テストが通る
- [ ] 検査結果とテキスト層サマリの parity を固定するテストを追加する
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドの既存 `inspect_pdf_file` 相当テスト（`gui/src-tauri/src/main.rs` の tests）と CLI `--dry-run` の E2E を回帰として通す。

### 統合テスト
- テキスト層あり・なしの PDF で、新コア API の戻り値が従来の `inspect_pdf_file` + `page_text_presence` の組み合わせと一致することを確認する。

### 単体テスト
- コアの新 API が同じ入力 PDF に対して同一の検査結果とテキスト層サマリを返すことを検証する。
- 可能ならファイル読込回数を検証する代わりに、コード上の分離（GUI に `std::fs::read` / `split_pdf_bytes` の重複呼び出しがないこと）をテストまたは構造ガードで確認する。

## 実装アプローチ

- Outside-In: 新 API の parity テストを先に書き、既存挙動を固定する。
- Red-Green-Refactor: 共通 API を追加して GUI を置き換え、二重処理を削除する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし。
- `inspect_pdf_file` は現在 `core_inspect_pdf(&p, &core_opts)` の後に `std::fs::read(&p)` → `split_pdf_bytes(raw, &core_opts)` → `page_text_presence` を別途実行している。`load_and_analyze` を共有する経路にすると解析を 1 回にできる可能性があるが、`inspect` と `split` で結果が一致する制約を壊さないこと。
- 大きな PDF のメモリ使用量を増やさない（解析済み Document を無期限に保持しない）。
- GUI の戻り値 DTO（`InspectResponseDto` / `TextLayerSummaryDto`）の camelCase 契約は変えない。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "fn inspect_pdf_file|split_pdf_bytes|TextLayerSummaryDto" gui/src-tauri/src/main.rs src/preview.rs src/lib.rs
sed -n '555,585p' gui/src-tauri/src/main.rs
```

確認時点の実装: `gui/src-tauri/src/main.rs:557-584` の `inspect_pdf_file` が `core_inspect_pdf`（ファイル読込＋解析）の後に `std::fs::read(&p)` と `split_pdf_bytes(raw, &core_opts)` を再度実行し、`page_text_presence` を計算している。

### 実装手順

1. `src/preview.rs` の `inspect_pdf_bytes` と `page_text_presence` の入力・出力を確認し、1 回の `load_and_analyze` から両方を生成できる共通関数を設計する。
2. コアに新 API を追加し、既存 `inspect_pdf_file` は新 API を使って従来の戻り値を返すよう整理する（または新 API を GUI 専用にせず core の public API として追加）。
3. `gui/src-tauri/src/main.rs` の `inspect_pdf_file` を新 API の呼び出しに置き換え、重複した `std::fs::read` / `split_pdf_bytes` を削除する。
4. 既存テスト・新しい parity テスト・`make ci` を実行する。

### 落とし穴

- テキスト層の有無判定は出力レイアウト（分割後のページ）基準。分割前のページ基準に変わらないよう注意する。
- `inspect_pdf_file` は現在エラー時に `map_err(|e| format!("{e:#}"))` している。GUI のエラー表示形式を変えない。
- 12 は `gui/src-tauri/src/main.rs` のみ変更する想定だが、共通化のため `src/preview.rs` / `src/splitter.rs` を触る可能性がある。他 PBI とファイルが重なる場合は直列化する。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
