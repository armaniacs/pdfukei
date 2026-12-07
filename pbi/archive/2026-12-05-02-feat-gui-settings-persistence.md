# PBI: GUI の設定永続化（前回オプション・出力先フォルダの記憶）

> **ステータス**: `DONE`（PR 作成・マージでクローズ）
> **既実装確認（2026-12-05）**: `grep -rnE "localStorage|sessionStorage|persist|settings|config" gui/dist/ gui/src-tauri/src/` で 0 件（未実装）であることを確認済み。現状 `gui/dist/app.js` は起動ごとに固定の初期値（`directionMode: "auto"`, `ratio: 1.2`, `overlap: 0.0`, `noVisual: false`, `gutterThreshold: 18.0`, `dropBlankPages: true`, `outputDir: null`）へ戻る。

## ユーザーストーリー
デスクトップ GUI を繰り返し利用するユーザーとして、前回選んだ分割オプション（綴じ方向・アスペクト比・重なり幅・画像認識・白紙削除など）と出力先フォルダを次回起動時にも自動で引き継いでほしい、なぜならスキャン書籍ごとに毎回同じ設定をやり直す手間と設定漏れによる再実行を防げるから。

## 優先度
- 順位: 02 / 4
- RICEスコア: 112（Reach=70 / Impact=2.0 / Confidence=80% / Effort=1.0）
- 根拠: リピーター全員の操作回数を直接削減し、既存アーキテクチャ（Vanilla JS + コアバリデーション）のみで完結できるため費用対効果が高い。

## ビジネス価値
- 右開き漫画の連続処理や同一出力先フォルダへの保存といった日常ワークフローで、起動直後からドロップ＆実行できる状態を提供する。
- 「既定に戻す」「出力先リセット」ボタンと永続化状態を一致させることで、設定の戻し方も直感的に保てる。

## BDD受け入れシナリオ

```gherkin
Scenario: 前回変更したオプションと出力先フォルダが次回起動時に復元される
  Given ユーザーが GUI で綴じ方向・各種数値オプション・出力先フォルダを変更している
  When  アプリを再起動（またはページを再読み込み）する
  Then  前回保存されたオプション値と出力先フォルダがコントロール表示と内部状態の両方に復元される
  And   PDF を追加した際に復元済みのオプションでプレビュー判定と実行が行われる

Scenario: 保存データが破損・範囲外または出力先フォルダが削除済みでも安全に起動・実行できる
  Given 保存済み設定が不正な JSON、コア制約外の数値、または存在しない出力先ディレクトリを指している
  When  アプリを起動する
  Then  不正な項目または破損データ全体が既定値（または未指定の自動出力先）へ安全にフォールバックし、アプリがクラッシュやエラー表示のまま固まらない
  And   「既定に戻す」や「出力先リセット」を実行すると永続化済みデータも既定状態へ更新される
```

## 受け入れ基準
- [x] 永続化対象として `directionMode`、`ratio`、`overlap`、`noVisual`、`gutterThreshold`、`dropBlankPages`、および `outputDir` が保存・復元される。
- [x] `AGENTS.md` の「ゼロビルド GUI フロントエンド」「CLI / GUI のロジック共有」不変条件を守り、`gui/dist/` のみ Vanilla ES Modules で完結させるか、ディレクトリ存在確認等が必要な場合のみ最小限の薄いヘルパを `pdfukei-gui` に置く（判定・オプション範囲の不変条件はコアと矛盾させない）。
- [x] 保存データの JSON パース失敗、型不一致、または範囲外値（例: `ratio <= 0` / `overlap >= 0.5` 等）に対して既定値へのフォールバックが行われる。
- [x] 保存されていた `outputDir` がディレクトリとして存在しない場合（削除済み・外付けドライブ未接続等）は安全に `null`（入力元と同じフォルダ）へ戻し、必要なら通知ログを残す。
- [x] 「既定に戻す（`btn-reset-options`）」および「出力先リセット（`btn-reset-output`）」実行時に永続化データも同期して更新／クリアされる。

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI フロントエンドをテスト用ストレージ／モック IPC 上で起動し、「オプションと出力先変更 → 保存 → 再初期化 → コントロール値と実行時引数の一致 → リセットで初期化」が一貫して動作することを検証する。

### 統合テスト
- Node.js またはブラウザ環境で `app.js` 相当の保存・復元・リセットロジックと DOM 反映（または状態正規化モジュール）をテストし、Tauri IPC バリデーション（`gui_options_validation_accepts_defaults_and_rejects_out_of_range` 相当）で許容される値のみが復元されることを確認する。
- Rust 側で保存済み `outputDir` の存在検証コマンドを追加する場合は、`tempfile::tempdir()` を用いて存在ディレクトリ・削除済みディレクトリ・ファイルパスの各ケースを結合テストする。

### 単体テスト
- 設定シリアライズ／デシリアライズおよびサニタイズ関数（破損 JSON、欠損キー、文字列混入、NaN/Infinity、境界外の `ratio` / `overlap` / `gutterThreshold`、未知の `directionMode`）の境界値テストを作成する。

## 実装アプローチ
- **Outside-In**: まず起動時復元・不正データフォールバック・リセットの契約（テストケース）を純粋なサニタイズ／ストレージ層として切り出して失敗するテストを書き、DOM バインディングと IPC へ接続する。
- **Red-Green-Refactor**: 不正 JSON や範囲外入力で既定値へ戻るテスト（Red）をパスさせた後（Green）、初期状態定義とリセット・復元間の重複を 1 箇所の `DEFAULT_OPTIONS` と `applyOptionsToDom` へ整理する（Refactor）。

## 見積もり
3 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: なし（ただし Tauri WebView 再起動間で `localStorage` が WKWebView / WebView2 双方で保持されること、または Tauri `app_config_dir` 上の JSON 永続化のどちらを採るかは着手順に従い確認する）。
- **推奨方式**: まず `localStorage`（バージョン付きキー例: `pdfukei.settings.v1`）と純粋関数サニタイザを採るとゼロビルド・依存追加なしで完結し、必要に応じて `pdfukei-gui` 側に `check_dir_exists` 程度の小さな検証を置ける。より OS 標準の設定ファイル管理を望む場合は `pdfukei-gui` に `load_settings` / `save_settings` を置く案も選択可能（どちらにしてもサニタイズと範囲検証は `SplitOptions::validate` 基準に揃える）。
- **非機能要件**: 大量データや PDF パス履歴など個人情報・作業履歴になり得るキュー状態（`state.queue`）は永続化対象から除外し、設定値と出力先のみを保存する。

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rnE "localStorage|sessionStorage|persist|settings|config" gui/dist/ gui/src-tauri/src/
```
2026-12-05 時点では該当コードなし（0 件）であることを確認済み。`gui/dist/app.js` 冒頭の `state.options` と `state.outputDir`、およびリセット／イベントバインディング周辺を確認して着手すること。

### 実装手順
1. 設定データのサニタイズ・シリアライズ仕様をテスト（Node 標準 `node:test` 等で実行できる純粋 ES モジュールまたはテストケース）として定義し、不正 JSON・境界外値・未知キーのテストを書く。
2. 既定値定数（`DEFAULT_OPTIONS`）とバリデーション基準を明文化し、`gui/dist/` 内にサニタイズ・保存・読込ヘルパを実装する（`gui/dist/index.html` の `<script type="module">` 構成を維持し、バンドラは使わない）。
3. `gui/dist/app.js` の初期化時に設定を読み込んで `state.options` / `state.outputDir` と UI コントロール（チェックボックス・スライダー・ラジオ・`outputDirLabel`）へ反映し、存在しない `outputDir` を検知した場合は安全にリセットする。
4. オプション変更・出力先選択・既定リセット・出力先リセットの各ハンドラから保存関数を呼び出す。
5. `make check`（`node --check gui/dist/app.js` 等）、`cargo test --workspace`、`./scripts/e2e-gui.sh` を実行し、追加したフロントエンド設定テストもパスさせる。

### 落とし穴
- `node --check gui/dist/app.js` が通っても、Tauri なしの通常ブラウザでテストする際 `window.__TAURI__` は `undefined` になるため、起動時フォールバックを壊さないようオプショナルチェーンを保つこと。
- 古いバージョンの保存値で `gutterThreshold` に不正な小数や `NaN` が入ると、`inspect_pdf_file` / `run_split_batch` 呼び出し時にバックエンドのバリデーションエラーになり PDF が一切処理できなくなる。復元時に数値範囲（`ratio`: `1.0..=3.0` 等、GUI スライダーとコア `SplitOptions::validate` に整合する範囲）を必ずクランプまたはフォールバックすること。
- `gui/src-tauri/` 側に新規ファイルや依存クレートを追加する場合は `AGENTS.md` の「コアロジックはルートクレート `pdfukei` に集約し、`pdfukei-gui` は薄い IPC ラッパーに留める」に反しないよう注意すること。

## Definition of Done
- [x] 全 BDD シナリオに対応する自動テスト（サニタイズ単体テスト・復元統合テスト・GUI E2E）が実装されパスする
- [x] `gui/dist/` がゼロビルドのまま動作し、`./scripts/e2e-gui.sh` がパスする
- [x] コードレビュー完了
- [x] `make check` および `cargo test --workspace` パス
- [x] `README.md`・`CHANGELOG.md` 更新済み
