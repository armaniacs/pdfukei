# PBI: オプトイン背景白地化・周辺減光補正（元色空間保持 auto / gray）

## ユーザーストーリー
印刷や iPad での書き込み用にスキャン過去問 PDF を綺麗にしたい利用者として、紙のグレー地色・周辺減光・ノドの暗いグラデーション・薄い裏写りを純白 `#FFFFFF` に飛ばしつつ地図や写真・赤字の色はそのまま保持して出力したい、なぜなら単純な白黒二値化では資料写真や網掛けが潰れて問題が解けなくなる一方、薄暗い背景のままだと印刷トナー消費と視認性が悪いためだから

## 優先度
- 順位: 04 / 07
- RICEスコア: 5.4（Reach=9 / Impact=3 / Confidence=0.80 / Effort=4）
- 根拠: 本企画のもう一つの本命ゴールである「背景純白化＋地図・赤字保護」を Layer 2（`--whiten`）として届ける垂直スライス

## ビジネス価値
- 周辺減光やノド影が消えて紙面が均一な純白 `#FFFFFF` になり、タブレット閲覧や印刷品質が劇的に向上し、同時に OCR 認識精度向上にも寄与する
- 測定方法: 周辺減光＋薄グレー地色＋赤字・網掛けを含む合成 PDF に対し、`--whiten` 出力の再描画画像で背景画素が `>= 250` になり、かつ有彩色画素の色相・中間調が保持されること

## BDD受け入れシナリオ

```gherkin
Scenario: 元色空間を保ったまま周辺減光とグレー地色を純白化できる
  Given 周辺減光と薄グレーの紙地色、および赤字見出し・中間調の網掛け図を含むページと、白黒文字のみのページが混在する PDF がある
  When  --clean --whiten を指定して分割・清書を実行する
  Then  両ページの背景・ノド影・薄い裏写りが純白に正規化される
  And   赤字を含むページはカラーのまま赤色と網掛け階調が保たれ、無彩色ページはグレースケール JPEG として軽量保存される

Scenario: --whiten 単独指定でも既存分割結果に対して白地化が適用される
  Given 見開きまたは単ページのスキャン PDF がある
  When  --clean を付けずに --whiten --clean-mode gray --clean-dpi 200 を指定して実行する
  Then  Step 2 の分割後ページが 200 DPI で 1 回だけラスタライズされ、全ページがグレースケール白地化 PDF として保存される

Scenario: 無効な白地化パラメータを拒否する
  Given 任意の入力 PDF がある
  When  --whiten-strength 1.5 または --clean-dpi 20 を指定して CLI を実行する
  Then  出力ファイルを書き出さず、許容範囲外を示すエラーを返して非ゼロ終了する
```

## 受け入れ基準
- [x] `Cargo.toml` の `image` クレートに純 Rust `jpeg` feature を有効化し、`Cargo.lock` に C/C++ ネイティブ依存や許可外システムライブラリが増えない（`tests/architecture_guard.rs` I3 維持）
- [x] `src/clean/enhance.rs` で過剰拡大抑制付き 1 パスラスタライズ（`--clean-dpi` 既定 `300`, `[72..600]`, 長辺上限 `4200px`）、1/8 縮小画像に対する `O(W×H)` 単調デキュー閉操作による照明面 `B(x, y)` 推定、除算正規化＋`--whiten-strength`（既定 `0.5`, `[0.0..1.0]`）の色相保持ソフト白地化が動作する
- [x] `CleanMode::Auto`（既定）の彩度判定で無彩色ページは 1ch グレースケール JPEG、カラー要素を含むページは RGB JPEG を生成し、`CleanMode::Gray` は常にグレースケール JPEG を出力する
- [x] `src/clean/encode.rs` でページ辞書とコンテンツストリームを `q <W_pt> 0 0 <H_pt> 0 0 cm /Im0 Do Q` へ差し替え、旧 Form/画像オブジェクトを含む未到達オブジェクトを `lopdf` 到達性走査で確実に削除する（`--redact-hidden` 併用時も旧非表示画像が残留しない）
- [x] `--clean --whiten --ocr` 併用時、Layer 2 出力後に OCR 抽出・透明テキスト埋め込みが正立統一サイズに対して正しく位置合わせされる
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--whiten`（および `--clean --whiten`, `--whiten --clean-mode gray`, `--whiten --ocr`）と異常系（`--whiten-strength 1.5`, `--clean-dpi 20`）の CLI E2E テスト。

### 統合テスト
- 周辺減光グラデーション＋グレー地色＋赤字＋グレー網掛けを含む合成 PDF と無彩色文字合成 PDF に対する `--whiten` 出力を `hayro` で再描画し、紙領域輝度 `>= 250`・赤字/中間調保持・無彩色ページの `/DeviceGray` エンコード・旧画像オブジェクトの xref 不在を検証する。
- `--redact-hidden --whiten` 併用時の非表示領域ピクセル不在テスト、および `--clean` 未指定時の無劣化回帰テスト。

### 単体テスト
- 単調デキュー 1D 最大/最小値閉操作が素朴 O(N·r) 参照実装と画素単位で完全一致すること。
- 彩度判定・ソフト白点カーブ境界値（`strength = 0.0 / 0.5 / 1.0`）・ネイティブ DPI 上限クランプの単体テスト。

## 実装アプローチ
- **Outside-In**: 周辺減光＋赤字保持の合成 PDF 結合/E2E テストを先に書き、次に `enhance.rs`（照明面推定・カーブ・彩度判定）と `encode.rs`（JPEG ストリーム生成・旧オブジェクト掃除）を単体 TDD で組み上げる
- **Red-Green-Refactor**: `src/redact/cleanup.rs` の `reachable_objects` とページ置換後の孤児オブジェクト削除ロジックを共通ヘルパ化して重複を避ける

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-03（Layer 1 合成・`OutputPageLayout` 契約）完了後に着手。詳細設計 Section 2.4, 4.4 を参照
- テスタビリティ: JPEG エンコード後のバイト列から埋め込み画像 `/ColorSpace`（`/DeviceGray` vs `/DeviceRGB`）と `hayro` 再描画輝度を直接アサートできる
- 非機能要件: 1 ページずつ処理・解放してピークメモリを抑え、最大 4200px 上限で巨大ページによる OOM を防ぐ

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "reachable_objects\|jpeg\|image =" Cargo.toml Cargo.lock src/redact/
```
確認済み事実: 現在の `Cargo.toml` では `image = { version = "0.25", default-features = false, features = ["png"] }` となっている。`features = ["png", "jpeg"]` へ拡張する際、必ず `Cargo.lock` に純 Rust 実装のみが入ること（C 依存なし）を確認すること。

### 実装手順
1. `Cargo.toml` に `image` の `jpeg` feature を追加し、`tests/architecture_guard.rs` にネイティブ依存非増加のガードを確認する
2. 周辺減光＋赤字保護の失敗 E2E / 統合テストを作成する
3. `src/clean/enhance.rs` で単調キュー閉操作・照明面除算正規化・ソフトトーンカーブ・彩度判定を TDD 実装する
4. `src/clean/encode.rs` で JPEG ページ構築・到達性掃除（`src/redact/cleanup.rs` 共有化）を実装し、`src/pipeline.rs`・`src/cli.rs`・`src/main.rs` へ接続する
5. `README.md`・日英 `docs/cli.html`・`CHANGELOG.md` を更新し `make ci` を通す

### 落とし穴
- `image::DynamicImage::write_to` を使う場合、RGB なら JPEG 3ch、Luma8 なら JPEG 1ch（`JpegEncoder` で出力し、PDF 辞書側の `/ColorSpace` を確実に `/DeviceRGB` と `/DeviceGray` で一致させること）
- Layer 2 有効時は `SplitOptions::redact_hidden` が Step 2 でページを再圧縮する無駄・失敗を避けるため、Step 4 で物理置換されるページのみ Step 2 の redaction からスキップする（ただし `/Annots` ページは除く）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 周辺減光除去＋赤字保持＋旧オブジェクト掃除が統合テストで検証されている
- [x] `make ci` が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み
