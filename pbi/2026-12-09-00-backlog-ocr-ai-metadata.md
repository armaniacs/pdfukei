# バックログ台帳: オンデバイスOCR・透明テキスト埋め込み・AIメタデータ支援（2026-12-09）

出所: オンデバイスOCR（`pure-onnx-ocr` + `hayro`）・無劣化透明テキスト埋め込み・AIメタデータ提案（`FoundationModels` + OpenAI互換選択プロバイダ + ヒューリスティック）のブレインストーミング設計（`pbi/2026-12-09-08-ocr-ai-metadata-design.md`）を垂直スライス5件に分割しRICE採点したラウンド。
過去台帳（`pbi/2026-12-05-00-backlog.md`）の継続ラウンドとして連番 `08`〜`12` を採番。

## RICE表（全候補・同一基準）

基準: Reach = 1〜10（対象ユーザー到達率）、Impact = 1（中）/ 2（大）/ 3（最大・中核価値）、Confidence = 0.0〜1.0、Effort = 相対工数 1〜5。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---|---|---|---|---|---|
| 1 | [2026-12-09-08-feat-ondevice-ocr-extraction.md](2026-12-09-08-feat-ondevice-ocr-extraction.md) | 9（スキャンPDF利用者のほぼ全員） | 3（中核：Pure Rust日本語OCR抽出） | 0.90 | 3 | 8.1 | なし（先頭） |
| 2 | [2026-12-09-09-feat-transparent-text-pdf-embed.md](2026-12-09-09-feat-transparent-text-pdf-embed.md) | 9（検索・コピペ可能PDF保存の本命） | 3（最大：無劣化1パスSearchable PDF化） | 0.85 | 3 | 7.7 | PBI-08 |
| 3 | [2026-12-09-10-feat-ai-metadata-apple-intelligence.md](2026-12-09-10-feat-ai-metadata-apple-intelligence.md) | 7（MacオンデバイスAI＋全OSヒューリスティック） | 2（大：命名・分類・要約の自動化） | 0.85 | 3 | 4.0 | PBI-08 |
| 4 | [2026-12-09-11-feat-openai-compat-provider-audit-log.md](2026-12-09-11-feat-openai-compat-provider-audit-log.md) | 5（自前/契約OpenAI互換エンドポイント利用者） | 2（大：任意OSでのLLM活用＋通信透明性） | 0.95 | 2 | 4.8 | PBI-10 |
| 5 | [2026-12-09-12-feat-gui-ocr-ai-metadata.md](2026-12-09-12-feat-gui-ocr-ai-metadata.md) | 8（デスクトップGUI一般利用者） | 3（最大：同梱モデルで初回通信ゼロ完結） | 0.90 | 4 | 5.4 | PBI-08〜11 |

## 実行順（最終）

**08 → 09 → 10 → 11 → 12**

（2026-12-09 時点で `08`・`09`・`10` は DONE・アーカイブ済み。残りは `11 → 12`。）

純RICE順（08 → 09 → 12 → 11 → 10）からの調整理由（依存関係優先ルール適用）:
- **PBI-11（RICE 4.8）は PBI-10（RICE 4.0）に依存**: PBI-10 で `MetadataAdvisor` トレイト・コンテキストサンプリング・ファイル名サニタイズ・`--apply-rename` 安全基盤を作るため、`10 → 11` の順とする。
- **PBI-12（RICE 5.4）は PBI-08〜11 に依存**: `tests/architecture_guard.rs` の CLIファースト・ロジック共有不変条件（I5/I6）により、コアとCLIのすべてのフラグ・進捗イベント契約を確定させてからGUIを統合するため最終段に置く。

## 依存マップとファイル所有権（並列実行の可否）

- **PBI-08**: 先頭必須（`src/ocr/*`, `src/cli.rs`）
- **PBI-09**（`src/pdf_text/*`, `src/splitter.rs`）と **PBI-10**（`src/ai/mod.rs`, `src/ai/apple.rs`, `src/ai/heuristic.rs`, `build.rs`）:
  - コア内部の主な新規ディレクトリは `src/pdf_text/` と `src/ai/` で分離されているが、`src/cli.rs`・`README.md`・`docs/cli.html`（`tests/cli_help_parity.rs` / `tests/docs_site.rs`）を両方とも触るため、マージ競合を避けるには直列（`09 → 10`）または `cli.rs` / `docs` の競合解決前提で進めるのが安全。
- **PBI-11**: PBI-10 完了後（`src/ai/openai_compat.rs`, `src/cli.rs`）
- **PBI-12**: PBI-08〜11 完了後（`gui/src-tauri/*`, `gui/dist/*`, `gui/tests/*`, `scripts/build-macos-app.sh`, `docs/guide.html`）

## 設計ドキュメント参照

- [2026-12-09-08-ocr-ai-metadata-design.md](2026-12-09-08-ocr-ai-metadata-design.md)

## 台帳送りと再検討トリガー

- macOS署名（`pbi/2026-12-04-01-backlog-macos-codesign-notarization.md`）・Windows署名（`pbi/2026-12-04-02-backlog-windows-code-signing.md`）: `ON HOLD` 継続（発動条件：オーナーの発動指示・有償契約/審査完了）。
