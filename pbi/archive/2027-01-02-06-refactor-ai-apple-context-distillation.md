# PBI-2027-01-02-06: Apple Intelligence コンテキスト蒸留経路の統一と `sampled_page_indices` SSOT 化

- **ステータス**: DONE
- **台帳**: [2027-01-02-03-backlog-evidence-driven-round3.md](../2027-01-02-03-backlog-evidence-driven-round3.md)
- **RICE**: Reach 8 × Impact 2 × Confidence 0.95 / Effort 1.5 = **10.13**

## ユーザーストーリー

Apple Intelligence（`auto` / `apple`）で長い日本語スキャン PDF を処理する利用者として、ノイズ行が先に 1,500 文字の予算を使い切って表紙タイトルが欠落する二重切り詰めを防ぎたい。またサンプリング対象ページの定義を `sampled_page_indices` の単一情報源に統一して PBI 07 の OCR ページ限定と完全一致させたい。

## 根本原因

`src/pipeline.rs::suggest_metadata_for_pages` が `metadata_context(pages)`（ノイズ行込み・上限 1,500 文字）を先に生成してから `AppleAdvisor::suggest`（`distill_apple_context(..., 900)`）へ渡す二重切り詰めを行っていたため、`sample_apple_context` が本番経路で未使用となり、表紙にノイズ行が多い文書ではタイトルが蒸留前に切り落とされていた。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: `sampled_page_indices` SSOT と疎配列一致
- **Given** 総ページ数 `0, 1, 5, 6, 12, 21` の文書
- **When** `sampled_page_indices` と `sample_apple_context` を呼び出す
- **Then** 5 ページ以下は全ページ、6 ページ以上は `[0, 1, 2, N-2, N-1]` を返し、中間ページを空文字にした疎配列でも `sample_apple_context` の出力が完全一致する

### シナリオ 2: Apple 経路での蒸留優先とフル文脈フォールバック維持
- **Given** ページ 1 先頭に約 1,400 文字のノイズ行（`氏名`・`受験番号`・`評点`・`1 2 3 4 5`）と末尾に表紙タイトルを持つ 6 ページ文書
- **When** `suggest_for_pages_using` を `AiProvider::Auto` で呼び出す
- **Then** `metadata_context` では欠落するタイトルが Apple へ渡る蒸留文脈（900 文字以下）に残り、ノイズ行は除去される。Apple 失敗時は従来どおり `metadata_context` 上で構造化エラーコード付きヒューリスティックへ縮退する

## テスト戦略・負の証明・実機正の証明

- 単体テスト: `sampled_page_indices_covers_boundaries`、`sample_apple_context_matches_sparse_sampled_pages`、`suggest_for_pages_distills_noise_before_truncation_for_apple_and_preserves_full_fallback`
- 負の証明: `suggest_for_pages_using` の `Auto` 分岐で一時的に `&full_context` を Apple に渡したところ、`title must survive noise distillation` で FAILED 確認後、原状復帰
- 実機正の証明: `make e2e-real-apple` 3/3 通過・スキップゼロ（`e2e_explicit_apple_never_silently_falls_back` 12.86s / `e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow` 4.68s / `e2e_auto_never_touches_the_network` 9.72s）

## DoD

- [x] `src/ai/heuristic.rs`: `sampled_page_indices` 追加、`sample_context_with_limit` / `sample_apple_context` 統一
- [x] `src/ai/mod.rs`: `suggest_for_pages` / `suggest_for_pages_using` 追加、`APPLE_UNAVAILABLE_NOT_COMPILED` 共有化
- [x] `src/pipeline.rs`: `suggest_metadata_for_pages` を `suggest_for_pages` へ委譲し未使用 import 整理
- [x] 負の証明完了
- [x] `make e2e-real-apple`（3/3）・`make ci` 通過
