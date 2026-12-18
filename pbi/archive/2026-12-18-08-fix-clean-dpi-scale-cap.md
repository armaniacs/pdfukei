# PBI: Layer 2 清書の解像度上限 288 DPI 張り付きを解消し --clean-dpi 72..600 を実効化する

優先度: 順位1 / RICE 27.0（Reach 9 × Impact 3 × Conf 1.0 / Effort 1）
依存: なし

## ユーザーストーリー

スキャン過去問を高解像度で白地化したい利用者として、`--clean-dpi` で指定した DPI（既定 300、最大 600）どおりにラスタライズしてほしい。なぜなら現在は実装の上限 clamp により 288 DPI で頭打ちになり、細かいルビ・図表・小文字が潰れるうえ、CLI の `[72..600]` 契約と出力画像の解像度が一致しないから。

## ビジネス価値

- `--whiten --clean-dpi 300`（既定）および `400`〜`600` の指定が実際の画像寸法に反映され、印刷・拡大閲覧時の精細度が向上する。
- CLI ドキュメントの `--clean-dpi` 範囲（`72..=600`）と実出力が一致し、仕様の信頼性を回復する。
- 測定方法: 合成 PDF を `--whiten --clean-dpi 300` / `600` で処理し、出力ページの Image XObject の `/Width`・`/Height` が指定 DPI から期待される画素数と一致（±数 px）すること。

## BDD受け入れシナリオ

```gherkin
Scenario: 既定の 300 DPI が実際の出力画像寸法に反映される
  Given 500x600pt のスキャンページを含む合成 PDF がある
  When  --whiten --clean-dpi 300 を指定して実行する
  Then  出力ページの画像幅は 500/72*300 相当（約 2083px）になり、288 DPI 相当（2000px）に切り詰められない
  And    高さも 600/72*300 相当（約 2500px）になる

Scenario: 600 DPI 指定が上限 288 DPI を超えて描画される
  Given 小さな 100x100pt のスキャンページを含む合成 PDF がある
  When  --whiten --clean-dpi 600 を指定して実行する
  Then  出力画像は 600/72 倍（約 833x833px）で生成され、288 DPI 相当（400px）にならない
  And    --clean-dpi 601 や 20 などの範囲外指定は既存どおり出力ファイルを作らずエラーになる
```

## 受け入れ基準

- [x] `src/clean/enhance.rs` の描画スケール計算の上限が `4.0`（288 DPI）ではなく `600.0 / 72.0` 相当（または `clean.dpi` の許容上限から算出）になっている
- [x] `--clean-dpi 300` の既定値で 288 DPI へ切り詰められず、`--clean-dpi 600` まで実効解像度が反映される（長辺 4200px の既存メモリ上限は維持）
- [x] 300 DPI / 600 DPI の実出力における画像 `/Width`・`/Height` を検証する自動テストが追加されている
- [x] 既存の `effective_target_dpi` テスト・`clean_layer2` / `clean_mono_despeckle` テストがすべてパスする
- [x] ドキュメント（`README.md` / `docs/**/cli.html`）の 72..600 表記と実装が一致していることを確認し、`CHANGELOG.md` に修正を記載する
- [x] `RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/clean_layer2.rs`（または新規 CLI E2E）で `--whiten --clean-dpi 300` と `600` を実行し、出力 PDF の画像寸法を検証する。CLI 異常系（`--clean-dpi 20` / `601`）は既存テストを再確認する。

### 統合テスト
- 合成 PDF を `split_pdf_bytes` で処理し、出力ページの Image XObject の `/Width`・`/Height` が DPI 期待値と一致することを確認する。

### 単体テスト
- スケール計算を小さな純粋関数へ切り出し、72/300/600 DPI の期待スケールと長辺 4200px 上限の関係を検証する（既存 `effective_target_dpi` テストの期待値も実際の描画に即して見直す）。

## 実装アプローチ

- **Outside-In**: まず 300 DPI / 600 DPI の実画像寸法テストを書き、現状の 288 DPI 張り付きで失敗することを確認する。
- **Red-Green-Refactor**: `scale` clamp の上限を 600 DPI 対応へ変更し、テストを通す。スケール計算の単位・クランプをヘルパーに整理する。
- 既存の長辺 4200px 制限と `effective_target_dpi` のネイティブ DPI 抑制が壊れていないことをテストで固定する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- 非機能要件: 600 DPI のテストは小さいページ（100x100pt 程度）で行い、CI のメモリと時間を増やさない。長辺 4200px 上限は維持する。
- テスタビリティ: `tests/clean_layer2.rs` の既存ヘルパー（`page_first_image` / 画像ストリーム参照）を再利用できる。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "clamp(0.25, 4.0)\|effective_target_dpi\|MAX_RENDER_LONG_SIDE_PX" src/clean/enhance.rs
```

確認済みの事実:
- `src/clean/enhance.rs:139`: `let scale = (target_dpi / 72.0).clamp(0.25, 4.0) as f32;` の上限 `4.0` が 288 DPI を意味している。
- `effective_target_dpi` は 600 DPI を返し得るが、その後の描画 scale が 4.0 に切り詰められる。既存単体テストは `effective_target_dpi` のみを検査しており、実画像寸法を見ていない。
- `tests/clean_layer2.rs` には 200 DPI の幅検証（約 1389px）はあるが、300/600 DPI の検証はない。

### 実装手順

1. `tests/clean_layer2.rs` に 300 DPI（500x600pt など）と 600 DPI（100x100pt など）の出力画像寸法テストを追加し、現状で失敗することを確認する。
2. `src/clean/enhance.rs` の描画スケール clamp 上限を 600 DPI 相当へ修正する（`clean.dpi` の検証範囲 `72.0..=600.0` と整合させる）。長辺 4200px 制限は `target_dpi` / scale のどちらかで維持する。
3. 必要ならスケール計算を小さなヘルパーに抽出し、上限・下限・長辺上限の単体テストを追加する。
4. `CHANGELOG.md` の Fixed に「`--clean-dpi` の 288 DPI 張り付き修正」を追記し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 上限だけを外すと長辺 4200px のメモリ防御が弱くならないよう、`effective_target_dpi` の長辺上限計算と併用されていることを確認する。
- OCR 側の `render_split_pdf_bytes` にも `0.5..4.0` のクランプがあるが、この PBI の対象は Layer 2 清書（`src/clean/enhance.rs`）の描画。OCR の DPI 仕様を誤って変えないこと。
- 300/600 DPI のテストはページを小さくしないと CI のメモリ・実行時間が増える。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md`、README/docs の整合確認）
