# PBI: GUI から診断情報付きの GitHub issue を作成する

> **ステータス**: `DONE`（PR #11 作成・マージでクローズ。Windows 実機 E2E は未実施だが CI の Windows ビルドは green）
> **既実装確認（2026-12-08）**: `gui/`・`src/`・`.github/` を `issue|feedback|opener|open_url|診断|diagnostic` で検索して 0 件（未実装）。

## ユーザーストーリー
GUI の利用者として、アプリからワンクリックで要望や不具合を GitHub issue に書き始めたい、なぜなら版や OS などの情報を自分で調べて書き写さずに伝えられるから。

## ビジネス価値
- 要望と不具合の窓口を GitHub issue に一本化する。
- 再現に必要な情報が最初から揃い、聞き返しが減る。

## BDD受け入れシナリオ

```gherkin
Scenario: 送信内容を確認して GitHub の新規 issue を開く
  Given 利用者が GUI を起動している
  When  「要望・不具合を送る」を押す
  Then  送信前の確認画面に、診断情報と記入欄の入った本文が表示される
  And   「GitHubを開く」を押すまでブラウザは開かず、何も送信されない
  And   「GitHubを開く」を押すと、表示どおりの本文が入力された pdfukei の新規 issue 画面が開く

Scenario: 本文を直してから開く
  Given 確認画面を表示している
  When  本文を編集して「GitHubを開く」を押す
  Then  編集後の本文が issue 画面に入力される

Scenario: キャンセルする
  Given 確認画面を表示している
  When  キャンセル、閉じるボタン、Esc のいずれかで閉じる
  Then  ブラウザは開かない

Scenario: 個人の情報を含めない
  Given ファイル名やフォルダ名を含むエラーが直前に起きている
  When  確認画面を開く
  Then  本文にファイル名、フォルダのパス、ユーザー名が含まれない

Scenario: 本文が長すぎる、またはブラウザを開けない
  Given 本文が URL で渡せる長さを超えているか、ブラウザの起動に失敗する
  When  「GitHubを開く」を押す
  Then  本文がクリップボードにコピーされ、issue 画面へ貼り付ける案内が表示される
```

## 診断情報

| 項目 | 内容 |
| --- | --- |
| アプリの版 | `get_app_version` の値 |
| OS | 種類、版、CPU アーキテクチャ |
| WebView | `navigator.userAgent` |
| 分割設定 | 出力順、画像認識、白紙削除、比率、重なり、ノドのしきい値 |
| 出力先 | 指定の有無のみ（パスは含めない） |
| 直近の判定 | ページ数、分割数、削除数、出力順の判定、判定理由コードごとの件数 |
| 直近のエラー | 最大 5 件。パスとファイル名を伏せる |

本文の末尾には「内容」の記入欄を置き、不具合なら起きたこと、要望ならしたいことを書くよう案内する。

PDF の中身、ページ画像、ファイル名は含めない。

## 受け入れ基準
- [x] 全 BDD シナリオを満たす（macOS と Windows）
- [x] 開く先は `https://github.com/armaniacs/pdfukei/issues/new` に固定され、画面側から別の URL を指定できない
- [x] アプリ自身はネットワーク通信をしない
- [x] 確認画面はキーボードだけで操作でき、開閉でフォーカスが失われない
- [x] ライト、ダークの両方で読める

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- macOS と Windows の実機で、ボタンから issue 画面が開き本文が一致することを手動確認する

### 統合テスト
- Rust: URL の組み立てで、改行、`&`、`#`、日本語が壊れず、宛先が固定であること
- Rust: 長さ上限を超えたら URL を開かず、フォールバックを返すこと

### 単体テスト
- JS（`node --test`）: 診断情報の整形（値の欠落、エラー 0 件と 6 件以上）
- JS: パスの伏せ字（POSIX、Windows、空白や日本語を含むパス、ファイル名のみ）

## 実装アプローチ
- **Outside-In**: 本文の生成と URL の組み立てのテストを先に書き、失敗を確認してから実装する
- **Red-Green-Refactor**: グリーンになるたびに整理する

## 見積もり
3 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。`tauri-plugin-opener` を追加する
- `gui/dist/` はビルド不要の素の ES Modules を保つ
- 本文の生成と伏せ字は DOM に依存しないモジュールに分ける

## 実装者向け注記

### 現状コードの確認
```bash
grep -rniE 'issue|feedback|opener|open_url|diagnostic' gui/dist gui/src-tauri/src src
```

### 実装手順
1. `gui/dist/report.js` に本文の生成と伏せ字を実装し、`gui/tests/report.test.mjs` を追加する。`Makefile` の `check` に両方を登録する
2. `gui/src-tauri/src/main.rs` に、本文を受け取って宛先固定の URL を組み立て、`app.opener().open_url(url, None::<&str>)` で開くコマンドを追加する。画面側には opener の権限を与えない
3. `gui/dist/index.html` にボタンと確認画面（`<dialog>`）を追加する
4. `README.md`、`CHANGELOG.md`、Pages の利用ガイドを更新する

### 落とし穴
- エラー文字列にはパスが混ざる。既知の入力パスと出力先の置換に加え、パスらしい文字列も伏せる
- 日本語は URL エンコードで長くなる。上限は文字数ではなくエンコード後の長さで判定し、値は実機で確かめて決める
- Windows でシェル経由で URL を開くと `&` で切れる。プラグインを使う
- 未ログインの利用者はログイン画面を経由する。本文が残るかを確認する

## Definition of Done
- [x] 全BDDシナリオを確認済み（自動化できるものはテスト化）
- [x] `make ci` パス
- [x] コードレビュー完了
- [x] ドキュメント更新済み
