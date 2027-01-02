# バックログ台帳: 実測駆動リファクタリング第4ラウンド（2027-01-02）

出所: ユーザー依頼「orono-tiny が v0.2.10 になりました。採用して。/evidence-driven-refactoring も行え」。第3ラウンド完了後の `main`（`c688ca5`）を起点に、`orono-tiny` 0.2.10 への更新と、OCR 経路を中心とした実測駆動の性能・保守性改善を 1 PBI = 1 PR で消化する。

## スコープと不変条件

- **計測環境**: Apple M1 / 8 論理コア / 16 GiB RAM / macOS 27.2.1（26B131） / `rustc 1.101.0 (4fe83d837 2026-12-22)` / release build（`RUSTC_WRAPPER=""`・専用 `CARGO_TARGET_DIR`）
- **ベースラインバイナリ**: `perf-round-0.11.2-r4/bin/pdfukei-base`（`main` `c688ca5`、orono-tiny 0.2.9、`45,121,968` bytes、SHA-256 `b295c34863054f7e9555b47b630cc54c68808bfe21594490b87ead98c8d92150`）
- **0.2.10 計測バイナリ**: `perf-round-0.11.2-r4/bin/pdfukei-exp`（`45,198,512` bytes、SHA-256 `b1ba6455ba2aada4039a31035e2c3401a293d433d867064ea3c7597564ae0d16`。計測用フックは未コミットで、既定挙動は本ラウンド採用コードと同一）
- **最終バイナリ**: `perf-round-0.11.2-r4/bin/pdfukei-final`（`45,198,416` bytes、SHA-256 `7257c69624ec01d691882b47dd3d7be83ca993242e62411ad1b0a4a4f410cbd4`。計測フック除去後のクリーンビルド。31 ケース parity をこのバイナリで確認）
- **データセット**: `perf-dataset/`（`tools/perf/gen_dataset.py` による決定的合成 PDF 6 本、SHA-256 は round2 記録と一致確認済み）
- **不変条件**:
  - 無劣化クロップ分割・`/Rotate` 0/90/180/270・`--rtl` 順序・ピュア Rust・ゼロビルド GUI・CLI/GUI ロジック共有
  - 決定的な Layer 2 / split / OCR 処理は固定データセット 31 ケース完全一致（`tools/perf/parity.py`: PDF SHA-256 28 + OCR JSON 3）
  - OCR テキスト・信頼度・行数・CER 不変、JSON 契約・エラー文言不変
  - 公開 Rust trait 署名（`OcrBackend` は `!Send` 維持）・`[profile.release]`（`lto = "thin"` / `codegen-units = 1`）不変
  - 依存ピン（`tract-onnx 0.23.11` 単一、`orono-tiny = "=0.2.10"`、`doc-restoration = "=0.4.3"`、`serde_json` `preserve_order` 無効）
  - `ON HOLD` 署名 PBI 2 件（`2026-12-04-01-*` / `2026-12-04-02-*`）には介入しない
- **検証コマンド**:
  - `RUSTC_WRAPPER="" make ci`
  - `PDFUKEI_TEST_ORONO_MODEL_DIR="$HOME/Library/Caches/pdfukei/ocr-models/orono-tiny" cargo test -p pdfukei --test e2e e2e_orono_tiny`
  - 交互ラウンド中央値計測（`tools/perf/bench.py` と同一手法の `wait4` wall/RSS/CPU 計測、1 回ウォームアップ破棄・5 ラウンド）
  - 31 ケース parity（`tools/perf/parity.py`）

## RICE 表（採用 2 件）

基準: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 | ステータス |
|---|---|---|---|---|---|---|---|---|
| 1 | [2027-01-02-09](archive/2027-01-02-09-chore-upgrade-orono-tiny-0-2-10.md)（`orono-tiny` 0.2.9 → 0.2.10） | 9 | 2 | 1.00 | 1 | 18.00 | なし | DONE |
| 2 | [2027-01-02-10](archive/2027-01-02-10-fix-perf-tools-dataset-path.md)（`tools/perf` 既定データセットパス修正＋ガード） | 4 | 1 | 0.95 | 1 | 3.80 | なし | DONE |

実行順: **09 → 10**（`tools/perf` の既定パス誤りは 09 の計測中に発見した別件不具合のため、09 の変更には混ぜず 10 として分離した）。

## Phase 1: ベースライン実測と一次情報

- `orono-tiny` 0.2.10 の上流 CHANGELOG: 公開 API 変更なし。検出器 expand 活性化（`TransposeBiasRelu`）・LayerNorm affine（`LastAxisAffine`）・マスク選択（`WhereScalar`）の融合と CTC argmax の NEON 化。上流 46 ページ評価でテキスト・行数・CER 不変、ページ中央値 -6.1〜-11.0%。`src/manifest.rs` は 0.2.9 と完全一致（モデルリビジョン・4 ファイル SHA-256 不変）。
- 0.2.10 バイナリの計測用一時計装（コミット前に除去）による OCR 抽出区間の内訳（1 回計測、`--ocr --direction ltr`）:

| workload | serialize | parse | first_render | stream | accumulator | 抽出合計 |
|---|---:|---:|---:|---:|---:|---:|
| ocr1 | 161.7µs | 20.8µs | 24.6ms | 793.2ms | 48.6µs | 818.1ms |
| ocr16 | 579.3µs | 44.0µs | 34.5ms | 6.624s | 261.4µs | 6.659s |
| ocr32 | 1.21ms | 83.3µs | 39.7ms | 13.544s | 520.6µs | 13.586s |

`parse`・`serialize`・`accumulator` は合計の 0.01% 未満、`first_render` は 0.3〜3%。差し込まれた pdfukei 側の最適化余地はほぼなく、OCR 性能は上流推論とチューニングが占める。この計測結果から pdfukei 内の streaming 再構成・後処理並列化は費用対効果が立たないため不採用とした（下記）。

## 交互 5 ラウンド計測（baseline 0.2.9 → 0.2.10、中央値）

`wait4` で回収した wall / peak RSS（`ru_maxrss`）/ 総 CPU（user + sys）。1 回ウォームアップ破棄、baseline / candidate をラウンドごとに交互実行。

| workload | baseline wall (s) | candidate wall (s) | speedup | baseline CPU (s) | candidate CPU (s) | CPU ratio | RSS base→cand (MiB) | ΔRSS (MiB) | max load |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|
| ocr1 | 1.195 | 1.182 | 1.011x | 3.323 | 3.315 | 0.997x | 533.0 → 532.2 | -0.8 | 4.94 |
| ocr16 | 6.895 | 6.732 | **1.024x** | 39.873 | 38.941 | **0.977x** | 1073.2 → 1043.9 | **-29.3** | 5.38 |
| ocr32 | 14.162 | 13.763 | **1.029x** | 86.181 | 84.033 | **0.975x** | 1074.6 → 1085.1 | +10.5 | 8.13 |

- 端末全体では split・モデルロードの固定費を含むため 1.011〜1.029x。CPU は 16p/32p で -2.3〜-2.5%、ピーク RSS は 16p -29.3 MiB / 32p +10.5 MiB（ノイズ帯）。
- 出力一致: `--dry-run --format json` の OCR 3 ケース（1p / 16p / 32p）が baseline と完全一致（行数 `29 / 422 / 864`、テキスト・信頼度・座標すべて一致）。最終バイナリで 31 ケース parity を再確認。

## 不採用・延期台帳（実測値つき）

| # | 不採用案 | 実測結果（対 0.2.10 既定） | 不採用理由 |
|---|---|---|---|
| 1 | 前景 `detector_threads = Some(8)` | 5 ラウンド: ocr1 `1.207→1.145s`（**1.055x**, CPU `3.343→3.941s` **+17.9%**）、ocr16 `7.161→6.769s`（**1.058x**, CPU **+11.0%**）、ocr32 `14.218→13.839s`（1.027x, CPU **+9.3%**）。RSS `-31.7/-2.4/-20.3 MiB`。OCR JSON 3 ケース parity 一致 | 壁時間 +2.7〜5.8% に対し総 CPU が +9.3〜17.9%（user +8.8〜14.1%、sys +65〜67%）。`orono-tiny` 既定の 4 スレッドより並列効率が悪く、低 vCPU CI では逆効果になり得るため不採用 |
| 2 | 前景 `detector_threads = Some(6)` | 3 ラウンド: ocr1 `1.199→1.165s`（1.029x, CPU +8.6%）、ocr16 `6.883→6.753s`（1.019x, CPU +7.6%）、ocr32 `14.419→14.117s`（1.021x, CPU +5.8%）、RSS +11.8/+0.8/+5.9 MiB | #1 と同様に CPU 増加が壁時間改善を上回る効率。有意な採用根拠なし |
| 3 | 前景 `page_concurrency = 4` | 2 ラウンド ocr16: `6.627→7.213s`（0.919x）、CPU `38.197→35.369s`（0.926x）、RSS -91.2 MiB | 8 コアを活かせず 8.1% 退行。0.2.10 でも既定 5 が最適 |
| 4 | 前景 `page_concurrency = 6` | 2 ラウンド ocr16: `6.564→7.056s`（0.930x）、CPU +5.5%、RSS +79.6 MiB | 過剰並列で 7.0% 退行・CPU/RSS 増。既定 5 を維持 |
| 5 | `OronoConfig::exact_frame_width = true` | OCR JSON 3 ケースすべて不一致（行数は同じだが信頼度が変化。例: 1p 先頭行 `0.9866001009941101 → 0.9925141930580139`） | OCR JSON 契約（テキスト・信頼度不変）に違反。速度以前に契約外のため不採用（既存台帳の判断を 0.2.10 でも再確認） |
| 6 | pdfukei 側 OCR パイプライン最適化（streaming 再構成・後処理並列化・二重 PDF parse 除去） | Phase 1 計装: `serialize + parse + accumulator` は合計の 0.01% 未満（1p `0.23ms` / 16p `0.88ms` / 32p `1.81ms`）、`first_render` は 0.3〜3%（25〜40ms） | 削減余地が測定誤差・ノイズ帯で、複雑化に見合う速度・メモリ・保守性上の便益なし。再検討トリガー: `hayro` が `Send` なセッション API を提供した時、または大判ページで `first_render` が抽出時間の 10% を超えた時 |
| 7 | `OronoConfig::plan_cache_capacity` / `max_batch_size` 変更 | 既存台帳（v0.10.6 不採用 #1、v0.10.8 不採用 #6）で plan cache は Mutex 直列化・RSS +156〜368 MiB、batch size は出力契約変更 | 0.2.10 の変更範囲は検出器書き換えと CTC argmax で該当経路の性質は不変。再計測せず既存根拠を維持 |

## 採用・不採用の判断

- **採用: PBI 09（`orono-tiny 0.2.10`）** — 出力 3 ケース完全一致、端末全体で ocr16 1.024x / ocr32 1.029x、CPU 16p/32p -2.3〜-2.5%、RSS は 16p 減・32p は +10.5 MiB のノイズ帯。上流の検出器融合・CTC NEON 化を取り込む本命。
- **採用: PBI 10（`tools/perf` 既定パス修正）** — 09 の計測中に発見した別件不具合。計測スクリプトが README のとおり `--dataset` なしで動くようになり、ガードテストと負の証明を追加。
- **不採用: OCR チューニング再調整（detector_threads / page_concurrency / exact_frame_width）と pdfukei 内マイクロ最適化** — 上記の実測どおり。既定の並列・バッチ設定は 0.2.10 でも維持。

## 検証結果

- `RUSTC_WRAPPER="" make ci`: **1124 passed, 0 skipped**（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト。新規追加した `tools/perf/tests/test_dataset_path.py` の 1 test OK を含む）
- `PDFUKEI_TEST_ORONO_MODEL_DIR="$HOME/Library/Caches/pdfukei/ocr-models/orono-tiny" cargo test -p pdfukei --test e2e e2e_orono_tiny`: 5 passed（スキップなし）
- 31 ケース parity: baseline（0.2.9）vs 最終 0.2.10 バイナリで **31/31 ALL OK**（PDF 28 + OCR JSON 3）
- 依存不変条件: `Cargo.lock` の差分は `orono-tiny` 0.2.9→0.2.10 の 1 パッケージのみ、`tract-onnx 0.23.11` 単一、`orono-tiny` に `ureq` / `ort` / `ort-sys` / `onnxruntime` なし
- モデル manifest: `scripts/ocr-models-orono-tiny.json`・`src/ocr/orono_model_store.rs`・上流 0.2.10 `manifest.rs` のリビジョン・4 SHA-256 が完全一致
- 負の証明:
  - `tools/perf` パス修正を一時旧値へ戻し `tools/perf/tests/test_dataset_path.py` が 2 failures / exit 1 になることを確認後、原状復帰して OK
  - `Cargo.toml` / `Cargo.lock` を旧 `orono-tiny = "=0.2.9"` へ一時復元し、exact pin ガードが assertion failure（exit 101）で落ちることを確認後、原状復帰して `=0.2.10` で GREEN

## 再検討トリガー

- `orono-tiny` / `tract` の新バージョン公開時: チューニング再検証（`detector_threads` は CPU 効率を伴う再評価が必要）。
- `hayro` のレンダリングセッションが `Send` 化された時: streaming path の二重 parse / first_render の直列実行を見直す。
- `orono-tiny` の `plan_cache_capacity` が Mutex 直列化を解消した時: plan cache を再評価。

## v0.11.2 リリース記録（2027-01-03）

- 本ラウンド（PBI 09〜10）と第3ラウンドの未リリース変更を含め、`v0.11.2` としてリリース準備を実施した。
- バージョン: `0.11.1` → `0.11.2`（`Cargo.toml` / `gui/src-tauri/Cargo.toml` / `gui/src-tauri/tauri.conf.json` / `Cargo.lock` / `/Producer` golden）。
- リリース間計測: [docs/release-metrics/v0.11.2.md](../../docs/release-metrics/v0.11.2.md) / [JSON](../../docs/release-metrics/v0.11.2.json)。`v0.11.1` と `v0.11.2` の release バイナリを固定合成 PDF 6 本で比較し、交互追試で `ocr16` 1.024x / `ocr32` 1.042x（CPU -3.4% / -2.7%）、CER・行数・平均信頼度は完全一致。
- 検証: `RUSTC_WRAPPER="" make ci` 1124 passed / 0 skipped、`make e2e-app` green、`cargo publish -p pdfukei --dry-run --locked` 成功。
