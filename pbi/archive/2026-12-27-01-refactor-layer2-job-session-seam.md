# PBI: Layer 2 を引数文脈・ページ処理セッション・描画計画へ分離する

> ステータス: **DONE**（2026-12-27 挙動不変リファクタリング・`make ci` 789 passed / fmt・clippy green・新規単体テスト 9 件追加）
>
> 完了メモ: 公開ラッパー `apply_layer2_whiten_with_super_res` / `apply_layer2_preview_pages_with_progress` は技術的考慮事項の外部契約（8 引数シグネチャ）を維持するため `#[allow(clippy::too_many_arguments)]` を残し、内部の `run_layer2_pages`・`apply_layer2_pages`・`apply_dewarp_to_rgb` からは許可を削除した。`pbi/2026-12-05-00-backlog.md` の更新は coordinator 担当のため未実施。

## ユーザーストーリー
清書パイプラインの保守担当として、Layer 2 のページ処理を「引数文脈」「1ページ処理セッション」「純粋な描画計画」に分け、`apply_layer2_pages` が PDF 反映と DTO 組立だけを担う状態にしたい、なぜなら現在は1つの関数が描画・湾曲補正・超解像・エンコード・PDF 書き換え・進捗・GC を抱え、引数追加や新フィルタ追加のたびに 9〜10 引数の配線を複数箇所へ波及させ、単体テストも描画まで含めないと書けないから

## ビジネス価値
- Layer 2 の変更理由（計画 / 描画・変換 / PDF 反映）を分離し、新フィルタや進捗項目追加時の変更波及を1箇所に抑える
- 描画を伴わない純粋な DPI・スケール計画を単体テスト可能にし、出力 PDF・プレビュー PNG・DTO・警告・進捗・キャンセル・エラー文言の既存契約を回帰テストで固定する
- 利用者向けの出力・UX は一切変更しない（挙動不変）

## 優先度
- 順位: 次ラウンド候補（2026-12-27 PBI 化）。RICE 採点は次ラウンド台帳で実施予定
- 依存: なし（`2026-12-26-13` / `2026-12-26-14` 後の状態を前提）

## BDD受け入れシナリオ

```gherkin
Scenario: Layer 2 の出力と契約が挙動不変である
  Given 既存の Layer 2 対象 PDF・清書オプション・super-res バックエンド・進捗コールバック
  When 本番適用（apply_layer2_whiten_with_super_res）とプレビュー適用（apply_layer2_preview_pages_with_progress）を実行する
  Then 出力 PDF バイト・プレビュー結果・CleanReport の DTO・警告文字列・進捗呼び出し列・キャンセル時の CleanCancelled は変更前と一致する

Scenario: 描画計画が描画なしで決まり、従来の計算と一致する
  Given 代表的な表示ページ寸法・ネイティブ DPI・clean DPI・super-res 有無
  When Layer2RenderPlan を計算する
  Then target_dpi・render_scale・max_in_long_side は従来の apply_layer2_pages 内の計算結果と一致し、hayro の描画を呼ばずに検証できる

Scenario: 既存の事前検証エラーと高速パスが維持される
  Given ページ数不一致・single_kept 件数不一致・範囲外 index・キャンセル済みフラグのいずれか
  When 本番またはプレビューの Layer 2 入口を呼ぶ
  Then 変更前と同じ PdfukeiError バリアント・文言が返り、全ページ skip/pass-through の場合は super-res バックエンドを解決せず完了する
```

## 受け入れ基準
- [x] `Layer2Job<'a>`（indices / clean / single_kept / resolved_dewarp / cancel / super_res_backend / on_page）を導入し、`apply_layer2_whiten_with_super_res`・`apply_layer2_preview_pages_with_progress`・`run_layer2_pages`・`apply_layer2_pages` の 9〜10 引数渡しと `too_many_arguments` 許可を解消する
- [x] 純粋な `Layer2RenderPlan`（target_dpi / scale / max_in_long_side 等）を抽出し、従来と同じ丸め・分岐で計算することを単体テストで固定する
- [x] `Layer2PageSession` が hayro の `Pdf`・ページ一覧・`RenderCache`・インタプリタ設定・描画設定を持ち、1ページ分の「描画→RGB化→湾曲補正→post-dewarp Layer 1→超解像→エンコード」を返す。描画・変換の詳細を `apply_layer2_pages` から分離する
- [x] `apply_layer2_pages` はセッション生成、ページ結果の PDF 反映・レイアウト更新・進捗通知・DTO 組立・GC だけを担当する
- [x] 実装を新設の `src/clean/enhance/apply.rs` へ移し、`enhance/mod.rs` は公開ラッパー・計画・prepare・DTO ヘルパー・facade に縮小する（トレイトは導入しない）
- [x] 挙動不変: 既存 `enhance/tests.rs` 33 件、`tests/integration/clean_layer2.rs`、`clean_geometry_parity.rs`、`clean_super_res.rs`、`tests/guards/load_analyze_parity.rs` を含む既存テストが変更なしで全緑（挙動 pin が必要なら事前に追加）
- [x] 進捗カウント（processed raster pages / total）、super-res 遅延解決順、キャンセル検査位置、GC の before/after 差分除去、エラー文言が変更前と同一
- [x] 新規単体テスト: `Layer2RenderPlan` の境界（super-res 有無・DPI 上限/下限・ネイティブ DPI しきい値）、セッション境界、事前検証エラー、skip/pass-through 高速パス
- [x] `RUSTC_WRAPPER="" make ci` が全緑（GUI 変更なしのため `make e2e-app` は必須ではない）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI/GUI E2E（`tests/e2e/` の清書関連）と `tests/integration/clean_layer2.rs` を挙動不変の基準として維持する
- 必要なら Layer 2 オプションを組み合わせた代表 PDF の出力バイト連続性を既存ガードで確認する

### 統合テスト
- `tests/integration/clean_layer2.rs` / `clean_geometry_parity.rs` / `clean_super_res.rs` / `tests/guards/load_analyze_parity.rs` をそのまま回帰させる
- 本番（全ページ）とプレビュー（部分ページ）で skip/pass-through・順序・進捗件数が一致することを既存テスト＋追加テストで固定する

### 単体テスト
- `Layer2RenderPlan`: `effective_target_dpi` / `effective_super_res_input_dpi` / `render_scale_with_max_long_side` の代表値・境界値・super-res 分岐を、抽出前の値と一致するようピン留めする
- `enhance/apply.rs` 内の補助関数（DTO 生成、ページ結果からのレイアウト更新）の境界値
- 既存 `enhance/tests.rs` の 33 件を Red-Green-Refactor の安全網として先に全件 green にする

## 実装アプローチ
- **Outside-In**: まず既存の統合・単体テストをベースライン green にし、抽出対象の現在値をテストで pin してから構造変更する
- **Red-Green-Refactor**: 新規の純粋関数テストを Red で追加→実装→既存テストでパリティ確認。リファクタリングはグリーンを保ったまま小さく刻む
- 手順:
  1. ベースライン確認: `cargo test -p pdfukei --lib enhance` と `--test integration clean_layer2` / `clean_geometry_parity` / `clean_super_res`、`--test guards load_analyze_parity`
  2. `Layer2RenderPlan` を純粋関数として抽出し、旧実装の計算式をテストで比較固定
  3. `Layer2Job` を導入し、公開ラッパー・`run_layer2_pages`・`apply_layer2_pages` の引数を文脈構造体へ置換
  4. `Layer2PageSession` と `process_page` を抽出し、ページループ本体を `src/clean/enhance/apply.rs` へ移動
  5. `enhance/mod.rs` の可視性・再エクスポートを整理し、clippy / fmt / 全テストを実行

## 見積もり
- SP: 4（1スプリント内。純粋抽出・文脈構造体化・モジュール移動・回帰確認を含む）

## 技術的考慮事項
- 依存関係: なし。`apply_layer2_whiten_with_super_res` / `apply_layer2_preview_pages_with_progress` の `pub(crate)` シグネチャは外部契約として不変に保つ（内部で `Layer2Job` を構築）
- テスタビリティ: トレイトは導入せず、純粋な計画計算と小さな関数群でテストする。hayro 描画や super-res 実体は既存の統合テスト・注入済み `SuperResBackend` で検証する
- 非機能要件: 追加の再描画・再シリアライズを発生させない（`doc.save_to` と hayro 再パースは従来どおり1回）。メモリ保持順（`RenderCache`/`Pdf` を drop してから GC）を維持する
- スレッド/キャンセル: 既存の `check_layer2_cancel` 呼び出し位置と `CleanCancelled` 返却順を変えない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
grep -rn "apply_layer2\|run_layer2_pages\|Layer2RasterPlan\|too_many_arguments" src/clean/enhance/ src/splitter.rs src/preview.rs
grep -rn "apply_layer2\|Layer2RasterPlan" tests/ --include='*.rs'
```
確認結果:
- 既存: `src/clean/enhance/mod.rs` に `apply_layer2_whiten_with_super_res`（122行付近）・`apply_layer2_preview_pages_with_progress`（152行付近）・`Layer2RasterPlan`・`prepare_layer2_pages`・`run_layer2_pages`・`apply_layer2_pages`（634行付近）が存在。呼び出し元は `src/splitter.rs`（695行付近）と `src/preview.rs`（758行付近）
- 未実装: `Layer2Job` / `Layer2PageSession` / `Layer2RenderPlan` / `enhance/apply.rs` は存在しない
- 既存テスト: `src/clean/enhance/tests.rs` 33件、`tests/integration/clean_layer2.rs`、`clean_geometry_parity.rs`、`clean_super_res.rs`、`tests/guards/load_analyze_parity.rs`
- `enhance/` 配下: `mod.rs` 978行、`filters.rs` 820行、`raster.rs` 343行、`post_dewarp.rs` 303行、`tests.rs` 1142行

### 実装手順
1. 既存テストを全件 green にし、抽出前の `Layer2RenderPlan` 相当の計算値をテストで pin する
2. `Layer2RenderPlan` を `apply.rs` または `mod.rs` の純粋関数として追加し、旧コードと一致させる
3. `Layer2Job` を導入して引数配線を置換する（`super_res_backend` と `model_progress` の解決順は変えない）
4. `Layer2PageSession` を抽出し、`apply_layer2_pages` を「セッション実行＋PDF反映＋DTO/GC」へ縮小する
5. モジュール配置を `enhance/apply.rs` に移し、`cargo clippy --workspace --all-targets -- -D warnings` と `RUSTC_WRAPPER="" make ci` で確認する

### 落とし穴
- `prepare_layer2_pages` が `Layer2Preparation::Complete` を返す場合、super-res バックエンドを解決してはならない（遅延解決順の既存契約）
- `process_page` の結果を PDF へ反映するタイミングで `output_layout[idx]` の `crop_box` / `rotation` と `disp_w` / `disp_h` の更新順を崩さない。`replace_page_with_image` の引数に使う `disp_w` / `disp_h` は湾曲補正・超解像後の値
- `RenderCache` と `Pdf` を drop してから `reachable_after` を計算する現行順（ピークメモリと GC 対象集合）を維持する
- `on_page` は実際にラスタライズしたページだけを数える（skip/pass-through では呼ばない）
- 既存のエラー文言（`Layer 2 page count mismatch` 等）はテスト・ユーザー表示に露出し得るため変更しない
- `enhance/tests.rs` は `#[cfg(test)] mod tests;` から参照されるため、`apply.rs` への移動で可視性（`pub(super)`）と use パスを壊さない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo clippy --workspace --all-targets -- -D warnings` と `cargo fmt --all -- --check` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] コードレビュー・動作パリティの確認（出力 PDF/PNG バイトの既存ピン一致）
- [ ] 完了後 `pbi/archive/` へアーカイブし `pbi/2026-12-05-00-backlog.md` を更新
