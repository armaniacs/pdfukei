# PBI: `orono-tiny` を `0.2.9` から `0.2.10` へ更新する

> **ステータス**: `DONE`
> **台帳**: [2027-01-02-04-backlog-evidence-driven-round4.md](../2027-01-02-04-backlog-evidence-driven-round4.md)
> **作成日**: 2027-01-02
> **依存**: なし

## ユーザーストーリー
CLI / GUI で日本語スキャン PDF を OCR 処理する利用者として、最新の `orono-tiny` `0.2.10` を搭載した `pdfukei` を使いたい、なぜなら検出器グラフと CTC デコードの最適化により、既存モデル・出力契約を変えずに OCR の処理時間とピーク RSS が改善されるから

## ビジネス価値
- 上流 `orono-tiny` 0.2.10 の最適化（検出器 expand 活性化の `TransposeBiasRelu` 融合・LayerNorm affine の `LastAxisAffine` 融合・マスク選択の `WhereScalar` 融合・CTC argmax の NEON 化）を取り込み、既存モデル・CLI/GUI 契約を変えずに OCR を高速化する。
- 上流リリース比較では全 46 ページでテキスト・行数・CER が一致し、ページ中央値が合成 -9.1% / 32 行 -11.0% / 127 行 -6.1%、検出中央値 -13.2〜-14.3%、ピーク RSS -0.5〜-3.5%。
- 測定方法: `make ci` 全ガード・テスト、ローカル実モデル E2E（`e2e_orono_tiny`）スキップゼロ、固定合成データセット 31 ケース parity、交互 5 ラウンド bench。

## BDD受け入れシナリオ

```gherkin
Scenario: 既存の orono-tiny 固定モデルで 0.2.10 の OCR が正常に動作する
  Given Cargo.toml が orono-tiny = "=0.2.10" に exact pin され、ローカルに検証済みの 4 モデルファイルがある
  When 利用者が --ocr --ocr-engine orono-tiny で見開きスキャン PDF を処理する
  Then 処理が成功し、出力ページ数・エンジン名 orono-tiny・モデル名 tiny と認識テキストが従来契約どおり返る

Scenario: 改ざん・不正なモデルファイルと禁止依存を確実に拒否する
  Given orono-tiny = "=0.2.10" のモデル検証と Cargo.lock ガードが有効である
  When チェックサム不一致のモデルファイルで初期化を試みる
  Then ChecksumMismatch エラーで期待 SHA-256 を明示して失敗する
  And Cargo.lock の orono-tiny 依存ツリーに ureq や ort 系ネイティブランタイムが含まれない
```

## 受け入れ基準
- [x] `Cargo.toml` が `orono-tiny = "=0.2.10"` に exact pin されている
- [x] `tests/guards/architecture_guard.rs` の exact pin ガードが `=0.2.10` を検査する
- [x] `Cargo.lock` の `orono-tiny` が `0.2.10` で、`tract-onnx` は `0.23.11` 単一、`serde_json` に `preserve_order` が有効化されていない、`orono-tiny` に `ureq` / `ort` / `ort-sys` / `onnxruntime` 依存がない
- [x] `scripts/ocr-models-orono-tiny.json` および `src/ocr/orono_model_store.rs` のリビジョン・4 ファイル SHA-256 と `orono-tiny 0.2.10` が完全一致する（上流 `manifest.rs` は 0.2.9 と同一）
- [x] 固定合成データセット 31 ケース parity が完全一致する
- [x] `README.md` の現行記載と `CHANGELOG.md` の `[Unreleased]` が更新されている
- [x] `make ci` および `PDFUKEI_TEST_ORONO_MODEL_DIR=... cargo test -p pdfukei --test e2e e2e_orono_tiny` が全件パスする（スキップなし）

## テスト戦略

### E2Eテスト
- `tests/e2e/e2e_orono_tiny.rs`: 実モデルを `PDFUKEI_TEST_ORONO_MODEL_DIR` に渡して全テスト実行（スキップなし）

### ガード・統合テスト
- `tests/guards/architecture_guard.rs::orono_tiny_is_exact_pinned_without_download_or_native_features`
- `tests/guards/model_manifest_parity.rs`
- `tools/perf/parity.py`: 31 ケース（PDF バイト 28＋OCR JSON 契約 3）

## 実装アプローチ
- Outside-In: exact pin ガードを `=0.2.10` に更新し、`Cargo.toml` / `Cargo.lock` を旧 `=0.2.9` へ一時復元した状態でガードが assertion failure（exit 101）で落ちる負の証明を確認 → `Cargo.toml` と `Cargo.lock` を 0.2.10 に更新して GREEN → README / CHANGELOG / 実モデル E2E / 31 ケース parity / `make ci`。
- モデルの固定リビジョンと 4 ファイルの SHA-256 は不変のため `src/ocr/orono_model_store.rs` と `scripts/ocr-models-orono-tiny.json` は変更しない。

## 実装者向け注記
- 上流 `orono-tiny 0.2.10` の `Cargo.toml.orig` は 0.2.9 と同一依存（`tract-onnx = "=0.23.11"` 等）。
- `cargo update -p orono-tiny --precise 0.2.10` の差分は `Cargo.lock` の `orono-tiny` 1 パッケージのみ。

## Definition of Done
- [x] 全 BDD シナリオが自動テスト（実モデル E2E + ガード + parity）として実行・パス
- [x] `make ci` が全件パス
- [x] 依存不変条件を確認済み
- [x] `README.md` / `CHANGELOG.md` 更新済み
- [x] PBI ファイルを `pbi/archive/` へ移動し台帳を更新済み
