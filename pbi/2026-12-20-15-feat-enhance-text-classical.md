# PBI: ぼやけた文字中心スキャンの古典的・決定論的可読化（`--enhance-text` / `--enhance-strength`）

## ユーザーストーリー
ぼやけた文字中心のスキャン PDF を閲覧・印刷・OCR 前処理に使いたい利用者として、軽いピンボケ・薄い印字・低コントラストを、CPU 負荷の小さい決定論的な処理で読みやすくしたい、なぜなら重い AI や外部サービスを使わず、オフライン・短時間で、かつ字形を捏造せずに文字を確認できるようにしたいから

## 優先度
- 順位: ぼやけスキャン可読化 3系統のうち最優先（最初に実装する主役PBI）
- RICE スコア: 3.8（Reach=9 / Impact=2.0 / Confidence=0.85 / Effort=4）
- 根拠: 文字中心スキャンの閲覧・印刷・OCR 前処理に広く効く一方、学習モデルに比べて軽量・高速・オフライン・説明可能・字形ハルシネーションなしで導入リスクが低い。照明補正・暗側 USM・Sauvola は既にあるため、残る「ぼけ・淡い局所コントラスト・エッジの鈍り」を新しい決定論的パスで補う。詳細設計は [docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md](../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)。

## ビジネス価値
- 軽いぼけ・薄い印字のスキャンで、文字のエッジと局所コントラストが立ち、紙地を明るくせず（白ハローなし）読みやすくなる
- 紙地・写真・薄灰色図版・高輝度黄色・小さなカラー凡例・ルビ/句読点・「口」「田」の内側を壊さず、既存の清書・図版保護・色相保持と組み合わせられる
- 決定論的・純Rust・O(W×H) でオフライン動作し、追加のラスタライズや外部モデルダウンロードを必要としない
- 測定方法: Rust 単体／統合テスト（強度0恒等、エッジ改善、白ハローなし、紙地ノイズ、カウンタ保持、図版/色/裏写り保護、処理時間・メモリ）、CLI/GUI バリデーション・設定移行テスト、`make ci`、`make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: ぼやけて薄い文字が、紙地を白飛びさせず明確になる
  Given 軽いぼけ・淡い印字・軽い照明ムラ・少量のノイズを含む文字中心のスキャン PDF がある
  When  --enhance-text --enhance-strength 0.5 を指定して処理する
  Then  ぼけ文字のエッジ勾配と局所コントラストが向上し、文字が読みやすくなる
  And   紙地より明るい画素は増えず（白ハローなし）、平坦紙の輝度とノイズは悪化しない

Scenario: 既存の清書・保護機能と組み合わせても図版・色・カウンタを壊さない
  Given カラー/モノクロ写真、薄灰色図版（202 / 238）、高輝度黄色、小さなカラー凡例、赤文字、薄い裏写り、「口」「田」の閉領域を含むページがある
  When  --whiten / --darken-ink / --clean-mode mono のいずれかと --enhance-text を併用して処理する
  Then  写真・薄灰色図版・黄色の階調と彩度、小凡例の色相/明度、暖色紙/白紙上の裏写りが保持される
  And   「口」「田」の内側の白い領域は潰れず、赤文字の色相も保持される

Scenario: 強度0・オプション未指定では既存出力と完全に同じ
  Given 任意のスキャン PDF がある
  When  --enhance-text を指定しない、または --enhance-text --enhance-strength 0.0 で処理する
  Then  出力は本機能追加前と同一で、ぼけ改善処理は実行されない

Scenario: CLI・GUI・プレビュー・設定移行が同じ契約で動作する
  Given GUI の旧バージョン設定 JSON（enhanceText / enhanceStrength なし）がある
  When  GUI を起動して清書詳細設定を表示し、チェックボックスと強度スライダーを変更する
  Then  設定は enhanceText=false / enhanceStrength=0.5 に後方互換補完され、変更すると After/比較プレビューへ反映される
  When  CLI で範囲外の --enhance-strength を指定する
  Then  明確なバリデーションエラーになり、出力ファイルを作らない
```

## 受け入れ基準
- [ ] **新オプション（CLI/GUI/コア）**:
  - `CleanOptions` に `enhance_text: bool`（既定 `false`）と `enhance_strength: f64`（既定 `0.5`、有限かつ `0.0..=1.0` のみ許可）を追加し、検証・指紋計算・`page_needs_layer2_without_dewarp` / `is_layer2_enabled` に反映する
  - CLI に `--enhance-text` と `--enhance-strength <FLOAT>` を追加し、README オプション表と docs / CLI ヘルプを同期する
  - `GuiCleanOptions` に `enhanceText` / `enhanceStrength` を追加し、既存設定 JSON は `false` / `0.5` に補完、GUI にチェックボックスと強度スライダーを追加する。`--enhance-text` オフ時の既存出力バイト列は完全不変
- [ ] **決定論的アルゴリズム（設計書 4.4 の A2）**:
  - 追加の外部クレート・外部PDFライブラリ・GPU/モデル推論を使わず純Rustで実装する
  - 3×3 エッジ保持ノイズ抑制参照、2半径（DPI 連動）の局所平均、ノイズフロア付き暗側 valley のソフト閾値、彩度減衰ゲート `chroma_ink_weight`、保護マップ W1 ブレンド、3×3 近傍 min/max へのオーバーシュートクランプ、色相保持スケーリングを実装する
  - 暗側のみ（画素を明るくしない）で動作し、`luma < 1e-6` のゼロ除算ガード、無彩色入力の RGB 厳密一致、保護マップ `p=1` の恒等変換を保証する
  - 強度 `0.0` は厳密恒等。追加メモリは輝度系 `f32` バッファ 2〜3 本以内、計算量 O(W×H) とし、既存 Layer2 の単一パス・単一エンコードを維持する
- [ ] **安全性・品質**:
  - ぼけ文字のエッジ勾配／局所コントラストが明確に改善する（合成ぼけ画像のテスト基準を満たす）
  - 紙地より明るい画素を作らない（白ハローなし）、平坦紙の輝度変化 ±2 以内・ノイズ標準偏差が悪化しない
  - 「口」「田」「日」のカウンタ保持（内側の明るさ・面積）、小さなカラー凡例の色相ズレ ≤ 5°・明度/彩度保持、写真・薄灰色図版の平均輝度差 ≤ 5、高輝度黄色の彩度保持、白紙/暖色紙の薄い裏写り保持を合成テストで固定する
  - 既存の PBI-04 / PBI-08 / PBI-11 系の清書・保護・白地化・文字濃化・Sauvolaテストが回帰なく緑である
- [ ] **性能・品質ゲート**:
  - 合成ページでの追加処理時間（例: 150 DPI 片面 +20ms 前後以内）と追加メモリが有界であることを測定・記録する
  - `RUSTC_WRAPPER="" make ci` 全緑、可能な環境では `make e2e-app` も全緑
- [ ] **ドキュメント**:
  - `README.md`、`docs/cli.html` / `docs/en/cli.html`（CLIオプション表）、`docs/guide.html` / `docs/en/guide.html`（日英ID一致）、`CHANGELOG.md` を更新する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI E2E: 合成ぼけスキャン PDF に `--enhance-text` を付けて出力 PDF の画質指標が改善すること、未指定/強度0で既存出力が不変であること、範囲外強度で出力を作らず失敗すること
- GUI スモーク: `make e2e-app` による `.app` バンドルビルド・起動整合確認

### 統合テスト
- `tests/integration/clean_text_enhance.rs`（新規）:
  - 非著作権の合成ページ（OFL テストフォントまたは図形パターン＋決定論的ぼけ/退色/照明ムラ/ノイズ）でエッジ・局所コントラスト改善、白ハローなし、紙地ノイズ非悪化を検証
  - カウンタ形状（口・田・日）、小さなカラー凡例、赤文字、写真/薄灰図版/高輝度黄色、暖色紙/白紙上の裏写り、`--whiten` / `--darken-ink` / `--clean-mode mono` / `--dewarp` との組み合わせ
  - 強度 0 と未指定のバイト一致・既存清書回帰
- `gui/src-tauri/src/main.rs`: `GuiCleanOptions` の補完・コア変換・エラー日本語化テスト

### 単体テスト
- `src/clean/enhance.rs`:
  - 強度 0 恒等、暗側のみ（明るくしない）、局所 min/max クランプ、保護 p=1 恒等、`luma < 1e-6`、無彩色厳密一致、カウンタ/紙地の局所ケース
  - `CleanOptions` バリデーション・指紋計算・enable predicate
- `gui/tests/settings.test.mjs` / `clean_controls.test.mjs`: 旧設定補完、UI 値の読み取り、スライダー連動、CLI 等価変換
- `src/cli.rs`: フラグ解析・既定値・範囲外拒否・ヘルプ

## 実装アプローチ
- **Outside-In**: まず `tests/integration/clean_text_enhance.rs` と GUI/CLI 契約テストを失敗状態で追加し、続いて `src/clean/enhance.rs` のアルゴリズム単体テスト・`CleanOptions` テストを失敗させてから実装する
- **Red-Green-Refactor**: アルゴリズムの各要素（近傍フィルタ、局所平均、valley、クランプ、色変換、保護ブレンド）を小さな純関数に分けて単体テストし、統合テストで画質・保護・性能を確認する。グリーン後に重複・ヘルパーを整理する
- **既存コードとの統合**: `apply_layer2_pages` の既存順序（whiten → darken_ink → 新パス → despeckle → encode）に最小差分で追加し、PBI-11 のヘルパーと共有できる部分は共有する

## 見積もり
4 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: 新規クレートなし。PBI-11（PR #116、2026-12-19-11）がマージ済みなら保護・彩度・USM ヘルパーを共有する。未マージでも本 PBI は独立して動作し、既存の `--whiten` / `--darken-ink` の挙動を変えない。PBI-14（比較プレビュー）実装済みなら清書前後スライダーで効果を確認できる
- テスタビリティ: 決定論的な合成劣化画像（固定シード、乱数不使用または固定LFSR）と指標（勾配、標準偏差、カウンタ面積、色相差、平均輝度差、処理時間）で自動テスト可能にする。外部 PDF/画像は使わない
- 非機能要件: O(W×H)、追加メモリ有界、既定 OFF で完全互換、純Rust（I3）、無劣化分割既定不変（I1）、ゼロビルド GUI（I4）、CLI/GUI コア共有（I5）。詳細は [設計書 4章](../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)

## 実装者向け注記

### 現状コードの確認（フェーズ0 実施済み・2026-12-20）
```bash
# 既存の清書・ぼけ関連キーワードと既存APIの確認
grep -rn "whiten\|darken_ink\|ink_tone_curve\|chroma_ink_weight\|ink_correction_trust\|soft_tone_curve\|despeckle\|sauvola\|enhance_text" src/ tests/ gui/
cargo run -- --help | grep -E "whiten|darken-ink|enhance|enhance-strength" || true
```
確認済み事実（現行 main / 対象ブランチ）:
- `src/clean/enhance.rs` に `--whiten`（照明正規化＋soft tone curve）と `--darken-ink`（黒点推定＋トーンカーブ）がある。ぼけ改善専用の `enhance_text` / 局所コントラスト・多半径 valley・ノイズフレア付きエッジ回復は未実装
- `src/clean/enhance.rs` の `whiten_rgb_impl` は保護マップの W1 ブレンドと高輝度有彩色保護ゲートを持つ。`darken_ink_rgb_impl` は色相保持スケーリングを行う。PBI-11（別ブランチ PR #116）は暗側 3×3 USM `INK_USM_*` と `chroma_ink_weight` を追加しているが、本 PBI の多半径・ノイズ制御・オーバーシュートクランプは無い
- `--clean-mode mono` は既存の Sauvola 二値化（`sauvola_dark_mask`）と CCITT G4、`--despeckle` は孤立ゴミ除去のみ
- `--clean`（Layer1）に `--deskew` / `--crop-border` / `--unify-margins`、Layer1/Layer2 に `--dewarp` がある
- `src/cli.rs` に `--enhance-text` / `--enhance-strength` は無い。`CleanOptions` / `GuiCleanOptions` / `gui/dist/settings.js` にも対応フィールドは無い
- OCR 透明テキスト（`--ocr`）は既存、可視 OCR 再描画は PBI-13 / PR #117 の experimental 実装（別ブランチ）
- 2026-12-20 時点で本機能は**未実装**であることを確認済み

### 実装手順
1. **失敗テストを追加**:
   - `tests/integration/clean_text_enhance.rs` に合成ぼけ画像の画質改善・白ハローなし・カウンタ/図版/色/裏写り保護・強度0恒等・既存清書回帰テスト
   - `src/clean/enhance.rs` にアルゴリズム単体テストと `CleanOptions` 検証・指紋テスト
   - `src/cli.rs`・`gui/src-tauri/src/main.rs`・`gui/tests/settings.test.mjs`・`gui/tests/clean_controls.test.mjs` にオプション解析/移行/変換の失敗テスト
2. **コア実装**: `CleanOptions` のフィールド追加・検証・指紋・predicate、`enhance_text_rgb_in_place[_with_protection]`（設計書 A2）を純関数群に分けて実装し、単体・統合テストをグリーンにする
3. **GUI/CLI 配線**: `src/cli.rs` フラグ、`GuiCleanOptions` と `to_core`、GUI HTML/CSS/JS（チェックボックス・強度スライダー・設定 JSON 補完・プレビュー更新）、README/docs/CHANGELOG を同期する
4. **品質・性能確認**: `RUSTC_WRAPPER="" make ci` 全緑、可能なら `make e2e-app`、処理時間・メモリを計測して記録する

### 落とし穴
- **白ハロー・文字太り**: 対称 USM や CLAHE 単独は白ハローや紙地ノイズ・文字太りを起こしやすい。暗側 valley と近傍 min/max クランプ、ノイズフロア、ソフト閾値を守ること。強いぼけを無理に回復しようとしない（PBI-16 へ分離）
- **「口」「田」の内側潰れ**: 内側の明るい画素は `mean - y < 0` なので原理的に触らないが、ぼけで狭くなった隙間を近傍平均とクランプが誤って暗くしないよう、合成カウンタテストを必ず通すこと
- **紙地・写真・黄色・小凡例の保護**: 図版保護 `W1` と彩度減衰ゲートを省略しない。保護なし（`--no-protect-figures`）でも強度・クランプのテストを用意する。暖色紙 [240,237,232] や薄い裏写り [228,228,228] の既存基準を悪化させない
- **強度0と既定OFFの完全互換**: 強度0で早期 return し、未指定時は関数を呼ばない。既存 E2E のバイト一致テストを破らない
- **`luma == 0` とグレースケール厳密一致**: `scale = y_out / luma` の前に `luma < 1e-6` をガードし、`r == g == b` は3チャンネルへ同じ `clamp_u8(y_out)` を代入する
- **整数オーバーフロー・非有限**: 画像サイズ 0・巨大・NaN/Inf 入力で panic しない。`CleanOptions::validate` で `enhance_strength` の範囲を拒否する
- **PBI-11とのレイヤー共有**: 現在の main には PBI-11 の `chroma_ink_weight` 等が無い場合がある。ヘルパー重複を避けつつ、PBI-11 の既存テスト・挙動を変えないこと
- **ドキュメント同期**: 新規 CLI フラグは `tests/guards/cli_help_parity.rs` が README オプション表を検査し、`docs/cli.html` / `docs/en/cli.html` は `tests/guards/docs_site.rs` が CLI 表と突合する。3箇所（README / docs日英 / CLI help）を同期する

## Definition of Done
- [ ] 全 BDD シナリオが Rust 単体／統合／CLI・GUI テストとして実装されパスする
- [ ] `RUSTC_WRAPPER="" make ci` が全緑で通る（可能な環境では `make e2e-app` も全緑）
- [ ] 性能（追加処理時間）と追加メモリの実測値を記録した
- [ ] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [ ] コードレビュー・リファクタリング完了（グリーン後）
