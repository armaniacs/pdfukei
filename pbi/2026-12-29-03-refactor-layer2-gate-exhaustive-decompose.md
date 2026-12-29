# PBI: Layer 2 機能ゲートの手書き OR チェーンを網羅的分解で構造化する

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
pdfukei に新しい Layer 2 フィルタ（新 bool/強度ペア）を追加する開発者として、Layer 2 起動条件への登録忘れをコンパイルエラーとして検知したい、なぜなら現在は手書き OR チェーンの更新漏れがコンパイルも既存テストも通ったまま、本番・プレビュー両方で機能が無言で無効化されるから

## 優先度
- 台帳: PBI 03（RICE 4.0: R2 I2 C1.0 E1 / 出所: 拡張性レビュー テーマ2）
- 依存関係: なし（バッチ B1・担当ファイル clean/mod.rs は他 PBI と排他）
- 分類: refactor（byte-identical）

## 背景（レビュー確定事項・2026-12-29 実測）
- 同じ clean/mod.rs 内で、`CleanOptions::fingerprint`（`src/clean/mod.rs:456-480`・doc コメントで網羅的分解の意図を明記）と preview 変換（`src/preview/render.rs:336,551`）は網羅的分解で新フィールド追加をコンパイルエラーにする一方、**機能ゲートの分類判断だけは手書き OR チェーン**に委ねられている
- Layer 2 起動ゲート `layer2_document_features_enabled`（`src/clean/mod.rs:390-396`）: `whiten || darken_ink || (enhance_text && enhance_strength > 0) || despeckle || super_res`
- 図形保護ゲート `build_protection_map`（`src/clean/enhance/apply.rs:517`）: `protect_figures && (effective_whiten || darken_ink || enhancement_active)`
- JS 側の連動条件 `protectFigures.enabledWhen`（`gui/dist/settings.js:70-71`）: `whiten || darkenInk || (enhanceText && enhanceStrength > 0) || superRes`
- 3 つの OR は既に構成員が揃っていない（`despeckle` は起動ゲートのみ、`super_res` は起動ゲートと JS のみ）——分類判断が 3 箇所に手作業で分散した結果が実在する
- 新 Layer 2 フィルタを追加して起動ゲートの更新を忘れると、`apply.rs` の実行分岐（`apply.rs:533,605,620` 等）は個別フラグで書かれているため一見動くように見え、実際には `is_layer2_enabled()`（`src/splitter.rs:491,725`・`src/preview/render.rs:182` が参照）が false のままで**本番・プレビュー両方で無言で無効化**される。コンパイルも既存テストも通る
- `is_layer1_enabled`（`src/clean/mod.rs:423-430`）・`is_any_enabled`（`src/clean/mod.rs:443-449`）も同型の手書き列挙
- 本 PBI は保留中の `Layer2Job`/`Layer2PageSession` seam 再編（2026-12-27-01 相当の既存テーマ）とは**別物**で、オプションゲートの構造のみを対象にする。seam 再編には触れない

## ビジネス価値
- 新 Layer 2 フィルタ追加時の「起動条件への登録忘れ」がコンパイルエラーとして強制され、本番・プレビューで機能が無言で無効化される障害を未然に防ぐ（測定方法: 新規ダミーフィールド追加で網羅的分解がコンパイルに失敗することの負の検証）
- fingerprint・preview 変換と同じ保護水準に揃い、Layer 2 起動条件の分類判断が 1 箇所に集約される（測定方法: Layer 2 起動条件の bool 分類箇所数が 3 箇所分散 → 1 箇所の構造体構築に減ること）

## BDD受け入れシナリオ

```gherkin
Scenario: Layer 2 起動ゲートの OR 結果がリファクタ前後で不変である
  Given whiten / darken_ink+強度 / enhance_text+強度 / despeckle / super_res の各組み合わせに対する layer2_document_features_enabled の返り値一覧がある
  When フラグ構造体（layer2_feature_flags）からの導出に置き換える
  Then すべての組み合わせで返り値が置き換え前と同一である
  And is_layer1_enabled / is_layer2_enabled / is_any_enabled の返り値も同一である

Scenario: 新フィールド追加時に Layer 2 起動条件への登録がコンパイルエラーとして強制される
  Given CleanOptions に仮の新フィールドを追加した状態がある
  When layer2_feature_flags の網羅的分解に新フィールドを含めない
  Then コンパイルが失敗し「Layer 2 起動条件に入れるか否か」の判断が未了であることが検知できる

Scenario: JS 側の protectFigures.enabledWhen 語彙が固定される
  Given protectFigures の enabledWhen は Rust の Layer 2 起動条件から despeckle を除いた語彙で書かれている
  When CLEAN_OPTION_FIELDS の enabledWhen の語彙からフィールドの追加・欠落が生じる
  Then option_boundary.test.mjs の assert が失敗して語彙の乖離を検知できる
```

## 受け入れ基準
- [x] `CleanOptions` に全フィールドの網羅的分解（`let CleanOptions { ... } = ...`）で構築するフラグ構造体（例: `Layer2FeatureFlags`）と `layer2_feature_flags(&self)` を 1 箇所導入する → `Layer2FeatureFlags`（whiten/darken_ink/enhance_text/despeckle/super_res）と `Layer1FeatureFlags`（deskew/crop_border/unify_margins）を導入し、`layer2_feature_flags(&self)` / `layer1_feature_flags(&self)` を CleanOptions 全 22 フィールドの網羅的分解で 1 箇所に実装（fingerprint と同型の保護・`enhance_text && enhance_strength > 0.0` のペア判定は分類側に集約・src/clean/mod.rs +326/−8・コミット `4a74367`）
- [x] `layer2_document_features_enabled`（`src/clean/mod.rs:390-396`）を flags からの導出に置き換え、OR の結果が不変であることを pin テストで確認する → `self.layer2_feature_flags().any_enabled()` へ置換。pin テスト `layer2_predicates_pin_legacy_behavior_across_option_matrix`（6,400 組み合わせ）を無変更のまま通過 = Layer 2 ゲート byte-identical（OR 結果 `whiten || darken_ink || (enhance_text && enhance_strength > 0) || despeckle || super_res` は不変）
- [x] `is_layer1_enabled`（`mod.rs:423-430`）・`is_any_enabled`（`mod.rs:443-449`）を同型の手書き列挙から flags/既存方針に沿った構造化へ移行し、返り値が不変である → `is_layer1_enabled` は flags 導出 + 既存 content_box overrides 句へ、`is_layer2_enabled` / `is_any_enabled` は本体不変（葉が flags 由来に）。新規 pin `layer1_and_any_predicates_pin_legacy_behavior_across_option_matrix`（512 組み合わせ）で返り値不変を pin
- [x] `build_protection_map`（`src/clean/enhance/apply.rs:517`）と JS `protectFigures.enabledWhen` については本 PBI では構造化せず、JS 語彙の固定 assert のみ追加する（apply.rs は引数構造が異なるため・範囲外改変禁止） → apply.rs は未接触。JS 語彙固定 assert を option_boundary.test.mjs に追加（下記のとおり）
- [x] 新規ダミーフィールド追加時のコンパイル失敗（網羅的分解の漏れ検知）を負の検証で確認する（検証コードはコミットに含めない） → ダミーフィールド `pbi03_dummy_field` 追加で cargo check が E0027 で失敗し、mod.rs:457（fingerprint）・:523（layer2_feature_flags）・:588（layer1_feature_flags）・preview/render.rs:336・:551 の 5 箇所を特定 → 復元後クリーン（検証コードはコミットに含めず）
- [x] JS `protectFigures.enabledWhen`（`gui/dist/settings.js:70-71`）の語彙固定 assert を `gui/tests/option_boundary.test.mjs`（または `tests/fixtures/option_bounds.json` の additive 拡張）へ追加する → option_boundary.test.mjs に追加（テスト 5→6・+26 行）: `enabledWhen.toString()` から `c.<field>` 語彙を抽出し `{whiten, darkenInk, enhanceText, enhanceStrength, superRes}`（Rust ゲート − despeckle）と完全一致 + `enhanceStrength > 0` ガード pin。gui/dist/settings.js は無変更
- [x] 既存の Layer 2 ゲート系テスト（`src/clean/mod.rs` テスト群・`src/cli.rs` テスト群・`tests/guards/architecture_guard.rs`）が無変更で通る → pin 先行で確認のうえ、既存ゲート系テストは無変更で通過（mod.rs テスト 16→19・追加は pin 1 件 + 分類単体 2 件のみ）
- [x] byte-identical を維持する: 出力 PDF/PNG バイト・CLI/JSON 契約・エラー文言・ログ文言・設定 JSON キーを変えない → pin テスト（6,400 + 512 組み合わせ）無変更で通過・gui/dist/settings.js 無変更・Layer2Job/Layer2PageSession seam と fingerprint は未接触

## テスト戦略
- **先に pin**: 既存のゲート系単体テスト（`src/clean/mod.rs` の `is_layer2_enabled` / `layer2_document_features_enabled` 組み合わせテスト、`src/cli.rs` の Layer 2 起動テスト群）がリファクタ前挙動を pin していることを実施前に確認し、不足する組み合わせがあればリファクタ前に追加して Green の状態から始める
- **単体**: `layer2_feature_flags` の分類結果（各 bool がどのフラグに分類されるか）の単体テストを clean/mod.rs 内に追加する
- **byte-identical の検証**: 上記 pin テストがリファクタ後に無変更で通ること ＋ `RUSTC_WRAPPER="" make ci` 全緑。GUI 実行時コード（gui/dist・gui/src-tauri）は変更しないため `make e2e-app` は不要（JS テスト追加は `make ci` 内で実行される）
- **負の検証**: ダミーフィールド追加 → コンパイル失敗を確認 → 復元（コミットに含めない）

## 見積もり
- 1 SP（mod.rs 内で完結・`fingerprint` と同型の実装パターンが同ファイル内に既に存在する・JS 側は assert 追加のみ）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（OR 結果不変）= pin テスト 2 件（layer2 6,400 組み合わせ・layer1/any 512 組み合わせ）+ 分類単体テスト 2 件。シナリオ 2（ダミーフィールド追加でコンパイル失敗）= 負の検証で E0027 が 5 箇所（fingerprint・layer2_feature_flags・layer1_feature_flags・preview/render.rs 2 箇所）を特定。シナリオ 3（JS 語彙固定）= option_boundary.test.mjs の語彙完全一致 assert + `enhanceStrength > 0` ガード pin
- [x] 受け入れ基準をすべて満たす（上記受け入れ基準の evidence 参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存 pin テストは無変更で通過（削除・緩和なし）。追加: mod.rs テスト 16→19（+3）・option_boundary 5→6（+1）。ラウンド全体では 969 → 1,001（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（GUI 実行時コードを変更しないため `make e2e-app` は不要・GUI 依存の Rust コードがないことを実装時に確認する） → ci 1,001/1,001 passed・EXIT=0（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。2026-12-29 実施）。gui/dist/settings.js 無変更 = GUI 実行時コード未変更
- [x] ドキュメント更新済み（ユーザー向け変更なし・README.md・CHANGELOG.md への記載不要を確認。内部構造変更のため） → ユーザー向け変更なし（byte-identical・設定 JSON キー・CLI/JSON 契約不変）のため README.md・CHANGELOG.md への記載不要と判断
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- **コミット**: `4a74367`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- **実装（src/clean/mod.rs +326/−8）**: `Layer2FeatureFlags`（whiten/darken_ink/enhance_text/despeckle/super_res）と `Layer1FeatureFlags`（deskew/crop_border/unify_margins）を導入。`layer2_feature_flags(&self)` / `layer1_feature_flags(&self)` を CleanOptions 全 22 フィールドの網羅的分解で 1 箇所に実装（fingerprint と同型の保護・`enhance_text && enhance_strength > 0.0` のペア判定は分類側に集約）。`layer2_document_features_enabled` → `self.layer2_feature_flags().any_enabled()`、`is_layer1_enabled` → flags 導出 + 既存 content_box overrides 句、`is_layer2_enabled` / `is_any_enabled` は本体不変（葉が flags 由来に）。`any_enabled()` 集約メソッド自体も網羅的分解で「flags 追加済みだが OR 集約に足し忘れ」を未読フィールド lint（clippy -D warnings）で二重検知。OR の結果は不変（whiten || darken_ink || (enhance_text && enhance_strength > 0) || despeckle || super_res）
- **JS（gui/tests/option_boundary.test.mjs +26）**: `protectFigures.enabledWhen` の語彙固定 assert（`enabledWhen.toString()` から `c.<field>` 語彙を抽出し `{whiten, darkenInk, enhanceText, enhanceStrength, superRes}`（Rust ゲート − despeckle）と完全一致 + `enhanceStrength > 0` ガード pin）。gui/dist/settings.js は無変更
- **pin テスト**: 既存 `layer2_predicates_pin_legacy_behavior_across_option_matrix`（6,400 組み合わせ）を無変更のまま通過 = Layer 2 ゲート byte-identical。新規 `layer1_and_any_predicates_pin_legacy_behavior_across_option_matrix`（512 組み合わせ）+ 分類単体テスト 2 件。mod.rs テスト 16→19（+3）・option_boundary 5→6（+1）
- **負の検証**: ダミーフィールド `pbi03_dummy_field` 追加 → cargo check が E0027 で失敗し mod.rs:457（fingerprint）・:523（layer2_feature_flags）・:588（layer1_feature_flags）・preview/render.rs:336・:551 の 5 箇所を特定 → 復元後クリーン
- **保留テーマ非介入**: Layer2Job/Layer2PageSession seam・fingerprint は未接触
- **検証（ラウンド全体）**: `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（EXIT=0・fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。ラウンド開始時 969 → +32）
