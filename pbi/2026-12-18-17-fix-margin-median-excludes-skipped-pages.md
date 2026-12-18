# PBI: 余白統一の中央値サイズ計算から清書スキップページ（/Annots・--no-clean-pages）を除外する

優先度: 順位10 / RICE 5.7（Reach 6 × Impact 1 × Conf 0.95 / Effort 1）
依存: 10 完了後（`src/clean/compose.rs` を共有）

## ユーザーストーリー

`--no-clean-pages` や `/Annots` 付きページを含む PDF を `--clean` / `--unify-margins` で処理する利用者として、清書をスキップする異常寸法のページが他の分割ページの統一サイズを歪めないでほしい。なぜなら現在の `unified_target_size` とプレビュー側の中央値計算は `skipped.is_some()` のページ寸法も含めて中央値を計算しており、スキップ対象のページが中央値を別サイズへ引っ張ると、本来揃えたい分割由来ページのサイズ・配置が変わってしまうから。

## ビジネス価値

- `/Annots` で Layer 1 を安全スキップしたページや `--no-clean-pages` 指定ページがあっても、残りのページの余白統一が意図どおりの中央値サイズになる。
- フル実行と After プレビューで統一サイズが一致し、プレビューと出力の齟齬を防ぐ。
- 測定方法: 550x700 の分割ページ 2 枚＋2000x3000 の `/Annots` スキップページ 1 枚の合成 PDF で、`--clean`（keep-size）の分割ページ出力サイズが 550x700 のままで、スキップページは元サイズ 2000x3000 を保持すること。

## BDD受け入れシナリオ

```gherkin
Scenario: /Annots でスキップされる異常寸法ページが中央値を歪めない
  Given 550x700 の見開き分割ページ 2 枚と、2000x3000 の /Annots 付きスキップページ 1 枚を含む合成 PDF がある
  When  --clean（既定 keep-size）で清書する
  Then  分割由来の 2 ページは 550x700 の統一サイズで出力される
  And    /Annots ページは元の 2000x3000 サイズのまま保持される

Scenario: --no-clean-pages 指定ページも中央値計算から除外される
  Given 分割ページ 2 枚と --no-clean-pages で指定した極端な縦長ページ 1 枚がある
  When  --clean --no-clean-pages 3 を実行する
  Then  分割ページの統一サイズは指定ページの寸法に影響されない
  And    After プレビューと本体出力の分割ページ寸法が一致する

Scenario: 全ページがスキップ対象でも 0 サイズにならず安全にフォールバックする
  Given 全ページが /Annots または no-clean で Layer 1 スキップ対象である
  When  --clean を実行する
  Then  中央値計算が空になって 0x0 キャンバスを作らず、既存のスキップ保持動作になる
```

## 受け入れ基準

- [ ] `src/clean/compose.rs` の本実行 `unified_target_size` が `skipped.is_some()` のプランを KeepSize の中央値計算から除外する（既存の single-kept 除外と整合）
- [ ] プレビュー側 `apply_layer1_preview_page` の中央値計算も同じスキップ判定・除外規則を使い、本体と一致する
- [ ] 除外後に対象ページが 0 件の場合は全ページ寸法へのフォールバックまたは安全な未使用値とし、0 除算・0 サイズ出力を起こさない
- [ ] `/Annots` スキップページ・`--no-clean-pages` スキップページを含む中央値計算の自動テスト（本実行＋プレビュー）を追加する
- [ ] 既存の単ページ維持 keep-size テスト（`tests/clean_single_page_size.rs`）と A4/Trim の既存契約テストがパスする
- [ ] `CHANGELOG.md` を更新し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--clean --no-clean-pages` と `/Annots` 付き合成 PDF を CLI で処理し、分割ページとスキップページの出力寸法を検証する。

### 統合テスト
- `tests/clean_single_page_size.rs`（または新規 `tests/clean_margin_median.rs`）に「通常分割ページ + 極端寸法のスキップページ」を追加し、`report.output_layout` と出力ページ辞書の寸法を検証する。
- `render_cleaned_page_preview_png` で分割ページの縦横比が本体出力と一致することを確認する。

### 単体テスト
- `PlannedPage` / 寸法リストからの中央値計算ヘルパーに、スキップ除外・single-kept 除外・全件除外フォールバックの単体テストを追加する（可能なら純粋関数へ抽出）。

## 実装アプローチ

- **Outside-In**: 異常寸法のスキップページを含む合成 PDF テストを先に追加し、現状分割ページの統一サイズが歪む（RED）ことを確認する。
- **Red-Green-Refactor**: `unified_target_size` とプレビュー側の dims 収集条件を共通ヘルパー化し、`skipped.is_some()` を除外する。空集合フォールバックを明示する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: 10 完了後（同じ `src/clean/compose.rs` の境界防御修正と直列）。
- 既存仕様: `MarginMode::KeepSize` では single-kept ページを既に除外している（`src/clean/compose.rs:503-512`）。同じ規則へ `skipped` を追加する。
- 非機能要件: 中央値計算はページ数に対して O(N log N) の軽量処理であり、追加コストはない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "fn unified_target_size\|single_kept\|skipped" src/clean/compose.rs | head -30
```

確認済みの事実:
- `src/clean/compose.rs:503-512`: `unified_target_size` は `mode == KeepSize && p.single_kept` のみ除外し、`p.skipped` は除外していない。
- `src/clean/compose.rs:358-373`: `apply_layer1_preview_page` の dims 収集も single_kept のみ除外し、スキップページを含む。
- `src/clean/compose.rs:147-175`: `PlannedPage` は `skipped: Option<CleanSkipReason>` を保持している。
- 既存 `tests/clean_single_page_size.rs` は single-kept ページのサイズ保持を検証しているが、`/Annots`・`--no-clean-pages` スキップページが中央値を歪めるケースは未テスト。

### 実装手順

1. 550x700 の分割ページ 2 枚＋2000x3000 の `/Annots` ページ（または `--no-clean-pages` 指定の 2000x3000 ページ）からなる合成 PDF テストを追加し、現状の分割ページサイズ歪みを確認する。
2. `unified_target_size` の dims フィルタに `p.skipped.is_none()`（KeepSize 時）を追加する。プレビュー側も同じ条件でフィルタする（可能ならヘルパーで共有）。
3. 全ページがスキップ対象の場合のフォールバックと、既存の single-kept / A4 / Trim テストを確認する。
4. `CHANGELOG.md` を更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- `MarginMode::A4` / `B5` は明示指定時に全ページへ適用する既存契約なので、スキップページの除外は KeepSize の中央値計算のみに限定する（スキップページ自体は従来どおり Layer1 未適用で保持）。
- プレビューと本体の除外条件がずれると縦横比が変わるため、条件を関数共有するか同じテストで両方を検証する。
- 全件スキップで `unified_target_size_for_dims` が `(0,0)` を返しても `compose_planned_page` が呼ばれない（全件 skipped）ことを確認する。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`、必要なら README の keep-size 説明）
