# PBI: Layer 1 の Form XObject 化で /Group・/UserUnit 等のページ属性を仕様どおり保持または明示スキップする

優先度: 順位14 / RICE 1.2（Reach 3 × Impact 1 × Conf 0.8 / Effort 2）
依存: 17 完了後（`src/clean/compose.rs` を共有）

## ユーザーストーリー

透明グループ（`/Group`）や `/UserUnit` を持つ PDF を `--clean` で清書する利用者として、清書後も透明表現や物理寸法が意図せず変わらず、対応しない属性は黙って壊さず警告または明示スキップしてほしい。なぜなら現在の `rewrite_page_with_form_xobject` は `/Contents` と `/Resources` を新しい Form XObject／ラッパーへ移す際にページの `/Group` や `/UserUnit` 等の意味論を引き継がず、透明合成や pt 換算サイズが変化し得るから。

## ビジネス価値

- 透明グループや単位指定を含む PDF でも `--clean` の出力見た目・物理サイズが入力と一致するか、明示的にスキップ理由がレポートされる。
- Form XObject 変換で保持/削除するページ属性の契約がコードとテストで明文化され、将来の PDF 機能追加時の回帰を防ぐ。
- 測定方法: `/Group` 付きページで清書後も Form XObject/ラッパーに `/Group` が保持され `hayro` 描画結果が同等であること、`/UserUnit` 付きページで表示サイズが入力と一致するか `CleanSkipReason`/警告で明示スキップされること。

## BDD受け入れシナリオ

```gherkin
Scenario: /Group を持つ透明ページの清書後も透明合成が保たれる
  Given /Group（透明グループ）と半透明コンテンツを含む合成 PDF ページがある
  When  --clean で Layer 1 清書する
  Then  新しい Form XObject またはラッパーページに /Group が引き継がれる
  And    清書前後で hayro 再描画した見た目が一致する（または非対応として明示スキップされる）

Scenario: /UserUnit 付きページの物理寸法が黙って変化しない
  Given /UserUnit 2 と MediaBox 300x400 を持つページがある
  When  --clean（--unify-margins を含む）で清書する
  Then  出力ページの表示寸法は入力の物理寸法と整合するか、未対応の明示スキップ理由・警告が記録される
  And    /UserUnit を無視した半分サイズのページが黙って生成されない

Scenario: 属性を持たない通常ページの既存無劣化契約は変わらない
  Given /Group・/UserUnit を持たない通常のスキャンページがある
  When  --clean で清書する
  Then  既存の無劣化 Form XObject 化・画像 SHA-256 一致・余白統一テストが従来どおりパスする
```

## 受け入れ基準

- [x] `/Group`・`/UserUnit`・`/Trans`・`/Metadata` 等、Layer 1 ラッパー化で意味が変わり得るページ属性の扱い（保持・変換・削除・スキップ）をコード上で明示的に定義する
- [x] `/Group` を保持するページでは Form XObject または出力ページ辞書へ適切に引き継ぎ、透明表現が壊れない（対応しない構成は `CleanSkipReason` 追加または警告＋元ページ保持で明示スキップする）
- [x] `/UserUnit` を扱う場合、`MediaBox`/`CropBox` と座標変換・出力寸法計算に `UserUnit` を反映する。未対応とする場合は該当ページを明示的にスキップし、`--dry-run --format json` の `clean` レポートに理由が残るようにする
- [x] `/Group` 保持（または明示スキップ）と `/UserUnit` 寸法保持（または明示スキップ）を検証する合成 PDF テストを追加する
- [x] 既存の `layer1_clean_preserves_image_sha256_straightens_skew_clips_border_and_aligns_ocr_text` 等がパスし、通常ページへの回帰がない
- [x] 仕様を詳細設計書または `CHANGELOG.md` / README に記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--clean --dry-run --format json` で `/UserUnit` 等の未対応ページがスキップされる場合に `skipped_reason` が確認できること、CLI 実出力の MediaBox/CropBox と `hayro` 描画寸法を検証する。

### 統合テスト
- 合成 PDF に `/Group` 付き半透明矩形ページを追加し、`split_pdf_bytes` の `--clean` 出力でページ辞書または Form XObject 辞書に `/Group` が保持されること、`hayro` 描画の半透明画素が入力と一致（または明示スキップ）を確認する。
- `/UserUnit 2` のページを追加し、出力ページの表示寸法が入力と整合するか、スキップ理由が記録されることを確認する。

### 単体テスト
- ページ属性引き継ぎの純粋ヘルパー（辞書のコピー/削除/スキップ判定）と `rewrite_page_with_form_xobject` の単体テストで、`/Group` 保持・`/Thumb` 等削除・`/UserUnit` 判定を検証する。

## 実装アプローチ

- **Outside-In**: `/Group` 付きページと `/UserUnit` 付きページの合成 PDF テストを追加し、現状で属性が失われる（または半分サイズになる）ことを確認する。
- **Red-Green-Refactor**: `compose.rs` のページラッパー生成で保持/変換する属性を明示的に扱い、未対応属性は警告または専用スキップ理由で安全に保持する。通常ページ経路の画像 SHA-256 無劣化契約を維持する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: 17 完了後（同じ `src/clean/compose.rs` を共有）。
- 設計選択: `/UserUnit` の完全サポートは座標・出力ページ寸法・OCR 座標へ波及するため、今回のスコープでは「明示スキップ（元ページ保持＋警告＋skipped_reason）」を許容する。`/Group` は Form XObject 辞書へのコピーで比較的容易に対応可能。
- 互換性: 既存の `CleanSkipReason` に `Annotations` / `UserOverride` がある。新規理由を追加する場合は GUI の表示・JSON 契約・CLI ドキュメントを同期する。
- 非機能要件: 画像ストリームの再圧縮は行わない（I1 維持）。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "fn rewrite_page_with_form_xobject\|form_dict\|UserUnit\|Group\|remove(b\"Thumb\")\|remove(b\"TrimBox\")" src/clean/compose.rs
```

確認済みの事実:
- `src/clean/compose.rs:407-490` 付近の `rewrite_page_with_form_xobject` は `form_dict` に `Type/Subtype/FormType/BBox/Resources` のみ設定し、元ページの `/Group` を Form へ引き継いでいない。
- 出力ページ辞書は `Contents` / `Resources` / `MediaBox` / `CropBox` / `Rotate` を設定し `Thumb`/`TrimBox`/`BleedBox`/`ArtBox` を削除するが、`/UserUnit` の検査や座標スケーリングは行っていない。
- 既存テストは画像 SHA-256 無劣化・回転/傾き・`/Annots` スキップを検証しているが、`/Group` や `/UserUnit` のページ属性テストは存在しない。

### 実装手順

1. `/Group` 付き透明ページと `/UserUnit 2` 付きページの合成 PDF テストを追加し、現状の属性消失・寸法不整合を確認する。
2. 保持/削除/スキップするページ属性の一覧と扱いを実装コメント・ヘルパーに明文化する。
3. `/Group` を Form XObject またはラッパーへ引き継ぐ実装を追加する。`/UserUnit` は座標変換へ反映するか、未対応として該当ページを安全にスキップし警告・JSON レポートへ理由を残す（`--dry-run --format json` と CLI/GUI の `format_gui_error` 等を整合させる）。
4. `CHANGELOG.md` / 必要なら詳細設計書・README を更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- `/Group` をページ側と Form 側の両方に誤って二重適用すると透明合成が変わる。PDF 仕様（ページの Group と Form の Group の継承）を確認して適切な側へ設定する。
- `/UserUnit` を単純に削除すると物理寸法が変わる。サポートしない場合でも黙って無視せず、元ページ保持のスキップ経路を用意する。
- Form XObject 内の画像・フォントの ObjectId をそのまま維持し、SHA-256 無劣化テストを壊さないこと。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md` / 設計書・README の該当箇所）
