# PBI: モノクロ二値化の低輝度紙面黒ベタ化と CCITT 幅 0 エンコード panic を修正する

優先度: 順位3 / RICE 10.8（Reach 6 × Impact 2 × Conf 0.9 / Effort 1）
依存: 08 完了後（`src/clean/enhance.rs` を共有）

## ユーザーストーリー

周辺減光が強いスキャンやグレー地色のページを `--clean-mode mono` / `--despeckle` で処理する利用者として、紙面の暗い隅や中間調を黒ベタにせず、文字だけをくっきり二値化してほしい。また内部エンコード境界で幅・高さ 0 の画像が渡ってもパニックせずエラーとして扱ってほしい。なぜなら現在の Sauvola 実装は平均輝度が 128 未満で平坦な領域を画素値に関係なく暗部扱いするため、暗い紙面が全面黒になり、CCITT エンコーダは幅 0 で `chunks(0)` panic を起こすから。

## ビジネス価値

- 周辺減光・暗い紙面色のスキャンでも `mono`（CCITT G4）・`despeckle` が紙面を白、文字を黒として出力でき、黒ベタページの印刷・閲覧不能を防ぐ。
- 壊れた画像寸法・異常入力に対する防御が追加され、プロセス panic の余地が減る。
- 測定方法: 紙面輝度 100〜240 の照明ムラ合成画像で、暗い隅の紙面画素が白（dark=false）、文字画素が黒（dark=true）になること、幅 0 の CCITT エンコードが `CleanEncode` エラーになること。

## BDD受け入れシナリオ

```gherkin
Scenario: 強い周辺減光で紙面が 128 未満まで落ちても mono 出力が黒ベタにならない
  Given 紙面輝度が周辺 100 から中央 240 まで滑らかに変化し、中央に濃い文字を配置した合成ページがある
  When  --clean-mode mono で清書する
  Then  紙面の暗い隅（輝度 115 付近）は白画素として二値化される
  And   文字の画素は黒として保持され、ページが黒ベタにならない

Scenario: 厚い文字画素の内部は黒のまま保護される
  Given 照明ムラのある紙面に太い文字帯を配置した合成ページがある
  When  --clean-mode mono で清書する
  Then  太い文字帯の内部は黒のまま欠損しない

Scenario: 幅 0 の CCITT G4 エンコード要求は panic せずエラーになる
  Given 内部の CCITT G4 エンコード関数に幅 0 または高さ 0 の寸法が渡される
  When  エンコードを実行する
  Then  panic せず PdfukeiError::CleanEncode が返る
```

## 受け入れ基準

- [x] `src/clean/enhance.rs` の `flat_dark_region` が画素自身の輝度（および局所平均との関係）を考慮し、平均が 128 未満でも明るい紙面画素を黒にしない。具体的には低輝度紙面（例: 115 前後）を白、濃い文字（例: 25）を黒に保つ境界テストを追加する
- [x] 既存の「太い文字帯の内部が黒のまま保持される」単体テストが引き続きパスする
- [x] `src/clean/encode.rs` の `encode_ccitt_g4` が `width == 0 || height == 0` を `PdfukeiError::CleanEncode` で拒否し、`dark.chunks(0)` panic を起こさない
- [x] 低輝度境界（照明ムラ 100〜240）と幅 0 エンコードの単体テストが追加されている（レビュー Suggestion #7・#9 を同時に解消）
- [x] `tests/clean_mono_despeckle.rs` の既存 CCITT 極性・デスペックル・上書きテストがすべてパスする
- [x] `CHANGELOG.md` に修正を記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/clean_mono_despeckle.rs` に低輝度周辺減光＋文字の合成 PDF を追加し、`--clean-mode mono` の出力を `hayro` 再描画して暗い隅が白（輝度 > 200）、文字が黒（輝度 < 100）であることを確認する。

### 統合テスト
- 既存の 2 ページ合成 PDF（文字＋地図）で `mono` / `auto` 混在出力が回帰しないことを確認する。
- 内部エンコード境界のテストは `src/clean/encode.rs` 単体テストで行う。

### 単体テスト
- `flat_dark_region` の境界: 平坦な紙面 115（dark=false）、文字 25（dark=true）、中間調 100 均一の扱いを固定する。照明グラデーション 100..240 で隅が黒ベタ化しないことも検証する。
- `encode_ccitt_g4(&[], 0, 0)` / `encode_ccitt_g4(&[true; 0], 0, 4)` 等で `CleanEncode` を返すこと。

## 実装アプローチ

- **Outside-In**: まず低輝度周辺減光の mono 描画テストと幅 0 エンコードテストを追加し、現状の黒ベタ化・panic（RED）を確認する。
- **Red-Green-Refactor**: `flat_dark_region` の条件を画素輝度ベースに修正して太い文字内部保護を維持し、`encode_ccitt_g4` の入口ガードを追加する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: 08 完了後（同じ `src/clean/enhance.rs` を編集するため直列）。
- 設計上の難点: 厚い文字内部（平均 25・画素 25）を黒のまま保護しつつ、暗い紙面（平均 115・画素 115）を白にする必要がある。絶対的な暗さの上限（例: 局所平均・画素とも 80 未満）や局所コントラストとの併用を検討し、閾値は単体テストで固定する。
- 非機能要件: 追加テストは小〜中サイズの合成画像で済ませ、CI 時間を増やさない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "flat_dark_region\|stddev < 12.0\|mean < 128.0\|chunks(width as usize)" src/clean/enhance.rs src/clean/encode.rs
```

確認済みの事実:
- `src/clean/enhance.rs:453-454`: `let flat_dark_region = stddev < 12.0 && mean < 128.0; dark[...] = lum < threshold || flat_dark_region;` のため、`mean < 128` の平坦領域は画素輝度にかかわらずすべて dark になる。
- `src/clean/enhance.rs:1035-1084`: 既存テストは明るい均一背景と 140..240 のグラデーションのみで、128 未満の暗い紙面境界を検証していない。
- `src/clean/encode.rs:106-130`: `encode_ccitt_g4` は寸法 0 の検証がなく、`dark.chunks(width as usize)` が幅 0 で panic する（上位 `apply_layer2_pages` は描画後 0 を弾くが、内部関数の公開境界として未防御）。

### 実装手順

1. `src/clean/enhance.rs` の単体テストに低輝度グラデーション（紙面 100..240）で暗い隅が dark=false、文字が dark=true になるテストを追加し、現状失敗を確認する。
2. `flat_dark_region` の条件を画素自身の暗さを要求する形に修正する（太い文字内部保護テストが通る閾値を選ぶ）。
3. `src/clean/encode.rs` の `encode_ccitt_g4` 入口に `width == 0 || height == 0` の `CleanEncode` エラーを追加し、単体テストを追加する。
4. `tests/clean_mono_despeckle.rs` の E2E に低輝度周辺減光シナリオを追加し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 暗い紙面を白にするためだけに `flat_dark_region` を単純削除すると、厚い黒文字の内部が白く抜ける既存テストが壊れる。画素輝度と局所平均/絶対上限の両面で条件を設計する。
- `--whiten` を併用すると Sauvola 前に紙面が白へ正規化されるため、この不具合は `--whiten` なしの `--clean-mode mono` で再現する。テストは whiten なしで書く。
- `encode_ccitt_g4` のガードは `apply_layer2_pages` の 0 サイズ検査を置き換えず、両方を防御として残す。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md`、必要なら mono の注意書き）
