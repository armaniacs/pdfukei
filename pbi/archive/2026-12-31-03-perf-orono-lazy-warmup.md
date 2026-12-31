# PBI: `orono-tiny` の冗長な起動時 warmup を省略し初回 OCR の固定費を削減する

> **ステータス**: `DONE`（ローカル検証済み・PR 未作成）
> **作成日**: 2026-12-31
> **依存**: なし

## ユーザーストーリー
CLI / GUI で単一ページや少ページのスキャン PDF に `--ocr` を使う利用者として、1 回のプロセス起動あたりの待ち時間を短縮したい、なぜなら現行の `orono-tiny` バックエンドは `plan_cache_capacity` を無効（既定 0）にしているにもかかわらず起動時に上流 `warmup()` のダミー検出 1 回＋認識 8 回を実行し、どのページにも再利用できない固定費だけを払っているから

## ビジネス価値
- 同一環境（Apple M1 8 コア / 16 GiB / release）の交互 3 ラウンド実測で、OCR 1p `1.535s → 1.276s`（**-16.9%**, -0.259s）、16p `11.037s → 10.849s`（-1.7%）、32p `22.023s → 21.604s`（-1.9%）を達成。
- 出力 PDF の SHA-256 は `synth_single_dense.pdf`・`synth_spread_16p.pdf` で v0.10.7 と完全一致（検出行数・信頼度・テキスト不変）。
- 測定方法: `scripts/benchmark-ocr-release.py` と同じ `wait4`/`ru_maxrss` 方式の交互ベンチマーク（`--ocr --direction ltr`）、固定合成データセット、`make ci` 全件。

## BDD受け入れシナリオ

```gherkin
Scenario: orono-tiny バックエンドは上流 warmup のダミー推論を実行しない
  Given OCR エンジンに orono-tiny が選択され plan_cache_capacity は既定値（0）である
  When 最初の OCR ページが処理される
  Then warmup_once は上流 warmup() を呼ばずに成功する
  And 最初の実ページが通常の guarded inference 経路で汎用プランを遅延構築する

Scenario: warmup 省略後も OCR の出力と既存契約が一致する
  Given 固定の合成 PDF（1p / 16p）がある
  When v0.10.7 と本変更の release バイナリで --ocr --direction ltr を実行する
  Then 出力 PDF の SHA-256 が完全に一致する
  And make ci の単体・統合・ガード・CLI E2E テストが全件パスする
```

## 受け入れ基準
- [x] `src/ocr/engines/orono_tiny.rs` の `warmup_once` は上流 `OronoOcr::warmup()` を呼ばず `Ok(())` を返し、理由（汎用プランで再利用価値がない・guarded な遅延構築経路）をコメントで明記している
- [x] 不要になった `warmed_up` フィールドを削除しても既存の `backend_warmup_is_idempotent_and_ignores_page_size` テスト契約を満たす
- [x] OCR 1p / 16p の出力 PDF SHA-256 が v0.10.7 と完全一致する
- [x] OCR 1p が `1.535s → 1.276s`（-16.9%）に短縮される（交互 3 ラウンド中央値）
- [x] `make ci` が全件パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 実モデルキャッシュを使った `--ocr --direction ltr` 実行で v0.10.7 と出力 PDF SHA-256 を比較（1p / 16p）
- 既存 `tests/e2e/e2e_orono_tiny.rs::backend_warmup_is_idempotent_and_ignores_page_size` が引き続き通ることを確認

### 統合テスト
- `tests/integration` の OCR 連携テスト（`make ci` に含まれる全件）が退行なくパスする

### 単体テスト
- 既存の `OronoBackend` / `compute_orono_tuning` / ページストリーミングテストが退行なくパスする

## 実装アプローチ
- **Outside-In**: ベースラインの 1p/16p/32p 実測と `OronoOcr::warmup()` の実装確認（`plan_cache_capacity = None` では汎用プランだけが作られ、8 回のダミー認識は再利用されない）から RED に相当する warmup 省略プロトタイプで効果を確認し、最終コードを確定
- **Red-Green-Refactor**: 出力 SHA-256 一致を先に確認し、`warmed_up` フィールドと未使用の分岐を整理

## 見積もり
1 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`orono-tiny = "=0.2.9"` の exact pin は不変）
- テスタビリティ: 既存の出力 PDF SHA-256 比較と `make ci` で退行検出
- 非機能要件: 起動時固定費 -0.259s（1p 比 -16.9%）。`pp-ocrv6` の warmup は対象外（同様の計測・契約確認が未実施）
- モデルの完全性検証は `OronoOcr::from_dir` の `verify_sha256` が引き続き担当し、通常推論経路も guarded inference を使う

## 実装者向け注記

### 現状コードの確認
（フェーズ0 確認済み・2026-12-31）
```bash
grep -n "fn warmup" ~/.cargo/registry/src/*/orono-tiny-0.2.9/src/lib.rs
```
確認結果:
- `OronoOcr::warmup()` は空ページの検出器を 1 回、`WARMUP_FRAMES × 2 orientation` の認識器ダミー推論を実行する。
- `plan_cache_capacity` は pdfukei で未設定（既定 0 = shape-generic プランのみ）のため、8 回のダミー推論は再利用される固定シェイププランを作らない。

### 実装手順
1. `OronoBackend::warmup_once` から `self.ocr.warmup()` 呼び出しを外し、`warmed_up` フィールドを削除する
2. `RUSTC_WRAPPER="" make ci` と OCR 出力 SHA-256 比較を実行する
3. 本 PBI を `DONE`（ローカル検証済み）とする

### 落とし穴
- `plan_cache_capacity` を将来 `Some(n > 0)` に変更する場合は warmup の再導入を実測で判断すること（固定シェイププランが再利用されるため）
- `pp-ocrv6` の warmup はページサイズ依存のため本 PBI では触らない

## Definition of Done
- [x] 全BDDシナリオが実測・テストで検証済み
- [x] `make ci` が全件パスする
- [x] CHANGELOG.md 更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（PR 未作成）
