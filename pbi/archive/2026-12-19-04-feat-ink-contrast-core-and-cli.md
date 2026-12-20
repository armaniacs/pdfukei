# PBI: 薄いスキャン文字の濃度補正コア・CLI（`--darken-ink` / `--ink-strength`、ページ別自動推定）

## ユーザーストーリー
150 dpi 前後の灰色がかったスキャン PDF（過去問など）を読む利用者として、CLI のオプションひとつで文字のコントラストを上げて読みやすい PDF を得たい、なぜなら元 PDF は文字が薄く、現状の `--whiten` では背景しか白くならず、読みにくさが解消されないから

## 優先度
- 順位: 01 / 02
- RICEスコア: 6.4（Reach=8 / Impact=3 / Confidence=0.8 / Effort=3）
- 根拠: 実 PDF（`shakai-mondai (6).pdf`、A3 横 12 ページ）で文字が薄いという実害が確認できている。後続の GUI（PBI-05）が依存するコア・CLI・JSON 契約を単独で完結して届ける（I5 / I6 CLI-first 遵守）

## ビジネス価値
- 文字の濃さがページごとに違うスキャンでも、一括で読みやすい濃さに揃えられる
- 既定オフのため、`--whiten` を含む既存の出力と無劣化分割の既定動作は変わらない
- 測定方法: 合成ページの輝度アサート、色相保存テスト、濃いページの非破壊テスト、既存 Layer 2 の出力バイト列不変テスト、`make ci` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: 薄い文字のページが指定の強さで濃くなる
  Given 背景が輝度 245、文字の輝度が 140 前後の合成スキャン PDF が存在する
  When  pdfukei を --darken-ink --ink-strength 1.0 付きで実行する
  Then  出力ページの文字（暗部 5 パーセンタイル）の輝度が 60 以下になる
  And   背景の輝度は 250 以上のまま保たれる

Scenario: 元から濃いページと色付き文字は壊れない
  Given 文字の輝度が 20 前後の濃いページと、赤い文字を含むページが存在する
  When  pdfukei を --darken-ink --ink-strength 1.0 付きで実行する
  Then  濃いページの文字輝度の変化は 2 段階以内に収まる
  And   赤い文字の色相は元から 5 度以内に保たれる

Scenario: オプションを付けない実行は従来と完全に同じ出力になる
  Given 既存の --whiten 付き実行の出力バイト列が記録されている
  When  --darken-ink を付けずに同じ実行をする
  Then  出力バイト列は記録と一致する

Scenario: 範囲外の強さは即時エラーになり、推定結果は JSON で確認できる
  Given 入力 PDF が存在する
  When  --ink-strength 1.5 を指定して実行する
  Then  出力ファイルを生成せずに範囲エラーで終了する
  And   --dry-run --format json では clean.pages[] に推定した黒点と適用有無が出力される
```

## 受け入れ基準
- [x] `src/clean/mod.rs` の `CleanOptions` に `darken_ink: bool`（既定 false）と `ink_strength: f64`（既定 0.5、範囲 0.0..=1.0、範囲外は新エラー `InvalidInkStrength`）を追加し、`validate()`・`is_layer2_enabled()`・`page_needs_layer2_without_dewarp()` を更新する。`fingerprint()` の網羅分解に両フィールドを加える（投機キャッシュ誤ヒット防止）
- [x] `src/clean/enhance.rs` に、`--whiten` と同じ照明正規化後の解析画像からページごとの黒点を推定する純粋関数と、輝度のみに掛けるトーンカーブ（強さ 0 は恒等）を追加する。既存の照明推定は再実装せず共有する
- [x] 色相を保つ: RGB ページは輝度成分だけを補正し、彩度比を維持する。グレーページは `/DeviceGray` のまま出力する
- [x] 黒点が十分低いページは補正量がほぼ 0 になり、文字が潰れない（輝度 20 のページで変化 2 段階以内）
- [x] `--clean-mode auto|gray|mono` のすべてで動作する。`mono` では二値化の前段に適用する
- [x] `--no-clean-pages` と `--clean-mode-pages P:off` のページでは適用しない。`--redact-hidden`・`--rotate-pages`・`--ocr`・`--dewarp` と併用できる
- [x] `src/cli.rs` に `--darken-ink` と `--ink-strength <FLOAT>` を追加し、`build_split_options` を経由する GUI 側の変換パリティを壊さない
- [x] `--dry-run --format json` の `clean.pages[]` に `ink_black_point`（推定した黒点、0..=255）と `ink_applied`（bool）を追加する（既存キーは不変）
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新し、`tests/guards/{cli_help_parity,docs_site}.rs` を通して `make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs`:
  - 合成の薄いスキャン PDF に `--darken-ink --ink-strength 1.0` を適用し、出力ページを再レンダリングして文字 5 パーセンタイル輝度 60 以下・背景 250 以上を確認
  - `--ink-strength` 範囲外（-0.1 / 1.5 / NaN）の即時エラーと、出力ファイルが作られないこと
  - `--dry-run --format json` の `clean.pages[]` に `ink_black_point` / `ink_applied` があり、既存キーが不変であること

### 統合テスト
- `tests/integration/clean_ink.rs`（新規）: 濃いページの非破壊、赤字の色相保存、`mono` / `gray` / `auto` の各モード、`--clean-mode-pages P:off` と `--no-clean-pages` のスキップ
- `tests/guards/load_analyze_parity.rs` と既存の `--whiten` 出力バイト列ピン: `--darken-ink` 未指定時に出力が変わらないこと

### 単体テスト
- `src/clean/enhance.rs`: 黒点推定（合成ヒストグラム）、トーンカーブの恒等性（強さ 0）、単調性、端点（0 と 255 を動かさない）、色相保存
- `src/clean/mod.rs`: `InvalidInkStrength` の境界、`fingerprint()` が `darken_ink` / `ink_strength` で必ず変化すること

## 実装アプローチ
- **Outside-In**: まず `tests/e2e/e2e_cli.rs` に合成薄スキャンの失敗テストを書き、次に `enhance.rs` の推定とトーンカーブを単体テストで縦に通す
- **Red-Green-Refactor**: 照明推定・JPEG 再エンコード・ページ別スキップは既存コードを再利用し、新規ロジックは推定とトーンカーブに限定する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。
- テスタビリティ: 黒点推定とトーンカーブは画素バッファ上の純粋関数として `hayro` なしで単体テストできる。
- 非機能要件: I3（ピュア Rust）を守る。補正は再エンコードを伴うため無劣化分割の既定動作には影響させない（オプトイン）。

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "whiten_strength\|is_layer2_enabled\|page_needs_layer2_without_dewarp" src/ tests/
```
確認済み事実:
- `CleanOptions` は `src/clean/mod.rs`、Layer 2 の照明推定とページ再エンコードは `src/clean/enhance.rs` にある。
- `CleanOptions::fingerprint()` は全フィールド網羅分解で、新規フィールドの追加漏れはコンパイルエラーになる。
- `dewarp_status` などの `clean.pages[]` 出力は `src/clean/mod.rs` / `compose.rs` が組み立てる。

### 実装手順
1. `tests/e2e/e2e_cli.rs` に合成の薄スキャン PDF と失敗テスト、`enhance.rs` に黒点推定・トーンカーブの単体テストを追加する
2. `CleanOptions` と `InvalidInkStrength`、`validate()`・`fingerprint()`・Layer 2 有効判定を更新する
3. `enhance.rs` に推定とトーンカーブを実装し、照明正規化後の画像へ組み込む（輝度のみ補正）
4. `src/cli.rs`・JSON 出力・ドキュメントを更新し、`make ci` を通す

### 落とし穴
- **黒点の取り違え**: 照明正規化前の画像から推定すると、周辺減光で黒点が背景側に引きずられる。必ず正規化後の画像を使うこと。
- **既存出力の変化**: `darken_ink` が false のとき、トーンカーブの経路を一切通さないこと（恒等変換でも丸めで 1 段階ずれうる）。
- **潰れ**: 黒点が十分低いページに補正を掛けると文字が太って潰れる。補正量は黒点から決め、下限しきい値で打ち切ること。
- **色相の崩れ**: RGB の各チャンネルに同じカーブを掛けると彩度が変わる。輝度だけを補正して彩度比を保つこと。
- **`docs_site.rs` の日英一致**: `docs/cli.html` と `docs/en/cli.html` のオプション表を完全一致させること。

## Definition of Done
- [x] 全 BDD シナリオが E2E / 統合 / 単体テストとして実装されパスする
- [x] `make ci` が全緑で通る
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了
