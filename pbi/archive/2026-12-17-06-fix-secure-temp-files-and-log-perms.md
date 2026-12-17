# PBI: 一時ファイルと通信ログを安全に作成し、権限競合と予測可能パスをなくす

ステータス: DONE

優先度: 順位6 / RICE 6.3（Reach 7 × Impact 2 × Conf 0.9 / Effort 2）
依存: 01・04・05 完了後（`src/ocr/model_store.rs` / `src/ai/openai_compat.rs` を共有）

## ユーザーストーリー

PDF を分割・保存する利用者および AI メタデータ利用者として、書き出し途中の一時ファイルや通信ログが第三者のシンボリックリンク攻撃や誤った権限で読まれることを防ぎたい、なぜなら現在の一時ファイル名は PID ベースで予測可能、かつログは作成後に 0600 へ変更しているから。

## ビジネス価値

- 共有ディレクトリ（`/tmp` 等）で予測可能な一時ファイルを狙った symlink 攻撃・上書きの余地をなくす。
- 通信ログ（文書抜粋を含む）が最初から `0600` で作られ、並行プロセスとも衝突しない。
- 測定方法: Unix で新規ログファイルの権限が 0600 であること、一時ファイル名が衝突しないこと、symlink を事前に置いても追従しないことをテストで確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: PDF 出力の一時ファイルが衝突せず安全に作成される
  Given 出力先ディレクトリに同じ PID を装った既存ファイルやシンボリックリンクがある
  When  PDF を分割保存する
  Then  create_new で新しい一時ファイルを作成し、シンボリックリンクを追従しない
  And   書き込み成功後は従来どおりアトミックに出力へ rename される

Scenario: 通信ログが作成時点から 0600 で作られる
  Given Unix 環境で新しい通信ログを書き出す
  When  最初のレコードを追記または単一ファイルログを保存する
  Then  ログファイルの権限は 0600 であり、0700 のログディレクトリ配下にある
  And   単一ファイルログの一時ファイルは固定名ではなく一意な名前で作成される

Scenario: ダウンロード一時ファイルが安全に作成される
  Given モデルキャッシュディレクトリに .part を狙うシンボリックリンクを置く
  When  モデルをダウンロードする
  Then  create_new により既存シンボリックリンクを対象にせず、失敗または安全な別名で処理する
  And   失敗時に一時ファイルを削除する
```

## 受け入れ基準

- [x] `src/splitter.rs` の `tmp_sibling_path` / `save_split_document` が固定 PID 名ではなく `OpenOptions::create_new(true)` とランダムまたは一意な接尾辞で一時ファイルを作る（`lopdf::Document::save_to` を使い所有 `File` に書く）
- [x] `src/ai/openai_compat.rs` の日次ログ追記が Unix で `OpenOptionsExt::mode(0o600)` を使い、作成時から 0600 にする（`exists()` の事前確認に依存しない）
- [x] 単一ファイルログの一時ファイルは一意名で `0600` 作成し、rename 後に権限を後付けしない（既存ファイルの権限も必要なら調整）
- [x] `src/ocr/model_store.rs` の `.part` 作成が `create_new(true)` を使い、symlink を追従しない。失敗時は削除される
- [x] Unix 権限テスト（mode 0600）と一時ファイル衝突・symlink の回帰テストを追加する
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の分割保存・通信ログ・モデルダウンロードの統合テストを回帰として通す。

### 統合テスト
- 分割保存後に出力が正しく読めること、失敗時に一時ファイルが残らないことを確認する。
- 通信ログの複数プロセスを模した書き込みで一時ファイル名が衝突しないことを確認する（可能なら）。

### 単体テスト
- Unix: 新規ログファイルと単一ファイルログの mode が 0600 であることを確認する（既存 `single_file_log_compacts_expired_records` の権限チェックを拡張）。
- symlink を事前に置いた一時パスに対して `create_new` が失敗し、リンク先のファイルが変更されないことを確認する。
- 一時ファイル命名ヘルパーが連続呼び出しで異なる名前を返すことを確認する。

## 実装アプローチ

- Outside-In: symlink/権限の失敗を再現するテストを先に書き、Red を確認する。
- Red-Green-Refactor: 共通の安全な一時ファイル作成ヘルパー（Unix は 0600、`create_new`、一意名）を作り、3 箇所を順に置き換える。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: `tempfile` は現在 dev-dependency。本体依存に昇格するか、既存依存のみで `OpenOptions::create_new` + pid + カウンタ + 時刻の一意名を実装するかを選ぶ。`tests/architecture_guard.rs` の Cargo.lock / 依存ガードに影響がないか確認する。
- Unix の `mode(0o600)` は新規作成時にのみ効く。既存ファイルには `set_permissions` を検討するが、symlink を追わないよう `O_NOFOLLOW` または `create_new` の扱いを明確にする。
- Windows には Unix mode がないため `#[cfg(unix)]` でテストする。
- ログディレクトリも可能なら 0700 で `DirBuilderExt` を使う（既存の `create_dir_all` の互換性に注意）。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "tmp_sibling_path|save_split_document|doc.save\(" src/splitter.rs
rg -n "write_jsonl_line|restrict_permissions|write_single_file|tmp-pdfukei" src/ai/openai_compat.rs
rg -n "part_path|File::create" src/ocr/model_store.rs
```

確認時点の実装:
- `src/splitter.rs:228-242, 247-260`: `.output.pdf.tmp-pdfukei-<PID>` を作り `doc.save(&tmp)`（lopdf は `File::create` を使う）で書く。
- `src/ai/openai_compat.rs:451-497`: `OpenOptions::create(true).append(true)` で開いた後に `restrict_permissions`。`is_new = !path.exists()` は TOCTOU。
- `src/ai/openai_compat.rs:591-609`: `path.with_extension("jsonl.tmp-pdfukei")` の固定名に `std::fs::write`（デフォルト権限）→ `rename` → `set_permissions`。
- `src/ocr/model_store.rs:679-695`: `target_path.with_file_name(format!(".{file_name}.part.{pid}.{nanos}"))` を `File::create`。

### 実装手順

1. 一時ファイル作成のユーティリティ（例: `src/safe_fs.rs`、または各モジュール内の小さなヘルパー）を設計する。Unix では `OpenOptions::new().write(true).create_new(true).mode(0o600)` を使い、衝突時は短いループで別名を試す。
2. `src/splitter.rs`: `doc.save_to(&mut file)` で書き込み、`File` を drop / flush してから rename する。失敗時は一時ファイルを削除する。既存テスト `save_split_document` の内容を保つ。
3. `src/ai/openai_compat.rs`: 日次ログは `OpenOptionsExt::mode(0o600)` を設定して開く。単一ファイルログは一意な一時ファイルに書いてから rename する。
4. `src/ocr/model_store.rs`: `.part` 作成を `create_new(true)` にし、既存 symlink がある場合はエラーまたは別名リトライとする（安全側）。テストの `download...` が通ることを確認する。
5. `cargo test`、`make ci` を実行する。

### 落とし穴

- `create_new` はファイルが既に存在すると `AlreadyExists` を返す。リトライ回数に上限を設け、無限ループにしない。
- 一時ファイルは出力と同じディレクトリに置く（rename の原子的性を保つ）。`tempfile::NamedTempFile::new_in` を使う場合は persist / rename の API と Windows の扱いを確認する。
- 06 は 01・04・05 と同じファイルを触るため、先にそれらを完了させる。単一ファイルログの既存テストは権限 0600 を期待しているので、リファクタで壊さない。
- `std::fs::rename` の前にファイルを閉じる（Windows で開いたまま rename すると失敗する）。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [ ] コードレビュー完了
- [x] リファクタリング完了（`src/safe_fs.rs` に一時ファイル・権限ヘルパーを集約）
- [x] ドキュメント更新済み（必要な場合: ユーザー向け仕様変更なしのためドキュメント更新は不要）

## 実装メモ

- `src/safe_fs.rs` を新設: `unique_token`（PID + 原子カウンタ + 時刻 nanos）、`unique_temp_path`、`open_private_create_new`（`create_new(true)` + Unix `0o600`）、`open_private_append`（Unix `0o600` + `O_NOFOLLOW`）、`create_unique_temp_file(_with)`（衝突時は最大 64 回リトライ）、`create_private_dir_all`（Unix `0o700`）。
- `src/splitter.rs`: 一意な隠し一時ファイルへ `doc.save_to(&mut file)` で書き込み、drop 後に rename。失敗時は一時ファイル削除。
- `src/ai/openai_compat.rs`: 日次ログは作成時から `0o600`、ログディレクトリは `0o700`、単一ファイルログは一意な一時ファイル (`0o600`) に書いて rename（後付け chmod なし）。`exists()` の TOCTOU を除去。
- `src/ocr/model_store.rs`: `.part` を一意名 + `create_new(true)` + `0o600` で作成し、失敗時に削除。シンボリックリンクを追従しない。
- 追加テスト: `safe_fs` の一意名/0600/0700/symlink 回帰、splitter の PID symlink 回帰と一意パス、openai_compat の日次ログ mode/ディレクトリ mode と固定名 symlink 回帰、model_store の `.part` mode と symlink 回帰。
- `tempfile` は dev-dependency のまま（本体依存追加なし、Cargo.lock 変更なし）。
