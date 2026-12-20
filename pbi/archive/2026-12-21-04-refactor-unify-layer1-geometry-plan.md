# PBI (Refactor): Layer 1 幾何計画をベクター／ラスター両経路で共有する

## ユーザーストーリー
pdfukei のメンテナとして、Layer 1 の余白統一・傾き補正・版面枠・単ページ保持の計算を PDF の Form XObject 経路と湾曲後の RGB ラスター経路で共有したい、なぜなら現在は同じ分岐・スケール・クロップ計算が `compose.rs` と `enhance.rs` に二重実装され、片方だけ修正すると湾曲ページと非湾曲ページ、またはプレビューと出力で寸法や版面が食い違うから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 4 番目（PBI-01 のページ判定計画後）
- RICE スコア: 2.80（Reach=8 / Impact=2.0 / Confidence=0.70 / Effort=4.0）
- 根拠: keep-size の単ページ保持、DPI スケール、余白統一など、Layer 1 の仕様変更はベクター版とラスター版の両方に波及する。計画を純粋型へ抽出すれば、片側修正による形状不一致を防げる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- 湾曲補正ありページと湾曲補正なしページで、同じ `--clean` / `--margin-mode` / `--content-box` / single-kept 条件の出力寸法・版面・傾きが一致する
- 余白・DPI・単ページ保持の仕様変更を 1 つの計画関数で行えるようになり、ベクター／ラスターの修正漏れを防げる
- ベクター経路は行列生成、ラスター経路は crop/resize に専念でき、それぞれのテストが計画契約と描画実装に分離できる
- 測定方法: 計画単体テスト、ベクター／ラスターのパリティ統合テスト、既存の Layer 1 テスト・出力 PDF 寸法/バイト・プレビュー画素の回帰、`RUSTC_WRAPPER="" make ci`、GUI 変更時は `make e2e-app` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 湾曲補正あり・なしページで Layer 1 の寸法と版面が一致する
  Given 同じ寸法と版面枠を持つページに、--clean・--margin-mode keep-size/trim/a4/b5・--content-box を指定できる
  And 一方は通常ページ、もう一方は湾曲補正が適用されるページである
  When  出力 PDF と After プレビューを生成する
  Then  両経路の最終表示寸法・統一キャンバス・版面の位置関係は同じ計画値に従い、オプションごとの期待結果と一致する

Scenario: 単ページ維持ページは keep-size で元のサイズを保持する
  Given 見開き分割ページと単ページ維持（解答用紙など）のページが混在し、--unify-margins と既定 keep-size が有効である
  When  湾曲補正の有無それぞれで清書を実行する
  Then  単ページ維持ページは元の表示サイズを保持し、分割由来ページだけが中央値サイズへ揃う
  And  出力 PDF とプレビューの寸法は一致する

Scenario: trim・content-box・傾き補正の既存結果が変わらない
  Given 既存の合成 PDF と trim / content-box / deskew / crop-border / a4 / b5 / single-kept の組み合わせがある
  When  リファクタ後のベクター経路とラスター経路で処理する
  Then  既存の Layer 1 テスト、出力 PDF の寸法・版面・傾き、プレビュー画素はリファクタ前と一致する
```

## 受け入れ基準
- [ ] **純粋な Layer 1 幾何計画**:
  - `src/clean/geometry_plan.rs`（新規、または同等の純粋モジュール）に `Layer1Plan` と計画関数を追加する
  - 入力は表示寸法、スキュー角、正規化 `content_box`、`CleanOptions`、`single_kept`、統一キャンバスとし、出力にスキュー、確定 `content_box`、目標キャンバス寸法、配置モード（clip-only / trim / unified）、スケール・配置情報を含める
  - 純粋関数として副作用なしで単体テストできる。丸め・浮動小数の既存挙動は適用側と計画側の責務を明記して維持する
- [ ] **ベクター経路の置換（`src/clean/compose.rs`）**:
  - `compose_planned_page` の trim / unified / keep-size / single-kept 分岐とスケール計算を `Layer1Plan` から導く形にし、PDF 行列・クリップ矩形の生成だけを残す
  - `apply_layer1_clean` と `apply_layer1_preview_pages` の傾き・`content_box` 検出結果を同じ計画関数へ渡す
  - `unified_target_size_for_layout` の除外規則は PBI-01 のページ判定計画と整合させ、重複計算を残さない
- [ ] **ラスター経路の置換（`src/clean/enhance.rs`）**:
  - `apply_post_dewarp_layer1_rgb` の trim / unified / single-kept / content-box マスク / リサイズ・中央配置を `Layer1Plan` の値から行い、独自の分岐・キャンバス再計算を削除する
  - `apply_layer2_pages` 内の unified canvas 計算も共通計画から取得する
- [ ] **パリティと回帰**:
  - 同じ入力条件でベクター版とラスター版の計画結果（寸法・content box・配置）が一致する単体/統合テストを追加する
  - 既存の `tests/integration/clean_dewarp.rs`、`clean_layer1_attributes.rs`、`clean_single_page_size.rs`、`clean_layer2.rs`、`clean_text_enhance.rs` 等の Layer 1 関連テストがパスする
  - 既存の出力 PDF・プレビュー寸法/画素の回帰を確認する
- [ ] **品質ゲート**:
  - `RUSTC_WRAPPER="" make ci` が全緑である。GUI プレビューに影響する変更のため `make e2e-app` も全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成の見開き＋単ページ混在 PDF に `--clean` / `--unify-margins` / `--margin-mode` / `--content-box` / `--dewarp` を組み合わせ、CLI の出力寸法と GUI プレビューの寸法が一致することを既存 E2E・GUI バックエンドテストで確認する
- 既存の無劣化分割・清書の E2E が回帰なくパスすることを確認する

### 統合テスト
- 湾曲補正が適用されるページと適用されないページを含む混在 PDF で、同じ Layer 1 条件を適用し、両ページの最終寸法・余白・content box が計画と一致することを確認する
- keep-size の単ページ維持、trim、a4、b5、content_box 手動上書き、skew 補正、`crop-border` の既存結果が変化しないことを確認する
- `apply_layer1_clean` / `apply_layer1_preview_pages` / `apply_post_dewarp_layer1_rgb` の結果が同じ計画から導かれることをテストする

### 単体テスト
- `Layer1Plan` の組み合わせ表: 通常 / trim / unify / a4 / b5 × single_kept true/false × キャンバス有無 × content_box 手動/自動
- 0 に近い寸法・非有限値・巨大寸法の安全な扱いと、既存の長辺上限・DPI 計算の境界値をテストする
- 計画関数が入力を変更せず決定論的であることをテストする

## 実装アプローチ
- **Outside-In**: まずベクター経路とラスター経路の寸法・版面パリティを比較する統合テストを追加し、現状の実装差が出るケースを Red にする
- **Red-Green-Refactor**: `Layer1Plan` の純粋テストをグリーンにし、`compose_planned_page` を計画利用へ置換、その後 `apply_post_dewarp_layer1_rgb` を置換して各段で既存テストを実行する
- **リファクタリング**: 置換後に `keep-size` / `single_kept` / `unify_margins` / `trim` の分岐が `compose.rs` と `enhance.rs` に重複していないことを grep で確認する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-01 推奨（ページ判定・統一キャンバス計算の変更と競合しないよう先にマージ）。PBI-04 内では `compose.rs` と `enhance.rs` の両方に触れる
- テスタビリティ: 計画を純粋型にし、PDF レンダリングなしで寸法・配置を検証できる。行列生成とラスター変換は別々の薄いアダプタにする
- 非機能要件: 追加のラスタライズや再読み込みを発生させない。既存の Layer 2 の同時メモリ上限・長辺上限を維持する
- 数値互換: 浮動小数の丸め・`clamp` の位置を既存出力と一致させる。出力 PDF のバイト比較テストがある場合は意図しない変化を許容しない

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# Layer 1 幾何の重複実装と既存テストを検索
grep -RIn "apply_post_dewarp_layer1_rgb\|compose_planned_page\|unified_target_size\|is_layer1_enabled\|KeepSize\|MarginMode::Trim" src/ tests/
# 既存の清書オプションとテストの確認
cargo run -- --help | grep -E "clean|deskew|crop-border|unify-margins|margin-mode|content-box|dewarp"
```
確認済みの重複箇所:
- `src/clean/compose.rs:285-354`（ベクター版の trim / unify / keep-size / single_kept 分岐と行列）
- `src/clean/enhance.rs:1527-1648`（ラスター版 `apply_post_dewarp_layer1_rgb` の同型分岐）
- `src/clean/enhance.rs:394-408`（湾曲適用ページでのラスター版呼び出し）
- `src/clean/compose.rs:503-548` と `src/clean/enhance.rs:1544-1562`（傾き・content_box 検出）
- `src/clean/compose.rs:576-620` と `src/clean/enhance.rs:283-291`・`:1597-1600`（統一キャンバス・single_kept 例外）

未実装の確認: 共通の `Layer1Plan` 型は存在せず、ベクター版とラスター版が個別に計算している。既存の Layer 1 テストを正本としてリファクタする。

### 実装手順
1. 既存の Layer 1 テストと代表 PDF の出力寸法・版面・画素ゴールデンを確認する
2. ベクター版とラスター版の計画パリティを検証する失敗テストを追加する
3. `Layer1Plan` と純粋計画関数を実装し、組み合わせ表の単体テストをグリーンにする
4. `compose_planned_page` を計画利用へ置換し、行列・クリップ生成だけに整理して既存テストを通す
5. `apply_post_dewarp_layer1_rgb` と unified canvas 計算を計画利用へ置換し、湾曲あり/なしのパリティテストをグリーンにする
6. 重複分岐が残っていないことを確認し、`make ci` と `make e2e-app` を実行する

### 落とし穴
- **single-kept の例外を落とさない**: 既定 `keep-size` では単ページ維持ページを統一キャンバスへ縮小せず、元の表示サイズを保持する。trim/a4/b5 の明示モードは既存どおり全ページに適用する
- **content_box の自動検出と手動指定の優先順位**: 手動 `--content-box` は自動 `crop-border` 検出より優先する。この優先順位を計画側でも維持する
- **skew の適用しきい値**: `SKEW_APPLY_MIN_ABS_DEG` 未満では回転しない既存挙動を維持し、検出画像のスケール（解析 DPI / 解析上限）と実ラスターの比率を混同しない
- **長辺上限とメモリ**: Layer 2 の長辺 4200px 上限・同時バッファ上限を破らない
- **プレビュー対象限定**: プレビュー用の Layer 1 は対象ページだけを書き換え、他ページの出力を変えない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] Layer 1 の trim / unify / keep-size / single-kept / content-box / skew の分岐がベクター版とラスター版で共有されている
- [x] 湾曲あり・なし、プレビュー・出力のパリティテストがパスし、既存出力の回帰がない
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑である（697 tests passed / GUI E2E passed）

## 実装結果（2026-12-21）
- `src/clean/geometry_plan.rs` を新設し、`Layer1Plan` / `Layer1Mode`（ClipOnly / Trim / Unified）/ 純粋関数 `plan_layer1`、`should_apply_skew`、`SKEW_APPLY_MIN_ABS_DEG`、`FULL_CONTENT_BOX`、統一キャンバス計算 `unified_target_size_for_pages` / `unified_target_size_for_dims` を追加した。
- `compose_planned_page` は `plan_layer1` の値から PDF 行列（`m_place(scale, offset_x, offset_y)`）とクリップ矩形を生成するだけに整理した。`apply_layer1_clean` / `apply_layer1_preview_pages` の傾き・content_box 検出結果はそのまま同じ計画関数へ渡る。
- `apply_post_dewarp_layer1_rgb` は trim / unified / single-kept / clip-only の分岐とスケール決定を `plan_layer1` に委譲し、ラスター側にはピクセル境界・キャンバス丸め・長辺 4200px 上限・整数中央配置だけを残した。
- `apply_layer2_pages` の unified canvas 計算（`unified_target_size_for_layout`）も `geometry_plan::unified_target_size_for_pages` を利用するよう統合した。
- 計画単体テスト（分岐表・A4/B5 向き・単ページ保持・clip-only・skew しきい値・0/非有限/巨大寸法・決定論性）と、湾曲あり/なしの寸法・content box・プレビュー比率パリティ統合テスト `tests/integration/clean_geometry_parity.rs` を追加した。
