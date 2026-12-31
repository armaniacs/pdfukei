# PBI: Layer 2 画素カーネルを行並列・参照テーブル化し、清書フィルタをビット完全一致で高速化する

> **ステータス**: `DONE`（ローカル検証済み・PR 未作成）
> **作成日**: 2026-12-31
> **依存**: なし
>
> 注: 後続の [PBI 06](2026-12-31-06-perf-layer2-pipeline-overlap.md) で 3 段パイプラインと参照テーブルのインライン化を追加した。v0.10.7 からの最終的な累積数値は台帳の「追加ラウンド」を参照（`--whiten` 3.64x / `--enhance-text` 3.27x など）。

## ユーザーストーリー
`--whiten` / `--darken-ink` / `--enhance-text` / `--despeckle` を使う利用者として、16 ページ級のスキャン清書にかかる時間を大幅に短縮したい、なぜなら現行実装は全画素ループを 1 コアで実行し、8 コア環境でも 80〜90% の時間をシングルスレッドのピクセル演算と参照補間に費やしているから

## ビジネス価値
- 同一環境（Apple M1 8 コア / 16 GiB / release）の交互 2 ラウンド中央値（16 ページ合成スキャン PDF）:
  - `--enhance-text`: `11.813s → 4.789s`（**2.47x**, -59.5%）
  - `--whiten`: `8.319s → 3.473s`（**2.40x**, -58.2%）
  - `--darken-ink`（薄い文字の合成フェード資料）: `11.121s → 4.494s`（**2.47x**, -59.6%）
  - `--darken-ink`（通常濃さの資料）: `5.999s → 3.205s`（**1.87x**, -46.6%）
  - `--despeckle`: `4.128s → 2.667s`（**1.55x**, -35.4%）
  - `--whiten` / `--enhance-text`（薄墨・照明ムラ）: `8.356 → 3.598s`（2.32x）/ `11.760 → 4.811s`（2.44x）
- 全ワークロード・全追加フラグ組み合わせで出力 PDF SHA-256 が v0.10.7 と完全一致（再圧縮・画質・色・保護マップ・レポート値は不変）。
- 測定方法: 固定合成データセット（`synth_single_dense.pdf` / `synth_spread_16p.pdf` / `synth_faded_16p.pdf`、ハッシュは台帳記載）に対する `wait4`/`ru_maxrss` 計測、出力 SHA-256 比較、`make ci`。

## BDD受け入れシナリオ

```gherkin
Scenario: 行並列化した Layer 2 フィルタが旧実装とビット完全一致する
  Given 固定の合成スキャン PDF（通常・薄い文字・ダスト付き）がある
  When v0.10.7 と本変更で --whiten / --darken-ink / --enhance-text / --despeckle を実行する
  Then すべての出力 PDF の SHA-256 が完全一致する

Scenario: 参照テーブルと帯分割 Sauvola がシリアル実装とビット完全一致する
  Given 任意の幅・高さ・グリッドサイズの画素バッファがある
  When BackgroundSampleAxes / ProtectionSamplingTable / 帯分割 sauvola_dark_mask を実行する
  Then 旧 sample_bilinear と旧シリアル Sauvola の結果とビット単位で一致する
  And 意図的に実装を壊すと対応する parity テストが失敗する

Scenario: 並列化後も make ci の全契約テストが通る
  Given Layer 2 の行並列化と参照テーブル化が実装されている
  When make ci を実行する
  Then 既存の golden ハッシュ pin・統合テスト・CLI E2E を含む全テストがパスする
```

## 受け入れ基準
- [x] `filters.rs` の `whiten_rgb_impl` / `apply_darken_ink_tone_pass` / `enhance_text_rgb_impl` / `sauvola_dark_mask` / `rgb_to_luma` / `box_mean_separable_f32` / `paper_candidate_fraction` / `classify_color` が行・列・バケット並列化され、算術順序は旧シリアル実装と同一である
- [x] `BackgroundSampleAxes`（背景照明マップ）と `ProtectionSamplingTable`（図版保護マップ）を導入し、旧 `sample_bilinear` とビット一致する単体テストを追加した（負の証明済み: 1e-9 / 1e-6 の摂動で失敗）
- [x] `estimate_illumination_map` の 8x8 バケット和をバケット単位で並列化し、各バケットの f64 加算順序を保持した
- [x] `SignalFigureProtectionEstimator::estimate` のタイル採点を並列化した
- [x] `rgba_premul_to_rgb_on_white` を画素並列化した
- [x] 帯分割 Sauvola のシリアル参照一致テストを追加した（負の証明済み: 閾値 +50 の摂動で失敗）
- [x] 16p 各フィルタで 1.55〜2.47x の短縮を達成（交互 2 ラウンド中央値、最大 -59.6%）
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- v0.10.7 と最終バイナリの出力 PDF SHA-256 を比較（`synth_single_dense` / `synth_spread_16p` / `synth_faded_16p` の split・clean・whiten・darken・enhance・despeckle・ocr、`--super-res` 単独、`--clean --whiten`、`--clean --enhance-text`、`--super-res --enhance-text --darken-ink`、薄い文字への `--despeckle`）

### 統合テスト
- 既存 `src/clean/enhance/tests.rs::golden_layer2_whiten_darken_output_and_report_pin`（画像 SHA-256 pin）および CLI E2E の Layer 2 契約テスト
- `tests/integration/clean_figure_protection.rs` / `clean_text_enhance.rs` / `clean_mono_despeckle.rs` / `clean_layer2.rs` が退行なくパス

### 単体テスト
- `raster::tests::background_sampling_axes_match_legacy_bilinear_bit_for_bit`
- `protect::tests::sampling_table_matches_legacy_bilinear_bit_for_bit`
- `filters::tests::sauvola_dark_mask_matches_serial_reference_across_row_bands`
- 既存 `box_mean_separable_f32_matches_naive_reference_and_handles_boundaries` を含む enhance 70 テスト

## 実装アプローチ
- **Outside-In**: `sample` プロファイルでホットスポット（`whiten_rgb_impl` / `box_mean_separable_f32` / `FigureProtectionMap::sample_bilinear` / `estimate_illumination_map` / `sauvola_dark_mask` / `rgba_premul_to_rgb_on_white` / JPEG encode）を特定し、実測→段階実装（行並列 → 参照テーブル → 縦 box mean・タイル並列）の順に 1 変数ずつ効果を確認
- **Red-Green-Refactor**: 先に出力 SHA-256 一致と単体 parity テストの契約を固定し、既存の数式・加算順序を変えずに並列化。最後に重複したシリアル経路を参照テーブルへ一本化
- **リファクタリング**: 旧 `sample_bilinear` はテスト専用オラクルとして `#[cfg(test)]` に残し、本番経路は参照テーブル版のみにした

## 見積もり
3 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: `rayon`（既存依存）のみ。新規クレート・モデル・API 変更なし
- テスタビリティ: 公開しない社内ヘルパのビット一致テスト、既存 golden ハッシュ pin、CLI 出力 SHA-256 比較、負の証明 2 件
- 非機能要件（6 軸）:
  - レイテンシ: 1.50〜2.53x（上記）
  - ピーク RSS: 多くのフィルタで同等〜微減（`--whiten` 757→750 MiB、`--despeckle` 754→720 MiB）。`--enhance-text` のみ +22〜81 MiB（縦 box mean の一時スクラッチ `columns` 1 面分）。16p で最大 822 MiB にとどまり、旧実装の 741〜773 MiB から <11% 増
  - 出力一致: 全比較ケースで PDF SHA-256 完全一致
  - バイナリサイズ: 変化なし（rayon は既存依存）
  - ビルド/CI: ローカル release 再ビルドは 2m14〜2m19（既存と同水準）
  - 総 CPU: 行並列で wall 短縮に比例して使用コアが増えるが、演算量・加算順序は不変
- 残るシリアル律速（次回候補）: JPEG エンコード（`image` crate、16p の 12〜40%）、hayro レンダリング（`RenderCache` が `!Send`）、despeckle の連結成分走査

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-31）
```bash
# プロファイル（macOS sample）
sample <pid> 4 -file enh.sample
```
確認結果（v0.10.7, 16p `--enhance-text`）: `whiten_rgb_impl` 835・`box_mean_separable_f32` 542・`FigureProtectionMap::sample_bilinear` 328・`estimate_illumination_map` 177・`SignalFigureProtectionEstimator::estimate` 145 サンプル。rayon ワーカーは待機状態で、メインスレッド 1 コアが飽和していた。

### 実装手順
1. `filters.rs` の各画素ループを `par_chunks_mut(width * 3)` / `par_chunks_mut(width)` へ変換し、各画素の演算順序を維持する
2. `raster.rs` に `BackgroundSampleAxes`、`protect.rs` に `ProtectionSamplingTable` を追加し、`sample_bilinear` と同じ式・型順序で参照する
3. `estimate_illumination_map` を 8x8 バケット並列化、`box_mean_separable_f32` の縦パスを列並列化（一時 `columns` バッファ）、`SignalFigureProtectionEstimator::estimate` のタイル採点を並列化する
4. `ocr/render.rs::rgba_premul_to_rgb_on_white` を画素並列化する
5. 単体 parity テストを追加し、1e-9 / 1e-6 / 閾値 +50 の一時摂動で失敗することを確認（負の証明）→ 原状復帰
6. `RUSTC_WRAPPER="" make ci`（1,031/1,031）と出力 SHA-256 比較を実行する

### 落とし穴
- `for_each_init` の状態は複数バンドで再利用され得るため、Sauvola の `col_sum` / `col_sq` は各バンド先頭で `fill(0)` すること
- `box_mean_separable_f32` の縦パスは f64 の逐次加減算順序を変えないこと（行並列で再計算すると丸めが変わる）
- `FigureProtectionMap::sample_bilinear` の f32 演算順序（`top * (1-ty) + bot * ty`）を崩さないこと
- `--no-protect-figures` や `enhance_strength = 0.0` の no-op 経路は既存テストで pin 済みのため触らない

## Definition of Done
- [x] 全BDDシナリオが自動テスト・実測で検証済み（負の証明 2 件を含む）
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）
- [x] 出力 PDF SHA-256 が全比較ケースで一致する
- [x] CHANGELOG.md 更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（PR 未作成）
