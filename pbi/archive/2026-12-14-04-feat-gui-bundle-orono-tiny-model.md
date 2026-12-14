# PBI: GUI 配布物の同梱モデルを orono-tiny に切り替える

ステータス: 完了（PR #45）。未実施: Windows 配布物のステージ（release ワークフローでのみ実行されるため、初回リリースで確認する）。オフライン環境での初回 OCR の実機確認。

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## ユーザーストーリー

GUI の配布物を使うユーザーとして、初回起動でもオフラインのまま既定の OCR を使いたい。なぜなら、既定エンジンが orono-tiny になっても、同梱が PP-OCRv6 のままだと初回の OCR にネットワークが必要になるから。

## ビジネス価値

- 既定の orono-tiny が、初回起動のオフライン環境でも動く。
- 同梱が約 31 MB（PP-OCRv6 small）から約 22 MB（orono-tiny）になる。
- 測定方法: 配布物にモデル 4 ファイルが入っていること、同梱マニフェストと固定値が一致すること。

## BDD受け入れシナリオ

```gherkin
Scenario: 配布物にモデルが同梱される
  Given GUI 配布物をビルドする
  When  ステージ用スクリプトを実行する
  Then  ocr-models/orono-tiny に 4 ファイルが配置され、各 SHA-256 が検証される

Scenario: 同梱マニフェストと固定値が一致する
  Given 同梱用マニフェストがある
  When  パリティテストを実行する
  Then  ORONO_ASSETS、ダウンロードの基点 URL、リビジョンと一致する

Scenario: オフラインの初回 OCR
  Given GUI 配布物を、ネットワークが無い環境で初めて起動する
  When  既定の orono-tiny で OCR を実行する
  Then  同梱モデルが使われ、ダウンロードは発生しない

Scenario: 同梱から外れた PP-OCRv6 を選ぶ
  Given PP-OCRv6 のモデルが同梱にもキャッシュにも無い
  When  ユーザーが初回選択または設定で pp-ocrv6 を選んで処理を始める
  Then  モデル取得の進捗が表示され、取得後に OCR が実行される
```

## 受け入れ基準

- [ ] 同梱用マニフェスト `scripts/ocr-models-orono-tiny.json` がある（基点 URL、リビジョン、4 ファイルの SHA-256）
- [ ] `scripts/stage-ocr-models.py` が orono-tiny 形式（`repo_dir` を持たない固定リビジョンの `{base}/{file}`）に対応し、配置先が `ocr-models/orono-tiny/` である
- [ ] `tests/model_manifest_parity.rs` と同じ形のパリティテストが、マニフェストと `ORONO_ASSETS`、`DEFAULT_ORONO_DOWNLOAD_BASE_URL`、`ORONO_HF_REVISION` の一致を検証している
- [ ] `scripts/build-macos-app.sh`、`scripts/e2e-gui.sh`（同梱ファイルの存在確認）、`.github/workflows/release.yml`（Windows の PowerShell）が orono-tiny の同梱に合っている
- [ ] `scripts/tests/` 配下のスクリプトのテストが通る
- [ ] `gui/dist/index.html` の model 選択肢の「同梱」「推奨」の表記が実態に合っている
- [ ] PP-OCRv6 の初回取得の経路と進捗表示を確認している
- [ ] 配布物サイズの変化と、PP-OCRv6 が同梱でなくなったことを CHANGELOG に明記している
- [ ] `gui/src-tauri/tauri.conf.json` は変更不要であることを確認している（同梱は上記スクリプト側で行う）
- [ ] `make ci`（`make e2e-gui` を含む）が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `scripts/e2e-gui.sh` が、同梱ディレクトリ内の orono-tiny の 4 ファイルの存在を確認する。

### 統合テスト
- ステージ用スクリプトのテスト（`scripts/tests/`）で、マニフェスト形式の両対応と SHA-256 の検証を確認する。

### 単体テスト
- パリティテスト（マニフェストと Rust 側の固定値）。

## 実装アプローチ

- Outside-In: `e2e-gui.sh` の期待を先に orono-tiny に変えて失敗させ、スクリプトとマニフェストを直して通す。
- 同梱モデルは pdfukei 側ではハッシュ検証せず、`orono_tiny::OronoOcr::from_dir` が検証する。ステージ時の検証はスクリプト側の責務。

## 見積もり

3 ポイント。

## 技術的考慮事項

- 依存関係: PBI 01 が完了していること。PBI 02、03 と同じリリースに入れる。
- 実行時の探索は既存の `bundled_dirs`（実行ファイル隣の `ocr-models`、`.app/Contents/Resources/ocr-models`）を使い、`find_layout` が `ocr-models/orono-tiny` を受理する。
- 同梱から外す PP-OCRv6 small は、既存のダウンロード経路で取得される。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストまたは手動確認として完了している
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] CHANGELOG を更新済み
- [ ] `make ci` が通る
