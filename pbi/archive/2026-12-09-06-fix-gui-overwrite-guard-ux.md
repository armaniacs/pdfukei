# PBI: GUI上書きガードの利用者向け文言とアプリ内force選択

## ユーザーストーリー
GUI利用者として、出力先に既存ファイルがあるときにアプリ内で上書き可否を選べて、日本語で理由が分かってほしい、なぜなら存在しない `--force` フラグを案内されても対処できず、既存ファイルを残したいのにどうすればよいか分からないから。

## ビジネス価値
- C1で導入した上書きガード（既定で拒否）がGUIで「行き止まりエラー」にならず、利用者がその場で判断できる。測定方法: 既存出力ありのGUIバッチ実行で、(a) 日本語の理由表示、(b) 上書き実行／中止の選択、のE2Eが通ること。

## BDD受け入れシナリオ

```gherkin
Scenario: 既存出力があると日本語で理由が分かる
  Given 出力先に既存の `_single.pdf` がある
  When  GUIの一括処理を実行する（上書き未選択）
  Then  「出力ファイルが既にあります」等の日本語理由が返り、`--force` のようなCLI用語が含まれない

Scenario: アプリ内で上書きを選べる
  Given 出力先に既存の `_single.pdf` がある
  When  GUIで上書きを有効にして一括処理を実行する
  Then  分割が成功し、出力が新しい内容に置き換わる

Scenario: 入力と同一パスは上書き有効でも拒否される
  Given 出力先が入力と同一絶対パスになる指定である
  When  上書き有効でもGUIの一括処理を実行する
  Then  日本語理由で拒否され、入力ファイルは破壊されない
```

## 受け入れ基準
- [x] `OutputExists` / `OutputSameAsInput` が `format_gui_error` で日本語化され、`other` 素通しにならない
- [x] フロントエンド（`gui/dist/app.js`）に上書き選択UIがあり、`invoke("process_batch", {…, force: true/false })` を渡す
- [x] 上書き未選択＋既存出力ありは日本語理由で失敗扱いになり、既存ファイルが温存される
- [x] 上書き選択＋既存出力ありは成功し、出力内容が置き換わる
- [x] 同一絶対パスは `force` 有無にかかわらず拒否される（既存ガードの維持）
- [x] `tests/docs_site.rs`・`cli_help_parity` を含む `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存出力ありのGUIバッチで、日本語理由つき失敗→上書き有効で成功、の利用者シナリオテスト

### 統合テスト
- `format_gui_error(OutputExists)` / `(OutputSameAsInput)` が日本語かつCLI用語なしであることのテスト
- `process_batch` に `force: Some(true/false)` を渡したときの分岐テスト（既存の `batch_output_guard_*` テストを拡張）

### 単体テスト
- 文言テスト（`--force` 文字列を含まないこと）
- `force: None` は `false` 扱い（後方互換）のテスト

## 実装アプローチ
- **Outside-In**: E2E（日本語理由＋上書き成功）の失敗を確認してから実装
- **Red-Green-Refactor**: バックエンド文言→フロント配線の順にTDD
- **リファクタリング**: グリーン後に重複文言があれば集約

## 見積もり
3ストーリーポイント（要チームでの見積もり。バックエンド＋ゼロビルドJS＋テスト）

## 技術的考慮事項
- 依存関係: なし（C1実装 `63ee2ae` の後続）。C2/C3と触る範囲が重ならない
- テスタビリティ: バックエンドは既存の `batch_output_guard_*` パターンで単体テスト可能。フロントは `node --test gui/tests/` に追加
- 非機能要件: 文言は日本語UIに合わせる。`gui/dist/` はバンドラ不要・`package.json` 禁止（`architecture_guard`）を維持。新規npm依存の追加禁止

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること。2026-12-09時点で未実装を確認済み）
```bash
grep -n "OutputExists\|OutputSameAsInput" gui/src-tauri/src/main.rs  # 0件のはず（素通し中）
grep -n "force" gui/dist/app.js  # 0件のはず（未配線）
grep -n "fn format_gui_error" gui/src-tauri/src/main.rs  # 81行目付近、other素通しは97行目付近
```

### 実装手順
1. E2E相当の失敗テストを書く（日本語理由＋上書き成功の2件）
2. `format_gui_error`（`gui/src-tauri/src/main.rs:81`）に `OutputExists` / `OutputSameAsInput` の日本語分岐を追加し、テストをグリーンにする
3. `process_batch`（`gui/src-tauri/src/main.rs:321`、`force: Option<bool>` は327行目）の呼び出し側に、フロントから `force` を受け渡す（`None`→`false` 維持）
4. `gui/dist/app.js` に上書き選択UIを追加し、`invoke("process_batch", …)` に `force` を含める。`gui/tests/*.mjs` に配線テストを追加
5. `make ci` で全体検証

### 落とし穴
- `gui/dist/` に `package.json` / `node_modules` を作らない（`architecture_guard` が検出する）
- エラー文言にCLI用語（`--force`、`-o` 等）を混ぜない。テストで assert すること
- `force: None` の既定 `false` を変えない（既存フロントとの互換）

## Definition of Done
- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（Pages利用ガイドの一括処理節に上書き選択の説明。`README.md`・`CHANGELOG.md` のUnreleased追記）
