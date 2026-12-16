# PBI: `SHA256SUMS` のパストラバーサルを拒否し、任意ファイルのハッシュ漏洩を塞ぐ

ステータス: READY

優先度: 順位3 / RICE 12.0（Reach 4 × Impact 3 × Conf 1.0 / Effort 1）
依存: 01 完了後（同じ `src/ocr/model_store.rs` を触る）

## ユーザーストーリー

モデルディレクトリを検証する利用者・保守担当として、`SHA256SUMS` に書かれたパスがモデルディレクトリ外を指す場合、そのファイルを読まずにエラーにしたい、なぜなら悪意あるマニフェストで任意ファイルの SHA-256 を調べたり、巨大ファイルで処理を止めたりできるから。

## ビジネス価値

- モデルディレクトリ外のファイルをハッシュ計算のために読まなくなる。
- 不一致エラーに実ファイルのハッシュ値を出さないことで、任意ファイルのハッシュ oracle を塞ぐ。
- 測定方法: `../` や絶対パスを含むマニフェストが拒否され、外部ファイルのハッシュ値がエラーに含まれないことをテストで確認する。

## BDD受け入れシナリオ

```gherkin
Scenario: マニフェストがモデルディレクトリ外のファイルを指す
  Given モデルディレクトリの SHA256SUMS に "../outside.txt" と書かれている
  When  明示モデルディレクトリを検証する
  Then  外部ファイルを読まずに、不正なパスを示すエラーを返す

Scenario: 絶対パスを指定するマニフェストを拒否する
  Given SHA256SUMS に "/etc/passwd" や Windows のドライブパスが書かれている
  When  モデルディレクトリを検証する
  Then  エラーを返し、対象ファイルの内容やハッシュ値をエラーに含めない

Scenario: 正常なマニフェストは従来どおり検証する
  Given SHA256SUMS にモデルディレクトリ内の相対パスと正しい SHA-256 が書かれている
  When  モデルディレクトリを検証する
  Then  検証に成功し、モデルの読み込みに進める
```

## 受け入れ基準

- [ ] マニフェスト行の相対パスから `Component::ParentDir` / `RootDir` / `Prefix` を含むパスを拒否する
- [ ] パスを正規化または `canonicalize` し、検証対象が `root` 配下に収まることを確認する
- [ ] 不一致エラーから実際に計算したハッシュ値（`got ...`）を出さない、または対象パスと期待値のみにする
- [ ] `../outside.txt`・絶対パス・バックスラッシュ等のテストを追加し、外部ファイルが読まれないこと（存在しない/ハッシュが漏れないこと）を確認する
- [ ] PP-OCRv6 と orono-tiny の明示ディレクトリ検証の既存テストが通る
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存のモデル解決・ダウンロード・オフラインの統合テストを回帰として通す。

### 統合テスト
- 一時ディレクトリの親に置いたファイルを `../` で指す `SHA256SUMS` を用意し、`resolve_model_paths` / `resolve_orono_model_dir` がエラーを返すことを確認する。

### 単体テスト
- `verify_optional_sha256_manifest` に対して、正常な相対パス・`../`・絶対パス・不正な行のテストを追加する。
- エラー文字列に計算済みハッシュ値が含まれないことを確認する。

## 実装アプローチ

- Outside-In: パストラバーサルとハッシュ漏洩を再現するテストを先に書き、Red を確認する。
- Red-Green-Refactor: パス検証ヘルパーを追加して Green にし、PP-OCRv6 と orono-tiny で共有される関数 1 箇所で修正する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- 対象は `src/ocr/model_store.rs:568-610` の `verify_optional_sha256_manifest`。orono-tiny からも `pub(crate)` で呼ばれる。
- `canonicalize` は存在しないファイルでは失敗する。存在確認と親ディレクトリの解決を組み合わせ、シンボリックリンクで外へ出るケースも拒否する。
- 既存テストの `assert!(err.to_string().contains("SHA-256 mismatch"))` を壊さないよう、不一致の主要文言は維持する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "verify_optional_sha256_manifest|SHA-256 mismatch|root.join" src/ocr/
sed -n '565,612p' src/ocr/model_store.rs
```

確認時点の実装: `src/ocr/model_store.rs:596-605` が `rel_clean` を検証せず `root.join(rel_clean)` し、`compute_file_sha256_hex` の結果を不一致エラーに含めている。

### 実装手順

1. `src/ocr/model_store.rs` のテストに、モデルディレクトリ外のファイルを参照するマニフェストのケースを追加する。
2. マニフェストのパス検証関数（例: `validate_manifest_relative_path(root, rel)`）を追加する。`Path::new(rel_clean).components()` を確認し、`ParentDir` / `RootDir` / `Prefix` を拒否する。さらに `std::fs::canonicalize` で root と対象を解決し、`target.starts_with(&canonical_root)` を確認する（存在しない場合はエラー）。
3. 不一致エラーの表示から `got {actual_hex}` を削除するか、ハッシュ値そのものを出さない文言へ変更する。
4. 既存の 2 ストアのテストと `make ci` を実行する。

### 落とし穴

- `root.join("../outside")` は `canonicalize` しないと `starts_with` を騙せないが、`..` を単純に文字列として見るだけではシンボリックリンクを見逃す。正規化と canonicalize の両方を確認する。
- Windows ではバッククォートや `\\` を含むパスが来る。`std::path` のコンポーネント判定を使い、手書きの文字列置換だけに頼らない。
- `SHA256SUMS` と `SHA256SUMS.txt` の両方が対象。既存の複数マニフェスト処理を重複して実装しない。
- 01 で `model_store.rs` の共通化を済ませた後に着手し、不要なコンフリクトを避ける。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
