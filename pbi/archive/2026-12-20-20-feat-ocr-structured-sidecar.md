# PBI: OCR 結果からの構造化 Markdown / HTML sidecar 出力（`--ocr-sidecar`）

## ユーザーストーリー
ぼやけた文字中心のスキャン PDF を検索・コピー・閲覧・LLM 入力に使いたい利用者として、既存のオフライン OCR 結果を元 PDF を一切変更せず、構造化された Markdown / HTML sidecar として取り出したい、なぜなら原本画像を正本として残したまま、認識できた文字を読みやすいテキストとして再利用でき、低信頼・表・数式などの危険領域を誤って固定化しないようにしたいから

## 優先度
- 順位: PBI-17 評価スパイクの go 判定による後続第 1 候補（OCR ベース可読化 3 系統の実装スライス）
- RICE 目安: 6.0（Reach=9 / Impact=2.5 / Confidence=0.80 / Effort=3.0）
- 根拠: [PBI-17 結果メモ](../2026-12-20-17-ocr-document-readability-spike-results.md) で (a) 構造化 Markdown/HTML sidecar が最有力・go と判定。既存 `OcrDocumentResult` の `lines` だけで実装でき、新規モデル・追加 OCR パス不要。台帳は [2026-12-20-00-backlog-blurry-scan-readability.md](../2026-12-20-00-backlog-blurry-scan-readability.md)、設計書は [docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md](../../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)。

## ビジネス価値
- ぼやけ・低コントラストのスキャンでも、OCR で読めた文字を検索・コピー・LLM 入力しやすい Markdown / HTML として手元に残せる
- 元 PDF・画像 XObject・透明テキストの既存挙動を変更せず、低信頼・表・数式・ルビ・図版は安全側にフォールバックする
- 測定方法: コア単体テスト、合成 PDF 統合テスト（原本 SHA-256 不変・sidecar 内容・fallback・エスケープ・縦書き・HTML 妥当性）、CLI E2E、`RUSTC_WRAPPER="" make ci` 全緑

## 背景（PBI-17 の確定事項）
- `--ocr --dry-run --format json` の `ocr.pages[]` に `image_width_px` / `image_height_px` / `vertical_layout` / `lines[]`（`text`, `confidence`, `vertical`, `quad`, `polygon`）がある。
- 既存 OCR は低信頼フィルタ（既定 `--ocr-min-score 0.5`）・ルビ除去・読み順ソート済み。ただし高信頼度の誤認識（例: confidence 0.95 の誤字）、表セルの行優先順の乱れ、数式/低コントラストの欠落が実測で確認された。
- PBI-17 の保守的フォールバック実測: 3 ページ合成データで garbled 出力 0、CER は領域省略に伴い上昇するが coverage と警告で明示。HTML 妥当・外部参照なし・原本 SHA-256 不変。詳細は [結果メモ](../2026-12-20-17-ocr-document-readability-spike-results.md)。

## BDD受け入れシナリオ

```gherkin
Scenario: 既存 --ocr の結果から Markdown / HTML sidecar を生成し、原本と既存出力を変更しない
  Given 権利明確な合成スキャン PDF がある
  When  pdfukei --ocr --ocr-sidecar <DIR> で処理する
  Then  <DIR> に Markdown と HTML の sidecar が生成され、見出し・段落・読み順・縦書きレイアウト情報が保持される
  And   入力 PDF の SHA-256 と、--ocr のみ指定時の出力 PDF は不変である
  And   既存の OCR JSON（lines 等）の契約は変わらない

Scenario: 低信頼・表・数式・ルビ・図版は安全側にフォールバックする
  Given 低信頼度行・数式風要素・表グリッド・ルビ・色文字・図版キャプションを含む合成ページがある
  When  --ocr --ocr-sidecar で処理する
  Then  信頼度 0.85 未満・表グリッド・数式/ASCII 混在行は整形本文に出さず、警告注記で省略を明示する
  And  ルビや色・図版を捏造せず、原本 PDF を正本として参照する旨が出力に含まれる
  And  原文に HTML 特殊文字があってもエスケープされ、script や外部リンクは出力されない

Scenario: オプション・検証・後方互換
  Given --ocr を付けずに --ocr-sidecar を指定する、または出力先が不正である
  When  CLI を実行する
  Then  処理前に明確なバリデーションエラーとなり、出力 PDF・sidecar を作らない
  And  --ocr-sidecar 未指定時の既存 OCR 出力・透明テキスト埋め込み・既定分割は完全に不変である
```

## 受け入れ基準
- [x] **コア（純 Rust・I5/I6）**:
  - ルート `pdfukei` クレートに共有の sidecar フォーマッタ（Markdown / HTML）を追加し、`OcrDocumentResult` / `OcrPageResult` の既存データだけを入力にする。新規外部クレート・新規モデル・追加 OCR 推論・外部通信なし
  - 見出し判定（ページ先頭付近の大きい行）・段落/改行の保持・OCR の読み順保持・`vertical_layout` の `data-writing-mode="vertical-rl"` 反映・全テキストの HTML エスケープ・Markdown エスケープ（外部 URL / 絶対リンク / `<script>` を出さない）
  - 固定フォールバック: `confidence < 0.85` を省略、3×3 以上の短い数値セルグリッドを表として省略、ASCII 数式/括弧/バックスラッシュ等（高信頼度の純数値等式を除く）を省略し、省略件数を警告注記（Markdown は引用、HTML は `<aside class="ocr-uncertain">`）で明示。ルビ・色・図版を捏造せず、原本参照の注記を入れる
  - HTML は妥当な UTF-8 文書（`lang="ja"`、外部 `src`/`href`/`script` なし）。Markdown は UTF-8・決定論的（乱数・時刻・環境依存なし）
- [x] **CLI-first**:
  - `--ocr-sidecar <DIR>`（`--ocr` 必須）を追加し、`<DIR>/<input-stem>.md` と `<DIR>/<input-stem>.html` を出力する（ディレクトリ作成・既存ファイル上書き方針は既存 `--output-dir` / `--force` と整合させ、失敗時に中途半端な PDF/sidecar を残さない）
  - `--dry-run` 時はファイルを書き出さず、sidecar を生成しない（既存 dry-run 契約を壊さない）。`--help`・README オプション表・docs 日英・`CHANGELOG.md` を同期する
  - 既存 `--ocr` / `--force-ocr` / 透明テキスト埋め込み・`--dry-run --format json` の既存キーは不変
- [x] **安全性・非破壊**:
  - 入力 PDF の SHA-256 が処理前後で不変。出力 PDF は `--ocr` のみ指定時と同一（sidecar は追加ファイルのみ）
  - 0 ページ・空行・NaN/非有限 confidence・巨大座標・特殊文字でも panic しない。処理前にオプション/出力先を検証し、範囲外・`--ocr` 欠落・不正パスで出力を作らない
  - 合成テストデータは権利明確なもの（OFL フォント・自前図形）のみ。外部の過去問 PDF・抽出画像・個人情報を使わない
- [x] **テスト**:
  - 単体: 見出し/段落/縦書き/読み順、フォールバック（低信頼・表・数式・数値等式例外）、HTML エスケープ、外部参照なし、Markdown 絶対リンクなし、CER/WER 補助
  - 統合（`tests/integration/` 新規 or 既存拡張）: 合成劣化 PDF に `--ocr` 相当 + sidecar 出力、原本 SHA-256 不変、既存 `--ocr` 出力不変、縦横・ルビ・表・色文字・低コントラスト行の期待動作
  - CLI E2E: `--ocr-sidecar` の正常生成、`--ocr` 欠落エラー、出力先エラー、`--ocr-sidecar` 未指定の既存出力不変
  - `RUSTC_WRAPPER="" make ci` 全緑（GUI 変更を含める場合は `make e2e-app` も）
- [x] **ドキュメント**: README・CLI ヘルプ・`docs/cli.html` / `docs/en/cli.html`・必要に応じ `docs/guide.html` / `docs/en/guide.html`（日英 `id` 一致）・`CHANGELOG.md` を更新
- [x] **GUI（ユーザー指示により追加）**: OCR 設定の「OCR結果をMarkdown / HTMLでも保存（出力先フォルダ）」チェックボックス（既定 OFF・設定保存）を追加し、出力先フォルダ（未指定なら元 PDF と同じフォルダ）へ共有コア `commit_document_with_sidecar` で sidecar を出力する。上書きは既存の「既存の出力ファイルを上書きする」に従い、ログに出力パスを表示する
- [x] **スコープ外（明記）**: 可視テキスト再描画（PBI-13 は no-go）、MRC、OCR エンジン/モデル追加、色・図版の sidecar 埋め込み、ルビの再認識・捏造

## テスト戦略（t_wadaスタイル）
- Outside-In: まず sidecar フォーマッタの単体テストと合成 PDF 統合テスト（原本不変・フォールバック・エスケープ・縦書き）を赤で追加し、次に CLI 検証、最後にドキュメントを同期する。
- 既存 OCR JSON 出力を唯一の入力にし、OCR パイプラインや PDF 画像処理を再実装しない。
- 性能は O(行数) で、`make ci` にミリ秒上限アサーションは入れない（必要な場合は `--release` 実測記録のみ）。

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: 新規クレート・新規モデルなし。既存 `serde_json` / 標準ライブラリの範囲。
- 不変条件: 既定の無劣化分割（`I1`）、純Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI-first（`I6`）、新規外部通信禁止（`I7`）。
- テスタビリティ: sidecar 生成は純粋関数（入力 `OcrDocumentResult` + ページ情報 → Markdown/HTML 文字列）に分離し、固定入力の単体テストで決定的に検証する。
- 参考: PBI-17 の原型ハーネスはリポジトリ外スクラッチにあり、製品へは持ち込まない。

## Definition of Done
- [x] 単体・統合・CLI E2E テストがすべてパスし、合成データのみで検証されている
- [x] 原本 PDF 不変・既存 `--ocr` 出力不変・既存 JSON キー不変がテストで固定されている
- [x] `RUSTC_WRAPPER="" make ci` が全緑（GUI 変更時は `make e2e-app` も全緑）
- [x] README / docs 日英 / CHANGELOG が同期されている
- [x] コードレビュー・リファクタリング完了
