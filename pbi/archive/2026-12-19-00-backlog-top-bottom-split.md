# バックログ台帳: 上下 2 分割（Top/Bottom Split）ラウンド（2026-12-19）

出所: `kokugo-mondai (6).pdf` P.2（`842×1190pt` A3 縦、`/Rotate 90°`、上半分白紙・中央水平ホッチキス跡・下半分縦書き表紙）のように、上下に 2 分割すべきスキャン PDF への対応ラウンド。詳細設計は [2026-12-19-top-bottom-split-design.md](../../docs/superpowers/specs/2026-12-19-top-bottom-split-design.md) を参照。2026-12-20 時点で PBI-01〜10 はすべて完了・アーカイブ済み。

## 設計方針と不変条件

- **採用アプローチ（案 A）**: `SplitAxis::{LeftRight, TopBottom}` の導入＋既存左右バリアント 100% 後方互換＋グレースケール転置ベースの共通 CV 解析再利用。
- **I1（無劣化クロップ分割）**: 画像ストリームを再圧縮せず `CropBox` 書き換え＋ストリーム共有のみで分割する（`--redact-hidden` および Layer 2 白地化・湾曲補正は従来どおり明示オプトイン）。
- **I2（`/Rotate` 0/90/180/270 正確性）**: 4 回転すべてで恒等式 `split_visual_top_bottom_at(rot, f, ov) == split_visual_left_right_at(rot - 90°, f, ov)` を維持する。
- **I3（ピュア Rust）・I4（ゼロビルド GUI）・I5（コア共有）・I6（CLI-first パリティ）**: 外部 PDF ライブラリ・JS バンドラを導入せず、検出・分割・プレビュー・指紋ロジックはルート `pdfukei` クレートに集約する。
- **後方互換性**: 既存の左右分割ログ・`reason_code`・`reason_text`（`tests/guards/decision_display_parity.rs`）・CLI JSON の既存キー・GUI `localStorage` 設定の互換性を厳守する。

## 準備作業（フェーズ 0 既実装確認）

着手前に以下を実行し、上下 2 分割が**未実装**であることを確認済み。

```bash
grep -rn -E "vertical|top_bottom|top-bottom|上下|縦分割|SplitAxis|split_axis|TopOnly|BottomOnly|HalfSide" src/ gui/ docs/ pbi/
```

確認済み事実:
- 検索結果に上下 2 分割の実装・CLI フラグ・GUI UI は存在しない（ヒットは OCR の縦書きレイアウト判定 `ocr/reading_order.rs` と書字方向投票 `clean/orientation.rs` のみ）。
- 再利用可能な既存基盤を確認済み:
  - `src/geometry.rs`: `PdfRect::split_visual_left_right_at`、`Rotation`
  - `src/detector/{mod,image,grid,direction}.rs`: `analyze_grayscale_gutter`、`analyze_grayscale_gutter_adaptive`、`analyze_grid_structure`、`find_adaptive_gutter_split`、`analyze_spread_halves_blankness_at`、`analyze_writing_direction_vote`
  - `src/splitter.rs`: `SplitOptions`（`fingerprint` 網羅分解）、`plan_output_pages`、`OutputPageLayout`
  - `src/redact/mod.rs`: 矩形ベースの `RedactPageTarget { page_id, page_number, original_box, kept_box }`
  - `src/preview.rs` & `src/json_contract.rs`: `PageInspection` / `PageInspectionDto`（網羅分解）、`snake_case_keys`
  - `src/cli.rs` & `tests/guards/`: `ConflictingPageOverride`、`ZeroPageNumber`、`cli_flags_cover_every_page_override_action`、`decision_display_parity`、`cli_help_parity`、`docs_site`、`load_analyze_parity`
  - `gui/dist/{settings,queue,app,index.html,styles.css}` & `gui/src-tauri/src/main.rs`: `DEFAULT_OPTIONS` / `sanitizeOptions`、`GuiSplitOptions`、`parse_page_overrides`、`.split-overlay`

## 検証コマンド

- lint / 構文 / JS・Python テスト: `make check`
- ワークスペース単体・統合・ガード・CLI E2E テスト: `make test`
- CLI E2E ハーネス単体: `make e2e-cli`
- 最終ゲート: `make ci`
- リリース `.app` バンドル検証（PBI-03 完了時）: `make e2e-app`

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`（対象利用者・実 PDF 到達率）、`Impact = 1（中）/ 2（大）/ 3（最大・中核価値）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-19-01-feat-top-bottom-split-core-and-cli.md](2026-12-19-01-feat-top-bottom-split-core-and-cli.md)（READY・5 SP） | 8（上下分割が必要な利用者＋全後続の土台） | 3（最大：無劣化上下分割コア・CLI 完結） | 0.95 | 3 | **7.6** | なし |
| 2 | [2026-12-19-02-feat-top-bottom-auto-detection.md](2026-12-19-02-feat-top-bottom-auto-detection.md)（READY・5 SP） | 9（混在・大判縦長 PDF を手動指定なしで処理したい利用者） | 3（最大：安全条件つき自動検出＋誤分割防止） | 0.85 | 3 | **7.7** | PBI-01 |
| 3 | [2026-12-19-03-feat-gui-top-bottom-split-preview.md](2026-12-19-03-feat-gui-top-bottom-split-preview.md)（READY・5 SP） | 8（デスクトップ GUI で目視＋手動修正したい利用者） | 3（最大：水平線プレビュー＋軸切替＋投機実行統合） | 0.90 | 3 | **7.2** | PBI-01, PBI-02 |

## 実行順（最終）

**01 → 02 → 03**

- 共有型（`SplitAxis`, `SplitDecision`, `PageOverride`, `SplitOptions`）および CLI-first パリティ不変条件（I5 / I6）に従い、コア・CLI（PBI-01）→ 自動検出（PBI-02）→ GUI（PBI-03）の順に直列実装する。
- 各 PBI 完了ごとに `make ci`（PBI-03 完了時は `make e2e-app` も含む）を全緑にする。

## 依存マップとファイル所有権

- **PBI-01（コア幾何・型・手動上下分割 CLI）**: `src/geometry.rs`, `src/detector/mod.rs`, `src/detector/image.rs`（転置・適応ノド補助）, `src/splitter.rs`, `src/preview.rs`, `src/cli.rs`, `src/main.rs`, `src/error.rs`, `tests/guards/{architecture_guard,decision_display_parity,cli_help_parity,docs_site,load_analyze_parity}.rs`, `tests/integration/`, `tests/e2e/e2e_cli.rs`, `README.md`, `docs/{cli.html,en/cli.html}`, `CHANGELOG.md`
- **PBI-02（安全条件つき上下見開き自動検出）**: `src/detector/{mod,image}.rs`, `src/cli.rs`（`--split-axis`）, `src/splitter.rs`, `src/preview.rs`, `tests/integration/`, `tests/e2e/e2e_cli.rs`, `README.md`, `docs/{cli.html,en/cli.html}`, `CHANGELOG.md`
- **PBI-03（GUI 水平線プレビュー・手動切替・詳細設定）**: `gui/src-tauri/src/main.rs`, `gui/dist/{index.html,styles.css,settings.js,queue.js,split_controls.js,app.js}`, `gui/tests/{settings,split_controls,queue}.test.mjs`（必要に応じ `speculative.test.mjs`）, `tests/integration/speculative.rs`, `docs/{guide.html,en/guide.html}`, `CHANGELOG.md`

## 台帳送りと再検討トリガー

- **4-up / N-up 格子分割（縦×横の 4 分割等）**: 上下 2 分割＋左右 2 分割の 2 パス運用で不足する要望が出た場合に、別ラウンドとして起票する。
- **GUI プレビュー上での手動分割線ドラッグ調整**: `--adaptive-gutter` と 50% 固定分割でずれるスキャンが頻発すると判明した場合に、別ラウンドとして起票する。
