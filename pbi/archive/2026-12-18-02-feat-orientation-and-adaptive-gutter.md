# PBI: ページ向き自動統一・手動回転指定と適応ノド位置分割

## ユーザーストーリー
縦横混在やノド位置が中央からズレたスキャン PDF を扱う利用者として、見開き判定の前段階でページ向き（90°/270° 混在および手動指定）を揃え、ノドの暗い谷に合わせて分割位置を自動微調整したい、なぜなら表紙や一部ページが横倒しのまま誤判定されたり、ノドずれスキャンで反対ページの文字が切れたりするのを防ぐためだから

## 優先度
- 順位: 02 / 07
- RICEスコア: 6.3（Reach=7 / Impact=2 / Confidence=0.90 / Effort=2）
- 根拠: 見開き分割の土台（Step 1〜2）を完成させるスライスであり、後続の Layer 1 幾何清書（PBI-03）の前に正確な分割結果と正規化向きを供給する

## ビジネス価値
- 90°/270° 向きが混在したスキャン PDF やノドが数%左右に偏ったコピー PDF でも、手作業での前処理なしに正しい順序・位置で分割できる
- 測定方法: 混在向きおよびオフセットノドを含む合成 PDF に対し、`--auto-rotate` / `--rotate-pages` / `--adaptive-gutter` 適用後の出力 `CropBox` と表示アスペクト比が期待値に一致すること

## BDD受け入れシナリオ

```gherkin
Scenario: 90度混在ページの向きを揃えてから見開き分割できる
  Given ほとんどが横向き見開きだが 2 ページ目だけ 90 度横倒し（縦長表示）になった PDF がある
  When  --auto-rotate を指定して分割を実行する
  Then  2 ページ目の /Rotate が多数派の向きに合わせて補正された上で見開き分割される
  And   画像ストリームは一切再圧縮されない

Scenario: 手動の回転指定と適応ノド位置分割を併用できる
  Given ノドの白い谷が中心から左へ 3% ズレており、1 ページ目をさらに 180 度回転したい見開き PDF がある
  When  --rotate-pages 1:180 --adaptive-gutter を指定して分割を実行する
  Then  1 ページ目は元の /Rotate に 180 度加算された上で、中央 ±5% 範囲から検出された実際のノド谷で左右に分割される

Scenario: 不正な回転指定や 0 ページ指定を拒否する
  Given 任意の入力 PDF がある
  When  --rotate-pages 0:90 または --rotate-pages 1:45 を指定して CLI を実行する
  Then  入力 PDF を変更せず、0 ページまたは 90 の倍数でない回転角を示すエラーを返して終了する
```

## 受け入れ基準
- [x] `src/clean/mod.rs`（`CleanOptions` 骨格とバリデーション）および `src/clean/orientation.rs` が実装され、`--auto-rotate` で多数派表示向きと `src/detector/direction.rs` 行スコアに基づき 90°/270° 混在ページのみ自動正規化される（180° 自動反転は行わない）
- [x] `--rotate-pages <P:DEG,...>` で 1-based 入力ページの既存 `/Rotate` へ 90 の倍数の時計回り追加回転（`new_rot = (orig_rot + deg) mod 360`、負角含む）を適用でき、手動指定が `--auto-rotate` より優先される（0 ページ・非 90 倍数・重複衝突は明示エラー）
- [x] `src/geometry.rs` に `PdfRect::split_visual_left_right_at` が追加され、`/Rotate` 0/90/180/270 全 4 方向で任意分割比と `overlap` が正しく計算される
- [x] `src/detector/image.rs` に `find_adaptive_gutter_split` が追加され、`--adaptive-gutter` 有効時のみ中央 ±5%（`0.45..0.55`）から最小分散ノド位置を採用する（無効時は従来の 0.50 固定）
- [x] オプション未指定時は従来出力とバイト完全一致を維持する（`tests/architecture_guard.rs` I1 維持）
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI `--auto-rotate`・`--rotate-pages`・`--adaptive-gutter` の正常系および `--rotate-pages 0:90` / `1:45` / 重複ページ指定のエラー検証テストを `tests/e2e_cli.rs` に追加する。

### 統合テスト
- 1 ページだけ `/Rotate` が 90° ズレた見開き PDF、および中心から 3% オフセットしたノドを持つ合成 PDF に対する分割結果を検証する（全 4 `/Rotate` パターンで元コンテンツ・画像ストリーム不変も検証）。

### 単体テスト
- `PdfRect::split_visual_left_right_at` の 0/90/180/270 × 非ゼロ原点 `CropBox` × `overlap` 境界テスト。
- `find_adaptive_gutter_split` の ±5% 範囲外無視・最小分散列選択・フォールバック（`None`）テスト。
- `parse_rotate_pages` および `CleanOptions::validate()` の正常/異常境界テスト。

## 実装アプローチ
- **Outside-In**: まず CLI E2E テスト（`--rotate-pages` と `--adaptive-gutter` の期待出力・エラー）を失敗状態で書き、次に `geometry.rs`・`detector/image.rs`・`clean/orientation.rs` を単体 TDD で実装して接続する
- **Red-Green-Refactor**: `--rotate-pages` パーサと `/Rotate` 計算の重複が出たら共通ヘルパへ整理する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-01（スパイク）完了後に着手。詳細設計 `docs/superpowers/specs/2026-12-18-scan-cleanup-speculative-detailed-design.md` Section 2.1, 2.4, 4.1, 5.1 を参照
- テスタビリティ: 向き判定と適応ノド検出はすべてメモリ上の合成 PDF および合成グレースケール配列で決定論的にテストできる
- 非機能要件: 外部ライブラリ追加なし・無劣化クロップ維持

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "split_visual_left_right\|analyze_writing_direction_vote\|analyze_grayscale_gutter" src/
```
確認済み事実: `src/geometry.rs` に `split_visual_left_right`、`src/detector/image.rs` に `analyze_grayscale_gutter`（現在 ±2% の固定帯のみ探索）、`src/splitter.rs` の `load_and_analyze` に `analyze_document` 呼び出し前段のページ情報構築がある。`--auto-rotate` と `--rotate-pages` は必ず `analyze_document` の前段で `page_infos` と `metrics` を更新してから渡すこと。

### 実装手順
1. `tests/e2e_cli.rs` に `--auto-rotate` / `--rotate-pages` / `--adaptive-gutter` の失敗 E2E テストを追加する
2. `src/geometry.rs` に `split_visual_left_right_at` を TDD で追加し、既存 `split_visual_left_right` を委譲実装にする
3. `src/detector/image.rs` に `find_adaptive_gutter_split` を TDD で追加し、`src/detector/mod.rs` と `src/splitter.rs` へ接続する
4. `src/clean/mod.rs` / `src/clean/orientation.rs` / `src/error.rs` / `src/cli.rs` を実装し、`load_and_analyze` 前段の回転正規化を接続する
5. `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し `make ci` を実行する

### 落とし穴
- `load_and_analyze` でページの `/Rotate` を変更したのに `ResolvedPageInfo.rotation` や `PageMetrics.{display_width, display_height}` を更新し忘れると、見開きアスペクト比判定が古い向きのまま走る。必ず同期更新すること
- `--rotate-pages` は元の `/Rotate` への時計回り追加回転（`new_rot = (orig_rot + deg).rem_euclid(360)`）として統一すること（プレビューの左右 90° 回転ボタンや `/Rotate 270` ページの追加回転と直感的に一致する）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci`（`fmt` / `clippy -D warnings` / 全テスト / `cli_help_parity` / `docs_site` / `architecture_guard` / E2E）が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み

## 実施記録
- `src/clean/mod.rs`・`src/clean/orientation.rs`・`src/geometry.rs`（`split_visual_left_right_at`）・`src/detector/image.rs`（`find_adaptive_gutter_split`, `analyze_grayscale_gutter_adaptive`）・`src/detector/mod.rs`・`src/splitter.rs`・`src/preview.rs`・`src/cli.rs`・`src/error.rs`・`gui/src-tauri/src/main.rs`（`format_gui_error` 網羅）を実装。
- E2E テスト（`tests/e2e_cli.rs` 22 件）・結合テスト（`tests/integration_test.rs` 15 件、全 4 `/Rotate` 無劣化検証＋決定性維持＋手動優先）・単体テストで全 BDD シナリオをカバー。
- `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`RUSTC_WRAPPER="" make ci` を全通過させてアーカイブ済み。
