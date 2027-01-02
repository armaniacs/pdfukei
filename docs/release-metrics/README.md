# リリース間の OCR 性能記録

リリースごとに OCR の速度と精度を同じ条件で測り、過去バージョンと比較できるようにするための記録場所です。

## 残すもの

各リリースで、次の 1 ファイルを追加します（例: `v0.9.7.md`）。

- 計測したバイナリ（バージョンと SHA-256）
- 固定データセット（ファイル名と SHA-256。正解テキストがあればその所在も）
- 実行環境（OS・CPU・メモリ・`release` ビルドであること）
- OCR なし（分割のみ）と OCR 有効の実行時間・ピーク RSS（中央値・最小・最大と各回の値は JSON 側）
- OCR のエンジン / モデル / モデル取得元、ページ数、行数、平均信頼度
- 正解テキストがあるデータセットの CER（文字誤り率）
- 前回リリースとの比較（速度倍率と増減）

生の数値は `--json-out` で同じディレクトリに保存すると、後から再集計できます。

## 計測方法

`scripts/benchmark-ocr-release.py` を使います。標準ライブラリだけで動き、計測対象バイナリはそのまま起動します。

```bash
# 前回リリースと今回リリースの release バイナリを用意する
# 例: タグからビルドする
git worktree add --detach /tmp/pdfukei-v0.9.6 v0.9.6
(cd /tmp/pdfukei-v0.9.6 && cargo build --release --locked -p pdfukei)
cargo build --release --locked -p pdfukei

# 同じ固定 PDF を両方で計測する（最初の --binary が比較の基準）
python3 scripts/benchmark-ocr-release.py \
  --binary 0.9.6=/tmp/pdfukei-v0.9.6/target/release/pdfukei \
  --binary 0.9.7=target/release/pdfukei \
  --repeat 3 \
  --out docs/release-metrics/v0.9.7.md \
  --json-out docs/release-metrics/v0.9.7.json \
  /path/to/fixed-samples/*.pdf
```

- 各構成で 1 回ウォームアップ（モデルのディスクキャッシュ読み込み・ページキャッシュ温め）を捨ててから `--repeat` 回を計測します。
- 計測は実際に一時ファイルへ出力するコマンド（`-q` 付き）で行い、分割のみと `--ocr` 有効の差を「OCR の追加時間」として記録します。
- `--ocr` を付けるだけでエンジンは指定しないため、**リリースの既定エンジンの変化（例: v0.9.5 の pp-ocrv6 → v0.9.6 の orono-tiny）を含む利用者体感の比較**になります。
- 特定エンジンだけを固定して比較したい場合は、すべての `--binary` に同じ引数を渡します。
  ```bash
  --ocr-arg=--ocr-engine --ocr-arg=pp-ocrv6 --ocr-arg=--ocr-model --ocr-arg=medium
  ```
- 正解テキストがある場合は `--ground-truth DIR` を指定します。`DIR/<pdf-stem>.txt` か `DIR/<pdf-stem>/*.txt` を読みます。CER は空白・改行を除いた Unicode 文字単位のレーベンシュタイン距離 / 正解文字数です。
- v0.9.5 には `--ocr-report` がないため、スクリプトは OCR の要約を `--dry-run --format json` から取得します。

## データセット

比較可能性を保つため、一度決めた PDF と正解テキストはリリースごとに変えません。ファイル名だけでなく SHA-256 を記録に残します。

- 実スキャン（`shakai.pdf` / `kokugo.pdf` など）は個人情報や著作権を含み得るので、リポジトリにコミットせず、所在と SHA-256 を記録します。
- 合成データの正解テキストは、データセットと同じ場所で管理します。
- 計測前に GPU の有無や他の重い処理が動いていないことを確認し、同じマシン・同じ `release` プロファイルで前回と今回を続けて測ります。

## 記録ファイル

- [2026-12-16-v0.9.5-v0.9.6-main.md](2026-12-16-v0.9.5-v0.9.6-main.md) / [JSON](2026-12-16-v0.9.5-v0.9.6-main.json): v0.9.5（pp-ocrv6）・v0.9.6（orono-tiny 0.2.0）・計測時点の main（orono-tiny 0.2.3）の初回比較
- [v0.9.7.md](v0.9.7.md) / [JSON](v0.9.7.json): v0.9.6 → v0.9.7（orono-tiny 0.2.4、依存更新、解答用紙判定の刷新を含む）の比較
- [v0.9.8.md](v0.9.8.md) / [JSON](v0.9.8.json): v0.9.7 → v0.9.8（orono-tiny 0.2.4 → 0.2.6、セキュリティ・堅牢性修正を含む）の比較
- [v0.10.0.md](v0.10.0.md) / [JSON](v0.10.0.json): v0.9.7 / v0.9.8 / v0.10.0 の同一セッション・`--repeat 5` 再測定（v0.9.8 ノイズ再検証と v0.10.0 の退行確認）
- [v0.10.1.md](v0.10.1.md) / [JSON](v0.10.1.json): v0.10.0 → v0.10.1（`doc-restoration 0.2.0 → 0.3.0`・依存更新）の既定 `--ocr` 退行確認と `--super-res` 比較
- [v0.10.6.md](v0.10.6.md) / [JSON](v0.10.6.json): v0.10.4 / v0.10.5 / v0.10.6（`lto = "thin"` + `cgu = 1`・`orono-tiny` 遅延ストリーミング/並列度最適化・`--super-res` 有界 2 並列）の合成多ページ PDF 比較と出力一致確認
- [v0.11.0.md](v0.11.0.md) / [JSON](v0.11.0.json): v0.10.7 → v0.11.0（Layer 2 清書の並列パイプライン化・`orono-tiny` warmup 省略＋ページ並列度 5・依存更新）の合成 3 サンプル比較。CER 完全一致、OCR で 1.19〜1.32x、ピーク RSS +164〜199 MiB
- [v0.11.1.md](v0.11.1.md) / [JSON](v0.11.1.json): v0.11.0 → v0.11.1（perf round 2: Layer 2 パイプライン・フィルタ最適化）の交互 5 ラウンド比較（`tools/perf/bench.py` 系・上記 OCR 基準計測とは別手法）。フィルタ系 1.10〜1.23x、parity 31/31、ΔRSS 最大 +134 MiB
- [v0.11.2.md](v0.11.2.md) / [JSON](v0.11.2.json): v0.11.1 → v0.11.2（`orono-tiny` 0.2.10・Apple Intelligence 長文対応・GUI OCR 再利用/5 ページプレビュー・Layer 2 RSS 削減・perf ツール修正）のリリース間比較。交互追試で OCR 16p 1.024x / 32p 1.042x、CER 完全一致、31 ケース parity

`scripts/benchmark-ocr-release.py` が出力する Markdown をそのまま置きます。先頭にデータセットの由来（ローカル / 合成 / 公開 URL）と、前回リリースとの比較に関する補足を必要なら追記してください。
