# PBI: Layer 2 画素フィルタと参照テーブル入口の境界ガードを統一する

> **ステータス**: **READY**
> **実行順**: 11 / 15
> **RICE**: 4.0（Reach=4 / Impact=1 / Confidence=1.0 / Effort=1）
> **依存**: なし
> **種別**: fix（防御的ガード追加。正常入力の bitwise 出力は不変）
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md) / レビュー: `.holistic-review-tmp/holistic-2026-12-31.md` 18 節（候補13）
> **対象**: `src/clean/enhance/raster.rs`、`src/clean/enhance/filters.rs`、`src/clean/protect.rs`

## ユーザーストーリー
pdfukei の保守担当として、Layer 2 の画素フィルタと図保護の参照テーブル入口が、短い RGB バッファや乗算オーバーフローする寸法を受け取ってもパニックせず安全な no-op／既定値へ収束してほしい、なぜなら同じモジュール内でも検査済みの関数（`darken_ink_rgb_impl`・`enhance_text_rgb_impl`・`FigureProtectionMap::estimate`）と未検査の関数が混在しており、入力経路や将来の呼び出し追加次第でスライス範囲外・添字範囲外 panic（debug では乗算オーバーフロー panic）を起こし得るから。

## ビジネス価値
- 不正・縮退入力（バッファ不足、`width * height * 3` が `usize` を超える寸法）でプロセスがパニックせず、既存の縮退時の契約（no-op または空の保護マップ）に一致する。
- Layer 2 フィルタの境界契約が 1 つのヘルパー（`checked_rgb_len`）に集約され、新しいフィルタ追加時に同じ検査漏れを繰り返しにくくなる。
- 正常系の出力は既存テスト・bitwise parity pin のまま不変で、画質・出力 PDF バイトへの影響はない。

## 背景（現状と検査済み関数との非対称）

### 未検査の箇所（2026-12-31 実測）
- `src/clean/enhance/filters.rs:460-481` `whiten_rgb_impl`: `width == 0 || height == 0` のみ検査（:467-469）。`:480` の `&mut rgb[..width * height * 3]` は乗算オーバーフロー（debug で panic、release でラップ）や短い `rgb` でスライス範囲外 panic。`paper_candidate_fraction`（:425-441）や `estimate_illumination_map` にも未検査の乗算・添字がある。
- `src/clean/enhance/filters.rs:595-613` `normalize_illumination_luma`: 冒頭で `vec![0.0f32; width * height]` と `estimate_illumination_map` を実行し、`width == 0` 判定は :599（確保後）。`:609-613` の `rgb[idx..idx+2]` 添字は `rgb.len()` 未検査、`:598` の確保長も乗算未検査。`height == 0` は :599 の判定にすら乗らない。
- `src/clean/enhance/filters.rs:751-769` `apply_darken_ink_tone_pass`: `width == 0 || height == 0` のみ検査（:764-766）。`:769` の `rgb[..width * height * 3]` スライス、およびループ内の `y_norm[i]`・`local_mean[i]`・`rgb` 添字は長さ未検査。
- `src/clean/enhance/raster.rs:286-318` `estimate_illumination_map`: `w8 * h8`（:293-294）の乗算と `vec` 確保長が未検査。`width > 0 && height > 0` でも `rgb` が不足していると :308-312 の `rgb[idx..idx+2]` で panic。`width * height` がオーバーフローする寸法では `y * width + x` のインデックス計算も破綻する。
- `src/clean/protect.rs:143-199` `ProtectionSamplingTable` / `sampling_table` / `sample_bilinear_with`: テーブルは `x: Vec<...>` / `y: Vec<...>` のみで対象 `width`/`height` を持たない。:194-195 の `table.x[x]` / `table.y[y]` は長さ未確認で、`Debug` 既定や別寸法向けテーブルを渡すと添字範囲外 panic。`:196-197` の `values[y0 * mw + x0]` も `values` 長との整合を確認しない。

### 検査済みの関数（非対称の基準）
- `src/clean/enhance/filters.rs:815-831` `darken_ink_rgb_impl`: `width == 0 || height == 0 || rgb.len() < width * height * 3` で no-op（`InkContrastOutcome { black_point: 0, applied: false }`）を返す。ただし乗算自体は未検査なので、この関数も `checked_rgb_len` に寄せて完全にする。
- `src/clean/enhance/filters.rs:908-923` `enhance_text_rgb_impl`: `width == 0 || height == 0 || rgb.len() < width.saturating_mul(height).saturating_mul(3) || !strength.is_finite() || strength <= 0.0` で早期 return。
- `src/clean/protect.rs:236-241` `SignalFigureProtectionEstimator::estimate`（および `FigureProtectionMap::estimate` 相当の入口）: `width.checked_mul(height).and_then(|n| n.checked_mul(3))` で長さを計算し、`rgb.len() < expected` なら `FigureProtectionMap::empty()` を返す。
- `src/clean/protect.rs:746-766` に `empty_and_truncated_buffers_return_empty_map`、`sampling_table_matches_legacy_bilinear_bit_for_bit` の既存テストがあり、保護マップ側の正常系 bitwise 一致は pin 済み。

## BDD受け入れシナリオ

```gherkin
Scenario: 短い RGB バッファで各フィルタ入口がパニックしない
  Given width と height が正の値で、rgb.len() が width * height * 3 未満である
  When whiten_rgb_impl / normalize_illumination_luma / apply_darken_ink_tone_pass / estimate_illumination_map を呼ぶ
  Then いずれもパニックせず、変更系は入力を書き換えずに no-op、参照系は空または既定値（例: 全 0 / 既定背景）を返す

Scenario: 乗算がオーバーフローする寸法でもパニックしない
  Given width と height が usize の乗算で width * height * 3 がオーバーフローする値である
  When 各フィルタ入口と checked_rgb_len を呼ぶ
  Then パニックもラップもせず None または no-op／既定値として扱われる

Scenario: 参照テーブルの長さが不足していても添字範囲外にならない
  Given ProtectionSamplingTable が対象の width/height より短い、または既定値である
  When sample_bilinear_with(table, x, y) を呼ぶ
  Then パニックせず安全なフォールバック値（0.0 または map の既定サンプル）を返す

Scenario: 正常入力の出力はビット単位で不変
  Given width > 0、height > 0、rgb.len() >= width * height * 3 の通常画像と有効な保護マップがある
  When whiten / darken_ink / enhance_text / illumination_map / sampling_table を実行する
  Then 各画素と参照テーブルの結果が変更前とビット単位で一致する
```

## 受け入れ基準
- [x] `src/clean/enhance/raster.rs` に `checked_rgb_len(width: usize, height: usize) -> Option<usize>` を追加し、`width.checked_mul(height).and_then(|n| n.checked_mul(3))` を単一の定義とする
- [x] `whiten_rgb_impl`・`normalize_illumination_luma`・`apply_darken_ink_tone_pass`・`estimate_illumination_map`・`paper_candidate_fraction` の各入口が `checked_rgb_len` で長さと乗算を検査し、`None` または `rgb.len() < expected` のときパニックせず no-op／既定値へ収束する
- [x] `darken_ink_rgb_impl` の `width * height * 3` 直書き（`filters.rs:829`）を `checked_rgb_len` 経由に統一し、オーバーフロー時も no-op を返す（既存の no-op 戻り値 `InkContrastOutcome { black_point: 0, applied: false }` を維持）
- [x] `ProtectionSamplingTable` に `width` / `height` を持たせるか同等の方法でメタデータを保持し、`sampling_table` で設定、`sample_bilinear_with` でテーブル長（および `values` 長）を確認して不足時は安全なフォールバック（例: `0.0`）を返す。debug ビルドでは `debug_assert` で開発時に検知できる
- [x] 上記の縮退入力（短いバッファ・ゼロ寸法・乗算オーバーフロー寸法・短い/既定の sampling table）でパニックしないことを検証する単体テストを `filters.rs` / `raster.rs` / `protect.rs` に追加する
- [x] 正常入力の出力がビット不変であることを既存の bitwise parity pin（`sampling_table_matches_legacy_bilinear_bit_for_bit` 等）と新規の正常系テストで確認する。既存テストの削減・緩和はしない
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- 単体（`src/clean/enhance/filters.rs`）: 各関数へ `(width, height)` と短い `rgb` の組合せ（例: 4x4 に対して 10 バイト）、ゼロ寸法、`usize::MAX` 近傍の寸法を渡し、panic せず no-op（出力バッファが不変）／既定値を返すことを assert。
- 単体（`src/clean/enhance/raster.rs`）: `checked_rgb_len` の正常値・`None` オーバーフロー・ゼロ寸法を表駆動でテスト。`estimate_illumination_map` の短いバッファ・オーバーフロー寸法の既定戻り値を確認。
- 単体（`src/clean/protect.rs`）: 既定の `ProtectionSamplingTable` や短いテーブルを `sample_bilinear_with` に渡して範囲外 panic が起きずフォールバックすること。正常系は既存 `sampling_table_matches_legacy_bilinear_bit_for_bit` を無変更で通過。
- 回帰: `clean::enhance`・`clean::protect` の既存テストと golden/parity テストを無変更で通過。
- 負の検証: 追加したガードを一時的に外して新テストが debug ビルドで FAIL（スライス範囲外／オーバーフロー panic）することを確認し、復元後に PASS（コミットには含めない）。

## 実装アプローチ
1. `raster.rs` に `pub(super)` または `pub(crate)` の `checked_rgb_len(width, height) -> Option<usize>` を追加する。
2. 変更系入口（`whiten_rgb_impl`、`apply_darken_ink_tone_pass`、`darken_ink_rgb_impl`）は `let Some(expected) = checked_rgb_len(width, height) else { return ... };` と `rgb.len() < expected` の早期 return を先頭に置き、no-op の戻り値・既定値は既存の早期 return と同じ形に揃える。
3. 参照系入口（`normalize_illumination_luma`、`estimate_illumination_map`、`paper_candidate_fraction`）は長さ不正時に、呼び出し元がそのまま処理できる既定値を返す（例: `normalize_illumination_luma` は空 Vec または `width * height` を安全に確保できない場合は空 Vec、`estimate_illumination_map` は既定背景 `vec![255.0]` など現行の空/既定経路と整合するもの）。呼び出し側（`darken_ink_rgb_impl` 等）は入口ガードで既に弾くため、正常系の意味は変わらない。
4. `protect.rs` の `ProtectionSamplingTable` に `width: usize` / `height: usize` を追加（`#[derive(Default)]` は 0 初期化のまま）し、`sampling_table` で設定。`sample_bilinear_with` は `table.x.len() <= x` / `table.y.len() <= y` または `table.width != width` 等の不整合時に `0.0` を返す（`debug_assert` も併用可）。`values` の添字前にサイズ確認も合わせて行う。
5. 既存の bitwise parity pin と `make ci` で正常系不変を確認する。

## 見積もり
- SP: 1（根拠: 3 ファイルへの小さなガード追加と単体テストのみ。アルゴリズム・正常系の演算順序は変更しない）

## 技術的考慮事項
- **`checked_rgb_len` の SSOT**: 長さ計算を `width.checked_mul(height).and_then(|n| n.checked_mul(3))` に一本化し、`darken_ink_rgb_impl` の `width * height * 3` 直書きも置き換える。`enhance_text_rgb_impl` の `saturating_mul` 版も可能なら揃えるが、既存の早期 return 条件を変えない。
- **no-op／既定値の統一**: 変更系は呼び出し前のバッファを一切書き換えない（短いバッファでは書き換え可能な領域すら触らない）。`darken_ink_rgb_impl` は existing の no-op 戻り値（`black_point: 0, applied: false`）、`whiten_rgb_impl` は戻り値なしの即 return、`apply_darken_ink_tone_pass` も即 return に合わせる。参照系の既定値は現行のゼロ次元経路と同値にし、新しい挙動差を作らない。
- **sampling table 長ガード**: `ProtectionSamplingTable` は `Default` で空ベクトルになるため、空テーブルと `sample_bilinear_with` の組合せが元々 panic し得る。`sample_bilinear_with` は入口で `map` の grid/values 検査（既存 :190-192）に加え、テーブル長・寸法一致・`values` インデックス安全性を確認する。既存 `sampling_table_matches_legacy_bilinear_bit_for_bit` の f32 演算順序は変えない。
- **`estimate_illumination_map` の確保前ガード**: `vec![0.0f64; w8 * h8]` より前に `checked_rgb_len` で弾く。`w8`/`h8` は `width.div_ceil(8)` なので `width.checked_add(7)` のオーバーフローにも注意し、`checked_rgb_len` が `None` なら早期 return する構成にする。
- **並列処理との整合**: `par_chunks_mut` / `par_iter_mut` の分割は入口ガード通過後の正常寸法にのみ適用されるため、レイヤ分割や f64 加算順序は変更しない。
- **パフォーマンス**: 追加は入口の整数演算数回のみ。既存の性能改善（PBI 03〜07）のベンチ・bitwise 一致に影響しない。

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '420,520p' src/clean/enhance/filters.rs
sed -n '590,620p' src/clean/enhance/filters.rs
sed -n '745,775p' src/clean/enhance/filters.rs
sed -n '815,835p' src/clean/enhance/filters.rs
sed -n '905,930p' src/clean/enhance/filters.rs
sed -n '284,320p' src/clean/enhance/raster.rs
sed -n '142,208p' src/clean/protect.rs
```
既実装確認済み（2026-12-31 実測）: 上記の未検査箇所と、`darken_ink_rgb_impl` / `enhance_text_rgb_impl` / `estimate` の検査済み箇所が現存（未対処）。

### 実装手順
1. 先に縮退入力の単体テストを追加し、現行実装で RED（短いバッファでのスライス範囲外 panic、debug での乗算オーバーフロー panic、既定テーブルでの添字 panic）を確認する。
2. `checked_rgb_len` を追加し、各入口へ適用する。
3. `ProtectionSamplingTable` の長さガードを追加する。
4. 正常系の既存 bitwise parity pin が無変更で green であることを確認する。
5. `cargo test -p pdfukei --lib clean::enhance`・`cargo test -p pdfukei --lib clean::protect` → `RUSTC_WRAPPER="" make ci`。

### 落とし穴
- debug ビルドでは `usize` 乗算オーバーフローが panic、release ではラップする。テストは両モードで安全な `checked_mul` 経路を通ることを意識し、`usize::MAX` 等の寸法を使う。
- `normalize_illumination_luma` の `width == 0` 判定は現在 `vec` 確保の後にあるため、ガードを先頭へ移す際に既存のゼロ次元戻り値（空または長さ 0 の Vec）と互換であることを確認する。
- `estimate_illumination_map` は呼び出し元でゼロ次元を既に弾いているが、単体でも安全に既定値を返すこと。`darken_ink_rgb_impl` の `active_map` や `sampling_table` の生成順序は変えない。
- `sample_bilinear_with` は `#[inline(always)]` のホットパス。長さ確認のコストが最小になるよう `table.x.get(x)` / `table.y.get(y)` 等を使い、正常系の数値演算は元の式のまま保つ。
- `protect.rs` / `raster.rs` は PBI 22（画素ユーティリティ集約）の後続対象。関数配置や公開可視性を大きく変えず、PBI 22 が import しやすい形状に留める。

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（必要に応じ最終ゲートで `make build`）
- [x] ドキュメント更新判断済み（ユーザー向け挙動変更の有無を確認し、README/CHANGELOG の要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [x] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
