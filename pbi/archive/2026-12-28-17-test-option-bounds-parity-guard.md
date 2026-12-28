# PBI: オプション値域・既定値のクロス言語パリティ Guard を追加する

> ステータス: **DONE**（2026-12-28 実装・検証完了）

## ユーザーストーリー
CLI と GUI の両方を保守する開発者として、クリーンアップオプションの既定値と値域がコア（Rust）と GUI（JS）で常に一致することを CI が自動検出してほしい。なぜなら、core 側の値域・既定値の変更が GUI スライダーや実行時バリデーション、UI の未変更判定に静かに波及し、ユーザーが設定できない値や実行時エラーに遭遇するからだ。

## ビジネス価値
- 値域・既定値のクロス言語逸脱の発見を人手のレビューから `make ci` に移し、逸脱の検出タイミングを「ユーザー報告待ち」から「コミット時点」に短縮する
- Rust で値域を広げた際に GUI スライダーが旧上限のまま残り新値を設定できない不具合、値域を狭めた際に GUI が旧値域を通して実行時（IPC 後の `validate()`）に初めて日本語エラーで拒否される不具合を、コミット時点でテスト失敗として可視化する
- 既定値変更が UI 初期表示と `isCleanOptionsModified` の未変更判定に反映されない静かな陳腐化を検出する
- 追加物はガード 2 本（Rust・JS）と JSON フィクスチャ 1 枚のみで、core・DTO・GUI の 3 面一致を継続的に保証し、レビュー時の人眼チェックを置き換える

## 優先度
- 順位: 4 / 7（RICE。実行順は Batch 1 先頭側: RICE 順位 3 の [2026-12-28-18-refactor-output-policy-module.md](2026-12-28-18-refactor-output-policy-module.md)（出力ポリシー分離）が panic 閉じ込め PBI（2026-12-28-15）と `src/main.rs`・`gui/src-tauri/src/batch.rs` で隣接するため Batch 2 へ回送された結果、本 PBI が Batch 1 に先行配置（台帳の実行順では 3 番目））（ラウンド台帳: [2026-12-28-00-backlog-holistic-improvement.md(../2026-12-28-00-backlog-holistic-improvement.md)）
- RICE スコア: **2.50**（Reach=5 / Impact=1 / Confidence=1.0 / Effort=2.0 SP）
- 依存関係: なし（Batch 1 並列）

## BDD受け入れシナリオ

```gherkin
Feature: オプション値域・既定値のクロス言語パリティ

  Scenario: コアの既定値と値域がチェックイン JSON と一致する
    Given チェックインされた JSON フィクスチャ（例: tests/fixtures/option_bounds.json）に CleanOptions の数値系オプションの default と min と max が定義されている
    When tests/guards 配下の新規 Rust ガードテストが CleanOptions::default() と validate() を検査する
    Then 各数値フィールドの既定値が JSON の default と一致する
    And JSON の min と max の境界値が validate() に受理される
    And JSON の min 未満・max 超の代表値が validate() に拒否される

  Scenario: GUI の値テーブルが同じ JSON と一致する
    Given gui/tests/option_boundary.test.mjs が同じ JSON フィクスチャを読む
    When settings.js の CLEAN_OPTION_FIELDS の各数値フィールドの default と min と max を検査する
    Then すべての値が JSON の対応する値と一致する
    And DEFAULT_OPTIONS の既定値（DEFAULT_CLEAN_OPTIONS を含む）が JSON の default と一致する

  Scenario: いずれかの面が JSON から逸脱すると CI が失敗する
    Given Rust または JS のいずれかの値テーブルが JSON から逸脱している
    When RUSTC_WRAPPER="" make ci を実行する
    Then 対応するガードテストが失敗し 逸脱したフィールド名が報告される
```

## 受け入れ基準
- [x] チェックイン JSON（例: `tests/fixtures/option_bounds.json`）に、`settings.js` の `CLEAN_OPTION_FIELDS` に対応する数値系クリーンオプション（`whitenStrength`・`inkStrength`・`enhanceStrength`・`cleanDpi`・`dewarpDepth`）の default と min と max が定義されている
- [x] `tests/guards/` 配下の新規 Rust ガードテストが、`CleanOptions::default()`（`src/clean/mod.rs`）の各数値フィールドの既定値が JSON の default と一致することを検証する
- [x] 同 Rust ガードが、`validate()` が JSON の min/max 境界値を受理し、min 未満・max 超の代表値を拒否することを検証する
- [x] `gui/tests/option_boundary.test.mjs` が同じ JSON を読み、`settings.js` の `CLEAN_OPTION_FIELDS` の default と min と max、および `DEFAULT_OPTIONS`（`DEFAULT_CLEAN_OPTIONS` を含む）の既定値を assert する
- [x] 実行時コード（`src/`・`gui/dist/`・`gui/src-tauri/src/`）を一切変更しない（変更は `tests/`・`gui/tests/`・新規 JSON のみ）
- [x] `cliFlag` 文字列の一致は本 PBI の対象外であることをガードテストのコメントまたはドキュメントに明記する（再検討トリガー: CLI 連携変更時）
- [x] Rust または JS の値テーブルを JSON から意図的に 1 箇所だけ逸脱させると、対応するガードが `make ci` で失敗することを確認したうえで元に戻す
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 実行時コードを変更しないため、新規の GUI 操作・CLI 実行系 E2E は設けない
- `RUSTC_WRAPPER="" make ci` 全体を E2E とみなし、Rust ガード（cargo-nextest 導入環境では nextest・未導入時は cargo test）と JS ガード（node --test）が同一パイプラインで両方パスすることを確認する
- テストの意図: 「オプション値域・既定値のクロス言語パリティが CI 全体で維持されている」

### 統合テスト
- Rust 側（`tests/guards/` 配下・新規ファイル）: 実 JSON フィクスチャを fs から読み、pdfukei クレートの実 API（`CleanOptions::default()` と `validate()`）に対して assert する。前例は `tests/guards/model_manifest_parity.rs` の JSON フィクスチャ方式（同じ家法）
  - 例: 「`CleanOptions::default()` の `dpi` は JSON の default（300.0）と一致する」「`validate()` は dpi 72.0 と 600.0 を受理し、71.9 と 600.1 を拒否する」
- JS 側（`gui/tests/option_boundary.test.mjs` の拡張）: `settings.js` の実モジュールを import し、`CLEAN_OPTION_FIELDS` の各数値フィールドの default/min/max と同じ JSON を assert する
  - 例: 「`CLEAN_OPTION_FIELDS` の `cleanDpi` は default 300・min 72・max 600 で JSON と一致する」

### 単体テスト
- Rust ガード内で、境界値・境界外値・非有限値（NaN など）の挙動をフィールドごとに網羅する。`validate()` の判定は包含区間（0.0..=1.0 などの RangeInclusive）のため、境界ちょうどの値の受理も assert する
- JS 側は `DEFAULT_CLEAN_OPTIONS`（`CLEAN_OPTION_FIELDS` から派生、settings.js 88-90 行）が JSON の default と一致することを assert し、`isCleanOptionsModified` が参照する既定値テーブルの陳腐化を検出できるようにする

## 実装アプローチ
- 縦スライス順（番号付き手順）:
  1. JSON フィクスチャ定義: `tests/fixtures/option_bounds.json`（例示名）を新規作成し、現在の core 値（`CleanOptions::default()` と `validate()` の各数値フィールドの default/min/max）を写す。Rust と JS の両ガードがこの 1 枚を参照する
  2. Rust ガード: `tests/guards/` 配下に新規ファイル（例: `option_bounds_parity.rs`）を作成し、`CleanOptions::default()` の既定値と `validate()` の受理境界・拒否境界を JSON と突き合わせる
  3. JS ガード拡張: `gui/tests/option_boundary.test.mjs` に同じ JSON を読む新規テストを追加し、`CLEAN_OPTION_FIELDS` の default/min/max と `DEFAULT_OPTIONS` の既定値を assert する（既存のフィールド名集合テストは温存）

## 見積もり
2.0 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。テストとフィクスチャの追加のみで、Batch 1 の他 PBI（15・16）および Batch 2 以降の PBI とファイル非重複
- テスタビリティ: JSON フィクスチャ 1 枚を Rust（`env!("CARGO_MANIFEST_DIR")` 経由の fs 読みまたは `include_str!`）と JS（`readFileSync`）から参照し、単一ファイルを両言語から検証する。フィクスチャ配置は前例（`scripts/*.json`）に対し本 PBI では `tests/fixtures/` を予定
- 非機能要件: 実行時コード（`src/`・`gui/dist/`・`gui/src-tauri/src/`）と外部契約（CLI オプション・設定 JSON キー・エラー文言・DOM ID・IPC 名）は一切変更しない。GUI のゼロビルド制約（`gui/dist` は vanilla JS・ES モジュール、新規依存追加禁止）に影響しない。検証は `RUSTC_WRAPPER="" make ci`（Rust ガードテストと node --test の両方が走る）

## 実装者向け注記

### 現状コードの確認（レビュー実施済み 2026-12-28）
行番号はレビュー時点の実測。実装時はズレるため関数名・定数名で特定すること。

JS 側（値テーブルと利用点）:
- `gui/dist/settings.js` の `CLEAN_OPTION_FIELDS`（30-84 行・手書き定数テーブル）: 数値フィールドは `whitenStrength`（default 0.5・min 0.0・max 1.0）・`inkStrength`（0.5・0.0・1.0）・`enhanceStrength`（0.5・0.0・1.0）・`cleanDpi`（300・72.0・600.0）・`dewarpDepth`（2.0・0.5・5.0）。enum は `marginMode`（default "keep-size"・keep-size/trim/a4/b5）・`cleanMode`（default "auto"・auto/gray/mono）。boolean は `enabled`・`autoRotate`・`adaptiveGutter`・`whiten`・`darkenInk`・`enhanceText`・`superRes`・`protectFigures`（default true）・`despeckle`・`dewarp`。`cliFlag` も同一テーブルに同居
- `DEFAULT_OPTIONS`（92-104 行）: `directionMode` "auto"・`ratio` 1.2・`overlap` 0.0・`noVisual` false・`gutterThreshold` 18.0・`dropBlankPages` true ほか。`DEFAULT_CLEAN_OPTIONS`（88-90 行）は `CLEAN_OPTION_FIELDS` から派生
- 値の利用点: `sanitizeCleanField`（144-152 行）が `clampFinite`（139-142 行）で min/max クランプ、`isCleanOptionsModified`（166-177 行）が `field.default` との比較（数値は 1e-6 許容）

Rust 側（正本）:
- `src/clean/mod.rs` の `CleanOptions`（250 行）・`Default` 実装（277-304 行: `whiten_strength` 0.5・`ink_strength` = `DEFAULT_INK_STRENGTH`（244 行・0.5）・`enhance_strength` = `DEFAULT_ENHANCE_STRENGTH`（246 行・0.5）・`dpi` 300.0・`dewarp_depth` = `DEFAULT_DEWARP_DEPTH`・`protect_figures` true）・`validate()`（308-341 行: `whiten_strength`/`ink_strength`/`enhance_strength` が 0.0..=1.0・`dpi` が 72.0..=600.0・`dewarp_depth` は `validate_dewarp_depth` に委譲）
- `src/clean/dewarp/mod.rs`: `DEFAULT_DEWARP_DEPTH` 2.0（34 行）・`MIN_DEWARP_DEPTH` 0.5（36 行）・`MAX_DEWARP_DEPTH` 5.0（38 行）・`validate_dewarp_depth`（303 行）
- GUI DTO の既定値は core から導出済み: `gui/src-tauri/src/dto.rs` の `GuiCleanOptions::default`（147-175 行）が `CleanOptions::default()` から導出（`enabled: false` のみ明示・`deskew`/`crop_border` をミラー）

既存 Guard（ギャップ）:
- `gui/tests/option_boundary.test.mjs` の `rustStructFields`（27-33 行）が `dto.rs` ソースをパースし、`GuiSplitOptions`・`GuiCleanOptions` のフィールド名集合（camelCase）の一致のみ検証（35-60 行）。min/max・既定値の一致は未検証

影響:
- Rust で値域を広げると GUI スライダーが旧上限のまま（新値を設定不能）。狭めると GUI は旧値域を通し、実行時（IPC 後の `validate()`）に初めて日本語エラーで拒否。既定値変更は UI 初期表示・`isCleanOptionsModified` の未変更判定に反映されず UI が静かに陳腐化する

### 実装手順
1. `tests/fixtures/option_bounds.json` を新規作成し、`CleanOptions` の数値系 5 フィールド（`whitenStrength`・`inkStrength`・`enhanceStrength`・`cleanDpi`・`dewarpDepth`）の default/min/max を現在の core 値で定義する
2. `tests/guards/` 配下に新規 Rust ガード（例: `option_bounds_parity.rs`）を追加し、`CleanOptions::default()` の各既定値と `validate()` の境界受理・境界外拒否を JSON と assert する（`tests/guards/model_manifest_parity.rs` の家法に倣う）
3. `gui/tests/option_boundary.test.mjs` に同じ JSON を読む新規テストを追加し、`CLEAN_OPTION_FIELDS` の default/min/max と `DEFAULT_OPTIONS`（`DEFAULT_CLEAN_OPTIONS` 含む）の既定値を assert する
4. `RUSTC_WRAPPER="" make ci` で全緑を確認したうえで、JSON または `settings.js` の値を 1 箇所だけ意図的にずらして対応ガードが落ちることを確認し、元に戻す

### 落とし穴
- camelCase と snake_case の相互変換の所在: JS 側は `gui/tests/option_boundary.test.mjs` の `snakeToCamel`（23-25 行）。Rust 側は core の snake_case フィールド名と JSON の camelCase キーの対応を手書きで持つことになる。対応表の実例は `gui/src-tauri/src/dto.rs` の `GuiCleanOptions::default`（147-175 行）
- Rust 側は serde の derive ではなく手書き assert でもよい: `CleanOptions` は Serialize/Deserialize を derive していない（`src/clean/mod.rs` 249 行は Debug, Clone, PartialEq のみ）ため、JSON を `serde_json::Value` として読んでフィールドごとに assert する方式（`model_manifest_parity.rs` と同様）が素直
- JSON は真の SSOT ではなく「固定の期待値スナップショット」である点: JSON は core の現在値を写した期待値であり、JSON 単独の更新では何も保証されない。Rust・JS の両ガードが同じ JSON に対して assert して初めて 3 面（core・DTO・JS 値テーブル）の一致を保証する。core の意図的な値変更時は JSON の更新がレビュー差分として現れることが望ましい挙動
- `cleanDpi` は Rust 側 f32（`CleanOptions.dpi`・`dto.rs` の `clean_dpi: f32`）で JS は Number。JSON 比較では f32 と f64 の精度差に注意（現行の 300.0・72.0・600.0 は 2 進浮動小数で正確に表現できるため実務上問題ないが、将来の値追加時には注意）
- `validate()` の境界判定は包含区間（0.0..=1.0 などの RangeInclusive）。ガードは min/max ちょうどの値が受理されることも assert すること（境界外の拒否だけでは包含境界の後退を検出できない）
- `dewarpDepth` の境界は `CleanOptions::validate()` から `validate_dewarp_depth`（`src/clean/dewarp/mod.rs` 303 行）へ委譲されている。`MIN_DEWARP_DEPTH`/`MAX_DEWARP_DEPTH`/`DEFAULT_DEWARP_DEPTH`（同 34-38 行）の定数経由で assert すると定数名で意図が伝わる
- `DEFAULT_CLEAN_OPTIONS` は `CLEAN_OPTION_FIELDS` から派生（settings.js 88-90 行）のため、JS ガードの `CLEAN_OPTION_FIELDS` の `field.default` 検証で `DEFAULT_OPTIONS.clean` も間接的にカバーされる
- `cliFlag` 文字列の一致は対象外。ガードに `cliFlag` の検証を混入しない（再検討トリガー: CLI 連携変更時）
- 既存のフィールド名集合テスト（`option_boundary.test.mjs` 35-60 行）は温存し、値テストは新規テスト関数として追加する（既存テストの書き換えによる検証力低下を避ける）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- 新規: `tests/fixtures/option_bounds.json`（`whitenStrength` / `inkStrength` / `enhanceStrength` / `cleanDpi` / `dewarpDepth` の default/min/max 固定スナップショット）
- 新規: `tests/guards/option_bounds_parity.rs`（6 テスト。default 一致・`validate()` の包含境界受理・min 未満/max 超/NaN 拒否プローブ・`DEFAULT_INK_STRENGTH` 等の名前付き定数照合）
- 配線: `tests/guards/main.rs`（`mod option_bounds_parity;` の 1 行追加。単一ハーネス方式のため必須）
- 拡張: `gui/tests/option_boundary.test.mjs`（スナップショット読み込み＋2 テスト追加。既存 3 テスト温存）

### 検証結果
- `cargo test -p pdfukei --test guards option_bounds`: 6 passed
- `node --test gui/tests/option_boundary.test.mjs`: 5 pass / 0 fail
- 負の検証: `cleanDpi.max` を 600→500 に逸脱させると Rust 側 1 失敗（境界外拒否）＋JS 側 1 失敗（max ドリフト）の両側検知を確認後、元に戻して全緑
- `RUSTC_WRAPPER="" make ci`: 全緑（920 tests passed）
