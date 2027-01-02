# PBI-2027-01-02-04: Layer 2 `box_mean` の in-place 縦パスと `y_norm` 早期解放によるピーク RSS 削減

- **ステータス**: DONE
- **台帳**: [2027-01-02-03-backlog-evidence-driven-round3.md](../2027-01-02-03-backlog-evidence-driven-round3.md)
- **RICE**: Reach 7 × Impact 2 × Confidence 0.95 / Effort 1 = **13.30**

## ユーザーストーリー

高解像度スキャン PDF を `--enhance-text` / `--darken-ink` で清書する利用者として、出力品質を 1 ビットも変えずにピークメモリ（RSS）を大幅に削減したい。それにより限られた RAM 環境でも安定してバッチ処理できるようにする。

## 根本原因

`src/clean/enhance/filters.rs` で `box_mean_separable_pair_f32` が `&y_norm` を借用したまま `out_a`・`out_b` を保持し、さらに `box_mean_vertical_pass` が `columns` と新規 `out` Vec の両方を確保していたため、`enhance_text` では最大 **6 面**（`darken_ink` では **4 面**）のフル解像度 `f32` バッファが同時に生存していた。呼び出し元の `enhance_text_rgb_impl` は `box_mean` 後に `y_norm` を再参照しない。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: ビット完全一致とピークバッファ半減
- **Given** 非正方形・エッジ形状を含む任意の `width × height` の `f32` 画像バッファと半径組 `(radius_a, radius_b)`
- **When** `box_mean_separable_pair_f32_consuming` が `src` を所有権ごと消費して水平パス直後に `drop(src)` し、単一の再利用 `columns` バッファで `box_mean_vertical_pass_in_place` を実行する
- **Then** 戻り値の `(out_a, out_b)` は `box_mean_serial_reference` とビット完全一致し、退化入力（`0 × 4`・短長スライス）では `(vec![], vec![])` を返す

### シナリオ 2: 固定データセット 31 ケースの出力一致と RSS 削減
- **Given** `perf-dataset/` の決定的合成 PDF 6 本と `pdfukei-base`（`1353e40`）
- **When** `tools/perf/parity.py`（31 ケース）と `tools/perf/bench.py`（交互 5 ラウンド中央値）を実行する
- **Then** 31 ケースすべて一致し、`enhance16`・`enhance-faded16`・`darken-faded16` のピーク RSS が有意に低下し、静穏計測で wall 時間の退行がない

## テスト戦略・負の証明

- 単体テスト: `clean::enhance::filters::tests::box_mean_pair_consuming_matches_serial_reference_bit_for_bit`（8 形状 × 5 半径組 + 退化入力 2 種）。既存 `box_mean_separable_pair_f32` は `#[cfg(test)]` として残し `box_mean_horizontal_pair_pass` を共有。
- 負の証明: `box_mean_vertical_pass_in_place` の分母を `y1 - y0 + 2` へ一時変更して実行 → `1x1 r0` で `left: [20.65625], right: [41.3125]` により即座に FAILED を確認後、原状復帰。

## 6 軸検証結果

- **出力一致**: `tools/perf/parity.py` **31/31 ALL OK**（PDF SHA-256 28 + OCR JSON 3）。
- **ピーク RSS**: `enhance16` `957.3 → 870.5 MiB`（**-86.8 MiB**）、`enhance-faded16` `988.7 → 848.3 MiB`（**-140.4 MiB**）、`darken-faded16` 静穏再計測 `867.1 → 835.5 MiB`（**-31.6 MiB**、初回 `-34.9 MiB`）。
- **wall 時間**: `enhance16` `2.736 → 2.680s`（1.021x）、`enhance-faded16` `3.141 → 3.087s`（1.018x）、`darken-faded16` 静穏再計測 `2.502 → 2.457s`（1.018x、初回 0.948x は負荷 6.85 起因ノイズ）。
- **総 CPU 時間**: `enhance16` `25.5867 → 25.8172s`（+0.9%、sys -7.3%）、`darken16` `13.0450 → 13.2187s`（+1.3%）。
- **バイナリサイズ**: `45,119,840 → 45,119,920` bytes（+80 bytes）。
- **ビルド/CI**: 差分 release ビルド 2m18s。`make ci` 緑（PR 時に更新）。

## DoD

- [x] `box_mean_vertical_pass_in_place`・`box_mean_horizontal_pair_pass`・`box_mean_separable_pair_f32_consuming` 実装
- [x] `enhance_text_rgb_impl` で `y_norm` を消費し、doc コメント更新
- [x] `box_mean_pair_consuming_matches_serial_reference_bit_for_bit` 追加・負の証明完了
- [x] 31/31 parity・交互 5 ラウンド bench・静穏再計測・総 CPU 計測完了
- [x] 台帳・`CHANGELOG.md` 更新
