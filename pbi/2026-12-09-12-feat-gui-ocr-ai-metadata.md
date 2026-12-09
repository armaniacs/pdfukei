# PBI: Tauri GUIへのOCR埋め込み・AIメタデータ提案・通信可視化統合（PP-OCRv6 small同梱配布）

## ユーザーストーリー
コマンドラインを使わない一般のデスクトップ利用者（macOS / Windows）として、PDFをドラッグ＆ドロップするだけで「見開き分割＋透明テキストOCR埋め込み＋内容に基づくリネーム案・カテゴリ・要約の確認と適用」を初回からオフラインでワンストップ実行したい、またOpenAI互換プロバイダを選んだ時は通信中ステータスと直近7日間の通信ログを画面からいつでも確認できるようにしたい、なぜなら機密スキャン書類の分割・検索対応化・ファイル名整理を安心かつ直感的に終わらせたいから

## 優先度
- 順位: 05 / 05（`2026-12-09-12`）
- RICEスコア: 5.4（Reach=8 / Impact=3 / Confidence=0.9 / Effort=4）
- 根拠: 一般利用者の主入口であるGUIへ全価値を届ける最終垂直スライス。`tests/architecture_guard.rs` の CLIファースト＆ロジック共有原則（I5/I6）に従い、コア・CLI（PBI-08〜11）の契約が確定した後に統合する

## ビジネス価値
- GUI配布物（`.app` / Windows配布アーカイブ）に PP-OCRv6 `small` を同梱することで、一般ユーザーは追加インストールや初回ダウンロード待ち無しにその場で日本語OCR埋め込みを使える
- OpenAI互換プロバイダ利用時もライブ通信バッジと「通信ログを開く（直近7日間自動保持）」導線により、ブラックボックス感ゼロかつディスク肥大化のない透明なAI支援体験を提供できる
- 測定方法: ゼロビルドGUI維持（I4）・コアロジック重複ゼロ（I5）のまま、GUIから分割＋OCR出力・メタデータ提案プレビュー＆リネーム承認・OpenAI互換通信インジケータ＆ログフォルダ閲覧が動作すること

## BDD受け入れシナリオ

```gherkin
Scenario: 同梱モデルにより初回からオフラインで見開き分割＋透明テキスト埋め込み＋リネーム承認ができる
  Given PP-OCRv6 smallモデルが同梱された `pdfukei-gui` をオフライン環境で起動し、見開きスキャンPDFを追加している
  When 「透明テキストOCRを埋め込む」と「AIでファイル名・要約を提案」を有効にして提案を確認し、提案ファイル名を承認して出力を実行する
  Then 外部通信ゼロで分割・日本語透明テキスト埋め込み済みPDFが承認したファイル名で出力され、元PDFは無変更のまま保護される

Scenario: OpenAI互換プロバイダ選択時は通信中バッジがライブ表示され直近7日間の通信ログを画面から開ける
  Given 設定でAIプロバイダに「OpenAI互換」を選択し、エンドポイントURLとモデル名を設定している
  When メタデータ提案を実行する
  Then 通信中は画面上に接続先ホスト名とスピナー付きの「通信中」インジケータが表示され、完了後に「通信ログを開く（7日間保存）」操作からマスク済み日次JSONL通信ログを確認できる
```

## 受け入れ基準
- [x] `gui/dist/` がバンドラ・`package.json`・`node_modules` 無しのゼロビルド Vanilla HTML/CSS/ES Modules を維持している（`architecture_guard.rs` I4）
- [x] `gui/src-tauri/src/main.rs` にOCR・座標変換・AI推論・ログマスク/ローテーションの重複ロジックを一切書かず、ルート `pdfukei` クレートの公開APIのみを呼び出している（`architecture_guard.rs` I5）
- [x] macOS `.app` バンドル（`scripts/build-macos-app.sh` / Tauri `resources`）および Windows GUI配布パッケージに PP-OCRv6 `small` モデル一式が同梱され、コアの探索チェーン第2段（同梱リソース）で初回から通信ゼロ解決される
- [x] サイドバーまたは詳細設定から「透明テキストOCR埋め込み（オン/オフ、モデル `small`/`medium`）」「AIメタデータ提案（プロバイダ `自動(オンデバイス)` / `OpenAI互換` / `ルールベース`）」を切り替えられ、設定が既存の `settings.js` 永続化と整合する（**APIキーは `localStorage` に平文保存せず、環境変数参照またはセッションメモリ入力とする**）
- [x] ファイルごとの提案結果（ファイル名案・カテゴリバッジ・要約・使用プロバイダ名）を画面上で確認・編集してから出力ファイル名に適用／却下できる
- [x] `openai-compat` 通信中は Tauri イベント `pdfukei://ai-network-status` を受けて接続先ホスト名付きの通信中インジケータを表示し、さらに「通信ログを開く」（通信ログは7日間保存後に自動削除される旨を明記）ボタンからコアの7日超パージを実行した上でログ保存先フォルダ（`ai-comm-YYYY-MM-DD.jsonl`）にアクセスできる
- [x] GUI進捗表示（`pdfukei://progress`）がページ単位のOCR進捗にも対応し、数十ページ処理中もフリーズ感を与えない
- [x] `gui/tests/*.test.mjs`・`scripts/e2e-gui.sh`・GitHub Pages（日英 `docs/index.html`, `docs/guide.html`）を含む `make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `scripts/e2e-gui.sh` および Tauri バックエンド結合テストで、同梱モデル探索・OCR＋分割出力・メタデータ提案コマンドが一気通貫で成功することの検証

### 統合テスト
- Tauri IPC コマンド（OCRオプション付き `process_batch` / メタデータ提案コマンド / 通信ログディレクトリ取得・7日パージ呼び出し）の入出力シリアライズと上書きガード統合テスト
- `pdfukei://ai-network-status` イベント発火（`active: true` → `active: false`）の統合テスト

### 単体テスト
- `gui/tests/*.test.mjs`（Node標準テストランナー、外部依存ゼロ）での設定永続化（APIキーを `localStorage` に書き込まないことの検証を含む）、リネーム承認状態管理、通信中ステータス表示ステートマシンの単体テスト

## 実装アプローチ
- **Outside-In**: `gui/tests/` のフロントエンド状態テストと Tauri コマンド統合テストを先に書き、失敗を確認してから Tauri コマンド配線→`gui/dist/` UI→バンドルスクリプト更新の順に実装する
- **Red-Green-Refactor**: `gui/dist/app.js` が肥大化しすぎないよう、既存の `settings.js` / `report.js` と同様に ES Module（例: `ai_metadata.js`）へ適切に分割する

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-08・PBI-09・PBI-10・PBI-11 すべて完了後に着手
- テスタビリティ: `gui/dist/` の新規ロジックは純粋関数として ES Module に切り出し、`node --test gui/tests/*.test.mjs` でブラウザ無しでも高速検証できるようにする（既存 `settings.test.mjs` / `overwrite.test.mjs` と同じパターン）
- 非機能要件: GUI版リリースワークフロー（`.github/workflows/`）と `scripts/build-macos-app.sh` で同梱モデルのSHA-256検証付きステージングを行い、CLI単体バイナリ（`crates.io` / Homebrew CLI / Scoop CLI）にはモデルを混入させない

## 実装者向け注記

### 現状コードの確認
```bash
# 既存GUIのゼロビルドES Module構成と単体テストを確認
ls -la gui/dist/ gui/tests/
# Tauriリソース設定とmacOSアプリバンドルスクリプトを確認
cat gui/src-tauri/tauri.conf.json scripts/build-macos-app.sh
```

調査済み事実: `gui/dist/` は `index.html`, `styles.css`, `app.js`, `settings.js`, `report.js` のバンドラ無し構成であり、`gui/tests/*.test.mjs` で単体テストが回っている。`tests/architecture_guard.rs` が `gui/package.json` や `gui/dist/package.json` の存在自体を禁止しているため、`npm install` 等は絶対に行わないこと。

### 実装手順
1. `gui/tests/` にOCR・AI設定永続化（秘密情報非保存保証）・リネーム承認UI状態・通信中インジケータ状態の `.test.mjs` 失敗テストを追加
2. `gui/src-tauri/src/main.rs` にコア `pdfukei` のOCRオプション・メタデータ提案・通信ステータスイベント・通信ログフォルダ表示（7日超パージ実行付き）コマンドを薄く配線
3. `gui/dist/` にOCRトグル・AIメタデータ提案カード・リネーム承認入力・通信中バッジ＆「通信ログを開く（7日間保存）」ボタンを実装（ライト／ダーク両対応）
4. `gui/src-tauri/tauri.conf.json`・`scripts/build-macos-app.sh`・リリーススクリプトに PP-OCRv6 `small` モデルのSHA-256検証付き同梱ステップを追加
5. 利用ガイド（`docs/guide.html` / `docs/en/guide.html`）・`README.md`・`CHANGELOG.md` を更新し、`make ci` を通す

### 落とし穴
- `localStorage` に OpenAI互換APIキーを保存すると平文永続化のリスクがある。GUIでキー入力欄を設ける場合も「環境変数名を指定」または「メモリ内のみ保持（再起動で消去、保存しない旨を明記）」とし、`settings.js` の永続化対象から除外するテストを必ず書くこと
- `docs/guide.html` を更新する際は `docs/en/guide.html` の見出し `id`・コマンドブロックと完全同期させないと `tests/docs_site.rs` が失敗する（英語ページにはGUI画面自体が日本語UIである旨の既存方針を維持）

## Definition of Done
- [x] 全BDDシナリオが自動テストおよびGUIスモークテストとしてパスする
- [x] `tests/architecture_guard.rs`（I1〜I6）・`gui/tests/*.test.mjs`・`tests/docs_site.rs` を含む `make ci` が全パスする
- [x] 同梱モデルを用いた `.app` ビルドでオフラインOCR実行が確認済み
- [x] コードレビュー・リファクタリング完了
- [x] ドキュメント更新済み（`docs/index.html`・`docs/guide.html`・日英同期・`README.md`・`CHANGELOG.md`）
