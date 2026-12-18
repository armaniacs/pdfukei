# PBI: 清書パイプラインのコンテンツ展開上限と巨大ページ寸法の防御を追加する

優先度: 順位4 / RICE 8.55（Reach 6 × Impact 3 × Conf 0.95 / Effort 2）
依存: 09 完了後（`src/clean/enhance.rs` / `src/clean/compose.rs` を共有）

## ユーザーストーリー

スキャン清書・プレビュー機能の利用者・管理者として、壊れた・悪意ある PDF を処理してもメモリ枯渇や OOM でアプリが落ちず、安全にエラーまたは制限された出力になってほしい。なぜなら現在は Layer 1 が `/Contents` ストリームを上限なしで展開し、Layer 1/2 のラスタライズも下限クランプのせいで極端に大きな `/MediaBox` のページでは長辺 4200/2048px 上限を突破して大量メモリを確保するから。

## ビジネス価値

- 圧縮爆弾（大量に展開される `/Contents`）によるメモリ枯渇 DoS を防ぎ、エラーとして安全に返せる。
- 異常に大きいページ寸法でも描画ピクセル数を長辺上限内に抑え、OOM を防止する。
- 測定方法: 小さい展開上限を設定した単体テストで上限超過がエラーになること、`/MediaBox [0 0 100000 100000]` 相当の合成 PDF でも描画長辺が 4200px（Layer 2）・2048px（Layer 1 解析）以下になるか明示エラーになること。

## BDD受け入れシナリオ

```gherkin
Scenario: 展開後サイズが上限を超えるページコンテンツストリームを拒否する
  Given 展開後サイズが設定上限を超える FlateDecode の /Contents を持つ PDF がある
  When  --clean で Layer 1 清書を実行する
  Then  巨大バッファを確保して続行せず、明確なエラーを返す
  And    出力 PDF は書き出されない

Scenario: 極端に大きい MediaBox のページでも描画ピクセル数が上限を超えない
  Given /MediaBox [0 0 100000 100000] を持つ合成 PDF がある
  When  --whiten --clean-dpi 300 または --clean を実行する
  Then  Layer 2 の描画画像は長辺 4200px 以下に制限されるか、安全な寸法エラーになる
  And    Layer 1 解析画像は長辺 2048px 以下に制限される
  And    プロセスは OOM・panic せず終了する

Scenario: 非有限・非正のページ寸法を安全に拒否する
  Given MediaBox が 0 幅または非有限値の壊れたページがある
  When  清書またはプレビューを実行する
  Then  ゼロ除算・NaN 伝播・panic を起こさず PdfStructure エラーになる
```

## 受け入れ基準

- [ ] `src/clean/compose.rs` の `collect_page_content_bytes` / `decode_stream` が `decompressed_content_with_limit` 等で展開サイズ上限（`src/redact/` と同様の定数、例: 512 MiB）を適用し、超過時は理由付きエラーを返す（無制限の `decompressed_content()` を残さない）
- [ ] Layer 2（`src/clean/enhance.rs`）の描画スケール計算が、極端に大きいページでも描画長辺を `MAX_RENDER_LONG_SIDE_PX`（4200px）以下に確実に抑える（`scale >= 0.25` や `target_dpi >= 18` の下限で上限を突破しない）
- [ ] Layer 1 解析（`src/clean/compose.rs` の 150 DPI 解析）も極端に大きいページで解析長辺を `MAX_ANALYSIS_DIM_PX`（2048px）以下に抑える
- [ ] ページの幅・高さが非有限・0 以下の場合に明示的な `PdfukeiError::PdfStructure` 等で拒否し、panic しない
- [ ] 上限超過・巨大 MediaBox・不正寸法の自動テスト（単体 + 統合/E2E）が追加されている
- [ ] `CHANGELOG.md` にセキュリティ/堅牢性修正を記載し、`RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI で極端な MediaBox の合成 PDF に `--whiten --clean-dpi 300` / `--clean` を実行し、短時間で正常終了または管理されたエラーになり、panic/OOM しないことを確認する（メモリ上限は出力画像寸法で検証）。

### 統合テスト
- 展開上限テスト用に小さい上限値を注入できるデコードヘルパーを用意し、上限超過 PDF で `--clean` 相当の処理がエラーを返し出力を残さないことを確認する。
- 100000pt 級の合成ページで Layer2 出力画像の Width/Height が 4200 以下、Layer1 解析が 2048 以下（または安全なエラー）であることを確認する。

### 単体テスト
- `decode_stream_with_limit`（抽出ヘルパー）が上限内の Flate ストリームをデコードし、上限超過でエラーになることを小さい上限値で検証する。
- スケール計算ヘルパーが任意の有限正のページ寸法で `max_side_px <= MAX_RENDER_LONG_SIDE_PX` / `<= MAX_ANALYSIS_DIM_PX` を満たすことをプロパティ的に検証する。
- 0/負/NaN/Infinity のページ寸法がエラーになることを検証する。

## 実装アプローチ

- **Outside-In**: 極端 MediaBox の `--whiten` / `--clean` テストと上限超過コンテンツのエラーテストを追加し、現状の OOM リスクまたは上限突破を RED として確認する。
- **Red-Green-Refactor**: PDF コンテンツデコードの上限ガードと、ページ寸法検証＋長辺上限を最優先するスケール計算を実装する。上限値・エラーメッセージを一貫させる。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: 09 完了後（同じ `enhance.rs` と `compose.rs` を編集するため直列）。
- API: `lopdf::Stream::decompressed_content_with_limit` は既存 `src/redact/mod.rs` で使用実績がある（`MAX_DECOMPRESSED_BYTES` を参照）。
- 非機能要件: 正常な巨大ページ（例: 600dpi 相当）の既存テスト・4200px 上限テストを壊さない。ページ寸法異常は既存の正常系 PDF に影響しないよう、非有限・非正のみ拒否する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "decompressed_content()\|MAX_ANALYSIS_DIM_PX\|MAX_RENDER_LONG_SIDE_PX\|clamp(0.25" src/clean/compose.rs src/clean/enhance.rs
grep -n "decompressed_content_with_limit\|MAX_DECOMPRESSED_BYTES" src/redact/mod.rs
```

確認済みの事実:
- `src/clean/compose.rs:550-583`: `decode_stream` は `stream.decompressed_content()` を上限なしで呼ぶ。
- `src/clean/compose.rs:459-466`: 解析スケールは `(MAX_ANALYSIS_DIM_PX / max_side).max(0.25)` としており、`max_side` が 8192pt を超えると `.max(0.25)` で 2048px を超える。
- `src/clean/enhance.rs:139, 274-276`: `scale = (target_dpi / 72.0).clamp(0.25, 4.0)` と `target.max(18.0)` のため、`max_side_pt` が約 16,800pt を超えると 4200px を超える。
- `src/redact/mod.rs` には `MAX_DECOMPRESSED_BYTES` と `decompressed_content_with_limit` の使用例がある。

### 実装手順

1. 極端 MediaBox の合成 PDF テストと、幅/高さ 0 の MediaBox テストを追加し、現状の上限突破・panic を確認する。
2. `compose.rs` のデコード処理に上限付き API を導入し、小さい上限を注入できる単体テストを追加する。
3. ページ寸法の検証（有限・正）と、長辺上限を最優先するスケール計算（`scale = (MAX / max_side).min(base_scale)` 等、下限で上限を破らない式）を Layer1 解析と Layer2 描画の両方へ実装する。
4. 100000pt 級の合成 PDF で Layer2 出力画像の長辺 <=4200px、Layer1 解析 <=2048px を確認し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 長辺上限を守るために `scale` の下限を単純に外すと、非常に小さいページ（数 pt）で 0px 画像になりうる。最小 1px 以上を確保しつつ上限を守る式にする。
- `render_pdf_bytes_to_preview` や Layer1 analysis など複数箇所に同じクランプがあるため、片方だけ直して上限突破が残らないよう横断的に確認する。
- `decompressed_content_with_limit` のエラー型を `PdfukeiError::PdfStructure` / `CleanEncode` のどちらに包むか既存のエラー表示テストと整合させる。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`、必要ならセキュリティ注意点）
