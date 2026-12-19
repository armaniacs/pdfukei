# PBI: 上下 2 分割コア幾何・型拡張・手動上下分割 CLI（片面保持・隠れ側除去対応）

## ユーザーストーリー
上綴じ冊子や縦長 2-up プリントの PDF を扱う利用者として、CLI から指定ページ（`/Rotate` 0/90/180/270 を含む）を無劣化で上下 2 分割、または上半分／下半分のみ出力したい、なぜなら既存の左右分割だけでは上下配置のページを正しく切り出せず、別ツールでの再圧縮や手作業トリムが発生してしまうから

## 優先度
- 順位: 01 / 03
- RICEスコア: 7.6（Reach=8 / Impact=3 / Confidence=0.95 / Effort=3）
- 根拠: 後続の自動検出（PBI-02）および GUI（PBI-03）が依存する `SplitAxis`・幾何計算・型・CLI/JSON 契約・無劣化クロップ分割を単独で完結して届ける（I5 / I6 CLI-first パリティ遵守）

## ビジネス価値
- 自動検出を待たずとも、任意の上下配置ページ（回転ページ・非対称ノド・片面保持・隠れ側除去を含む）を画質劣化ゼロで分割できる
- 測定方法: `/Rotate` 0/90/180/270 の `-90°` 恒等式テスト、無劣化コンテンツストリーム共有ガード、CLI E2E（上下分割・出力順・片面保持・隠れ側除去・競合/0 ページエラー・JSON 契約）、`make ci` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 回転付き縦長ページを指定して無劣化で上下 2 分割できる
  Given /Rotate 90 を持つ縦長見開き PDF（表示 842x1190pt）が存在する
  When  pdfukei を --split-tb-pages 1 --vertical-order btt --overlap 0.02 付きで実行する
  Then  再圧縮せず CropBox 書き換えのみで 2 ページ（表示下半分 -> 表示上半分、中央に 2% 重なり）が出力される
  And   --vertical-order 省略時は上半分 -> 下半分の順で出力される

Scenario: 上のみ・下のみ出力で隠れ側画像データを除去できる
  Given 画像がページ全体に描画された縦長 PDF が存在する
  When  pdfukei を --bottom-pages 1 --redact-hidden 付きで実行する
  Then  出力 PDF は表示下半分のみの 1 ページになり、隠れた上半分領域の画像データが PDF から除去される
  And   --dry-run --format json の action が "bottom" で split_axis が "tb" になる

Scenario: 重複・0 ページの手動指定は即時エラーで拒否される
  Given 入力 PDF が存在する
  When  同一ページを --split-pages 2 と --split-tb-pages 2 で同時指定（または --left-pages 2 と --top-pages 2、あるいは 0 ページ指定）して実行する
  Then  出力ファイルを生成せずにページ競合または 0 ページ番号エラーで終了する
```

## 受け入れ基準
- [ ] `src/geometry.rs` に `SplitAxis::{LeftRight, TopBottom}` と `PdfRect::split_visual_top_bottom` / `PdfRect::split_visual_top_bottom_at` を追加し、全 4 回転（0/90/180/270）および非ゼロ原点・非対称 `split_frac`・`overlap`・`NaN` フォールバック・クランプで恒等式 `split_visual_top_bottom_at(rot, f, ov) == split_visual_left_right_at(rot - 90°, f, ov)` を満たす
- [ ] `src/detector/mod.rs` に `SplitAxisMode::{Auto, LeftRight, TopBottom}`・`VerticalOrder::{TopToBottom, BottomToTop}` を追加し、`PageOverride`（`ForceSplitTopBottom` / `ForceTopOnly` / `ForceBottomOnly`）と `SplitDecision`（`SplitVerticalSpread` / `KeepTopOnly` / `KeepBottomOnly`）を拡張する。既存の左右 5 バリアントの `format_log()`・`action_code()`・`action_label()`・`reason_code()`・`reason_text()` は 1 文字も変更しない
- [ ] `src/detector/image.rs` に `transpose_grayscale(gray, width, height)` を追加し、`--adaptive-gutter` と手動上下オーバーライドの組み合わせで転置画像から水平ノド `split_frac` を取得できるようにする
- [ ] `src/splitter.rs` の `SplitOptions`（`split_axis`, `vertical_order`）および `fingerprint()` の網羅分解・`plan_output_pages`（`ttb` / `btt` 順序・`KeepTopOnly` / `KeepBottomOnly` の `RedactPageTarget` 生成）・`split_count` / `dropped_count` 集計を更新する
- [ ] `src/preview.rs` の `PageInspection` / `PageInspectionDto` に `top_half_blank`・`bottom_half_blank`・`split_axis`・`split_frac` を後方互換で追加し、`load_analyze_parity` を維持する
- [ ] `src/cli.rs` に `--vertical-order <ttb|btt>`・`--split-tb-pages`・`--top-pages`・`--bottom-pages` を追加し、全 8 ページオーバーライド間の `ConflictingPageOverride` と `ZeroPageNumber` 検証を実装する
- [ ] `tests/guards/{architecture_guard,decision_display_parity,cli_help_parity,docs_site,load_analyze_parity}.rs` を同期し、`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新して `make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs`:
  - `--split-tb-pages` と `--vertical-order ttb` / `btt` および `--overlap` の出力ページ数・CropBox・コンテンツストリーム共有確認
  - `--top-pages` / `--bottom-pages` + `--redact-hidden` の隠れ側画像データ除去確認
  - `--dry-run --format json` の `action`（`"split_tb"`, `"top"`, `"bottom"`）・`split_axis`（`"tb"`）・`split_frac`・既存キー不変確認
  - `--split-pages` と `--split-tb-pages`、`--left-pages` と `--top-pages` 等の競合エラーおよび 0 ページ番号エラー確認

### 統合テスト
- `tests/integration/integration_test.rs`: `/Rotate 90` の上下分割・`--adaptive-gutter` との連携・`plan_output_pages` の `ttb` / `btt` 順序と `dropped_count` / `split_count` 検証
- `tests/integration/redact_hidden.rs`: `KeepTopOnly` / `KeepBottomOnly` で隠れ側ピクセルが除去され可視側が保持されることを検証
- `tests/guards/architecture_guard.rs`: `cli_flags_cover_every_page_override_action` と無劣化ストリーム共有ガードに上下分割ケースを追加
- `tests/guards/decision_display_parity.rs`: 既存左右ゴールデン値を不変のまま残し、上下 3 バリアント（計 7 ケース）の `format_log`・`reason_code`・`reason_text` を固定

### 単体テスト
- `src/geometry.rs`: 4 回転（0/90/180/270）× 非ゼロ原点 × 非対称 `split_frac` × `overlap` での `-90°` 恒等式、`NaN`・境界クランプ検証
- `src/detector/image.rs`: `transpose_grayscale` の寸法・要素位置・往復恒等性テスト（非正方バッファ含む）
- `src/cli.rs`: 新規フラグのパース・全 8 オーバーライド競合・0 ページ拒否の単体テスト
- `src/splitter.rs`: `SplitOptions::fingerprint()` が `vertical_order`・`split_axis`・新 `PageOverride` の変更で必ず変化することを検証

## 実装アプローチ
- **Outside-In**: まず `tests/e2e/e2e_cli.rs` と `tests/guards/decision_display_parity.rs` に失敗テストを書き、次に `src/geometry.rs`・`src/detector/`・`src/splitter.rs`・`src/preview.rs`・`src/cli.rs` の単体テストと実装を縦スライスで通す
- **Red-Green-Refactor**: 既存左右バリアントと重複する矩形計算やログ整形を増やさず、`SplitAxis`・`transpose_grayscale`・既存 `RedactPageTarget` を再利用する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（本ラウンド先頭 PBI）。
- テスタビリティ: 幾何計算・転置・CLI パース・プランニングはすべてメモリ上および純粋関数で高速にテスト可能。
- 非機能要件: I1（無劣化 CropBox）・I2（`/Rotate` 正確性）・I3（ピュア Rust）・既存左右 JSON/ログ後方互換を厳守する。

## 実装者向け注記

### 現状コードの確認
```bash
# フェーズ0確認済み（上下分割は未実装）
grep -rn "split_visual_left_right_at\|PageOverride\|ConflictingPageOverride\|cli_flags_cover_every_page_override_action" src/ tests/
```
確認済み事実:
- `src/geometry.rs` に `PdfRect::split_visual_left_right_at` がある。
- `src/splitter.rs` の `SplitOptions::fingerprint()` は全フィールド網羅分解を採用しており、新規フィールド追加時はコンパイルエラーで漏れを検出する。
- `src/splitter.rs` の `plan_output_pages` が `splitter.rs` と `preview.rs` の双方から共有されている。
- `src/redact/mod.rs` の `RedactPageTarget` は `original_box` / `kept_box` の矩形ベースであり、上下片面でもそのまま再利用できる。

### 実装手順
1. `tests/e2e/e2e_cli.rs` に手動上下分割・`--vertical-order`・`--top-pages` / `--bottom-pages` + `--redact-hidden`・競合エラーの失敗 E2E テストを追加し、`tests/guards/decision_display_parity.rs` に上下 7 ケースの期待値を追加する
2. `src/geometry.rs` に `SplitAxis` と `split_visual_top_bottom` / `split_visual_top_bottom_at` を実装し、`-90°` 恒等式テストをグリーンにする
3. `src/detector/mod.rs`・`src/detector/image.rs` に新 enum・新バリアント・`transpose_grayscale`・手動上下 `adaptive_gutter` 連携（`needs_visual_spread` 含む）を実装する
4. `src/splitter.rs`・`src/preview.rs`・`src/cli.rs` を更新し、ガードテスト（`architecture_guard`, `cli_help_parity`, `docs_site`, `load_analyze_parity`）とドキュメント（`README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md`）を同期して `make ci` を通す

### 落とし穴
- **`/Rotate` 90°/270° の座標反転**: 手計算で誤りやすいため、必ず `split_visual_top_bottom_at(rot, f, ov) == split_visual_left_right_at(rot - 90°, f, ov)` の恒等式テストを最初に書くこと。
- **`SplitOptions::fingerprint()` の漏れ**: `vertical_order`・`split_axis`・新 `PageOverride::as_code()` をすべて指紋に含めること（投機キャッシュ誤ヒット防止）。
- **既存左右ゴールデン出力の破壊**: `tests/guards/decision_display_parity.rs` の既存 17 ケースは 1 文字も変更しないこと。
- **`needs_visual_spread` の判定漏れ**: `adaptive_gutter == true` で手動上下オーバーライドが指定されたとき `hayro` PDF が読み込まれないバグを避けること。
- **`docs_site.rs` の日英一致**: `docs/cli.html` と `docs/en/cli.html` のオプション表・`id` 属性・`<pre class="cmd-block">` を完全一致させること。

## Definition of Done
- [ ] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [ ] `make ci` が全緑で通る
- [ ] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
- [ ] コードレビュー・リファクタリング完了
