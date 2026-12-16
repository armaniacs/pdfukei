# PBI: 本番未使用の `Cli::validate` と混線したドキュメントコメントを整理する

ステータス: READY

優先度: 順位11 / RICE 3.0（Reach 3 × Impact 1 × Conf 1.0 / Effort 1）
依存: なし（他と並列可）

## ユーザーストーリー

保守担当として、CLI 引数の検証 API とドキュメントコメントの意図を正確にしたい、なぜなら `Cli::validate` は本番の `main.rs` から呼ばれておらずテスト専用になっており、`find_duplicate_input` と `resolved_identity` の doc コメントが途中で混ざって可読性を落としているから。

## ビジネス価値

- 本番の検証経路（`to_split_options` / `to_ocr_options` / `ai_request`）とテストの契約が一致し、将来の変更でテストだけが通る状態を防ぐ。
- `resolved_identity` の仕様が正しい位置に文書化され、出力ガードの意図を追いやすくなる。
- 測定方法: `cargo test` / `cargo doc` が壊れず、不要な本番メソッドがなくなること。

## BDD受け入れシナリオ

```gherkin
Scenario: CLI 引数検証のテストが本番と同じ入口を使う
  Given 不正な --overlap や --ratio を指定した CLI 引数がある
  When  単体テストが検証を実行する
  Then  to_split_options / to_ocr_options / ai_request のいずれかが本番と同じエラーを返す

Scenario: ドキュメントコメントが関数の仕様として正しい位置にある
  Given src/cli.rs を読む
  When  find_duplicate_input と resolved_identity の直前のコメントを確認する
  Then  find_duplicate_input には重複検出の説明だけが、
  And   resolved_identity には canonicalize / absolute の仕様が書かれている
```

## 受け入れ基準

- [ ] `Cli::validate` を削除するか、本番の `main.rs` から呼ばれるようにしてテスト専用状態を解消する（削除する場合は既存テストを個別メソッド検証へ更新する）
- [ ] `src/cli.rs:491-514` の混線した doc コメントを各関数の直前に整理する（関数のシグネチャ・挙動は変えない）
- [ ] 既存の CLI 単体テストと `cli_help_parity` が通る
- [ ] `cargo clippy --all-targets --all-features` / `cargo fmt --check` / `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_cli.rs` と `tests/cli_help_parity.rs` を回帰として通す。

### 統合テスト
- CLI の不正引数テストが既存のまま通ることを確認する。

### 単体テスト
- `cli_validation_rejects_invalid_values` 等の検証テストを、削除するなら `to_split_options` / `to_ocr_options` / `ai_request` を直接呼ぶ形へ更新する。
- 新しい doc コメントの配置はコードレビューで確認する（doc test がある場合は `cargo test --doc`）。

## 実装アプローチ

- Outside-In: 既存テストの検証内容を維持したまま、本番入口へテストを寄せる。
- Red-Green-Refactor: コメント移動と API 整理を小さなコミット単位で行い、毎回テストを回す。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- `Cli::validate` は `pub fn` であり、外部 crate から利用されている可能性は低いが、公開 API の削除になるため CHANGELOG やドキュメントへの影響を確認する。残す場合は `main` の先頭で呼ぶことでテストとの一致を取る（ただし、既存の検証順序やエラー表示のタイミングが変わらないか確認する）。
- コメント修正は挙動を変えない。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "\.validate\(\)|pub fn validate" src/ tests/ gui/src-tauri/src/
sed -n '360,380p' src/cli.rs
sed -n '488,516p' src/cli.rs
```

確認時点の実装:
- `src/cli.rs:369-374` の `Cli::validate` は `src/cli.rs` のテスト（598-636, 730, 769 等）からのみ呼ばれ、`src/main.rs` は `to_split_options` / `to_ocr_options` / `ai_request` を個別に呼んでいる。
- `src/cli.rs:491-514` では「Resolve the file identity...」の説明が `find_duplicate_input` の前に割り込む形になり、`resolved_identity` の仕様説明が関数から離れている。

### 実装手順

1. `main.rs` の検証経路と `Cli::validate` の内容を比較する。
2. 削除する場合はテスト内の `cli.validate()` 呼び出しを、該当テストに応じた `to_split_options()` / `to_ocr_options()` / `ai_request()` の検証へ置き換える。残す場合は `main` から呼び出す設計にし、既存の検証順序を壊さない。
3. doc コメントを移動・修正する。
4. `cargo test`、`cargo clippy`、`make ci` を実行する。

### 落とし穴

- `Cli::validate` の削除で `pub` API の互換性が問題になる場合は、`#[deprecated]` の検討や CHANGELOG 追記を行う。
- `to_ocr_options` は `--ocr` が立っていない場合に環境変数を読まない挙動があるため、テストの置き換えでこの差を壊さない。
- `main.rs` の検証順序を変えると、複数の不正引数がある場合の最初のエラー種別が変わる。既存 E2E の期待を確認する。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
