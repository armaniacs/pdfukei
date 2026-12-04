# PBI: Windows バイナリのコード署名と SmartScreen 対策

> **ステータス**: `ON HOLD`（保留・スキップ対象）
> **発動条件**: 有償契約（Azure Trusted Signing 月額 $9.99〜）または外部 OSS 審査（SignPath.io 等）と本人確認手続きを伴うため、**オーナーから明示的な発動指示がない限り着手・自律実装をスキップすること**。
> **既実装確認（2026-12-04）**: `.github/`・`scripts/`・`gui/src-tauri/` に対して `signtool` / `signpath` / `trusted-signing` を検索し、未実装であることを確認済み。

## ユーザーストーリー
Windows 利用者として、GitHub Releases からダウンロードした `pdfukei.exe`（および CLI 版）を SmartScreen の「Windows によって PC が保護されました」警告なしで起動したい、なぜなら警告画面での不安や「詳細情報 → 実行」の手間をなくしてすぐに使い始められるから。

## ビジネス価値
- Windows 10 / 11 の初回起動時に表示される不明な発行元警告を減らし（または解消し）、ダウンロード後の離脱率を下げる。
- 発行元名と改ざん検証を OS レベルで保証し、学校・職場など保守的な PC 環境でも導入しやすくする。

## BDD受け入れシナリオ

```gherkin
Scenario: 署名・タイムスタンプ済みの Windows バイナリを公開できる
  Given 採用した署名方式（Azure Trusted Signing または SignPath.io OSS 等）の認証情報が設定されている
  When  v* タグがプッシュされ Release ワークフローの build-windows ジョブが完了する
  Then  pdfukei-gui-windows-x86_64.zip 内の pdfukei.exe（および CLI バイナリ）に Authenticode 署名と RFC 3161 タイムスタンプが付与される
  And   PowerShell の "Get-AuthenticodeSignature" で Status が Valid と判定される

Scenario: 署名資格情報が未設定・署名失敗時に安全な挙動をとる
  Given PR ビルドなどの通常 CI、または署名必須のリリースタグで資格情報が不正な状態である
  When  build-windows またはローカルの cargo build を実行する
  Then  通常の CI とローカル開発ビルドは署名なしで成功する
  And   署名必須のリリースビルドで署名またはタイムスタンプ付与が失敗した場合は未署名アーカイブを公開せずジョブを失敗させる
```

## 受け入れ基準
- [ ] 署名方式をオーナーが選定・契約/審査完了している（候補: SignPath.io OSS 無料プラン または Azure Trusted Signing）。
- [ ] `.github/workflows/release.yml` の `build-windows` ジョブで、`Compress-Archive` 実行**前**に `target/release/pdfukei.exe` および `staging-gui/pdfukei.exe` へ Authenticode 署名＋RFC 3161 タイムスタンプを付与する。
- [ ] PowerShell の `(Get-AuthenticodeSignature <path>).Status -eq 'Valid'` および `StatusMessage` の検証が CI 上で成功する。
- [ ] 通常 CI（`.github/workflows/ci.yml`）とローカル `cargo build --release -p pdfukei-gui` に不要な Secrets 依存を増やさない。
- [ ] [docs/index.html](docs/index.html)・[docs/guide.html](docs/guide.html)・[README.md](README.md) の Windows SmartScreen 注記を実態に合わせて更新する。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 署名済みリリースアーカイブ `pdfukei-gui-windows-x86_64.zip` / `pdfukei-cli-windows-x86_64.zip` を展開し、`Get-AuthenticodeSignature` で `Status == Valid` とタイムスタンプ証明書の存在を検証する。

### 統合テスト
- Windows ワークフローのパッケージング前段で、バイナリ署名ステップ → `Get-AuthenticodeSignature` 検証 → `Compress-Archive` の順序が正しく実行されることを確認する。

### 単体テスト
- 署名対象ファイル一覧や設定バリデーションをスクリプト化する場合は、対象不在・引数エラー時に非ゼロ終了することをテストする。

## 実装アプローチ
- **Outside-In**: まず「展開済み `.exe` の `Get-AuthenticodeSignature` が `Valid`」という検証基準を定義し、選定した署名プロバイダ（Azure Trusted Signing / SignPath.io）の署名ステップとエラーハンドリングを組み込む。
- **Red-Green-Refactor**: 署名検証が未署名時に失敗する状態（Red）を確認し、署名ステップ接続（Green）後、CLI/GUI 双方の署名ステップ重複を整理する（Refactor）。

## 見積もり
5 ストーリーポイント（要チームでの見積もり／署名サービス契約・本人確認審査のリードタイムは別途）

## 技術的考慮事項
- **コスト・契約前提**: Azure Trusted Signing（月額 $9.99 USD〜、Microsoft 本人確認審査が必要）または SignPath.io（公開 OSS 向け無料審査プランあり。ただしリポジトリ運用要件・承認フローの条件あり）。オーナーの明示的な発動指示まで着手しない。
- **SmartScreen 評価仕様**: 通常の OV 署名付きバイナリでも、配布初期はダウンロード実績が蓄積されるまで SmartScreen が表示されることがある（Azure Trusted Signing は比較的初期評価が付きやすい傾向がある）。ドキュメント更新時は過度に断定しないこと。
- **認証方式**: Azure 利用時は長寿命シークレットではなく GitHub OIDC（Federated Identity）を優先する。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "signtool|signpath|trusted-signing|AZURE_" .github/ scripts/ gui/src-tauri/
```
2026-12-04 時点では未実装であることを確認済み。

### 実装手順
1. オーナーが決定した署名方式（Azure Trusted Signing または SignPath.io）に必要な権限・OIDC 設定または Secrets をドキュメント化する。
2. `.github/workflows/release.yml` の `build-windows` ジョブにおいて、`Copy-Item target/release/pdfukei-gui.exe staging-gui/pdfukei.exe` の直後（かつ `Compress-Archive` の前）に署名ステップを追加する。
3. 署名直後に `Get-AuthenticodeSignature` で `Status -eq 'Valid'` と `TimeStamperCertificate -ne $null` をアサートする検証ステップを追加する。
4. [docs/index.html](docs/index.html)・[docs/guide.html](docs/guide.html)・[README.md](README.md) の Windows 未署名注記を更新し、`make check` をパスさせる。

### 落とし穴
- `Compress-Archive` で zip を作成した後に元バイナリだけ署名しても配布 zip には入らない（必ず zip 化前に署名すること）。また `staging-gui/pdfukei.exe` へリネーム後に署名する（元のパスのまま署名してコピー忘れしないよう注意）。
- RFC 3161 タイムスタンプを付与しないと、署名証明書の有効期限切れ後に過去のリリースバイナリすべてが無効扱いになる。
- Tauri CLI (`tauri build`) 以外の素の `cargo build --release -p pdfukei-gui` でビルドしているため、バイナリ署名ステップを明示的に挟む必要がある。

## Definition of Done
- [ ] 署名・タイムスタンプ付与済みのバイナリに対する `Get-AuthenticodeSignature` 検証が CI でパスする
- [ ] 署名失敗時に未署名バイナリを公開しないフェイルセーフが確認済み
- [ ] コードレビュー完了
- [ ] `make check` および `cargo test --workspace` パス
- [ ] `README.md`・`CHANGELOG.md`・GitHub Pages ドキュメント更新済み
