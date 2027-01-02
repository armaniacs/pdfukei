# バックログ台帳: 実測駆動リファクタリング第3ラウンド（2027-01-02）

出所: PR #216 マージ直後の `main`（`1353e40`）を起点とする `/evidence-driven-refactoring` ラウンド。AI 命名・フォールバック経路の構造的ガード/重複排除と、性能改善第2ラウンド（[2027-01-01-01-backlog-v0.11.1-perf-round2.md](2027-01-01-01-backlog-v0.11.1-perf-round2.md)）で残ったピーク RSS・OCR 固定費の削減を 1 PBI = 1 PR で消化する。

## スコープと不変条件

- **計測環境**: Apple M1 / 8 論理コア / 16 GiB RAM / macOS 27.2.1（26B131） / SDK 27.3 / `rustc 1.101.0 (4fe83d837 2026-12-22)` / release build（`RUSTC_WRAPPER="" PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1`）
- **ベースラインバイナリ**: `pdfukei-base`（`main` `1353e40`、`45,119,840` bytes、SHA-256 `21beff6ec5ba667e959d0ed3465577a765752f59b3722cd414b7d44906242f30`）
- **データセット**: `perf-dataset/`（`tools/perf/gen_dataset.py` による決定的合成 PDF 6 本）
- **不変条件**:
  - 無劣化クロップ分割・`/Rotate` 0/90/180/270・`--rtl` 順序・ピュア Rust・ゼロビルド GUI・CLI/GUI ロジック共有
  - 決定的な Layer 2 / split / OCR 処理は固定データセット 31 ケース完全一致（`tools/perf/parity.py`: PDF SHA-256 28 + OCR JSON 3）
  - 公開 Rust trait 署名（`OcrBackend` は `!Send` 維持）・`MetadataSuggestion` JSON 契約・`[profile.release]`（`lto = "thin"` / `codegen-units = 1`）不変
  - 依存ピン維持（`tract-onnx 0.23.11` 単一、`orono-tiny = "=0.2.9"`、`doc-restoration = "=0.4.3"`、`serde_json` `preserve_order` 無効）
  - `src/ai/apple_bridge.swift` の `GenerationOptions(sampling: .greedy)` 維持
  - `auto` プロバイダのゼロネットワーク原則・`apple` 明示時の非サイレント縮退維持
  - `ON HOLD` 署名 PBI 2 件（`2026-12-04-01-*` / `2026-12-04-02-*`）には介入しない

## RICE 表（採用 5 件・同一基準）

基準: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 | ステータス |
|---|---|---|---|---|---|---|---|---|
| 1 | [2027-01-02-05](archive/2027-01-02-05-chore-ai-error-codes-parity-guard.md)（3 者 `AppleErrorCode` parity ガード＋PR #216 PBI アーカイブ） | 9 | 2 | 1.00 | 1 | 18.00 | なし | DONE（PR #218） |
| 2 | [2027-01-02-04](archive/2027-01-02-04-perf-layer2-box-mean-inplace-rss.md)（Layer 2 `box_mean` in-place 縦パス＋`y_norm` 早期ドロップ） | 7 | 2 | 0.95 | 1 | 13.30 | なし | DONE（PR #217） |
| 3 | [2027-01-02-07](archive/2027-01-02-07-perf-gui-suggest-preview-sampled-ocr.md)（GUI AI 提案プレビューの OCR 対象を `sampled_page_indices` 最大 5 ページに限定） | 8 | 3 | 0.95 | 2 | 11.40 | PBI 06（`sampled_page_indices` SSOT） | DONE（PR #220） |
| 4 | [2027-01-02-06](archive/2027-01-02-06-refactor-ai-apple-context-distillation.md)（Apple Intelligence 蒸留経路統一＋`sampled_page_indices` SSOT） | 8 | 2 | 0.95 | 1.5 | 10.13 | なし | DONE（PR #219） |
| 5 | [2027-01-02-08](archive/2027-01-02-08-perf-gui-batch-ocr-session-reuse.md)（GUI バッチ OCR セッション再利用 `RebuildingOcrBackend`） | 7 | 2 | 0.95 | 2 | 6.65 | PBI 07（`gui/src-tauri/src/ocr.rs`・`tests.rs` 共有） | DONE（PR 5） |

## 実行順（最終）

**04 → 05 → 06 → 07 → 08**（**全 5 件 DONE・本ラウンド完了**。）

- `04` を `05` より先に実行する理由: Phase 2 で単一変数プロトタイプと 6 軸実測（31/31 parity・5 ラウンド bench・総 CPU・静穏再計測）が `perf/layer2-box-mean-inplace-rss` 上で完了済みのため。
- `06` を `07` より先に実行する理由: `07` が `06` で導入する `sampled_page_indices` を単一情報源として参照するため（スコア順を上書き）。
- `08` を `07` の後に実行する理由: 両者とも `gui/src-tauri/src/ocr.rs` および `gui/src-tauri/src/tests.rs` を変更するため直列化する。

## 不採用・延期台帳

| # | 不採用・延期案 | 実測結果・根拠 | 理由 |
|---|---|---|---|
| 1 | プロセス全体 `static Mutex<Option<...>>` OCR バックエンドキャッシュ（Option 3B） | 未実装（設計検討で棄却）。4 ファイル batch 対 single 実測: wall `6.4459 → 5.3398s`（約 `369 ms/session` 短縮）、CPU `17.9739 → 15.8114s`（約 `721 ms/session` 短縮） | `OcrBackend` は公開 `!Send` trait のため `Send` 化は公開 Rust API と `Rc` モックを破壊する。加えて GUI アイドル中も `orono-tiny` の tract 計画（約 250〜350 MiB）を常駐保持する。バッチスコープの `RebuildingOcrBackend`（PBI 08）なら API 破壊ゼロ・アイドル RSS ゼロで同等の再利用効果を得られる |
| 2 | 上流 `orono-tiny` / `tract` 最適化パス削減（固定費約 290 ms の内部改修） | 第 2 ラウンド候補 F 実測: `OronoOcr::from_dir` 約 `287〜299 ms`（tract 最適化約 150 ms＋モデル読み込み約 140 ms） | `orono-tiny = "=0.2.9"`・`tract-onnx 0.23.11` はピン留め済み外部クレートのため本リポジトリ側で直接改修しない。PBI 07（プレビュー OCR ページ削減）と PBI 08（GUI バッチ再利用）で償却する |
| 3 | `src/ai/heuristic.rs`（2,405 行: 実装 1,876 行＋テスト 529 行）のモジュール分割 | 本ラウンドでの速度・RSS・不具合実測への寄与ゼロ | 機能変更なしの分割はリスクに対する便益が小さい。**再検討トリガー**: 新言語または別メタデータ分類器の追加時 |

## Phase 1–2 ベースライン実測 & PBI 04（`box_mean` in-place）6 軸評価

### バイナリサイズ・ハッシュ・出力一致

| バイナリ | bytes | SHA-256（先頭 16 桁） | parity（31 ケース） |
|---|---:|---|---|
| `pdfukei-base`（`main` `1353e40`） | 45,119,840 | `21beff6ec5ba667e` | 基準 |
| `pdfukei-cand1`（PBI 04） | 45,119,920（+80 B） | `9bfdc256b0c1e9b7` | **31/31 ALL OK**（PDF 28 + JSON 3） |

### 交互 5 ラウンドベンチマーク（`tools/perf/bench.py`、1 回ウォームアップ破棄）

初回計測（load average 最大 `5.32〜8.42`）:

| workload | baseline (s) | candidate (s) | speedup | RSS base→cand (MiB) | ΔRSS (MiB) | max load |
|---|---:|---:|---:|---|---:|---:|
| whiten16 | 1.684 | 1.671 | 1.008x | 752.6 → 755.4 | +2.8 | 5.32 |
| darken16 | 1.434 | 1.426 | 1.006x | 784.3 → 781.2 | -3.1 | 5.75 |
| enhance16 | 2.736 | 2.680 | **1.021x** | 957.3 → 870.5 | **-86.8** | 6.33 |
| despeckle16 | 1.306 | 1.275 | 1.024x | 732.2 → 727.2 | -5.0 | 6.33 |
| darken-faded16 | 2.718 | 2.867 | 0.948x（下記静穏再計測） | 878.3 → 843.4 | **-34.9** | 6.85 |
| enhance-faded16 | 3.141 | 3.087 | **1.018x** | 988.7 → 848.3 | **-140.4** | 7.50 |
| ocr1 | 1.251 | 1.259 | 0.994x | 528.5 → 535.3 | +6.8 | 7.50 |
| ocr16 | 7.370 | 7.413 | 0.994x | 1042.8 → 1058.7 | +15.9 | 8.42 |
| ocr32 | 15.254 | 15.342 | 0.994x | 1055.3 → 1060.9 | +5.6 | 8.06 |

`darken-faded16` 静穏再計測（開始時 load `2.18`、最大 `5.22`、5 ラウンド交互中央値）:

| workload | baseline (s) | candidate (s) | speedup | RSS base→cand (MiB) | ΔRSS (MiB) | max load |
|---|---:|---:|---:|---|---:|---:|
| darken-faded16 | 2.502 | 2.457 | **1.018x** | 867.1 → 835.5 | **-31.6** | 5.22 |

初回 `0.948x` はホスト負荷（6.85）起因のノイズであり、静穏再計測では `1.018x`・RSS `-31.6 MiB` を確認した。

### 総 CPU 時間（`os.wait4`、1 回ウォームアップ破棄・交互 3 ラウンド中央値）

| workload | 変更前 wall / CPU (s) | 変更後 wall / CPU (s) | CPU 差 | RSS 差 (MiB) |
|---|---|---|---:|---:|
| enhance16 | `3.7803` / `25.5867`（user `24.8791` + sys `0.7077`） | `3.7855` / `25.8172`（user `25.1611` + sys `0.6561`） | +0.9%（sys -7.3%） | **-89.04** |
| darken16 | `2.0533` / `13.0450`（user `12.5780` + sys `0.4670`） | `2.0918` / `13.2187`（user `12.7546` + sys `0.4641`） | +1.3%（sys -0.6%） | +0.12 |

### 4 ファイル OCR バッチ再利用ベースライン（PBI 08 根拠、`pdfukei-base`、`synth_single_dense.pdf` × 4）

| 実行形態 | 中央値 wall (s) | 中央値 CPU 合計 (s) | sys CPU (s) | ピーク RSS (MiB) |
|---|---:|---:|---:|---:|
| 個別 4 回起動（`single_4x`） | 6.4459 | 17.9739 | 0.7788 | 587.47 |
| 1 回バッチ起動（`batch_1x`） | 5.3398（**-1.1061s / 1.207x**） | 15.8114（**-2.1625s**） | 0.4988 | 584.03（-3.44） |

追加セッションあたり約 `369 ms` wall・約 `721 ms` CPU を削減できることを確認。

### GUI AI 提案プレビュー 16p → 5p OCR 計測（PBI 07 根拠、`pdfukei-base`、`orono-tiny`、`split16.pdf`）

1 回ウォームアップ破棄・交互 3 ラウンド中央値（`--no-split --ocr --direction ltr`、5p は `--drop-pages 4,5,6,7,8,9,10,11,12,13,14` で出力ページ `1,2,3,15,16`）:

| 実行形態 | 中央値 wall (s) | 中央値 CPU 合計 (s) | ピーク RSS (MiB) |
|---|---:|---:|---:|
| 全 16 ページ（`full_16p`） | 6.4147 | 36.8897 | 935.83 |
| 5 ページ限定（`sampled_5p`） | **2.4523（2.616x / -3.9624s）** | **11.3047（3.263x 削減）** | **833.67（-102.16）** |
