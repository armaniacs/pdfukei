# PBI: バッチ入力検証の堅牢化（symlink安全な同一ガード＋重複入力検出）

## ユーザーストーリー
CLIで一括処理する利用者として、入力と出力の取り違えや同じファイルの重複指定を、書き込み前に分かりやすい理由で止めてほしい、なぜなら原本PDFの破壊や「既存ファイルがある」という見当違いのエラーで手戻りしたくないから。

## ビジネス価値
- データ損失ガード（C1導入）の穴（symlink迂回）と分かりにくい失敗（重複入力時の `OutputExists`）を塞ぐ。測定方法: symlink経由の同一指定・重複指定のいずれも、書き込み前に理由つきで拒否されるE2Eが通ること。

## BDD受け入れシナリオ

```gherkin
Scenario: symlink経由の同一入出力は拒否される
  Given 出力が入力のシンボリックリンク先と同一実体になる指定である
  When  単発またはバッチで分割を実行する
  Then  書き込み前に同一パスとして拒否され、入力ファイルは無変更である

Scenario: 存在しない親ディレクトリ配下の出力は従来通り扱える
  Given 出力先の親ディレクトリがまだ存在しない
  When  正規の別パスへ分割を実行する
  Then  従来通りガードを通過する（canonicalize失敗時のフォールバックで誤拒否しない）

Scenario: 同じ入力の重複指定は理由つきで止まる
  Given 同一入力ファイルを2回含むバッチ指定である
  When  `--force` なしでバッチを実行する
  Then  2件目が「重複指定」の理由で失敗扱いになり、1件目の出力は温存される
```

## 受け入れ基準
- [x] `ensure_writable_output` が実体ベース（`canonicalize`＋フォールバック）で同一判定し、symlink迂回を拒否する
- [x] 存在しないパス・権限不足時は現行の字句解決にフォールバックし、誤拒否・誤通過がない
- [x] バッチ入力の重複（同一絶対パスが2回以上）を実行前に検出し、理由つきで失敗扱いにする
- [x] 既存の `output_policy_unification`・`e2e_cli` を含む `make ci` が通る
- [x] 原子書込み（一時ファイル＋rename）は本PBIの対象外とし、将来検討として記録に残す

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- symlink同一指定・重複指定のバッチ実行で、書き込み前拒否＋入力無変更のシナリオテスト

### 統合テスト
- `ensure_writable_output` の symlink／不存在パス／通常パスの分岐テスト（一時ディレクトリ＋symlink使用）
- バッチ重複検出のテスト（同一パス2回、別パス混在、単発は対象外）

### 単体テスト
- `canonicalize` 失敗時のフォールバック分岐テスト
- 競合上書き（`--keep-pages 2` と `--split-pages 2` 等）の既存拒否が維持されることの回帰テスト

## 実装アプローチ
- **Outside-In**: E2E（symlink拒否・重複拒否）の失敗を確認してから実装
- **Red-Green-Refactor**: `ensure_writable_output` 内の解決関数からTDD
- **リファクタリング**: グリーン後に `-o`＋複数入力の重複チェック（`src/main.rs:13` と `src/cli.rs:159`）の一本化も検討可（本PBI範囲内・最小差分に限る）

## 見積もり
2ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`ensure_writable_output` は `src/cli.rs:318`、利用は `src/main.rs` とGUI。GUI側は core 参照のため自動で恩恵を受ける）
- テスタビリティ: 一時ディレクトリ＋symlinkで再現可能（macOS/Linux。Windowsではsymlink作成に権限が要るため `#[cfg(unix)]` 分岐を検討）
- 非機能要件: ガードは同期・高速に保つ（`canonicalize` は実I/Oのため、呼び出し回数は現状維持＝ファイル毎1回）

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること。2026-12-09時点で未実装を確認済み）
```bash
grep -rn "canonicalize" src/ gui/src-tauri/src/  # 0件のはず
grep -n "fn ensure_writable_output" src/cli.rs  # 318行目付近。std::path::absolute の字句解決のみ
grep -n "for input in" src/main.rs  # run_batch の逐次ループ。重複検出なし
```

### 実装手順
1. E2E相当の失敗テストを書く（symlink同一・重複入力の2件）
2. `ensure_writable_output` 内に実体解決ヘルパー（`canonicalize` 成功時は実体比較、失敗時は現行の `absolute` 比較）を実装しグリーンにする
3. バッチ入口（`run_batch` または `Cli` 側）に重複入力検出を追加しグリーンにする
4. `-o`＋複数入力チェックの重複（`src/main.rs:13`／`src/cli.rs:159`）を一本化できるか検討し、最小差分なら同梱、迷えば残す
5. `make ci` で全体検証

### 落とし穴
- `canonicalize` は存在しないパスで失敗する。出力先は未存在が正常系なので、失敗時のフォールバックを必ず残すこと
- WindowsのCIでsymlinkテストが権限で落ちないよう、`#[cfg(unix)]` または一時ディレクトリ内リンクに限定する
- 重複検出の比較キーは `ensure_writable_output` と同じ解決規則にすること（規則が違うと検出漏れ・誤検出）

## Definition of Done
- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（ユーザー向け挙動追加のため `README.md`・`CHANGELOG.md` のUnreleased追記。要否を判断し不要なら理由を記録）
