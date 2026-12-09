# PBI: 無劣化・透明テキストPDF埋め込み（極小 Glyphless Font + ToUnicode + CropBox/Rotate整合）

## ユーザーストーリー
スキャンPDFを扱うユーザーとして、見開き分割（または単ページ維持）した出力PDFに元の画質を1ビットも劣化させないまま透明テキストを埋め込みたい、なぜならmacOSプレビューやブラウザ、Acrobat等の標準ビューアで日本語全文検索やテキスト選択・コピー＆ペーストを文字化けや位置ズレなく行いたいから

## 優先度
- 順位: 02 / 05（`2026-12-09-09`）
- RICEスコア: 7.7（Reach=9 / Impact=3 / Confidence=0.85 / Effort=3）
- 根拠: PBI-08のOCR抽出結果を受け取り、検索可能なPDF（Searchable PDF）として完成させる本命機能。AC-2・AC-3・AC-4を直接達成する

## ビジネス価値
- 見開きスキャンPDFの「単ページ分割」と「全文検索・コピペ対応化」が外部ツール無し・無劣化1パスで完結する
- 測定方法: 出力PDFの元画像ストリームがバイト完全一致で維持されたまま、埋め込まれた日本語文字列が文字化けなく検索・抽出でき、配置座標が `CropBox`・`/Rotate` (0/90/180/270) と整合していること

## BDD受け入れシナリオ

```gherkin
Scenario: 見開きスキャンPDFを無劣化分割しつつ各ページに日本語透明テキストを埋め込める
  Given 日本語文字を含む見開きスキャンPDF（または `/Rotate` 90/180/270 を含むPDF）が存在する
  When `pdfukei input.pdf --ocr -o output.pdf` を実行する
  Then `output.pdf` の元画像および元コンテンツストリームは再圧縮されず維持され、分割後の各ページには対応する領域だけの不可視テキスト（`3 Tr`）と `ToUnicode` CMap が埋め込まれて日本語検索・抽出ができる

Scenario: 既にテキスト層があるページは二重埋め込みせずスキップし、エラー時は元PDFと出力先を破壊しない
  Given テキスト埋め込み済みページと画像のみのページが混在するPDFが存在する
  When `--force-ocr` を付けずに `--ocr` を実行する（または処理途中でI/O・OCRエラーが発生する）
  Then 既存テキスト有ページはスキップされて検索ヒットが重複せず、エラー発生時は一時ファイルが破棄されて元PDFも不完全な出力ファイルも残らない
```

## 受け入れ基準
- [ ] `--ocr` 未指定時は既存の `split_pdf_bytes` の挙動を一切変更せず、`tests/architecture_guard.rs` の `lossless_crop_split_shares_content_streams`（I1）が無修正でパスする
- [ ] `--ocr` 指定時も元の `/Contents` ストリームや `/XObject` 画像をデコード・再圧縮せず、分割後の各出力ページごとに独立した透明テキストストリームを `[元ストリーム参照, OCRストリーム参照]` として配列追記する
- [ ] 極小 Glyphless TrueType フォント（空白グリフのみ・数KB）を `/FontFile2` として埋め込み、`Type0` / `CIDFontType2`（`Identity-H`）＋動的 `ToUnicode` CMap により日本語（サロゲートペア含むUTF-16BE）が文字化けなく検索・コピーできる（AC-3）
- [ ] 非ゼロ原点の `CropBox` および `/Rotate` 0/90/180/270 の全4方向で、画像px座標（左上原点）からPDFユーザー空間pt座標（左下原点）への逆変換と水平スケーリング（`Tz`）が機能し、文字位置が大きくズレない（AC-2）
- [ ] 既にテキスト描画オペレータ（`Tj` / `TJ` / `'` / `"`）を持つページは既定でOCR埋め込みをスキップし、`--force-ocr` 指定時のみ再埋め込みする
- [ ] 出力は同一ディレクトリ内の一時ファイル書き込み→アトミックリネームで行い、途中エラーや中断時に元のPDFおよび既存ファイルを破損・消失させない（AC-4）
- [ ] `make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `pdfukei input.pdf --ocr -o out.pdf` 実行後、`out.pdf` からページ別に日本語テキストが正しく復元できること、および左右分割ページ間でテキスト混入がないことの検証
- 既存テキスト層ありPDFへの `--ocr` スキップ動作と `--force-ocr` 強制実行の検証

### 統合テスト
- 元ページのコンテンツストリームおよび画像 `XObject` バイト列が `--ocr` 出力前後で1バイトも変化していないことの検証
- `/Rotate` 0/90/180/270 × 見開き分割後の各出力ページにおける `Tm` 配置座標検証
- 書込み途中エラー注入時に一時ファイルが清掃され、原本が無傷であることの検証

### 単体テスト
- `px_to_pdf_user_space` の4回転角×オフセット付き `CropBox` 座標変換テスト
- `ToUnicode` CMap 生成器（ASCII・ひらがな・漢字・100件超チャンク分割・サロゲートペアUTF-16BE）の単体テスト
- 既存テキスト層検出（`has_existing_text_operations`）の単体テスト

## 実装アプローチ
- **Outside-In**: 合成OCR結果を注入してPDF保存→テキスト抽出＆元ストリーム無変更を検証する統合テスト・CLI E2Eテストを先に書き、失敗を確認してから `src/pdf_text/` を実装する
- **Red-Green-Refactor**: 座標変換（`coords.rs`）、フォント＆CMap構築（`font.rs`）、ストリーム追記（`mod.rs`）を分離してTDDサイクルを回す

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-08（`2026-12-09-08-feat-ondevice-ocr-extraction.md`）の `OcrPageResult` 型を入力とする
- テスタビリティ: `pdf_text::embed_transparent_text_layer` は `pure-onnx-ocr` に直接依存させず、`&[OcrTextLine]` を受け取る純粋な `lopdf::Document` 変換関数にする。これにより重いONNX推論無しでミリ秒単位の座標・CMapテストを大量に回せる
- 非機能要件: Glyphless TTF は数KB以内に抑え、1ドキュメント内で単一フォントオブジェクトを全ページから参照共有してファイルサイズ肥大化を防ぐ

## 実装者向け注記

### 現状コードの確認
```bash
# 無劣化不変条件テストと splitter の Contents / CropBox 操作箇所を確認
grep -rn "Contents\|CropBox" src/splitter.rs tests/architecture_guard.rs
# geometry.rs の /Rotate 定義を確認
grep -rn "Rotation" src/geometry.rs
```

調査済み事実: `src/splitter.rs` は見開き分割時にページ辞書を複製して `/CropBox` のみを書き換えている。したがって分割後の2ページは同じ `/Resources` 辞書参照を共有している場合がある。フォントリソース（例: `/F_Ocr0`）を追加する際は、共有 `/Resources` 辞書をページ側で安全に実体化または文書共通フォント参照として登録し、既存フォント名（`/F1` 等）と衝突しない一意名（`/PdfukeiOcr0` 等）を使うこと。

### 実装手順
1. CLI `--ocr`（実ファイル出力）＋ `--force-ocr` のE2E失敗テストを追加
2. `src/pdf_text/coords.rs` で `/Rotate` 0/90/180/270 × `CropBox` の座標逆変換を単体テスト駆動で実装
3. `src/pdf_text/font.rs` で極小 Glyphless TTF・`Type0`/`CIDFontType2` 辞書・UTF-16BE `ToUnicode` CMap 生成を単体テスト駆動で実装
4. `src/pdf_text/mod.rs` で既存テキスト判定と `[orig_contents, ocr_overlay]` 追記、およびアトミック一時ファイル保存を実装
5. macOS プレビュー等で実スキャンPDFの日本語検索・選択ハイライトを確認し、ドキュメントを更新して `make ci` を通す

### 落とし穴
- `ToUnicode` CMap の `beginbfchar` ブロックは PDF / Adobe CMap 仕様上 **1ブロック最大100エントリ** の制限がある。100文字を超える場合は必ず100件ごとに `beginbfchar ... endbfchar` を分割しないと一部ビューアで後半の文字が文字化けする
- 元ページのコンテンツストリーム末尾でグラフィックス状態（CTM変換 `cm` 等）が変更されたまま終わっているPDFが存在する。追記する場合は元ストリーム側を `q` / `Q` で囲むか、別ストリームの座標系が汚染されないよう元ストリームが `Q` 不均衡でないか注意し、追加ストリーム自身も必ず `q BT 3 Tr ... ET Q` で囲むこと
- Unicode BMP外（U+10000以上、異体字や絵文字）は `ToUnicode` CMap 内で4桁16進2連のUTF-16BEサロゲートペア（例: `<D842DFB7>`）として出力する必要がある

## Definition of Done
- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] 実機ビューア（macOS プレビューおよびブラウザPDFビューア）で日本語検索・コピペが確認済み
- [ ] `make ci` が全パスする
- [ ] ドキュメント更新済み（`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md`）
