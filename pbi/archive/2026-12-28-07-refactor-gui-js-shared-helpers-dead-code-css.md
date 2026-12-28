# PBI: GUI JS の共通ヘルパ・デッドコード削除・CSS 重複宣言を整理する

> ステータス: **DONE**（2026-12-28 起票・挙動不変リファクタリング完了）

## ユーザーストーリー
GUI フロントエンド保守担当として、`settings.js`/`ai_metadata.js`/`queue.js`/`report.js` に重複する数値・パスヘルパ、`report.js` のデッドコード、ダイアログ/状態色の重複 CSS 宣言を整理したい、なぜなら同じ検証・整形・配色ルールが複数ファイルに分散しており、片方だけ変更されるドリフトが起きるから

## ビジネス価値
- 数値範囲検証と basename 抽出を単一実装にし、設定読込・AI 提案サニタイズ・レポート表示の判定差を防ぐ
- デッドコードを削除して契約テストと参照のノイズを減らし、CSS のテーマ宣言を一貫させる
- 画面表示・設定 JSON キー・DOM ID/class・レポート文言は完全に不変（測定方法: Node 契約テスト全緑 + 追加単体テスト + `make e2e-app`）

## 優先度
- 順位: 5 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **2.85**（Reach=6 / Impact=1 / Confidence=0.95 / Effort=2.0 SP）
- 依存関係: なし（Batch 2）。PBI 08 とはファイル所有権が非重複

## BDD受け入れシナリオ

```gherkin
Scenario: 設定読込と AI 提案サニタイズが同じ範囲検証を使う
  Given 0.0〜1.0 や 1.0〜2.0 の範囲外・非数値・境界値の入力がある
  When 設定の復元と AI 提案のサニタイズを実行する
  Then どちらも従来どおり同じ境界値で採用/フォールバックし、結果は変更前と一致する

Scenario: ファイル名抽出がレポートや AI 提案で同じ結果を返す
  Given Windows/POSIX パス、末尾区切り、空文字を含む入力がある
  When basename が必要な各モジュールの処理を実行する
  Then 抽出されるファイル名は変更前と完全に一致する

Scenario: GUI のダイアログと状態色が従来と同じ見た目を保つ
  Given ライト/ダークテーマと各状態（error/ready/drop/split）の要素がある
  When スタイルを適用する
  Then 計算済みの色・枠線・背景・余白は変更前と一致し、重複宣言が解消されている
```

## 受け入れ基準
- [x] `gui/dist/settings.js:137-139` と `gui/dist/ai_metadata.js:40-42` の `isFiniteInRange` を単一実装（既存の共有モジュール例: `queue.js` など）に統合し、両者から利用する
- [x] `gui/dist/queue.js:20-22` の `basename` を `gui/dist/ai_metadata.js:301-307` と `gui/dist/report.js:29` のパス末尾名取得に再利用する（trim/末尾区切りの差分は各呼び出し側に残す）
- [x] `gui/dist/report.js:18-20`, `174-177` の未使用 `escapeRegExp` と `_testOnlyEscapeForTest` を削除し、参照テストがあれば削除・更新する（他に使われていないことを `rg` で確認）
- [x] `gui/dist/styles.css:1849-1864` と `2228-2258` の `#report-dialog`/`#ocr-engine-dialog` 共通宣言（基本枠・`[data-scheme="dark"]`・`::backdrop`・`h2`）をセレクタ結合または共通クラスへ整理し、計算済みスタイルを変えない
- [x] `gui/dist/styles.css` の同値な状態色宣言（`.option-status.is-error`/`.verdict-status.is-drop`/`.log-error` 付近 `434-440`, `920-931`, `1771-1782`、`.is-ready`/`.is-split` 系）をセレクタ結合等で整理する
- [x] ゼロビルド ES Module 制約（`I4`: 相対 `.js` import のみ・`require` なし）を維持し、新しいビルド工程を導入しない
- [x] 既存 Node テストの検査力（DOM ID/class・IPC・設定キー・文言）を削除・緩和せず全緑にする
- [x] `node --check gui/dist/*.js`、`node --test gui/tests/*.test.mjs`、`RUSTC_WRAPPER="" make ci`、`make e2e-app` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make e2e-app` で `.app` バンドル構築・同梱 JS の整合を確認する

### 統合テスト
- `gui/tests/settings.test.mjs`、`gui/tests/ai_metadata.test.mjs`、`gui/tests/app_module_boundaries.test.mjs`、`gui/tests/report*.test.mjs` 等の既存 Node テストを全緑維持する（削除対象への参照があれば仕様意図を保って更新）

### 単体テスト
- 共有 `isFiniteInRange` の境界値・NaN/Infinity/非数値
- 共有 `basename` の POSIX/Windows/末尾区切り/空文字
- CSS セレクタ結合後も各セレクタが支配するプロパティ集合が従来と等価であることをテストまたは静的確認（既存 DOM テストの維持）

## 実装アプローチ
- **Outside-In**: `node --test gui/tests/*.test.mjs` をベースライン green にし、共有ヘルパの振る舞いテストを追加
- **Red-Green-Refactor**: ヘルパ統合→参照置換→デッドコード削除→CSS 整理の順に 1 項目ずつ実施
- 縦スライス順:
  1. ベースライン確認と `isFiniteInRange`/`basename` の特性テスト追加
  2. 共有ヘルパ統合とデッドコード削除
  3. CSS 共通セレクタ化
  4. `node --check` → `node --test` → `RUSTC_WRAPPER="" make ci` → `make e2e-app`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（08 とファイル非重複: 本 PBI は `settings.js`/`ai_metadata.js`/`queue.js`/`report.js`/`styles.css` のみ）
- テスタビリティ: 純粋関数は Node テストで直接 import 可能
- 非機能要件: `I4` ゼロビルド維持。CSS の見た目・テーマ切替・フォーカス/バックドロップ挙動を変えない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "isFiniteInRange" gui/dist/*.js
rg -n "split\(/\[\\\\/\]/\)|function basename" gui/dist/*.js
rg -n "escapeRegExp|_testOnlyEscapeForTest" gui/dist/report.js gui/tests
rg -n "#report-dialog|#ocr-engine-dialog|is-error|is-ready" gui/dist/styles.css
```
確認結果:
- `isFiniteInRange` は `settings.js:137-139` と `ai_metadata.js:40-42` に同名同実装で存在
- パス末尾名取得は `queue.js:20-22`（`basename`）、`ai_metadata.js:301-307`、`report.js:29` に存在
- `escapeRegExp` は `report.js` 内で定義され、`_testOnlyEscapeForTest` から呼ばれるのみ（呼び出し元テストなし）
- ダイアログ 2 種の dark scheme/backdrop/h2 と状態色クラス群の同値宣言が分散

### 実装手順
1. Node テストのベースライン確認
2. `isFiniteInRange` と `basename` を共有化し、それぞれの単体テストを追加
3. `report.js` のデッドコードを削除し `rg` で参照ゼロを確認
4. CSS のダイアログ共通宣言と状態色をセレクタ結合/共通クラスへ整理
5. `RUSTC_WRAPPER="" make ci` と `make e2e-app`

### 落とし穴
- `clean_controls.js`/`preview_controller.js`/`page_controls.js`/`app.js` は PBI 08 の所有。本 PBI では触らない（`clamp01`/`round6` や `selectedOutputPageForState` は 08 側で扱う）
- `_testOnlyEscapeForTest` を削除する際、`gui/tests` に参照がないことを確認する。あれば不可能なテストだけ削除し、意図ある検証は移す
- CSS セレクタ結合は詳細度を変えないよう元の ID/クラス構造を保つ（`:is()` 等で詳細度が変わる場合は分割維持）
- `I4` 制約により共有ヘルパは既存モジュール（`queue.js` 等）へ置き、ビルド工程や npm 依存を追加しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `node --test gui/tests/*.test.mjs`、`RUSTC_WRAPPER="" make ci`、`make e2e-app` が全緑
- [ ] コードレビュー完了（DOM/設定キー/表示不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

変更ファイル:
- `gui/dist/queue.js`: 共有 `isFiniteInRange` を追加（既存の `basename` と同居）
- `gui/dist/settings.js`: ローカル `isFiniteInRange` を削除し `queue.js` から import
- `gui/dist/ai_metadata.js`: ローカル `isFiniteInRange` を削除し `queue.js` から `basename`/`isFiniteInRange` を import。`extractOutputFilename` の末尾名取得を `basename(trimmed)` に置換（trim/末尾区切り処理は呼び出し側に維持）
- `gui/dist/report.js`: `queue.js` の `basename` を利用し、未使用 `escapeRegExp` と `_testOnlyEscapeForTest` を削除
- `gui/dist/styles.css`: `#report-dialog`/`#ocr-engine-dialog` の共通基本枠・dark scheme・backdrop・h2・dark `.report-note` をセレクタ結合。同値な状態色（error: `.option-status.is-error`/`.verdict-status.is-drop`/`.log-error`/`.status-line.is-error`、ok: `.option-status.is-ready`/`.verdict-status.is-split`/`.log-split`）を単一ルールに統合し、個別セレクタの詳細度・宣言値は維持
- `gui/tests/queue.test.mjs`: 共有 `isFiniteInRange` の境界値・NaN/Infinity/非数値テストを追加
- `gui/tests/ai_metadata.test.mjs`: OCR `minScore` の境界値・範囲外・非数値テストを追加
- `gui/tests/report.test.mjs`: Windows パスの basename 伏字テストを追加
- `gui/tests/super_res_provision.test.mjs`: グループ化セレクタに対応するよう CSS 契約正規表現を更新（同一声明内の色検証は維持）
- `gui/tests/styles_shared.test.mjs`: ダイアログ共通宣言・固有幅・状態色グループ化の契約テストを新規追加
- `gui/tests/shared_helpers.test.mjs`: 共有ヘルパ import・重複定義なし・デッドコード削除のソース契約テストを新規追加

検証結果:
- `node --check gui/dist/*.js`: PASS
- `node --test gui/tests/*.test.mjs`: 265 tests passed / 0 failed
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: PASS（805 tests passed, 0 skipped）
- `CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make e2e-app`: PASS（`.app` バンドル構築・同梱モデル/整合チェック成功）

補足:
- コードレビューは PR 上で実施待ちのため未チェック
- `pbi/archive/` へのアーカイブと台帳更新は所有ファイル外のため未実施（コーディネータ側で実施）
