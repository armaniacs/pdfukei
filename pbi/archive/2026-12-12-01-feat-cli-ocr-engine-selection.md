# PBI: CLI で OCR エンジンを選択できる

## ユーザーストーリー

CLI ユーザーとして、OCR に使うエンジンとモデルバリアントを指定したい、なぜなら PP-OCRv6 以外のエンジン（今後追加予定）を同じコマンド体系で試し、精度と速度を比較したいから。

## ビジネス価値

- 別エンジンの追加が、レジストリへの 1 エントリ追加で済む構造になる（呼び出し側の変更が不要）。
- 既存ユーザーのコマンド・JSON 出力は無変更で動く（後方互換）。
- 測定: 既定ビルドで `--ocr-engine` 省略時の既存 E2E が全件変更なしで通ること。ダミーエンジンがパイプライン全体を貫通すること。

## BDD受け入れシナリオ

```gherkin
Scenario: エンジンを省略すると従来どおり PP-OCRv6 で動く
  Given PP-OCRv6 のモデルディレクトリが用意されている
  When  --ocr だけを付けて PDF を処理する
  Then  従来と同じ OCR 結果が得られる
  And   JSON 出力の ocr.engine は "pp-ocrv6"、ocr.model と ocr.model_source は従来の値のまま

Scenario: 組み込み済みエンジンの一覧を入力ファイルなしで確認できる
  Given 既定ビルドの pdfukei がある
  When  --list-ocr-engines を指定して実行する
  Then  "pp-ocrv6: variants small, medium (default: medium)" が表示されて正常終了する

Scenario: 存在しないエンジンを指定すると候補つきでエラーになる
  Given 既定ビルドの pdfukei がある
  When  --ocr-engine nope を指定して実行する
  Then  "Unknown OCR engine 'nope'" と "available: pp-ocrv6" を含むエラーで失敗する
  And   メッセージに、他のエンジンは cargo feature 付きのビルドが必要と書かれている

Scenario: エンジンが対応しないバリアントを指定するとエラーになる
  Given 既定ビルドの pdfukei がある
  When  --ocr-model xl を指定して実行する
  Then  "supported: small, medium" を含むエラーで失敗する

Scenario: 環境変数でエンジンを指定できる
  Given 環境変数 PDFUKEI_OCR_ENGINE に既定のエンジン ID が設定されている
  When  --ocr-engine を省略して実行する
  Then  環境変数のエンジンが使われる
  And   --ocr-engine を指定した場合はフラグが優先される
```

## 受け入れ基準

- [ ] `--ocr-engine <ID>`、`PDFUKEI_OCR_ENGINE`、`--list-ocr-engines`（`INPUT` 不要）が動く
- [ ] `--ocr-model` はエンジン内のバリアント名で、省略時はエンジンの既定バリアントになる
- [ ] `--format json` の `ocr` に `engine` が加わり、`model` / `model_source` は不変
- [ ] 既存の `tests/e2e_ocr.rs`、`tests/model_manifest_parity.rs` が変更なし（`engine` の回帰アサーション追加のみ）で通る
- [ ] ダミーエンジンを差し込むテストで、レジストリ解決から `extract_ocr_on_*` と JSON まで貫通する
- [ ] 既定ビルドの依存に `ort` などのネイティブ推論ランタイムが入っていない（`tests/architecture_guard.rs` で固定）
- [ ] README・`docs/cli.html`・`docs/en/cli.html` のオプション表と `CHANGELOG.md` が更新され、`tests/cli_help_parity.rs` が通る
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_ocr_engine.rs`: `--list-ocr-engines`、不明エンジン、不正バリアントの 3 件
- `tests/e2e_ocr.rs`: 既存テストに `ocr["engine"] == "pp-ocrv6"` を追加（後方互換の回帰）

### 統合テスト
- `src/ocr/mod.rs` 内: ダミーエンジンをレジストリに差し込み、パイプライン全体と `to_json()` を通す
- `OcrOptions::validate` が不明エンジン・不正バリアントを弾く

### 単体テスト
- `src/ocr/engine.rs`: 既定レジストリの内容、既定バリアント、不明 ID、不正バリアント、`format_engine_list`
- `src/ocr/engines/pp_ocrv6.rs`: `DESCRIPTOR` のバリアントが `OcrModelVariant` と一致する
- `src/cli.rs`: `effective_ocr_engine`（フラグ > 環境変数 > 既定）、`--list-ocr-engines` が入力なしで通る

## 実装アプローチ

- **Outside-In**: `tests/e2e_ocr_engine.rs` を先に書いて失敗を確認し、レジストリ（統合）、単体の順に内側へ進める。
- **Red-Green-Refactor**: `engine.rs` は `unimplemented!()` のスタブとテストを先に置き、パニックで失敗することを確認してから実装する。
- 実装計画: `docs/superpowers/plans/2026-12-12-pluggable-ocr-engines.md` の Task 1・2・5。設計書: `docs/superpowers/specs/2026-12-12-pluggable-ocr-engines-design.md`。

## 見積もり

8 ストーリーポイント（要チームでの見積もり）。構造変更は機械的で、新規ロジックは小さい。ただし CLI・コア・GUI クレートのコンパイル追従を含む。

## 技術的考慮事項

- 依存関係: なし（このあとの PBI `2026-12-12-02-feat-gui-ocr-engine-selection` がこの PBI に依存する）。
- テスタビリティ: ダミーエンジンは `#[cfg(test)]` の `test_support` に置き、`build_backend_in(&[DUMMY], ...)` でグローバルレジストリを汚さずに注入する。
- 公開 API の破壊的変更: `OcrOptions.model` が `Option<String>` になり、`engine` が加わる。`PureOnnxOcrBackend::from_options` は `ocr::build_backend` に置き換える。0.x のためマイナーバージョンを上げ、CHANGELOG に明記する。
- 非機能要件: 既定ビルドは純 Rust・ゼロビルド GUI のまま。ネイティブ推論ランタイムは optional な cargo feature 配下に限る。

## 実装者向け注記

### 現状コードの確認

着手前の確認結果（2026-12-12 時点）: レジストリ、`--ocr-engine`、`--list-ocr-engines` は**未実装**。推論境界の `OcrBackend` トレイトは既にある。

```bash
grep -rn "OcrBackend\|PureOnnxOcrBackend" src gui/src-tauri/src
grep -rn "ocr-engine\|ocr_engine\|list-ocr" src gui tests README.md || true
```

### 実装手順

1. `tests/e2e_ocr_engine.rs` を書いて失敗を確認する（Outside）。
2. `src/error.rs` にエラー 2 種、`src/ocr/engine.rs` にスタブとテストを置き、失敗を確認する。
3. `PureOnnxOcrBackend` を `src/ocr/engines/pp_ocrv6.rs` へ移し、`OcrOptions` / `OcrDocumentResult` / `OcrBackend` を変更する。
4. `cli.rs` / `main.rs` / GUI クレートのコンパイル追従を行い、`cargo test --workspace` を通す。
5. `--ocr-engine`、`--ocr-model` の文字列化、`--list-ocr-engines` を実装する。
6. アーキテクチャガード、README・CLI ページ・CHANGELOG を更新し、`make ci` を通す。

### 落とし穴

- `INPUT` は必須引数なので、`--list-ocr-engines` には `required_unless_present = "list_ocr_engines"` が要る。`--ocr-engine list` では入力なし実行ができない。
- `OcrOptions::validate` はグローバルレジストリで検証する。ダミーエンジンのテストは `validate_bounds`（数値のみ）を通る `build_backend_in` を使う。
- `Option<&mut dyn OcrBackend>` は `+ 'static` を明示する（`OcrBackendSlot`）。省略すると、`&mut` の不変性でコンパイルエラーになる可能性がある。
- `model_store.rs` は移動しない。`pdfukei::ocr::model_store` を参照するテストがある。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] README・CLI ページ・CHANGELOG 更新済み
- [ ] `make ci` が通る
