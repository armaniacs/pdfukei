# PBI: 無劣化 Layer 1 清書（傾き補正・外周黒枠カット・余白サイズ統一）

## ユーザーストーリー
黒枠やノドのゴミ・微傾き・余白不揃いが残る見開きスキャン PDF を扱う利用者として、画像ストリームを一切再エンコード（劣化）させずに、自動で傾きを整え外周黒枠を切り落とし全ページのサイズ・余白を揃えて出力したい、なぜなら元スキャンの細かな漢字・ルビをボケさせずファイルサイズも増やさずに読みやすい PDF へ仕上げたいから

## 優先度
- 順位: 03 / 07
- RICEスコア: 5.7（Reach=9 / Impact=3 / Confidence=0.85 / Effort=4）
- 根拠: 画像再圧縮なしで `asano-2010-shakai.pdf` 相当の外周黒枠・ノド影・微傾きを解消する本ラウンドの中核価値（Layer 1 完成）

## ビジネス価値
- 画質劣化ゼロ・最小容量のまま、スキャン時の黒枠・ノド影・傾き・ページサイズ不揃いを 1 コマンド（`--clean`）で自動解消できる
- 測定方法: 既知傾き角＋外周黒帯＋異なる `/Rotate` を持つ合成 PDF に対し、元画像ストリームの SHA-256 を保ったまま傾き誤差 `< 0.2°`・黒帯除去・統一ページサイズ出力・`--dry-run --format json` 出力が成立すること

## BDD受け入れシナリオ

```gherkin
Scenario: 無劣化のまま傾き補正・外周黒枠除去・余白サイズ統一を一括実行できる
  Given 外周に黒い枠とノド脇の細長いゴミがあり、約 1.8 度傾いたページを含むスキャン PDF がある
  When  --clean を指定して分割を実行する
  Then  各出力ページの傾きが水平・垂直に補正され、外周黒枠とノドゴミが版面外へクリップされる
  And   全出力ページのサイズが基準サイズに統一され、元の画像 XObject ストリームは再圧縮されずバイト一致で維持される

Scenario: 解答用紙の外枠罫線を黒枠と誤認せず保護できる
  Given 外周近くまで大きな外枠罫線が広がり中央領域を囲む解答用紙 PDF がある
  When  --clean を指定して分割を実行する
  Then  外枠罫線の内側の解答欄が誤って切り落とされず版面内に保持される

Scenario: 注釈を含むページや手動版面枠指定を安全に扱える
  Given 注釈 (/Annots) を含むページ、または --content-box / --no-clean-pages で上書き指定されたページがある
  When  --clean --dry-run --format json および実分割を実行する
  Then  /Annots ページは座標破壊を避けて該当ページのみスキップされ、JSON レポートの skipped_reason に "annotations" が記録される
  And   手動指定の --content-box や --no-clean-pages が自動検出より優先される
```

## 受け入れ基準
- [x] `src/clean/deskew.rs` で 150 DPI 解析画像（外周 5% 除外）上の粗密 2 段射影分散最大化により横書き・縦書き両対応で傾き `θ` を検出し、`|θ| < 0.15°` および白紙/低ピークページの誤回転を防止できる
- [x] `src/clean/border.rs` で 4 辺接触暗連結成分と外周 12% 黒帯・ノド縦筋を除去しつつ解答用紙外枠罫線を保護し、2.5mm 安全パディング付きの `content_box` を算出できる
- [x] `src/clean/compose.rs` で元ページ `/Contents` と `/Resources` を Form XObject 化し、`/Rotate` 0/90/180/270 打ち消し＋`-θ` 回転＋配置スケール（実寸 1:1 既定、`--margin-mode keep-size|trim|a4|b5` 対応）＋軸平行クリップで無劣化合成でき、元画像 XObject の SHA-256 が完全一致する
- [x] `/Annots` を含むページは安全のため該当ページのみスキップし警告と JSON `skipped_reason: "annotations"` を出力し、`--redact-hidden` 併用時は先に `redact_pages` を行ってから Form XObject 化する
- [x] CLI フラグ `--clean`, `--deskew`, `--crop-border`, `--unify-margins`, `--margin-mode`, `--content-box`, `--no-clean-pages` と `--dry-run --format json` の `clean` フィールド（未指定時は省略）が実装される
- [x] `OutputPageLayout` に更新済み統一 `CropBox` と `Rotation::Deg0` が反映され、後段の `--ocr`・透明テキスト埋め込み座標が清書後ページと一致する
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `--clean` 指定時と未指定時の CLI E2E テスト（無指定時は既存とバイト一致、`--clean` 時は統一 `MediaBox/CropBox`・`--dry-run --format json` の `clean` 契約、`--content-box` の `;` 区切り/不正範囲エラー、`--no-clean-pages` 動作を検証）。

### 統合テスト
- `/Rotate` 0/90/180/270 × 非ゼロ原点 `CropBox` × 既知傾き（`+1.75°`, `-2.30°`）の合成 PDF で、Form XObject 化後の出力画像ストリーム SHA-256 一致、再描画画像上の水平復元（`< 0.2°`）、および `--ocr` 相当透明テキスト座標整合を検証する。
- `/Annots` 付きページ混在 PDF での部分スキップ＋警告確認、および `--redact-hidden --clean` 併用時の非表示側データ不在検証。

### 単体テスト
- `compose.rs`: 4 方向の `M_upright`・`M_deskew`・`M_place` 行列乗算が `src/pdf_text/coords.rs` の逆変換と全象限で一致すること。
- `deskew.rs`: 横書き・縦書き・白紙・低コントラストでの傾き検出と安全ガード境界。
- `border.rs`: 外周黒帯＋ノド縦筋除去、解答用紙大罫線保護、残存面積 `< 10%` フォールバック、`NormalizedRect` バリデーション。

## 実装アプローチ
- **Outside-In**: まず CLI `--clean` および統合テスト（既知傾き＋黒枠合成 PDF → 無劣化 SHA-256 保持＋再描画位置確認）を失敗状態で作り、次に `deskew` → `border` → `compose` → `cli` → `preview` の順に縦貫通させる
- **Red-Green-Refactor**: `tests/architecture_guard.rs` に無劣化証明（`--clean` 時も画像ストリーム SHA-256 不変）と `MarginMode` CLI パリティガードを追加する

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-01（スパイク結果）および PBI-02（`CleanOptions` 骨格）に依存。詳細設計 Section 2, 3, 4.2, 4.3, 5 を参照
- テスタビリティ: 合成 PDF と `hayro` 再描画画像を直接比較することで外部ツール不要の完全自動テストを実現
- 非機能要件: `hayro` 解析は 150 DPI（長辺 2048px 上限）に抑え、`--clean` なし時は一切解析コストを払わない

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "display_pt_to_pdf_user_space\|redact_pages\|snake_case_keys" src/
```
確認済み事実: `src/pdf_text/coords.rs` に `/Rotate` 0/90/180/270 の厳密な座標規約があり、詳細設計 Section 3.1 の 4 行列はこれと整合させてある。`--content-box` は値に `,` を含むため `clap` の `value_delimiter = ','` を使わず `ArgAction::Append`＋`;` 分割を使うこと。

### 実装手順
1. `tests/e2e_cli.rs` と `tests/architecture_guard.rs` に `--clean` の無劣化・契約失敗テストを追加する
2. `src/clean/deskew.rs` と `src/clean/border.rs` を 150 DPI 合成グレースケール配列の単体テスト駆動で実装する
3. `src/clean/compose.rs` を `M_upright * M_deskew * M_place` と `/Annots` ガード込みで実装し、`OutputPageLayout` を更新する
4. `src/splitter.rs`・`src/pipeline.rs`・`src/preview.rs`・`src/cli.rs`・`src/main.rs` へ接続し、`--dry-run --format json` の `clean` DTO を出力する
5. `README.md`・日英 `docs/cli.html`・`CHANGELOG.md` を更新して `make ci` を通す

### 落とし穴
- PDF `cm` オペレータは行ベクトル右乗算のため、行列積の順序を逆にすると回転・移動方向が破綻する。必ず詳細設計 Section 3 の順序と `hayro` 再描画検証テストを通すこと
- 元ページの `/Contents` が配列（例: 透明テキスト層が既に付いている PDF）の場合、結合または Form XObject 内でストリーム間に改行を入れて構文結合壊れを防ぐこと
- `--redact-hidden` 併用時は Step 2 で `redact_pages` を実行した後に Step 3 で Form XObject 化しないと、Form 内の元画像に非表示半分が残留する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `tests/architecture_guard.rs` で `--clean` 時の画像ストリーム無劣化と全新規フラグの CLI パリティが保証される
- [x] `make ci` が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` 更新済み

## 実施記録
- PBI-01 スパイクの校正値に基づき、`src/clean/deskew.rs`（主軸射影分散最大化・ガード `|θ| >= 0.20° && ratio >= 1.05`）・`src/clean/border.rs`（解答外枠保護 `touches_border && inner_frac > 0.35 && fill < 0.25`・外周ゴミ除外 `area > 8` / 外周4% `area > 16`・2.5mm パディング）・`src/clean/compose.rs`（`M_upright * M_deskew * M_place` Form XObject 無劣化合成・`/Annots` ページ別安全スキップ）を実装。
- `src/splitter.rs`・`src/cli.rs`・`src/main.rs` へ接続し、`--clean` 系 7 フラグと `--dry-run --format json` の `clean` 契約（`snake_case_keys`、未指定時省略）を実装。
- `tests/architecture_guard.rs`（`lossless_clean_preserves_image_xobject_sha256` と `MarginMode` 全バリアント検証）・`tests/integration_test.rs`（全 4 `/Rotate` 傾き復元・透明テキスト整合・`/Annots`・`--redact-hidden --clean`）・`tests/e2e_cli.rs` を追加。
- `README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md` を同期し、`RUSTC_WRAPPER="" make ci` を全通過させてアーカイブ済み。
