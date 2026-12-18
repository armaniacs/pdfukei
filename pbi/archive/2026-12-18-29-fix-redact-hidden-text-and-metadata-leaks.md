# PBI: `--redact-hidden` で OCR 透明テキストの非表示側と `/Metadata` 等の残留経路を塞ぐ

優先度: 次ラウンド / 見積もり 2 SP
依存: なし（PBI-28 と並列可）。前段 `pbi/2026-12-15-02-feat-redact-hidden-half.md` の Slice 3 のうち残留経路を分割したもの。

## ユーザーストーリー

`--redact-hidden` を使う教員・配布担当者として、画像の非表示側を消した後も OCR 透明テキストやページ `/Metadata` から非表示側の情報が漏れないようにしたい。なぜなら Slice2 までで画像ストリームと `/Thumb` は処理しているが、透明テキスト層や `/Metadata` 等のページ付随情報は未検証・未処理であり、画像だけ消してもテキストやメタデータから内容が復元され得るから。

## ビジネス価値

- 非表示側の画像だけでなく、透明テキスト・メタデータ経由の情報漏えいも防ぐか、未対応なら明示的に失敗させられる。
- `--redact-hidden` の「除去できたことを保証できない場合は成功扱いにしない」という方針を残留経路にも徹底できる。

## 背景（確認済み事実）

- `src/redact/mod.rs` はページ辞書の `/Thumb` を削除するが、`/Metadata` の扱いは実装していない（`src/redact/mod.rs` の `redact_page` 参照）。
- `src/redact/raster.rs:124-134` の `parse_image_draws` は `Tj` / `TJ` / `'` / `"` を検出すると「existing text operators; hidden-side text redaction is not supported yet」で fail-closed エラーにする。OCR 透明テキストを埋めた PDF に `--redact-hidden` を適用した場合の扱いが明示されていない。
- `pbi/archive/2026-12-15-02-feat-redact-hidden-half.md` の Slice3 残課題に「OCR 透明テキストの非表示側除去」「`/Metadata` の扱い」が挙げられていた（2026-12-18 に Slice1/2 完了、Slice3 を PBI-28 と本 PBI に分割）。
- `src/pdf_text/` に透明テキスト層の埋め込み・テキスト抽出の知識があり、`src/redact/cleanup.rs` に到達性走査がある。

## BDD受け入れシナリオ

```gherkin
Scenario: OCR 透明テキスト付きページの非表示側テキストが残留しない
  Given 左のみ／右のみで --redact-hidden 対象になるページに OCR 透明テキストが埋め込まれている
  When  --redact-hidden を付けて分割する
  Then  非表示側のテキストが出力 PDF のテキスト抽出から取得できない
  # 実装できない場合は、透明テキスト付きページを理由付きエラーで fail-closed する

Scenario: ページの /Metadata に非表示側の情報が残留しない
  Given 対象ページに /Metadata が付いている PDF がある
  When  --redact-hidden を付けて分割する
  Then  ページ /Metadata が除去される、または未対応として理由付き fail-closed になる
  And    --redact-hidden なしの出力はバイト単位で変わらない

Scenario: 注釈や既存テキストなど未対応の残留経路は成功扱いにしない
  Given 対象ページに /Annots・既存テキスト・未対応の残留情報がある
  When  --redact-hidden を実行する
  Then  成功扱いにせず、ページと理由を示すエラーになる
```

## 受け入れ基準

- [x] OCR 透明テキスト付きページに対して、非表示側テキストを除去するか、透明テキストの存在を検出して理由付き fail-closed にする（どちらを採るか実装前に決定し記録する）
- [x] ページ `/Metadata` を除去して到達不能オブジェクトも掃除する、または非対応として理由付き fail-closed にする（どちらを採るか決定し記録する）
- [x] 非表示側の画像・テキスト・メタデータが出力 PDF の画像/テキスト抽出経路から取得できないことを合成 PDF で検証する
- [x] `--redact-hidden` なしの出力がバイト単位で不変である回帰テストを維持する
- [x] 既存の `tests/redact_hidden*.rs` と `make ci` がパスする
- [x] `README.md` / `docs/cli.html` / `docs/en/cli.html` / `CHANGELOG.md` に挙動（除去 or fail-closed）を明記する
- [x] 最終ゲート `RUSTC_WRAPPER="" make ci` がパスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成 PDF に透明テキストと `/Metadata` を付与し、CLI で `--redact-hidden` を実行して出力 PDF のテキスト抽出・メタデータを確認する。

### 統合テスト
- 透明テキスト付きページ・`/Metadata` 付きページで、除去方針なら出力から消えていること、fail-closed 方針なら理由付きエラーになることを固定する。
- 既存の画像 redaction テスト（Flate/CCITT/JPEG、共有 XObject、インライン Flate）が回帰しないことを確認する。

### 単体テスト
- 透明テキスト演算子の検出と `/Metadata` 参照の除去対象収集を単体テストする。
- 到達性走査で旧 `/Metadata` オブジェクトが残らないことを確認する。

## 実装アプローチ

- **Outside-In**: 透明テキスト付き・`/Metadata` 付きの合成 PDF テストを先に追加し、現状未対応・残留することを確認する。
- **Red-Green-Refactor**: 透明テキストについては `pdf_text` の座標・演算子知識を再利用して非表示側文字を除去するか、安全に検出して fail-closed を選ぶ。`/Metadata` はページ辞書から参照を外し、候補オブジェクトを到達性走査で掃除する。

## 見積もり

2 SP

## 技術的考慮事項

- 既存の `parse_image_draws` はテキスト演算子があると即エラーにしているため、透明テキスト除去を実装する場合は画像 redaction とテキスト処理の順序・座標系（`/Rotate`・`CropBox`・Form XObject）を `src/pdf_text/coords.rs` に合わせて検証する。
- fail-closed を選ぶ場合も、エラーメッセージにページ・理由を含め、既存のエラー二重ラップを避ける。
- `/Metadata` はページだけでなく文書カタログの XMP に情報がある場合もあり得るため、対象外範囲を明記する。

## 裁定・実装結果（2026-12-18）

- **OCR 透明テキスト等のテキスト演算子**: 非表示側だけを安全に除去する座標・Form 変換の検証コストが高いため、既存の fail-closed を明示強化する方針を採った。`src/redact/raster.rs` のエラーメッセージに OCR 透明テキストを含む旨を明記し、透明テキスト付きページがページ番号と理由付きでエラーになることを `tests/redact_hidden_slice3.rs` で固定した。
- **ページ `/Metadata`**: ページ辞書の `/Metadata` 参照を除去し、到達性走査で旧メタデータオブジェクトも削除する方針を採った。`--redact-hidden` なしではメタデータが保持される回帰テストも追加した。
- 文書カタログ全体の XMP メタデータはページ非表示側の情報とは限らないため、本 PBI の対象外として既存挙動を維持する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "Thumb\|Metadata\|Tj\|TJ\|parse_image_draws" src/redact/*.rs
grep -n "TextOp\|Tj\|TJ\|embed_transparent\|ToUnicode" src/pdf_text/*.rs
grep -n "reachable_objects\|before.difference\|candidates" src/redact/mod.rs src/redact/cleanup.rs
```

### 実装手順

1. 透明テキスト付き・`/Metadata` 付きの合成 PDF 回帰テストを追加し、現状の挙動（エラー/残留）を確認する。
2. 方針（除去または fail-closed）を裁定し、`src/redact/` に実装を追加する。
3. 到達性走査で旧オブジェクトが残らないことをテストする。
4. ドキュメントと CHANGELOG を更新し `RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 透明テキストを単純に全文削除すると可視側の OCR テキストも失われ、検索・コピー機能を壊す。非表示側だけを残す／除去する必要がある。
- `/Metadata` 参照を外しても別オブジェクトから参照されていれば残るため、到達性ベースの掃除と合わせて検証する。
- `--redact-hidden` なしの経路に一切影響を与えない。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] 残留経路のテストカバレッジが基準を満たす（E2E/統合/単体）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] ドキュメント・CHANGELOG 更新済み
