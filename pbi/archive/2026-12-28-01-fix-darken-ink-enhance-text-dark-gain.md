# PBI: 文字濃化と文字明瞭化の併用時に暗側補正が消滅する不具合を修正する

> ステータス: **DONE**（2026-12-28 完了・アーカイブ済み）

## ユーザーストーリー
CLI / GUI でスキャン清書を行う利用者として、「文字を濃くする（`--darken-ink`）」と「ぼやけた文字を読みやすくする（`--enhance-text`）」を同時に有効にしたとき、既に濃い黒字を含むページでも文字明瞭化の暗側補正が効くようにしたい、なぜなら現状では濃い見出し等を含むページで文字濃化が no-op になったにもかかわらず文字明瞭化の暗側ゲインまで 0.0 に潰され、文字が濃くならず逆に輪郭がわずかに薄くなってしまうから

## 優先度
- RICE スコア: **7.60**（Reach=8 / Impact=2.0 / Confidence=0.95 / Effort=2.0 SP）
- 依存関係: なし（`2026-12-28-02` と独立・並列実装可）
- 対象: `src/clean/enhance/apply.rs`、`src/clean/enhance/mod.rs`、`src/clean/enhance/filters.rs`、`src/clean/enhance/tests.rs`、`tests/integration/clean_text_enhance.rs`

## ビジネス価値
- `--darken-ink` と `--enhance-text` の併用時（CLI / GUI バッチ / GUI After・比較プレビュー共通、`I5`）に、既に黒字がある試験問題・一般文書でも文字明瞭化（`--enhance-text`）本来の芯回復とエッジ強調が失われない
- 淡い印字ページでの既存 PBI-11 + PBI-15 統合特性（二重 3x3 USM による過濃化なし、写真・図版・色相・カウンタ・裏写り保護、単一パス・単一エンコード）を壊さない
- 測定方法: Rust 単体テスト（`dark_gain_scale` 算出ロジックと `black_point <= 32` / `ink_strength == 0.0` / 弱適用遷移 / 強適用境界）、統合テスト（`tests/integration/clean_text_enhance.rs` の暗字ページ併用・既存 `pbi11_combined_enhance_avoids_double_usm_and_preserves_bleedthrough_and_color` 回帰）、`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: 既に濃い文字を含むページで文字濃化と文字明瞭化を併用しても暗側補正が効く
  Given 濃い見出し（black_point <= 32 相当）と軽いぼけを含む本文が混在するスキャン PDF がある
  When  --darken-ink と --enhance-text（--enhance-strength 0.5 または 1.0）を併用して処理する（CLI または GUI 比較プレビュー）
  Then  darken_ink が未適用（ink_applied = false）のときは文字明瞭化の暗側ゲインが通常値（1.0）で動作し、ぼけ細線の芯輝度が暗化・エッジ勾配が向上し、輪郭だけが薄くなる現象が起きない
  And   --whiten 未指定かつ ink_applied = false のページでは、出力画素が --enhance-text 単独指定時と一致する

Scenario: 文字濃化の強さが 0.0 または図版保護で未適用のときも文字明瞭化が単独と同等に効く
  Given 文字明瞭化が有効で、--darken-ink --ink-strength 0.0 または非紙地画素不足により darken_ink が未適用（applied = false）になるページがある
  When  Layer 2 清書を実行する
  Then  文字明瞭化は暗側ゲイン 1.0 で適用され、--darken-ink の有無で明瞭化効果が消失しない

Scenario: 淡い印字ページで文字濃化が十分に効く場合は二重 USM による過濃化を起こさない
  Given 全体が淡くぼやけたスキャン PDF（darken_ink の実効補正量が十分に大きいページ）がある
  When  --whiten --darken-ink --enhance-text を併用して処理する
  Then  二重 3x3 USM による過濃化・白ハロー・裏写り悪化・カウンタ潰れ・色相ズレを起こさず、既存の統合テスト基準を満たす

Scenario: 境界付近（black_point が 32 をわずかに超える場合）でも暗側補正が急落しない
  Given black_point が INK_BLACK_POINT_FLOOR（32）直上で darken_ink の実効補正量がごく小さいページがある
  When  --darken-ink と --enhance-text を併用して処理する
  Then  暗側ゲイン係数は black_point <= 32 の 1.0 から強適用時の 0.0 へ連続的に減衰し、境界 1 階調差で明瞭化効果が突然ゼロにならない
```

## 受け入れ基準
- [x] `src/clean/enhance/apply.rs`（または `filters.rs` / `mod.rs` の純粋関数）に、統合時の暗側ゲイン倍率を算出する決定論的ヘルパー（例: `integrated_enhance_dark_gain_scale(ink_outcome: Option<InkContrastOutcome>, ink_strength: f64) -> f64`）を導入し、`encode_layer2_page`（`src/clean/enhance/apply.rs:522-534`）が `clean.darken_ink` だけでなく `ink_outcome` の適用結果を参照する
- [x] `ink_outcome` が `None` または `applied == false`（`black_point <= 32`、`ink_strength == 0.0`、保護後非紙地画素不足など）のとき、暗側ゲイン倍率は `1.0` となる（`--whiten` OFF 時は `--enhance-text` 単独と厳密一致）
- [x] `ink_outcome.applied == true` のときは実効補正量 `effective_amount = ink_strength.clamp(0.0, 1.0) * ink_correction_trust(f64::from(black_point))` に応じて `1.0` から `ENHANCE_INTEGRATED_DARK_GAIN_SCALE`（`0.0`）へ連続的に減衰する（例: 飽和しきい値 `0.25` 程度で `0.0` に到達させ、既存の淡字統合ページ `effective_amount >= 0.25` では従来どおり `0.0` を維持する）
- [x] 既存の `tests/integration/clean_text_enhance.rs::pbi11_combined_enhance_avoids_double_usm_and_preserves_bleedthrough_and_color`、`src/clean/enhance/tests.rs` のゴールデン SHA テスト（`golden_layer2_whiten_darken_output_and_report_pin` 等）、`CleanPageDto` / CLI JSON 契約、単独強度 0 無劣化パススルー（`I1`）がすべて回帰なし
- [x] `tests/integration/clean_text_enhance.rs` に「濃い見出し＋ぼけ細線ページ（`black_point <= 32`）での `--darken-ink --enhance-text` 併用」および「`--ink-strength 0.0` 併用」の統合テストを追加し、芯輝度暗化・勾配向上・単独 `--enhance-text` との一致を検証する
- [x] `src/clean/enhance/tests.rs` に暗側ゲイン倍率算出関数の単体テスト（`None` / `applied=false` / `ink_strength=0.0` / `black_point=32, 33, 40, 80, 128` での連続性・単調性・`[0.0, 1.0]` クランプ）を追加する
- [x] ユーザー向け変更として `CHANGELOG.md` の Unreleased（または該当セクション）に修正内容を記録する
- [x] `RUSTC_WRAPPER="" make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存 CLI E2E テストおよび GUI 比較プレビュー経路（共有コア `encode_layer2_page` 経由）の回帰確認

### 統合テスト
- `tests/integration/clean_text_enhance.rs`:
  - 新規: 濃い黒矩形（`black_point <= 32` になるページ）とぼけ細線を含む合成 PDF で `--darken-ink --enhance-text --enhance-strength 1.0` を実行し、芯輝度暗化・勾配改善・単独 `--enhance-text` との出力一致を確認
  - 新規: `--darken-ink --ink-strength 0.0 --enhance-text` が単独 `--enhance-text` と一致することを確認
  - 回帰: 既存の `pbi11_combined_enhance_avoids_double_usm_and_preserves_bleedthrough_and_color`（淡字での過濃化防止・裏写り/カウンタ/色相保持）を無変更で維持

### 単体テスト
- `src/clean/enhance/tests.rs`:
  - 暗側ゲイン倍率ヘルパーの境界値・単調非増加性・範囲 `[0.0, 1.0]` テスト
  - 既存 `golden_layer2_whiten_darken_output_and_report_pin` 等の無回帰

## 実装アプローチ
- **Outside-In**: 統合テスト（濃い文字＋ぼけ細線での併用 Red）→ 単体テスト（`integrated_enhance_dark_gain_scale` 境界 Red）→ `apply.rs` / `mod.rs` 実装（Green）→ リファクタリング・`CHANGELOG.md`・`make ci`
- **Red-Green-Refactor**: 既存 `ink_correction_trust` を再利用し、小さな純粋関数へ切り出して境界を固定する
- **リファクタリング**: 暗側ゲイン計算を `encode_layer2_page` から分離し、重複やマジックナンバーを避ける

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（CLI/GUI コア共有 `I5` により `src/clean/enhance/` の修正だけで CLI・GUI バッチ・After/比較プレビューすべてに反映）
- テスタビリティ: 決定論的合成画像と純粋関数テストのみでオフライン高速検証可能
- 非機能要件: 追加メモリ確保ゼロ（同時 full-res `f32` バッファ `<= 3` 本維持）、`I1`（未指定/強度 0 無劣化）・`I3`（純 Rust）・`I5`（CLI/GUI 共有）維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
```bash
grep -rn "ENHANCE_INTEGRATED_DARK_GAIN_SCALE\|enhance_text_rgb_impl" src/
```
確認結果:
- `src/clean/enhance/mod.rs:88`: `const ENHANCE_INTEGRATED_DARK_GAIN_SCALE: f64 = 0.0;`
- `src/clean/enhance/apply.rs:468-482`: `darken_ink_rgb_impl(..., true)`（`suppress_usm = true`）
- `src/clean/enhance/apply.rs:522-534`: `if clean.darken_ink { enhance_text_rgb_impl(..., ENHANCE_INTEGRATED_DARK_GAIN_SCALE, protect); }` が `ink_outcome` を見ていないことを確認済み
- `src/clean/enhance/filters.rs:267-273`（`ink_correction_trust`）および `src/clean/enhance/filters.rs:593-600`（`amount <= 0.0` で `applied: false` 早期リターン）を確認済み
- 関連 PBI: [2026-12-20-15-feat-enhance-text-classical.md](2026-12-20-15-feat-enhance-text-classical.md) / [2026-12-20-18-enhance-text-classical-spike-results.md](../2026-12-20-18-enhance-text-classical-spike-results.md)

### 実装手順
1. 統合テストを追加（Red）: `tests/integration/clean_text_enhance.rs` に濃い黒矩形＋ぼけ細線ページでの `--darken-ink --enhance-text` 併用テストと `--ink-strength 0.0` 併用テストを追加し失敗を確認する
2. 単体テストを追加（Red）: `src/clean/enhance/tests.rs` に `integrated_enhance_dark_gain_scale` の境界・連続減衰・単調性・`[0.0, 1.0]` クランプのテストを追加する
3. 最小実装（Green）: `integrated_enhance_dark_gain_scale` を実装し、`src/clean/enhance/apply.rs:522-534` の `encode_layer2_page` から `ink_outcome` と `clean.ink_strength` を渡して呼び出す
4. 回帰・ドキュメント確認: 既存 `pbi11_combined_enhance_avoids_double_usm_and_preserves_bleedthrough_and_color` とゴールデンテストの無回帰を確認し、`CHANGELOG.md` を更新する
5. 検証: `RUSTC_WRAPPER="" make ci` の全緑を確認する

### 落とし穴
- **既存 PBI-11 + PBI-15 統合テストの過濃化上限**: `tests/integration/clean_text_enhance.rs:914-926` は `ink_strength = 0.5`・淡字（`black_point` ≒ 110～135、`effective_amount` ≒ 0.4～0.5）で `combo_core >= b0_core - 2.0` を要求する。単純に `1.0 - effective_amount` にすると `effective_amount = 0.45` で `dark_gain_scale = 0.55` が残り過濃化で落ちるため、十分な適用量（例: `effective_amount >= 0.25`）では `0.0` に飽和させること。
- **不連続ジャンプの回避**: `if applied { 0.0 } else { 1.0 }` だけだと `black_point = 32`（`scale = 1.0`）と `black_point = 33`（`amount = 0.005`, `scale = 0.0`）の 1 階調差で挙動が急変する。`effective_amount` で連続減衰させること。
- **`--whiten` 併用時の `applied == false` 経路**: `darken_ink_rgb_impl` は `applied == false` でも `whiten_requested == true` なら内部で `whiten_rgb_impl` を実行済みなので、後段の `enhance_text_rgb_impl` に `dark_gain_scale = 1.0` を渡せば `--whiten --enhance-text` 併用時と完全に同じ挙動になる。
- **ゴールデンテストの無回帰**: `golden_layer2_whiten_darken_output_and_report_pin` は `enhance_text: false` のため不変であるべき。

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 既存統合テスト・ゴールデンテストの回帰がない
- [x] コードレビュー・リファクタリング完了（グリーン後）
- [x] `CHANGELOG.md` 更新済み
- [x] `RUSTC_WRAPPER="" make ci` が全緑で通る
