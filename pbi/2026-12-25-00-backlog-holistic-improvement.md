# バックログ台帳: 大局的コード改善ラウンド（2026-12-25）

出所: 2026-12-25 の `holistic-code-improvement`（`holistic-code-review` を内包）で検出した 5 テーマを RICE 採点し、外部挙動を変えないリファクタリング PBI 5 件へ垂直スライス化したラウンド台帳。前ラウンドまでの台帳は追記型で保持する。

## スコープと不変条件

- 目的は DRY / SoC / 拡張性 / 堅牢性の構造改善であり、機能追加・出力仕様変更は行わない。
- 無劣化既定分割（`I1`）・純 Rust（`I3`）・ゼロビルド GUI（`I4`）・CLI/GUI コア共有（`I5`）・CLI-first（`I6`）・ネットワーク境界（`I7`）を維持する。
- 既存の出力 PDF バイト、CLI JSON、エラー文言、設定 JSON、警告文言、進捗通知を回帰テストで固定する。
- GUI/コア変更は `RUSTC_WRAPPER="" make ci` を通す。

## 検証コマンド（フェーズ0）

- 型検査: 独立コマンドなし（`cargo clippy --all-targets` に内包）
- lint: `make check`（fmt check / clippy `-D warnings` / JS・Python・shell・JSON 検査）
- テスト: `make test`（`cargo nextest run --workspace`、未導入時 `cargo test --workspace`）
- ビルド: `make build`（CLI）/ `scripts/build-macos-app.sh`（GUI `.app`）
- E2E: `make e2e`（`make e2e-cli` + `make e2e-app`）
- 最終ゲート: `RUSTC_WRAPPER="" make ci`
- ベースライン: `RUSTC_WRAPPER="" make ci` green（730 tests passed / 0 failed、テストサマリ 38.297 秒）

## ファイル所有権と並列性

- 03: `src/ocr/model_store.rs`、`src/ocr/orono_model_store.rs`、`src/clean/super_res_model_store.rs`、`src/ocr/engines/orono_tiny.rs`、`src/clean/super_res.rs`、関連テスト
- 04: `src/clean/enhance.rs`、`src/preview.rs`、`src/ocr/model_store.rs` 等は触らず、関連テスト
- 05: `src/detector/mod.rs`、関連テスト
- 06: `gui/src-tauri/src/{main,preview,ai,batch}.rs`、関連テスト
- 07: `src/clean/enhance.rs`（モジュール分割）、関連テスト
- 04 と 07 は `src/clean/enhance.rs` を共有するため直列（04 → 07）。03 / 05 / 06 はファイル非重複のため並列化可能だが、本ラウンドは統合側で逐次実装しバッチ境界ごとに全体検証を行う。

## RICE 表（全候補・同一基準）

基準: Reach = 1〜10、Impact = 1（中）/ 2（大）/ 3（最大）、Confidence = 0.0〜1.0、Effort = 相対工数（SP）。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | テーマ | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---|---|
| 1 | [2026-12-25-03-refactor-pinned-model-store-unification.md](archive/2026-12-25-03-refactor-pinned-model-store-unification.md) | ピン留めモデルストアの二重実装 | 3 | 8 | 2 | 0.90 | 3.0 | **4.80** | なし |
| 2 | [2026-12-25-04-refactor-super-res-resolution-boundary.md](archive/2026-12-25-04-refactor-super-res-resolution-boundary.md) | 超解像解決の暗黙 I/O とプレビュー境界 | 3 | 9 | 2 | 0.75 | 3.0 | **4.50** | なし（07 とファイル共有） |
| 3 | [2026-12-25-05-refactor-detector-split-branches.md](archive/2026-12-25-05-refactor-detector-split-branches.md) | detector の LR/TB 判定・白紙判定重複 | 2 | 7 | 1 | 0.95 | 2.0 | **3.33** | なし |
| 4 | [2026-12-25-06-refactor-gui-option-assembly.md](archive/2026-12-25-06-refactor-gui-option-assembly.md) | GUI バックエンドのオプション変換重複 | 3 | 8 | 1 | 0.90 | 3.0 | **2.40** | なし |
| 5 | [2026-12-25-07-refactor-layer2-enhance-modules.md](archive/2026-12-25-07-refactor-layer2-enhance-modules.md) | Layer 2 `enhance.rs` モノリス | 5 | 9 | 1 | 0.80 | 5.0 | **1.44** | 04 の後推奨（ファイル共有） |

純 RICE 順: 03 → 04 → 05 → 06 → 07。逸脱・依存による入替なし（07 は最下位かつ 04 の後で自然）。

## 実行順

**03（DONE） → 04（DONE） → 05（DONE） → 06（DONE） → 07（DONE）**

## 実行結果

- 03: DONE・アーカイブ済み。`PinnedStoreSpec` / `PinnedStoreContext` / `resolve_pinned_store` を `src/ocr/model_store.rs` に追加し、`orono_model_store` と `super_res_model_store` を共通仕様へ移行。文字列 `replace` 依存のエラー付け替えを廃止し、エラー文言・探索順・進捗・オフライン規則のパリティテストを追加した。
- 04: DONE・アーカイブ済み。`apply_layer2_pages` からモデル解決を除去し、`prepare_layer2_pages` の後でラッパーが明示解決して注入する構造にした。プレビュー API へモックバックエンド注入経路と `pre_layer_split_options` 共通化を追加し、未キャッシュ時の既存挙動は維持した。
- 05: DONE・アーカイブ済み。`blank_page_decision` と `analyze_spread_regions` を抽出し、白紙判定・LR/TB 見開き判定の重複を除去した。パリティテストを追加した。
- 06: DONE・アーカイブ済み。`resolve_gui_split_options` を追加し、inspect / preview / dewarp / speculative / suggest / batch の変換を統一。バッチの失敗処理3重複を1経路に集約した。
- 07: DONE・アーカイブ済み。`src/clean/enhance.rs` を `enhance/{mod,filters,raster,post_dewarp,tests}.rs` に分割し、`apply_layer2_pages` から dewarp・超解像・エンコードの段階を補助関数へ抽出した。
- 最終検証: `RUSTC_WRAPPER="" make ci` green（737 tests passed / 0 failed、テストサマリ 30.854 秒）、`make e2e-app` green（macOS `.app` リリースビルド・Info.plist / 同梱 OCR・超解像モデル検証）。

## 積み残しセクション

なし（5 テーマすべて候補化。出力制限による取りこぼしなし）。

## 台帳送りと再検討トリガー

- なし（5 候補すべて今回ラウンドで処理する）。
- `pbi/2026-12-20-14-feat-preview-compare-slider.md` は READY だが「`pdfukei` 0.10.0 以降」指定のため、今回ラウンドの候補には含めず保留を継続（オーナー判断待ち）。
- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `02` は `ON HOLD` 継続。
- PBI-04 の「プレビュー初回に未キャッシュモデルを自動取得してよいか」は挙動変更の判断事項として保留（本ラウンドでは現状維持）。
- DoD 反映漏れの `pbi/archive/2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md` は両スライス実装済み・`make ci` green を確認のうえチェック更新・アーカイブ済み。
