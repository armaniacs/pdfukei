# PBI: GitHub Pages への Homebrew / Scoop 導入導線追加

> **ステータス**: `DONE`（PR 作成・マージでクローズ）
> **既実装確認（2026-12-05）**: `grep -rnE "brew|scoop|homebrew-pdfukei" docs/` で 0 件（未実装）であることを確認済み。`README.md` のみ Homebrew / Scoop 手順へ更新済みで、公開 Web サイト（`docs/index.html`・`docs/guide.html`）は GitHub Releases 直接ダウンロード案内のみになっている。

## ユーザーストーリー
新規利用者（macOS / Windows ユーザー）として、公式サイトと利用ガイド（GitHub Pages）上で Homebrew / Scoop を使ったインストール手順をすぐに見つけてコピー＆実行したい、なぜなら手動での zip 展開や配置・アップデートの手間を省き、パッケージマネージャ経由で迷わず安全に導入・更新できるから。

## 優先度
- 順位: 01 / 4
- RICEスコア: 160（Reach=80 / Impact=1.0 / Confidence=100% / Effort=0.5）
- 根拠: Homebrew Tap（`armaniacs/homebrew-pdfukei`）と Scoop Bucket（`bucket/`）自体はすでに整備済みであり、最小工数で公式サイト訪問者全体の導入体験を即改善できる（他 PBI への依存なし）。

## ビジネス価値
- GitHub Pages 経由で訪れるユーザーが手動アーカイブ配置なしで `pdfukei`（CLI / GUI）を導入・追従でき、初回起動までの離脱を減らす。
- Homebrew 7.0 以降の `brew trust armaniacs/pdfukei` や Scoop の `pdfukei-gui` シム仕様、未署名アプリの Gatekeeper / SmartScreen 案内を同一ページ上で整合させることで問い合わせ・混乱を防ぐ。

## BDD受け入れシナリオ

```gherkin
Scenario: GitHub Pages サイトで日本語・英語双方の Homebrew / Scoop 導入手順を確認できる
  Given ユーザーが docs/index.html または docs/guide.html をブラウザで開いている
  When  言語設定を日本語または英語に切り替えてインストールセクションを確認する
  Then  Homebrew (brew install armaniacs/pdfukei/pdfukei / --cask / brew trust armaniacs/pdfukei) と Scoop (scoop bucket add pdfukei / scoop install pdfukei / pdfukei-gui) の正確なコマンドが表示される
  And   表示文言とコマンド例が data-ja と data-en の双方で欠落や不整合なく切り替わる

Scenario: GitHub Releases 手動導入や未署名初回起動ガイダンスと矛盾せずレスポンシブに表示される
  Given ユーザーがモバイル幅または狭い画面で docs/index.html または docs/guide.html を表示している
  When  パッケージマネージャ導入用のコマンドブロックまでスクロールする
  Then  既存の GitHub Releases ダウンロード導線・初回起動セキュリティ確認案内が維持されたまま、コマンドブロックがレイアウト崩れや横はみ出しを起こさずに閲覧できる
```

## 受け入れ基準
- [x] `docs/index.html` のインストール導線セクションに、既存の GitHub Releases 手動導入と並べて Homebrew（CLI / Cask）および Scoop（CLI / GUI）の導入手順（`data-ja` / `data-en` 両対応）が追加されている。
- [x] `docs/guide.html` の「1. インストールと起動」セクションに Homebrew Tap・Scoop Bucket の具体的コマンド、Homebrew 7.0+ 向けの `brew trust armaniacs/pdfukei` 注記、および Scoop での `pdfukei` / `pdfukei-gui` 共存説明が日英両対応で記載されている。
- [x] `README.md` のインストール節とコマンド表記（`armaniacs/pdfukei/pdfukei`, `https://github.com/armaniacs/pdfukei`, `pdfukei/pdfukei-gui`）が完全一致している。
- [x] `docs/styles.css` においてコマンド `<pre><code>` ブロックがデスクトップ・モバイル幅のどちらでも適切に折り返し／横スクロール可能であり、ページ全体の横溢れを起こさない。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- ブラウザ（またはローカル HTTP サーバ＋ヘッドレスブラウザ）で `docs/index.html` と `docs/guide.html` を開き、日英切替時にすべてのパッケージマネージャ導線テキストが正しく切り替わり、モバイル幅（例: 375px）で水平スクロールが発生しないことを確認する。

### 統合テスト
- HTML 内の全 `data-ja` / `data-en` 属性の対応チェック、`docs/site.js` の言語切替処理との整合性、および `docs/index.html`・`docs/guide.html`・`README.md` 間でのコマンド文字列一致をスクリプトで確認する。

### 単体テスト
- ドキュメント内に壊れた相対リンクや未閉鎖タグ、誤ったリポジトリ URL（`armaniacs/homebrew-pdfukei` / `armaniacs/pdfukei`）が含まれないことを検証する。

## 実装アプローチ
- **Outside-In**: まず公開ページ上の期待状態（コマンド文字列・日英対訳・レイアウト制約のチェック）を決め、次に `docs/index.html`・`docs/guide.html`・`docs/styles.css` を最小限に更新して検証する。
- **Red-Green-Refactor**: 検証スクリプトで `brew`/`scoop` 未記載および属性漏れ（Red）を確認した上でコンテンツとスタイルを追加（Green）し、日英表現と CSS トークンの重複・余白を整える（Refactor）。

## 見積もり
2 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: なし（`armaniacs/homebrew-pdfukei` と `bucket/` はすでに公開・マージ済み）。
- **日英切り替え仕様**: `docs/site.js` は `data-ja` / `data-en` 属性とボタン切替で表示を書き換えるため、見出し・説明文・注記まで漏れなく両属性を付与する。コマンドブロックそのものは属性なしまたは同一表示でよい。
- **表記の一貫性**: Windows の `scoop install pdfukei/pdfukei-gui` では `pdfukei-gui` シムとスタートメニュー登録（`pdfukei`）が作成されること、macOS の Homebrew 7.0+ では必要に応じ `brew trust armaniacs/pdfukei` が要ることを `README.md` と揃える。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "brew|scoop|homebrew-pdfukei" docs/
```
2026-12-05 時点では `docs/` 配下に該当記述がない（0 件）ことを確認済み。

### 実装手順
1. 受け入れチェック（`docs/index.html`・`docs/guide.html` に `brew install armaniacs/pdfukei/pdfukei` と `scoop bucket add pdfukei` が日英要素付きで存在すること、全要素に `data-ja`/`data-en` が揃うこと）を作成する。
2. `docs/index.html` の「今すぐ pdfukei を使い始める」セクション（`.install-paths` 周辺）に Homebrew / Scoop 導入パスを追加し、`data-ja` / `data-en` を記述する。
3. `docs/guide.html` の「1. インストールと起動」セクションに Homebrew Tap / Scoop Bucket 節を追加し、既存の「GitHub Releases から導入する」「初回起動時に警告が出た場合」と整合させる。
4. `docs/styles.css` でコードブロック・インストールカード幅を調整し、狭い画面幅でも崩れないことを確認する。
5. `make check` および `cargo test --workspace`、ブラウザ表示確認を完了させる。

### 落とし穴
- `docs/site.js` の言語切替では `data-ja` / `data-en` が片方欠けると日本語と英語が混在した表示になるため、新しく追加したテキスト要素すべてに両属性を設定すること。
- コマンド内に `$` や `>` などのプロンプト記号を含めるとコピー＆ペースト時にそのまま実行失敗するため、素のコマンドのみ記述すること。
- `<pre><code>` に長い URL（`https://github.com/armaniacs/pdfukei`）を含むため、`overflow-x: auto` や `min-width: 0` を付けないと CSS Grid / Flex カラムがモバイル幅で突き抜ける場合がある。

## Definition of Done
- [x] `docs/index.html`・`docs/guide.html` の日英表示とコマンド導線が受け入れ基準をすべて満たす
- [x] モバイル幅・デスクトップ幅双方でレイアウト崩れがないことを目視／自動チェックで確認済み
- [x] `README.md` のインストール表記と齟齬がない
- [x] コードレビュー完了
- [x] `make check` および `cargo test --workspace` パス
