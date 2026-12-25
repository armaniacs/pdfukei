# PBI: ピン留めモデルストアを共通仕様へ集約する

> ステータス: **DONE**（大局的コード改善ラウンド 2026-12-25・実行順 1 / RICE 4.80）

## 優先度
- 順位: 1 / 5（テーマ1: ピン留めモデルストアの二重実装）
- RICE スコア: 4.80（Reach=8 / Impact=2 / Confidence=0.90 / Effort=3.0）
- 根拠: `orono-tiny` と `doc-restoration` のモデル解決・検証・キャッシュ取得・テスト足場がほぼ全文コピーされており、新モデル追加やエラー文言変更のたびに両方の修正が必要。`super_res_model_store` は共有ヘルパの英文文言を文字列 `replace` で付け替えている。
- 依存: なし

## ユーザーストーリー
保守担当者として、ピン留めモデルストアの解決・検証・キャッシュ規則を単一実装に集約したい。なぜなら `orono-tiny` と `doc-restoration` で探索順・オフライン挙動・エラー文言が静かにずれるのを防ぎ、次のモデル追加時の修正点を1箇所に閉じ込めたいから。

## ビジネス価値
- モデル探索順（明示 → 環境変数 → 同梱 → OS キャッシュ）、strict 検証、SHA-256 検証、原子的ダウンロード、オフライン規則の仕様変更が1箇所の修正で両ストアに反映される。
- 共有ヘルパの文言変更で `map_store_error` の文字列置換が壊れる脆さをなくし、ドメイン別エラー型を型として保つ。
- 既存の CLI/GUI 契約（探索順、進捗通知、日本語/英語エラー文言、モデル未指定時の挙動）を回帰テストで固定したまま内部重複のみを削減する。

## BDD受け入れシナリオ

```gherkin
Scenario: orono-tiny と超解像モデルが同じ共通ストア実装で解決される
  Given 明示ディレクトリ・環境変数ディレクトリ・同梱ディレクトリ・OS キャッシュの優先順位がある
  When  それぞれのストアで同じ優先順位の解決を実行する
  Then  探索順・レイアウト探索（root 直下または subdir 配下）・strict 失敗時の非フォールバックは従来どおり一致する
  And   各ドメイン固有のエラー型（OcrModel / SuperResModel）と既存エラー文言が保持される

Scenario: オフライン・SHA-256 不一致時に残留物を残さず失敗する
  Given キャッシュが未検証または破損しており、ダウンロードが禁止または検証が失敗する
  When  共通ストアの解決を実行する
  Then  既存と同じドメイン固有エラーが返り、.part や最終ファイルは残らない
  And   ダウンロード時の進捗通知とキャッシュヒット時の無通知は従来どおりである

Scenario: 既存の公開 API と呼び出し側が互換を保つ
  Given CLI・GUI・エンジンビルドが orono / super-res の各ストア解決関数を呼び出す
  When  リファクタリング後のコードをビルド・実行する
  Then  解決結果・エラー・進捗の外部挙動は変わらない
  And  既存の優先順位テスト・マニフェストパリティガード・E2E がすべて green である
```

## 受け入れ基準
- [x] `src/ocr/model_store.rs` に、単一ルートにピン留めアセットを置くモデルストア向けの共通仕様・共通コンテキスト・共通解決関数を追加する（`root_subdir` / `subdir` / `assets` / 環境変数名 / オフライン env / 既定 base URL / ドメイン別エラー生成）。
- [x] `src/ocr/orono_model_store.rs` と `src/clean/super_res_model_store.rs` の `find_layout` / `validate_explicit_or_env_dir` / `ensure_cached` / resolve / `from_process_env` の重複実装を共通関数呼び出しへ置き換える。
- [x] 公開名と外部 API は互換維持する（`OronoStoreContext` / `SuperResStoreContext` / `ResolvedOronoModel` / `ResolvedSuperResModel` / `resolve_*_model_dir(_with_progress)` / `is_orono_model_available_locally`）。型エイリアスやラッパー関数を段階的に使ってよいが、CLI/GUI/エンジンビルドの呼び出し側はビルド・動作とも不変にする。
- [x] 文字列 `replace` に依存しないドメイン別エラー生成に置き換えつつ、既存のエラー文言と型をパリティテストで固定する（明示ディレクトリ欠落、非ディレクトリ、レイアウト欠落、SHA256SUMS 不一致・トラバーサル、オフライン未検証キャッシュ、ダウンロード検証失敗、進捗通知）。
- [x] 既存の `orono_model_store` / `super_res_model_store` の優先順位・オフライン・ダウンロード検証テストを維持し、共通化後もすべて green にする。重複テスト足場（`populate` / `ctx`）は共通化してよいが、テストされる振る舞いを減らさない。
- [x] `tests/guards/model_manifest_parity.rs`・`tests/guards/architecture_guard.rs`・`RUSTC_WRAPPER="" make ci` が green である。

## テスト戦略（t_wadaスタイル）
- **Red**: 既存エラー文言・探索順・オフライン挙動をパリティテストとして先に固定し、共通実装へ置き換える前後で同じ結果になることを確認する。
- **Green**: 共通ストア仕様を実装し、両ストアを薄いラッパーへ移行する。
- **Refactor**: 重複したテスト補助（`populate`/`ctx`）とエラー文言生成を整理し、ドメイン固有の定数・テストは各モジュールに残す。

## 見積もり
3 ストーリーポイント

## 実装者向け注記
- 既存の共有ヘルパは `src/ocr/model_store.rs:434-588` にあり、`ensure_explicit_dir_root` / `ensure_cached_assets` / `verify_optional_sha256_manifest` / `validate_nonempty_files` は現状 `PdfukeiError::OcrModel` を直接返す。PP-OCRv6 の variant レイアウト（`resolve_model_paths` 周辺）はスコープ外とし、壊さない。
- `src/clean/super_res_model_store.rs:74-85` の `map_store_error` は `Cached OCR model file` と `--ocr-model-dir` を文字列置換している。共通化ではドメイン別エラー生成へ寄せるが、結果の文言は既存テストで固定する。
- `OronoStoreContext::from_process_env` は `src/ocr/engines/orono_tiny.rs:33-57` から呼ばれる。型エイリアス化でメソッドを共有できない場合はモジュール関数 `context_from_process_env` を用意し、呼び出し側を更新する。
- `default_bundled_candidate_dirs_in` / `default_os_cache_dir_in` は既に root_subdir 対応済みなので再利用する。
- 探索順・レイアウト（root 直下または subdir 配下）・オフライン判定の真偽値（`1`/`true`/`yes`、空白・大文字小文字許容）・`PDFUKEI_OCR_OFFLINE` と `PDFUKEI_SUPER_RES_OFFLINE` の関係を変えない。

## Definition of Done
- [x] 全 BDD シナリオが自動テスト（単体/統合/ガード）でパスする
- [x] 両ストアの重複実装が共通仕様へ移行され、挙動・エラー文言・進捗がパリティテストで固定されている
- [x] `RUSTC_WRAPPER="" make ci` が全緑である
- [x] コードレビュー（バグ・境界・回帰の確認）が完了している
