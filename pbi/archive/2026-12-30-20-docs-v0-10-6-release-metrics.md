# PBI: `v0.10.4`〜`v0.10.6` 定量ベンチマーク記録と性能ページを更新する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: PBI 19

## ユーザーストーリー
`pdfukei` の利用者・コントリビュータとして、`v0.10.4`・`v0.10.5`・`v0.10.6` の実測による速度・ピーク RSS・出力品質・バイナリサイズの比較結果を公開ドキュメントで確認したい、なぜなら各最適化が定量的に裏付けられ、将来の性能退行を継続的に追跡できるから

## ビジネス価値
- PBI 17・18・19 の累積効果を同一条件（同一マシン・同一データセット・同一ビルド構成）で実測し、再現可能な JSON と Markdown レポートおよび日英性能ページとして残す。
- 測定方法: `scripts/benchmark-ocr-release.py` による JSON/Markdown 生成、`--super-res` 比較と埋め込み画像ストリーム SHA-256 完全一致確認、`tests/guards/docs_site.rs`（`make ci`）による日英構造一致検証。

## BDD受け入れシナリオ

```gherkin
Scenario: 同一条件の v0.10.4 / v0.10.5 / v0.10.6 計測結果が記録される
  Given PBI 17〜19 が反映されたリリースビルド候補バイナリと合成多ページ PDF データセットがある
  When scripts/benchmark-ocr-release.py と --super-res 比較ベンチを実行する
  Then docs/release-metrics/v0.10.6.md と v0.10.6.json に速度・ピーク RSS・行数・平均信頼度・バイナリサイズが記録される
  And v0.10.5 と v0.10.6 の --super-res 埋め込み画像ストリーム SHA-256 が完全一致する

Scenario: 日英の性能ページとリリース指標目次が対称に更新される
  Given docs/release-metrics/v0.10.6.md が作成されている
  When docs/release-metrics/README.md・docs/ocr-performance.html・docs/en/ocr-performance.html を更新して make ci を実行する
  Then tests/guards/docs_site.rs の日英構造パリティ検査がエラーなく通過する
  And 不採用案と計測限界（合成 PDF・Apple Intelligence stub モード）が明記されている
```

## 受け入れ基準
- [x] `docs/release-metrics/v0.10.6.json` および `docs/release-metrics/v0.10.6.md` が作成され、`v0.10.4` / `v0.10.5` / `v0.10.6` の split / OCR / `--super-res` / バイナリサイズ / 出力一致結果が記録されている
- [x] `v0.10.5` と `v0.10.6` の `--super-res` 出力埋め込み画像ストリーム SHA-256 完全一致が確認・記録されている
- [x] `docs/release-metrics/README.md` に `v0.10.6` のエントリが追加されている
- [x] `docs/ocr-performance.html` と `docs/en/ocr-performance.html` が対称に更新されている（`v0.10.5` + `v0.10.6` タイムライン、`#tradeoffs`、`#tracking` リンク）
- [x] `CHANGELOG.md` の `[Unreleased]` および台帳の `ラウンド完了記録` が更新されている
- [x] `make ci`（`docs_site.rs` を含む）が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 3 バージョン実バイナリ（`v0.10.4` / `v0.10.5` / `v0.10.6` 候補）での OCR・`--super-res` 比較実測と出力一致検証

### 統合テスト
- `tests/guards/docs_site.rs`: 日英 HTML（`docs/ocr-performance.html` と `docs/en/ocr-performance.html`）の構造パリティ・リンク検査

### 単体テスト
- 既存全テストが `make ci` で退行なくパスすることを確認する

## 実装アプローチ
- **Outside-In**: まず実バイナリ 3 種の計測を実行して出力品質一致と退行なしを確認し、その結果を `docs/release-metrics/v0.10.6.{md,json}`・`README.md`・日英性能ページへ反映してから `make ci`（`docs_site.rs`）で検証する
- **Red-Green-Refactor**: 既存 `docs/release-metrics/v0.10.1.md` のフォーマットに揃え、日英の HTML 構造差をゼロにする
- **リファクタリング**: 過去の `docs/release-metrics/` レコードは履歴として一切書き換えない

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 19（最終コード反映後の実測が必要）
- テスタビリティ: `benchmark-ocr-release.py` の JSON 出力と `docs_site.rs` ガードで機械的に検証する
- 非機能要件: もし `v0.10.6` 候補が `v0.10.5` に対して予期せぬ速度・RSS 退行や出力不一致を示した場合は、記録を進めず直ちに再計画へ戻す。

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
ls -la docs/release-metrics/ docs/ocr-performance.html docs/en/ocr-performance.html
```
確認結果:
- `docs/release-metrics/` には `v0.10.1.{md,json}` までが収録されており、`v0.10.6.{md,json}` は**未作成**。
- `docs/ocr-performance.html` と `docs/en/ocr-performance.html` は `2026-12-26` 更新時点のまま、`v0.10.5` / `v0.10.6` は**未反映**。

### 実装手順
1. `v0.10.6` 候補の CLI / GUI リリースバイナリを `$SCRATCH/profile-targets/v0.10.6-cand` へ `--locked --offline` でビルドする
2. `scripts/benchmark-ocr-release.py`（`--repeat 3 --ocr-arg=--direction --ocr-arg=ltr --ground-truth $SCRATCH/dataset/gt`）で `v0.10.4` / `v0.10.5` / `v0.10.6` を `synth_single_dense.pdf`・`synth_spread_16p.pdf`・`synth_large_32p.pdf` に対して計測し、`docs/release-metrics/v0.10.6.{md,json}` を出力する
3. `--super-res` 比較（`synth_single_dense.pdf` `--repeat 3` で default / `--no-protect-figures` / `--darken-ink --enhance-text`、`synth_spread_16p.pdf` `--repeat 2`）と埋め込み画像ストリーム SHA-256 完全一致確認を実施し、バイナリサイズ・不採用案・注記とともに `docs/release-metrics/v0.10.6.md` へ追記する
4. `docs/release-metrics/README.md`、`docs/ocr-performance.html`、`docs/en/ocr-performance.html` を対称に更新する
5. `CHANGELOG.md` 更新、本 PBI を `DONE` として `pbi/archive/` へ移動、台帳の `ラウンド完了記録` を更新する
6. `RUSTC_WRAPPER="" make ci` を実行して `docs_site.rs` を含む全件パスを確認する

### 落とし穴
- `v0.10.4` / `v0.10.5` の Stage 1 バイナリをそのまま再利用し、すべて同一マシン・同一 stub モード条件で比較すること
- `docs/ocr-performance.html` と `docs/en/ocr-performance.html` のタグ構成・`id` アンカー・リンク数を完全に揃えないと `docs_site.rs` が失敗する
- 過去の `docs/release-metrics/v0.9.*`・`v0.10.0`・`v0.10.1` は変更しない

## Definition of Done
- [x] 全BDDシナリオが検証済み（実バイナリ比較計測・SHA-256 一致・`docs_site.rs` 通過）
- [x] `make ci` が全件パスする
- [x] `CHANGELOG.md`・`README.md`（`docs/release-metrics/`）・日英性能ページ更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
