# バックログ台帳: ぼやけた文字中心スキャン可読化ラウンド（2026-12-20・完了）

出所: 軽いピンボケ・薄い印字・低コントラスト・滲み・JPEG ノイズ混在の文字中心スキャン PDF を読みやすくするための 3 系統（古典的・決定論的 / 学習ベース復元・超解像 / OCR ベース可読化）と、独立査読で判明した前提修正・先行スパイク・ドキュメント衛生整理をまとめたラウンド台帳。

詳細設計書: [2026-12-20-blurry-scan-readability-design.md](../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)

> 2026-12-20 完了: PBI-11・15・16・17・18・19・20 の実装・検証・結果記録が完了し、PBI 本体は `pbi/archive/` へアーカイブしました（結果メモは `pbi/` 直下に保持）。PBI-16 の no-go を受け、学習ベース研究開発は独立リポジトリ [armaniacs/doc-restoration-rs](https://github.com/armaniacs/doc-restoration-rs) へ移管済みです。PBI-14（比較スライダー）は main の PBI として復活させ、実装は `pdfukei` 0.10.0 以降とします（0.9.9 では未実装）。PBI-13 / PR #117 は PBI-17 で no-go 判定済みで、2026-12-20 に未マージのままクローズし、リモートブランチを削除しました。検討メモは [2026-12-19-12-scan-enhancement-advice-review.md](2026-12-19-12-scan-enhancement-advice-review.md) として main に保存しています。

## 設計方針と不変条件

- **I1（既定無劣化クロップ分割・単独強度 0 パススルー）**: 既定出力は不変。`--enhance-text --enhance-strength 0.0` を単独指定した場合も `is_layer2_enabled()` / `page_needs_layer2_without_dewarp()` を `false` とし、Layer 2 をスキップして元画像 XObject を無劣化のまま保持する。
- **I3（ピュア Rust）・ネイティブ推論ランタイム禁止**: 外部 PDF ライブラリ・OpenCV 等・`ort` / `ort-sys` / `onnxruntime` を導入しない（`tests/guards/architecture_guard.rs`）。
- **I4（ゼロビルド GUI）**: `gui/dist/` にバンドラ・`package.json`・`node_modules` を持ち込まない。
- **I5（CLI/GUI コア共有）・I6（CLI-first パリティ）**: コアロジック・検証・指紋はルート `pdfukei` クレートに集約し、GUI から使える処理は CLI からも到達可能にする。
- **I7（ネットワーク境界）**: 新規の無断外部送信を追加しない。モデル/フォント取得が必要な将来機能は既存モデルストア経路・固定 URL・SHA-256 検証・オフライン明示エラーを守る。
- **Apache-2.0 クリーンルーム・権利クリア**: 外部の過去問 PDF・抽出画像・問題文・個人情報・権利不明モデル重みは読まない・コミットしない・テストフィクスチャに混ぜない。評価・テストは合成データと権利明確なフォント（OFL 等）のみを使う。
- **査読反映（A2 初稿の破棄・スパイク先行）**: 設計書初稿の案 A2 には 3 つの数理的欠陥（`local_min_3x3(y_d)` クランプによる細線芯の暗化ゼロと 1px 芯の明化、`floor = 4.0 + 8.0 * strength` による強度非単調性、暗側限定ではぼけ外側裾・カウンタ曇りを締められない点）が見つかったため、実装（PBI-15）の前に必ず **PBI-18（古典的アルゴリズム比較スパイク）** を実行して数式・定数・PBI-11 共存方針を確定する。

## 別ブランチとの関係（2026-12-20 完了時点の状態）

設計時点では以下の別ブランチ作業が未マージだった。完了時点の状態を記録する。

| 対象 | ブランチ / PR | 状態（2026-12-20 完了時） | 本ラウンドとの関係・結果 |
|---|---|---|---|
| **PBI-11**（細画・ルビ白飛び修正、RICE 8.5） | `fix/ink-readability-thin-strokes` / PR #116 | **マージ済み**（`e690312`）・アーカイブ済み | PBI-18 / PBI-15 の前提として先に統合済み。暗側 3×3 USM（`INK_USM_*`）・`box_mean_separable_f32`・`chroma_ink_weight`・広域ガンマ・`JPEG_QUALITY = 92` が main に存在する |
| **PBI-14**（清書前後スライダー比較、RICE 5.4） | `feat/preview-compare-slider` | **main の PBI として復活**（設計書を `docs/superpowers/specs/` へ取り込み済み）。実装は **`pdfukei` 0.10.0 以降** | 0.9.9 には含めない（[PBI-14](2026-12-20-14-feat-preview-compare-slider.md) / [設計書](../docs/superpowers/specs/2026-12-20-preview-compare-slider-design.md)）。実装時は `pre_layer2_comparison_options` で `enhance_text = false` も OFF にし、PBI-15 の保護条件・PBI-20 と整合させる。旧ブランチは参考扱いでマージ不要 |
| **PBI-13**（OCR 可視再描画 experimental）＆検討メモ（`2026-12-19-12`） | `feat/ocr-retypeset-experimental` / PR #117 | **no-go 判定済み・PR #117 クローズ（未マージ）** | PBI-17 の評価対象。コード査読で確認済みの品質課題（縦書き `vert` GSUB 未置換・非均等伸縮 `sx != sy`・全頁再ラスタ・ベクターパス展開による容量増・前段 CTM 隔離）は評価・記録済み。検討メモの「C: ストローク補正」はカウンタ潰れリスクが高く保留（不採用扱い）。2026-12-20 に PR #117 をクローズしリモートブランチを削除、孤立メモは [2026-12-19-12-scan-enhancement-advice-review.md](2026-12-19-12-scan-enhancement-advice-review.md) として main に保持 |

※ 上記の別ブランチ所有ファイルは本ラウンドのアーカイブ PR では変更していない。

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`、`Impact = 1（中）/ 2（大）/ 3（最大）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | 種別 / 状態 | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-20-18-feat-enhance-text-classical-spike.md](archive/2026-12-20-18-feat-enhance-text-classical-spike.md) | `spike` / **DONE**（アーカイブ済み） | 2 | 9 | 2.0 | 0.90 | 1.0 | **16.2** | PR #116（PBI-11）マージ（完了） |
| 2 | [2026-12-20-19-chore-pbi-hygiene-and-ledger-sync.md](archive/2026-12-20-19-chore-pbi-hygiene-and-ledger-sync.md) | `chore` / **DONE**（アーカイブ済み） | 1 | 6 | 1.0 | 0.95 | 1.0 | **5.7** | なし（並行可、完了） |
| 3 | [2026-12-20-15-feat-enhance-text-classical.md](archive/2026-12-20-15-feat-enhance-text-classical.md) | `feat` / **DONE**（アーカイブ済み） | 4 | 9 | 2.0 | 0.85 | 4.0 | **3.8** | PR #116 ＋ PBI-18（完了） |
| 4 | [2026-12-20-17-backlog-ocr-document-readability.md](archive/2026-12-20-17-backlog-ocr-document-readability.md) | `backlog` / **DONE**（スパイク、アーカイブ済み） | 5 | 8 | 2.5 | 0.60 | 5.0 | **2.4** | PBI-15 実測後（完了） |
| 5 | [2026-12-20-16-backlog-learned-document-restoration.md](archive/2026-12-20-16-backlog-learned-document-restoration.md) | `backlog` / **DONE・no-go（Phase 1 棄却）**（スパイク、アーカイブ済み） | 5 | 6 | 2.0 | 0.40 | 5.0 | **1.0** | PBI-15 実測で強ぼけ残課題確認時（完了） |

注記: `2026-12-20-15` は Core + CLI と GUI + プレビュー連動を実装・検証済み。PBI-15 の後続として PBI-17 の go 判定から PBI-20（構造化 sidecar、[アーカイブ](archive/2026-12-20-20-feat-ocr-structured-sidecar.md)）も完了した。PBI-14 は実装せず 0.10.0 以降へ延期（[main の PBI](2026-12-20-14-feat-preview-compare-slider.md)）。

## 実行順（完了後の結果）

計画: **`PR #116 (PBI-11)` → `[PBI-14 推奨 & PBI-19 並行可]` → `PBI-18 (古典スパイク)` → `PBI-15 (古典実装)` → `PBI-17 (OCR 可読化スパイク)` → `PBI-16 (学習ベース復元スパイク)`**

- **完了済み**: PR #116（PBI-11）は main にマージ済み（`e690312`）。PBI-19、PBI-18、PBI-15（`f567015`）、PBI-17、PBI-16（no-go）、PBI-20（`49dcad0`、PR #118）を実施・検証し、本体 PBI を `pbi/archive/` へアーカイブした。
- **PBI-14（比較スライダー）**: 実装は `pdfukei` 0.10.0 以降へ延期。設計・PBI は main に取り込み済み（[PBI-14](2026-12-20-14-feat-preview-compare-slider.md)）。
- **PBI-13 / PR #117**: PBI-17 で no-go 判定済み。2026-12-20 に PR #117 をクローズ（未マージ）し、リモートブランチを削除。検討メモは [2026-12-19-12-scan-enhancement-advice-review.md](2026-12-19-12-scan-enhancement-advice-review.md) として main に保存。closed PR #117（commit `add776c`）は参照可能。
- **研究開発**: PBI-16 の no-go を受け、学習ベース復元は独立リポジトリ [armaniacs/doc-restoration-rs](https://github.com/armaniacs/doc-restoration-rs)（PBI-21〜25・27〜33）へ移管済み。`pdfukei` 側の統合 [PBI-26](archive/2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md) は `pdfukei` 0.10.0 以降で実施する（0.9.9 では未導入）。

## 依存マップとファイル所有権

- **PBI-18（古典的ぼけ改善スパイク）**: `pbi/2026-12-20-18-enhance-text-classical-spike-results.md`（調査記録のみ。`src/`・`gui/`・`Cargo.toml` 変更なし。ハーネスはリポジトリ外スクラッチ）
- **PBI-19（PBI 衛生・台帳同期）**: `pbi/2026-12-05-00-backlog.md`, `pbi/2026-12-19-01..10` → `pbi/archive/`（`2026-12-19-07-figure-protection-spike-results.md` のリンク整合を含む）
- **PBI-15（古典的・決定論的可読化）**: `src/clean/mod.rs`, `src/clean/enhance.rs`, `src/cli.rs`, `src/error.rs`, `src/preview.rs`（PBI-14 統合時 `pre_layer2_comparison_options`）, `gui/src-tauri/src/main.rs`, `gui/dist/{index.html,styles.css,settings.js,clean_controls.js,app.js}`, `gui/tests/{settings,clean_controls}.test.mjs`, `tests/integration/clean_text_enhance.rs`, `README.md`, `docs/{cli.html,guide.html,en/cli.html,en/guide.html}`, `CHANGELOG.md`
- **PBI-17（OCR ベース可読化評価スパイク）**: 評価レポートのみ（製品コード変更なし）
- **PBI-16（学習ベース復元・超解像評価スパイク）**: 評価レポートのみ（製品コード変更なし）

## 検証コマンド

- ワークスペース総合ゲート: `RUSTC_WRAPPER="" make ci`
- リリース `.app` バンドル検証（PBI-15 の GUI 変更時）: `make e2e-app`
- 性能計測（PBI-18 / PBI-15）: `cargo build --release` 相当で計測（`Cargo.toml` の `[profile.dev]` はワークスペースクレート `pdfukei` が `opt-level = 0` のため、ミリ秒上限アサーションを `make ci` に入れない）

## 既存基盤の事実確認メモ（2026-12-20）

- 既存推論依存（`Cargo.lock`）: `orono-tiny = "=0.2.6"` と `pure-onnx-ocr = "0.3.2"` の**両方**が `tract-onnx 0.23.11` に依存している。
- `tests/guards/architecture_guard.rs`: `ort` / `ort-sys` / `onnxruntime` を既定ビルド・lockfile から禁止。
- `src/ocr/mod.rs`: `OcrDocumentResult::to_json()` が `lines`（`text`, `confidence`, `vertical`, `quad`, `polygon`）を出力する。
- `src/clean/mod.rs`: 既定 `--clean-dpi` は `300.0`、`CleanOptions::fingerprint()` は全フィールド網羅 destructuring。
- `src/clean/enhance.rs`: `MAX_RENDER_LONG_SIDE_PX = 4200.0`。`protection` 生成条件は現行 `clean.protect_figures && (clean.whiten || clean.darken_ink)`（PBI-15 で `|| (clean.enhance_text && clean.enhance_strength > 0.0)` の追加が必要）。
- `gui/dist/clean_controls.js`: `isFigureProtectionControlEnabled(clean)` は現行 `Boolean(clean?.whiten || clean?.darkenInk)`（PBI-15 で拡張が必要）。

## PBI-17 結果と後続（2026-12-20）

- [PBI-17 結果メモ](2026-12-20-17-ocr-document-readability-spike-results.md): **(a) 構造化 Markdown / HTML sidecar は go**、**(b) PBI-13 / PR #117 の可視再描画は no-go（PR #117 クローズ・未マージ）**、**(c) MRC は no-go / 保留**。
- 後続実装 PBI: [2026-12-20-20-feat-ocr-structured-sidecar.md](archive/2026-12-20-20-feat-ocr-structured-sidecar.md)（Core + CLI + GUI、`--ocr-sidecar <DIR>` を実装・検証完了・アーカイブ済み。GUI は OCR 設定チェックボックスから出力先フォルダへ保存）。
- PBI-17 は評価スパイクのため製品コード（`src/`・`gui/`・`Cargo.toml`・`tests/`）は未変更。外部の過去問 PDF・抽出画像は不使用。

## PBI-16 結果（2026-12-20）

- [PBI-16 Phase 1 ゲート結果メモ](2026-12-20-16-learned-document-restoration-phase1-gate-results.md): **no-go（Phase 1 早期棄却ゲートで全候補不通過）**。
- Real-ESRGAN・SwinIR は DIV2K の学術研究目的限定など学習データ権利が不通過、DocDiff は学習データの商用/再配布ライセンス未明示、DE-GAN は重みが学術研究専用のため失格。NAFNet は学習データ（SIDD MIT / GoPro・REDS CC BY 4.0）は明確だが、上流事前学習重みのライセンスが未明示（公式 issue #194 未回答）でライセンスゲート不通過。
- 参考として公開変換 NAFNet width32 ONNX をリポジトリ外で `tract-onnx 0.23.11` + `--release` 実測: 約 0.30 秒/256×256 タイル、A4 150 DPI 換算で概算 10.5 秒/頁（単一ストリーム、重なり・前後処理別）となり、2〜3 秒/頁の速度ゲートも超過した。
- Phase 1 通過候補が 0 件のため Phase 2 精度評価は N/A（未実施）。製品コード・CLI/GUI・モデル追加なし。再開条件は結果メモ参照。
- PBI-16 の no-go を受け、独立 Rust ライブラリ公開と `pdfukei` 統合を主成果とする研究開発ラウンドを新設し、研究開発計画・PBI-21〜25・任意 PBI-27・研究ラウンド台帳を独立リポジトリ [armaniacs/doc-restoration-rs](https://github.com/armaniacs/doc-restoration-rs) へ移動（[研究計画](https://github.com/armaniacs/doc-restoration-rs/blob/main/docs/superpowers/specs/2026-12-20-license-clean-document-restoration-research-plan.md) / [PBI 台帳](https://github.com/armaniacs/doc-restoration-rs/blob/main/pbi/README.md)）。`pdfukei` 側には製品統合 [PBI-26](archive/2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md) のみを残し、公開クレートを exact pin で利用する。**`pdfukei` での利用は 0.10.0 以降**（0.9.9 では未導入）。学会発表・論文は任意。

## ラウンド完了記録（2026-12-20）

- 完了・アーカイブ: PBI-11（PR #116）、PBI-15（`--enhance-text`、`f567015`）、PBI-16（Phase 1 no-go）、PBI-17（OCR 可読化スパイク）、PBI-18（古典スパイク）、PBI-19（PBI 衛生・台帳同期）、PBI-20（`--ocr-sidecar`、PR #118、`49dcad0`）。
- 結果メモは `pbi/2026-12-20-{16-learned-document-restoration-phase1-gate-results,17-ocr-document-readability-spike-results,18-enhance-text-classical-spike-results}.md` を `pbi/` 直下に保持。
- 後続: PBI-14（比較スライダー）は main の PBI として復活し、実装は `pdfukei` 0.10.0 以降。研究開発 PBI-21〜33 は `doc-restoration-rs`、製品統合 PBI-26 は `pdfukei` 0.10.0 以降。PBI-13 / PR #117 は no-go・PR #117 クローズ（未マージ）、検討メモは main に保存済み。
