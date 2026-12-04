# PBI: macOS アプリのコード署名と Apple 公証（Notarization）対応

> **ステータス**: `ON HOLD`（保留・スキップ対象）
> **発動条件**: 有償契約（Apple Developer Program 年額 $99）を伴うため、**オーナーから明示的な発動指示がない限り着手・自律実装をスキップすること**。
> **既実装確認（2026-12-04）**: `.github/`・`scripts/`・`gui/src-tauri/` に対して `codesign` / `notarytool` / `stapler` / `APPLE_CERTIFICATE` を検索し、未実装であることを確認済み。

## ユーザーストーリー
macOS 利用者として、GitHub Releases からダウンロードした `pdfukei.app` を Gatekeeper 警告なしでそのまま起動したい、なぜなら初回起動時の許可手順や心理的ハードルをなくして安心して使い始められるから。

## ビジネス価値
- macOS 15（Sequoia）以降で求められる「システム設定 → プライバシーとセキュリティ → このまま開く」や `xattr -dr com.apple.quarantine` 操作を不要にする。
- 公開サイト・利用ガイドからのダウンロード後に起動を諦める離脱を減らし、初回 PDF 分割までの到達率を高める。

## BDD受け入れシナリオ

```gherkin
Scenario: 署名・公証済みの macOS アプリを Gatekeeper 警告なしで起動できる
  Given Apple Developer ID 証明書と公証用クレデンシャルが GitHub Secrets に登録されている
  When  v* タグがプッシュされ Release ワークフローの build-macos ジョブが完了する
  Then  pdfukei-gui-macos-arm64.app.zip 内の pdfukei.app に Hardened Runtime 署名と Notarization ステープルが付与される
  And   展開した pdfukei.app に対する "spctl --assess --type execute --verbose" が accepted を返す

Scenario: 署名用クレデンシャル未設定時に開発ビルド・リリースの挙動が明確に制御される
  Given ローカル開発環境または署名 Secrets 未設定の環境である
  When  通常の CI やローカルの ./scripts/build-macos-app.sh を実行する
  Then  通常の開発・CI ビルドは署名ステップなしで正常終了する
  And   署名有効化時のリリースタグビルドで証明書の読み込みまたは公証に失敗した場合は未署名バイナリを公開せずジョブを失敗させる
```

## 受け入れ基準
- [ ] macOS リリースジョブ（`.github/workflows/release.yml` の `build-macos`）で、一時 Keychain に `Developer ID Application` 証明書を読み込み、`--options runtime` 付きで `pdfukei.app`（内部バイナリ含む）へ署名する。
- [ ] `xcrun notarytool submit --wait` で Apple 公証に合格し、`xcrun stapler staple dist/pdfukei.app` でオフライン検証可能な公証チケットを添付する。
- [ ] `codesign --verify --deep --strict --verbose=2 dist/pdfukei.app` と `xcrun stapler validate dist/pdfukei.app` が CI 上で成功する。
- [ ] 署名・公証後に `ditto -c -k --sequesterRsrc --keepParent` で `pdfukei-gui-macos-arm64.app.zip` を作成し、CLI バイナリの署名方針も揃える。
- [ ] [docs/index.html](docs/index.html)・[docs/guide.html](docs/guide.html)・[README.md](README.md) の macOS 未署名注記を公証済みの記述へ更新する。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- リリースアーカイブ `pdfukei-gui-macos-arm64.app.zip` を別ディレクトリへ展開し、`spctl --assess --type execute --verbose` と `xcrun stapler validate` が通ることを検証する。
- 未署名リリース時との比較として、通常の `./scripts/e2e-gui.sh` が引き続きローカルで動作することを確認する。

### 統合テスト
- `scripts/build-macos-app.sh` または署名補助スクリプトが、必要な環境変数が揃っているときだけ署名処理を実行し、欠けている場合の方針（ローカルスキップ vs リリース失敗）を正しく分岐するテストを用意する。

### 単体テスト
- 必須環境変数（証明書 Base64・パスワード・Team ID 等）のバリデーションや一時 Keychain 名解決ロジックがある場合は単体テストで欠損時エラーを検証する。

## 実装アプローチ
- **Outside-In**: まずリリース成果物の検証コマンド（`codesign --verify` / `stapler validate` / `spctl`）とスクリプト契約を定義し、署名・公証手順を実装してからワークフローへ接続する。
- **Red-Green-Refactor**: Secrets 未設定・不正時（Red）のフェイルセーフを先に確認し、署名/公証実装（Green）後に一時 Keychain 削除やクリーンアップ整理（Refactor）を行う。

## 見積もり
5 ストーリーポイント（要チームでの見積もり／Apple Developer Program 登録・App Store Connect API キー発行の事前手続きは別途）

## 技術的考慮事項
- **有償前提**: Apple Developer Program（年額 $99 USD）の契約が必要。オーナーによる契約・発動宣言までは着手しない。
- **依存関係**: Tauri / WebView アプリの Hardened Runtime 要件に合う `entitlements.plist` が必要になる場合がある。
- **Secrets 管理**: `APPLE_CERTIFICATE_P12_BASE64`, `APPLE_CERTIFICATE_PASSWORD`, および App Store Connect API キー（`APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`, `APPLE_API_KEY_BASE64`）を GitHub Actions Secrets で管理する。
- **セキュリティ**: ジョブ終了時（`if: always()`）に一時 Keychain と秘密鍵ファイルを必ず削除する。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "codesign|notarytool|stapler|APPLE_" .github/ scripts/ gui/src-tauri/
```
2026-12-04 時点では未実装であることを確認済み。

### 実装手順
1. E2E 検証スクリプト（展開後の `codesign --verify` / `xcrun stapler validate` / `spctl --assess` 確認）の期待値を定義する。
2. 署名・公証スクリプト（または `build-macos-app.sh` の署名オプション）で、必須環境変数不足時の分岐と一時 Keychain 作成・`--options runtime` 署名・`notarytool submit --wait`・`stapler staple` を実装する。
3. `.github/workflows/release.yml` の `build-macos` ジョブで署名・公証後に `ditto` パッケージングを実行するよう組み込む（`SHA256SUMS.txt` および `attest-build-provenance` の対象アーカイブが署名済みになる順序を維持）。
4. [docs/index.html](docs/index.html)・[docs/guide.html](docs/guide.html)・[README.md](README.md) の Gatekeeper 未署名注記を更新し、`make check` をパスさせる。

### 落とし穴
- `ditto` で `.app.zip` を作った**あと**に `.app` へ署名・ステープルしても zip 内へ反映されない。必ず「署名 → `notarytool` → `stapler staple` → `ditto` → `SHA256SUMS.txt`」の順で行うこと。
- `--options runtime`（Hardened Runtime）を付け忘れると Apple 公証が即座にリジェクトされる。
- `macos-latest` ランナー上で一時 Keychain をデフォルト化・検索リスト追加しないまま `codesign` を呼ぶと対話プロンプト待ちでハングする（`security set-key-partition-list -S apple-tool:,apple: -s -k ...` が必要）。

## Definition of Done
- [ ] 全 BDD シナリオに対応する検証が自動テスト・CI でパスする
- [ ] 未署名時のフェイルセーフと一時 Keychain のクリーンアップが検証済み
- [ ] コードレビュー完了
- [ ] `make check` および `cargo test --workspace` パス
- [ ] `README.md`・`CHANGELOG.md`・GitHub Pages ドキュメント更新済み
