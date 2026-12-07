# PBI: crates.io への自動公開（Trusted Publishing 対応）

> **ステータス**: `DONE`（PR #9 作成・マージでクローズ）
> **既実装確認（2026-12-05）**: `grep -rnE "crates\.io|cargo publish" .github/ scripts/` で 0 件（未実装）であることを確認済み。`Cargo.toml` には `description`・`license`・`repository`・`readme`・`keywords`・`categories` が設定済みだが、`homepage`・`exclude` および公開ワークフローは未整備。

## ユーザーストーリー
Rust 開発者および Linux / Intel Mac / CLI ユーザーとして、`cargo install pdfukei`（またはライブラリ依存としての追加）だけでビルド済みアーカイブがない環境でも最新リリースを導入・利用したい、なぜなら GitHub リポジトリをクローンしたり OS ごとの配布アーカイブを探したりせず標準の Cargo エコシステムから 1 コマンドで導入できるから。

## 優先度
- 順位: 03 / 4
- RICEスコア: 40（Reach=50 / Impact=1.0 / Confidence=80% / Effort=1.0）
- 根拠: `cargo install pdfukei` により Linux / Intel Mac を含む全環境への即時配布経路を確保でき、`Cargo.toml` メタデータの大半も揃っている（初回のみオーナーによる手動初回公開と crates.io 側の Trusted Publishing 登録が必要）。

## ビジネス価値
- Rust エコシステム標準の `cargo install pdfukei` によるインストール手段と、`pdfukei` クレートのライブラリ利用を開放する。
- 長寿命の `CARGO_REGISTRY_TOKEN` を GitHub Secrets に保持せず、GitHub Actions OIDC による Trusted Publishing（短命トークン）で安全にリリース自動化できる。

## BDD受け入れシナリオ

```gherkin
Scenario: リリースタグ公開時にパッケージ検証済みクレートが Trusted Publishing で crates.io へ公開される
  Given Cargo.toml のパッケージ対象（include / exclude）が最小限に整理され、crates.io で Trusted Publishing が登録されている
  When  v* タグがプッシュされ Release ワークフローの build / check がパスする
  Then  該当バージョンの存在確認後に OIDC 短命トークンで cargo publish --locked が実行され、crates.io へ公開される
  And   公開済みバージョンに対してワークフローを再実行しても失敗せず、重複公開を安全にスキップする

Scenario: リリース前パッケージ検証で不要な巨大アセットの同梱を防ぐ
  Given docs/ の画像、gui/、dist/、pbi/ 等がワークスペース内に存在する
  When  cargo package --list --locked または公開ドライランを実行する
  Then  クレートアーカイブに GUI アセット・Web サイト画像・ビルド成果物が含まれない
  And   Cargo.toml の version とリリースタグ（例: v0.9.2 と 0.9.2）が不一致な場合は公開前にジョブを失敗させる
```

## 受け入れ基準
- [x] `Cargo.toml` に `homepage`（`https://armaniacs.github.io/pdfukei/`）および `exclude`（`docs/`, `gui/`, `pbi/`, `scripts/`, `dist/`, `.github/`, `Makefile` 等、クレート単体ビルド・テストに不要なディレクトリ／ファイル）が追加され、`cargo package --locked` および `cargo package --list` が警告・エラーなしで通る。
- [x] `pdfukei` クレートの `cargo publish --dry-run --locked` がローカルおよび CI で成功する。
- [x] `.github/workflows/release.yml` に `publish-crates-io` ジョブ（`needs: [build-macos, build-windows]` またはテスト完了後、`permissions: { contents: read, id-token: write }`）が追加されている。
- [x] タグ名（`GITHUB_REF_NAME` の先頭 `v` 除去値）と `Cargo.toml` の `[package].version` 一致チェック、および `https://crates.io/api/v1/crates/pdfukei/<version>` による既公開チェック（`200` ならスキップ、`404` なら公開）が組み込まれている。
- [x] `rust-lang/crates-io-auth-action@v1` を使った OIDC 認証で `cargo publish --locked` が実行され、長寿命 API トークンをリポジトリに保存しない。
- [x] `README.md` のインストール手段に `cargo install pdfukei` が追記され、初回公開・Trusted Publishing 登録手順がドキュメントまたは PBI 完了条件として運用可能になっている。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- ローカルまたは CI で `cargo package --locked` を実行して `.crate` アーカイブを生成し、展開先ディレクトリで `cargo test --offline`（または `cargo check`）が外部ディレクトリ（`gui/` や `docs/`）なしで独立ビルドできることを検証する。

### 統合テスト
- `.github/workflows/ci.yml`（またはローカル検証スクリプト）で `cargo package --list --locked` の出力に `docs/`・`gui/`・`pbi/`・`dist/` が含まれないこと、および `cargo publish --dry-run --locked` が通ることを検証する。
- タグ文字列と `Cargo.toml` バージョンの整合チェックロジックが不一致時に非ゼロ終了することを確認する。

### 単体テスト
- バージョン整合チェックや既公開 HTTP ステータス判定（`200` / `404` / その他異常系）をヘルパスクリプト化する場合は、境界値・異常系を単体テストする。

## 実装アプローチ
- **Outside-In**: まず「`cargo package --list --locked` が不要ファイルを含まず `cargo publish --dry-run --locked` が成功する」検査から始め、次に `Cargo.toml` 調整と `.github/workflows/release.yml` の `publish-crates-io` ジョブを組み込む。
- **Red-Green-Refactor**: 現状のまま `cargo package --list` を確認して不要アセット混入（Red）を把握し、`exclude` 設定とドライラン成功（Green）後にワークフローの環境変数・コメントを整理する（Refactor）。

## 見積もり
3 ストーリーポイント（要チームでの見積もり／初回手動公開と crates.io Trusted Publishing Web 設定作業は別途数分）

## 技術的考慮事項
- **初回公開の前提**: crates.io の Trusted Publishing は**すでに存在するクレート**に対してのみ Web UI（Settings → Trusted Publishing）からリポジトリ・ワークフロー名（`release.yml`）を登録できる。そのため初回バージョン（例: `0.9.1` または次リリース）の 1 回だけはオーナーによる手動 `cargo publish --locked` と crates.io での Trusted Publishing 登録が必要になる。
- **取り消し不可の制約**: crates.io に一度公開されたバージョンは削除できず yank しかできないため、`publish-crates-io` ジョブは必ず両 OS ビルド（および必要ならテスト）の完了後（`needs`）に配置し、ワークフロー単体再実行時も `404` のときだけ実行する。
- **API User-Agent**: crates.io API へ HTTP リクエストを送る際は、crates.io ポリシーに従い連絡先またはリポジトリ URL を含む `User-Agent` ヘッダを明示する。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "crates\.io|cargo publish|exclude|homepage" Cargo.toml .github/ scripts/
cargo package --list --allow-dirty
```
2026-12-05 時点では `.github/`・`scripts/` に `crates.io` / `cargo publish` 関連記述がない（0 件）ことを確認済み。

### 実装手順
1. `cargo package --list` を実行して現在クレートパッケージに含まれるファイル一覧を確認し、不要ディレクトリ混入を把握する。
2. `Cargo.toml` に `homepage = "https://armaniacs.github.io/pdfukei/"` と `exclude = [...]`（`docs/`, `gui/`, `pbi/`, `scripts/`, `dist/`, `bucket/`, `.github/`, `Makefile`, `CONTRIBUTING.md`, `AGENTS.md`, `CHANGELOG.md` 等の取捨選択を確認し、`README.md` と `LICENSE` と `src/` と `tests/` は残す）を設定し、`cargo publish --dry-run --locked` を通す。
3. `.github/workflows/ci.yml` に `cargo publish --dry-run --locked`（または `cargo package --locked`）チェックを追加検討し、PR 時点でパッケージ不備を検知できるようにする。
4. `.github/workflows/release.yml` に `publish-crates-io` ジョブ（タグ `v` プレフィックス除去後のバージョン一致チェック、crates.io API `200`/`404` 確認、`rust-lang/crates-io-auth-action@v1`、`cargo publish --locked`）を追加する。
5. `README.md` に `cargo install pdfukei` 手順（および初回リリース時の Trusted Publishing 事前設定メモ）を追記し、`make check`・`cargo test --workspace` をパスさせる。

### 落とし穴
- `tests/` を `exclude` すると問題ない場合もあるが、除外しすぎると crates.io ダウンロード後の `cargo test` が動かなくなる。一方 `docs/assets/` の大容量 PNG や `gui/` を残すとパッケージサイズが肥大化し、10MB 上限や不要ファイル同梱の原因になる。
- `rust-lang/crates-io-auth-action@v1` を使うジョブには `permissions: { contents: read, id-token: write }` が必須であり、かつ crates.io 側の Trusted Publishing 設定に登録するワークフローファイル名（`release.yml`）と完全一致させる必要がある。
- crates.io 側の名前衝突（`pdfukei` が未取得かどうか）は初回手動公開前に `https://crates.io/crates/pdfukei` で確認しておくこと。

## Definition of Done
- [x] `cargo package --list --locked` に不要ファイルが含まれず、`cargo publish --dry-run --locked` が CI・ローカルでパスする
- [x] `.github/workflows/release.yml` の `publish-crates-io` ジョブに冪等性チェック・バージョン一致検証・OIDC Trusted Publishing が実装されている
- [x] コードレビュー完了（code-reviewスキル＋自己レビュー、CI 3/3 green、PR #9 でマージ）
- [x] `make check` および `cargo test --workspace` パス
- [x] `README.md`・`CHANGELOG.md` 更新済み
