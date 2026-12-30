# バックログ台帳: v0.10.5 依存最新化ラウンド（2026-12-30）

出所: 2026-12-30 ユーザー依頼。`orono-tiny`（`0.2.6` → `0.2.9`）および `doc-restoration`（`0.3.0` → `0.4.1`）のバージョンアップに伴い、`pdfukei` 0.10.5 として両クレートおよびワークスペース内の Rust 依存クレートを互換最新安定版へ更新し、動作確認後にリリースする。

## スコープと不変条件

- **0.10.5 の対象**: `orono-tiny = "=0.2.9"` への更新、`doc-restoration = "=0.4.1"` への更新・追随、残りの互換最新安定版 Rust 依存クレート更新、回帰・実モデル E2E・`.app` バンドル検証、および `v0.10.5` リリース。
- **0.10.6 へ延期する項目（本ラウンドでは触らない）**:
  - `orono-tiny` 0.2.7+ の `OronoConfig::with_page_memory_budget_bytes` 採用・メモリ/並列度チューニング
  - `doc-restoration` 0.4.x の `restore_batch` 導入や並列度チューニング、および追加リファクタリング
  - プレリリース版メジャー更新（`rustls 0.24.0-dev.*`、`tauri 3.0.0-alpha.*`）
- **不変条件**:
  - 無劣化クロップ分割（I1）/ ピュア Rust（I3・外部 PDF ライブラリ・`ort`/`ort-sys`/`onnxruntime` 禁止）/ ゼロビルド GUI（I4）/ CLI・GUI ロジック共有（I5）/ CLI ファースト（I6）/ ネットワーク境界（I7、`orono-tiny`・`doc-restoration` からの `ureq` 依存禁止）
  - `serde_json` の `preserve_order` feature は無効を維持する（golden JSON キー順序契約）
  - `tract-onnx` 系は `0.23.11` 単一バージョンを維持する（重複・性能退行回避）
  - `orono-tiny` と `doc-restoration` の exact pin とモデルマニフェスト / SHA-256 三者一致を維持する
  - 既存の `ON HOLD` PBI（`2026-12-04-01` / `2026-12-04-02`）は触らない
- **検証コマンド**: `make ci`（サンドボックス内、必要時 `RUSTC_WRAPPER=""`）、実モデル E2E（`e2e_orono_tiny` / `e2e_super_res`）、リリース前に `make e2e-app` と `cargo publish -p pdfukei --dry-run --locked`。
- **実行方式**: 3 件とも `Cargo.toml` / `Cargo.lock` / `CHANGELOG.md` を共有するため、厳格な直列（Phase 4A Sequential）で `14 → 15 → 16` の順に 1 PBI = 1 PR で消化する。

## RICE 表（実行順）

基準: Reach = 1〜10、Impact = 3 実害 / 2 大 / 1 中 / 0.5 小、Confidence = 1.0 コード確認済み / 0.8 設計判断残存、Effort = SP。RICE = R×I×C/E。

| 実行順 | PBI | タイトル | 依存 | R | I | C | E (SP) | RICE | 種別 | 状態 |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | [14](archive/2026-12-30-14-feat-upgrade-orono-tiny-0-2-9.md) | `orono-tiny` を `0.2.6` から `0.2.9` へ更新する | なし | 8 | 2 | 1.0 | 2 | 8.0 | feat | `DONE` |
| 2 | [15](archive/2026-12-30-15-feat-upgrade-doc-restoration-0-4-1.md) | `doc-restoration` を `0.3.0` から `0.4.1` へ更新・追随する | PBI 14 | 5 | 2 | 1.0 | 3 | 3.3 | feat | `DONE` |
| 3 | [16](archive/2026-12-30-16-chore-update-rust-workspace-deps.md) | ワークスペースの残り Rust 依存クレートを互換最新安定版へ更新する | PBI 15 | 8 | 1 | 1.0 | 2 | 4.0 | chore | `DONE` |

## 依存マップ

- `14` → `15` → `16`（全件 `Cargo.toml`・`Cargo.lock`・`CHANGELOG.md` を共有するため直列実行）
- `16` 完了後、`chore/release-0-10-5` PR でバージョン更新（`0.10.4` → `0.10.5`）・`golden` `/Producer` 再ピン・リリース前実機検証（`make ci` / 実モデル E2E / CLI release バイナリ検証 / `make e2e-app` / `cargo publish --dry-run --locked`）を行い、マージ後に `v0.10.5` タグを push する。

## 上流リリース事前確認サマリー（2026-12-30）

- **`orono-tiny 0.2.9`**（`0.2.6` からの差分）:
  - 公開 API の破壊的変更なし。
  - 密なページの認識バッチ並列分割（127 行頁でページ中央値 -48.7%・認識 -62.1%・RSS -18.1%）、CTC softmax 高速化、行 crop RGB 内部画素高速経路、`CropGeometry` 共有、RGB8 借用化（`Cow`）、極端な入力寸法での panic 防止。
  - 固定 Hugging Face リビジョン（`c099dc2d03286baaf9605e90c12b2843df8b488c`）および 4 ファイルの SHA-256 は `src/ocr/orono_model_store.rs` / `scripts/ocr-models-orono-tiny.json` と完全一致。
  - `tract-onnx = "=0.23.11"`、既定 feature に `ureq`/`ort` なし、`rust-version = "1.92"`（ローカル `rustc 1.101.0`）。
- **`doc-restoration 0.4.1`**（`0.3.0` からの差分）:
  - `pdfukei` が利用する公開 API シグネチャ（`ModelManifest`・`ModelSpec`・`RegionPolicy`・`RestorationError`・`RestorationMethod`・`RestoreRequest`・`Restorer`・`RestorerConfig`・`ScaleMode`・`TextRegionConfig`）はソース互換。
  - `0.4.0` の semver 破壊的変更は挙動差（行並列化・van Herk dilate・union-find・256 行バンド縦 box blur・内製 Catmull-Rom 2x による画素レベルの丸め差および `mask_stats.mean_weight` の最終 ULP 差）。
  - `RestorerConfig { threads: 0, .. }` のため、`0.4.x` の `RowParallelGuard` 行並列が自動で有効化される。
  - 上流実測で ONNX タイル推論経路が -3.4%〜-8.1%・max RSS -4.2〜-16.0 MB、古典経路が 4.56x〜6.29x 高速化。
  - 公式 `v0.1.0` モデル（`text-first-2x-t128-v0.1.0`、`doc-restoration-2x-textfirst-t128-v0.1.0.onnx`、567,351 B、SHA-256 `65cd0e2a8b2a9dcf2b853e21c089ce4304ea7fd6e5568fe0fd7cbb9a043401f3`）は不変。
  - `tract-onnx = "=0.23.11"`、既定 feature に `ureq`/`ort` なし。

## ラウンド完了記録（2026-12-30）

全 3 PBI（14 → 15 → 16）を実装・検証し、`pbi/archive/` へ移動済み。次は `chore/release-0-10-5` PR で `v0.10.5` のバージョン更新・実機検証・リリースを行う。

### 0.10.6 への申し送り
- `orono-tiny` 0.2.7+ の `OronoConfig::with_page_memory_budget_bytes` 採用と並列 OCR メモリ/並列度チューニング
- `doc-restoration` 0.4.x の `Restorer::restore_batch` 活用・スレッド数チューニング・ベンチマーク比較拡張
- その他リファクタリング・性能最適化
