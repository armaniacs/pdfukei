# PBI: モノクロ CCITT G4 出力・保守的デスペックル・ページ別モード上書き

## ユーザーストーリー
文字中心の試験問題ページを極めて軽量・くっきりした白黒 PDF として保存しつつ、地図や写真を含むページだけを個別にグレーや無加工に切り替えたい利用者として、`--clean-mode mono`（適応二値化＋CCITT G4）、`--despeckle`（句読点保護付きゴミ除去）、および `--clean-mode-pages` を利用したい、なぜなら文字ページを劇的に軽量化・鮮明化しながら地図ページ潰れや句読点消失を防げるためだから

## 優先度
- 順位: 05 / 07
- RICEスコア: 5.1（Reach=6 / Impact=2 / Confidence=0.85 / Effort=2）
- 根拠: PBI-04 で確立した Layer 2 基盤に `mono`（CCITT G4）・デスペックル・ページ別モード上書きを足して CLI 清書機能を完全化し、次段の GUI 統合（PBI-06）に先立って CLI パリティを確定する

## ビジネス価値
- 文字主体の過去問・解説ページを可逆 1bit CCITT Group 4 で超軽量・高鮮明に出力でき、写真ページだけ `auto` や `gray` に逃がす実運用が可能になる
- 測定方法: `--clean-mode mono` で `/CCITTFaxDecode` (`/K -1`) 1bit 画像が出力されること、`--despeckle` で句読点・濁点・ルビを保ったまま孤立黒点のみ除去されること、`--clean-mode-pages` でページ単位のモード切替と `off` スキップが機能すること

## BDD受け入れシナリオ

```gherkin
Scenario: 文字ページを適応二値化 CCITT G4 出力し、写真ページのみカラー/グレーに上書きできる
  Given 1 ページ目が文字問題、2 ページ目が地図写真を含む 2 ページ PDF がある
  When  --whiten --clean-mode mono --clean-mode-pages 2:auto を指定して実行する
  Then  1 ページ目は CCITT Group 4 1bit 画像として出力され、2 ページ目は元色保持のソフト白地化 JPEG として出力される

Scenario: デスペックルで句読点や濁点を残しつつ孤立ゴミだけ除去できる
  Given 小さな黒点ホコリと「、。」「が」の濁点・ルビを含むスキャン画像がある
  When  --whiten --despeckle を指定して清書する
  Then  字画から離れた孤立小黒点は白で消去され、句読点・濁点・半濁点・ルビは欠損せず維持される

Scenario: ページ別モード off と --redact-hidden 併用時に非表示側データが残らない
  Given 見開きの左のみを保持し、1 ページ目の白地化を off にした --redact-hidden 指定がある
  When  --left-pages 1 --redact-hidden --whiten --clean-mode-pages 1:off を実行する
  Then  1 ページ目は白地化されないが Step 2 の無劣化 redaction が適用され、非表示側のピクセルは取り出せない
```

## 受け入れ基準
- [x] `src/clean/enhance.rs` に積分画像＋二乗積分画像による `O(W×H)` Sauvola 局所適応二値化を実装し、`src/clean/encode.rs` で既存 `fax` クレートを用いた `/CCITTFaxDecode`（`/K -1`, `/BlackIs1 false`, 1bit）ストリームを生成できる
- [x] `--despeckle` が 300 DPI 換算 `bbox <= 3×3px` かつ近傍リング内に他暗画素がない完全孤立黒点のみを除去し、句読点・濁点・ルビ・小数点を保護する
- [x] `--clean-mode-pages <P:auto|gray|mono|off,...>` が実装され、0 ページ・不正モード・重複衝突は明確なエラーを返す（`off` ページは Layer 2 をスキップし、`--redact-hidden` 併用時は Step 2 redaction 対象として安全に保護する）
- [x] `tests/architecture_guard.rs` に `CleanMode`・`PageCleanModeOverride`・`MarginMode` 全バリアントの CLI 到達性ガードを追加する
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--whiten --clean-mode mono --despeckle` と `--clean-mode-pages 1:mono,2:off`（および異常系 `0:mono`, `1:invalid`, `1:mono,1:gray`）の CLI E2E テスト。

### 統合テスト
- 文字＋網掛け＋地図混在の 2 ページ合成 PDF に対し、1 ページ目が `/CCITTFaxDecode` (`/K -1`, `/BitsPerComponent 1`)、2 ページ目が `/DCTDecode` になること、および `--redact-hidden --whiten --clean-mode-pages 1:off` で非表示ピクセルが残留しないことを検証する。

### 単体テスト
- Sauvola 二値化の均一背景（誤黒化しないこと）および照明ムラ＋文字（文字が欠けないこと）のテスト。
- 保守的デスペックルで「孤立 2×2 点は消える」「隣接線分から 4px 以内の濁点・句読点相当 2×2 点は消えない」境界テスト。
- CCITT G4 エンコード結果を `fax::decoder` でデコードしたときのピクセル往復完全一致テスト。

## 実装アプローチ
- **Outside-In**: まず CLI `--clean-mode mono --despeckle --clean-mode-pages` の失敗 E2E テストと `tests/architecture_guard.rs` ガードを追加し、次に `enhance.rs`・`encode.rs`・`cli.rs` を TDD で実装する
- **Red-Green-Refactor**: `src/redact/ccitt.rs` と `src/clean/encode.rs` の CCITT G4 ストリーム辞書組み立てで共通化できる箇所があれば整理する

## 見積もり
5 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-04（`enhance.rs` / `encode.rs` 基盤）完了後に着手。詳細設計 Section 2.4, 4.4（項目 5〜6）, 5.1, 5.2 を参照
- テスタビリティ: `fax` クレートのデコーダでエンコード直後のバイト列を復号しビット完全一致を単体テストできる
- 非機能要件: `fax` への追加クレート不要（既存依存のみ）

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "fax::\|BlackIs1" src/redact/ Cargo.toml
```
確認済み事実: `src/redact/ccitt.rs` で `fax` 0.3 を使った CCITT Group 4 デコード/エンコードおよび `/DecodeParms`（`/K`, `/Columns`, `/Rows`, `/BlackIs1`）の構築がすでに稼働している。ビット極性（`/BlackIs1 false` のとき `0` が黒か `1` が黒か）を `src/redact/ccitt.rs` と `fax` エンコーダ仕様に厳密一致させること。

### 実装手順
1. `tests/e2e_cli.rs` と `tests/architecture_guard.rs` に `--clean-mode mono` / `--despeckle` / `--clean-mode-pages` の失敗テストを追加する
2. `src/clean/enhance.rs` に積分画像 Sauvola 二値化と保守的デスペックルを TDD で実装する
3. `src/clean/encode.rs` に `fax` CCITT G4 エンコードを追加し、ビット極性と `hayro` 再描画の一致を検証する
4. `src/cli.rs`・`src/splitter.rs` で `--clean-mode-pages`（特に `off` と `--redact-hidden` の相互作用）を接続する
5. `README.md`・日英 `docs/cli.html`・`CHANGELOG.md` を更新して `make ci` を通す

### 落とし穴
- CCITT G4 のビット極性（黒=`1`/白=`0` vs PDF 既定 `/BlackIs1 false`）を逆に出すと全ページ白黒反転する。必ず `hayro` で再描画した輝度をアサートしてテストすること
- `--clean-mode-pages P:off` が指定された出力ページは Layer 2 を通らないため、Step 2 の `--redact-hidden` スキップ最適化から除外して確実に Step 2 で redaction させること

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `tests/architecture_guard.rs` が清書系 enum/フラグの CLI パリティを保証している
- [x] `make ci` が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
