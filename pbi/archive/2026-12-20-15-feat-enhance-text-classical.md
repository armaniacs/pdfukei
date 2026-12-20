# PBI: ぼやけた文字中心スキャンの古典的・決定論的可読化（`--enhance-text` / `--enhance-strength`）

## ユーザーストーリー
ぼやけた文字中心のスキャン PDF を閲覧・印刷（および PBI-18 で `orono-tiny` OCR 非悪化が確認できた場合は OCR 前処理）に使いたい利用者として、軽いピンボケ・薄い印字・低コントラストを、CPU 負荷の小さい決定論的な処理で読みやすくしたい、なぜなら重い AI や外部サービスを使わず、オフライン・短時間で、かつ字形を捏造せずに文字を確認できるようにしたいから

## 優先度
- 順位: ぼやけスキャン可読化 3 系統のうち 1 番目（主役実装。**PR #116（PBI-11）マージおよび先行スパイク PBI-18 完了後**に着手）
- RICE スコア: 3.8（Reach=9 / Impact=2.0 / Confidence=0.85 / Effort=4.0）
- 根拠: 文字中心スキャンの閲覧・印刷に広く効く一方、学習モデルに比べて軽量・高速・オフライン・説明可能・字形ハルシネーションなしで導入リスクが低い。初稿 A2 に見つかった 3 つの数理的欠陥は先行スパイク [PBI-18](2026-12-20-18-feat-enhance-text-classical-spike.md) で解消してから実装する。台帳は [2026-12-20-00-backlog-blurry-scan-readability.md](../2026-12-20-00-backlog-blurry-scan-readability.md)、詳細設計は [docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md](../../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)。

## ビジネス価値
- 軽いぼけ・薄い印字のスキャンで、1〜2px 細線の芯・エッジ・局所コントラストが立ち、紙地超えの白ハローを出さず読みやすくなる（「OCR 前処理」効果は PBI-18 の `orono-tiny` CER 非悪化確認を条件に主張する）
- 紙地・写真・薄灰色図版・高輝度黄色・小さなカラー凡例・ルビ/句読点・「口」「田」の内側を壊さず、既存の清書・図版保護・色相保持・PBI-11 と安全に組み合わせられる
- 決定論的・純Rust・O(W×H) でオフライン動作し、追加のラスタライズや外部モデルダウンロードを必要としない
- 測定方法: Rust 単体／統合テスト（単独強度 0 無劣化パススルー、併用強度 0 no-op、強度単調性、1〜2px 細線芯暗化、エッジ改善、紙地超え白ハローなし、紙地ノイズ、カウンタ保持、単独 `--enhance-text` を含む図版/色/裏写り保護、PBI-11 併用回帰、同時 `f32` バッファ有界性）、`--release` 性能実測記録、CLI/GUI バリデーション・設定移行テスト、`RUSTC_WRAPPER="" make ci`、`make e2e-app` がすべて緑であること

## BDD受け入れシナリオ

```gherkin
Scenario: ぼやけて薄い文字が、紙地超え白ハローなし・強度単調に明確になる
  Given 軽いぼけ・淡い印字・軽い照明ムラ・少量のノイズを含む文字中心のスキャン PDF がある
  When  --enhance-text と --enhance-strength（0.25 / 0.5 / 0.75 / 1.0）を指定して処理する
  Then  1〜2px 細線ぼけの芯が暗化し、エッジ勾配と 10–90% 幅が向上し、強度を上げても改善効果が逆転しない
  And   推定紙地背景を超える白ハローは発生せず、平坦紙の輝度とノイズは悪化しない

Scenario: 単独 --enhance-text および既存清書との併用でも図版・色・カウンタを壊さない
  Given カラー/モノクロ写真、薄灰色図版（202 / 238）、高輝度黄色、小さなカラー凡例、赤文字、薄い裏写り、「口」「田」の閉領域を含むページがある
  When  --enhance-text を単独で、または --whiten / --darken-ink / --clean-mode mono と併用して処理する
  Then  単独実行時にも図版保護マップが生成・適用され、写真・薄灰色図版・黄色の階調と彩度、小凡例の色相/明度、暖色紙/白紙上の裏写りが保持される
  And   PBI-11（--whiten --darken-ink）併用時にも二重 3×3 USM による過濃化・ノイズ増幅が起きず、「口」「田」の内側の白い領域と赤文字の色相が保持される

Scenario: 強度0・オプション未指定では既存出力と完全に同じ（I1 無劣化保持）
  Given 任意のスキャン PDF がある
  When  --enhance-text を指定しない、または単独で --enhance-text --enhance-strength 0.0 で処理する
  Then  Layer 2 はスキップされ、元画像 XObject の SHA-256 を含む出力は本機能追加前と同一である
  When  --whiten 等の他 Layer 2 オプションと --enhance-text --enhance-strength 0.0 を併用する
  Then  ぼけ改善パスは厳密 no-op になり、--enhance-text 未指定時と一致する

Scenario: CLI・GUI・プレビュー・比較モード・設定移行が同じ契約で動作する
  Given GUI の旧バージョン設定 JSON（enhanceText / enhanceStrength なし）がある
  When  GUI を起動して清書詳細設定を表示し、チェックボックスと強度スライダーを変更する
  Then  設定は enhanceText=false / enhanceStrength=0.5 に後方互換補完され、保護トグル活性条件・変更ありバッジ・CLI 引数変換・After/比較プレビュー（PBI-14 比較時は Before で enhance_text=false）へ反映される
  When  CLI で範囲外または非有限の --enhance-strength を指定する
  Then  明確なバリデーションエラーになり、出力ファイルを作らない
```

## 受け入れ基準
- [x] **前提ゲート完了**:
  - PR #116（PBI-11、`fix/ink-readability-thin-strokes`）が `main` にマージ済みである
  - 先行スパイク [PBI-18](2026-12-20-18-feat-enhance-text-classical-spike.md) の結果メモ（`pbi/2026-12-20-18-enhance-text-classical-spike-results.md`）で確定数式・定数・PBI-11 共存方針・合成テストしきい値・OCR 主張可否が確定している
- [x] **新オプション（CLI/GUI/コア・全必須配線）**:
  - `CleanOptions` に `enhance_text: bool`（既定 `false`）と `enhance_strength: f64`（既定 `0.5`、有限かつ `0.0..=1.0` のみ許可）を追加し、検証・網羅 `fingerprint()` に反映する
  - **`page_needs_layer2_without_dewarp` / `is_layer2_enabled` は `self.enhance_text && self.enhance_strength > 0.0` で判定**する（単独 `--enhance-text --enhance-strength 0.0` で Layer 2 をスキップし、元画像 XObject の SHA-256 を不変に保つ）
  - **`src/clean/enhance.rs:383-393` の `protection` 生成条件**に `|| (clean.enhance_text && clean.enhance_strength > 0.0)` を追加し、単独 `--enhance-text` でも既定 ON の図版保護が効くようにする
  - CLI に `--enhance-text` と `--enhance-strength <FLOAT>` を追加し、`--no-protect-figures` のヘルプ文言（`src/cli.rs:250`）、README オプション表、docs / CLI ヘルプを同期する。`CleanPageDto` / `--dry-run --format json` の既存キーは不変（MVP では追加キーなし）
  - `GuiCleanOptions` に `enhanceText` / `enhanceStrength` を追加し、既存設定 JSON は `false` / `0.5` に補完、GUI にチェックボックスと強度スライダーを追加する
  - `gui/dist/clean_controls.js:456-458` の `isFigureProtectionControlEnabled`、`cleanOptionsToCliArgs`（L461–495）、`gui/dist/app.js:485-489` の「変更あり」判定に `enhanceText` / `enhanceStrength` を漏れなく反映する
  - PBI-14（比較スライダー）実装済みの場合は `src/preview.rs` の `pre_layer2_comparison_options` で `clean.enhance_text = false` を OFF にする（`CleanOptions` 網羅 destructuring 推奨）
- [x] **決定論的アルゴリズム（PBI-18 スパイク確定式＋設計書 4.4 の数理不変条件）**:
  - 追加の外部クレート・外部 PDF ライブラリ・GPU/モデル推論を使わず純 Rust で実装する
  - 初稿 A2 の欠陥（`local_min_3x3(y_d)` 芯潰しクランプ・`strength` 比例の `floor`）を採用せず、**PBI-18 で確定した数式・定数**（固定/ノイズ推定フロア、1〜2px 細線芯暗化、紙地超え白ハローなし、彩度ゲート `chroma_ink_weight` 共有、保護マップ W1 ブレンド、色相保持スケーリング）を実装する
  - `strength ∈ {0.0, 0.25, 0.5, 0.75, 1.0}` に対する改善効果の単調性、`luma < 1e-6` ゼロ除算ガード、無彩色入力（`r == g && g == b`）の RGB 厳密一致、保護マップ `p=1` の恒等変換を保証する
  - 強度 `0.0` は厳密恒等。計算量 O(W×H)、同時確保 `f32` バッファは再利用設計により **`<= 3` 本**（150 DPI 約 8.7 MB/本、既定 300 DPI 約 34.8 MB/本、4200px 上限 約 50 MB/本）、既存 Layer 2 の単一パス・単一エンコードを維持する
- [x] **安全性・品質**:
  - PBI-18 確定しきい値に従い、1〜2px 細線ぼけの芯暗化・エッジ勾配・10–90% 幅が改善し、推定紙地を超える白ハローなし、平坦紙ノイズ非悪化を確認する
  - 「口」「田」「日」のカウンタ保持、小さなカラー凡例の色相ズレ ≤ 5°・明度/彩度保持、写真・薄灰色図版の平均輝度差 ≤ 5、高輝度黄色の彩度保持、白紙/暖色紙の薄い裏写り保持を合成テストで固定する
  - 単独 `--enhance-text` での図版保護、および PBI-11 併用（`--whiten --darken-ink --enhance-text`）で二重 3×3 USM による劣化が起きないこと、PBI-04 / PBI-08 / PBI-11 系・Sauvola テストの回帰なしを確認する
  - PBI-18 で `orono-tiny` OCR CER 非悪化が確定した場合のみ、合成ぼけ OCR 回帰確認または関連文書記述を保持する
- [x] **性能・品質ゲート**:
  - `--release` ビルドで 150 DPI / 300 DPI / 4200px 上限の追加処理時間とピークメモリを計測・記録する（**`Cargo.toml:61-67` の dev/test は `opt-level = 0` のため、ミリ秒上限アサーションを `make ci` には入れない**）
  - `RUSTC_WRAPPER="" make ci` 全緑、可能な環境では `make e2e-app` も全緑
- [x] **ドキュメント**:
  - `README.md`、`docs/cli.html` / `docs/en/cli.html`（CLI オプション表）、`docs/guide.html` / `docs/en/guide.html`（日英 ID 一致）、`CHANGELOG.md` を更新する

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
  - 強度 0 恒等、`strength ∈ {0.0, 0.25, 0.5, 0.75, 1.0}` の改善単調性、1〜2px ぼけ細線の芯暗化、推定紙地超え白ハローなし、保護 `p=1` 恒等、`luma < 1e-6`、無彩色厳密一致、カウンタ/紙地の局所ケース
  - `CleanOptions` バリデーション・指紋計算・`enhance_text && enhance_strength > 0.0` による enable predicate
- `src/preview.rs`（PBI-14 統合時）: `pre_layer2_comparison_options` が `enhance_text = false` に落とすこと
- `gui/tests/settings.test.mjs` / `clean_controls.test.mjs`: 旧設定補完、`isFigureProtectionControlEnabled`、`cleanOptionsToCliArgs`、UI 値の読み取り、スライダー連動、CLI 等価変換
- `src/cli.rs`: フラグ解析・既定値・範囲外拒否・ヘルプ（`--no-protect-figures` 文言含む）

## 実装アプローチ
- **Outside-In**: まず `tests/integration/clean_text_enhance.rs`（単独強度 0 SHA-256 不変・単独図版保護・PBI-11 併用・強度単調性含む）と GUI/CLI 契約テストを失敗状態で追加し、続いて `src/clean/enhance.rs` のアルゴリズム単体テスト・`CleanOptions` テストを失敗させてから実装する
- **Red-Green-Refactor**: PBI-18 確定式の各要素を小さな純関数に分けて単体テストし、統合テストで画質・保護・併用を確認する。グリーン後に重複・ヘルパーを整理する
- **既存コードとの統合**: PBI-11 マージ後の `src/clean/enhance.rs` に対し、PBI-18 の統合方針（単一パス統合またはゲイン調整）で最小差分に組み込み、`chroma_ink_weight` 等の既存ヘルパーを共有する
- **任意分割**: 差分が大きくなる場合は、I6（CLI-first）に従い **Slice 1: Core + CLI**、**Slice 2: GUI + プレビュー/比較連動** の 2 PR に分割してよい

## 見積もり
4 SP（要チームでの見積もり。PBI-18 完了前提）

## 技術的考慮事項
- 依存関係: 新規クレートなし。**PR #116（PBI-11、`fix/ink-readability-thin-strokes`）マージおよび先行スパイク PBI-18 完了が必須前提**。PBI-14（比較プレビュー）は実装前のマージ推奨（統合時は `pre_layer2_comparison_options` 更新必須）。
- テスタビリティ: 決定論的な合成劣化画像（固定シード、乱数不使用または固定 LFSR）と指標（芯輝度、勾配、10–90% 幅、標準偏差、カウンタ面積、色相差、平均輝度差）で自動テスト可能にする。外部 PDF/画像は使わない。時間計測は `--release` で行い、`-O0` の `make ci` には入れない。
- 非機能要件: O(W×H)、同時確保 `f32` バッファ `<= 3` 本（150 DPI ~8.7 MB / 300 DPI ~34.8 MB / 4200px ~50 MB per buf）、既定 OFF ＆ 単独強度 0 で完全無劣化互換（`I1`）、純Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI-first（`I6`）。詳細は [設計書 4章](../../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)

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
1. **前提確認**: PR #116（PBI-11）マージと `pbi/2026-12-20-18-enhance-text-classical-spike-results.md`（PBI-18 確定仕様）を確認する
2. **失敗テストを追加**:
   - `tests/integration/clean_text_enhance.rs` に合成ぼけ画像の画質改善・単独強度 0 SHA-256 不変・単独 `--enhance-text` 図版保護・PBI-11 併用・強度単調性・カウンタ/色/裏写り保護テスト
   - `src/clean/enhance.rs` に PBI-18 確定式の単体テストと `CleanOptions` 検証・指紋・predicate（`enhance_text && enhance_strength > 0.0`）テスト
   - `src/cli.rs`・`gui/src-tauri/src/main.rs`・`gui/tests/settings.test.mjs`・`gui/tests/clean_controls.test.mjs`（＋PBI-14 統合時は `src/preview.rs`）に失敗テスト
3. **コア実装**: `CleanOptions` のフィールド追加・検証・指紋・predicate、`protection` 生成条件拡張（`src/clean/enhance.rs:383-393`）、PBI-18 確定式の実装（再利用 `f32` バッファ `<= 3` 本）で単体・統合テストをグリーンにする
4. **GUI/CLI/比較配線**: `src/cli.rs`（`--no-protect-figures` ヘルプ含む）、`GuiCleanOptions` と `to_core`、`gui/dist/clean_controls.js`（`isFigureProtectionControlEnabled`・`cleanOptionsToCliArgs`）、`gui/dist/app.js`（「変更あり」バッジ・設定 JSON 補完・プレビュー更新）、`src/preview.rs`（PBI-14 `pre_layer2_comparison_options`）、README/docs/CHANGELOG を同期する
5. **品質・性能確認**: `RUSTC_WRAPPER="" make ci` 全緑、可能な環境では `make e2e-app`、`--release` で処理時間・ピークメモリを計測して記録する

### 落とし穴
- **初稿 A2 欠陥の再発**: `local_min_3x3(y_d)` クランプや `strength` に比例する `floor` を使わない。必ず PBI-18 確定式と単調性テストを通すこと
- **単独強度 0 の再圧縮**: `is_layer2_enabled()` 等に `self.enhance_text` だけを書くと、単独 `--enhance-text --enhance-strength 0.0` が不可逆 JPEG 再圧縮される。必ず `self.enhance_text && self.enhance_strength > 0.0` にすること
- **単独実行時の図版保護漏れ**: `src/clean/enhance.rs:383-393` と `gui/dist/clean_controls.js:456-458` の両方を更新しないと、単独 `--enhance-text` で保護が無音で無効化される
- **PBI-11 との二重 3×3 USM**: PBI-11 マージ後に後段へ無調整の 3×3 USM を足すとノイズ・裏写りが悪化する。PBI-18 の統合方針に従うこと
- **PBI-14 比較スライダーの差分ゼロ**: `pre_layer2_comparison_options` で `enhance_text = false` を忘れると Before/After が同一になる
- **紙地・写真・黄色・小凡例の保護**: 図版保護 `W1` と彩度減衰ゲート `chroma_ink_weight` を省略しない。暖色紙 [240,237,232] や薄い裏写り [228,228,228] の既存基準を悪化させない
- **dev/test の `-O0` 計測罠**: `Cargo.toml:61-67` で `pdfukei` は `opt-level = 0` のため、ミリ秒上限テストを `make ci` に入れない（`--release` で計測記録）
- **`luma == 0` とグレースケール厳密一致・非有限防御**: `luma < 1e-6` ガード、`r == g && g == b` 厳密一致、サイズ 0・巨大・NaN/Inf 拒否
- **ドキュメント同期**: `tests/guards/cli_help_parity.rs` と `tests/guards/docs_site.rs` を通すため、README / docs 日英 / CLI help を同期する

## 実装完了メモ（2026-12-20）

- コア・CLI・GUI・ドキュメントを実装済み。確定数式・性能実測・統合方針は [PBI-18 結果メモ](../2026-12-20-18-enhance-text-classical-spike-results.md)（5.1 に PBI-15 実装後の `--release` 実バイナリ再計測を追記）を参照。台帳・関連 PBI は `pbi/archive/` にアーカイブ済み（[メイン台帳](../2026-12-05-00-backlog.md)）。
- PBI-14（`feat/preview-compare-slider`）は本実装時点で未マージのため、`pre_layer2_comparison_options` への `enhance_text = false` 追加はマージ時の必須引き継ぎとして [メイン台帳](../2026-12-05-00-backlog.md) に記載済み。
- `orono-tiny` OCR は PBI-18 合成ぼけページで CER/WER 非悪化（全経路 0.0）を確認済み。関連記述を保持する。

## Definition of Done
- [x] PR #116（PBI-11）マージおよび PBI-18 スパイク完了が確認されている
- [x] 全 BDD シナリオが Rust 単体／統合／CLI・GUI テストとして実装されパスする
- [x] `RUSTC_WRAPPER="" make ci` が全緑で通る（可能な環境では `make e2e-app` も全緑）
- [x] `--release` での追加処理時間と同時 `f32` バッファ（`<= 3` 本）・メモリの実測値を記録した
- [x] `README.md`・`docs/cli.html`・`docs/en/cli.html`・`docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み
- [x] コードレビュー・リファクタリング完了（グリーン後）
