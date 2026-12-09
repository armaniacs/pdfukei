# PBI: オンデバイス日本語OCR抽出とモデル探索基盤（pure-onnx-ocr + hayro + CLI出力）

## ユーザーストーリー
スキャンPDFを扱うCLI利用者（および自動化エージェント）として、文字層のない日本語スキャンPDFから端末内完結でページ別テキスト・ポリゴン座標・信頼度を抽出したい、なぜなら機密書類を外部クラウドに送信せずに文字情報を取得し、後続の透明テキスト埋め込みやメタデータ生成の土台にするためだから

## 優先度
- 順位: 01 / 05（本ラウンド先頭: `2026-12-09-08`）
- RICEスコア: 8.1（Reach=9 / Impact=3 / Confidence=0.9 / Effort=3）
- 根拠: 透明テキスト埋め込み（PBI-09）・AIメタデータ提案（PBI-10/11）・GUI統合（PBI-12）すべてが依存する最上流の垂直スライスであり、単独でもスキャンPDFのCLI OCR検査（`--dry-run --ocr --format json` 等）として即座に価値を提供する

## ビジネス価値
- 外部C/C++ランタイムやクラウドAPIに一切依存せず、Pure Rustバイナリ単体で日本語スキャンPDFの文字認識が可能になる
- 測定方法: 日本語スキャンPDFを入力としてCLIからページ別テキスト・ポリゴン座標・信頼度スコアがJSON/テキストで取得でき、低信頼度ノイズがしきい値で除外されること

## BDD受け入れシナリオ

```gherkin
Scenario: 見開きスキャンPDFを分割判定しつつページ別に日本語OCR抽出できる
  Given 日本語文字画像を含む見開きスキャンPDFとローカルまたはキャッシュ済みのPP-OCRv6 smallモデルが存在する
  When `--ocr --dry-run --format json` を指定してCLIを実行する
  Then 分割後の各出力ページ単位で日本語テキスト行・4点ポリゴン座標・信頼度スコアがJSONに出力され、しきい値未満の低信頼度行は除外される

Scenario: 明示モデルディレクトリが空または壊れている場合に安全にエラーを返す
  Given 存在しない、またはSHA-256/ファイル構成が不正な `--ocr-model-dir` が指定されている
  When `--ocr` を指定してCLIを実行する
  Then 元の入力PDFを一切変更せず、不足ファイルまたは検証失敗の理由を示す明確なエラーメッセージと非ゼロ終了コードを返す
```

## 受け入れ基準
- [ ] `pure-onnx-ocr` と既存の `hayro` を連携し、分割後の各出力ページ（確定した `CropBox` と `/Rotate` 表示空間）の画像から日本語テキスト・ポリゴン座標・信頼度を抽出できる（AC-1）
- [ ] `--ocr-min-score <FLOAT>`（既定 `0.5`、範囲 `0.0..=1.0`）未満の低信頼度テキスト行が除外される
- [ ] モデル探索順が「① `--ocr-model-dir` / 環境変数 → ② 実行ファイル同梱リソースディレクトリ → ③ OS標準キャッシュディレクトリ（未取得時はSHA-256検証付きオンデマンド取得）」に統一されている
- [ ] `--ocr-model <small|medium>`（既定 `small`）および `--no-split`（単ページPDFへの分割なしOCR実行）がCLIで指定できる
- [ ] 複数ページ処理時に `OcrEngine` の再利用・`warmup` が行われ、ページごとに再初期化しない
- [ ] 縦書き・横書きに応じた自然な読み順ソート（横書き: 上→下・左→右、縦書き: 右→左・上→下）が適用される
- [ ] `README.md`・`docs/cli.html`・`docs/en/cli.html` のオプション表が更新され、`tests/cli_help_parity.rs`・`tests/docs_site.rs`・`tests/architecture_guard.rs` を含む `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI `--ocr --dry-run --format json`（テスト用モデルまたはフィクスチャ指定）でのJSON出力契約・終了コード検証
- 不正な `--ocr-min-score`（負数・1.0超）や不正な `--ocr-model-dir` 指定時のバリデーションエラー検証

### 統合テスト
- `hayro` による `CropBox`・`/Rotate` (0/90/180/270) 適用済みページのラスタライズ出力が視覚上の正しい向き・切り出し領域になっていることの検証
- モデルストアの探索優先順位（明示指定 ＞ 同梱 ＞ キャッシュ）およびSHA-256不一致時の拒否・一時ファイル破棄テスト

### 単体テスト
- 信頼度フィルタリング境界値テスト（`score == min_score` は採用、未満は除外）
- 横書き段組・縦書き行のポリゴン読み順ソートテスト
- `OcrOptions::validate()` の境界値テスト

## 実装アプローチ
- **Outside-In**: CLIの `--ocr --dry-run --format json` E2Eテストから書き始め、失敗を確認してから `src/ocr/` モジュールを実装する
- **Red-Green-Refactor**: モデル探索・読み順ソート・ラスタライズ切り出しを独立関数としてTDDで実装し、グリーン後に整理する

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（本ラウンドの先頭PBI）。設計全体は `pbi/2026-12-09-08-ocr-ai-metadata-design.md` を参照
- テスタビリティ: CI環境で毎回数十MBのモデルを外部ダウンロードしないよう、モデルローダとOCRランナーはトレイトまたはモック差し替え可能な境界（`OcrBackend`）を持たせ、実モデル統合テストはローカルモデル存在時または軽量フィクスチャで検証可能にする
- 非機能要件: `tests/architecture_guard.rs` の `no_external_system_pdf_library_dependency`（I3）を厳守する。HTTP取得が必要な場合も軽量Pure Rustクレート（`ureq` 等、TLSは `rustls`）を用い、PDFデータ自体は外部へ一切送信しない

## 実装者向け注記

### 現状コードの確認
```bash
# hayro による既存ラスタライズ実装を確認
grep -rn "hayro" src/ Cargo.toml
# CLIフラグとパリティテストの確認
grep -rn "CommandFactory" tests/
```

調査済み事実: `src/preview.rs` と `src/detector/mod.rs` で既に `hayro` によるページ描画が使われている。ただし `preview.rs` は元の未分割ページ全体を描画しているため、分割後の各 `CropBox` 領域（左右ページ個別）を切り出してOCRに渡すラスタライズヘルパーを `src/ocr/render.rs` に用意すること。

### 実装手順
1. CLI引数（`--ocr`, `--no-split`, `--ocr-model`, `--ocr-model-dir`, `--ocr-min-score`）とバリデーションのE2E失敗テストを追加
2. `src/ocr/model_store.rs` の3段探索＋SHA-256検証の統合・単体テストを追加して実装
3. `src/ocr/reading_order.rs` と `src/ocr/render.rs`（`CropBox` + `/Rotate` 対応ラスタライズ）をTDDで実装
4. `pure-onnx-ocr` エンジン初期化・`warmup`・再利用ランナーを接続し、`--dry-run --ocr --format json` にOCR結果配列を露出
5. `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を更新し `make ci` を通す

### 落とし穴
- 見開きページを分割する際、分割前の全幅画像をそのまま1回OCRして両ページに同じ文字列を持たせると左右ページのテキストが混ざる。必ず分割後の各出力ページ領域ごとに座標を切り分けること
- CI上でネットワーク依存テストを常時走らせるとフレーキーになるため、ダウンロード処理のテストはローカルHTTPモックまたはファイルフィクスチャで行うこと
- CLIフラグを追加すると `tests/cli_help_parity.rs` と `tests/docs_site.rs`（日英 `cli.html` の `#options` 表）が必ず検査されるため、同時に更新すること

## Definition of Done
- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が全パスする
- [ ] コードレビュー・リファクタリング完了
- [ ] ドキュメント更新済み（`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md`）
