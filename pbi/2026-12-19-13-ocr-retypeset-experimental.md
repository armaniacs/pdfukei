# PBI: OCR 可視テキスト再描画（experimental / 実験的）

## ユーザーストーリー
劣化したスキャン PDF を読みやすくしたい利用者として、OCR で高信頼に読めたテキスト行だけを読みやすい日本語フォントで再描画してほしい、ただし図表・写真・ルビ・低信頼行を壊さず、機能が実験的であることを CLI/GUI の両方で明示してほしい。なぜなら画質が悪いページでも文字だけは鮮明に読める可能性がある一方、図表やレイアウトを壊す危険があるため。

## スコープ（D1）
- OCR 結果のうち信頼度 0.75 以上・妥当な幾何・保護マップ非該当・有彩色率 2% 以下・紙地サンプル成功・フォントに全文字ありの行だけを対象にする。
- 対象行は元画像の該当矩形を周辺からサンプリングした紙地色で覆い、フォントのグリフ輪郭を PDF ベクターの塗りパスとして追記描画する。
- 元ページの既存コンテンツストリーム・画像 XObject は再圧縮・削除しない（追記した新規コンテンツストリームのみ）。
- 既存の透明テキスト層埋め込みと併用し、検索・コピー可能性を維持する。
- 既存テキスト層のあるページは `--force-ocr`（ReplaceExisting）時のみ対象、それ以外はスキップする。
- CLI は `--ocr --ocr-retypeset`（`--ocr` 必須）、任意で `--ocr-retypeset-font <PATH>` / `PDFUKEI_RETYPESET_FONT_PATH`。ヘルプと実行時警告に experimental / 実験的を明記する。
- GUI は「OCR・AI」欄に既定オフの「テキストを読みやすいフォントで再描画（実験的）」と注記を追加し、OCR 無効時は非表示にする。設定 JSON は旧版で `retypeset: false` に補完する。
- フォントは OFL の BIZ UDGothic Regular を固定 URL・SHA-256 検証付きで初回のみ OS キャッシュへ取得する。オフライン時はキャッシュまたはローカル指定を要求し、未取得なら明示エラー。
- 0/90/180/270° 回転と縦書き・横書きに対応する。

## BDD受け入れシナリオ
```gherkin
Scenario: 高信頼のテキスト行だけがベクター文字で可視再描画される
  Given 暖色紙地と薄い既存インク、信頼度 0.99 の日本語OCR行を含むページがある
  When  OCR 可視再描画を実行する
  Then  対象行の元インクはサンプリング紙地色で覆われ、黒いベクター文字が描画される
  And   元画像 XObject のバイト列は不変で、コンテンツストリームは1本だけ追記される

Scenario: 低信頼・色付き・欠字・ルビ相当の画素は元画像のまま残る
  Given 低信頼度 0.50 の行、赤い有彩色領域、フォントにない文字の行、行外の薄いルビ相当画素がある
  When  OCR 可視再描画を実行する
  Then  低信頼・色付き・欠字の領域は元の画素のまま残り、行外のルビ相当画素もパッチに覆われない

Scenario: 図表・写真保護領域は再描画されない
  Given 図版保護マップの重みが高い領域に OCR 行がある
  When  OCR 可視再描画の行判定を行う
  Then  その行はスキップされ、元画像のまま残る

Scenario: 90/270° 回転・縦書きページでも表示位置に再描画される
  Given /Rotate 90 または 270 のページに縦書きの高信頼OCR行がある
  When  OCR 可視再描画を実行する
  Then  表示方向の OCR 矩形内にベクター文字が描画される

Scenario: 既存テキスト層と experimental 表示の契約
  Given 既存テキスト演算子を持つページ、または旧 OCR 設定 JSON がある
  When  KeepExisting で再描画し、CLI ヘルプ・GUI 設定を確認する
  Then  既存テキストページはスキップされ、旧設定は retypeset=false になり、CLI/GUI に「実験的（experimental）」が表示される

Scenario: オプション無効時は従来と不変
  Given --ocr-retypeset を指定しない実行
  When  OCR 付きで処理する
  Then  出力 PDF は従来の透明テキスト埋め込みと完全に同じで、フォント取得も発生しない
```

## 受け入れ基準
- [x] `apply_ocr_retypeset`（`src/pdf_text/retypeset.rs`）が新規コンテンツストリームのみを追記し、既存画像 XObject を変更しない
- [x] 信頼度 `>= 0.75`、幾何妥当、保護マップ `< 0.1`、有彩色率 `<= 2%`、紙地サンプル成功、全文字グリフありの行のみ再描画
- [x] 低信頼行・有彩色行・欠字行・保護領域・行外ルビ画素のスキップ/保持
- [x] 0/90/180/270° 回転と縦書き・横書きの座標変換
- [x] 既存テキストページは KeepExisting でスキップ、ReplaceExisting で再描画
- [x] 透明テキスト層との併用で検索テキストを維持
- [x] フォントは固定 URL（commit pin）＋SHA-256 検証付き初回ダウンロード、明示パス/環境変数/オフライン対応
- [x] CLI `--ocr-retypeset`（`--ocr` 必須）・`--ocr-retypeset-font`、ヘルプと警告に experimental / 実験的
- [x] GUI チェックボックス・実験的ラベル・注記、既定オフ、設定 JSON の後方互換と `GuiOcrOptions.retypeset` 変換
- [x] README / docs（cli.html, guide.html 日英）/ CHANGELOG / tests/fixtures README 更新
- [x] `RUSTC_WRAPPER="" make ci` 全緑

## テスト戦略
- 単体（`src/pdf_text/retypeset.rs`）: quad bbox 境界・非有限、2次→3次ベジェ変換、保護マップ・欠字・紙地色の行判定
- 単体（`src/ocr/model_store.rs`）: 明示フォントパスの解決と欠損エラー、ピン留め定数
- 単体（`src/cli.rs`）: `--ocr` 必須、フラグ解析、ヘルプの experimental/実験的表記
- 統合（`tests/integration/ocr_retypeset.rs`）: 再描画/スキップ/行外ルビ保持/画像バイト不変/コンテンツ追記/透明テキスト併用、90/270° 縦書き、既存テキストの KeepExisting/ReplaceExisting
- GUI: `gui/tests/ai_metadata.test.mjs`（設定・IPC 変換）、`gui/tests/ocr_retypeset_ui.test.mjs`（HTML 実験的表示・JS 配線・Tauri 変換）、Rust 側 `GuiOcrOptions` 変換/補完/エラー日本語化テスト
- 実フォントはテスト用に OFL サブセット12.3KBを `tests/fixtures/` に同梱し、CI はネットワーク不要

## 落とし穴
- パッチのパディングで隣接ルビや近傍行を消さない（1pxのみ、除外行 bbox と交差する行はスキップ）。
- 色付き文字・カラー凡例・高輝度黄色は有彩色率ゲートと図版保護で元画像維持。
- フォントダウンロード失敗・SHA不一致・解析失敗時は出力を保存しない（原子的保存は最終段）。
- `PDFUKEI_OCR_OFFLINE` 有効時は未取得フォントで明示エラー。
- ネットワーク処理は `src/ocr/model_store.rs` に集約し既存ガードを維持。
- 外部の過去問 PDF・抽出画像はコミットしない（合成画像とOFLテストフォントのみ）。

## Definition of Done
- [x] 全 BDD シナリオが Rust 単体／統合／JS テストとして実装されパスする
- [x] `RUSTC_WRAPPER="" make ci` が全緑で通る
- [x] `CHANGELOG.md`・README・docs（日英）更新済み
- [x] CLI/GUI で experimental / 実験的を明示
- [x] コードレビュー・リファクタリング完了
