# PBI (Refactor): 清書オプションのスキーマ・検証・変換を単一定義へ集約する

## ユーザーストーリー
pdfukei のメンテナとして、清書オプションの既定値・範囲検証・DOM 反映・設定保存・CLI 引数変換・Rust コアへの変換を 1 つの定義から導きたい、なぜなら現在は 17 前後のフィールドが Rust コア、Tauri DTO、JS の既定値/サニタイズ/CLI 変換、DOM の apply/read/modified 判定に手書き複製され、オプション追加のたびに 6〜8 ファイルの同期が必要で漏れると設定が静かに無視されるから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 2 番目（今後の清書機能追加コストを直接下げる）
- RICE スコア: 4.53（Reach=8 / Impact=2.0 / Confidence=0.85 / Effort=3.0）
- 根拠: `CleanOptions` の各フィールドが複数層に手書き列挙され、既存のテストも層ごとに分散している。宣言的スキーマと共通変換に寄せると、清書オプション追加時の編集箇所とドリフトを大きく減らせる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- 新しい清書オプションを追加するとき、既定値・サニタイズ・DOM・変更あり判定・CLI 引数・Rust 変換が同じ定義から一貫して生成される
- 設定 JSON の後方互換、`enabled` の `--clean` 相当変換、範囲外値のフォールバック、日本語エラーの挙動を維持したまま、変換漏れのリスクを下げる
- GUI と CLI、保存設定と投機実行の指紋で同じ値が使われることをテストで固定できる
- 測定方法: 全フィールドのサニタイズ・CLI 変換・DOM 反映/読取・modified 判定の一致テスト、既存の設定互換テスト、Rust/JS の変換パリティテスト、`RUSTC_WRAPPER="" make ci` と `make e2e-app` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 1 つのフィールド定義から全経路の清書オプションが一致する
  Given whiten / darkenInk / enhanceText / dewarp / cleanMode / cleanDpi などの清書フィールド定義がある
  When  既定値の生成、保存 JSON のサニタイズ、DOM への反映、DOM からの読み取り、変更あり判定、CLI 引数変換を行う
  Then  どの経路でも同じ既定値・範囲・enum 制約・CLI フラグ対応が使われ、フィールドごとの値が一致する

Scenario: 旧設定 JSON とレガシーな enabled 指定が従来どおり変換される
  Given clean キーがない旧設定 JSON、darkenInk/enhanceText/protectFigures がない旧設定、enabled のみ true の旧設定がある
  When  設定を読み込み、GUI DTO からコア `CleanOptions` へ変換する
  Then  既存の後方互換既定値が補完され、enabled は従来どおり deskew/crop_border/unify_margins に対応し、不正値は既存の範囲・フォールバック規則で処理される

Scenario: 不正値・範囲外値・余分なキーでも既存の挙動を壊さない
  Given 文字列の真偽値、NaN、範囲外の強さ、未知の enum、未知の JSON キーを含む設定がある
  When  サニタイズと Rust 側の変換・検証を実行する
  Then  既存のフォールバック・クランプ・エラー分類・日本語エラーメッセージが変わらず、保存設定のバージョンとキー構成も維持される
```

## 受け入れ基準
- [ ] **JS の宣言的フィールド定義**:
  - `gui/dist/settings.js` に清書フィールドの単一定義（名前、種別、既定値、範囲、enum、DOM id、CLI フラグ、CLI 既定値）を置く
  - `DEFAULT_CLEAN_OPTIONS`、`sanitizeCleanOptions`、`applyCleanOptionsToDom`、`readCleanOptionsFromDom`、modified badge 判定、`cleanOptionsToCliArgs` が同じ定義を参照し、フィールドを二重列挙しない
  - `gui/dist/clean_controls.js` の `isFigureProtectionControlEnabled` など機能横断の派生判定は意味を維持し、必要なら定義から参照する
- [ ] **Rust 境界の単一変換**:
  - `gui/src-tauri/src/main.rs` の `GuiCleanOptions` / `GuiCleanPageOverride` / `GuiCleanFileOverrides` と `to_core` / `apply_to` について、フィールド列挙と既定値・範囲検証の重複を 1 つの境界変換へ集約する
  - コア `CleanOptions::validate()` の既存エラー型・優先順位・範囲を維持し、GUI 側のエラー日本語化を変えない
  - レガシー `enabled`、ページ別 override、rotate_pages、単一ファイル設定の合成規則を既存どおり維持する
- [ ] **後方互換と契約の固定**:
  - 保存設定 JSON のキー名・型・バージョンは変更しない
  - 旧設定 JSON のデフォルト補完、NaN/Infinity/文字列/範囲外の扱い、enum の検証、modified 判定の許容差（`1e-6`）をテストで固定する
  - `GuiCleanOptions` のコア変換パリティ、CLI 引数変換、DOM 反映/読取のテストを新しい定義に合わせて整理する
- [ ] **品質ゲート**:
  - GUI を変更するため `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である
  - 既存の Node/Rust テストのうち設定互換・清書制御の挙動が変わらない

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の GUI E2E（`make e2e-app`）と、合成 PDF での清書設定保存→再起動復元→プレビュー/実行の経路を既存テスト範囲で確認する
- GUI の清書オプション変更が After プレビューと投機実行の引数へ反映される既存契約テストを、抽出後もグリーンにする

### 統合テスト
- JS のフィールド定義から生成した既定値・サニタイズ結果・CLI 引数列が、既存の期待値と全フィールドで一致することを Node テストで確認する
- Rust の GUI DTO → コア `CleanOptions` 変換が、全フィールド・旧設定・不正値・ページ override で既存の挙動と一致することを Rust テストで確認する
- 保存設定の往復（save → load → sanitize）で値が失われないことを確認する

### 単体テスト
- JS: 各フィールドの既定値、真偽値/数値/文字列/NaN/範囲外/未知 enum、modified 判定の境界、CLI フラグの省略条件（既定値と同じなら付けない）をテストする
- Rust: `enabled` の `--clean` 相当変換、`protect_figures` の既定 true、`margin_mode` / `clean_mode` の不正値エラー、ページ別 override の合成をテストする
- 定義と実装のキー集合が一致し、追加フィールドを定義へ足すと未対応経路がテストで検出されることをテストする

## 実装アプローチ
- **Outside-In**: まず既存の全フィールドについて「定義から生成した結果」と現行期待値が一致するテストを追加し、手書き列挙が残る状態で Red を確認する
- **Red-Green-Refactor**: JS の宣言的定義と走査関数を導入して Node テストをグリーンにし、次に Rust 境界の DTO/変換を整理して Rust テストをグリーンにする
- **リファクタリング**: 置換後に `DEFAULT_CLEAN_OPTIONS` や `GuiCleanOptions::to_core` に個別フィールド列挙が残っていないことを確認する

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（01 と並行可能だが、同一ファイルを触る場合は先に 01 をマージする）
- テスタビリティ: フィールド記述子をデータとして定義し、サニタイズ・DOM 反映・CLI 変換を純粋関数としてテストできる
- 非機能要件: ゼロビルド GUI（`I4`）を維持し、バンドラ・`package.json`・`node_modules` を追加しない。既存の設定保存バージョン 1 と localStorage キーを維持する
- 互換性: `enabled` の `--clean` 相当変換、protectFigures の既定 true、各クランプ範囲（72..=600、0.5..=5.0、0..=1 など）を厳密に維持する

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# 清書オプションの全定義・変換箇所を検索
grep -RIn "DEFAULT_CLEAN_OPTIONS\|sanitizeCleanOptions\|cleanOptionsToCliArgs\|GuiCleanOptions\|optClean" gui/ src/ | head -120
# 既存 CLI/GUI オプションの確認
cargo run -- --help | grep -E "whiten|darken|enhance|dewarp|clean|dpi"
```
確認済みの複製箇所:
- コア: `src/clean/mod.rs:180-232`（フィールド・既定値・検証）、`:428` 以降（指紋）
- GUI DTO/変換: `gui/src-tauri/src/main.rs:190-227`、`:257-280`、`:312-348`、ページ override `:133-189`・`:350-385`
- JS: `gui/dist/settings.js:5-22`・`:58-113`、`gui/dist/clean_controls.js:465-510`、`gui/dist/app.js:447-538`
- DOM: `gui/dist/index.html:203-282`
- テスト: `gui/tests/settings.test.mjs`、`gui/tests/clean_controls.test.mjs`、`gui/tests/sidebar_ux.test.mjs`、`gui/src-tauri/src/main.rs` の GUI 変換テスト群

未実装の確認: 共通のフィールド記述子や単一の清書オプション変換層は存在しない。既存の Rust コアと JS の挙動を正本としてリファクタする。

### 実装手順
1. まず既存の全フィールド・全互換ケースを網羅する期待値テストを、新しい定義を参照する形で追加する（Red）
2. `gui/dist/settings.js` にフィールド記述子を定義し、既定値・サニタイズ・CLI 引数・modified 判定を走査ベースへ置き換える
3. `gui/dist/app.js` の DOM apply/read を記述子駆動へ変更し、既存のコントロール順・表示文言・ARIA を維持する
4. `gui/src-tauri/src/main.rs` の DTO/変換を 1 つの境界変換へ整理し、既存の `enabled` とページ override の合成を維持する
5. Node テストと Rust テストを更新・実行し、既存の設定互換テストがすべて通ることを確認する
6. `make ci` と `make e2e-app` を実行する

### 落とし穴
- 旧設定 JSON のデフォルト補完と `enabled` の `--clean` 相当変換を壊さない。保存キー名を snake_case に変えない
- 数値の modified 判定は既存の `1e-6` 許容差、CLI 引数は「既定値と同じなら省略」の規則を維持する
- enum の不正値・文字列真偽値・NaN/Infinity のフォールバックを厳密に維持する
- DOM id とイベント配線を変えない。ゼロビルド制約（ES Modules のみ）を維持する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 清書オプションのフィールド列挙が JS の単一定義と Rust の境界変換に集約され、複製が残っていない
- [x] 設定 JSON の後方互換、CLI 引数、DOM 反映/読取、modified 判定、Rust 変換のパリティテストが通る
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である（674 tests passed / GUI E2E passed）

## 実装結果（2026-12-21）
- `gui/dist/settings.js` に `CLEAN_OPTION_FIELDS`（名前・種別・既定値・範囲・enum・DOM id・出力 id・行 id・有効条件・CLI フラグ）を単一定義し、`DEFAULT_CLEAN_OPTIONS`・`sanitizeCleanOptions`・`applyCleanOptionsToDom`・`readCleanOptionsFromDom`・`isCleanOptionsModified`・`cleanOptionsToCliArgs` を走査ベースへ置換した。
- `gui/dist/clean_controls.js` は `cleanOptionsToCliArgs` を再エクスポートし、`isFigureProtectionControlEnabled` をスキーマの有効条件参照に変更した。`gui/dist/app.js` はスキーマ関数を呼ぶだけにした。
- `gui/src-tauri/src/main.rs` の `GuiCleanOptions` は `#[serde(default)]` + コア `CleanOptions::default()` 由来の `Default` に整理し、個別の `default_*` 関数を削除した。`GuiCleanPageOverride::apply_to` に変換・検証を集約し、`GuiCleanFileOverrides::apply_to` は候補コピー上で適用・検証してから差し替える形にした。
- `src/clean/mod.rs` の enum に `as_str` を追加し、指紋コードと GUI 既定値文字列の重複を削除した。
- Node テストにスキーマ・DOM 反映/読取・modified 境界・CLI 引数網羅テストを追加し、Rust テストに GUI 既定値とコア既定値・空 JSON の一致テストを追加した。
