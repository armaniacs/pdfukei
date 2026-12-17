# バックログ台帳: セキュリティ・シンプル化レビュー（2026-12-17）

出所: Rust エンジニア視点でのコードベースレビュー（2026-12-17 実施）で見つかったセキュリティ・堅牢性・シンプル化の候補を RICE 採点し PBI 化したラウンド。
前ラウンドまでの台帳（`2026-12-16-00-backlog-holistic-review-round2.md` 等）はそのまま保持し、今回の候補は `2026-12-17-01`〜`14` として新規採番する。

## 準備作業（フェーズ0）

- 機能キーワード・関数名・既存テスト・CLI オプション一覧をコード検索で確認済み。今回の候補は現行コード（`src/`, `gui/src-tauri/src/`, `build.rs`）に未実装であることを確認した。
- 関連するアーカイブ済み PBI（`2026-12-16-05-refactor-ocr-model-store-unification.md` 等）の内容は再確認済み。今回の指摘は既存の共通化を否定するものではなく、その上に残る不具合・重複・堅牢性改善である。
- 2026-12-15-02 の `--redact-hidden` Slice 2/3 とは範囲が重ならない（今回の redact 指摘は画像寸法・演算の安全対策）。

## RICE表（全候補・同一基準）

基準: Reach = 1〜10（対象ユーザー到達率）、Impact = 1（中）/ 2（大）/ 3（最大・中核価値）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---|---|---|---|---|---|
| 1 | [2026-12-17-01-fix-openai-https-agent-unification.md](archive/2026-12-17-01-fix-openai-https-agent-unification.md) | 9（AIメタデータ利用者のほぼ全員） | 3（最大：HTTPSで必ずpanicし機能が使えない） | 1.0 | 1 | 27.0 | なし（先頭） |
| 2 | [2026-12-17-02-fix-parse-model-json-panic.md](archive/2026-12-17-02-fix-parse-model-json-panic.md) | 8（AI/Apple利用者） | 2（大：モデル応答次第でプロセスが落ちる） | 1.0 | 1 | 16.0 | なし |
| 3 | [2026-12-17-03-fix-sha256-manifest-path-traversal.md](archive/2026-12-17-03-fix-sha256-manifest-path-traversal.md) | 4（明示・同梱モデルディレクトリ利用者） | 3（最大：任意ファイルのハッシュ leak） | 1.0 | 1 | 12.0 | 01完了後（同じ model_store を触る） |
| 4 | [2026-12-17-04-fix-ai-endpoint-secret-hardening.md](archive/2026-12-17-04-fix-ai-endpoint-secret-hardening.md) | 6（OpenAI互換プロバイダ利用者） | 3（最大：APIキー・資格情報の漏洩経路） | 0.9 | 2 | 8.1 | 01完了後（openai_compat を共有） |
| 5 | [2026-12-17-05-fix-model-download-size-cap.md](archive/2026-12-17-05-fix-model-download-size-cap.md) | 4（モデルダウンロード利用者） | 2（大：ディスク枯渇・DoS） | 0.9 | 1 | 7.2 | 01・03完了後（model_store） |
| 6 | [2026-12-17-06-fix-secure-temp-files-and-log-perms.md](archive/2026-12-17-06-fix-secure-temp-files-and-log-perms.md) | 7（分割・DL・通信ログの全利用者） | 2（大：symlink攻撃・権限競合） | 0.9 | 2 | 6.3 | 01・04・05完了後（共有ファイル） |
| 7 | [2026-12-17-07-fix-redact-image-dimension-overflow.md](archive/2026-12-17-07-fix-redact-image-dimension-overflow.md) | 4（`--redact-hidden` 利用者） | 3（最大：悪意あるPDFでpanic/OOM） | 0.9 | 2 | 5.4 | なし（並列可） |
| 8 | [2026-12-17-08-refactor-openai-request-body-single-source.md](archive/2026-12-17-08-refactor-openai-request-body-single-source.md) | 4（OpenAI互換プロバイダ利用者・保守担当） | 1（中：監査ログと実送信の乖離防止） | 1.0 | 1 | 4.0 | 04・06完了後（openai_compat） |
| 9 | [2026-12-17-09-refactor-ai-fallback-dedup.md](archive/2026-12-17-09-refactor-ai-fallback-dedup.md) | 4（AIメタデータ利用者・保守担当） | 1（中：重複削減・フォールバック経路の統一） | 1.0 | 1 | 4.0 | 02完了後（ai/mod.rs） |
| 10 | [2026-12-17-10-fix-pdf-text-error-propagation.md](archive/2026-12-17-10-fix-pdf-text-error-propagation.md) | 4（OCR・テキスト埋め込み利用者） | 2（大：malformed PDFでのpanic余地除去） | 0.8 | 2 | 3.2 | なし（並列可） |
| 11 | [2026-12-17-11-refactor-cli-validate-and-docs.md](archive/2026-12-17-11-refactor-cli-validate-and-docs.md) | 3（CLI開発者・保守担当） | 1（中：死んだAPIと混線したdocの整理） | 1.0 | 1 | 3.0 | なし（並列可） |
| 12 | [2026-12-17-12-refactor-gui-inspect-single-parse.md](archive/2026-12-17-12-refactor-gui-inspect-single-parse.md) | 5（GUI利用者） | 1（中：検査時の二重読込・二重パース解消） | 1.0 | 2 | 2.5 | なし（並列可） |
| 13 | [2026-12-17-13-fix-apple-ffi-free-guard.md](archive/2026-12-17-13-fix-apple-ffi-free-guard.md) | 2（Apple Intelligence利用者） | 1（中：エラー経路のメモリリーク解消） | 1.0 | 1 | 2.0 | なし（並列可） |
| 14 | [2026-12-17-14-refactor-model-store-asset-dedupe.md](archive/2026-12-17-14-refactor-model-store-asset-dedupe.md) | 3（モデル取得の方針変更を触る保守担当） | 1（中：2ストア間の重複削減） | 1.0 | 2 | 1.5 | 01・03・05・06完了後（model_store） |

## 実行順（最終）

**01 → 02 → 03 → 04 → 05 → 06 → 08 → 09 → 07 → 10 → 11 → 12 → 13 → 14**

RICE 降順を基本とし、同じファイルを共有する PBI は 01 → 02/03/04/05/06 → 08 の順に直列化する。07・10・11・12・13 は変更ファイルが重ならないため、任意のタイミングで並列実行できる（worktree 並列の候補）。09 は 02 の完了後に実行する。

## 実行結果（2026-12-17）

全 14 件を実装・マージ済み（`pbi/archive/` へアーカイブ）。`main` 上で `make ci` 全 green 確認済み。

- Wave 1（並列）: PBI 01（PR #67）, PBI 02（PR #66）, PBI 07（PR #68）
- Wave 2（並列）: PBI 03（PR #70）, PBI 04（PR #71）, PBI 09（PR #69）
- Wave 3（並列）: PBI 05（PR #73）, PBI 10（PR #74）, PBI 11（PR #72）
- Wave 4（並列）: PBI 06（PR #77）, PBI 12（PR #75）, PBI 13（PR #76）
- Wave 5（並列）: PBI 08（PR #78）, PBI 14（PR #79）

CI の macOS ジョブは runner 容量不足によるキャンセルが数回発生したため failed job の再実行で解消（テスト失敗ではなくインフラ要因）。PR #75 の Windows テストは構造ガードの CRLF 非対応を修正して green。PR #71 は CodeQL のテスト assert メッセージ指摘を修正して green。

## 依存マップとファイル所有権

- 01: `src/ai/openai_compat.rs`, `src/ocr/model_store.rs`, `src/lib.rs`（共通 HTTP エージェントモジュール新設）。全 AI 通信の土台。
- 02: `src/ai/mod.rs`（`parse_model_json`）。09 も同ファイル。
- 03: `src/ocr/model_store.rs`（`verify_optional_sha256_manifest`）。01 の後。
- 04: `src/ai/openai_compat.rs`（URL検証・Debug・ログ）。01 の後、08 の前。
- 05: `src/ocr/model_store.rs`（ダウンロード上限）。01・03 の後。
- 06: `src/splitter.rs`, `src/ai/openai_compat.rs`, `src/ocr/model_store.rs`（一時ファイル・権限）。04・05 の後。
- 07: `src/redact/raster.rs`, `src/redact/ccitt.rs`。他と非重複。
- 08: `src/ai/openai_compat.rs`（リクエストボディ生成）。06 の後。
- 09: `src/ai/mod.rs`（フォールバック重複）。02 の後。
- 10: `src/pdf_text/mod.rs`（unwrap 除去）。他と非重複。
- 11: `src/cli.rs`（未使用 validate・doc）。他と非重複。
- 12: `gui/src-tauri/src/main.rs`（可能なら `src/preview.rs`）。他と非重複。
- 13: `src/ai/apple.rs`（FFI RAII）。他と非重複。
- 14: `src/ocr/model_store.rs`, `src/ocr/orono_model_store.rs`（重複整理）。01・03・05・06 の後。

## 台帳送りと再検討トリガー

- `pbi/2026-12-15-02-feat-redact-hidden-half.md`: `--redact-hidden` Slice 2/3 は従来どおり別ラウンド。今回の 07 は画像寸法の安全境界のみを扱う。
- `pbi/2026-12-04-01-backlog-macos-codesign-notarization.md` / `pbi/2026-12-04-02-backlog-windows-code-signing.md`: `ON HOLD` 継続。
- 01 の修正方針（共通 HTTP エージェントの置き場所）は、次に AI プロバイダやダウンロード経路を追加する際の再検討トリガーとする。

## 積み残しセクション

なし（2026-12-17 のレビューで発見した全 14 項目を実装・完了済み）。
