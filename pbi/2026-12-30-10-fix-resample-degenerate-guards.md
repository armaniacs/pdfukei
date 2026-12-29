# PBI: `resample::UprightRotation` の縮退入力ガード（0 次元・非有限 skew）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の保守担当として、共有カーネル `UprightRotation` が 0 次元画像や NaN/inf の skew でもパニック・NaN 画素・意図しない黒画素を生まないでほしい、なぜなら `coords` は `width - 1` / `height - 1` を unchecked で計算し（`width == 0` で debug panic / release で `usize::MAX` へラップ）、`skew_deg` が NaN/inf のとき境界比較がすべて false のまま `Some((0, 0, NaN, NaN))` を返して gray は NaN 画素、RGB は `clamp_u8(NaN) = 0` の黒になるから（旧インラインから継承したが共有化で露出面が広がった）。

## 優先度
- 台帳: PBI 10（RICE 0.5: R1 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 10）
- 依存関係: なし
- 分類: fix（防御的ガード追加。正常入力の bitwise 出力は不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `src/clean/resample.rs:48-82`:
  - `new()` は `width` / `height` をそのまま保持し、0 でも拒否しない（doc は「Callers keep guarding `width == 0 || height == 0` before construction」とだけ書く）
  - `coords()` の境界計算 `sx >= (self.width - 1) as f64` / `sy >= (self.height - 1) as f64` は `width == 0` / `height == 0` でアンダーフロー（debug panic、release で `usize::MAX`）
  - `skew_deg` が NaN/inf のとき `sx` / `sy` が NaN になり、`sx < 0.0 || sy < 0.0 || ...` がすべて false のまま `sx.floor() as usize` = 0 で `Some((0, 0, NaN, NaN))` を返す → gray は NaN、RGB は `clamp_u8(NaN) = 0` で黒画素
- 呼び出し元: `src/clean/deskew.rs:124`・`src/clean/enhance/post_dewarp.rs:186` は width/height 0 を事前 guard しているが、共有カーネル単体の契約は doc と乖離
- 既存 bitwise parity pin 7 件（`src/clean/resample.rs` 内）が正常入力の等価を固定している

## ビジネス価値
- 縮退入力でも panic・NaN 画素・黒画素にならず、fill (255) または明示エラーへ収束する（測定方法: 0 次元・NaN/inf skew の単体テスト）
- 共有カーネルの単体契約が doc と一致し、正常入力の bitwise 出力は既存 pin のまま不変

## BDD受け入れシナリオ

```gherkin
Scenario: ゼロ寸法の画像で UprightRotation がパニックもラップも起こさない
  Given width または height が 0 である
  When UprightRotation::new と coords を呼ぶ
  Then パニックせず None（呼び出し側の fill 処理）となるか、生成時点で明示的に拒否される

Scenario: 非有限 skew では NaN 画素・黒画素を作らない
  Given skew_deg が NaN または inf である
  When coords を呼ぶ
  Then 非有限座標は None 扱いとなり、呼び出し側は fill 値（255）で埋める

Scenario: 正常入力の回転結果は bitwise で不変
  Given 有限の寸法と skew_deg がある
  When 既存の parity テストを実行する
  Then 全ピクセルの結果が従来とビット単位で一致する
```

## 受け入れ基準
- [x] `new` で `debug_assert!(width > 0 && height > 0)`（＋doc 契約明記）または 0 寸法を明示的に扱う設計へ → `UprightRotation::new` に `debug_assert!(width > 0 && height > 0, "zero-sized UprightRotation")` と doc を追記
- [x] `coords` の境界計算を `saturating_sub(1)` にし、`!sx.is_finite() || !sy.is_finite()` を `None` 扱いにする → `max_x = width.saturating_sub(1)` / `max_y = height.saturating_sub(1)` と `!sx.is_finite() || !sy.is_finite() => None` を追加（0 次元でも underflow panic/ラップせず全 None、NaN/inf skew は fill 255 経路へ）
- [x] 単体テスト追加（width 0 / height 0・skew NaN / inf・`Some` を返さないこと・fill 255 で終わること） → `degenerate_dimensions_and_non_finite_skew_map_to_none`（`src/clean/resample.rs`）: 0 次元 3 組合せ・skew NaN/+inf/-inf・1px 寸法の全 None 挙動を assert
- [x] 既存の bitwise parity pin・正常入力テストは無変更で green（byte-identical） → 既存 bitwise parity テストは無変更で通過
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → 既存テスト削減・緩和なし、テスト +1。`RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0）・`make e2e-app`: GUI E2E passed（EXIT=0）

## テスト戦略
- 単体（`src/clean/resample.rs`）: 縮退入力テーブルテスト（width/height 0、skew NaN/inf、寸法 1 の境界）
- 回帰: 既存 parity pin 7 件・deskew / post_dewarp の既存テストを無変更で通過
- 負の検証: `saturating_sub` / 有限性チェックを外す → 追加テストが FAIL（release は `cargo test --release` 側でラップ相当を検証）→ 復元後 PASS（コミットには含めない）
- e2e: `make e2e-app`（最終ゲート）

## 見積もり
- 1 SP（根拠: 共有カーネルの 2 関数に防御ガードとテストを追加。正常系変更なし）

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '45,90p' src/clean/resample.rs
grep -n "UprightRotation::new\|\.coords(" src/clean/deskew.rs src/clean/enhance/post_dewarp.rs
```
既実装確認済み（2026-12-30 実測）: `width - 1` / `height - 1` と NaN skew 未チェックが `src/clean/resample.rs:68-82` に現存（未対処）。

### 実装手順
1. Outside-In: 0 次元・NaN/inf skew のテストを先に書き、現行実装で RED（debug の panic や `Some((0,0,NaN,NaN))`）を確認する
2. `coords` の境界計算を `saturating_sub(1)`、非有限 `sx`/`sy` を `None` 扱いにする
3. `new` の契約（debug_assert または doc）を更新する
4. 既存 parity pin が無変更で green を確認する
5. `cargo test -p pdfukei --lib clean::resample` → `make ci`

### 落とし穴
- f32 版サンプラ（`raster.rs`・`protect.rs`）は対象外（モジュール doc のとおり触らない）
- `coords` の変更は bitwise parity に影響してはならない。有限な `sx`/`sy` では挙動が同一であることを既存 pin で確認する
- NaN の `clamp_u8` は 0 になるため、NaN を `None` へ寄せれば呼び出し側の fill 255 経路に一致する
- テストは debug ビルドだけでなく、release 相当のラップ挙動にも注意（`saturating_sub` で両方安全）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（0 次元でパニック・ラップなし）= `degenerate_dimensions_and_non_finite_skew_map_to_none` の 0 次元 3 組合せ（全 None）、シナリオ 2（非有限 skew で NaN 画素・黒画素を作らない）= 同テストの skew NaN/+inf/-inf（全 None・fill 255 経路）、シナリオ 3（正常入力の bitwise 不変）= 既存 bitwise parity テスト無変更通過
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存 bitwise parity テストは無変更・削減なし、テスト +1。ラウンド最終 `make ci` は PR #193 レビュー時 1,001 → 1,011/1,011 passed（+10・EXIT=0）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）・`make e2e-app`: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録） → `UprightRotation::new` の doc を追記済み。変更は縮退入力への防御的ガードのみで正常入力の bitwise 出力不変。README/CHANGELOG への記載要否は PR レビューで確認
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット `29f567b`）
- `src/clean/resample.rs` の `UprightRotation::new` に `debug_assert!(width > 0 && height > 0, "zero-sized UprightRotation")` と doc 追記
- `coords` は `max_x = width.saturating_sub(1)` / `max_y = height.saturating_sub(1)` と `!sx.is_finite() || !sy.is_finite() => None` を追加（0 次元でも underflow panic/ラップせず全 None、NaN/inf skew は fill 255 経路へ）

### テスト
- `degenerate_dimensions_and_non_finite_skew_map_to_none`（新規・`src/clean/resample.rs`）: 0 次元 3 組合せ・skew NaN/+inf/-inf・1px 寸法の全 None 挙動を assert。既存 bitwise parity テストは無変更で通過

### 負の検証
- `coords` の境界計算を旧 `(self.width - 1) as f64` unchecked 形式へ一時的に戻す → 新テストが width=0 で panic して FAIL（`src/clean/resample.rs:83`）→ 復元後 PASS

### 検証
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）
- `make e2e-app`: GUI E2E passed（EXIT=0）
