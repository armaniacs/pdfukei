# PBI: orono-tiny を既定かつ推奨エンジンにする

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

ステータス: 分割済み（未実装のまま置き換え）。orono-tiny 0.2.0 の公開を受けて、次の 4 本に再設計した。

- `pbi/2026-12-14-01-chore-orono-tiny-0-2-0-upgrade.md`
- `pbi/2026-12-14-02-feat-orono-tiny-default-engine-core.md`
- `pbi/2026-12-14-03-feat-gui-orono-tiny-first-run-dialog.md`
- `pbi/2026-12-14-04-feat-gui-bundle-orono-tiny-model.md`

## ユーザーストーリー

OCR を初めて使うユーザーとして、推奨のエンジンを案内されたうえで自分で選びたい。なぜなら、どのエンジンが自分の文書に向くのか事前に分からないから。

## ビジネス価値

- 縦書き・横書き混在向けの orono-tiny が、無指定でも使われる。
- GUI では初回に選択の機会があり、推奨と理由が示される。
- 測定方法: `--ocr` のみの実行で orono-tiny が使われること、GUI の初回選択が保存されて次回以降は出ないこと。

## BDD受け入れシナリオ

```gherkin
Scenario: CLI で --ocr だけを指定する
  Given --ocr-engine も環境変数 PDFUKEI_OCR_ENGINE も指定していない
  When  --ocr を付けて PDF を処理する
  Then  orono-tiny で OCR が実行される

Scenario: 明示指定は既定より優先される
  Given 環境変数 PDFUKEI_OCR_ENGINE が pp-ocrv6 である
  When  --ocr --ocr-engine orono-tiny を付けて処理する
  Then  引数が優先され orono-tiny が使われる

Scenario: GUI で初めて OCR を有効にする
  Given GUI 設定にエンジンの選択済みフラグが無い
  And   OCR を有効にした履歴が無い
  When  ユーザーが OCR を有効にする
  Then  エンジン選択ダイアログが表示される
  And   orono-tiny に「推奨」と縦書き・横書き混在向けという説明が付く
  And   選んだエンジンと選択済みフラグが GUI 設定に保存される

Scenario: 2 回目以降に OCR を有効にする
  Given GUI 設定にエンジンの選択済みフラグがある
  When  ユーザーが OCR を有効にする
  Then  ダイアログは表示されず保存済みのエンジンが使われる
  And   ドロップダウンからいつでも変更できる

Scenario: OCR を使っていた既存ユーザー
  Given 既存の GUI 設定が OCR 有効（enabled が true）で engine が pp-ocrv6 である
  When  新しい版で GUI を起動して OCR を有効にする
  Then  ダイアログは表示されず pp-ocrv6 が使われ続ける

Scenario: OCR を使っていなかった既存ユーザー
  Given 既存の GUI 設定に OCR 有効の履歴が無い
  When  新しい版で OCR を有効にする
  Then  エンジン選択ダイアログが表示される

Scenario: 初回選択で orono-tiny を選び、モデルが未取得である
  Given orono-tiny のモデルがキャッシュにも同梱にも無い
  When  ユーザーが orono-tiny を選んで処理を始める
  Then  モデル取得の進捗が表示され、取得後に OCR が実行される
```

## 受け入れ基準

- [ ] `DEFAULT_ENGINE_ID` が `orono-tiny` である
- [ ] 選択の優先順位は `--ocr-engine`、`PDFUKEI_OCR_ENGINE`、既定値の順
- [ ] `--help` と `--list-ocr-engines` で orono-tiny が推奨と表示される
- [ ] GUI の初回選択ダイアログと、選択済みフラグの保存・再利用が動く
- [ ] GUI 側の既定値（`gui/dist/ai_metadata.js` の `DEFAULT_OCR_SETTINGS`）が Rust の既定と一致する
- [ ] orono-tiny 選択時に、pp-ocrv6 用の model（`medium`）が残らず `tiny` になる
- [ ] GUI の配布物に orono-tiny のモデル（約 22 MB）を同梱し、初回起動時のオフライン OCR が従来と同じ水準で動く
- [ ] 同梱用マニフェストと `model_store` の固定値が一致することをテストで検証している（`tests/model_manifest_parity.rs` と同じ形）
- [ ] 同梱をやめた PP-OCRv6 の small は、初回選択時にダウンロードで取得される
- [ ] CHANGELOG の変更項目に、既定エンジンの変更を明記している
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--ocr` のみで orono-tiny が選ばれる（`tests/e2e_ocr_engine.rs`。実モデルが無い環境ではスキップ）。
- `tests/e2e_ocr.rs` は偽 ONNX フィクスチャ（PP-OCRv6 用）を使うため、`--ocr-engine pp-ocrv6` を明示する。

### 統合テスト
- 優先順位（引数、環境変数、既定値）の組み合わせ。
- GUI 設定の読み込み（未保存、保存済み、旧形式の OCR 有効、旧形式の OCR 無効）。`gui/tests/ai_metadata.test.mjs` に追加する。

### 単体テスト
- `src/cli.rs` の `effective_ocr_engine` と `to_ocr_options` の既定値テスト、`gui/src-tauri/src/main.rs` の `GuiOcrOptions` テストを新しい既定に合わせて更新する。
- `reconcileOcrSettings` が orono-tiny の既定 variant（`tiny`）へ揃えること。
- 推奨表示を含む `format_engine_list` の出力。

## 実装アプローチ

- Outside-In: E2E の失敗から始め、統合、単体の順に Red-Green-Refactor を回す。
- 既存テストが `pp-ocrv6` を既定として固定している箇所を先に洗い出し、意図した変更としてテストを更新する。

## 見積もり

8 ポイント（要チームでの見積もり）。GUI の初回ダイアログと選択済みフラグ、同梱モデルの切り替えを含む。8 を超える場合は、「同梱モデルの切り替え」を別 PBI に分割する。

## 技術的考慮事項

- 依存関係: PBI 01（orono-tiny エンジンの追加）が先に完了していること。
- GUI の設定は Rust ではなく、ゼロビルドの JS（`gui/dist/ai_metadata.js`）が `localStorage`（キー `pdfukei.ai.settings.v1`）に保存している。既定値は JS にハードコードされており（`engine: "pp-ocrv6"`、`model: "medium"`）、Rust の `DEFAULT_ENGINE_ID` とは別管理になっている。
- テスタビリティ: GUI 設定の読み書きは `storage` を差し替えて検証する（既存の `loadAiSettings(storage)` の形に合わせる）。
- 非機能要件: 既存ユーザーの無指定実行はエンジンが変わるため、CHANGELOG で告知する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -rn "DEFAULT_ENGINE_ID\|pp-ocrv6" src/ gui/src-tauri/src/ gui/dist/ gui/tests tests/ README.md
```

2026-12-12 時点で既定が固定されている箇所は次のとおり。

- `src/ocr/engine.rs`（`DEFAULT_ENGINE_ID`）、`src/cli.rs` の `--ocr-engine` ヘルプと関連テスト、`src/ocr/mod.rs`
- `gui/src-tauri/src/main.rs`（`default_ocr_engine()` と `GuiOcrOptions` のテスト）
- `gui/dist/ai_metadata.js`（`DEFAULT_OCR_SETTINGS`）と `gui/tests/ai_metadata.test.mjs`
- `tests/e2e_ocr.rs`、`tests/e2e_ocr_engine.rs`
- `README.md` のオプション表（`--ocr-engine` の既定列）

### 実装手順

1. `--ocr` のみで orono-tiny が選ばれる e2e を書き、失敗を確認する。
2. 優先順位の統合テストと既存の既定値テストを更新し、`DEFAULT_ENGINE_ID` と JS の既定値を変更して通す。
3. `--help` と `--list-ocr-engines` に推奨表示を追加する。README のオプション表と CHANGELOG を更新する（`tests/cli_help_parity.rs`）。
4. 設定に選択済みフラグ（例: `ocr.engineChosen`）を追加する。テストを先に書き、旧形式の判定規則（`enabled` が true なら選択済み）を実装する。
5. `gui/dist/index.html` と `app.js` に、初回選択ダイアログを追加する。キーボード操作とフォーカスを確認する。
6. 同梱モデルを orono-tiny に切り替える。`scripts/stage-ocr-models.py` と同梱用マニフェストを orono-tiny 用に直し、パリティテストを書いてから通す。Tauri のバンドル設定（`gui/src-tauri/tauri.conf.json`）の同梱リソースも合わせる。

### 落とし穴

- `sanitizeOcr` は、保存済みでない設定にも `engine` の既定値を補完する。さらに `saveAiSettings` は常に `engine` を書き出す。そのため `engine` の有無では「ユーザーが選んだか」を判別できない。専用の選択済みフラグが必要。
- 旧形式の判定は、`enabled` が true なら選択済み、それ以外は未選択とする（確認済み）。
- `PDFUKEI_OCR_ENGINE` は `--ocr` 指定時だけ読む（古い export 値で OCR を使わない実行を壊さない）。この挙動を維持する。
- GUI のパッケージングは `scripts/stage-ocr-models.py` と `scripts/ocr-models-small.json` で PP-OCRv6 の small モデルを同梱している。既定を orono-tiny に切り替えても同梱が PP-OCRv6 のままだと、GUI の初回 OCR にネットワークが必要になるため、この PBI で orono-tiny（約 22 MB）の同梱に切り替える。配布物のサイズ増減と、同梱から外れる PP-OCRv6 の初回取得の挙動を確認する。
- `tests/e2e_ocr.rs` は、既定を変えると orono-tiny の実モデルが必要になる。`--ocr-engine pp-ocrv6` の明示を忘れない。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] README と CHANGELOG を更新済み
- [ ] `make ci` が通る
