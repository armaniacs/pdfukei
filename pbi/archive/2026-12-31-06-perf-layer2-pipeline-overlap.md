# PBI: Layer 2 清書をレンダリング・フィルタ・エンコードの 3 段パイプライン化し、参照テーブル参照をインライン化する

> **ステータス**: `DONE`（ローカル検証済み・PR 未作成）
> **作成日**: 2026-12-31
> **依存**: PBI 04（Layer 2 画素カーネル並列化）

## ユーザーストーリー
`--whiten` / `--darken-ink` / `--enhance-text` / `--despeckle` を使う利用者として、16 ページ級の清書をさらに短時間で終えたい、なぜなら PBI 04 で画素フィルタを並列化した後も、ページごとの hayro レンダリングと JPEG/CCITT エンコードがメインスレッドで直列実行され、8 コアのうち 1〜2 コアしか使わない時間帯が残っているから

## ビジネス価値
- PBI 04 完了時点の候補との同一環境実測（Apple M1 8 コア / 16 GiB / release、交互中央値）:
  - `--whiten` 16p: `3.47s → 2.285s`（**1.52x**）
  - `--darken-ink` 16p: `3.21s → 1.976s`（**1.62x**）
  - `--enhance-text` 16p: `4.79s → 3.613s`（**1.33x**）
  - `--despeckle` 16p: `2.67s → 1.790s`（**1.49x**）
  - `--enhance-text` faded 16p: `4.81s → 3.684s`（**1.31x**）
- v0.10.7 からの累積では `--whiten` 3.64x、`--darken-ink` 3.04x、`--enhance-text` 3.27x、`--despeckle` 2.31x（全ケースで出力 PDF SHA-256 完全一致）。
- 内訳: 直列 JPEG/CCITT エンコードの専用ワーカーへのオフロードで約 1.2〜1.4x、hayro レンダリングの先行ワーカー化で約 1.1〜1.2x、参照テーブルの `#[inline(always)]` + タプル化で約 1.05〜1.06x。

## BDD受け入れシナリオ

```gherkin
Scenario: 3 段パイプラインでも出力とページ順序が完全一致する
  Given 固定の合成スキャン PDF（通常・薄墨・Mono モード）がある
  When v0.10.7 と本変更で Layer 2 清書を実行する
  Then 出力 PDF の SHA-256 が完全一致する
  And DTO・進捗通知・ページ置換は 1 始まりのページ順を維持する

Scenario: エンコーダ／レンダラワーカーの失敗・キャンセルが呼び出し元へ伝播する
  Given レンダラワーカーとエンコーダワーカーが動いている
  When パイプライン中にキャンセルまたはエラーが発生する
  Then 両ワーカーはチャネル終端で終了し、呼び出し元は既存のエラー型を返す

Scenario: 参照テーブルのインライン化後も旧実装とビット一致する
  Given 任意の幅・高さ・グリッドサイズの画素バッファがある
  When 背景・保護マップの補間を実行する
  Then 旧 sample_bilinear とビット単位で一致する parity テストがパスする
  And make ci の全 1,031 テストがスキップなしでパスする
```

## 受け入れ基準
- [x] `prepare_rendered_page`（レンダリング後の変形・Layer 1・super-res・並列フィルタ）と `encode_prepared_layer2_page`（JPEG/CCITT エンコード）を分離した
- [x] `apply_layer2_pages_serial` に専用レンダラワーカー（`sync_channel(0)` で 1 ページ先読み）と専用エンコーダワーカー（`sync_channel(1)`）を導入し、ページ N のエンコード・ページ N+1 のレンダリングをページ N のフィルタと重ねた
- [x] `ParallelSlot` 順で DTO・進捗・`replace_page_with_image` の順序を維持し、キャンセル/エラー時にワーカーを確実に終了・join する
- [x] `BackgroundSampleAxes` / `ProtectionSamplingTable` をタプル配列化し `sample_background_bilinear` / `sample_bilinear_with` / `luma_rgb` / `clamp_u8` を `#[inline(always)]` 化した（旧実装との bit parity テスト通過）
- [x] `--whiten` / `--darken-ink` / `--enhance-text` / `--despeckle` の 16p がさらに 1.31〜1.62x 短縮された
- [x] 全比較ケース（Auto Gray / Color 相当を含む既存 golden・Mono モード・薄墨・super-res 併用）で出力 PDF SHA-256 が一致する
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- v0.10.7 と最終バイナリの出力 PDF SHA-256 比較（通常 1p/16p/薄墨 16p の全 Layer 2 フラグ、Mono モード、`--clean` 併用、`--super-res` 併用）
- `cargo test` の CLI E2E（Layer 2 進捗・JSON レポート・golden 構造）が全件パス

### 統合テスト
- `tests/integration/clean_layer2.rs` / `clean_figure_protection.rs` / `clean_text_enhance.rs` / `clean_mono_despeckle.rs` / `clean_super_res.rs` が退行なくパス

### 単体テスト
- `src/clean/enhance/apply.rs` の既存シリアル/並列・プレビュー・エラー系テスト（`clean::enhance` 70 件）
- `background_sampling_axes_match_legacy_bilinear_bit_for_bit` / `sampling_table_matches_legacy_bilinear_bit_for_bit` / `sauvola_dark_mask_matches_serial_reference_across_row_bands`

## 実装アプローチ
- **Outside-In**: `sample` のメインスレッドコールツリーで Layer 2 の直列時間が「JPEG encode 約 23%・hayro render 約 12%」を占めることを特定し、エンコード分離 → ワーカー化 → レンダリング先読みの順に段階実装
- **Red-Green-Refactor**: 各段階で出力 PDF SHA-256 完全一致を確認。エンコード入力（luma/CCITT パターン）を並列フィルタ側で完成させ、エンコーダワーカーには純粋な直列圧縮だけを持たせた
- **リファクタリング**: `Layer2ProcessedPage` のメタデータ構造を維持し、並列 super-res 経路は従来の同期 `process_rendered_page` を使い続けることで変更範囲を非 SR 経路に限定

## 見積もり
2 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: 新規依存なし（`std::thread` / `mpsc` / `rayon` は既存）
- メモリ: 3 段パイプラインで「フィルタ中ページ」「レンダリング先読みページ」「エンコード中バッファ（Gray/Auto-Gray は 1 チャンネル luma、Color は RGB、Mono は 1-bit パック済み）」が同時に生存。16p `--enhance-text` の RSS は 794 → 833 MiB（+39 MiB）、faded `--enhance-text` は 818 → 821 MiB、`--whiten` / `--despeckle` は同等〜微減。出力 PDF のオブジェクト順序を保つため、ページコミットは従来どおり `ParallelSlot` 順で行う
- キャンセル: メインは各ページ境界で `check_cancel` を確認。エラー/キャンセル時は `encode_tx`/`render_rx` を drop してワーカーのブロッキング送信を解除し、`join` 後に既存エラーを返す
- スレッド命名: `pdfukei-layer2-renderer` / `pdfukei-layer2-encoder`

## 実装者向け注記

### 現状コードの確認
（フェーズ1 確認済み・2026-12-31）
```bash
sample <pid> 2 -file inline-enh.sample  # --enhance-text 16p
```
確認結果（PBI 04 適用後）: メインスレッド 1,146 サンプルのうち JPEG encode 230（20%）、render 123（11%）、box_mean 211（18%）、protect estimate 161（14%）。`sample_bilinear` は `#[inline]` のままでは関数呼び出しが残っていた。

### 実装手順
1. `encode_layer2_page` を `prepare_layer2_page_encoding`（フィルタ + `classify_color` + エンコード入力生成）と `encode_prepared_layer2_page`（`encode_jpeg_*` / `encode_ccitt_g4`）へ分離
2. `apply_layer2_pages_serial` でスロット計画を先に構築し、レンダラワーカー（`sync_channel(0)`）とエンコーダワーカー（`sync_channel(1)`）を起動。メインはレンダリング結果を受けて並列フィルタを実行し、空いたらエンコード結果を回収してスロット順にコミット
3. `BackgroundSampleAxes` / `ProtectionSamplingTable` をタプル配列に変更し、ホットな補間・輝度・クランプ関数を `#[inline(always)]` 化
4. `RUSTC_WRAPPER="" make ci` と出力 SHA-256 比較を実行

### 落とし穴
- 出力 PDF の SHA-256 は lopdf のオブジェクト追加順に依存するため、`replace_page_with_image` は必ずスロット順に呼ぶこと
- `sync_channel(0)` のレンダラは受け取り側がいないと送信がブロックする。エラー/キャンセル時に `render_rx` を drop してから `join` しないとデッドロックする
- エンコーダワーカーのパニックは `join` で `resume_unwind` して既存の panic_guard 経路へ流すこと
- 並列 super-res 経路（`apply_layer2_pages_parallel`）にはこのワーカーを混ぜない（既存の 2 ワーカー + 行並列の調整を維持）

## Definition of Done
- [x] 全BDDシナリオが自動テスト・実測で検証済み
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）
- [x] 出力 PDF SHA-256 が全比較ケースで一致する
- [x] CHANGELOG.md・台帳 更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（PR 未作成）
