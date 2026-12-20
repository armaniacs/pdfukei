# PBI (Refactor): ページ単位の清書・redaction 判定を単一の計画に集約する

## ユーザーストーリー
pdfukei のメンテナとして、出力ページごとの「適用するか・スキップするか・Layer 2 が物理置換するか」の判定を 1 つの計画に集約したい、なぜなら現在は同じ条件が Layer 1 本番・Layer 1 プレビュー・Layer 2・湾曲推定・splitter・text-layer 要約に重複し、片方だけ変更するとプレビューと出力 PDF が静かに食い違うから

## 優先度
- 順位: 大局的コードレビュー・保守性改善ラウンド 1 番目（全清書・redaction 経路の土台。先行必須）
- RICE スコア: 5.40（Reach=9 / Impact=2.0 / Confidence=0.90 / Effort=3.0）
- 根拠: ページスキップ条件の変更が 6 箇所へ波及し、v0.9.8 でも preview の text-layer 要約と本体分割で redaction 条件がずれた修正が入った。判定を純粋関数へ集約すれば、今後の清書・redaction 変更の波及コストと不一致リスクを下げられる。台帳は [2026-12-21-00-backlog-holistic-maintainability.md](../2026-12-21-00-backlog-holistic-maintainability.md)。

## ビジネス価値
- プレビュー・dry-run JSON・本番出力で、ページごとのスキップ理由と適用有無が常に一致する
- `--redact-hidden` と Layer 2 の物理置換条件が 1 箇所で管理され、redaction の実行漏れ・二重実行を防げる
- 新しいページ別オプションやスキップ条件を追加するときの修正箇所が 1 つの判定関数に収まる
- 測定方法: 全経路の判定が一致する単体・統合テスト、既存の出力 PDF バイト・dry-run JSON・警告・プレビュー画素の回帰テスト、`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 同じページに対する適用・スキップ判定が全経路で一致する
  Given /Annots を持つページ、非既定 /UserUnit を持つページ、--no-clean-pages のページ、--clean-mode-pages P:off のページ、通常ページを含む混在 PDF がある
  When  本番分割・Layer 1 プレビュー・Layer 2 プレビュー・湾曲推定・text-layer 要約を実行する
  Then  各経路で同じページが同じ理由でスキップまたは適用され、警告の有無と内容が一致する

Scenario: Layer 2 が物理置換するページの Step 2 redaction 省略判断が一致する
  Given --redact-hidden と --whiten を併用し、/Annots あり/なし、自動湾曲の flat-skipped/applied、手動メッシュのページが混在している
  When  分割とプレビューの text-layer 要約を実行する
  Then  Layer 2 がページを物理置換する場合だけ Step 2 redaction が省略され、分割とプレビュー要約の判断が一致する
  And   既存の redaction 対象・出力 PDF は変化しない

Scenario: 既存の出力とプレビューが変わらない
  Given 既存の代表的な合成 PDF と清書・redaction オプション群がある
  When  リファクタ後の実装で実行する
  Then  dry-run JSON、警告、出力 PDF バイト、プレビュー画素・寸法はリファクタ前と一致する
```

## 受け入れ基準
- [ ] **単一のページ判定計画（`src/clean/plan.rs` 新規、または同等の純粋モジュール）**:
  - PDF から取得するページ事実（`/Annots` 有無、非既定 `/UserUnit`、override の有無）と `CleanOptions` から、出力ページごとの判定結果を返す純粋関数を追加する
  - 判定結果に少なくとも `skip: Option<CleanSkipReason>`、湾曲モード、Layer 1 適用有無、Layer 2 適用有無、`layer2_replaces_page`（Step 2 redaction を省けるか）を含める
  - I/O はページ事実の収集側に残し、判定関数は副作用なしで単体テストできる
- [ ] **重複判定の置換**:
  - `src/clean/compose.rs` の `apply_layer1_clean` と `apply_layer1_preview_pages` のインライン skip 判定を共通判定へ置換する
  - `src/clean/compose.rs` の `unified_target_size_for_layout` のスキップページ除外も同じ判定を使う
  - `src/clean/enhance.rs` の `page_skip_reason` と `apply_layer2_pages` の判定を共通判定へ置換する
  - `src/clean/dewarp/mod.rs` の `resolve_dewarp_for_pages` の skip 判定を共通判定へ置換する
  - `src/splitter.rs` の redaction 対象決定と `layer2_replaces_page` を共通判定へ統一し、`src/preview.rs` の text-layer 要約も新しい `plan_output_pages` 経由で同じ判定を使う
- [ ] **優先順位と警告の維持**:
  - スキップ理由の優先順位（ページ override の `no_clean`・`mode=Off` → `/Annots` → 非既定 `/UserUnit`）を既存どおり維持する
  - 警告メッセージの文言・出力先（stderr / CleanReport warnings）を既存どおり維持する
  - `DewarpMode::Auto` は「物理置換を保証しない」、`Manual` / Layer 2 有効ページは `page_guaranteed_layer2` の既存意味を維持する
- [ ] **回帰・品質ゲート**:
  - スキップ理由と redaction 省略判定のパリティテストを追加する
  - 既存の全テスト（659 件以上）と新規テストがパスし、`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成 PDF と `--whiten` / `--redact-hidden` / `--no-clean-pages` / `--clean-mode-pages` / `--dewarp` / 手動メッシュを組み合わせ、CLI の dry-run と本番実行、GUI プレビュー要約の結果が一致することを既存 E2E または統合テストで確認する
- 既存の代表 PDF の出力 PDF バイトと dry-run JSON がリファクタ前後で一致する回帰テストを固定する

### 統合テスト
- `/Annots`・非既定 `/UserUnit`・override の組み合わせごとに、本番分割と preview text-layer 要約のスキップ/redaction 判断が一致することを確認する
- Layer 2 が物理置換するページ・しないページ（`mode=Off`、`no_clean`、`/Annots`、auto dewarp の flat-skipped）で Step 2 redaction の有無が変わらないことを確認する

### 単体テスト
- 新規の純粋判定関数について、ページ事実 × override × Layer 1/Layer 2/dewarp の組み合わせ表をテストする
- スキップ理由の優先順位（UserOverride > Annotations > UserUnit）と、`page_guaranteed_layer2` の境界値をテストする
- 元の `CleanOptions` を変更しないこと、決定論的であることをテストする

## 実装アプローチ
- **Outside-In**: まず本番分割とプレビュー要約の判定が一致する回帰テスト（現状の重複実装では変更時に壊れるケースを含む）を追加し、Red を確認する
- **Red-Green-Refactor**: 純粋な `PageCleanDecision` と判定関数を追加して単体テストをグリーンにし、`compose` / `enhance` / `dewarp` / `splitter` の重複箇所を 1 つずつ置換して既存テストを回す
- **リファクタリング**: 置換後に同じ条件式が残っていないことを grep で確認し、警告生成も判定結果から統一する

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（他 PBI と並行可能だが、04・05 は本 PBI の判定計画を利用するため先行推奨）
- テスタビリティ: ページ事実を構造体で渡す純粋関数にし、PDF を開かない単体テストを中心にできる
- 非機能要件: 判定は O(ページ数) の軽量処理。PDF の再読み込みや再レンダリングを増やさない
- 不変条件: `I1` 無劣化既定出力、`I3` 純 Rust、`I5` CLI/GUI 共有を維持する

## 実装者向け注記

### 現状コードの確認（2026-12-21 実施済み）
```bash
# 機能キーワードと重複箇所の確認
grep -RIn "page_skip_reason\|page_has_non_empty_annots\|page_has_non_default_user_unit\|page_guaranteed_layer2\|layer2_replaces_page\|no_clean\|PageCleanModeOverride::Off" src/
# 既存 CLI/API の確認
cargo run -- --help | grep -E "clean|redact|dewarp|mode-pages"
```
確認済みの重複箇所:
- `src/clean/compose.rs:147-170`（Layer 1 本番）、`:405-436`（Layer 1 プレビュー）、`:582-603`（統一サイズ中央値除外）
- `src/clean/enhance.rs:584-605`（Layer 2 の `page_skip_reason`）
- `src/clean/dewarp/mod.rs:190-195`（湾曲推定）
- `src/splitter.rs:486-500`・`:757-763`（redaction と Layer 2 物理置換）
- `src/clean/mod.rs:317-349`（Layer 2 適用判定）
- `src/preview.rs:201-240`（text-layer 要約の redaction 実行）

未実装の確認: 既存の `page_skip_reason` / `page_guaranteed_layer2` は存在するが、共通のページ判定計画型は存在しない。今回の PBI は調査・改善タスクとして新設する。

### 実装手順
1. まず既存テストの代表 PDF で、スキップ理由・警告・redaction 対象・dry-run JSON・出力 PDF バイトのゴールデンを確認する
2. `PageFacts` と `PageCleanDecision`、純粋関数 `decide_page` を新規モジュールへ追加し、組み合わせ表の単体テストを書く（Red → Green）
3. `enhance.rs` の `page_skip_reason` を共通判定へ置換し、Layer 2 のスキップ理由・警告が一致することをテストする
4. `compose.rs` の本番・プレビュー・統一サイズ計算、`dewarp/mod.rs` の skip 判定を共通判定へ置換する
5. `splitter.rs` と `preview.rs` の redaction 省略判定を共通判定へ統一し、`/Annots` ありページ・auto dewarp の flat-skipped・手動メッシュの回帰テストを追加する
6. `RUSTC_WRAPPER="" make ci` を実行し、残存する条件式の重複を grep で確認する

### 落とし穴
- `/Annots` と `/UserUnit` の確認は `lopdf::Document` が必要な I/O 寄り処理なので、純粋判定へ PDF 参照を持ち込まない
- スキップ理由の優先順位と警告文言を変えない。既存の `CleanReport` の警告先と回数も一致させる
- `DewarpMode::Auto` を `page_guaranteed_layer2` と同一視しない。auto は平坦フォールバックがあり得るため「保証」に含めない
- プレビューは対象ページだけを処理するため、ページ全体の判定計画を作っても I/O を対象外ページへ広げない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] E2E・統合・単体テストの回帰がすべてパスし、既存の出力 PDF バイト・dry-run JSON・警告・プレビュー画素が不変である（非既定 `/UserUnit` + Layer 2 で Step 2 redaction が省略されていた不整合のみ共通判定で修正し、回帰テストを追加）
- [x] `compose` / `enhance` / `dewarp` / `splitter` / `preview` に重複したスキップ条件が残っていない
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `RUSTC_WRAPPER="" make ci` が全緑である（673 tests passed）

## 実装結果（2026-12-21）
- `src/clean/plan.rs` を新設し、`PageFacts` / `PageCleanDecision` / 純粋関数 `decide_page` と、override を考慮してページ事実を読む `decide_page_for_doc` を追加した。
- `compose.rs`（Layer 1 本番・プレビュー・統一キャンバス中央値除外）、`enhance.rs`（Layer 2）、`dewarp/mod.rs`（湾曲推定）、`splitter.rs`（Step 2 redaction 省略）の重複判定を共通判定へ置換した。`preview.rs` の text-layer 要約は既に共有の `plan_output_pages` 経由で同じ判定を利用する。
- `page_has_non_empty_annots` / `page_has_non_default_user_unit` と検出テストを `plan.rs` へ移し、判定単体テスト・統合パリティテスト `tests/integration/clean_plan_parity.rs` を追加した。
- 統一により、非既定 `/UserUnit` で Layer 2 がスキップされるページが Step 2 redaction の省略対象から外れるようにした（`--redact-hidden --whiten` で非表示側が残る不整合の修正）。
