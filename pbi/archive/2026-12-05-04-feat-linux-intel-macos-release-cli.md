# PBI: Linux / Intel Mac 向けビルド済み CLI アーカイブ追加

> **ステータス**: `DONE`（PR #12 作成・マージでクローズ）
> **既実装確認（2026-12-05）**: `grep -rnE "x86_64-apple-darwin|linux-gnu|linux-musl" .github/ scripts/` で 0 件（未実装）であることを確認済み。現状のリリース配布物は macOS arm64 と Windows x86_64 のみであり、Linux と Intel Mac はソースビルド案内のみになっている。

## ユーザーストーリー
Linux（x86_64 / arm64）および Intel Mac（x86_64）の CLI 利用者として、Rust ツールチェーンを入れなくても GitHub Releases や Homebrew からビルド済み `pdfukei` バイナリを直接ダウンロード・導入したい、なぜなら大容量ファイル処理やサーバー／旧世代 Mac 環境でもコンパイル待ちなしで即座に CLI を利用できるから。

## 優先度
- 順位: 04 / 4
- RICEスコア: 14（Reach=35 / Impact=1.0 / Confidence=80% / Effort=2.0）
- 根拠: 配布対象の拡大効果はあるが複数ターゲットのビルド・検証工数が大きく、`crates.io` やドキュメント／GUI 改善より優先度は低い（ただし将来拡張しやすいよう CLI のみに垂直分割して着手する）。

## ビジネス価値
- Rust 環境を持たない Linux ユーザー・Intel Mac ユーザーの導入障壁を下げ、`armaniacs/homebrew-pdfukei` のマルチプラットフォーム対応（Apple Silicon / Intel Mac / Linux Homebrew）を可能にする。
- 既存の `SHA256SUMS.txt` と `actions/attest-build-provenance` の保護対象に Linux / Intel Mac 配布物も含めることで、全プラットフォーム同一の供給網セキュリティ水準を提供する。

## BDD受け入れシナリオ

```gherkin
Scenario: リリース公開時に Linux および Intel Mac 向け CLI アーカイブと署名・チェックサムが生成される
  Given .github/workflows/release.yml に Linux (x86_64 / aarch64) と Intel Mac (x86_64) の CLI ビルド設定がある
  When  v* タグをプッシュして Release ワークフローを実行する
  Then  pdfukei-cli-macos-x86_64.tar.gz、pdfukei-cli-linux-x86_64.tar.gz、pdfukei-cli-linux-aarch64.tar.gz が GitHub Release に公開され、SHA256SUMS.txt と attest-build-provenance に含まれる
  And   生成される Homebrew Formula (Formula/pdfukei.rb) に on_macos (on_arm / on_intel) と on_linux (on_arm / on_intel) の各 URL と SHA-256 が出力される

Scenario: 新規ターゲットのチェックサム欠落時やクロスビルド不備時に不正なマニフェストを公開しない
  Given リリース対象ターゲットのいずれかのアーカイブまたは SHA-256 が欠落したチェックサムファイルがある
  When  scripts/render-package-manifests.py を --homebrew-dir 指定で実行する
  Then  不足アセット名を含むエラーメッセージを出して非ゼロ終了し、不完全な Formula/pdfukei.rb を出力しない
  And   Cask (macOS GUI) や既存の Windows / macOS arm64 アーカイブ名は破壊されない
```

## 受け入れ基準
- [x] `.github/workflows/release.yml` で以下の CLI リリースアーカイブが生成され、既存の `pdfukei-cli-macos-arm64.tar.gz`・`pdfukei-cli-windows-x86_64.zip` とあわせて `SHA256SUMS.txt` および `actions/attest-build-provenance` の対象になる:
  - `pdfukei-cli-macos-x86_64.tar.gz`
  - `pdfukei-cli-linux-x86_64.tar.gz`
  - `pdfukei-cli-linux-aarch64.tar.gz`（または対象環境に応じたクロスコンパイル／ARM ランナー）
- [x] `scripts/render-package-manifests.py` が上記新アセットの SHA-256 を必須検証し、`Formula/pdfukei.rb` に `on_macos`（`on_arm` / `on_intel`）および `on_linux`（`on_arm` / `on_intel`）ブロックを出力する（`Casks/pdfukei.rb` の挙動は維持、あるいは非対応環境での明示条件を維持）。
- [x] `update-homebrew-tap` ジョブでレンダリングされた `Formula/pdfukei.rb` が macOS 上で `brew install` / `brew test` をパスし、Ruby 構文チェックに通る。
- [x] `README.md`・`docs/index.html`・`docs/guide.html` の対応環境表が Linux / Intel Mac CLI 配布対応に更新されている（Linux GUI は引き続きスコープ外・ソースビルドのみであることを明記）。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- リリースワークフローのアーカイブ生成コマンドと同等の手順で対象バイナリをパッケージ化し、展開後のバイナリで `--version` と簡易 PDF 分割コマンドが終了コード 0 で動作することを確認する。
- `scripts/render-package-manifests.py` で生成したマルチアーキ `Formula/pdfukei.rb` に対し `ruby --disable-gems -c` およびローカル tap 経由の `brew info` / `brew install` / `brew test` が通ることを確認する。

### 統合テスト
- `scripts/render-package-manifests.py` のテストスイートで、全プラットフォーム揃った `SHA256SUMS.txt` からの Scoop JSON / Homebrew Formula / Cask 生成出力をアサートし、各ターゲット URL とハッシュのペアが入れ替わっていないことを検証する。

### 単体テスト
- `render-package-manifests.py` に対し、新規追加アセット（`macos-x86_64` / `linux-x86_64` / `linux-aarch64`）のいずれか 1 つが欠落した場合に非ゼロ終了する異常系テストを追加する。

## 実装アプローチ
- **Outside-In**: まずリリース成果物名・チェックサム検証契約・マルチアーキ `Formula/pdfukei.rb` の出力期待値をテストで固定し、次に `render-package-manifests.py` のマルチアーキ対応、最後に `.github/workflows/release.yml` のビルドジョブを拡張する。
- **Red-Green-Refactor**: 不足チェックサム・マルチアーキ Formula 出力検証（Red）を用意してレンダラとワークフローを実装（Green）し、ワークフロー内の重複 tar 梱包やターゲット名定義を整理する（Refactor）。

## 見積もり
5 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- **スコープの境界**: 本 PBI は CLI のみに絞った垂直スライスであり、Linux Desktop GUI（`.deb` / `.AppImage` / WebKitGTK 依存問題）および Intel Mac GUI のビルド済み配布は含まない（必要なら別 PBI として切り出す）。
- **Intel Mac ビルド手段**: GitHub Actions の Intel macOS ランナー廃止・枠縮小の影響を受けないよう、`macos-latest`（Apple Silicon）上で `rustup target add x86_64-apple-darwin` を使ったクロスコンパイル（ピュア Rust 完結のため C 依存なし）を第一候補として確認する。
- **Linux ビルドと glibc 互換**: `ubuntu-latest`（あるいは古めの安定ベースイメージ / `musl` 静的リンク検討）でビルドする際、極端に新しい glibc に依存しないか、あるいは `x86_64-unknown-linux-musl` / `ubuntu-22.04` 等どちらが適切か設計時に選定する。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "x86_64-apple-darwin|linux-gnu|linux-musl" .github/ scripts/
cat .github/workflows/release.yml
```
2026-12-05 時点では該当ターゲットの定義がない（0 件）ことを確認済み。

### 実装手順
1. `scripts/render-package-manifests.py` の異常系・正常系テストを用意し、マルチアーキ `Formula/pdfukei.rb` 出力仕様と必須アセット一覧を固定する。
2. `scripts/render-package-manifests.py` を拡張して `pdfukei-cli-macos-x86_64.tar.gz`・`pdfukei-cli-linux-x86_64.tar.gz`・`pdfukei-cli-linux-aarch64.tar.gz` のパースと `on_macos` / `on_linux` Formula 生成を実装する。
3. `.github/workflows/release.yml` に Linux（`x86_64` / `aarch64`）ビルドジョブと `build-macos` 内の `x86_64-apple-darwin` クロスコンパイル（またはマトリクス化）を追加し、`publish-release` の `needs` と `SHA256SUMS.txt`・`attest-build-provenance` に連動させる。
4. `README.md`・`CHANGELOG.md`・`docs/index.html`・`docs/guide.html` の対応表を更新し、`make check` および `cargo test --workspace` をパスさせる。

### 落とし穴
- `armaniacs/homebrew-pdfukei` の Formula をマルチアーキ対応へ更新した際、過去のリリース（`v0.9.1` など Linux / Intel Mac アーカイブが存在しないタグ）に対して `render-package-manifests.py` を流すと必須アセット欠落エラーになるため、新方式は次回リリース以降から適用される点に留意すること。
- `ubuntu-latest` 上で `aarch64-unknown-linux-gnu` をクロスコンパイルする場合は `gcc-aarch64-linux-gnu` リンカ設定（`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER`）が必要になるため、GitHub Actions の `ubuntu-24.04-arm` ランナーまたはリンカ明示のどちらを採るか事前に確認すること（ただし `pdfukei` は `bindgen` 等を含まないピュア Rust 構成）。
- `publish-release` の `needs` 配列に新しいビルドジョブを追加し忘れると、一部アーカイブが揃わないまま `SHA256SUMS.txt` とリリース公開が走ってしまう。

## Definition of Done
- [x] 全 BDD シナリオに対応する自動テスト（レンダラ単体・統合テスト・構文検証）が実装されパスする
- [x] `.github/workflows/release.yml` の全ジョブ依存関係と成果物名が整合している
- [x] コードレビュー完了
- [x] `make check` および `cargo test --workspace` パス
- [x] `README.md`・`CHANGELOG.md`・`docs/` 対応表更新済み
