# PBI: `orono-tiny` を `0.2.6` から `0.2.9` へ更新する

> **ステータス**: `DONE`（PR にて検証・マージ）
> **作成日**: 2026-12-30
> **依存**: なし

## ユーザーストーリー
CLI / GUI で日本語スキャン PDF を OCR 処理する利用者として、最新の `orono-tiny` `0.2.9` を搭載した `pdfukei` を使いたい、なぜなら密な文字ページの OCR 処理速度とメモリ効率が大幅に改善され、極端な入力寸法での異常終了リスクも減るから

## ビジネス価値
- 上流 `orono-tiny` 0.2.7〜0.2.9 の最適化（密なページの認識バッチ並列分割・CTC softmax 高速化・RGB8 バッファ借用化・行 crop 高速経路・`CropGeometry` 共有）を取り込み、既存モデル・CLI/GUI 契約を変えずに OCR の体感速度とピーク RSS を改善する。
- 測定方法: `make ci` の全ガード・テスト通過、ローカル実モデル E2E（`e2e_orono_tiny`）通過、`cargo tree` による不変条件確認。

## BDD受け入れシナリオ

```gherkin
Scenario: 既存の orono-tiny 固定モデルで高速化版 OCR が正常に動作する
  Given Cargo.toml が orono-tiny = "=0.2.9" に固定され、ローカルに検証済み v0.2.6 互換の 4 モデルファイルがある
  When 利用者が --ocr --ocr-engine orono-tiny で見開きスキャン PDF を処理する
  Then 処理が成功し、出力ページ数・エンジン名 orono-tiny・モデル名 tiny が従来契約どおり返る
  And 空の白紙ページでは認識テキストが返らない

Scenario: 改ざん・不正なモデルファイルと禁止依存を確実に拒否する
  Given orono-tiny = "=0.2.9" のモデル検証と Cargo.lock ガードが有効である
  When チェックサム不一致のモデルファイルで初期化を試みる
  Then ChecksumMismatch エラーで期待 SHA-256 を明示して失敗する
  And Cargo.lock の orono-tiny 依存ツリーに ureq や ort 系ネイティブランタイムが含まれない
```

## 受け入れ基準
- [x] `Cargo.toml` が `orono-tiny = "=0.2.9"` に exact pin されている
- [x] `tests/guards/architecture_guard.rs` に `orono-tiny = "=0.2.9"` の exact pin ガードテストがある
- [x] `Cargo.lock` の `orono-tiny` が `0.2.9` で、`tract-onnx` は `0.23.11` 単一バージョン、`serde_json` に `preserve_order` が有効化されていない、`orono-tiny` に `ureq` / `ort` / `ort-sys` / `onnxruntime` 依存がない
- [x] `scripts/ocr-models-orono-tiny.json` および `src/ocr/orono_model_store.rs` のリビジョン・4 ファイル SHA-256 と `orono-tiny 0.2.9` が完全一致する
- [x] `README.md` の現行記載（`orono-tiny` バージョン）と `CHANGELOG.md` の `[Unreleased]` が更新されている（過去の `docs/release-metrics/`・設計書は履歴として不変）
- [x] `make ci` および `PDFUKEI_TEST_ORONO_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_orono_tiny` が全件パスする（スキップなし）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_orono_tiny.rs`: ローカルキャッシュの実モデルを `PDFUKEI_TEST_ORONO_MODEL_DIR` に渡して全テストを実行（スキップさせない）し、見開き PDF の `--ocr` / 既定エンジン / `warmup_once` 冪等性 / 白紙ページ / 不正 variant を確認する

### 統合テスト
- `tests/guards/architecture_guard.rs`: `orono-tiny` exact pin ガード新規追加、`lockfiles_have_no_native_runtime_or_orono_download`
- `tests/guards/model_manifest_parity.rs`: マニフェストと `src/ocr/orono_model_store.rs` の三者一致
- `tests/guards/load_analyze_parity.rs`: パッケージ版は `0.10.4` のままのため golden FNV-1a が移動しないこと

### 単体テスト
- `src/ocr/engines/orono_tiny.rs`: `to_raw_line`・`build_backend_and_local_differ_only_in_download_permission`
- `src/ocr/orono_model_store.rs`: `pinned_crate_rejects_files_with_unexpected_digest_using_our_detector_digest`（`orono_tiny 0.2.9` が期待 SHA-256 で `ChecksumMismatch` を返すこと）

## 実装アプローチ
- **Outside-In**: まず `tests/guards/architecture_guard.rs` に `orono-tiny = "=0.2.9"` ガードを追加して RED を確認し、`Cargo.toml` 更新 + `cargo update -p orono-tiny` で GREEN にしたあと、ドキュメント更新・実モデル E2E・`make ci` で検証する
- **Red-Green-Refactor**: ガード失敗（RED）→ クレート更新（GREEN）→ 差分確認・不要変更の整理
- **リファクタリング**: 0.10.5 スコープ外（`with_page_memory_budget_bytes` 採用等は 0.10.6 で実施）

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`14 → 15 → 16` の先頭）
- テスタビリティ: `~/Library/Caches/pdfukei/ocr-models/orono-tiny` に検証済み 4 ファイルが存在する。CI では実モデル E2E は opt-in のまま維持し、モデル不要のユニット・ガードテストで検証する
- 非機能要件: `orono-tiny 0.2.9` の MSRV は `1.92`（ローカル `rustc 1.101.0`）。`tract-onnx = "=0.23.11"` を維持し、外部通信・ネイティブ依存を増やさない
- 0.10.6 への申し送り: `OronoConfig::with_page_memory_budget_bytes` による並列 OCR メモリ上限設定の採否・チューニングは 0.10.6 で検討する

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-30）
```bash
grep -rn "orono-tiny\|orono_tiny" Cargo.toml src/ tests/ README.md scripts/
```
確認結果:
- `Cargo.toml` は `orono-tiny = "=0.2.6"` に固定されており、**`0.2.9` は未導入**。
- `tests/guards/architecture_guard.rs` には `doc-restoration` 用の exact pin ガードはあるが、`orono-tiny` 用の `Cargo.toml` exact pin ガードは未実装（lockfile の `ureq` 禁止ガードは既実装）。
- 上流 `orono-tiny 0.2.9` の `src/manifest.rs` の `OFFICIAL_HF_REVISION` および 4 ファイル SHA-256 は `src/ocr/orono_model_store.rs` と完全一致することを確認済み。

### 実装手順
1. `tests/guards/architecture_guard.rs` に `orono_tiny_is_exact_pinned_without_download_or_native_features`（`orono-tiny = "=0.2.9"` 検査）を追加し、`cargo test -p pdfukei --test guards orono_tiny_is_exact_pinned` で RED を確認する
2. `Cargo.toml` の `orono-tiny = "=0.2.6"` を `orono-tiny = "=0.2.9"` に更新し、`cargo update -p orono-tiny` を実行する
3. `cargo tree -i tract-onnx`、`cargo tree -e features -i serde_json` で単一 `tract-onnx v0.23.11` と `preserve_order` 無効を確認する
4. `README.md`（228 行付近の `orono-tiny` `0.2.6` → `0.2.9`）と `CHANGELOG.md` の `## [Unreleased]` を更新する
5. `make ci` と `PDFUKEI_TEST_ORONO_MODEL_DIR="$HOME/Library/Caches/pdfukei/ocr-models/orono-tiny" cargo test -p pdfukei --test e2e e2e_orono_tiny` を実行して全件パスを確認する

### 落とし穴
- `cargo update -p orono-tiny` はネットワークアクセスを伴うため、他依存が巻き上がっていないか `git diff Cargo.lock` を必ず確認する
- `docs/release-metrics/`・`docs/ocr-performance.html`・`docs/superpowers/specs/` の `0.2.6` 表記は過去の実測・設計履歴のため書き換えない
- `src/ocr/orono_model_store.rs` のテスト用コメントや `OronoConfig::default()` に破壊的変更はないが、`with_page_memory_budget_bytes` など新機能の導入は 0.10.6 の対象なのでここでは行わない

## Definition of Done
- [x] 全BDDシナリオが自動テスト（実モデル E2E + ガード + ユニットテスト）として実装・実行されパスする
- [x] `make ci` が全件パスする
- [x] 依存不変条件（`tract-onnx 0.23.11` 単一、`serde_json/preserve_order` 無効、`ureq`/`ort` 非依存）を確認済み
- [x] `README.md` / `CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し、台帳を更新済み
- [ ] PR 経由で CI グリーン確認後に `main` へマージ済み（本 PR マージで完了）
