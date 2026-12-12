# PBI: GUI で OCR エンジンとモデルを選択できる

## ユーザーストーリー

GUI ユーザーとして、OCR のエンジンとモデルをドロップダウンから選びたい、なぜなら CLI を使わずに、組み込まれた複数のエンジンを切り替えて試したいから。

## ビジネス価値

- GUI でも CLI と同じエンジン選択ができ、CLI ファーストの parity が保たれる。
- 既存の保存設定（`engine` なし）や古い IPC クライアントが壊れない。
- 測定: エンジンが 1 つの既定ビルドでは UI が従来と同じに見え、複数のエンジンがあるときだけ選択行が出る。

## BDD受け入れシナリオ

```gherkin
Scenario: エンジンが 1 つなら従来どおりの画面になる
  Given 既定ビルドの GUI で OCR を有効にしている
  When  OCR 設定を開く
  Then  「OCRエンジン」行は表示されない
  And   「OCRモデル」に small と medium が表示される

Scenario: 複数のエンジンがあるとエンジンの選択行が出る
  Given バックエンドが 2 つのエンジンを返す
  When  OCR を有効にする
  Then  「OCRエンジン」に 2 つの ID が並ぶ
  And   エンジンを切り替えると「OCRモデル」が選択中エンジンのバリアントに入れ替わる

Scenario: 古い保存設定を読み込んでも壊れない
  Given 保存設定に engine が無く、model が "small" である
  When  GUI を起動する
  Then  engine は "pp-ocrv6" になり、model は "small" のまま保たれる

Scenario: 保存設定のエンジンが現在のビルドに無い場合は既定に戻る
  Given 保存設定の engine が、現在のビルドに無い ID である
  When  GUI を起動して利用可能なエンジンを取得する
  Then  engine は既定エンジンに、model はそのエンジンの既定バリアントに補正される
```

## 受け入れ基準

- [ ] `process_batch` と `suggest_metadata` の OCR オプションが、任意の `engine` を受け取り、省略時は `pp-ocrv6` になる
- [ ] `list_ocr_engines` コマンドが、組み込み済みエンジンの ID・バリアント・既定バリアントを返す
- [ ] 不明なエンジン・不正なバリアントは `format_gui_error` 経由でエラーになる
- [ ] フロントは静的ファイルのまま（ゼロビルド維持）で、`node --check` を通る
- [ ] 設定は `reconcileOcrSettings` で補正され、秘密情報は保存されない
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `cargo run -p pdfukei-gui` での目視確認（エンジン 1 つのとき行が非表示、モデル選択が従来どおり）。GUI の自動 E2E は既存の `scripts/e2e-gui.sh` の範囲で回帰を確認する。

### 統合テスト
- `GuiOcrOptions` の JSON デシリアライズ（`engine` 省略時の既定、`model` 省略時の `None`）
- `list_ocr_engines` が既定ビルドで `pp-ocrv6` を返す

### 単体テスト
- `gui/tests/ai_metadata.test.mjs`: `reconcileOcrSettings`（正常、不明バリアント、別エンジンへの切替、存在しないエンジン、空リスト）、`sanitizeAiSettings` の ID 検証、IPC ビルダーの `engine`
- `GuiOcrOptions::to_core` の検証（不明エンジン、不正バリアント）

## 実装アプローチ

- **Outside-In**: Rust 側の IPC テストと JS のテストを先に書いて失敗を確認し、実装する。
- **Red-Green-Refactor**: Rust と JS のそれぞれでサイクルを回す。
- 実装計画: `docs/superpowers/plans/2026-12-12-pluggable-ocr-engines.md` の Task 3・4。

## 見積もり

5 ストーリーポイント（要チームでの見積もり）。

## 技術的考慮事項

- 依存関係: `2026-12-12-01-feat-cli-ocr-engine-selection` が先に完了していること（レジストリとコアの型変更）。
- テスタビリティ: JS の補正ロジックは副作用のない純関数にして、`node --test` で検証する。
- 非機能要件: ゼロビルド GUI。`localStorage` には秘密情報を入れない（既存の許可リスト方式のまま）。

## 実装者向け注記

### 現状コードの確認

着手前の確認結果（2026-12-12 時点）: GUI の `ocr` 設定は `model` のみで、`engine` と `list_ocr_engines` は**未実装**。フロントは `model` を `small` / `medium` の 2 値に決め打ちしている（`app.js` の `readAiSettingsFromDom`）。

```bash
grep -n "ocrModel\|optOcrModel\|OCR_MODELS" gui/dist/app.js gui/dist/ai_metadata.js
grep -n "GuiOcrOptions\|OcrModelVariant" gui/src-tauri/src/main.rs
```

### 実装手順

1. `gui/tests/ai_metadata.test.mjs` と GUI クレートのテストを先に書いて失敗を確認する。
2. `GuiOcrOptions` に `engine`（既定 `pp-ocrv6`）と `model: Option<String>` を持たせ、`list_ocr_engines` を追加して `generate_handler!` に登録する。
3. `ai_metadata.js` に `engine` 設定、ID 検証、`reconcileOcrSettings`、IPC ビルダーの `engine` を追加する。
4. `index.html` と `app.js` にエンジン行を足し、起動時に `list_ocr_engines` を呼んでドロップダウンを描画する。
5. `cargo run -p pdfukei-gui` で目視確認し、`make ci` を通す。

### 落とし穴

- `OCR_MODELS` の固定リストを削除するので、`ai_metadata.test.mjs` の `model: "xl"` のケースは「型不正（数値）」に直す。レジストリ外の文字列の補正はフロントでは行わず、`reconcileOcrSettings` に任せる。
- エンジン切替時は `model` を空にしてから補正し、前のエンジンのバリアントが残らないようにする。
- `list_ocr_engines` の取得に失敗しても、静的な `<option>`（medium / small）のフォールバックで動く状態を保つ。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストまたは目視確認として実施されている
- [ ] Rust と JS のテストがパスする
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] CHANGELOG 更新済み
- [ ] `make ci` が通る
