# 性能計測スクリプト（perf round 2 / v0.11.1）

性能改善ラウンドの計測と出力契約検証に使うスクリプト一式。標準ライブラリ以外は `gen_dataset.py` の Pillow / PyMuPDF のみに依存する。

| スクリプト | 役割 |
|---|---|
| `gen_dataset.py --out DIR` | 決定的な合成スキャン PDF データセット 6 種＋正解テキスト（`ground_truth/`）＋`meta.json` を生成 |
| `parity.py --baseline B --candidate C [--out parity.json]` | 31 ケース（PDF バイト 28＋OCR JSON 契約 3）の出力一致を検証 |
| `bench.py --baseline B --candidate C [--out bench.json] [--rounds 5] [--workloads a,b]` | 交互ラウンド中央値の壁時計・ピーク RSS 計測（1 回ウォームアップ破棄・負荷ゲート load < 5） |
| `sample_f.sh BIN PDF OUTDIR` | macOS `sample` で `--ocr` 実行のコールツリーを 3 回取得（固定費分析用） |

## データセットの再生成

```bash
python3 tools/perf/gen_dataset.py --out perf-dataset
```

出力先 `perf-dataset/` はコミットしない（`.git/info/exclude` 管理）。生成は決定的（LCG 乱数・固定タイムスタンプ・固定 trailer `/ID`）で、以下の SHA-256 を検証する。デフォルトフォントは `~/Library/Fonts/BIZUDPGothic-Regular.ttf`。

| サンプル | SHA-256 |
|---|---|
| `synth_single_dense.pdf` | `88f598b8646ad13de91b3ea58a8e5c4d4fc05f3253a3ada05159c298f234c9cc` |
| `synth_spread_16p.pdf` | `10fc42bd5705eb9407a6b953058ead7c2d504a394bcf0d24d7e7c69fb72e7de9` |
| `synth_large_32p.pdf` | `87303284e14f4afc88ddb7727416b9812950d31fc6d442bcbf263c9e18f73b0e` |
| `synth_faded_16p.pdf` | `e5d508f8c8465b33475b2884b24a494ed188dfb8e0d767dfe49cfc3448029631` |
| `synth_oversized_6p.pdf` | `0b1d0ac9fcc058164309ae660cd7ae6bc6c1a6197392312c28a34c3e329bf2bb` |
| `synth_color_1p.pdf` | `f3ed1eabfd9dd5dcab05ed0be4fad2e562339ebc560b01013a2d8c422eb7f408` |

## 実行例

```bash
# 31 ケース parity（--out にケース別 SHA-256 の JSON を保存）
python3 tools/perf/parity.py \
  --baseline perf-round-0.11.2/bin/pdfukei-v0.11.0 \
  --candidate perf-round-0.11.2/bin/pdfukei-round2 \
  --out perf-round-0.11.2/parity.json

# 交互 5 ラウンド計測（14 workload。--workloads で絞れる）
python3 tools/perf/bench.py \
  --baseline perf-round-0.11.2/bin/pdfukei-v0.11.0 \
  --candidate perf-round-0.11.2/bin/pdfukei-round2 \
  --out perf-round-0.11.2/bench.json
```

## 運用ルール（実測で得た教訓）

- **`--dataset` を省略した既定パスはリポジトリ直下の `perf-dataset/`。** `tools/perf/bench.py` / `parity.py` は `tools/perf/tests/test_dataset_path.py` でパスをガードし、`make check` から実行される。
- **ビルドは常に `RUSTC_WRAPPER="" CARGO_TARGET_DIR=<専用パス>` を明示する。** 共有の `~/.cargo/config.toml`（sccache・共有 target-dir）を使うと baseline と candidate の成果物を誤用する。
- **計測成果物はリポジトリ直下の除外ディレクトリ（`perf-round-<ver>/`）か `docs/release-metrics/` に置く。** 一時 worktree 内に置くと `git worktree remove` で未追跡ファイルごと消える。
- bench の開始には load < 5 の静穏ゲートがある。計測中は CPU 競合を避ける。
- 並列化の「ビット同一」は serial reference テストなしには主張しない（round 2 候補 E の教訓）。
