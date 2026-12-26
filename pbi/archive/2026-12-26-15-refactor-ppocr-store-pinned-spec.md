# PBI: PP-OCRv6 モデルストアをピン留めストア共通層へ統合し可用性判定を一致させる

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 10・model_store 50 / orono 14 / super_res 10 / guard 4 passed）

## ユーザーストーリー
OCR モデルのローカル利用可否に依存する機能を使う利用者・保守担当として、モデルストアの解決規則と環境解決が1つの実装に統一され、壊れたマニフェストや改ざんキャッシュを「利用可能」と誤判定しないでほしい、なぜなら現在も PP-OCRv6 側に並列実装が残り、解決処理と可用性判定が異なる規則で動いているから

## 優先度
- 順位: 10 / 10。RICE 1.12（Reach=4 / Impact=2 / Confidence=0.70 / Effort=5.0）
- 依存: なし
- 対象: `src/ocr/model_store.rs`、`src/ocr/orono_model_store.rs`、`src/clean/super_res_model_store.rs`、関連テスト

## 背景（レビュー実測）
- 環境解決の重複: `ModelStoreContext::from_process_env`（`src/ocr/model_store.rs:240-261`）と `PinnedStoreSpec::context_from_process_env`（`:703-724`）+ `env_is_truthy`（`:696-700`）が同じ env 読み・オフライン真偽値解釈を別実装で持つ。
- 可用性判定の乖離: `is_pp_ocr_model_available_locally`（`:1033-1071`）はレイアウト3種をインライン展開し `validate_stage_files`（非空のみ）で判定するが、解決側の `validate_explicit_or_env_dir` / `ensure_explicit_dir_root`（`:434-448`, `:950-970`）は `verify_optional_sha256_manifest` を行い、キャッシュ側（`:527-531`, `:807-824`）は SHA-256 を検証する。結果として不正な `SHA256SUMS` や改ざんキャッシュをローカル可用と誤判定し、オフライン実行時に解決が失敗する。
- レイアウト探索の重複: インライン `root_ok`（`:1038-1049`）と `find_variant_layout_in_root`（`:976-1003`）。
- エラードメイン漏れ: 共有層の `validate_nonempty_files`（`:1017,1023`）・`ensure_cached_assets`（`:600-605`）が `PdfukeiError::OcrModel` を固定で返し、`PinnedStoreDomain::map_shared_error`（`:633-644`）が `OcrModel → SuperResModel` を呼び出し箇所ごとに再ラップしている（`:739-746,786-792,846`）。

## BDD シナリオ
1. Given PP-OCRv6 の明示ディレクトリに非空だが `SHA256SUMS` と不一致なファイルまたは不正マニフェストがある、When ローカル可用性判定と解決処理を実行する、Then どちらも利用不可/エラーに統一され、GUI/投機実行が「準備完了」と誤表示しない。
2. Given PP-OCRv6 の OS キャッシュに改ざんされた非空モデルファイルがある、When オフラインで解決・可用性判定する、Then 解決はエラー、可用性は false になる（現状は true になり得る）。
3. Given orono-tiny / 超解像モデルの既存解決・ダウンロード・進捗・エラー文言、When 共通層統合後に各経路を実行する、Then 既存の探索順・エラー文言・ダウンロード挙動・マニフェスト検証は不変。

## 受け入れ基準
- [x] 環境変数からの `PinnedStoreContext` / `ModelStoreContext` 構築を単一の共通ビルダーへ統合し、`env_is_truthy` とオフライン解釈を1実装にする
- [x] `is_pp_ocr_model_available_locally` が解決処理と同じレイアウト探索（`find_variant_layout_in_root` 等の共通ヘルパー）と同じ検証規則（非空＋任意 `SHA256SUMS`＋キャッシュ SHA-256）を使う
- [x] 共有検証層のエラー型をドメイン中立にし（または境界で1回だけ変換）、文字列/バリアント再ラップの `map_shared_error` 呼び出し重複を解消する。既存のエラー文言・`PdfukeiError` バリアントは外部向けに不変
- [x] 既存の `orono-tiny` / `super-res` の解決順・検証・ダウンロードテストを回帰し、追加の PP-OCRv6 可用性パリティテスト（壊れた manifest、空ファイル、改ざんキャッシュ、env/bundled フォールバック禁止、正常 explicit/env/bundled/cache）を追加
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- `src/ocr/model_store.rs` 既存の model store テスト群に PP-OCRv6 の可用性 vs 解決の真理値一致テストを追加（利用可能=true なら resolve が成功、不正時は false/エラー）
- `tests/guards/model_manifest_parity.rs` と E2E OCR 系（モデル同梱を使わない hermetic テスト）を回帰
- 先に現行エラー文言・探索順を pin してから共通層へ寄せる

## 実装アプローチ
- まず `PinnedStoreSpec` を PP-OCRv6 にも適用できるか（det/rec の2ディレクトリ型アセット）を確認し、資産レイアウトの抽象を共用する。無理に単一 `PinnedStoreSpec` に押し込まず、共通の「レイアウト解決・検証・環境構築」ヘルパーへ寄せる方針も可
- 可用性判定は解決関数の検証サブステップを呼ぶ構造にして規則の二重定義を排す
- 変更は大きく、既存挙動の回帰リスクが高いため、テスト pin → 小さい共通化 → PP-OCR 移行の順で進める

## 見積もり
- SP: 5
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
