# 設計: オンデバイスOCR・透明テキスト埋め込み・AIメタデータ支援

## 1. 目的と設計原則

見開き混在スキャンPDFを無劣化（`CropBox` 書き換え）で単ページ化する `pdfukei` に対し、文字層を持たないスキャンPDFを検索・選択・整理しやすくする以下3機能を統合する。

1. **オンデバイスOCR抽出**: `hayro`（既存 Pure Rust PDFラスタライザ）と `pure-onnx-ocr`（PP-OCRv6 `small` / `medium`）による日本語テキスト・ポリゴン座標・信頼度抽出
2. **無劣化・透明テキストPDF埋め込み**: 既存の画像 `XObject` や元コンテンツストリームを1バイトも再圧縮せず、分割後の各出力ページに不可視テキストストリーム（`3 Tr` + 極小 Glyphless Font + `ToUnicode` CMap）を追記
3. **AIメタデータ提案（ファイル名・カテゴリ・要約）**:
   - 既定（`auto`）は外部通信ゼロのオンデバイス経路（macOS 26+ Apple Silicon の `FoundationModels` → 非対応・無効時は内蔵ヒューリスティック）
   - ユーザーが明示選択した時のみ動作する **OpenAI互換プロバイダ（`openai-compat`）**（通信中の明示表示と、APIキーをマスクした **7日間保持（自動ローテーション・パージ）の JSONL 通信ログ保存** を必須条件とする）

### 既存不変条件（`tests/architecture_guard.rs`）との整合

- **I1（無劣化クロップ分割）**: `--ocr` 未指定時は既存の `split_pdf_bytes` 出力と完全一致し、元の `/Contents` 参照共有を維持する。`--ocr` 指定時も元ストリームオブジェクト自体は一切変更・再圧縮せず、ページ辞書の `/Contents` を `[orig_stream_ref, ocr_overlay_stream_ref]` 配列に拡張するだけに留める。
- **I2（`/Rotate` 0/90/180/270 と `--rtl` 整合）**: 分割後の各出力ページ（確定した `CropBox` と `/Rotate`）の表示空間を基準にOCRと座標逆変換を行い、全回転角で文字位置と読み順を一致させる。
- **I3（Pure Rust PDF処理）**: PDFium / MuPDF / Poppler 等の外部C系PDFライブラリは一切導入せず、`hayro` + `lopdf` + `pure-onnx-ocr`（`tract-onnx`）で完結させる。
- **I4（ゼロビルドGUI）**: `gui/dist/` はバンドラ無しの Vanilla HTML/CSS/ES Modules を維持する。
- **I5・I6（CLIファースト・ロジック共有）**: すべてのOCR・AIメタデータ・通信ログ機能はルート `pdfukei` クレートに実装し、CLIフラグから100%到達可能にした上で `pdfukei-gui` から呼び出す。

---

## 2. モジュール構成と責務境界

ルートクレート `src/` に以下の疎結合モジュールを追加する。

```
src/
  ocr/
    mod.rs          # OcrOptions, OcrPageResult, OcrTextLine, run_ocr_on_document
    model_store.rs  # PP-OCRv6 モデル探索(明示パス -> 同梱リソース -> OSキャッシュ自動取得+SHA256検証)
    render.rs       # hayro による分割後出力ページ単位(CropBox適用後表示空間)の指定DPI画像化
    reading_order.rs# 横書き(上->下,左->右) / 縦書き(右->左,上->下) ポリゴン読み順ソート
  pdf_text/
    mod.rs          # embed_transparent_text_layer, has_existing_text_operations
    coords.rs       # 画像px座標(左上原点・Y下向き) -> PDFユーザー空間pt座標(左下原点・CropBox/Rotate考慮)
    font.rs         # 極小 Glyphless TTF 生成/保持 + Type0/CIDFontType2(Identity-H) + 動的 ToUnicode CMap
  ai/
    mod.rs          # MetadataAdvisor トレイト, MetadataSuggestion, ProviderKind, ファイル名サニタイズ
    apple.rs        # macOS aarch64 条件付き FoundationModels Swift FFI ブリッジ呼び出し
    openai_compat.rs# ユーザー選択式 OpenAI互換クライアント + 通信中イベント通知 + 7日保持JSONL通信監査ログ
    heuristic.rs    # 全OS・オフライン動作の決定論的ヒューリスティック(見出し・日付・カテゴリ語彙・抽出要約)
```

各モジュールは単一責務を持つ。
- `ocr` は `lopdf::Document` を書き換えず、ページ画像から `Vec<OcrPageResult>` を返す。
- `pdf_text` は `pure-onnx-ocr` に依存せず、`lopdf::Document` と `OcrPageResult` を受け取って透明テキストレイヤーを追記する（単体テストで合成OCR座標を直接注入できる）。
- `ai` は PDF 構造に依存せず、ページ別テキスト配列（OCR結果または既存テキスト層）から `MetadataSuggestion` を返す。

---

## 3. モデル配布・キャッシュ戦略（PP-OCRv6）

`crates.io` の 10MB パッケージ上限と GUI ユーザーの即時オフライン利用を両立するため、単一の探索チェーン `resolve_ocr_model_dir` をコアに実装する。

1. **明示指定**: `--ocr-model-dir <DIR>` または環境変数 `PDFUKEI_OCR_MODEL_DIR`
2. **アプリ同梱リソース（GUI配布物向け）**: 実行ファイル相対の同梱モデルディレクトリ（macOS `.app` の `Contents/Resources/models/pp-ocrv6-small/`、Windows 配布アーカイブの `resources/models/pp-ocrv6-small/`）。GUIユーザーは初回起動から通信ゼロで `small` モデルを利用できる。
3. **OS標準ユーザーキャッシュ（CLI / 追加 `medium` モデル向け）**:
   - macOS: `~/Library/Caches/pdfukei/models/<variant>/`
   - Windows: `%LOCALAPPDATA%\pdfukei\models\<variant>\`
   - Linux: `${XDG_CACHE_HOME:-~/.cache}/pdfukei/models/<variant>/`
   - キャッシュ未存在時は公式配布元から一時ファイルへダウンロードし、クレート内にピン留めした **SHA-256 ダイジェスト検証** に合格した場合のみアトミックにリネーム配置する。

エンジン（`OcrEngine`）はプロセス内で1度だけ初期化・`warmup` し、ページバッチ間で再利用する。

---

## 4. 透明テキスト埋め込みと座標変換

### 4.1 分割後ページ単位のストリーム分離

見開きページを左右に分割した場合、多くのPDFビューアや `pdftotext` は `CropBox` 外の不可視テキストも抽出してしまう。これを防ぐため、OCRとテキスト埋め込みは**分割後の各出力ページ（確定した `CropBox` 領域）ごと**に行う。

- 既存テキスト層判定: ページ（および参照 `Form XObject`）のコンテンツストリーム内に `Tj` / `TJ` / `'` / `"` オペレータが含まれる場合、既定ではそのページのOCRをスキップする（`--force-ocr` 指定時のみ実行）。
- ストリーム追記: 元の `/Contents`（単一参照または配列）の末尾に、独立した `Stream` オブジェクト（`q ... BT 3 Tr ... ET Q`）を追加する。元の画像・描画ストリームは一切デコード・再エンコードしない。

### 4.2 画像ピクセル座標からPDFユーザー空間への逆変換

分割後の出力ページの有効 `CropBox` を `[x0, y0, x1, y1]`（PDFユーザー空間 `pt`、左下原点）、正規化回転角を `R`（`0` / `90` / `180` / `270` 時計回り）、`hayro` が描画した表示画像のサイズを `(W_px, H_px)`、表示空間サイズを `(W_disp, H_disp)` とする。

表示画像上の点 `(px, py)`（左上原点、`0 <= px <= W_px`, `0 <= py <= H_px`）をまず正規化表示座標 `(u, v)` に変換する:
- `u = px / W_px`（視覚上の左→右 `0.0..1.0`）
- `v = py / H_px`（視覚上の上→下 `0.0..1.0`）

次に `/Rotate` ごとに PDF ユーザー空間 `(X_pdf, Y_pdf)` とベースライン方向ベクトル（テキスト行列 `Tm = [a b c d e f]` の回転成分）へ写像する:
- **`Deg0`**: `X = x0 + u * (x1 - x0)`, `Y = y1 - v * (y1 - y0)`、横書き進行方向 `(+1, 0)`
- **`Deg90`**（時計回り90度回転表示）: 視覚左→右が `+Y`、視覚上→下が `+X` に対応するため、`X = x0 + v * (x1 - x0)`, `Y = y0 + u * (y1 - y0)`、横書き進行方向 `(0, +1)`
- **`Deg180`**: `X = x1 - u * (x1 - x0)`, `Y = y0 + v * (y1 - y0)`、横書き進行方向 `(-1, 0)`
- **`Deg270`**: `X = x1 - v * (x1 - x0)`, `Y = y1 - u * (y1 - y0)`、横書き進行方向 `(0, -1)`

縦書き行（ポリゴンの高さが幅の1.5倍超かつ複数文字）の場合は、読み順を「右列→左列、上→下」にソートし、1文字ずつ縦方向に配置するか縦書き進行行列で配置することで、範囲選択とコピー順序を自然にする。

### 4.3 極小 Glyphless Font と `ToUnicode` CMap

- クレート内に空グリフのみを持つ極小 TrueType フォント（数KB、Apache-2.0 / パブリックドメイン互換で自己生成した固定バイト列）を1つ保持し、PDF文書につき1回だけ `/FontFile2` として埋め込む。
- フォント辞書は `/Subtype /Type0`、`/Encoding /Identity-H`、子フォント `/Subtype /CIDFontType2`、`/CIDToGIDMap /Identity`、固定幅 `/DW 1000`（ASCII半角は `/W` で `500`）とする。
- 文書内で出現した全 Unicode スカラー値（サロゲートペア含む UTF-16BE 対応）から動的に `ToUnicode` CMap ストリーム（`beginbfchar` / `endbfchar` を100件単位でチャンク分割）を生成する。
- 各OCRテキスト行のポリゴン幅 `W_box_pt` とフォント計算幅 `W_glyph_pt` の比から水平スケーリング `Tz = (W_box_pt / W_glyph_pt) * 100.0` を設定し、ビューア上の選択ハイライト矩形が元スキャン文字の両端に一致するようにする。

---

## 5. AIメタデータ支援とプロバイダ設計

### 5.1 共通インターフェース

```rust
pub struct MetadataSuggestion {
    pub suggested_filename: String, // 拡張子なし・OS禁止文字除去済みベース名
    pub category: String,           // 例: "請求書", "領収書", "契約書", "書籍・論文", "試験・教材", "行政書類", "その他"
    pub summary: String,            // 100-200字程度の日本語要約
    pub provider_used: String,      // "apple_intelligence" | "openai_compat" | "heuristic"
    pub fallback_reason: Option<String>,
}
```

長文PDF（数百ページ）ではコンテキスト上限を超えないよう、先頭数ページ・見出し候補（フォントサイズ相当のポリゴン高さが大きい行）・日付/金額表現を含む行を優先サンプリング（上限約 4,000 文字）してプロバイダへ渡す。

### 5.2 プロバイダ解決規則

- `--ai-provider auto`（既定）:
  1. `macOS aarch64` かつ `FoundationModels` が実行時利用可能（`SystemLanguageModel.default.availability == .available`）なら `apple_intelligence` を実行
  2. 利用不可・ガードレール拒否・推論エラー時はエラー終了せず `heuristic` に自動フォールバックし、`fallback_reason` を記録（**外部ネットワーク通信は一切発生しない**）
- `--ai-provider apple`: Apple Intelligence を強制指定（非対応環境では明示エラーを返し、`auto` 時は自動フォールバックとする）
- `--ai-provider heuristic`: 常に内蔵ヒューリスティックを使用
- `--ai-provider openai-compat`: ユーザーが明示指定した場合のみ OpenAI 互換 Chat Completions API（`<base_url>/chat/completions`）へリクエストを送信する。

### 5.3 Apple Intelligence 条件付きビルド（3 OS / `crates.io` 互換）

- `build.rs` で `CARGO_CFG_TARGET_OS == "macos"` かつ `CARGO_CFG_TARGET_ARCH == "aarch64"` のとき、`xcrun --show-sdk-version` 等で macOS 26 以上の SDK と `swiftc` の有無を検査する。
- 条件を満たす場合のみ極小 Swift ソース（`src/ai/swift/foundation_models_bridge.swift`）を静的ライブラリとしてコンパイルし、`-weak_framework FoundationModels` でリンクする。
- 古い Xcode 環境、Intel Mac、Linux、Windows、`crates.io` からのビルドでは Swift コンパイルを自動スキップし、スタブ（利用不可を返す関数）にフォールバックすることでビルド破壊をゼロにする。

### 5.4 OpenAI互換プロバイダの必須条件（通信中可視化と7日間保持の通信ログ）

1. **サイレント通信の禁止（通信中の明示表示）**:
   - **CLI**: リクエスト開始時に標準エラー出力へ `[AI] Communicating with <base_url> (model=<model>)...`、完了/失敗時に `[AI] Finished (<status>, <elapsed_ms>ms)` を必ず出力する（`--quiet` 指定時も外部通信インジケータは抑制しない）。
   - **GUI**: Tauri イベント `pdfukei://ai-network-status`（`{ active: true/false, host, model, status }`）を発火し、UI上に接続先ホスト名とスピナー付きの「通信中」バッジをリアルタイム表示する。
2. **通信ログの7日間限定保存（JSONL・日次ローテーション・自動パージ・認証情報マスク）**:
   - ディスク肥大化と書類テキストの無期限残留を防ぐため、**保持期間は直近7日間（168時間）のみ**とし、永続保存はしない。
   - 既定保存先ディレクトリ（日次ファイル `ai-comm-YYYY-MM-DD.jsonl`）:
     - macOS: `~/Library/Application Support/pdfukei/logs/ai-comm-YYYY-MM-DD.jsonl`
     - Windows: `%LOCALAPPDATA%\pdfukei\logs\ai-comm-YYYY-MM-DD.jsonl`
     - Linux: `${XDG_DATA_HOME:-~/.local/share}/pdfukei/logs/ai-comm-YYYY-MM-DD.jsonl`
   - 自動パージ規則:
     - 既定ディレクトリ運用時は、ログ書込み時（およびGUIでのログ一覧/フォルダ参照時）に7日より古い `ai-comm-*.jsonl` を自動削除する。
     - `--ai-comm-log <PATH>` で単一ファイルパスが明示指定された場合も、書込み時に `timestamp` が現在時刻から7日（168時間）を超えた古いレコードを除外（コンパクション）して7日分のみを残す。
   - ログファイルはパーミッション `0600`（Unix系）で作成する。
   - 記録フィールド: `timestamp`, `request_id`, `endpoint_url`, `model`, `input_filename`, `request_headers_masked`（`Authorization: Bearer [REDACTED]`）, `request_body`, `response_status`, `response_body`, `elapsed_ms`, `error`。APIキー平文はログ・エラー文言のいずれにも絶対に出力しない。

---

## 6. 非破壊出力・エラー処理・リネーム安全性

- **一時ファイル経由のアトミック書き出し**: PDF保存は出力先と同一ディレクトリ内の一時ファイル（`.pdfukei-tmp-*`）へ書き出してから `persist` / `rename` する。OCR途中でのエラーやキャンセル時に不完全なPDFが残らず、元の入力PDFは読み取り専用のまま一切変更されない。
- **リネーム適用規則**: `--suggest-metadata` 単体では提案を表示・JSON出力するのみで出力ファイル名は従来通り（`<stem>_single.pdf` 等）。`--apply-rename`（またはGUIでのリネーム承認）指定時のみ、`suggested_filename` をファイル名サニタイズ（`/ \ : * ? " < > |` 制御文字・予約名・長さ上限の正規化）した上で出力パスとし、既存の `ensure_writable_output`（原本同一判定・`--force` 無し上書き拒否）を必ず通す。

---

## 7. テスト戦略

- **単体テスト**:
  - `/Rotate` (0/90/180/270) × 非ゼロ原点 `CropBox` での px→pt 座標逆変換テスト
  - UTF-16BE（日本語漢字・ひらがな・記号・サロゲートペア絵文字/異体字）の `ToUnicode` CMap 生成・ラウンドトリップ解析テスト
  - 縦書き・横書き混在ポリゴンの読み順ソートテスト
  - ヒューリスティックメタデータ抽出・ファイル名サニタイズ・通信ログのAPIキー `[REDACTED]` マスクおよび **7日超ログ自動パージ（時刻注入テスト）**
- **統合テスト**:
  - 見開き合成PDF（日本語描画画像入り）に対する分割＋OCR＋透明テキスト埋め込み実行後、元の画像ストリームがバイト単位で無変更であること、および各ページのコンテンツストリーム＋`ToUnicode` から正しい日本語がページ別に抽出できること（左右ページのテキスト混入がないこと）
  - ローカルモックHTTPサーバに対する `openai-compat` 呼び出しで、stderr 通信表示と日次 `ai-comm-YYYY-MM-DD.jsonl`（または `--ai-comm-log`）への記録・7日超パージ・秘密情報マスクが行われること
- **E2E・実機検証**:
  - CLI `--ocr` / `--no-split` / `--suggest-metadata` / `--apply-rename` / `--format json` のE2Eテスト
  - `tests/cli_help_parity.rs` / `tests/docs_site.rs` / `tests/architecture_guard.rs` を含む `make ci` 全パス
  - macOS プレビュー（PDFKit）・ブラウザ（PDFium / pdf.js）での日本語検索・範囲選択・コピー＆ペースト目視確認

---

## 8. 垂直スライスPBI分解

1. **PBI-08**: オンデバイスOCR抽出とモデル探索基盤（`hayro` + `pure-onnx-ocr` PP-OCRv6 + CLI JSON出力）
2. **PBI-09**: 無劣化・透明テキストPDF埋め込み（極小 Glyphless Font + `ToUnicode` + `/CropBox`・`/Rotate` 整合 + アトミック保存）
3. **PBI-10**: AIメタデータ提案・リネーム支援（`FoundationModels` 条件付きSwiftブリッジ＋ヒューリスティックフォールバック＋`--apply-rename`）
4. **PBI-11**: ユーザー選択式 OpenAI互換プロバイダ連携（通信中の明示インジケータ＋APIキーマスク付き・7日間保持JSONL通信ログ）
5. **PBI-12**: Tauri GUI 統合（PP-OCRv6 `small` 同梱配布・OCRトグル・メタデータ提案＆リネーム承認UI・通信中バッジ＆7日保持通信ログ閲覧導線）
