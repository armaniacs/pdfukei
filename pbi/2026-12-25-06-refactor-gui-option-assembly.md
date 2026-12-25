# PBI: GUI バックエンドの要求オプション変換を単一の解決経路へ集約する

> ステータス: **READY**（大局的コード改善ラウンド 2026-12-25・実行順 4 / RICE 2.40）

## 優先度
- 順位: 4 / 5（テーマ4: GUI バックエンドのオプション変換反復）
- RICE スコア: 2.40（Reach=8 / Impact=1 / Confidence=0.90 / Effort=3.0）
- 根拠: `page_overrides` 解析 → `GuiSplitOptions::to_core` → `GuiCleanFileOverrides::apply_to` → OCR の `no_split` 反映が inspect / preview / dewarp / speculative / suggest / batch に重複している。バッチには同じ失敗処理ブロックが3回連続する。
- 依存: なし（PBI-14 と GUI バックエンドで競合の可能性あり）

## ユーザーストーリー
保守担当者として、GUI の各 Tauri コマンドが同じ変換関数を通ってコア `SplitOptions` を組み立てるようにしたい。なぜなら、新しいファイル単位オプションを追加したときに変換漏れが起こり、プレビュー・投機キャッシュ・バッチ間で判定がずれるのを防ぎたいから。

## ビジネス価値
- inspect / preview / dewarp 推定 / 投機実行 / suggest / batch のコアオプション変換が1箇所になり、変換漏れ・検証順序のずれを防ぐ。
- 投機キャッシュキー（オプション digest）と実バッチのオプションが同一経路で作られることを保証しやすい。
- バッチの同一失敗処理3連続ブロックを1つにまとめ、エラー表示・結果記録の修正を1箇所にする。

## BDD受け入れシナリオ

```gherkin
Scenario: すべての GUI コマンドが同じオプション変換結果を得る
  Given 同じ GuiSplitOptions・page_overrides・clean_overrides・OCR 設定がある
  When  inspect / preview / dewarp 推定 / 投機実行 / suggest / batch の各経路でコアオプションを組み立てる
  Then  どの経路でも同じ SplitOptions と no_split が得られる
  And   既存の検証エラー文言と検証順序は変わらない

Scenario: バッチのオプションエラーが1つの経路で記録される
  Given バッチ対象ファイルに不正な page_overrides・clean_overrides がある
  When  バッチを実行する
  Then  失敗件数・進捗エラーイベント・FileProcessResult の内容は従来どおり
  And   後続ファイルの処理は継続する
```

## 受け入れ基準
- [ ] `GuiSplitOptions` + `page_overrides` + `clean_overrides` + OCR の `no_split` をコア `SplitOptions` へ解決する共通関数を `gui/src-tauri/src/main.rs` に追加し、`pub(crate)` で他モジュールから使えるようにする。
- [ ] `inspect_pdf_file` / `build_speculative_inputs` / `estimate_dewarp_mesh_impl` / `preview::render_cleaned_pages_preview_impl` / `ai::suggest_metadata_impl` / `batch::process_batch_impl` / `batch::process_single_file` の重複変換を共通関数へ置き換える。
- [ ] `batch::process_batch_impl` の重複した失敗処理（per-file override 解析・options 変換・clean override 適用）を1つのエラー経路にまとめ、`failed` カウント・進捗イベント・`FileProcessResult::failed` の挙動は従来どおりにする。
- [ ] 既存のエラー文言・検証順序（page_overrides → split options → clean overrides など）を維持し、GUI の既存 Rust/JS テストで固定する。
- [ ] 新規に共通解決関数の単体テスト（clean override 合成、no_split 反映、エラー伝播）を追加する。
- [ ] `RUSTC_WRAPPER="" make ci` が green である。

## テスト戦略（t_wadaスタイル）
- **Red**: 各経路の現行変換結果とエラーを固定するテストを追加する。
- **Green**: 共通解決関数を実装し、全呼び出し箇所を移行する。
- **Refactor**: バッチの失敗処理をまとめ、重複を除去する。

## 見積もり
3 ストーリーポイント

## 実装者向け注記
- 現在の変換重複: `gui/src-tauri/src/main.rs:717-721`, `752-765`, `975-979`、`gui/src-tauri/src/preview.rs:70-75`、`gui/src-tauri/src/ai.rs:113-117`、`gui/src-tauri/src/batch.rs:336-383`, `487-493`。
- `batch::process_batch_impl` の冒頭検証（`options.to_core(BTreeMap::new())` / `ocr.to_core()` / `parse_gui_ai_provider`）は既存の検証順序なので維持する。
- `ai::suggest_metadata_impl` は `suggest.ocr` の `to_core()` をファイル読込・進捗の後に呼ぶ順序を変えない。共通関数には `no_split` だけを渡し、OCR の `to_core()` は既存位置で行う。
- `GuiCleanOptions` の serde DTO ミラー自体は境界 DTO として残すが、コマンド側の変換は共通関数に寄せる。

## Definition of Done
- [ ] 全 BDD シナリオが自動テスト（単体/統合）でパスする
- [ ] GUI 各コマンドのオプション変換が共通関数に集約され、バッチの失敗処理重複が解消されている
- [ ] `RUSTC_WRAPPER="" make ci` が全緑である
- [ ] コードレビューが完了している
