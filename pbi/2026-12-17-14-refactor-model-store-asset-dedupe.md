# PBI: PP-OCRv6 と orono-tiny のモデル検証・キャッシュ処理とテスト補助の重複を整理する

ステータス: READY

優先度: 順位14 / RICE 1.5（Reach 3 × Impact 1 × Conf 1.0 / Effort 2）
依存: 01・03・05・06 完了後（`src/ocr/model_store.rs` を共有）

## ユーザーストーリー

保守担当として、PP-OCRv6 と orono-tiny のモデル解決・検証・キャッシュ処理の共通部分を 1 箇所にまとめたい、なぜなら両者で似たファイル検証・キャッシュダウンロードループ・テスト用 HTTP サーバが重複しており、片方だけ修正が漏れるから。

## ビジネス価値

- モデル追加・検証ルール変更時の修正箇所が減り、ストア間の挙動差（エラー文言・事前検証・テスト補助）を防ぐ。
- テストヘルパーの重複が減り、テストコードの見通しが改善する。
- 測定方法: 両エンジンの探索優先順位・明示ディレクトリ厳格性・SHA-256 検証・オフライン拒否の既存テストがすべて通ること。

## BDD受け入れシナリオ

```gherkin
Scenario: 両エンジンのモデル探索優先順位が同じ契約を守る
  Given 明示ディレクトリ・環境変数・同梱ディレクトリ・OS キャッシュの候補がある
  When  PP-OCRv6 または orono-tiny のモデルを解決する
  Then  明示 → 環境変数 → 同梱 → キャッシュの順で選ばれる
  And   明示ディレクトリが不正な場合はフォールバックせずエラーになる

Scenario: キャッシュ済みファイルの検証とオフライン拒否が両エンジンで共通である
  Given SHA-256 が一致するキャッシュファイル、または未検証のキャッシュファイルがある
  When  オフラインモードの有無でモデルを解決する
  Then  検証済みなら再利用し、未検証かつオフラインなら共通のエラーを返す

Scenario: ダウンロードと進捗通知が両エンジンで同じ方式になる
  Given ローカル HTTP サーバが pinned アセットを返す
  When  各エンジンのキャッシュ解決を進捗コールバック付きで実行する
  Then  進捗はファイル単位・単調増加で報告され、失敗時は .part が残らない
```

## 受け入れ基準

- [ ] アセット記述（ファイル名・SHA-256 等）と共通の「必須ファイルの存在・非空検証」ヘルパーを共有化する（両ストアから使う）
- [ ] キャッシュ探索・各アセットの検証→ダウンロードループを共通ヘルパーに抽出し、エンジン固有部分（URL 組み立て・レイアウト）だけをコールバック/記述子にする
- [ ] `src/ocr/model_store.rs` と `src/ocr/orono_model_store.rs` のテスト用 HTTP サーバ・レスポンス生成ヘルパーを共有テストサポートへ統合する
- [ ] 既存の両ストアのテストがすべて通る（エラー文言・優先順位・進捗・オフライン挙動を変えない）
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存のモデルダウンロード関連 E2E・OCR テストを回帰として通す。

### 統合テスト
- 両エンジンの選択・キャッシュ解決・ダウンロードテストをそのまま回帰として実行する。

### 単体テスト
- 共通化したアセット検証ヘルパー・キャッシュループの単体テストを追加する（空ファイル・欠損・SHA 不一致・上限超過・進捗通知）。
- 本物のテスト用 HTTP サーバ実装が 1 つに統合されたことを確認する。

## 実装アプローチ

- Outside-In: 既存テストを先に全 green で固定し、挙動を変えないリファクタとして進める。
- Red-Green-Refactor: 共通テストサポート → 共通アセット検証 → キャッシュ探索ループの順に置き換え、各段階でテストを回す。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし。
- 01・03・05・06 の変更を取り込んだ最新の `model_store.rs` を基準にする。
- `ensure_cached_asset` / `resolve_tiered_source` は既に共通化済み（アーカイブ PBI 05）。今回の統合はその上に残る検証・レイアウト探索・テスト補助の重複を対象とする。
- orono-tiny は「4 ファイル直接配置」と「`orono-tiny/` サブディレクトリ配置」の 2 レイアウト、PP-OCRv6 は公式レイアウト・`<variant>/det|rec`・`det/rec` の 3 レイアウトを持つ。レイアウト固有のエラーメッセージと `--ocr-model-dir` 案内を変えない。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "fn validate|fn ensure_cached|fn find_layout|fn serve|has_all_assets|validate_stage_files" src/ocr/model_store.rs src/ocr/orono_model_store.rs
wc -l src/ocr/model_store.rs src/ocr/orono_model_store.rs
```

確認時点の重複:
- `src/ocr/orono_model_store.rs:103-151` の `has_all_assets` / `find_layout` / `validate_files` / `validate_explicit_or_env_dir` と `src/ocr/model_store.rs:546-565` の `validate_stage_files` が似た検証を個別に実装。
- `model_store.rs:612-651` の `ensure_cached_official_model` と `orono_model_store.rs:153-184` の `ensure_cached` が同じ「アセットごとに expected_sha を引き、URL を作り `ensure_cached_asset` を呼ぶ」ループを各自持つ。
- テスト用 HTTP サーバ: `model_store.rs:1027-1064` の `serve_bodies`、`model_store.rs:937-976` のインラインのリスナ、`orono_model_store.rs:372-413` の `serve` が重複。
- `src/ocr/model_store.rs:311-317` 等のイベント型と orono 側の参照もすでに共通化済み。

### 実装手順

1. `cargo test --lib ocr::` 等で現状のテストを green 確認する。
2. 共通のアセット記述子（ファイル名・SHA-256・相対ディレクトリ）と、`validate_nonempty_files(dir, file_names)` のような検証ヘルパーを `model_store.rs`（または新設の `ocr/model_assets.rs`）に置く。
3. キャッシュループを `ensure_cached_assets` のような共通関数へ抽出する。PP-OCRv6 の `repo_dir/resolve/main/file` URL 形式と orono-tiny の `base/file` 形式の差、およびレイアウト検証は呼び出し側に残す。
4. テスト補助を `#[cfg(test)] pub(crate) mod test_support` 等に集約し、両テストモジュールから使う。必要なら `tests/` 側の補助と重複しないか確認する。
5. 全テストと `make ci` を実行する。

### 落とし穴

- エラー文言に含まれるエンジン固有の案内（例: orono-tiny から PP-OCRv6 への誘導、`--ocr-model-dir` の表示）を失わない。
- 進捗コールバックの `file_index`・`file_count` の意味（キャッシュ済みファイルも番号に含める等）を変えない。
- テスト用 HTTP サーバを統合する際、接続数上限・終了待ちの `JoinHandle` の扱いを揃える。並列テストでポート衝突しないよう `127.0.0.1:0` を使う。
- 01・03・05・06 が同じファイルを大きく変更しているため、最新 main を取り込んでから着手する。差分が小さくなるよう、純粋な移動を先に別コミットで行ってもよい。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
