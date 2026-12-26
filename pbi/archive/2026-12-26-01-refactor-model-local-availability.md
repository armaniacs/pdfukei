# PBI: モデルローカル可用性判定を解決規則へ統一する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド C1・`RUSTC_WRAPPER="" make ci` 749 tests green）

## ユーザーストーリー
投機実行やローカル専用処理を有効にする利用者として、モデルが「手元にある」と判定されるのは実際に解決処理が受け入れる場合だけであり、指定したディレクトリが壊れているのに別の場所のモデルへ黙ってフォールバックしないでほしい、なぜなら可用性判定と実際の解決結果が食い違うと、投機実行は走るが本番で失敗する、あるいは意図しないモデルが使われるから

## 優先度
- 順位: 1（PBI-14 に次ぐ）。RICE 5.40（Reach=9 / Impact=2 / Confidence=0.90 / Effort=3.0）
- 対象: `src/ocr/model_store.rs` の `is_pinned_store_available_locally` と `is_pp_ocr_model_available_locally`

## ビジネス価値
- ローカル可用性判定（`is_*_available_locally` / `is_locally_ready` / `is_local_super_res_backend_available`）を、解決処理と同じ探索順・同じ検証規則にする
- 明示ディレクトリ指定時は厳格（invalid なら必ず `false`、env/bundled/cache へフォールバックしない）
- 空ファイル・SHA-256 不一致・不正な `SHA256SUMS` を「利用可能」と誤判定しない

## 受け入れ基準
- [x] `is_pinned_store_available_locally` が解決処理と同じ規則で判定する:
  - `explicit_dir` が `Some` なら `validate_explicit_or_env_dir` の成否のみ（invalid でも下位層へフォールバックしない）
  - `env_dir` が `Some` なら同様に厳格（invalid でも bundled/cache へフォールバックしない）
  - bundled はレイアウト + 非空ファイル + 任意 `SHA256SUMS` 検証の成功時のみ true
  - cache はサブディレクトリ内の全アセットが非空でピン留め SHA-256（テスト上書き対応）と一致する場合のみ true
  - ファイル存在だけで true にしない（空ファイル・改ざんファイルを拒否）
- [x] `is_pp_ocr_model_available_locally` も explicit / env の厳格規則（invalid でも下位層へフォールバックしない）に統一する
- [x] 既存の解決エラー文言・探索順・ダウンロード挙動は変更しない
- [x] 回帰テスト: 空ファイル、SHA 不一致、env 不正時のフォールバック禁止、explicit 指定の厳格性を `model_store.rs` / `super_res_model_store.rs` / `orono_model_store.rs` に追加
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- 単体テスト（Rust）で解決関数と可用性関数の真理値一致を固定する（有効 explicit/env/bundled/cache、空ファイル、壊れた manifest、壊れた env + 正常 bundled/cache）
- 既存の `make ci` 全体を回帰させる

## 実装アプローチ
- 判定ロジックを `PinnedStoreSpec` の小さなヘルパー（解決処理と共有）へ寄せ、重複した「存在チェックだけ」の判定を廃止する

## Definition of Done
- [x] 受け入れ基準を満たし、テストが追加されている
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] 完了後 `pbi/archive/` へアーカイブし台帳・INDEX を更新
