# PBI: `--clean` の傾き検出（投影分散探索）を角度並列化して高速化する

> **ステータス**: `DONE`（ローカル検証済み・PR 未作成）
> **作成日**: 2026-12-31
> **依存**: なし

## ユーザーストーリー
`--clean`（`--deskew`）を使う利用者として、多ページスキャンの傾き検出にかかる時間を短縮したい、なぜなら `detect_skew_deg` は 49 個の候補角度それぞれについて全ダーク画素の投影ヒストグラムを 1 コアで計算しており、16 ページ処理の主ボトルネックになっているから

## ビジネス価値
- 同一環境（Apple M1 8 コア / 16 GiB / release）の交互 2 ラウンド実測で、16p `--clean` が `1.804s → 1.225s`（**-32.1%**, 1.47x）に短縮。
- 出力 PDF の SHA-256 は通常・薄い文字の 16p 合成 PDF および `--clean --whiten` / `--clean --enhance-text` で v0.10.7 と完全一致。
- 測定方法: 固定合成データセットに対する交互計測、`sample` プロファイル、`make ci`。

## BDD受け入れシナリオ

```gherkin
Scenario: 傾き検出の角度探索が並列化されても同じ角度を返す
  Given 傾きを持つグレースケールページ画像がある
  When detect_skew_deg を実行する
  Then 既存の傾き検出テストと同じ角度を返す
  And 同点時は旧実装と同じくステップ昇順の先勝ちを維持する

Scenario: --clean の出力が旧実装とビット完全一致する
  Given 固定の合成スキャン PDF（通常・薄い文字）がある
  When v0.10.7 と本変更で --clean / --clean --whiten / --clean --enhance-text を実行する
  Then 出力 PDF の SHA-256 がすべて完全一致する
  And make ci が全件パスする
```

## 受け入れ基準
- [x] `detect_skew_deg` の初期 2 軸評価を `rayon::join`、coarse 21 角度・fine 25 角度の探索を `into_par_iter()` + 角度順 collect + 逐次 `>` fold に変更し、同点優先順位を維持した
- [x] 既存の傾き検出単体テストがパスする
- [x] `--clean` / `--clean --whiten` / `--clean --enhance-text` の出力 PDF SHA-256 が v0.10.7 と完全一致する
- [x] 16p `--clean` が `1.804s → 1.225s`（-32.1%）に短縮される
- [x] `make ci` が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- v0.10.7 と最終バイナリで `--clean`、`--clean --whiten`、`--clean --enhance-text` を実行し出力 PDF SHA-256 を比較

### 統合テスト
- `tests/integration` の Layer 1 清書テスト（`layer1_clean_preserves_image_sha256_straightens_skew_clips_border_and_aligns_ocr_text` ほか）が退行なくパス

### 単体テスト
- `src/clean/deskew.rs` の既存 `detect_skew_deg` 傾き検出・回転テストが退行なくパス

## 実装アプローチ
- **Outside-In**: `sample` で `detect_skew_deg` が `--clean` のメインスレッド時間の約 40% を占め、`projection_variance` の角度ループが独立であることを確認
- **Red-Green-Refactor**: 既存の傾き検出テストと CLI 出力 SHA-256 を契約として固定し、角度ごとにローカル `hist` を割り当てて並列評価。結果は角度順に collect して旧実装と同じ `>` 比較で畳み込む

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: `rayon`（既存依存）のみ
- テスタビリティ: 既存の傾き検出テスト（水平・垂直・傾き角度）と出力 SHA-256 比較
- 非機能要件: `hist` は各角度で `num_bins`（数百要素）のみ。追加メモリはごく僅か。f64 のヒストグラム加算は整数値カウントの加算で順序に依存しない。16p `--clean` の RSS は 770.2 → 727.2 MiB（交互 2 ラウンド中央値、退行なし）
- 注: 角度ごとの `projection_variance` は `deg.to_radians().cos()/sin()` を各角度で 1 回だけ計算するため、並列化しても演算値は同一

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-31）
```bash
sample <pid> 3 -file clean.sample
```
確認結果（v0.10.7, 16p `--clean`）: `detect_skew_deg` 320 サンプル（メインスレッドの約 40%）、`adaptive_dark_threshold` 48、`detect_content_box` 40、`rgba_premul_to_grayscale_on_white` 19。

### 実装手順
1. `projection_variance` の角度ごとにローカル `hist` を確保し、coarse / fine の角度リストを `into_par_iter().map(...).collect()` で評価する
2. 収集結果を旧実装と同じ順序で `if score > best_score` により畳み込み、同点時の先勝ちを維持する
3. `RUSTC_WRAPPER="" make ci` と `--clean` 系の出力 SHA-256 比較を実行する

### 落とし穴
- 並列 `collect` の結果順を崩したり、`>=` に変えたりすると同点時の角度選択が変わるため、順序付き collect + `>` fold を守ること
- `hist` を共有可変バッファにしないこと（角度ごとに独立させる）

## Definition of Done
- [x] 全BDDシナリオがテスト・実測で検証済み
- [x] `make ci` が全件パスする
- [x] CHANGELOG.md 更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（PR 未作成）
