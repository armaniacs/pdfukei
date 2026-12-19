# PBI: 写真・図版自動保護コア・CLI（連続保護マップ・whiten/darken-ink 統合・--no-protect-figures）

## ユーザーストーリー
理科・社会などの過去問スキャン PDF を CLI で読みやすく整えたい利用者として、文字を濃くする `--darken-ink` や背景を白くする `--whiten` を実行するだけで写真や淡色・カラー図版を自動的に保護し、必要に応じて `--no-protect-figures` で解除したい、なぜなら文字と昆虫写真・淡灰模式図・カラー図表が混在するページで、写真が黒潰れしたり図版が白飛びしたりするのを防ぎつつ文字だけを均等に濃くしたいから

## 優先度
- 順位: 02 / 03
- RICEスコア: 6.8（Reach=8 / Impact=3 / Confidence=0.85 / Effort=3）
- 根拠: `浅野/rika-mondai (6).pdf` p.4 で実測された二重破綻（昆虫写真による黒点乗っ取り `144 → 94` と写真潰れ）および淡灰図・高輝度カラー図の劣化を、後続 GUI（PBI-09）が共有するコア・CLI・JSON 契約として完結して届ける（`I3` / `I5` / `I6` CLI-first 遵守）。

## ビジネス価値
- 追加設定なしで、`--darken-ink` / `--whiten` をかけた理科・社会過去問の文字視認性と写真・図版の階調保持を両立できる
- 既定の無劣化分割（Layer 2 オフ）には一切影響を与えず、`--no-protect-figures` による切り戻しも常に可能
- 測定方法: 決定論的合成混在ページの E2E / 統合テスト（文字暗化・写真階調保持・黒点乗っ取り解消・淡灰図/黄色保護・細線図/赤字非過保護・無劣化既定維持）、`make ci` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 薄い文字と暗い写真が混在するページで写真潰れと黒点乗っ取りが解消される
  Given 薄い文字（輝度 140 前後）と暗い写真（カラー／モノクロ・網点、暗部輝度 70〜100）が混在する合成 PDF が存在する
  When  pdfukei を --darken-ink --ink-strength 1.0 付きで実行する
  Then  写真領域の暗部階調と分散が保たれ潰れない
  And   文字領域の黒点推定は写真に引きずられず、文字専用ページと同等に濃くなる

Scenario: 淡灰図・高輝度カラー図と細線図・赤字の混在ページで保護と強調が両立する
  Given 淡灰色塗りつぶし図・高輝度カラー図（黄色等）・細い白黒線画図・赤い文字が混在する合成 PDF が存在する
  When  pdfukei を --whiten --darken-ink 付きで実行する
  Then  淡灰図の白飛び・黄色図の色抜け・保護境界のハローが抑えられる
  And   白黒の細線図と赤字は過保護されず、色相と視認性が保たれる

Scenario: --no-protect-figures で解除でき、文字専用ページや既定分割は退行しない
  Given 混在ページ PDF と文字専用ページ PDF が存在する
  When  --no-protect-figures を指定して --darken-ink を実行するか、Layer 2 オプションなしで実行する
  Then  --no-protect-figures 指定時は従来の保護なし挙動になり、文字専用ページでは保護有効でも従来と同等に文字が濃くなる
  And   Layer 2 オプション未指定の既定実行では再エンコードが走らず無劣化分割のまま変わらない

Scenario: --dry-run --format json で保護領域比率が確認でき既存キーが変わらない
  Given 写真混在ページと文字専用ページを含む PDF が存在する
  When  pdfukei を --darken-ink --dry-run --format json 付きで実行する
  Then  clean.pages[] の各要素に figure_protected_ratio（0.0〜1.0）が出力され既存キーが不変である
  And   スキップされたページおよび --no-protect-figures 指定時は figure_protected_ratio が出力されない（None）
```

## 受け入れ基準
- [x] `src/clean/protect.rs` を新規作成し、`pub trait FigureProtectionEstimator: Send + Sync`、`SignalFigureProtectionEstimator`（純 Rust・追加モデル 0 MB）、`FigureProtectionMap`（`grid_w`, `grid_h`, `values: Vec<f32>` in `[0.0, 1.0]`, `protected_ratio: f64`, `sample_bilinear`, `is_empty()`）を実装する。閾値と特徴量は PBI-07 の結果メモを採用する
- [x] `src/clean/mod.rs` の `CleanOptions` に `protect_figures: bool`（既定 `true`）を追加し、`fingerprint()` の網羅分解に必ず含める。**`protect_figures = true` 単独では `is_layer2_enabled()` / `page_needs_layer2_without_dewarp()` / `is_any_enabled()` が `true` にならない**ことをテストで固定する
- [x] `src/clean/mod.rs` の `CleanPageDto` に `figure_protected_ratio: Option<f64>`（`#[serde(skip_serializing_if = "Option::is_none")]`）を追加する（`0.0..=1.0`。スキップ・`--no-protect-figures`・`whiten`/`darken_ink` 双方オフ時は `None`）
- [x] `src/clean/enhance.rs` の `apply_layer2_pages` で、`dewarp` + `post_dewarp_layer1` の直後かつ `whiten_rgb_in_place` の直前に `FigureProtectionMap` を 1 回だけ生成し、`whiten` と `darken_ink` で共有する
- [x] `FigureProtectionMap::is_empty()` の文字専用ページは保護ブレンドをスキップする高速パスを通り、既存の `--whiten` / `--darken-ink` の挙動を壊さない
- [x] `darken_ink_rgb_in_place` は非保護画素（`p < 0.5`）のみで黒点を推定し、PBI-07 で確定した疎テキスト白紙ドリフト防止ガードを組み込み、画素ごとの輝度補正量を `delta * (1.0 - p)` で減衰させる（色相保存を維持）
- [x] `whiten_rgb_in_place` は PBI-07 で確定した境界ハロー最小化ブレンドと、[enhance.rs](file:///Users/yaar/Playground/pdfukei/src/clean/enhance.rs#L911-L914) の `y_out > 238` 無彩色化ブレンドに対する高輝度カラー（黄色等）保護を組み込む
- [x] `src/cli.rs` に `--no-protect-figures`（`bool`）を追加し、`opts.clean.protect_figures = !self.no_protect_figures` でコアへ渡す（`I6` CLI-first 遵守）
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新し、`CleanMode::Mono` では最終 1-bit 符号化で階調が二値化される旨（写真混在時は `auto`/`gray` 推奨）を明記して、`tests/guards/{cli_help_parity,docs_site}.rs` を含む `make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs`:
  - 合成の「薄文字＋暗写真」混在 PDF に対し `--darken-ink --ink-strength 1.0` を実行し、文字暗化と写真暗部階調保持を同時検証
  - `--no-protect-figures` 指定で保護が解除されること
  - `--dry-run --format json` の `clean.pages[]` に `figure_protected_ratio` が出力され、既存キー不変・スキップ/`--no-protect-figures` 時は省略されること
  - Layer 2 オプション未指定（`protect_figures = true` のみ）で既定の無劣化分割が変わらないこと

### 統合テスト
- `tests/integration/clean_figure_protection.rs`（新規）:
  - Type 1 相当: 薄文字＋暗いカラー写真、薄文字＋モノクロ連続階調写真、薄文字＋網点写真、黒点乗っ取り解消（右半分の文字が左半分相当まで濃くなる）
  - 淡灰色塗りつぶし図（輝度 `~190–215`）と高輝度カラー図（黄色等）の `--whiten --darken-ink` 保護および境界ハロー上限検証
  - 過保護禁止: 細い白黒線画図・赤字・網掛け表セルが保護されすぎないこと
  - 疎テキストページでの黒点白紙ドリフト防止、全面写真ページでの `applied: false`
  - Type 2（MRC 相当: 濃い文字＋背景カラー図）と Type 4（1-bit 二値相当）の非退行
  - `--no-clean-pages` / `--clean-mode-pages P:off` スキップ、`--dewarp` / `--rotate-pages` 併用
- 既存回帰: `tests/integration/clean_ink.rs`、`tests/integration/clean_layer2.rs`、`tests/guards/architecture_guard.rs`

### 単体テスト
- `src/clean/protect.rs`: 縮小スケール算出（DPI 不変）、網点パッチと二峰性テキストパッチのスコア分離、淡灰面・彩色密度・細線抑制、最小面積フィルタ、フェザリング、`sample_bilinear` 境界クランプ、`is_empty()` と `protected_ratio` 計算
- `src/clean/enhance.rs`: 非保護画素黒点推定＋疎テキストガード、高輝度黄色保護、`delta * (1.0 - p)` の端点（`p=0` 既存一致、`p=1` 完全無改変）
- `src/clean/mod.rs`: `protect_figures` 既定 `true` が Layer 2 有効判定を変えないこと、`fingerprint()` が `protect_figures` の変化で必ず変わること

## 実装アプローチ
- **Outside-In**: まず `tests/e2e/e2e_cli.rs` と `tests/integration/clean_figure_protection.rs` に PBI-07 の合成フィクスチャを使った失敗テストを書き、次に `src/clean/protect.rs` の単体テストと実装を縦に通し、最後に `enhance.rs`・`mod.rs`・`cli.rs`・JSON・ドキュメントへ配線する
- **Red-Green-Refactor**: 既存の `estimate_illumination_map` や `CleanOptions` のスキップ判定・`DewarpEstimator` の流儀を再利用し、新規ロジックは保護マップ推定と適用変調に限定する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [2026-12-19-07-feat-figure-protection-spike.md](file:///Users/yaar/Playground/pdfukei/pbi/2026-12-19-07-feat-figure-protection-spike.md)（PBI-07）完了・結果メモ確定後に着手。
- テスタビリティ: `FigureProtectionEstimator` と `FigureProtectionMap` は純粋な RGB バッファ関数として `hayro` なしで単体テストできる。
- 非機能要件: `I3`（ピュア Rust）・`I6`（デフォルトビルドにネイティブ推論ランタイム禁止）・300 DPI `< 50 ms/page`・150 DPI `< 20 ms/page`・追加メモリ `<= 16 MiB`。

## 実装者向け注記

### 現状コードの確認
（着手前に実行して最新行を確認すること）
```bash
grep -rn "whiten_strength\|darken_ink\|is_layer2_enabled\|page_needs_layer2_without_dewarp" src/ tests/
grep -rn "DewarpEstimator" src/clean/
```
確認済み事実:
- `src/clean/mod.rs` の `CleanOptions::fingerprint()`（L411–498）は網羅分解なので、`protect_figures` を足し忘れるとコンパイルエラーになる。
- `src/clean/mod.rs` の `CleanPageDto`（L521–539）と `build_pass_through_clean_report`（L568–596）に `figure_protected_ratio` を追加する（`enhance.rs` の `push_skipped_layer2_dto` / `push_pass_through_layer2_dto` および `compose.rs` のマージ箇所も同様に更新）。
- `src/clean/enhance.rs` の `whiten_rgb_in_place`（L887–920）と `darken_ink_rgb_in_place`（L929–985）は現在直列に呼ばれ、独立して照明推定を行っている。
- `src/clean/dewarp/mod.rs`（L123）の `DewarpEstimator` が差し替え境界トレイトの既存お手本。

### 実装手順
1. PBI-07 の結果メモに基づき、`tests/e2e/e2e_cli.rs` と `tests/integration/clean_figure_protection.rs` に決定論的合成混在ページと失敗テストを追加する
2. `CleanOptions::protect_figures`（既定 `true`、Layer 2 判定は変更しない）、`fingerprint()`、`CleanPageDto::figure_protected_ratio` を追加する
3. `src/clean/protect.rs` に `FigureProtectionEstimator` / `SignalFigureProtectionEstimator` / `FigureProtectionMap` を単体テスト付きで実装する
4. `src/clean/enhance.rs` の `apply_layer2_pages` に統合（`dewarp` + `post_dewarp_layer1` 直後・`whiten` 直前、`is_empty()` 高速パス、非保護黒点推定＋疎テキストガード、`whiten` 境界ブレンド＆高輝度黄色保護）する
5. `src/cli.rs` に `--no-protect-figures` を追加し、`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新して `make ci` を全緑にする

### 落とし穴
- **`protect_figures = true` が Layer 2 を起動する事故**: `is_layer2_enabled()`・`page_needs_layer2_without_dewarp()`・`is_any_enabled()` に `protect_figures` を絶対に含めないこと。既定の無劣化分割が壊れる。
- **高輝度黄色の白飛び**: [enhance.rs](file:///Users/yaar/Playground/pdfukei/src/clean/enhance.rs#L911-L914) の `y_out > 238` 無彩色化ブレンドは黄色などの高輝度・高彩度図版を飛ばす。PBI-07 の結論に沿って彩度保持を入れること。
- **疎テキストページの黒点ドリフト**: 写真除外後の残画素が少ないページで固定 1% タイルをそのまま使うと黒点が `160` 側へ漂う。PBI-07 で確定したガードを必ず入れること。
- **赤字・細線の誤保護**: 小さな赤い丸数字や白黒光学図が保護マップで高スコアにならないよう、面積・彩度・線幅条件を確認すること。
- **既存回帰**: `tests/integration/clean_layer2.rs` の `whiten_large_color_map_keeps_map_and_whitens_paper_margin` や `tests/integration/clean_ink.rs` の `ink_darken_preserves_sparse_colored_map_across_whole_page` を壊さないこと。
- **`docs_site.rs` の日英一致**: `docs/cli.html` と `docs/en/cli.html` のオプション表を完全一致させること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` が全緑で通る
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み（`CleanMode::Mono` の制約記載含む）
- [x] コードレビュー・リファクタリング完了
