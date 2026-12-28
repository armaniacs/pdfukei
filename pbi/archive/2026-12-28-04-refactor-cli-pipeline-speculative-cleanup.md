# PBI: `main`/`cli`/`pipeline`/`speculative`/`splitter` の重複分岐・冗長コードを整理する

> ステータス: **DONE**（2026-12-28 完了・挙動不変リファクタリング）

## ユーザーストーリー
CLI 保守担当として、`main.rs` の dry-run 表示重複・no-op `map_err`、`cli.rs` の `to_split_options`、`pipeline.rs` の二重バックアップ復元、`speculative.rs` の冗長削除、`splitter.rs` の軸分岐重複を整理したい、なぜなら CLI/GUI の共有経路に同じ分岐が散在し、変更時に片方だけ更新する事故が起きるから

## ビジネス価値
- CLI の dry-run テキスト/JSON 出力と単一ファイル処理の分岐を一本化し、出力差分の回帰を防ぐ
- ファイルバックアップ復元と speculative キャッシュ削除の二重実行をなくし、失敗時挙動を読みやすくする
- CLI の引数・出力・エラー文言・終了コードは完全に不変（測定方法: 既存 E2E CLI テスト全緑 + 追加単体テスト）

## 優先度
- 順位: 2 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **5.07**（Reach=8 / Impact=2 / Confidence=0.95 / Effort=3.0 SP）
- 依存関係: なし（Batch 1）

## BDD受け入れシナリオ

```gherkin
Scenario: dry-run の単一実行とバッチ実行が同じ検査表示を出す
  Given 同一の PDF とオプションが与えられる
  When 単一ファイルの dry-run とバッチの dry-run をテキスト形式・JSON 形式で実行する
  Then 警告・Direction・ページログ・OCR/text layer/metadata 要約・JSON フィールドは変更前と同一である

Scenario: 埋め込み保存が透明テキスト層のエラーをそのまま伝播する
  Given OCR 透明テキスト層の埋め込みがエラーを返す状況がある
  When 単一ファイルを保存する
  Then 戻り値は従来と同じエラーバリアント・文言であり、余分な変換や握り潰しは行われない

Scenario: サイドカー保存失敗時に既存出力が復元される
  Given 既存の出力 PDF と OCR サイドカーがある
  When PDF 保存またはサイドカーコミットが途中で失敗する
  Then 出力 PDF は従来どおり復元され、一時ファイルや部分的なサイドカーが残らない

Scenario: speculative キャッシュの削除と復元が従来どおり動く
  Given 同一パスのキャッシュ済み結果と実行中ジョブがある
  When ファイル削除・キャンセルまたはバッチ失敗時の復元を行う
  Then 削除件数・キャンセル状態・キャッシュ内容は変更前と一致する
```

## 受け入れ基準
- [x] `src/main.rs:679-682` の no-op `map_err` を削除し、`commit_document_with_sidecar(...)` を直接 `?` で返す
- [x] `src/main.rs:335-355` `resolve_real_output` の `Suggest` / `SuggestAndRename` で重複する提案生成を 1 回にまとめ、`_renamed_flag` を整理する（提案内容・リネーム結果は同一）
- [x] `src/main.rs:460-493`（バッチ dry-run 表示）と `737-782`（`print_inspection`）の共通表示処理を `print_inspection_body` 等へ抽出し、テキスト出力順・JSON 付加順を変えない
- [x] `src/main.rs:60-88` の super-res/OCR ダウンロード進捗 closure をラベル引数付き共通 reporter に統合し、表示文言・スロットリング間隔を維持する
- [x] `src/cli.rs:594-665` `to_split_options` から clean 設定適用とページ上書き登録の private ヘルパを切り出し、4 種の上書き（content_box/no_clean/clean_mode/dewarp_mode/dewarp_mesh）の重複 `entry().or_default()` を整理する
- [x] `src/pipeline.rs:262-288` の明示的 `backup.take(); backup.restore()` を `OutputBackup` の `Drop` 復元に委ね、成功時のみ `discard()` を呼ぶ形へ整理する（失敗時の復元結果は同一）
- [x] `src/speculative.rs:631-641` `cancel_and_remove_file` の `remove_by_canonical_path` + `remove_by_path` を `remove_by_path(path)` 1 回に整理する（削除件数・キャンセル対象を維持）
- [x] `src/speculative.rs:699-706` の同一実装 `restore_cached` / `insert_cached` を意図コメント付きの単一実装に統一する
- [x] `src/splitter.rs:413-434` と `451-463` の `TopBottom` 軸分岐・分割関数選択を共通ヘルパにまとめ、RTL/vertical_order の順序ロジックを分離する
- [x] `src/pipeline.rs:129-132`、`src/main.rs:315-318`, `692-697`、`src/splitter.rs:359-362` の `std::fs::read` + `PdfukeiError::Io { path, source }` 定型を共有ヘルパに寄せる
- [x] 公開 API のうち CHANGELOG に記載された `pipeline::*` 関数群は互換のため維持し、シグネチャ・エラー種別を変更しない
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の dry-run テキスト/JSON、単一・バッチ処理、サイドカー保存、エラー終了コードの既存シナリオを変更なしで全緑にする

### 統合テスト
- `tests/integration/integration_test.rs` の分割・保存経路、`tests/integration/speculative.rs` のキャッシュ/キャンセル操作を全緑にする
- `tests/guards/cli_help_parity.rs` とアーキテクチャガードを維持する

### 単体テスト
- dry-run 表示ヘルパの出力文字列/JSON 等価テスト
- `pipeline::commit_document_with_sidecar` の保存失敗・サイドカー失敗時の復元テスト（既存に加え Drop 経路を明示）
- `cancel_and_remove_file` の削除件数、`restore_cached`/`insert_cached` の挙動同一、`to_split_options` のページ上書きマージ
- `splitter` の軸別分割が従来と同じ `crop_box` を返すこと

## 実装アプローチ
- **Outside-In**: 既存 E2E CLI テストをベースライン green にし、dry-run 出力・復元・speculative の特性テストを固定してから整理
- **Red-Green-Refactor**: 1 項目ずつ小さく置換し、都度対象テストを実行
- 縦スライス順:
  1. ベースライン確認と特性テスト追加
  2. `main.rs` の no-op map_err・提案生成・dry-run 表示・進捗 reporter を整理
  3. `cli.rs` `to_split_options` を分離
  4. `pipeline.rs` backup と read ヘルパ、`speculative.rs` 削除/復元、`splitter.rs` 軸分岐を整理
  5. `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: dry-run 表示とオプション構築は純粋に近いヘルパとして単体テスト可能
- 非機能要件: 出力順・エラー文言・終了コード・ファイル権限/原子的保存の不変。`I1`・`I6` 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
sed -n '650,700p' src/main.rs
rg -n "resolve_real_output|print_inspection|format_download_progress" src/main.rs
rg -n "pub fn to_split_options|fn parse_" src/cli.rs
rg -n "backup|OutputBackup" src/pipeline.rs
rg -n "cancel_and_remove_file|restore_cached|insert_cached" src/speculative.rs
rg -n "plan_output_pages|split_visual_top_bottom_at" src/splitter.rs
```
確認結果:
- `embed_and_save` の `map_err` は全アームで同じ値を返す no-op（`679-682`）
- dry-run の表示要素は `run_batch`（`460-493`）と `print_inspection`（`737-782`）で重複
- `OutputBackup` は `Drop` で `restore_inner()` を呼ぶ実装が `src/safe_fs.rs:268-273` に存在
- `cancel_and_remove_file` は canonical 版削除の直後に `remove_by_path` を呼び、後者が両方を削除する
- `restore_cached` と `insert_cached` は同じ 1 行実装

### 実装手順
1. E2E/統合テストのベースライン確認と、dry-run 表示・キャッシュ復元の特性テスト追加
2. `main.rs` の局所整理（no-op 削除→提案生成→表示共通化→進捗 reporter）
3. `cli.rs` の clean 適用/上書き登録ヘルパ分離
4. `pipeline.rs`・`speculative.rs`・`splitter.rs` の整理
5. 全テスト → `RUSTC_WRAPPER="" make ci`

### 落とし穴
- `print_inspection` のテキスト出力は行順・空白・日本語文言が契約。`println!` の順序を 1 文字も変えない
- `commit_document_with_sidecar` の backup は成功時のみ `discard()`。早期 return で Drop が復元することをテストで確認する
- `cancel_and_remove_file` の戻り値は削除件数の合計。`remove_by_path` 1 回で件数が変わらないことを確認する
- `splitter` の RTL と `vertical_order` の順序は既存テストで固定されている。軸判定だけを共通化する
- `pipeline::*` の公開関数名は CHANGELOG/外部利用の可能性があるため削除しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

- 変更ファイル: `src/main.rs`, `src/cli.rs`, `src/pipeline.rs`, `src/speculative.rs`, `src/splitter.rs`
- `src/main.rs`: no-op `map_err` 削除、`resolve_real_output` の提案生成 1 回化、dry-run の表示行/JSON 組み立てを共通化（`print_inspection_body` / `inspection_body_lines` / `inspection_json`）、ダウンロード進捗 closure を `download_progress_reporter(label)` に統合、`read_input_bytes` 利用
- `src/cli.rs`: `to_split_options` から `apply_clean_settings` / `register_clean_page_overrides` を分離し、`clean_override_mut` で同一ページへの複数上書きをマージ
- `src/pipeline.rs`: `OutputBackup` 復元を `Drop` に委譲し成功時のみ `discard()`、`read_input_bytes` 利用。`OutputBackup::restore` は `safe_fs` の既存テスト用に残るため非テストビルド向けに参照を保持
- `src/speculative.rs`: `cancel_and_remove_file` を `remove_by_path` 1 回に統一、`restore_cached` は `insert_cached` へ委譲、`schedule` の running 削除/キャッシュ公開を単一クリーンアップに集約
- `src/splitter.rs`: `read_input_bytes` を追加（`Io { path, source }` 変換を共有）、`split_visual_axis_boxes` / `order_split_boxes` に軸分割と RTL/vertical_order 順序を分離
- 追加テスト: main の dry-run 本文行・JSON 契約と進捗ラベル、cli の同一ページ上書きマージ・検証順序、pipeline の失敗時 Drop 復元と成功時 discard、speculative の削除件数と `restore_cached`/`insert_cached` の LRU 挙動、splitter の軸分割 crop_box と `read_input_bytes` の Io 変換
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` 全緑（fmt / clippy `-D warnings` / JS・shell・Python・JSON 検査 / `cargo nextest run --workspace` 833 passed）
