# PBI: GUI の既定値を orono-tiny にし、初回エンジン選択ダイアログを出す

ステータス: 完了（PR #44）。未実施: ダイアログの実画面での手動確認（キーボード操作、ダーク配色、未取得モデルでの進捗表示）。リリース前に確認する。

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## ユーザーストーリー

OCR を初めて使う GUI ユーザーとして、推奨のエンジンを案内されたうえで自分で選びたい。なぜなら、どのエンジンが自分の文書に向くのか事前に分からないから。

## ビジネス価値

- GUI では初回に選択の機会があり、推奨と理由が示される。
- OCR を使っていた既存ユーザーの設定は変わらない。
- 測定方法: GUI の初回選択が保存されて次回以降は出ないこと、旧設定の判定が仕様どおりであること。

## BDD受け入れシナリオ

```gherkin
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

Scenario: ダイアログをキャンセルする
  Given エンジン選択ダイアログが表示されている
  When  ユーザーが Esc で閉じる
  Then  orono-tiny が使われ、選択済みフラグは立たない

Scenario: 初回選択で orono-tiny を選び、モデルが未取得である
  Given orono-tiny のモデルがキャッシュにも同梱にも無い
  When  ユーザーが orono-tiny を選んで処理を始める
  Then  モデル取得の進捗が表示され、取得後に OCR が実行される

Scenario: キーボードだけで選べる
  Given エンジン選択ダイアログが表示されている
  Then  フォーカスはダイアログ内に入り、矢印キーで候補を移動し Enter で確定できる
```

## 受け入れ基準

- [ ] `gui/dist/ai_metadata.js` の `DEFAULT_OCR_SETTINGS` が `engine: "orono-tiny"`、`model: "tiny"`、`engineChosen: false` で、Rust の既定と一致する
- [ ] `sanitizeOcr` が `engineChosen` を保持し、`saveAiSettings` が書き出す
- [ ] 旧形式の判定規則は「`enabled` が true なら選択済み、それ以外は未選択」
- [ ] `reconcileOcrSettings` が orono-tiny 選択時に model を `tiny` に揃え、pp-ocrv6 用の `medium` が残らない
- [ ] 初回選択ダイアログがネイティブの `<dialog>`（`showModal`）で実装され、フォーカスとキーボード操作が成立する
- [ ] ドロップダウンでも orono-tiny に推奨の表記がある
- [ ] `gui/src-tauri/src/main.rs` の `GuiOcrOptions` 既定と、registry 順を固定しているテストが新しい既定に合っている
- [ ] 設定の保存先は `localStorage` のキー `pdfukei.ai.settings.v1` のまま
- [ ] CHANGELOG に GUI の変更を追記している
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の GUI e2e（`make e2e-gui`）が通る。ダイアログの表示と保存は手動確認項目に含める。

### 統合テスト
- `gui/tests/ai_metadata.test.mjs` に、`storage` を差し替えた設定の読み込み（未保存、保存済み、旧形式の OCR 有効、旧形式の OCR 無効）を追加する。

### 単体テスト
- `reconcileOcrSettings` が orono-tiny の variant を `tiny` へ揃えること。
- `gui/src-tauri/src/main.rs` の `GuiOcrOptions`（IPC で engine を省略した場合の既定）と、エンジン一覧の順序のテスト。

## 実装アプローチ

- Outside-In: 設定の読み込み規則のテストを先に書き（Red）、`ai_metadata.js` を直し、その後にダイアログ UI を足す。
- 落とし穴: `sanitizeOcr` は未保存の設定にも `engine` を補完し、`saveAiSettings` は常に `engine` を書き出す。`engine` の有無では選択の有無を判別できないため、専用フラグを使う。
- `gui/dist/index.html` の静的な model 選択肢の文言（「small」の同梱表記）は、PBI 04 の同梱切替と一緒に直す。

## 見積もり

5 ポイント。

## 技術的考慮事項

- 依存関係: PBI 02（コアの既定変更）が完了していること。
- GUI は Rust ではなくゼロビルドの JS が設定を保持する。既定値は JS にハードコードされ、Rust の `DEFAULT_ENGINE_ID` とは別管理。値の一致はテストで検証する。
- リリース: PBI 02、04 と同じリリースに入れる。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストまたは手動確認として完了している
- [ ] E2E・統合・単体のテストが揃っている
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] CHANGELOG を更新済み
- [ ] `make ci` が通る
