# PBI: `--redact-hidden` の追加画像形式・色空間（JPEG progressive / JPEG 2000 / JBIG2 / CCITT G3 / CMYK・16bit・Indexed）を技術検証して対応する

優先度: 次ラウンド / 見積もり 5 SP（技術検証 2 SP + 実装 3 SP 目安）
依存: なし（PBI-29 と並列可）。前段 `pbi/2026-12-15-02-feat-redact-hidden-half.md` の Slice 3 のうち画像形式・色空間を分割したもの。

## ユーザーストーリー

`--redact-hidden` を利用する教員・配布担当者として、追加の画像形式や色空間に対応していない場合も**黙って成功扱いせず**、対応可能なものは非表示側の画素を除去し、対応しないものは理由付きエラーで失敗してほしい。なぜなら Slice2 までで入手可能なサンプルと主要形式（Flate/CCITT G4/JPEG baseline）は扱えるが、progressive JPEG・CMYK/16bit/Indexed・CCITT G3、JPEG 2000/JBIG2 の扱いが未確定のままであり、形式判定を誤ると非表示側が残る危険があるから。

## ビジネス価値

- 未知の形式でも「成功したのに非表示側が残る」状態を防ぎ、fail-closed 契約を維持できる。
- 対応可能な色空間・形式を増やすことで、実スキャン PDF の redaction 失敗を減らせる。
- MSRV・ライセンス・純 Rust 制約を満たす実装可否を先に確定し、手戻りを防げる。

## 背景（確認済み事実）

- `src/redact/mod.rs:64-95` の `redact_pages_with_cancel` は 1 ページ内の複数画像・共有 XObject・インライン Flate 画像を処理するが、形式別処理は `src/redact/jpeg.rs` / `src/redact/ccitt.rs` / `src/redact/raster.rs` に分かれている。
- `src/redact/raster.rs` の `image_kind` / `ImageSpec` は Flate 系・CCITT G4・JPEG を分類し、非対応フィルタや色空間は fail-closed でエラーにする。
- `pbi/archive/2026-12-15-02-feat-redact-hidden-half.md` の Slice 3 には、JPEG progressive / JPEG 2000 / JBIG2、CCITT G3、CMYK/16bit/Indexed の追加検証と MSRV・純 Rust エンコーダの技術検証が残っていた（2026-12-18 に Slice1/2 を完了し、Slice3 を本 PBI と PBI-29 に分割）。
- `Cargo.toml` には `fax` / `dct-io` / `image` / `lopdf` があり、純 Rust・外部 PDF ライブラリ禁止の不変条件が `tests/architecture_guard.rs` で固定されている。

## BDD受け入れシナリオ

```gherkin
Scenario: 未対応形式は黙って成功せず理由付きエラーになる
  Given --redact-hidden 非対応の画像形式（例: progressive JPEG / JPEG 2000 / JBIG2 / 未対応色空間）を含むページがある
  When  --left-pages 1 --redact-hidden で分割する
  Then  非表示側が残る PDF を成功として出力しない
  And    ページ番号と画像・形式・理由を含むエラーになる
  # 既に対応する形式は非表示側画素が取り出せず、元画像の可視側画素は画素一致で保持される

Scenario: 対応可能な色空間・形式は可逆に redact される（または技術検証で明示的に非対応と裁定される）
  Given CMYK / 16bit / Indexed のページ全体画像を含む合成 PDF がある
  When  技術検証の裁定に従って --redact-hidden を実行する
  Then  対応と裁定した形式は可視側ピクセルが一致し非表示側が除去される
  And    非対応と裁定した形式は理由付きエラーで fail-closed する

Scenario: 技術検証結果が MSRV・依存・純 Rust 制約とともに記録される
  Given 追加形式の候補クレート・デコーダ・エンコーダを調査する
  When  調査結果を設計メモに記録する
  Then  形式ごとの対応可否・必要依存・MSRV・ライセンス・リスクと再見積もりが明記される
  And    外部 PDF ライブラリ・外部バイナリを導入しない判断が明記される
```

## 受け入れ基準

- [x] `pbi/` に追加形式の技術検証メモを作成し、JPEG progressive / JPEG 2000 / JBIG2 / CCITT G3 / CMYK・16bit・Indexed の対応可否・候補クレートまたは実装方針・MSRV・ライセンス・Effort を明記する
- [x] 対応可能と裁定した形式・色空間は `--redact-hidden` で可逆除去でき、可視側ピクセル一致・非表示側画素除去のテストを追加する
- [x] 非対応と裁定した形式は、ページ・画像・形式・理由を含む明示エラーで fail-closed し、成功扱いにならない回帰テストを追加する
- [x] 純 Rust・外部 PDF ライブラリ禁止・既存の JPEG 境界ブロック例外以外の非可逆再エンコード禁止を維持する
- [x] `--redact-hidden` なしの経路はバイト単位で不変のままである
- [x] `README.md` / `docs/cli.html` / `docs/en/cli.html` / `CHANGELOG.md` の対応形式記述を最新化する
- [x] 最終ゲート `RUSTC_WRAPPER="" make ci` がパスする

## テスト戦略（t_wadaスタイル）

### 技術検証（investigate）
- 各形式について小さな合成/実在サンプルを作り、現在の `--redact-hidden` が fail-closed に落ちるか確認する。
- 動的依存候補は crate のライセンス・メンテ状況・Rust MSRV・pure Rust 性を記録し、採否を決める。

### 統合テスト
- 形式ごとの合成 PDF（左/右で異なる色・パターン）を `--redact-hidden` に通し、ピクセル抽出で非表示側が残らないこと（対応形式）または明示エラー（非対応形式）を検証する。
- `--redact-hidden` なしの出力がバイト単位で不変であることを確認する。

### 単体テスト
- 色空間・ビット深度・フィルタ分類の境界値（CMYK, 16bit, Indexed, progressive SOF2, G3 等）を単体テストで固定する。

## 実装アプローチ

- **Outside-In / 技術検証先行**: まず形式別の現状挙動をテストで固定し、候補依存を評価。対応する形式から垂直に実装し、非対応形式は明示エラーを維持する。
- **Red-Green-Refactor**: 形式ごとに RED テストを追加 → 可逆 redact または fail-closed 実装 → 既存テスト確認。1形式ずつ独立してコミットする。

## 見積もり

5 SP（技術検証 2 SP + 対応形式の実装 3 SP 目安）。技術検証で JPEG 2000 / JBIG2 の純 Rust 対応が非現実的と判明した場合は、fail-closed 明示エラー + ドキュメント化で残りを縮小し再見積もりする。

## 技術的考慮事項

- 対象外にしづらいのは「対応していると誤認される」こと。非対応形式は必ずページ・画像・形式を名指ししてエラーにする。
- JPEG performance は baseline 既存の境界ブロック再エンコード例外のみ許可し、progressive を非可逆再エンコードで対応する場合は方針を明記して別途判断する。
- MSRV を引き上げる判断が必要な場合は `Cargo.toml` の `rust-version` と CI の Rust バージョン、ドキュメントを同時更新する。

## 実装結果（2026-12-18）

- 技術検証メモ: [2026-12-18-28-redact-hidden-formats-verification.md](2026-12-18-28-redact-hidden-formats-verification.md)
- Generic の CMYK / 16bit Gray / Indexed を可逆除去テストで固定した。
- progressive JPEG・4コンポーネント CMYK JPEG（`src/redact/jpeg.rs` でコンポーネント数検証を追加）・JPEG 2000・JBIG2・CCITT G3 は理由付き fail-closed をテストで固定した。
- 新規依存・MSRV 変更なし。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "enum ImageKind\|fn image_kind\|fn image_spec\|ImageMask\|Subtype" src/redact/raster.rs src/redact/mod.rs
grep -n "fn redact_jpeg\|SOF\|progressive\|CMYK" src/redact/jpeg.rs src/redact/ccitt.rs
grep -rn "progressive\|JPEG 2000\|JBIG2\|CCITT G3\|Indexed" tests/redact_hidden*.rs pbi/archive/2026-12-15-02-feat-redact-hidden-half.md
```

### 実装手順

1. 各形式の現状挙動（成功/エラー/誤判定）を確認し、テストで固定する。
2. 技術検証メモに候補クレート・MSRV・ライセンス・実装難易度を記録し、対応/非対応を裁定する。
3. 対応形式は `src/redact/` に 1 形式ずつ可逆パイプラインを追加し、テストを追加する。
4. 非対応形式は検出時に理由付きで fail-closed するテストを追加し、ドキュメントの対応形式を更新する。
5. `RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 形式検出を `/Filter` 名だけで行うと、`DCTDecode` 内の progressive/CMYK を見落とす可能性がある。SOF マーカーや `/ColorSpace` `/DecodeParms` を確認する。
- 対応形式を増やした後も、共有 XObject のページ別複製と旧オブジェクト削除の到達性処理を壊さない。
- 非対応形式のエラーは内部エラーを二重ラップせず、既存のエラー方針に合わせる。

## Definition of Done

- [x] 全BDDシナリオが自動テストまたは調査記録として満たされる
- [x] 対応形式のテスト・非対応形式の fail-closed テストが追加されパスする
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] ドキュメント・CHANGELOG 更新済み
