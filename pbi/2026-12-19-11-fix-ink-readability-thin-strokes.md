# PBI: 文字暗化の細画・ルビ掠れ（カスレ）修正（照明正規化統合・広域ソフト減衰ガンマ・暗側3×3 USM・彩度ゲート・JPEG Q=92）

## ユーザーストーリー
スキャン PDF の薄い文字やルビを読みやすくしたい利用者として、背景白地化（`--whiten`）と文字濃化（`--darken-ink`）を併用したときでも、明朝体の細い横画や小さなルビが白飛び・掠れずに太字と同様に均一にくっきり表示され、かつ小さなカラー凡例・色マーク・写真・網掛け図版の色と階調が保たれる出力がほしい、なぜなら現行設定では太字だけ黒くなる一方で細画とルビが薄く途切れてしまい、かえって読みにくくなる場合があるから

## 優先度
- 順位: 清書品質改善 最優先
- RICE スコア: 8.5（Reach=10 / Impact=2 / Confidence=0.95 / Effort=2.25）
- 根拠: 150 DPI の日本語スキャン問題用紙（明朝体細画・ルビ・昆虫写真・薄灰色図版・カラー円/棒グラフと小凡例を含む典型サンプル）を用いたリポジトリ外スパイク実測で、現行パイプラインのカスレ主因を定量・目視確認済み。改善候補 `C3s_3x3_a09_w` が消失率 `0.0%`・細画平均 `197.2 -> 138.8`・処理時間短縮（`82ms -> 75ms`/片面）を同時に達成した。

## ビジネス価値
- `--whiten` と `--darken-ink` 併用時の細画・ルビの白飛び消失を **`11.1% -> 0.0%`** に解消し、細画輝度帯（元 `155..230`、平均 `197.2`）を元より薄くする逆転現象（現行 `212.5`）を **`138.8`** の読みやすい濃度へ改善する
- 照明マップ推定を 2 回から 1 回へ統合し、3×3 分離ボックス平均を追加しても片面あたりの処理時間を現行以下（約 `-9%`）に保つ
- 小さなカラー凡例・色マークを暗化で茶色／紺色へ潰さず、JPEG モスキートノイズも抑える
- 測定方法: Rust 単体テスト（単調性・端点固定・ボックス平均一致・グレースケール等値性・暗紙フォールバック）、統合テスト（細画消失 `0%`・小凡例色相/明度保持・裏写り非強調・写真/薄灰色図版/黄色の保護）、`RUSTC_WRAPPER="" make ci` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 背景白地化と文字濃化の併用で細画とルビが消失せず均一に濃くなる
  Given 紙地・太字・薄い明朝体相当の細画およびルビ（輝度 155..230 帯）を含むスキャン PDF がある
  When  背景白地化（強度 0.5）と文字濃化（強度 0.8）を有効にして処理する
  Then  細画帯の画素が白飛び（輝度 >= 245）へ消失する割合が 0% であり、細画帯の平均輝度が元画像より明確に暗くなる
  And   太字も濃くなり、紙地余白（p5）は輝度 252 以上のクリーンな白に保たれる

Scenario: 暗側専用 3×3 谷強調が細線を際立たせつつハローや薄い裏写り悪化を起こさない
  Given 白紙および暖色オフホワイト紙（[240,237,232]）上に細い 1px 文字線と薄い裏写り（[228,228,228]）がある
  When  背景白地化（強度 0.5）と文字濃化（強度 0.8）を有効にして処理する
  Then  文字線の周囲に元の紙地より明るい白フチ（ハロー）が発生せず、平坦な紙地ノイズも増幅されない
  And   暖色紙上の薄い裏写りは白紙側へ軽減され、純白紙上の薄い裏写りも大きく暗化されない

Scenario: 図版保護マスクに載らない小さなカラー凡例・色マークが暗化で潰れない
  Given 面積が小さく図版保護対象外になる 14×14 px 程度のカラー凡例（青・橙・緑）または 6×6 px の赤マークと、薄い無彩色テキストが混在するページがある
  When  背景白地化と文字濃化（強度 0.8〜1.0）を有効にして処理する
  Then  無彩色テキストは十分に濃くなる一方、小さなカラー凡例と赤マークは色相ズレ 5° 以内で元の明るさ・彩度に近い状態に保たれる

Scenario: 写真・薄灰色網掛け図版・高輝度黄色が保護され隣接テキストのみ濃くなる
  Given カラー/モノクロ写真、薄い灰色（202 / 238）の図版、高輝度黄色グラフ、および薄い本文テキストが混在するページがある
  When  背景白地化・文字濃化・写真/図版保護（既定 ON）を有効にして処理する
  Then  写真・薄灰色図版・高輝度黄色の階調と彩度が保たれ、隣接する保護外の本文テキストは濃くなる

Scenario: 既濃ページ・強度0・全面写真・白地化単独では既存の安全動作を維持する
  Given 既に十分濃い文字（黒点 <= 32）のページ、強度 0.0、全面写真、または背景白地化単独（文字濃化 OFF）のいずれかの条件である
  When  Layer 2 清書処理を実行する
  Then  文字濃化は強度 0.0 や既濃ページ・全面写真で no-op になり、背景白地化が有効な場合は白地化が引き続き適用される
  And   文字濃化 OFF の背景白地化単独パスは既存の soft_tone_curve による挙動を維持する
```

## 受け入れ基準
- [x] **既存互換性（`--whiten` 単独）**: `clean.whiten == true && clean.darken_ink == false` のときは既存の `whiten_rgb_in_place[_with_protection]`（`soft_tone_curve`）をそのまま維持する
- [x] **統合単一パス（`clean.darken_ink == true`）**:
  - `estimate_illumination_map(rgb, width, height)` を 1 回だけ実行する（`--whiten --darken-ink` 併用時の二重推定を排除）
  - クリップ前の `y_norm = (luma * 255.0 / bg).min(255.0)`（`bg = sample_bilinear(...).max(32.0)`）を `Vec<f32>` に保持する
  - 黒点推定を `y_norm` 上で実施する（保護ありは `S2_20` / `estimate_protected_ink_black_point`、保護なしは `estimate_ink_black_point`）。`bp` が `None` または `amount = ink_strength.clamp(0.0, 1.0) * ink_correction_trust(bp) <= 0.0` のとき `ink_applied = false` を返し、`clean.whiten == true` なら既存の `whiten_rgb_impl` へフォールバックする
- [x] **暗側専用 3×3 USM（`ink_applied == true`）**:
  - `y_norm` に対する `O(W * H)` 分離 3×3（`INK_USM_RADIUS = 1`）ボックス平均 `local_mean` を計算する（行 prefix sum + 縦スライディングウィンドウ）
  - 定数 `INK_USM_ALPHA = 0.9`、`INK_USM_NOISE_FLOOR = 10.0` を用いて `valley = (local_mean - y_norm - INK_USM_NOISE_FLOOR).max(0.0)` を算出する
  - 後述の彩度ゲート `chroma_ink_weight` を掛けて `y_pre = (y_norm - INK_USM_ALPHA * amount * chroma_ink_weight * valley).max(0.0)` を計算する（非負のみ減算するため白フチ・ハローが発生しない）
- [x] **広域パワーガンマ＋ソフト減衰テール（`ink_tone_curve`）**:
  - 定数 `INK_PAPER_FLOOR = 236.0`、`INK_SOFT_TAIL_START = 210.0`、`INK_GAMMA_MAX = 5.0`
  - `amount <= 0.0 || bp <= 0.0 || bp >= INK_PAPER_FLOOR` なら `gamma = 1.0`、それ以外は `target_black = (bp * (1.0 - amount)).max(1.0)`、`gamma = ((target_black / INK_PAPER_FLOOR).ln() / (bp / INK_PAPER_FLOOR).ln()).clamp(1.0, INK_GAMMA_MAX)`
  - `y < INK_PAPER_FLOOR` のとき `yg = INK_PAPER_FLOOR * (y / INK_PAPER_FLOOR).powf(gamma)`、`t = ((y - INK_SOFT_TAIL_START) / (INK_PAPER_FLOOR - INK_SOFT_TAIL_START)).clamp(0.0, 1.0)`、`w = 1.0 - t * t * (3.0 - 2.0 * t)`、`y_ink = y + (yg - y) * w`。`y >= INK_PAPER_FLOOR` は `y_ink = y`
  - `0 -> 0`、`255 -> 255`、強度 `0` / `bp <= 32` で恒等、`0..=255` 全域で単調非減少である
- [x] **小彩度マーク／凡例向け彩度減衰ゲート**:
  - `chroma = r.max(g).max(b) - r.min(g).min(b)`
  - `chroma_ink_weight = ((56.0 - chroma) / 36.0).clamp(0.15, 1.0)`（無彩色文字 `chroma <= 20` は `1.0`、高彩度の小凡例・赤マーク `chroma >= 56` は `0.15`）
  - `y_pre <= INK_PAPER_FLOOR` のとき `y_out = y_norm + (y_ink - y_norm) * chroma_ink_weight`（`y_ink` は `y_pre` に対して算出）
- [x] **紙地テール限定白地化（`do_whiten = clean.whiten && paper_candidate_fraction(rgb, w, h) >= MIN_PAPER_CANDIDATE_FRACTION`）**:
  - `y_pre > INK_PAPER_FLOOR` かつ `do_whiten` のとき、`white_point = 252.0 - 10.0 * whiten_strength.clamp(0.0, 1.0)`、`t_w = ((y_pre - INK_PAPER_FLOOR) / (white_point - INK_PAPER_FLOOR).max(1e-6)).clamp(0.0, 1.0)`、`s_w = t_w * t_w * (3.0 - 2.0 * t_w)`、`y_out = INK_PAPER_FLOOR + s_w * (255.0 - INK_PAPER_FLOOR)`
  - 高輝度有彩色保護ゲート（`gate = ((40.0 - chroma) / 24.0).clamp(0.0, 1.0)`、`t = ((y_out - 238.0) / 17.0).clamp(0.0, 1.0) * gate`）を適用し、暖色紙地は純白 `[255, 255, 255]` に寄せつつ高輝度黄色を保持する
  - `do_whiten == false` かつ `y_pre > INK_PAPER_FLOOR` のときは `y_out = y_pre`
- [x] **色相保持スケーリングと `W1` 図版保護**:
  - `luma < 1e-6` のときは `(y_out, y_out, y_out)`、それ以外は `scale = y_out / luma`（`y_out` が既に `255 / bg` 正規化空間にあるため `(255.0 / bg) * (y_out / y_norm)` と同値）で `(r * scale, g * scale, b * scale)` を算出し、無彩色入力（`r == g && g == b`）は RGB 厳密一致を保つ
  - 保護マップがある場合は `orig * p + target * (1.0 - p)` で合成する
- [x] **JPEG 品質引き上げ**:
  - `src/clean/encode.rs` の `const JPEG_QUALITY: u8` を `85` から `92` に引き上げ、細画・ルビ周辺のモスキートノイズを低減する（出力サイズはテキスト主体の領域で約 `+26〜27%` 増）
- [x] **UI / CLI インターフェース不変**:
  - CLI オプション・GUI 項目・JSON スキーマは追加／変更しない（`README.md` / `docs/` 変更不要）
  - ユーザー向け品質改善として `CHANGELOG.md` を更新する
- [x] **品質ゲート**:
  - `RUSTC_WRAPPER="" make ci` がすべて緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_cli.rs` および `make ci` 内の全 E2E 検証がそのまま緑であること（CLI/GUI の公開契約は不変）

### 統合テスト
- `tests/integration/clean_ink.rs`:
  - `whiten(0.5) + darken_ink(0.8)` 下で細い 1px／アンチエイリアス文字＋ルビ相当の合成ページを処理し、細画帯（`155..230`）の白飛び消失率（`>= 245`）が `0%`、平均輝度が元（約 `195`）から大幅に低下（例: `< 155`）、太字も濃化、紙地 `>= 252` であることを検証
  - 図版保護サイズ未満の `14×14 px` パステル青・橙・緑凡例四角と薄い灰色テキストの混在ページを `whiten(0.5) + darken_ink(0.8)` で処理し、凡例の色相ズレ `<= 5°` および明度／彩度保持（茶・紺への沈み防止）と灰色テキスト暗化を検証
  - 純白紙上および暖色紙上の薄い裏写り（`[228, 228, 228]`）が過剰に暗化されないことを検証
  - 既存の `ink_darken_preserves_sparse_colored_map_across_whole_page`（`6×6` 赤マーク・`ink_strength=1.0, whiten_strength=0.75`）が通ること
- `tests/integration/clean_figure_protection.rs`:
  - 写真・薄灰色図版（`202` / `238`）・高輝度黄色の保護テストが新パイプライン下でも引き続き緑であること
- `tests/integration/clean_layer2.rs`:
  - `whiten` 単独テスト群（`whiten_flattens_vignette_preserves_red_and_midtone_and_cleans_old_objects` 等）が回帰なく緑であること

### 単体テスト
- `src/clean/enhance.rs`:
  - `ink_tone_curve`: 端点固定（`0`, `255`）・強度 `0` / `bp <= 32` 恒等・全入力 `0..=255` 単調非減少・`bp = 120, strength = 0.8` 時の `155..230` 帯が旧膝型（`INK_KNEE_WIDTH = 48`）より明確に暗くなること・`210..236` のソフト減衰
  - `box_mean_separable_f32`: 擬似乱数バッファおよび `1×1`・細長境界でナイーブ 3×3 ボックス平均と一致すること
  - 統合単一パス: グレースケール入力の `r == g == b` 厳密一致、`bp <= 32` かつ `whiten == true` のときの白地化フォールバック、全面写真スキップ時の挙動

## 実装アプローチ
- **Outside-In**: まず `tests/integration/clean_ink.rs` に細画・ルビ・小凡例・裏写りの失敗テストを追加し、続いて `src/clean/enhance.rs` の単体テスト（`ink_tone_curve` / `box_mean_separable_f32` / 統合パス）を失敗させてから、`src/clean/enhance.rs` と `src/clean/encode.rs` を最小差分で実装する
- **Red-Green-Refactor**: 既存の `estimate_illumination_map`・`estimate_protected_ink_black_point`・`estimate_ink_black_point`・`ink_correction_trust`・`paper_candidate_fraction` を再利用し、`whiten_rgb_impl` の高輝度有彩色保護ゲートも共有できるなら小さなヘルパーに切り出して重複を抑える

## 見積もり
3〜5 SP（要チームでの見積もり）

- 理由: 単一の顧客価値（文字濃化時のカスレ解消と色凡例保護）に閉じた縦スライスであり、CLI/GUI 変更も不要なため分割不要。

## 技術的考慮事項
- **依存関係**: なし（既存の PBI-04 / PBI-08 / PBI-09 の Layer 2 実装の上に構築）。
- **スパイク検証結果（汎用記述）**:
  - 150 DPI 日本語スキャン問題用紙（細画輝度帯 `155..230`, `n=10847`, Before 平均 `197.2`, 太字平均 `109.8`）での実測比較:
    - 現行 (`whiten(0.5) -> darken_ink(0.8)`): 細画平均 **`212.5`（+15.3 薄化）**・消失率 **`11.1%`**・太字 `48.9`・`82 ms`
    - 現行（白地化なし）: 細画平均 `195.2`・消失率 `0.0%`・太字 `36.8`・`39 ms`（白地化先行と狭膝の両方が主因であることを実証）
    - `C1_gamma`（白地化先行＋広域ガンマ）: 細画平均 `176.1`・消失率 `11.1%`・`83 ms`
    - `C2_uni_w`（単一正規化＋紙地テール白化＋広域ガンマ）: 細画平均 `142.3`・消失率 `0.0%`・太字 `25.6`・`63 ms`・白紙薄裏写り `215.0`
    - **`C3s_3x3_a09_w`（採用案：`C2`＋ソフト減衰 `[210..236]`＋暗側 3×3 USM `α=0.9`）**: 細画平均 **`138.8`**・消失率 **`0.0%`**・太字 **`11.3`**・紙地 p5 **`255`**・`75 ms`・白紙薄裏写り **`225.0`**・暖色紙薄裏写り **`253.0`**・赤テキスト色相ズレ `0.00°`
    - `C3_5x5_a09_w`: 細画平均 `130.1`・太字 `6.3`・白紙薄裏写り `206.0`（画数の多い文字がわずかに重いため `3×3` を採用）
  - JPEG 品質（テキスト主体クロップ、`cjpeg`/`djpeg` 比較）: グレースケール Q=85 `44,385 B` vs Q=92 `56,352 B`（`+27.0%`）、RGB Q=85 `45,740 B` vs Q=92 `57,691 B`（`+26.1%`）。3 倍拡大で Q=85 の軽微なモスキートノイズが Q=92 ではほぼ消失。
  - 小さな凡例四角（約 14px 角）は `SignalFigureProtectionEstimator` の `MIN_COMPONENT_TILES` 未満のため保護対象外となり、ガンマで暗く沈んだ（橙→茶寄り）ため、彩度減衰ゲート `chroma_ink_weight` を本 PBI に組み込む。
- **非機能要件**:
  - `I1`（既定の無劣化クロップ分割は不変）
  - `I3`（純 Rust・外部 PDF/画像処理ライブラリ禁止）
  - `I5`（CLI/GUI コア共有。`src/clean/` 修正のみで両方に反映）
  - 計算量は `O(W * H)`・追加メモリは `y_norm` と `local_mean` の `f32` バッファ（片面 1240×1754 で各 ~8.7 MB）のみ

## 実装者向け注記

### 現状コードの確認
（着手前に実行して最新行を確認すること）
```bash
grep -rn "INK_KNEE_WIDTH\|soft_tone_curve\|ink_tone_curve\|whiten_rgb_impl\|darken_ink_rgb_impl\|JPEG_QUALITY" src/ tests/
```
確認済み箇所（既実装なし・既存アルゴリズムの改善が必要）:
- `src/clean/enhance.rs`:
  - `apply_layer2_pages`（L394–431）: `clean.whiten` と `clean.darken_ink` が別パスで順に実行され、照明マップを二重に推定している
  - `soft_tone_curve`（L850–855）: `white_point = 250.0 - 30.0 * strength`（強度 0.5 で `235.0`）が細画の上側アンチエイリアスを先に白飛びさせる
  - `ink_tone_curve`（L912–929）: `INK_KNEE_WIDTH = 48.0` の折れ線のため `y >= bp + 48`（約 `167`）に一切効かない
  - `whiten_rgb_impl`（L974–1031）および `darken_ink_rgb_impl`（L1056–1152）
  - 既存単体テスト: `soft_tone_curve_boundaries_at_strength_extremes`（L1806）、`darken_ink_preserves_hue_and_stays_gray_for_gray_input`（L2264）、`whiten_with_protection_preserves_high_luma_yellow_and_endpoints`（L2327）
- `src/clean/encode.rs`:
  - `const JPEG_QUALITY: u8 = 85;`（L12）
- 関連統合テスト:
  - `tests/integration/clean_ink.rs`（`ink_darken_preserves_sparse_colored_map_across_whole_page` L284 ほか）
  - `tests/integration/clean_layer2.rs`（`whiten_flattens_vignette_preserves_red_and_midtone_and_cleans_old_objects` L257 ほか）
  - `tests/integration/clean_figure_protection.rs`

### 実装手順
1. `tests/integration/clean_ink.rs` に、細画・ルビ消失 `0%` と暗化・小凡例（青/橙/緑）の色相/明度保持・白紙/暖色紙上の薄い裏写り（`[228, 228, 228]`）の失敗テストを追加する
2. `src/clean/enhance.rs` に `ink_tone_curve`（広域ガンマ＋ソフト減衰テール）、`box_mean_separable_f32`（3×3 分離ボックス平均）、および統合単一パス（`whiten` + `darken_ink`、彩度減衰ゲート、既濃フォールバック、グレースケール厳密一致）の失敗単体テストを追加する
3. `src/clean/enhance.rs` を実装して単体・統合テストをグリーンにし、`apply_layer2_pages` から `darken_ink == true` のとき統合パスを呼ぶ（`whiten` 単独時は既存パス維持）
4. `src/clean/encode.rs` の `JPEG_QUALITY` を `92` に変更し、既存の全テスト（バイトサイズ上限アサーションの有無を含む）が通ることを確認する
5. 必要に応じて重複（高輝度有彩色保護ゲート等）を整理し、`CHANGELOG.md` にユーザー向け変更点を追記する
6. `RUSTC_WRAPPER="" make ci` を実行し全緑を確認する

### 落とし穴
- **サンドボックスと `sccache`**: 環境によっては `cargo` / `make` に `RUSTC_WRAPPER=""` を前置しないと失敗する。
- **`--whiten` 単独の回帰**: `soft_tone_curve_boundaries_at_strength_extremes` や `whiten_flattens_vignette_*` を壊さないよう、`clean.whiten && !clean.darken_ink` は既存 `whiten_rgb_impl` のまま残すこと。
- **`ink_applied == false && clean.whiten == true` のフォールバック**: 既濃ページ（`bp <= 32`）や全面写真で文字濃化が no-op になった場合でも、`--whiten` が有効なら白地化をスキップせず `whiten_rgb_impl` へフォールバックすること（既存テストおよびユーザー期待値維持）。
- **`luma == 0` ゼロ除算とグレースケール厳密一致**: `y_out / luma` の前に `luma < 1e-6` をガードすること。また `darken_ink_preserves_hue_and_stays_gray_for_gray_input` は `px[0] == px[1] && px[1] == px[2]` を厳密検証しているため、浮動小数点丸め誤差で 1 ずれないよう無彩色入力は `let v = clamp_u8(y_out)` を 3 チャンネルへ代入するなどの配慮を入れること。
- **JPEG 品質変更の影響**: `JPEG_QUALITY = 92` 変更後にファイルサイズ上限を前提とするテストが失敗しないか確認すること。
- **著作権・プライバシー**: 外部の過去問 PDF・抽出画像・問題文は絶対にリポジトリへコミットしないこと。

## Definition of Done
- [x] 全 BDD シナリオが Rust 単体／統合テストとして実装されパスする
- [x] `RUSTC_WRAPPER="" make ci` が全緑で通る
- [x] `CHANGELOG.md` 更新済み（CLI/GUI 公開契約は不変）
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後、重複ヘルパー整理含む）
