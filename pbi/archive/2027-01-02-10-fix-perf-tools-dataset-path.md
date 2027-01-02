# PBI-2027-01-02-10: `tools/perf` 計測スクリプトの既定データセットパスを修正する

- **ステータス**: DONE
- **台帳**: [2027-01-02-04-backlog-evidence-driven-round4.md](../2027-01-02-04-backlog-evidence-driven-round4.md)
- **RICE**: Reach 4 × Impact 1 × Confidence 0.95 / Effort 1 = **3.80**

## ユーザーストーリー

性能計測を行う開発者として、`tools/perf/bench.py` / `parity.py` を README の例どおり `--dataset` なしで実行したい。なぜなら現在の既定パスは存在しない `tools/perf-dataset/` を指しており、実行するたびに手動で `--dataset perf-dataset` を指定しないと `Failed to read PDF ... tools/perf-dataset/...` で失敗するから。

## 根本原因

両スクリプトは `Path(__file__).resolve().parent.parent / "perf-dataset"` を既定値にしていた。スクリプトは `tools/perf/` にあり、リポジトリ直下は `parent.parent.parent` なので、既定値が `tools/perf-dataset` へずれていた。round2 の計測時は明示指定または別経路で回避され、未検出だった。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: 既定パスがリポジトリ直下を指す
- **Given** `tools/perf/bench.py` と `tools/perf/parity.py` を読み込む
- **When** 各モジュールの `DATASET_DIR` を確認する
- **Then** どちらも `<repo>/perf-dataset` を指す

## テスト戦略・負の証明

- `tools/perf/tests/test_dataset_path.py` を追加し、`Makefile` の `check` から実行する。
- 負の証明: 2 ファイルを旧 `parent.parent` に一時戻し、`python3 -m unittest discover -s tools/perf/tests` が 2 failures / exit 1 で失敗することを確認後、原状復帰して OK を確認。

## DoD

- [x] `tools/perf/bench.py` / `parity.py` の `DATASET_DIR` をリポジトリ直下 `perf-dataset` に修正
- [x] `tools/perf/tests/test_dataset_path.py` と `Makefile` check 配線
- [x] `tools/perf/README.md` に既定パスとガードを追記
- [x] 負の証明と `make ci` 通過
- [x] PBI ファイルを `pbi/archive/` へ移動し台帳を更新済み
