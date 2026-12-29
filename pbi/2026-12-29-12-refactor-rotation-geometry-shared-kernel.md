# PBI: 逆マッピング回転ジオメトリ＋双線形補間カーネルの共有カーネル抽出

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
傾き補正の回転規約（符号・中心・境界条件・fill 値）を変更する保守担当として、幾何カーネルを 1 箇所だけ編集して解析 gray と出力 RGB の両方へ同時に反映したい、なぜなら 現在は同一ページの同一 `skew_deg` に 2 実装を両方呼ぶ設計で、回転規約の同期が「2 モジュールのコードを人が同期する」ことに暗黙依存しており、1 ulp の乖離でも解析と出力がズレるから

## 優先度
- 台帳: PBI 12（RICE 1.0: R2 I1 C1.0 E2 / 出所: DRY レビュー テーマ1）
- 依存関係: **PBI 06 完了後**（`enhance/raster.rs` を共有するため直列。チェーン C「06 → 12」・06 が `luma_rgb` を detector へ移動済みの土台で作業する）。バッチ B4
- 分類: refactor（byte-identical）

## 背景（レビュー確定事項・2026-12-29 実測）

傾き補正の「逆マッピング回転 + 双線形補間」が 2 モジュールにほぼ同一コードで存在する。型（f64 gray vs u8 RGB×3）は違うが、幾何本体はトークンレベルまで一致し、補間本体は式が完全一致している。

- 幾何本体（`to_radians`・cos/sin・中心オフセット・`sx/sy` 逆写像・境界判定 `sx >= (width - 1)`・floor/小数部抽出）が `src/clean/deskew.rs:126-146` と `src/clean/enhance/post_dewarp.rs:188-205` でトークンレベルまで一致
- 補間本体（`top = p00 + fx*(p10-p00); bot = p01 + fx*(p11-p01); top + fy*(bot-top)`）が 3 箇所で反復 — `src/clean/deskew.rs:148-154`、`src/clean/enhance/post_dewarp.rs:212-218`、`src/clean/enhance/post_dewarp.rs:289-295`（`resize_rgb_bilinear`）
- 決定的な根拠: `src/clean/enhance/post_dewarp.rs:32-33` で**同一ページの同一 `skew_deg` に対して 2 実装を両方呼んでいる**（RGB は `rotate_rgb_upright`・解析 gray は `rotate_gray_upright`）。解析 gray から求めたクロップ領域を出力 RGB へ適用する設計上、回転規約（符号・中心・境界条件・fill 値）が 1 ulp でも乖離すると解析と出力がズレる不変条件が「2 モジュールのコードを人が同期する」ことに暗黙依存している
- PDF 側の行列表現（`src/clean/compose.rs:73-90` の `m_deskew`）には中心保存の同期テスト（`src/clean/compose.rs:792`）があるが、ピクセル側の 2 実装には共有定義がない

## ビジネス価値
- 回転規約の変更・バグ修正が幾何カーネル 1 箇所の編集で解析 gray と出力 RGB の両方へ確実に反映され、「人が 2 モジュールを同期する」暗黙依存が解消される（測定方法: 幾何カーネルの単体テスト 1 箇所で両経路の同一性を検証 / 既存 deskew・post_dewarp の出力 pin テストが無変更でパス）

## BDD受け入れシナリオ

```gherkin
Scenario: 幾何カーネル抽出後も回転結果は byte-identical である
  Given skew_deg の異なる複数の画像が rotate_gray_upright と rotate_rgb_upright に与えられる
  When 幾何本体と補間式を共有カーネルへ移動する
  Then 両関数の出力バッファは移動前と 1 バイトも変わらない
  And 同一ページ・同一 skew_deg での解析 gray と出力 RGB の回転規約はカーネル 1 箇所で定義される

Scenario: 補間式 bilerp4 が 3 箇所の反復を 1 箇所化する
  Given deskew・rotate_rgb_upright・resize_rgb_bilinear の 3 箇所が同一の補間式を使っている
  When 補間式を bilerp4(p00, p10, p01, p11, fx, fy) として抽出する
  Then 3 箇所の呼び出し元は式を完全一致のまま helper へ差し替える
  And 出力は移動前と同一である

Scenario: f32 マップ用 2 サンプラは適用範囲外として変更されない
  Given enhance/raster.rs の sample_bilinear と protect.rs の sample_bilinear が存在する
  When 本 PBI の共有カーネル抽出を実施する
  Then 2 サンプラのコード・出力は一切変更されない
  And その理由（ulp の異なる式・写像の本質的差異）が実装記録に明記される
```

## 受け入れ基準
- [ ] `(ix, iy, fx, fy)` を返す逆写像 helper（例: `fn upright_rotation_coords(width, height, skew_deg, dx_i, dy_i) -> Option<(usize, usize, f64, f64)>`）に `deskew.rs:126-146` と `post_dewarp.rs:188-205` の共通式が移動される
- [ ] 補間式が `bilerp4(p00, p10, p01, p11, fx, fy) -> f64` として 1 箇所化され、`deskew.rs:148-154`・`post_dewarp.rs:212-218`・`post_dewarp.rs:289-295` の 3 箇所がそのまま差し替えられる
- [ ] `rotate_gray_upright` / `rotate_rgb_upright` のシグネチャは変更されず、各サンプリング（f64 直 / u8→f64→`clamp_u8`）は呼び出し側に保持される
- [ ] カーネルの居場所（`crate::clean::enhance::raster` — `clamp_u8`・`luma_rgb`・`sample_bilinear` の既存ラスタ共通 helper の家で `src/detector/image.rs:1` が cross-module import する先例あり — または新規 `src/clean/resample.rs`）を選定し、選定理由を記録する
- [ ] **適用範囲外を明記**: f32 マップ用 2 サンプラ（`src/clean/enhance/raster.rs:568-590`・`src/clean/protect.rs:111-140`）は `v00*(1.0-tx)+v10*tx` の ulp 異なる式で、写像も固定 1/8 vs 可変グリッドと本質的に異なるため共通化しない（byte-identical 規律に反するため）— コードまたは実装記録に記す
- [ ] 幾何カーネルの単体テストで deskew 経路と post_dewarp 経路が同一カーネルを参照すること（または同一出力になること）を検証する
- [ ] 出力 PDF・プレビュー PNG・CLI/JSON 契約・エラー文言・ログ文言が byte-identical であることを pin テストで検証する
- [ ] `RUSTC_WRAPPER="" make ci` 全緑

## テスト戦略
- **parity/golden 先行 pin 方針**: 実装前に `rotate_gray_upright`・`rotate_rgb_upright`・`resize_rgb_bilinear` の現行出力（複数の `skew_deg`・境界ケース: skew≈0・極端な skew・端ピクセル・寸法 0）を pin するテストを用意し、Red → 抽出 → Green で byte-identical を検証する。既存の deskew・post_dewarp・compose 関連テストの pin 範囲を棚卸しし、pin が薄い箇所のみ追加する
- 単体: 幾何カーネル（逆写像 helper・`bilerp4`）の契約テスト。境界判定 `sx >= (width - 1)`・floor/小数部抽出・fill 値（255）の挙動を pin
- 統合/guard: 既存の E2E・golden（出力 PDF・プレビュー PNG）が無変更でパスすることで byte-identical を検証。`compose.rs:792` の中心保存同期テスト（PDF 側）が既存のままパスすることも確認
- 検証コマンド: `RUSTC_WRAPPER="" make ci`

## 実装アプローチ（レビュー改善案・byte-identical 規律）
幾何カーネルを 1 モジュールへ抽出する。居場所は `crate::clean::enhance::raster`（既存ラスタ共通 helper の家）か新規 `src/clean/resample.rs`。

- (a) `(ix, iy, fx, fy)` を返す逆写像 helper（例: `upright_rotation_coords`）に `deskew.rs:126-146` と `post_dewarp.rs:188-205` の共通式を移す
- (b) `bilerp4(p00, p10, p01, p11, fx, fy) -> f64` として補間式を 1 箇所化（3 箇所は式が完全一致のためそのまま差し替え可能）
- (c) `rotate_gray_upright` / `rotate_rgb_upright` のシグネチャは変えず、各サンプリング（f64 直 / u8→f64→`clamp_u8`）は呼び出し側に保持

同一式の移動のみで **byte-identical** を達成する。**適用範囲外**: f32 マップ用の 2 サンプラ（`enhance/raster.rs:568-590`・`protect.rs:111-140`）は `v00*(1.0-tx)+v10*tx` の ulp 異なる式を使い、写像も固定 1/8 vs 可変グリッドで本質的に異なるため共通化しない。

## 見積もり
- 2 SP（トークンレベル一致済みの式の移動のみで、設計判断はカーネルの居場所と variant 保持に限定。DRY レビューの難易度評価「中」だが式が完全一致するため範囲は狭い）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑
- [ ] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・内部 refactor でユーザー向け変更がなければ判断を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
