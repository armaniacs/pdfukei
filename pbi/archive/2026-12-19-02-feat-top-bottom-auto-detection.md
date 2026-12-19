# PBI: 混在 PDF の上下見開き安全自動検出（水平ノド判定・解答用紙保護・白紙片面自動削除）

## ユーザーストーリー
通常ページ・左右見開き・上下見開きが混在するスキャン PDF（例: A3 縦の上綴じ入試問題冊子）を処理したい利用者として、手動でページ番号を指定しなくても上下見開きだけを自動検出して分割（または白紙片面を自動削除）したい、なぜならページ数の多い冊子で毎回プレビューを見ながら 1 ページずつ手動指定する手間をなくしつつ、通常の A4 縦単ページの誤分割は避けたいから

## 優先度
- 順位: 02 / 03
- RICEスコア: 7.7（Reach=9 / Impact=3 / Confidence=0.85 / Effort=3）
- 根拠: 例示 PDF（`kokugo-mondai (6).pdf`）の課題を直接解消する中核価値。安全条件・転置 CV・解答用紙保護・`--split-axis` をまとめて縦スライスとして提供する

## ビジネス価値
- 混在スキャン PDF で A3/B4 縦上下見開き・縮小 2 倍サイズ混在・超縦長 2-up を自動検出し、通常の A4/B5 縦単ページや US Legal の誤分割ゼロを維持できる
- 測定方法: 混在 PDF 統合・E2E テスト（`kokugo-mondai (6).pdf` 相当パターン、解答用紙保護、中央横断図表保護、`--split-axis auto|lr|tb`、`--no-visual` 安全挙動、US Legal 境界、2 倍サイズ整合、超縦長、`--auto-rotate` 併用）および `make ci` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 混在 PDF の A3 縦上下見開きだけを自動検出し通常 A4 縦は維持する
  Given A3 縦上下見開き（上半分白紙・中央水平ホッチキス跡・下半分縦書き表紙）、A4 縦単ページ、A3 横左右見開きが混在する PDF が存在する
  When  pdfukei を既定（--split-axis auto --drop-blank）で実行する
  Then  A3 縦上下見開きは下のみ出力（--drop-blank 無効時は上下 2 分割）、A4 縦単ページは単ページ維持、A3 横見開きは左右 2 分割される

Scenario: 縦長解答用紙グリッドや中央水平帯を横断する図表は誤分割されない
  Given B4 縦または A3 縦の解答用紙罫線グリッドおよび中央水平帯を横断する図表ページが存在する
  When  pdfukei を既定（--split-axis auto）で実行する
  Then  いずれのページも自動分割されず単ページ維持（KeepAnswerSheetGrid または ContentAcrossCenter）となる

Scenario: 明示的な分割軸モードと --no-visual 境界が安全に動作する
  Given A4 縦 2-up ページと大判 A3 縦単ページを含む PDF が存在する
  When  --split-axis tb、--split-axis lr、および --split-axis auto --no-visual の各モードで実行する
  Then  --split-axis tb では A4 縦 2-up も自動検出され、--split-axis lr では縦長自動検出が無効化され、--split-axis auto --no-visual では大判縦長単ページが誤分割されない

Scenario: 用紙サイズ安全境界が US Legal を除外しつつ 2 倍サイズ混在と超縦長を検出する
  Given US Legal（612x1008pt）、縮小スキャン混在の 2 倍縦長ページ、および超縦長ページ（H/W >= 1.85）を含む PDF が存在する
  When  pdfukei を既定（--split-axis auto）で実行する
  Then  US Legal 単ページは誤分割されず、同ファイル内 2 倍サイズ整合ページと超縦長ページのみが上下候補として水平ノド判定される
```

## 受け入れ基準
- [x] `src/detector/mod.rs` に安全条件判定 `is_portrait_split_candidate(metrics, idx, config)`（大判 `short_side >= 680.0 && long_side >= 950.0`、同ファイル内 `(w, h/2)` または `(h/2, w)` の両辺 `±15%` 一致、超縦長 `h/w >= 1.85`、`split_axis == TopBottom` は無条件、`split_axis == LeftRight` は常に false）を実装する
- [x] `split_axis == Auto && no_visual` の場合は縦長自動分割を行わず、`split_axis == TopBottom && no_visual` の場合のみ比率判定で `SplitVerticalSpread(SplitReason::AspectRatioOnly)` とする
- [x] `src/detector/image.rs` / `src/detector/mod.rs` で転置バッファ `transpose_grayscale` に対して既存の `analyze_grayscale_gutter`・`analyze_grayscale_gutter_adaptive`・`analyze_grid_structure`・`find_adaptive_gutter_split`・`analyze_spread_halves_blankness_at` を呼び出し、重複 CV コードなしで上下判定（`SplitVerticalSpread` / `KeepTopOnly` / `KeepBottomOnly` / `top_half_blank` / `bottom_half_blank`）へ写像する
- [x] `analyze_writing_direction_vote` は転置前の元画像に対して実行し、縦書き冊子の書字方向判定を悪化させない
- [x] `analyze_document_with_cancel` の `needs_visual_spread` が、安全条件を満たす上下候補ページを含めて `hayro` PDF を確実にパースする
- [x] `src/cli.rs` に `--split-axis <auto|lr|tb>`（既定 `auto`）を追加し、`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期する
- [x] `splitter.rs` と `preview.rs` で `split_count` / `dropped_count` / `output_pages` が一致する（`load_analyze_parity`）
- [x] `--auto-rotate` 併用時に正立した縦長上下見開きが誤って 90° 回転されないことが統合テストで確認される

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs`:
  - A3 縦上下見開き（上白紙＋水平折り目跡＋下表紙）・A4 縦単ページ・A3 横左右見開き混在 PDF の既定実行および `--drop-blank` なし実行
  - `--split-axis tb`（A4 縦 2-up 検出）・`--split-axis lr`（縦長無効化）・`--split-axis auto --no-visual`（A3 縦単ページ保護）

### 統合テスト
- `tests/integration/integration_test.rs`:
  - 転置 CV による B4/A3 縦解答用紙グリッド保護・中央横断図表保護・適応水平ノド検出（±5%）・白紙片面自動削除
  - `--auto-rotate` 併用時に正立縦長上下見開き（縦書き冊子）が誤回転されないこと
  - `tests/guards/load_analyze_parity.rs` で上下自動検出ケースの `preview` / `splitter` 集計一致を検証

### 単体テスト
- `src/detector/mod.rs`:
  - 安全条件境界テスト（A4 `595×842` 除外、B5 `516×729` 除外、Letter `612×792` 除外、US Legal `612×1008` 除外、B4 `729×1032` 対象、A3 `842×1191` 対象、Tabloid `792×1224` 対象、2 倍サイズ整合 `±15%` 境界、小メモ除外、超縦長 `1.84` 除外 / `1.85` 対象、正方形 `ratio=1.0` 左右優先）
  - 転置 CV 結果の上下写像テスト（上半分白紙 → `KeepBottomOnly`、下半分白紙 → `KeepTopOnly`、両方有 → `SplitVerticalSpread`）
  - 書字方向投票が非転置画像で呼ばれ縦書きページが `VerticalRtl` のまま判定されること

## 実装アプローチ
- **Outside-In**: まず混在 PDF（A3 縦上下見開き＋A4 縦単ページ＋A3 横左右見開き）の失敗 E2E テストと安全条件境界テストを書き、次に転置 CV 連携と `needs_visual_spread`・`--split-axis` を実装する
- **Red-Green-Refactor**: `analyze_grayscale_gutter_in_band` や `analyze_grid_structure` 等の既存ロジックを複製せず、転置と結果写像の薄いアダプタに限定する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [2026-12-19-01-feat-top-bottom-split-core-and-cli.md](2026-12-19-01-feat-top-bottom-split-core-and-cli.md)（PBI-01）完了後に着手。
- テスタビリティ: 安全条件判定と転置 CV 写像は純粋関数として `hayro` なしでも単体テスト可能。
- 非機能要件: 既存 A4 縦・横長見開き PDF に対する性能劣化を最小化するため、転置バッファは上下候補ページに対してのみ確保する。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（上下自動検出は未実装）
grep -rn "needs_visual_spread\|analyze_writing_direction_vote\|analyze_grayscale_gutter_adaptive" src/detector/
```
確認済み事実:
- `src/detector/mod.rs` の `analyze_single_page` は `aspect_ratio < config.ratio` で即座に `KeepSingle` へ分岐している。
- `analyze_document_with_cancel` の `needs_visual_spread` が `false` になると `hayro_pdf` が `None` になり、全ページの視覚解析がスキップされる。
- `src/clean/orientation.rs` は `TextAxis` 優勢度で回転対象を判定する。

### 実装手順
1. `tests/e2e/e2e_cli.rs` に混在 PDF・`--split-axis auto|lr|tb`・`--no-visual` の失敗 E2E テストを追加する
2. `src/detector/mod.rs` に `is_portrait_split_candidate` とその単体境界テストを実装し、安全条件と `--no-visual` 分岐を組み込む
3. `analyze_single_page` で上下候補の転置バッファ生成・既存 CV 再利用・上下写像（`top_half_blank` / `bottom_half_blank` 含む）・非転置書字方向投票・`needs_visual_spread` 更新を実装する
4. `src/cli.rs` に `--split-axis` を追加し、`--auto-rotate` 併用テスト・`load_analyze_parity`・ドキュメント（`README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md`）を同期して `make ci` を通す

### 落とし穴
- **転置バッファの誤再利用**: `analyze_writing_direction_vote` へ転置画像を渡すと縦書き・横書きスコアが逆転する。必ず元（非転置）の `rendered_gray` を渡すこと。
- **US Legal の誤検出**: 長辺だけ `>= 950pt` にすると US Legal（`612×1008pt`）が引っかかるため、大判条件は必ず `short_side >= 680.0 && long_side >= 950.0` の両辺必須、超縦長は `>= 1.85` とすること。
- **`needs_visual_spread` の漏れ**: PBI-01 の手動オーバーライドに加え、安全条件を満たす上下候補ページが 1 枚でもあれば `needs_visual_spread = true` にすること。
- **左右/上下の写像取り違い**: 転置では `x' = y` のため「転置左 = 元上」「転置右 = 元下」。`KeepLeftOnly` → `KeepTopOnly`、`KeepRightOnly` → `KeepBottomOnly` の向きをテストで固定すること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` が全緑で通る
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
