# PBI: 湾曲自動推定（上下ページ端エッジ追跡＋日本語縦書き/横書き文字行トレース＋平坦ページ無劣化フォールバック）

## ユーザーストーリー
見開き書籍のスキャンやカメラ撮影 PDF を手間なく綺麗にしたい利用者として、メッシュ座標を手入力せず `--dewarp` を付けるだけで縦書き・横書き混在のノド湾曲や撮影パースを自動検出し、湾曲しているページだけを平坦化して平らなページは無劣化のまま保ちたい、なぜなら数十〜数百ページの本や過去問を 1 ページずつ手動調整するのは非現実的であり、かつ平らなページの画質を不必要に落としたくないためだから

## 優先度
- 順位: 03 / 04
- RICEスコア: 5.1（Reach=9 / Impact=3 / Confidence=0.75 / Effort=4）
- 根拠: 大半のユーザーにとって本命となる全自動 `--dewarp` 体験（スキャナノド湾曲＋撮影パース対応＋平坦ページ無劣化スキップ）を CLI・JSON 契約込みで完成させる

## ビジネス価値
- 手間なく書籍見開きスキャンやカメラ撮影 PDF の歪みを直し、平坦なページは画質劣化ゼロのまま、OCR 精度・可読性を同時に改善できる
- 測定方法: 横書きノド湾曲・縦書きノド湾曲・撮影台形パース・平坦ページ・解答用紙外枠罫線を含む決定論的合成テスト群で、湾曲ページの直線復元成功、平坦・解答枠ページの無劣化保持（SHA-256 不変）、および `--dry-run --format json` での推定メッシュ出力が検証されること

## BDD受け入れシナリオ

```gherkin
Scenario: 見開きスキャンのノド湾曲（縦書き・横書き混在）を自動推定して平坦化し、平坦なページは無劣化保持する
  Given ノド付近が円筒湾曲した横書き・縦書きページと、完全に平坦な単ページが混在する PDF がある
  When  pdfukei --dewarp を実行する
  Then  湾曲ページのみ自動で曲面メッシュが推定・平坦化され、平坦ページは曲率しきい値未満と判定されて再エンコードされず元画像ストリームが SHA-256 完全一致のまま保持される

Scenario: カメラ撮影ページの湾曲と台形パースを上下端エッジ追跡で自動補正し、JSON で推定メッシュを確認できる
  Given 暗い背景枠・台形パース・上下縁の湾曲を含む撮影ページ PDF がある
  When  pdfukei --dewarp --dry-run --format json および通常変換を実行する
  Then  JSON レポートの clean.pages[] に推定された曲面メッシュ・曲率指標・dewarp_status が出力され、通常変換ではパースと湾曲が同時に平坦化される

Scenario: 解答用紙の直線罫線や図表ページで誤湾曲を起こさず、ページ別の個別オフ指定もできる
  Given 外枠罫線を持つ解答用紙ページや、ユーザーが自動補正を無効化したいページを含む PDF がある
  When  --dewarp --dewarp-pages 2:off（または不正な 0:off / 1:invalid）を指定して実行する
  Then  解答用紙の直線罫線は過補正されず、指定ページはスキップされ、不正なページ指定はエラーで拒否される
```

## 受け入れ基準
- [x] `src/clean/dewarp/trace.rs` に `GeometricDewarpEstimator`（`DewarpEstimator` トレイト実装、GPLv3 ソース非参照の純 Rust 実装）を追加し、150 DPI 解析画像（長辺上限 `2048px`）上で以下を実行する:
  1. ページ上下端エッジ追跡（暗背景・スキャナ黒枠・撮影ページの輪郭抽出）
  2. 横書き・縦書き両対応の文字行曲線トレース（横書き文字行ベースラインに加え、縦書きページでは `src/detector/direction.rs` の向き情報や上下行頭/行末揃え曲線・水平区切り線を統合）
  3. ロバスト最小二乗 / RANSAC による上下 3 次スプライン＋左右射影境界フィット（PBI-30 スパイク校正値に基づく）
  4. 平坦ページ安全ガード（最大曲率・パース傾き・信頼度がしきい値未満なら `DewarpStatus::FlatSkipped` とし、再エンコードしない無劣化フォールバック）と協調キャンセル（`AtomicBool`）対応
- [x] `src/cli.rs` に `--dewarp`（自動湾曲補正有効化）および `--dewarp-pages <P:auto|off,...>`（1 始まり出力ページ単位の上書き。`--dewarp-mesh` の手動指定は `auto` より優先）を追加する
- [x] `--dry-run --format json` の `clean.pages[]` に `dewarp_status`（`"applied" | "flat_skipped" | "skipped"`）・`dewarp_curvature`・`dewarp_mesh`（正規化座標）を出力する（`--dewarp` / `--dewarp-mesh` 無効時は既存 JSON と互換維持）
- [x] `tests/architecture_guard.rs` に `--dewarp-pages` 全バリアント到達性テスト（I6）および平坦ページ無劣化保持テスト（I1）を追加する
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`tests/cli_help_parity.rs`・`tests/docs_site.rs` を含む `make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_cli.rs`: `--dewarp`、`--dewarp --clean --whiten --ocr`、`--dewarp --dewarp-pages 2:off`、`--dewarp --dry-run --format json` の実行検証、および `--dewarp-pages 0:off` / `1:bad` 異常終了検証。

### 統合テスト
- PBI-30 スパイク確定レシピの合成 PDF（横書きノド湾曲・縦書きノド湾曲・撮影台形＋湾曲・平坦ページ混在・解答用紙外枠罫線・白紙ページ）に対し、`--dewarp` 実行後の以下を検証する:
  - 湾曲/撮影ページの直線復元
  - 平坦ページ・解答枠ページ・白紙ページの `FlatSkipped` 判定および元画像ストリーム SHA-256 完全一致
  - 協調キャンセルフラグ設定時の `PdfukeiError::CleanCancelled` 返却
  - `--dewarp-mesh` 併用時に手動指定が自動推定を上書きすること

### 単体テスト
- `src/clean/dewarp/trace.rs`: 上下ページ端エッジ抽出、横/縦文字ブロック連結トレース、外れ値入り曲線点列に対するロバスト 3 次スプラインフィット、平坦しきい値境界値テスト。
- `src/clean/mod.rs`: `--dewarp-pages` パーサ（複数指定・重複一致容認・重複矛盾拒否・0 ページ拒否）、`CleanOptions::fingerprint` 更新テスト。

## 実装アプローチ
- **Outside-In**: まず合成混在 PDF（湾曲＋平坦＋解答枠）を `--dewarp` で処理する失敗統合テストを書き、次に `trace.rs` の各推定ステージ（前処理→エッジ追跡→文字列曲線→ロバストフィット→平坦判定）を単体 TDD で構築する
- **Red-Green-Refactor**: 150 DPI レンダリングとキャンセル機構は既存の `compose.rs` / `detector/` と同じ基準に揃え、誤検出防止の安全ガードを独立関数として切り出して境界テストしやすく保つ

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-31（円筒曲面モデル・リサンプラ・`DewarpEstimator` トレイト・`enhance.rs` 統合）完了後に着手。PBI-30 スパイク結果の校正しきい値を使用する。
- テスタビリティ: `GeometricDewarpEstimator` が `hayro` ではなく純粋グレースケール画像配列（`&[u8]`, `width`, `height`）を入力に取るため、ユニットテストで合成画像を直接与えて高速に精度回帰できる。
- 非機能要件: 150 DPI 解析画像の長辺上限 `2048px` とページ単位メモリ解放を守り、将来の ONNX 推定器と差し替え可能なトレイト境界を維持する。**ScanTailor ソースコード（GPLv3）の流用・移植禁止（数学モデル・論文原理に基づく Apache-2.0 完全クリーンルーム実装）**。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（PBI-31 で DewarpEstimator 境界を作成し、本 PBI で trace.rs を実装）
grep -rn "analyze_writing_direction_vote\|ANALYSIS_DPI\|MAX_ANALYSIS_DIM_PX" src/
```
確認済み事実:
- `src/detector/direction.rs` の `analyze_writing_direction_vote` が既存の書字方向判定を提供している。
- `src/clean/compose.rs` は `ANALYSIS_DPI = 150.0`、`MAX_ANALYSIS_DIM_PX = 2048.0` で解析用グレースケール画像を生成している。

### 実装手順
1. 合成混在 PDF（湾曲ページ＋平坦ページ＋解答枠ページ）に対する `--dewarp` の失敗統合/E2E テストを作成する
2. `src/clean/dewarp/trace.rs` に上下エッジ追跡・文字列曲線トレース・ロバスト 3 次スプライン＋左右境界フィット・平坦ページ判定を TDD 実装し、`DewarpEstimator` へ実装する
3. `src/clean/mod.rs`・`src/clean/enhance.rs`・`src/cli.rs`・`src/main.rs` へ `--dewarp` / `--dewarp-pages` と JSON DTO を接続する
4. `tests/architecture_guard.rs`・`README.md`・日英 `docs/cli.html`・`CHANGELOG.md` を更新し、`make ci` を通す

### 落とし穴
- **縦書きページでの誤フィット**: 日本語縦書き行は文字間（縦）が近く行間（横）が空くが、句読点やルビが近接すると横方向に誤連結して誤った曲線を引く危険がある。必ず `analyze_writing_direction_vote` 等の方向情報や縦横ストローク連結制約を使い、高信頼な曲線が得られない場合は `FlatSkipped` へフェイルセーフすること。
- **全面写真・グラフ・白紙ページ**: 曲線らしきエッジが画像の一部に見えても曲率が非一様（RANSAC インライア率低下・残差大）なら絶対に湾曲適用せず `FlatSkipped` にすること。
- **平坦ページの再エンコード禁止**: `--dewarp` 指定時に全ページが `FlatSkipped` になった場合（かつ `--whiten` / `--despeckle` 等が無効な場合）、`enhance.rs` 側で 300 DPI 再ラスタライズと `replace_page_with_image` をスキップし元ページをそのまま残すこと。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] 平坦ページ・解答枠ページの無劣化保持（SHA-256 一致）と湾曲ページの直線復元が自動テストで検証されている
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
- [x] `make ci` が全緑で通る

## 実施記録（2026-12-19）
- `src/clean/dewarp/trace.rs` に Apache-2.0 クリーンルーム純 Rust 実装の `GeometricDewarpEstimator`（`DewarpEstimator` 実装）を追加（暗背景撮影ページ輪郭抽出、適応二値化＋`analyze_writing_direction_vote` 書字方向判定、横書き文字行／縦書き水平罫線マスク＋垂直 RLSA `0.016*h` 行頭・行末包絡抽出、10 パラメータ連成 4 次多項式 Huber/Tukey IRLS フィット、曲率保存マージン拡張、PBI-30 校正安全ガード `MIN_SAG_RATIO=0.0045` / `MIN_TILT_RATIO=0.015` / `MAX_RESIDUAL_NORM=0.015`、協調キャンセル `AtomicBool`）。
- `src/clean/dewarp/mod.rs` に単一パス事前解決 `resolve_dewarp_for_pages` を追加し、`src/clean/compose.rs`・`src/clean/enhance.rs`・`src/splitter.rs`・`src/preview.rs` で 150 DPI 推定結果を Layer 1/2 間で共有（`FlatSkipped` ページは Layer 1 をバイパスせずかつ Layer 2 300 DPI 再ラスタライズを回避して無劣化保持、`layer2_replaces_page` も `page_guaranteed_layer2` に統一して `--redact-hidden` 漏洩を防止）。
- `src/clean/mod.rs`・`src/error.rs`・`src/cli.rs`・`gui/src-tauri/src/main.rs` に `--dewarp` / `--dewarp-pages <P:auto|off,...>` / `PageDewarpOverride` / `InvalidDewarpPageSpec` / `CleanPageDto.{dewarp_curvature,dewarp_mesh}` を追加（優先順位: `no_clean` / `clean-mode-pages P:off` > `dewarp-pages P:off` > 手動 `--dewarp-mesh` > 自動 `--dewarp` / `dewarp-pages P:auto`）。
- テスト（3 ハーネス構成維持）: `src/clean/dewarp/trace.rs`・`src/clean/mod.rs` 単体テスト、`tests/integration/clean_dewarp.rs`（3D 合成横書き・縦書き枠なし・撮影台形・平坦・傾き 0.8°・解答枠・白紙・キャンセル・手動上書き・`--clean` 連携）、`tests/guards/architecture_guard.rs`（I1 平坦 SHA-256 不変・I6 `--dewarp-pages` 全バリアント到達性）、`tests/e2e/e2e_cli.rs`（JSON DTO・`2:off`・`--dewarp --clean --whiten --ocr` 合成モデル E2E・不正指定拒否）。
- `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期。
