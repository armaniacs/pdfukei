# PBI: 純 Rust 円筒曲面湾曲補正コアと手動メッシュ CLI（--dewarp-mesh / --dewarp-depth）

## ユーザーストーリー
書籍スキャンやカメラ撮影 PDF の湾曲・パース歪みを直したい CLI 利用者として、対象出力ページの曲面メッシュ（上下の曲線制御点と左右の境界線）と奥行き係数を指定して 1 パスで平面展開し、必要に応じて枠カット・白地化・OCR まで繋げて出力したい、なぜなら手持ち撮影や強いノド湾曲のページを劣化最小限で読みやすく平坦化し、同時に後続の自動推定と GUI メッシュ編集の共通基盤を確立するためだから

## 優先度
- 順位: 02 / 04
- RICEスコア: 6.8（Reach=8 / Impact=3 / Confidence=0.85 / Effort=3）
- 根拠: 後続の自動湾曲推定（PBI-32）および GUI メッシュ調整（PBI-33）が共有する円筒曲面展開エンジン・`DewarpEstimator` 境界・CLI 契約を垂直スライスとして先に届ける

## ビジネス価値
- 強いノド湾曲や斜め撮影で歪んだ PDF ページを、単一コマンドで水平・垂直に補正し、既存の清書（枠カット・白地化）や透明テキスト OCR の品質を引き上げられる
- 測定方法: 既知の円筒湾曲＋台形パースを含む合成 PDF に対して `--dewarp-mesh` / `--dewarp-depth` を適用し、再描画画像上の直線残差が許容閾値未満になること、かつ非対象ページが元画像と SHA-256 完全一致すること

## BDD受け入れシナリオ

```gherkin
Scenario: 手動メッシュ指定で円筒湾曲と台形パースを同時に平坦化できる
  Given 既知の円筒湾曲と台形パースが掛かった横書きまたは縦書きの PDF がある
  When  対象出力ページのメッシュと奥行き係数を --dewarp-mesh と --dewarp-depth で指定して CLI を実行する
  Then  対象ページが 1 パスで平面展開され、湾曲していた文字行や罫線が直線へ復元され、ノド側の横圧縮も弧長補正される

Scenario: 湾曲補正対象外のページと注釈付きページは元の無劣化状態を維持する
  Given 2 ページ中 1 ページ目のみに --dewarp-mesh を指定し、2 ページ目は未指定（または /Annots を含む）の PDF がある
  When  --whiten を付けずに --dewarp-mesh のみで CLI を実行する
  Then  1 ページ目のみ湾曲展開・純 Rust エンコードされ、2 ページ目の元画像ストリームは入力と SHA-256 完全一致のまま保持される

Scenario: 不正なメッシュ座標や範囲外の奥行き係数を拒否する
  Given 任意の入力 PDF がある
  When  ページ番号 0、制御点数不足、座標範囲外・上下曲線交差、または範囲外の --dewarp-depth を指定して CLI を実行する
  Then  出力ファイルを書き出さず、原因を明示したエラーを返して非ゼロ終了する
```

## 受け入れ基準
- [x] `src/clean/dewarp/` を新設し、GPLv3 ソース非参照の Apache-2.0 クリーンルーム純 Rust で以下を実装する:
  - `mod.rs`: `DewarpMode`, `DewarpMesh`（上下 3 次スプライン制御点列＋左右境界線、正規化表示空間 `[0..1]×[0..1]` 左上原点）、`DewarpEstimate`, `DewarpStatus`, `DewarpEstimator` トレイト（将来の ONNX 推定器追加を見据えた境界）
  - `model.rs`: 上下 3 次スプライン・左右射影直線・ホモグラフィ・弧長パラメータ化テーブルによる円筒曲面逆マッピング（`depth_perception` 反映）
  - `resample.rs`: Catmull-Rom 双三次補間リサンプリング（`u8` RGB/Luma バッファベースで省メモリ、ゼロ寸法・境界クランプ安全）
- [x] `src/clean/mod.rs` の `CleanOptions`・`PageCleanOverride`・`CleanOptions::fingerprint`（網羅分解）・`CleanPageDto`（`dewarp_status` 等）を拡張し、未指定時の既存動作・出力バイト完全一致（I1）を保つ
- [x] `src/clean/compose.rs` と `src/clean/enhance.rs` を統合する:
  - dewarp 適用ページでは Step 3（Layer 1 Form XObject）の事前クリップ/傾き回転による四隅欠損を防ぐため、Step 3 をバイパスして Step 4 の 1 パス高解像度ラスタ処理上で「湾曲展開 →（併用時）枠カット・余白統一 →（併用時）白地化・ゴミ除去 → 純 Rust エンコード → 未到達オブジェクト除去」を実行する
  - 非対象ページで `--whiten` / `--despeckle` 無効時は再エンコードせずスキップ（または Layer 1 のみ適用）し、`/Annots`・非既定 `/UserUnit` ページは既存規則どおり安全スキップして警告・`skipped_reason` を記録する
  - `--redact-hidden` および `--ocr`（更新済み `OutputPageLayout` による透明テキスト位置整合）と正しく連携する
- [x] `src/cli.rs` に `--dewarp-mesh <P:SPEC>`（1 始まり出力ページ、`;` 区切りまたは複数回指定、正規化座標）と `--dewarp-depth <FLOAT>`（PBI-30 校正範囲で検証）を追加し、`src/error.rs` に専用エラーバリアントを追加する
- [x] `tests/architecture_guard.rs` に非対象ページの画像ストリーム SHA-256 不変テスト（I1）・外部依存非増加（I3）を確認するガードを追加する
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`tests/cli_help_parity.rs`・`tests/docs_site.rs` を含む `make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_cli.rs`: 合成湾曲＋パース PDF への `--dewarp-mesh` / `--dewarp-depth` 実行、`--dewarp-mesh --clean --whiten --ocr` 併用、`--dry-run --format json` 出力、異常入力（0 ページ指定・不正座標・範囲外奥行き）での非ゼロ終了検証。

### 統合テスト
- PBI-30 スパイクの合成歪みレシピで生成した PDF を `split_pdf_bytes` で展開し、`hayro` 再描画画像上で元の曲線格子が直線（残差閾値内）へ戻ることを検証する。
- 2 ページ PDF の片側のみ `--dewarp-mesh` 指定時に非対象ページの画像ストリーム SHA-256 が完全一致すること、`/Annots` / `/UserUnit` ページが安全スキップされること、置換後に旧オブジェクトが xref から除去されること、`OutputPageLayout` 更新後に `--ocr` 座標が平坦化画像と一致することを検証する。

### 単体テスト
- `src/clean/dewarp/model.rs`: 恒等メッシュ（矩形 4 隅・直線）が原画像をほぼ無変化に写像する恒等テスト、3 次スプライン補間と上下曲線交差拒否、ホモグラフィと弧長逆引き精度。
- `src/clean/dewarp/resample.rs`: Catmull-Rom 補間精度・画像外参照クランプ・幅/高さ 0 入力のエラー返却。
- `src/clean/mod.rs`: `--dewarp-mesh` / `--dewarp-depth` パースと境界値検証、`CleanOptions::fingerprint` 変化確認。

## 実装アプローチ
- **Outside-In**: まず合成湾曲 PDF に対する `--dewarp-mesh` E2E / 統合テストを失敗状態で書き、次に `dewarp/{model,resample}.rs` の数理・補間を単体 TDD で実装して `enhance.rs`・`compose.rs`・`cli.rs` へ接続する
- **Red-Green-Refactor**: 既存 `src/clean/enhance.rs` の 1 パスラスタライズ・カラー判定・エンコード・未到達オブジェクト掃除を共通利用し、ページ置換パスを重複実装しない

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-30（スパイク結果 `pbi/2026-12-18-30-dewarp-spike-results.md`）完了後に着手。
- テスタビリティ: 逆マッピングが純粋関数（正規化座標 `(u, v) -> (x_src, y_src)`）として分離されているため、画像バッファなしでも幾何写像テストを高速に網羅できる。
- 非機能要件: 1 頁処理ごとに `u8` バッファを解放してピークメモリを抑え、`MAX_RENDER_LONG_SIDE_PX = 4200.0` 上限と協調キャンセル（`AtomicBool`）を遵守する。**ScanTailor ソースコード（GPLv3）の流用・移植禁止（数学モデル・論文原理に基づく Apache-2.0 完全クリーンルーム実装）**。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（湾曲補正は未実装）
grep -rn -iE "dewarp|cylindr|coons|curvat|spline" src/ gui/
# 接続対象となる既存コードを確認
grep -rn "apply_layer1_clean\|apply_layer2_whiten\|page_skip_reason\|fingerprint" src/clean/ src/splitter.rs
```
確認済み事実:
- `src/clean/mod.rs` の `CleanOptions::fingerprint` は構造体の全フィールドを網羅分解しているため、フィールド追加時はコンパイラが更新漏れを検出する設計になっている。
- `src/clean/enhance.rs` の `apply_layer2_pages` は `CleanOptions::is_layer2_enabled()` が true のときに全出力ページを対象ループし、`page_skip_reason` で `/Annots` と `/UserUnit` をスキップする。`--dewarp-mesh` のみで対象外ページを再エンコードしないためには、ページごとの「Layer 2 処理要否判定」を明示的に分ける必要がある。

### 実装手順
1. `tests/e2e_cli.rs` と統合テストに、合成円筒＋パース PDF を `--dewarp-mesh` で展開する失敗テストを追加する
2. `src/clean/dewarp/{mod,model,resample}.rs` を単体 TDD で実装する（恒等写像・スプライン検証・逆射影・弧長補正・Catmull-Rom 補間）
3. `src/clean/mod.rs` にオプション・パーサ・検証・`fingerprint` を追加し、`src/clean/{compose,enhance}.rs`・`src/splitter.rs`・`src/preview.rs` へ接続する（非対象ページの無劣化スキップ含む）
4. `src/cli.rs`・`src/error.rs`・`tests/architecture_guard.rs`・`README.md`・日英 `docs/cli.html`・`CHANGELOG.md` を更新し、`make ci` を全緑にする

### 落とし穴
- **座標原点の統一**: 既存の `NormalizedRect`（`--content-box`）と同様、`DewarpMesh` の外部仕様座標も必ず **Step 2 分割後出力ページの表示空間・左上原点 `[0.0, 1.0] × [0.0, 1.0]`** に統一すること（PDF 下原点と混同しない）。
- **Layer 1 との実行順**: `--clean`（`--deskew` / `--crop-border`）と併用時、湾曲展開前にクリップや回転を掛けると湾曲した四隅が切れる。対象ページは必ず Step 3 をスキップし、Step 4 で湾曲展開した後に枠カット・余白統一（あるいは共通化した版面検出・配置）を適用すること。
- **非対象ページの無劣化維持**: `--whiten` / `--despeckle` がオフで `--dewarp-mesh` が一部ページにしか指定されていない場合、未指定ページを `hayro` 描画→JPEG 再エンコードしてはならない（元ページそのまま維持）。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] 非対象ページの元画像ストリーム SHA-256 完全一致がテストで証明されている
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
- [x] `make ci` が全緑で通る

## 実施記録（2026-12-19）
- **コア実装（Apache-2.0 クリーンルーム純 Rust）**:
  - `src/clean/dewarp/mod.rs`: `DewarpMode`, `DewarpMesh`, `DewarpEstimate`, `DewarpStatus`, `DewarpEstimator` トレイト、`parse_dewarp_meshes`、`validate_dewarp_depth`（`0.5..=5.0`・制御点 `2..=5`・座標 `[0,1]^2`・単調増加・非交差検証）。
  - `src/clean/dewarp/model.rs`: `NaturalCubicSpline`・4 点射影 `Homography`（四隅 `w > 1e-3` 特異点検証付き）・256 分割弧長 LUT・`CylindricalDewarpModel`（`depth_perception` 反映）。
  - `src/clean/dewarp/resample.rs`: ピクセル中心整合（`sx = sx_norm * sw - 0.5`）・範囲外白埋め・`rayon` 並列・キャンセル対応 Catmull-Rom 双三次補間 `dewarp_rgb_catmull_rom`。
- **パイプライン統合・CLI・GUI 型整合**:
  - `src/clean/mod.rs`, `src/clean/compose.rs`, `src/clean/enhance.rs`, `src/splitter.rs`, `src/preview.rs`: dewarp 対象ページのみ Step 3 をバイパスし Step 4 単一パスで「湾曲展開 →（併用時）post-dewarp Layer 1 傾き/枠カット/余白統一 →（併用時）白地化/デスペックル → 純 Rust エンコード → 旧オブジェクト xref 除去」を実行。非対象ページはラスタライズ・再エンコードなし、`no_clean` / `mode=off` / `/Annots` / 非既定 `/UserUnit` は安全スキップして `dewarp_status: "skipped"`・警告を記録。
  - `src/cli.rs`, `src/error.rs`, `gui/src-tauri/src/main.rs`: `--dewarp-mesh <P:SPEC>`・`--dewarp-depth <FLOAT>`・`InvalidDewarpMeshSpec`・`InvalidDewarpDepth` および GUI 日本語エラー変換・型整合を追加。
  - `README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md` を同期。
- **検証結果**:
  - テスト高速化基盤（PR #107）上の 3 ハーネス構成（`tests/guards/`・`tests/integration/clean_dewarp.rs`・`tests/e2e/e2e_cli.rs`）へ配置し、`e2e_cli` の手動メッシュテストは `--clean-dpi 100` を指定。
  - 独立 3D 円筒＋パース投影テストで水平罫線 RMS `< 3.0 px`・ノド間隔比 `[0.85, 1.15]`、2 ページ選択適用での非対象ページ画像 XObject SHA-256 完全一致・置換済み旧画像オブジェクト除去・`OutputPageLayout` 整合、`/Annots`・`/UserUnit` スキップ、`/Rotate 90` + `--clean` + `--whiten` + `--redact-hidden` 合成、CLI `--dry-run --format json` および異常値拒否を確認。
  - ローカル `RUSTC_WRAPPER="" make ci`（`fmt` / `clippy -D warnings` / JS 86/86 / bash / py_compile / Python 14/14 / JSON / Rust 全テスト、`34s`）全緑。
