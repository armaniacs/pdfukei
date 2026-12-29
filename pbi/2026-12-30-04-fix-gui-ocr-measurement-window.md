# PBI: GUI OCR 計測の elapsed 窓を backend 構築後へ戻す

> **ステータス**: `TODO`（未実装）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei GUI の保守担当として、バッチの OCR 計測レポートの elapsed が OCR 推論区間のみを測る旧契約のままであってほしい、なぜなら PR #193 の `extract_with_progress_and_cancel` は `Instant::now()` を `build_backend_with_progress` の前に移したため、モデルダウンロード／初期化の時間が elapsed に算入され、旧 `extract_ocr_after_split` の計測窓と比較できなくなり、同ヘルパの doc「same elapsed window」も実態と食い違っているから。

## 優先度
- 台帳: PBI 04（RICE 2.0: R2 I1 C1.0 E1 / 出所: PR #193 レビュー Suggestion 4）
- 依存関係: なし
- 分類: fix（計測値の契約回帰修正。新失敗モードなし・返却結果不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `gui/src-tauri/src/ocr.rs:108-131` `extract_with_progress_and_cancel`: `:117` で `let started = Instant::now();` が `build_backend_with_progress(...)`（`:118` 付近）より前
- 旧実装: `extract_with_progress` が backend を構築した後で `pipeline::extract_ocr_after_split`（`src/pipeline.rs:38-56`）を呼び、同関数内で `Instant::now()` を開始して `OcrMeasurement::accumulate(ocr_measurement, &result, started.elapsed())`
- 現実装は backend 構築（モデル未取得時はダウンロード約 100 MiB 級を含む）の時間が計測 elapsed に算入される。計測は成功時の `OcrMeasurement`（バッチ計測レポート）に影響
- 同関数の doc コメントは「Measurement accumulation matches the shared `extract_ocr_after_split` core exactly (success-only, same elapsed window)」と書くが、窓の開始点が異なるため嘘になっている
- `extract_with_progress`（preview 用の非 cancel 版）も同ヘルパへ委譲しているため、影響はバッチと suggestion preview の両方

## ビジネス価値
- 計測レポートの elapsed が backend 構築・モデルDL に汚染されず、旧計測・CLI 側 `extract_ocr_after_split` と同一の計測窓で比較できる（測定方法: 計測窓の開始点を action テストまたは構造 pin で固定し、成功時のみ accumulate する契約も維持）
- doc と実装が一致し、読み手が計測契約を誤解しない

## BDD受け入れシナリオ

```gherkin
Scenario: backend 構築時間が OCR elapsed に算入されない
  Given backend 構築に時間がかかる条件（モデルDL・初期化）がある
  When extract_with_progress_and_cancel を実行する
  Then OcrMeasurement の elapsed は backend 構築ではなく OCR 推論区間を測る

Scenario: 正常系の返却結果と計測成功条件は不変
  Given 通常の OCR 実行がある
  When OCR を実行する
  Then OcrDocumentResult と計測件数（pages/lines）は現行と同一で、失敗時は accumulate しない
```

## 受け入れ基準
- [ ] `Instant::now()` を `build_backend_with_progress` の後へ移動し、elapsed 計測開始点を旧 `extract_ocr_after_split` と同一にする
- [ ] 計測窓をテストで pin する（例: 構築に遅延を注入できるテストダブル、または構造 pin。行動テストで「構築時間が elapsed に入らない」ことを検証できる範囲で）
- [ ] doc コメントの「same elapsed window」が実態と一致する
- [ ] 成功時のみ accumulate・失敗時は計測を触らない既存契約は不変
- [ ] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/src-tauri 変更のため）

## テスト戦略
- 単体（`gui/src-tauri/src/tests.rs`）: 計測窓の開始点 pin。`build_backend_with_progress` の構築に時間がかかるスタブ/注入が難しければ、抽出した計測ヘルパの開始点を行動テストで固定する（例: 構築区間と計測区間を分離した `extract_with_progress_and_cancel` の構造 pin ＋ 成功時 accumulate の既存テスト）
- 回帰: 既存の OCR 測定関連テスト（`MEASUREMENT_SLOT_TEST_LOCK` 配下のテストを含む）を無変更で通過させる
- 負の検証: `started` の位置を構築前へ戻す → 追加テストが FAIL → 復元後 PASS（コミットには含めない）
- e2e: `make e2e-app`

## 見積もり
- 1 SP（根拠: `Instant::now()` の 1 行移動＋pin テスト。新規依存なし）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "Instant::now\|extract_with_progress_and_cancel\|build_backend_with_progress" gui/src-tauri/src/ocr.rs
grep -n "extract_ocr_after_split\|OcrMeasurement::accumulate" src/pipeline.rs src/ocr/measurement.rs
```
既実装確認済み（2026-12-30 実測）: `gui/src-tauri/src/ocr.rs:117` の `Instant::now()` が backend 構築前にある（未対処）。

### 実装手順
1. Outside-In: 計測窓の RED テストを先に書く（backend 構築に要した時間が elapsed に混入することを示す、または開始点の構造 pin）
2. `Instant::now()` を `build_backend_with_progress` の直後へ移す
3. doc コメントを実態に合わせる
4. 既存 OCR テスト無変更で green を確認、fmt / clippy を通す

### 落とし穴
- `extract_with_progress`（preview 用）は `extract_with_progress_and_cancel(..., None)` へ委譲しているため、修正は 1 箇所で両方に効く
- 計測は成功時のみ（`?` の後で `OcrMeasurement::accumulate`）。エラー時に accumulate しない既存順序を崩さない
- `build_backend_with_progress` の戻り値は `Result<Box<dyn OcrBackend>>`。テストダブル注入のために本番 API を変えない
- グローバル計測スロットのテスト直列化（`MEASUREMENT_SLOT_TEST_LOCK`）は既存のまま使う

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑
- [ ] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
