# バックログ台帳: v0.10.6 性能チューニングラウンド（2026-12-30）

出所: 2026-12-30 ユーザー依頼。`0.10.5` で最新化した `orono-tiny`（`0.2.9`）と `doc-restoration`（`0.4.1`）の性能を引き出すチューニングおよび関連リファクタリングを実測根拠のみで選別し、`pdfukei` `0.10.6` として定量計測・リリースする。

## スコープと不変条件

- **0.10.6 の対象**: Stage 1 実測で効果が確認された 4 項目（`[profile.release]` thin LTO + `codegen-units = 1`、`orono-tiny` 遅延ストリーミング供給 + 並列度最適化 + 投機実行スロットリング、`--super-res` 複数ページ有界並列パイプライン + 所有バッファ受け渡し、`v0.10.4` / `v0.10.5` / `v0.10.6` 定量ベンチマーク記録と性能ページ更新）。
- **不変条件**:
  - 無劣化クロップ分割（I1、再圧縮禁止）・`/Rotate` 0/90/180/270 と `--rtl` 順序
  - ピュア Rust（I3、外部 PDF ライブラリおよび `ort` / `ort-sys` / `onnxruntime` 禁止）
  - ゼロビルド GUI（I4）・CLI/GUI ロジック共有（I5）・CLI ファースト（I6）・ネットワーク境界（I7）
  - `serde_json` の `preserve_order` feature 無効維持
  - `tract-onnx` `0.23.11` 単一バージョン維持
  - `orono-tiny = "=0.2.9"` および `doc-restoration = "=0.4.1"` の exact pin とモデル SHA-256 三者一致維持
  - 既存の `ON HOLD` PBI（`2026-12-04-01` / `2026-12-04-02`）には介入しない
- **検証コマンド**:
  - 各 PR: `RUSTC_WRAPPER="" make ci`
  - PBI 17: 追加で `cargo tree -i tract-onnx`、`cargo tree -e features -i serde_json`、`cargo publish -p pdfukei --dry-run --locked`
  - PBI 18: 追加で `PDFUKEI_TEST_ORONO_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_orono_tiny`
  - PBI 19: 追加で `PDFUKEI_REAL_SUPER_RES_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_super_res`
  - リリース前: `make e2e-app`、`cargo publish -p pdfukei --dry-run --locked`
- **実行方式**: `CHANGELOG.md`・本台帳・`src/speculative.rs` を共有するため、厳格な直列（Phase 4A Sequential）で `17 → 18 → 19 → 20` の順に 1 PBI = 1 PR で消化する。

## RICE 表（実行順）

基準: Reach = 1〜10、Impact = 3 実害 / 2 大 / 1 中 / 0.5 小、Confidence = 1.0 実測・コード確認済み / 0.8 設計判断残存、Effort = SP。RICE = R×I×C/E。

| 実行順 | PBI | タイトル | 依存 | R | I | C | E (SP) | RICE | 種別 | 状態 |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | [17](archive/2026-12-30-17-perf-release-profile-thin-lto.md) | `[profile.release]` に thin LTO と `codegen-units = 1` を設定する | なし | 10 | 1 | 1.0 | 1 | 10.0 | perf | `DONE` |
| 2 | [18](archive/2026-12-30-18-feat-orono-tiny-streaming-tuning.md) | `orono-tiny` 遅延ストリーミング供給・並列度最適化と投機実行スロットリングを導入する | PBI 17 | 9 | 2 | 1.0 | 3 | 6.0 | feat | `DONE` |
| 3 | [19](archive/2026-12-30-19-feat-super-res-bounded-parallel.md) | `--super-res` 複数ページ有界並列パイプラインと所有バッファ受け渡しを導入する | PBI 18 | 6 | 3 | 1.0 | 3 | 6.0 | feat | `DONE` |
| 4 | [20](archive/2026-12-30-20-docs-v0-10-6-release-metrics.md) | `v0.10.4`〜`v0.10.6` 定量ベンチマーク記録と性能ページを更新する | PBI 19 | 7 | 1 | 1.0 | 2 | 3.5 | docs | `DONE` |

## 依存マップ

- `17` → `18` → `19` → `20`（`CHANGELOG.md`・本台帳・`src/speculative.rs` を共有するため直列実行）
- `20` マージ後にリリース前レビューを行い、`chore/release-0-10-6` PR でバージョン更新（`0.10.5` → `0.10.6`）・`golden` `/Producer` 再ピン・`make e2e-app`・`cargo publish --dry-run --locked` を完了してから `v0.10.6` タグを push する。

## Stage 1 事前実測サマリー（2026-12-30）

計測環境: Apple M1（8 コア: 4P + 4E）、16 GiB RAM、macOS arm64、`rustc 1.101.0`、全バイナリ `RUSTC_WRAPPER=""` / `release` / Apple Intelligence stub モードで統一。子プロセスごとに `os.wait4` の `ru_maxrss` を MiB 換算。ローカル実スキャン PDF 未指定のため、CoreGraphics/CoreText で決定的に生成した合成多ページ日本語スキャン PDF 4 種（`synth_single_dense.pdf` 1p / `synth_spread_16p.pdf` 8→16p / `synth_large_32p.pdf` 16→32p / `synth_oversized_6p.pdf` 6p）を使用。

### ベースライン（`v0.10.4` vs `v0.10.5`）

- OCR（`--repeat 3 --direction ltr`、全サンプルで検出行数・平均信頼度・CER 完全一致）:
  - 1p: `1.778s / 436.0 MiB` → `1.799s / 375.7 MiB`（RSS -13.8%、35 行 / conf 0.997）
  - 16p: `8.916s / 1115.2 MiB` → `8.845s / 1100.4 MiB`（352 行 / conf 0.998 / CER 0.18%）
  - 32p: `17.057s / 1673.4 MiB` → `17.402s / 1616.6 MiB`（RSS -3.4%、700 行 / conf 0.998 / CER 0.18%）
- `--super-res`（offline `v0.1.0` モデル）:
  - 1p default: `4.350s / 684.3 MiB` → `3.395s / 672.6 MiB`（1.28×）
  - 1p `--no-protect-figures`: `3.943s / 657.5 MiB` → `3.312s / 644.0 MiB`（1.19×）
  - 1p `--darken-ink --enhance-text`: `4.807s / 750.7 MiB` → `3.862s / 736.6 MiB`（1.24×）
  - 16p default: `68.426s / 975.8 MiB` → `53.297s / 998.9 MiB`（1.28×）

### 採用項目の根拠

- **PBI 17（`lto = "thin"`, `codegen-units = 1`）**: `v0.10.5` default 比で CLI バイナリ `53.4 → 42.5 MiB`（-20.5%）、GUI `67.4 → 53.2 MiB`（-21.0%）、split 1p `0.0143 → 0.0122s`（-14.7%）、OCR 1p `1.887 → 1.726s`（-8.5%）、OCR 16p `9.128 → 8.486s`（-7.0%）、SR 1p `3.559 → 3.408s`（-4.2%）。ビルド wall 時間は CLI `214.31 → 319.15s`（+49%）・GUI `236.34 → 364.09s`（+54%）だが user CPU はむしろ減少（CLI `1451.9 → 1186.0s`）。
- **PBI 18（`orono-tiny` 遅延供給 + 並列度 + 投機実行スロットリング）**: 全構成でテキスト SHA-256 完全一致。
  - 遅延供給（`lazy-ch0`, `conc=2`）: 16p `8257.2 → 7839.1ms`（-5.1%）/ `1092.3 → 804.4 MiB`（-26.4%）、32p `16385.8 → 15315.2ms`（-6.5%）/ `1600.9 → 972.5 MiB`（-39.3%）。
  - `conc=3`（`lazy-ch1`）: 16p `7800.8 → 6953.0ms`（-10.9%）/ `878.6 MiB`、32p `15238.7 → 13811.8ms`（-9.4%）/ `1034.1 MiB`（現行 eager `conc=2` より大幅に低 RSS）。
  - `with_page_memory_budget_bytes`: 並列数×`352 MiB`（`conc=3` で `1056 MiB`）で通常 A4 の並列性を保ちつつ、過大ページ（~4096px、`368 MiB`/枚）の同時実行を抑制（単体 `conc=2, 700 MiB` 計測で過大 6p RSS `725.2 → 629.6 MiB`、-95.6 MiB）。
  - 投機実行競合（16p × 2 エンジン）: `spec det=2, conc=1` で前景時間 `12836.6 → 10304.3ms`（-19.7%）、合計 RSS `1171.1 → 1048.9 MiB`（-122.2 MiB）。
- **PBI 19（`--super-res` 有界並列 `w=2, threads: 0` + 所有バッファ受け渡し）**: 全構成で埋め込み画像込み PDF SHA-256 ビット完全一致。
  - 16p `seq-copy t=0`: `53040.1ms / 989.8 MiB` → `bounded w=2 t=0`: `32800.9ms / 1544.3 MiB`（1.62×、-38.2%）。`doc-restoration` の `OnnxExecution::run_tiled` はタイル逐次実行のため、ページ並列の効きが大きい。
  - `speculative` 経路は `w=1, threads: 0` を維持し、前景処理との CPU・メモリ競合を抑える。

## 不採用案の記録（根拠付き）

| # | 不採用案 | Stage 1 実測結果 | 不採用理由 |
|---|---|---|---|
| 1 | `OronoConfig::with_plan_cache_capacity(Some(16\|32))` | 16p `7800.8 → 9276.5 / 9046.3ms`（0.84〜0.86×）・RSS `+155.7 / +318.4 MiB`、32p `15238.7 → 18217.3 / 16864.6ms`・RSS `+172.5 / +368.4 MiB` | `orono-tiny 0.2.9` の plan cache が Mutex で推論全体を直列化し、速度・RSS ともに悪化するため |
| 2 | 前景 OCR の `detector_threads = Some(6\|8)` | `conc=2` で 16p `7800.8 → 7749.6 / 7726.6ms`（1〜1.5% 差）、`conc=3, det=8` で `6953.0 → 7306.8ms` へ退行 | 有意な改善がなく、並列数増加時にスレッド競合で退行するため |
| 3 | 過度な `page_memory_budget_bytes = Some(512 MiB)` | 16p `8148.2 → 11107.0ms`（+36.3%）、32p `15378.7 → 22238.6ms`（+44.6%） | 通常 A4 ページ（約 338 MiB/枚）まで直列化してしまい速度を大きく悪化させるため |
| 4 | `Restorer::restore_batch` の直接利用 | 16p `18081.9ms`（2.93×）だがピーク RSS **`3431.0 MiB`（+2441.2 MiB）** | 全ページの入力・出力画像を一括保持して RSS が爆発し、ページ間キャンセルフックも差し込めないため |
| 5 | `RestorerConfig { threads: 1 }` | `seq-move` `52900.3 → 60684.2ms`（0.87×）、`w=2` `32800.9 → 36593.0ms`、`w=3` `27639.8 → 29565.6ms`、`w=4` `23107.8 → 23890.9ms`（RSS も全並列度で増加〜微差） | `threads: 0`（行並列有効）が全 worker 数で高速かつ省メモリ（`w=4` で 2297.6 vs 2697.4 MiB）のため |
| 6 | `--super-res` 既定 `w=3` / `w=4` | `w=3`: `27639.8ms / 2150.5 MiB`、`w=4`: `23107.8ms / 2297.6 MiB`（対 `w=2`: `32800.9ms / 1544.3 MiB`） | 8 コア / 16 GiB 環境で RSS が +606〜+753 MiB 増加し、メモリ効率が悪化するため既定は `w=2` に抑える |
| 7 | `rgb.to_vec()` 除去の単独 PBI 化 | 16p 合計 `copy_to_vec_ms = 1.75ms`（総時間 `53.2s` の **0.003%**） | 単独 PBI として切り出す価値が極小のため、PBI 19 内の `upscale_2x_rgb_owned` として統合 |
| 8 | Layer 2 と `doc-restoration` の保護・白化重複排除 | `sr-only`（`3501.2ms, other=101.5ms`）と `sr+whiten`（`3377.6ms, other=98.5ms`）が同一 SHA-256 `4035dd8ee537` で既に両方スキップ済み。1× 保護推定への変更は ratio が 2〜6% 変化する割に短縮は約 0.4% | 既定経路に重複処理が存在せず、`sr+darken` / `sr+enhance` で 1× へ移すと出力意味が変わるため |
| 9 | `lto = "thin"` 単体（`cgu = 16`）および `lto = "fat"` | `lto-thin (cgu=16)`: CLI バイナリ `53.4 → 54.3 MiB`（増加）、OCR 1p `1.887 → 1.881s`、16p `9.128 → 9.207s` | `< 3%` のため `lto = "fat"` は規則に従い計測スキップ、`lto = "thin"` 単体は効果なしのため不採用 |

## ラウンド完了記録（2026-12-31）

全 4 PBI（17 → 18 → 19 → 20）を実装・定量検証し、`pbi/archive/` へ移動済み。

- PBI 台帳・BDD PBI 作成: PR #200（`438e317`）
- PBI 17（`[profile.release]` `lto = "thin"`, `codegen-units = 1`）: PR #201（`01ed113`）
- PBI 18（`orono-tiny` 遅延ストリーミング供給・並列度最適化・投機実行スロットリング）: PR #202（`1378194`）
- PBI 19（`--super-res` 有界 2 並列パイプライン・所有バッファ受け渡し）: PR #203（`c7ad42b`）
- PBI 20（定量ベンチマーク記録・日英性能ページ更新）: 本 PR（`docs/v0-10-6-release-metrics`）

### 最終実測サマリー（`v0.10.4` → `v0.10.5` → `v0.10.6` 候補）
- バイナリサイズ: CLI `56,040,832 B` → `44,690,816 B`（-20.3%）、GUI `70,640,640 B` → `55,967,776 B`（-20.8%）
- OCR（交互 5 ラウンド中央値、行数 `35/352/700`・信頼度・CER 完全一致）:
  - 1p: `1.785s / 436.0 MiB` → `1.788s / 375.0 MiB` → `1.742s / 376.1 MiB`（1.03x vs v0.10.5）
  - 16p: `9.085s / 1115.4 MiB` → `9.082s / 1081.3 MiB` → `7.481s / 851.9 MiB`（1.21x・RSS -21.2%）
  - 32p: `20.412s / 1657.8 MiB` → `21.018s / 1597.6 MiB` → `15.773s / 1009.3 MiB`（1.33x・RSS -36.8%）
- `--super-res`（`v0.10.5` と全 4 ケースで埋め込み画像ストリーム・PDF 全体とも SHA-256 ビット完全一致）:
  - 1p default: `4.391s` → `3.448s` → `3.426s`（663.3 MiB）
  - 1p `--no-protect-figures`: `4.186s` → `3.805s` → `3.389s`（636.5 MiB、1.12x）
  - 1p `--darken-ink --enhance-text`: `4.961s` → `3.933s` → `3.906s`（730.5 MiB）
  - 16p default: `73.833s / 1014.7 MiB` → `55.157s / 997.9 MiB` → `35.490s / 1555.2 MiB`（1.55x vs v0.10.5、2.08x vs v0.10.4）

次はリリース前レビューを経て、`chore/release-0-10-6` PR でバージョン更新・`golden` `/Producer` 再ピン・`make e2e-app`・`cargo publish --dry-run --locked` を実施し、`v0.10.6` をタグ付け・リリースする。
