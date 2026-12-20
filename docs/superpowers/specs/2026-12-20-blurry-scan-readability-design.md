# ぼやけた文字中心スキャン PDF の可読化 設計書

作成日: 2026-12-20（2026-12-20 独立査読反映・改訂）
ラウンド台帳: [pbi/2026-12-20-00-backlog-blurry-scan-readability.md](../../../pbi/2026-12-20-00-backlog-blurry-scan-readability.md)
対象 PBI:
- 先行スパイク（古典アルゴリズム比較）: [pbi/archive/2026-12-20-18-feat-enhance-text-classical-spike.md](../../../pbi/archive/2026-12-20-18-feat-enhance-text-classical-spike.md)
- 衛生・台帳同期（独立 chore）: [pbi/archive/2026-12-20-19-chore-pbi-hygiene-and-ledger-sync.md](../../../pbi/archive/2026-12-20-19-chore-pbi-hygiene-and-ledger-sync.md)
- 主役（古典・決定論的）: [pbi/archive/2026-12-20-15-feat-enhance-text-classical.md](../../../pbi/archive/2026-12-20-15-feat-enhance-text-classical.md)
- OCR ベース可読化（評価スパイク）: [pbi/archive/2026-12-20-17-backlog-ocr-document-readability.md](../../../pbi/archive/2026-12-20-17-backlog-ocr-document-readability.md)
- 学習ベース復元・超解像（評価スパイク）: [pbi/archive/2026-12-20-16-backlog-learned-document-restoration.md](../../../pbi/archive/2026-12-20-16-backlog-learned-document-restoration.md)
ステータス: **ラウンド完了（2026-12-20）** — PBI-18→15（`--enhance-text`）・PBI-17→20（`--ocr-sidecar`）は実装・検証済み、PBI-11/16/19 を含め本体 PBI は `pbi/archive/` にアーカイブ済み。PBI-16 は no-go で研究開発は `doc-restoration-rs` へ移管、PBI-26 は `pdfukei` 0.10.0 以降。PBI-13 / PR #117 は no-go・PR #117 クローズ（未マージ）、PBI-14 は main に復活し実装は `pdfukei` 0.10.0 以降。

> この文書の §1〜§7 は設計・計画時点（2026-12-20）の記録です。完了時点の現状は上記ステータスと [ラウンド台帳](../../../pbi/2026-12-20-00-backlog-blurry-scan-readability.md) を参照してください。実装済みの主な機能は `--enhance-text` / `--enhance-strength`（PBI-15）と `--ocr-sidecar`（PBI-20）で、PBI-16 は Phase 1 ゲート no-go、PBI-13 は no-go、PBI-14 は 0.9.9 では未実装（0.10.0 以降）です。

---

## 1. 背景と課題

文字中心のぼやけたスキャン（軽いピンボケ・低コントラスト・薄い印字・レンズ/スキャン起因の滲み・JPEG ノイズ混在）を読みやすくしたい。社外から提示された助言は、大別して次の3系統である。

1. **古典的・決定論的な画像処理**: 照明補正、CLAHE 風の局所コントラスト、アンシャープマスク（USM）/high-boost、デコンボリューション（Wiener / Richardson-Lucy）、Sauvola/Niblack 適応的二値化。軽量・高速・破綻しにくく、字形を捏造しない。
2. **学習ベースの復元・超解像**: 文書特化 Restoration / Deblurring、SR/GAN/拡散モデル。強いボケ・低解像度に効く可能性があるが、CJK の画数・濁点・句読点のハルシネーション、モデルのライセンス・サイズ・推論コスト・配布検証が課題。
3. **OCR／ドキュメント特化パイプライン**: OCR＋透明テキスト層（Searchable PDF）、MRC（混合ラスタコンテンツ）、OCR＋クリーンな再組版（Markdown/HTML/再描画 PDF）、限定的なフォント置換。閲覧・検索・LLM 入力目的では強いが、図表・数式・レイアウト・誤認識の扱いが課題。

ユーザー方針:
- 3系統すべてを将来可能性として PBI 化する。
- **最優先・今回の実装対象は古典的＆決定論的（CPU 負荷が小さく高速）**。
- 学習ベースと OCR ベースは、既存実装との重複とリスクを整理した上で評価スパイク（backlog PBI）として起票する。

## 2. 既存機能の棚卸し（フェーズ0 確認済み）

| 助言の項目 | 既存実装（現行 main / 別ブランチ PR） | 残るギャップ |
|---|---|---|
| 背景推定・照明除算 | `--whiten` の 1/8 縮小モルフォロジー閉操作＋照明正規化（`src/clean/enhance.rs`）。PBI-11（PR #116、**マージ済み** `e690312`）で `--whiten --darken-ink` 統合単一パス・広域ガンマ・ソフト減衰テールに改善済み | 局所的なぼけ・滲みへの直接的なエッジ回復は PBI-15 `--enhance-text` で実装済み |
| 文字の濃度補正 | `--darken-ink`（黒点推定＋トーンカーブ）。PBI-11（PR #116、マージ済み）で暗側 3×3 USM（`INK_USM_ALPHA=0.9`, `INK_USM_NOISE_FLOOR=10.0`）・彩度減衰ゲート・`JPEG_QUALITY=92` を追加 | ぼけ幅に応じた多スケール局所コントラスト・ノイズ制御は PBI-15 `--enhance-text` で実装済み（PBI-11 の USM は統合パスで二重適用を回避） |
| ストローク補正（検討メモ `2026-12-19-12`） | `feat/ocr-retypeset-experimental` ブランチの検討メモにて「C: ストローク補正（RICE 1.76）」として検討済み（未実装） | 「口」「田」の内側潰れリスクが高いため**保留（不採用扱い）**。PBI-18 でも採用せず、PBI-13 は PBI-17 で no-go |
| 傾き・湾曲・余白 | Layer1 `--clean` の `--deskew` / `--crop-border` / `--unify-margins`、Layer1/Layer2 の `--dewarp`、`--rotate-pages`、`--auto-rotate` | 幾何補正は既にある。ぼけ画質の復元・可読化とは独立 |
| 適応的二値化 | `--clean-mode mono` の Sauvola 二値化＋CCITT G4、`--despeckle`（孤立ゴミ除去） | グレー/カラーの閲覧可読性向上は対象外。ぼけ画像での二値化前処理改善の余地 |
| OCR＋透明テキスト | `--ocr` のオフライン日本語 OCR（既定 `orono-tiny`）と `3 Tr` 不可視テキスト埋め込み（`src/ocr`, `src/pdf_text`）。`--dry-run --format json` で `lines`（`text`/`confidence`/`vertical`/`quad`/`polygon`）を出力可能（`src/ocr/mod.rs:159-185`）。PBI-20 で構造化 Markdown/HTML sidecar `--ocr-sidecar <DIR>` を追加済み | 見た目の復元はしない（検索・コピー・補助テキスト用） |
| OCR＋可視再描画 | PBI-13 / PR #117（`feat/ocr-retypeset-experimental`、未マージ）で実験的に実装済み。高信頼行のみベクター輪郭＋紙地パッチで再描画し透明テキスト併用。**PBI-17 で no-go 判定済み・PR #117 はクローズ（未マージ）** | 未解決の品質課題 5 点: (1) 縦書き OpenType `vert` GSUB 未置換（`retypeset.rs:483-501`）、(2) 横書き非均等伸縮 `sx != sy`（`retypeset.rs:502-529`）、(3) 出力全ページの再ラスタライズ（`retypeset.rs:631`）、(4) ベクターパス展開による PDF 容量増、(5) 前段コンテンツストリームの CTM 隔離（`retypeset.rs:535-560`）。MRC は no-go / 保留、構造化テキスト出力は PBI-20 で実装済み |
| 学習ベース復元・超解像 | **PBI-16 で Phase 1 ゲート no-go**（既存候補はライセンス・学習データ・速度で不通過。参考実測 NAFNet は概算 10.5 秒/頁）。研究開発は独立リポジトリ [armaniacs/doc-restoration-rs](https://github.com/armaniacs/doc-restoration-rs) へ移管 | 権利クリーンな独立 Rust ライブラリ公開・評価基盤は新リポジトリの PBI-21〜33 で実施。`pdfukei` 側の統合 PBI-26 は `pdfukei` 0.10.0 以降 |
| CLAHE / デコンボリューション | PBI-18 スパイクで候補比較・数式確定し、PBI-15 で `--enhance-text` / `--enhance-strength` として実装済み（`src/clean/enhance.rs`） | 概ね解消。強ぼけ・低解像度の残課題は研究トラックで扱う |
| プレビュー比較 UI | PBI-14 を main の PBI として復活（[PBI-14](../../../pbi/2026-12-20-14-feat-preview-compare-slider.md) / [設計書](2026-12-20-preview-compare-slider-design.md)）。実装は `pdfukei` 0.10.0 以降（0.9.9 では未実装） | 実装時に `pre_layer2_comparison_options`（`src/preview.rs`）で `enhance_text = false` も OFF にする整合が必要（PBI-15 対応）。設計書のローカル絶対リンクは相対化済み |

設計時点（初稿）では CLI にぼけ改善専用オプションが無かったが、現在は PBI-15 で `--enhance-text` / `--enhance-strength` が実装済み。既存の既定分割・無劣化クロップ（`I1`）、純Rust（`I3`、外部PDFライブラリ禁止）、ゼロビルドGUI（`I4`）、CLI/GUI コア共有（`I5`）は不変制約とする。

---

## 3. 全体構成と優先順位（RICE・SP 統一）

| 順位 | PBI | 系統 / 種別 | 優先度 | RICE | 見積もり | 成果物 |
|---:|---|---|---|---:|---:|---|
| 1 | PBI-18 | 古典アルゴリズム比較（`spike`） | 最優先（PBI-15 先行必須） | **16.2** | 2 SP | `pbi/2026-12-20-18-enhance-text-classical-spike-results.md`。PR #116 マージ後に数式・PBI-11 共存・OCR 非悪化・`--release` 性能を確定 |
| 2 | PBI-19 | PBI 衛生・台帳同期（`chore`） | 並行実行可（独立） | **5.7** | 1 SP | PBI-01〜10 完了照合・アーカイブ・ローカル絶対パスの相対化・親台帳同期 |
| 3 | PBI-15 | 古典的・決定論的ぼけ改善（`feat`・3 系統の 1 番目） | 高（主役実装） | **3.8** | 4 SP | `--enhance-text` / `--enhance-strength` のコア＋CLI＋GUI＋プレビュー（必要時は Core+CLI / GUI に 2 分割可） |
| 4 | PBI-17 | OCR ベース可読化（`backlog` スパイク・3 系統の 2 番目） | 中〜低（PBI-15 実測後） | **2.4** | 5 SP | 構造化 Markdown/HTML sidecar を最優先に、PBI-13 品質監査・MRC を比較評価 |
| 5 | PBI-16 | 学習ベース文書復元・超解像（`backlog` スパイク・3 系統の 3 番目） | 低（強ぼけ残課題確認時） | **1.0** | 5 SP | Phase 1 早期棄却ゲート＋候補モデル評価レポート＋go/no-go 判定。製品コードは変更しない |

### 判断軸（助言の整理を反映）
- **閲覧・共有用の見た目改善（今回の主役）**: 決定論的な局所コントラスト＋弱いエッジ回復＋ノイズ制御。オフライン・低 CPU・字形を捏造しない。
- **原本性・監査**: すべて opt-in の別処理／非破壊。既定出力は不変。学習モデルは採用時も元画像保持・別出力または明示的 experimental とする。
- **強いぼけ・低解像度**: 古典の限界を確認した後でなければ学習モデルに進まない（PBI-16）。
- **閲覧・検索・LLM 入力**: 画像復元を無理に進めるより OCR テキスト化が有効なケースを PBI-17 で既存機能と比較する。

---

## 4. 主役 PBI-15: 古典的・決定論的ぼけ改善の詳細設計

### 4.1 目標 / 非目標

**目標**
1. 文字中心の軽いぼけ・薄い印字・低コントラストを、純Rust・決定論的・CPU軽量（O(W×H)）で読みやすくする。
2. 既存の `--whiten` / `--darken-ink` / `--clean-mode` / 図版保護 / 彩度ゲートと安全に併用できる。
3. 既定 OFF の新オプション `--enhance-text`（仮称）と強度 `--enhance-strength`（0.0..=1.0、既定 0.5）で、CLI・GUI・プレビュー・ドキュメントまで一貫提供する。
4. 紙地・写真・淡灰図版・高輝度黄色・小さな色凡例・カウンタ（「口」「田」の内側）を壊さない。

**非目標（YAGNI）**
- 学習モデル・GPU推論・外部モデル依存（PBI-16 へ分離）
- 新しい外部画像処理クレート（OpenCV 等）の導入。既存の純Rust実装（`image` / `hayro` / 標準コレクション）で完結する
- 反復デコンボリューション（Wiener / Richardson-Lucy）の本番搭載。PSF 推定が難しくリンギング・二重線リスクが高いため、初期PBIでは採用しない（将来の拡張候補として PBI の技術的考慮事項に記載）
- OCR モデルの追加・再学習（PBI-17 へ分離）

### 4.2 アルゴリズム選定（初稿 A2 の欠陥と PBI-18 スパイク候補）

> [!WARNING]
> **独立査読で確認された初稿 A2 の 3 つの数理的欠陥（採用見送り・要スパイク修正）**
> 1. **`local_min_3x3(y_d)` / `local_max_3x3(y_d)` クランプによる芯の無効化と明化**: 2px ぼけ線（紙 245、黒 60 / 淡 140、σ=1.2、strength=0.5）では芯の輝度が変化ゼロ（`140.0→140.0` / `185.4→185.4`）で最大エッジ勾配が低下（`46.2→43.5` / `26.2→25.6`）。1px ぼけ線（黒 100、σ=1.8、strength=0.5）では隣接差が `RANGE_T=10` 未満のため `y_d` が `212.85→214.47` に持ち上がり、クランプで **`+1.61` 明化**して「暗側のみ」基準に違反する。
> 2. **`floor = 4.0 + 8.0 * strength` による強度非単調性**: 強度を上げると閾値も上昇するため、淡いぼけ線（黒 190、σ=1.5）の暗化が `strength=0.50` の `0.90` から `strength=1.00` で `0.45` へ半減する（黒 215 では `strength >= 0.75` で `0.000`）。
> 3. **完全暗側限定の原理的限界**: ステップエッジ（245→60、σ=1.0〜2.0）の明側裾が動かないため、10–90% 幅の縮小は 3.8〜7.0% に留まり、狭いカウンタ（「口」「田」「日」）内の曇りを締められない。

そのため本設計書では採用式を固定せず、**PBI-18 スパイク（PR #116 マージ後）** で次の候補を同一の権利明確な合成ぼけスイートで比較して確定する。

| 候補 | 内容 | 長所 | 短所 / 検証論点 | 位置づけ |
|---|---|---|---|---|
| `B0` | PBI-11 ベースライン（`--whiten --darken-ink`） | 実装済み・実測済み | 多スケールぼけ制御なし | 比較基準 |
| `C1` | **A2 修正版**: 多スケール暗側 valley（固定/ノイズ推定フロア、`local_min_3x3(y_d)` 廃止、厳密 `y_out <= luma`＋有界暗側飽和） | 白ハロー 0、紙地を明るくしない、カウンタを暗くしない | 明側裾・カウンタ曇り改善が限定的 | スパイク候補 |
| `C2` | **紙地上限付き非対称多スケール USM**: 暗側芯回復＋推定紙地背景 `bg` を上限とした明側裾引き締め | 紙地超えの白ハローを出さずに 10–90% 幅とカウンタ曇りを改善可能 | ノイズ・裏写り・小凡例の悪化抑制閾値を校正要 | スパイク候補 |
| `C3` | **有界 1〜2 反復の正則化 Richardson-Lucy / ショック補助鋭化** | 一様ぼけの回復力が高い | リンギング・二重線・ノイズ増幅・速度低下 | 参照ベースライン |

### 4.3 処理パイプライン・互換性・必須配線

**前提**: **PR #116（PBI-11、`fix/ink-readability-thin-strokes`）を先に `main` へマージする**。PBI-11 はすでに暗側 3×3 USM・彩度ゲート・JPEG Q92 を実装しているため、未マージ状態での実装は二重 3×3 USM と大規模コンフリクトを招く。

Layer2 のラスタライズ後（既存の `apply_layer2_pages`）に、PBI-18 で確定した統合方針（単一パス統合、またはゲイン減衰・役割分離）に従って組み込む。

- `CleanOptions` に追加:
  - `pub enhance_text: bool`（既定 `false`）
  - `pub enhance_strength: f64`（既定 `0.5`、`0.0..=1.0` の有限値のみ許可）
- **`--enhance-text --enhance-strength 0.0` の無劣化互換（`I1`）**:
  - `page_needs_layer2_without_dewarp` と `is_layer2_enabled` には **`self.enhance_text && self.enhance_strength > 0.0`** を追加する。
  - これにより、`--enhance-text --enhance-strength 0.0` 単独実行時は Layer 2 自体をスキップして元画像 XObject のバイト列（SHA-256）を完全不変に保つ。他の Layer 2 オプション併用時は RGB バッファ処理が厳密 no-op になる。
- `CleanOptions::validate` で範囲・有限値検証、網羅 `fingerprint()`（`OcrOptions` とは独立）に `enhance_text` / `enhance_strength` を追加。
- **PBI-15 で漏れなく更新すべき配線箇所**:
  1. `src/clean/enhance.rs:383-393`: `protection` 生成条件を `clean.protect_figures && (clean.whiten || clean.darken_ink || (clean.enhance_text && clean.enhance_strength > 0.0))` に拡張する（単独 `--enhance-text` でも既定 ON の図版保護が効くようにする）。
  2. `src/cli.rs:250`: `--no-protect-figures` のヘルプ文言に `--enhance-text`（text enhancement）を含める。
  3. `gui/dist/clean_controls.js:456-458`: `isFigureProtectionControlEnabled(clean)` に `|| (clean?.enhanceText && clean?.enhanceStrength > 0)` を反映する。同 `cleanOptionsToCliArgs`（L461–495）と `gui/dist/app.js:485-489` の「変更あり」判定にも追加する。
  4. `src/preview.rs`（PBI-14 実装時）: `pre_layer2_comparison_options` で `clean.enhance_text = false` を明示的に OFF にする（将来の追加漏れ防止のため `CleanOptions` 網羅 destructuring を推奨）。
  5. `CleanPageDto` / `--dry-run --format json`: 既存 JSON スキーマを不変に維持する（MVP では新規キーを追加しない）。
- `--whiten` / `--darken-ink` / `--enhance-text` 併用時は二重 3×3 USM にならないよう、PBI-18 で確定した単一パス統合またはゲイン調整を適用し、再レンダリング・再ラスタライズを増やさない。
- `--clean-mode mono` の場合は Sauvola 二値化の前に適用する。

### 4.4 確定アルゴリズムが満たすべき数理的不変条件

PBI-18 スパイクで採用される最終数式（`C1` / `C2` 等）は、少なくとも次の不変条件をすべて満たすこと。

1. **早期 no-op**: `width == 0 || height == 0 || rgb.len() < width * height * 3 || strength <= 0.0` で厳密恒等。
2. **強度の単調性**: `strength ∈ {0.0, 0.25, 0.5, 0.75, 1.0}` に対し、対象となるぼけ細線・淡文字のエッジ改善が逆転・減衰しないこと（ノイズフロアは強度に比例させず、固定値または局所ノイズ推定を使う）。
3. **細線ぼけの芯暗化**: `local_min_3x3(y_d)` のような芯潰しクランプを使わず、1〜2px ぼけ線の芯濃度とエッジ勾配・10–90% 幅が改善すること。
4. **紙地超え白ハロー禁止**: 採用方式が `C1`（暗側限定）でも `C2`（紙地上限付き非対称）でも、推定紙地背景 `bg`（または平坦紙値）を超える白ハローを生成しないこと。
5. **ノイズ制御とカウンタ保護**: 固定/ノイズ推定フロアとソフト閾値で平坦紙ノイズの悪化を抑え、「口」「田」「日」の内側カウンタを潰さないこと。
6. **彩度ゲート・保護マップ**: PBI-11 の `chroma_ink_weight` を共有して高彩度小凡例への影響を抑え、保護マップがある場合は W1 ブレンド `orig * p + target * (1 - p)` で `p = 1` 厳密恒等とする。
7. **色相保持・数値安全性**: `luma < 1e-6` のゼロ除算ガード、無彩色入力（`r == g && g == b`）の 3 チャンネル厳密一致、非有限・巨大サイズでの panic なし。
8. **決定論性・計算量・メモリ**: 乱数・時刻・環境依存なし。計算量 O(W×H)、同時確保 `f32` バッファは **`<= 3` 本**（バッファ再利用）。

### 4.5 CLI / GUI / プレビュー契約

- CLI:
  - `--enhance-text`: オプトインの文字明瞭化（ぼけ・低コントラスト向け）。既定 `false`
  - `--enhance-strength <FLOAT>`: 強さ `0.0..=1.0`、既定 `0.5`（`--enhance-text` 未指定時の値は出力不変）
  - ヘルプ・README オプション表・`--dry-run` 互換性（既存 JSON キー不変。必要な場合のみ追加キーをオプトイン時限定）
- GUI:
  - 「スキャン清書」詳細設定に「ぼやけた文字を読みやすくする」チェックボックスと強度スライダーを追加する
  - `GuiCleanOptions` に `enhanceText: bool` / `enhanceStrength: f64` を追加し、既存設定 JSON では `false` / `0.5` を後方互換補完する
  - 清書変更時は既存プレビュー更新フローに従う（PBI-14 の比較モード実装後は比較モードへ自動切替、未実装時は After プレビューへ）
  - `Before / 比較 / After` の比較（PBI-14）と併用すると、`--enhance-text` の効果が同一形状・同一位置で確認できる
- ページ別 override は追加しない（全ページ共通の清書設定として提供し、既存の `--no-clean-pages` / `--clean-mode-pages P:off` でページ除外可能）。
- ドキュメント: README、CLI ヘルプ、docs/cli.html / en/cli.html のオプション表（`tests/guards/cli_help_parity.rs` / `docs_site.rs` 対応）、docs/guide.html / en/guide.html、CHANGELOG.md を更新する。

### 4.6 テスト戦略（PBI-15）

- **単体テスト（`src/clean/enhance.rs`）**:
  - `enhance_text_curve` 相当のピクセル関数: 強度 0 恒等、無彩色厳密一致、`luma < 1e-6` ゼロ除算なし、影響が `luma` を明るくしない（暗側のみ）、局所近傍 min/max クランプ、保護マップ `p=1` 恒等
  - `CleanOptions` バリデーション（範囲外・NaN 拒否）、指紋計算に `enhance_text` / `enhance_strength` が入ること
- **統合テスト（`tests/integration/clean_text_enhance.rs` 新規＋既存回帰）**:
  - 非著作権の合成 PDF（OFL テストフォントまたは図形パターン）に決定論的な箱/ガウスぼけ、退色、照明ムラ、決定論的ノイズ、暖色紙、薄い裏写り、赤文字、淡灰図版 `[202,238]`、高輝度黄色 `[245,220,40]`、小さなカラー凡例（14×14px 青/橙/緑）、モノクロ写真/網点風テクスチャ、「口」「田」「日」カウンタ形状を入れる
  - ぼけ文字領域のエッジコントラスト／勾配強度が `--enhance-text` ありで明確に改善し（例: ぼけエッジの 10–90% 幅が一定以上縮小、または境界勾配平均が改善）、紙地より明るい画素の増加が 0 または +1 以内（白ハローなし）
  - 平坦紙の輝度平均・ノイズ標準偏差が悪化しない（ノイズ std の増加 ≤ 5% 程度）、紙地は元の値 ±2 以内
  - 「口」「田」「日」の内側背景（カウンタ）の面積・明るさが保持される（例: 内側画素の暗化 2 階調以内、面積保持 95% 以上）
  - 小さなカラー凡例の色相ズレ ≤ 5°・明度/彩度比 ≥ 0.7、写真・淡灰図版の平均輝度差 ≤ 5、黄色の彩度保持、暖色紙上の裏写り保持（既存 PBI-08/11 の基準と整合）
  - `--whiten` / `--darken-ink` / `--clean-mode mono` / `--clean`（Layer1）/ `--dewarp` との組み合わせで順序・結果が破綻しない
  - 「OCR 前処理」の主張は、PBI-18 で合成ぼけ日本語ページの `orono-tiny` CER/WER 非悪化（または改善）が確認できた場合のみ維持する。未検証・悪化時は「視覚・印刷可読性向上」にスコープを限定する。
  - 既存の清書テスト群（PBI-04/08/11 系、Layer2、写真保護、デスペックル）および単独 `--enhance-text` 保護・強度単調性・二重 USM 併用テストが回帰なく緑
  - **性能・メモリの検証分離**: `Cargo.toml:61-67` の `[profile.dev]` ではワークスペースクレート `pdfukei` が **`opt-level = 0`** のため、`make ci` にミリ秒単位の実行時間上限アサーションを入れない。処理時間は `--release` ビルドで計測して記録し、`make ci` では決定論性・画質・同時 `f32` バッファ本数有界性のみを検証する
- **CLI / GUI テスト**:
  - `src/cli.rs`: `--enhance-text` / `--enhance-strength` の既定値・範囲外拒否・ヘルプ、`--no-protect-figures` ヘルプ同期、`should_panic` なし
  - `gui/src-tauri/src/main.rs`: `GuiCleanOptions` デシリアライズ補完、コア変換パリティ、エラー日本語化
  - `gui/tests/settings.test.mjs` / `clean_controls.test.mjs`: 旧設定 JSON 補完、UI スライダー連動、`isFigureProtectionControlEnabled`・`cleanOptionsToCliArgs`・`cleanPreviewSignature` への反映
  - `tests/guards/cli_help_parity.rs` / `docs_site.rs`: README/docs のオプション整合
  - `RUSTC_WRAPPER="" make ci` 全緑（可能なら `make e2e-app`）

### 4.7 性能・メモリ要件

- O(W×H)。分離可能な箱平均（行 prefix sum＋縦スライディング）を中心に、追加 O(W×H) パスは最小限に抑える。
- **解像度別の `f32` バッファ 1 本あたり容量**:
  - 150 DPI 片面（`1240×1754`）: **約 8.7 MB/本**
  - 既定 300 DPI 片面（`2480×3508`、`src/clean/mod.rs:217`）: **約 34.8 MB/本**（3 本で約 104 MB）
  - 4200px 上限（`4200×2970`、`src/clean/enhance.rs:36`）: **約 50.0 MB/本**（3 本で約 150 MB）
- `luma`, `y_d`, `mean_small`, `mean_large` を同時に 4 本確保すると上限時 ~200 MB になるため、最終パスで `luma` を RGB から再計算する・`mean` 領域を再利用する等で **同時 `f32` バッファ `<= 3` 本**に収める。
- 既存の 1 パス レンダリング・保護マップ推定・単一エンコードを維持し、追加のラスタライズや PDF 再走査を発生させない。

### 4.8 互換性・落とし穴

- `enhance_text == false`、および単独 `--enhance-text --enhance-strength 0.0` は Layer 2 自体をスキップし、元画像 XObject のバイト列が不変であること（`I1`）。他 Layer 2 併用時の `enhance_strength == 0.0` は RGB パス厳密 no-op。
- `--whiten` 単独（`--enhance-text` なし）の既存 `soft_tone_curve` 挙動、`--darken-ink` 単独・PBI-11 統合パスの既存挙動、`--clean-mode mono` の CCITT 出力を壊さない。
- `--clean-mode mono` では `--enhance-text` が二値化前の RGB に作用するため、二値化マスクの微細な変化（孤立点・句読点）を合成テストで確認する。
- 保護マップ生成条件（`src/clean/enhance.rs:383-393`）および GUI 保護トグル条件（`gui/dist/clean_controls.js:456-458`）の更新を忘れると、単独 `--enhance-text` で保護が無音で無効化される。`--no-protect-figures` 時の挙動上限もテストする。
- **PR #116（PBI-11）を先にマージ**してから PBI-18 / PBI-15 に着手し、二重 3×3 USM とコンフリクトを回避する。
- `CleanOptions` の全構造体リテラル・指紋・GUI DTO・PBI-14 の `pre_layer2_comparison_options` を網羅的に更新する（exhaustive destructuring 推奨）。

---

## 5. 学習ベース復元・超解像（PBI-16: 評価スパイク）

### 5.1 目的
強いぼけ・低解像度スキャンに対して、文書特化の学習復元/超解像が安全に追加価値を出せるか、または見送るべきかを定量的に判断する。**この PBI では製品機能を実装しない。**

### 5.2 候補と評価軸（Phase 1 早期棄却ゲート）
- 既存の純 Rust 推論依存は **`orono-tiny = "=0.2.6"` と `pure-onnx-ocr = "0.3.2"` の両方が `tract-onnx 0.23.11` に依存**している（`Cargo.lock`）。`ort` / `onnxruntime` 等のネイティブランタイムは既定ビルド禁止（`tests/guards/architecture_guard.rs`）。
- 現代の文書復元モデル（NAFNet / SwinIR / Real-ESRGAN 等）は `tract-onnx` 未対応オペレータや過大な CPU 推論時間になりやすいため、精度評価に進む前に次の **Phase 1 早期棄却ゲート** を通す:
  1. **ライセンス・学習データ権利**: 重みと学習データの両方が Apache-2.0 / MIT / BSD 等の商用可・再配布可ライセンスであること（CC-BY-NC・研究専用・権利不明は即 no-go）。
  2. **`tract-onnx` 互換性**: 純 Rust `tract-onnx`（`ort` 非使用）で ONNX ロード・CPU 推論できること。
  3. **CPU 速度・メモリ上限**: `--release` 計測で 150 DPI 片面あたり上限目安（例: `2〜3 秒/頁` 以内）と実用メモリ内に収まること。
- 評価データは合成劣化（ぼけ・低解像度・JPEG 圧縮・ノイズ・照明ムラ）＋自前生成/権利明確なページのみを使い、外部の過去問 PDF・抽出画像はコミットしない。
- Phase 2 評価指標: 人間の可読性、OCR の CER/WER、CJK 画数/濁点/句読点/ルビのトポロジー保持（カウンタ面積、ストローク本数、誤字形率）、ハルシネーション発生率上限（PBI-15 比の明確な優位性と文字化け/濁点欠落率）、紙地・写真・カラーの保持、モデルサイズ・SHA-256 固定可否。
- ゲート未達またはハルシネーションが許容基準を超える場合は**不採用（no-go）**とし、その結果を文書化する。

### 5.3 採用時の制約（将来実装する場合）
- 既定 OFF の実験的（experimental）オプションとして追加し、同じページ内の文字を捏造しないことを明示する。原本保持（元画像・元PDFは非破壊）を必須とする。
- モデルは初回のみ固定 URL＋SHA-256 検証で取得（オフライン環境では明示エラー／ローカルパス指定）、ネットワーク呼び出しは既存の allowed なモデル取得経路のみ。
- 既存の保護マップ・彩度ゲート・無劣化既定を破らない。PBI-15 と二重適用する場合の順序・強度上限を定める。

---

## 6. OCR ベース可読化（PBI-17: 評価・方針決定スパイク）

### 6.1 既存との差分と評価優先順位
- 透明テキスト OCR（`--ocr`）は既に main にある。`--dry-run --format json` が `lines`（`text`, `confidence`, `vertical`, `quad`, `polygon`）を出力済み（`src/ocr/mod.rs:159-185`）。
- 同一ページ可視再描画（D1）は PBI-13 / PR #117（`feat/ocr-retypeset-experimental`、未マージ）で実験的に実装済み（PR #117 は PBI-17 の no-go 判定を受けてクローズ済み）。
- 本 PBI は重複実装を避け、次の優先順で評価する:
  1. **(a) 最有力: 既存 OCR 結果からの構造化 Markdown / HTML sidecar 出力** — 原本 PDF 完全非破壊・モデル追加不要で、閲覧・検索・LLM 入力の即効性が高い。
  2. **(b) 既存 PBI-13（PR #117）の品質・安全性監査** — 査読で特定済みの 5 点（縦書き `vert` GSUB 未置換 `retypeset.rs:483-501`、横書き非均等伸縮 `sx != sy` `retypeset.rs:502-529`、出力全ページの再ラスタライズ `retypeset.rs:631`、ベクターパス展開による容量膨張、前段コンテンツストリームの CTM 隔離 `retypeset.rs:535-560`）と誤認識固定化リスクを実測・評価する。
  3. **(c) 低優先: MRC（高精細背景＋前景マスク＋前景カラー）** — 純 Rust での高品質実装コストとマスク境界での字形欠損リスクが大きいため、(a)(b) で明確な不足が残る場合のみ検討する。
- 図表・数式・段組・ルビ・誤認識の扱いを評価し、レイアウト復元が危険なページは元画像保持／フォールバックする方針を定める。

### 6.2 評価指標と制約
- 読み順・段落・縦書き/横書き・ルビ・図表キャプションの再現度、OCR CER/WER、人間の可読性、元PDF非破壊、オフライン動作、処理時間、誤認識の可視化。
- 出力は元PDFを破壊しない sidecar 形式または明示的 experimental モードを基本とし、元画像を証跡として保持する。
- 採用方式が決まった後に、独立した垂直スライス PBI（実装用）へ分割する。

---

## 7. 全体のロードマップとガードレール（設計時点の計画・完了状況は冒頭参照）

1. **PR #116（PBI-11）を `main` にマージ**（完了済み `e690312`）。
2. **PBI-14（比較スライダー）と PBI-19（PBI 衛生・台帳同期）を並行整備**（PBI-19 完了。PBI-14 は main に復活し、実装は `pdfukei` 0.10.0 以降へ延期）。
3. **PBI-18（古典的ぼけ改善スパイク）を実施**（完了）し、初稿 A2 の欠陥を解消した確定数式・定数・PBI-11 共存方針・`orono-tiny` CER 非悪化・`--release` 速度/メモリを確定する。
4. **PBI-15（古典的・決定論的可読化）を実装**（完了 `f567015`）。保護マップ条件・GUI 保護トグル・単独強度 0 パススルーを配線し、`make ci`（＋`make e2e-app`）全緑にする。
5. **PBI-17（OCR ベース可読化スパイク）** を実施（完了、構造化 Markdown/HTML sidecar が go）し、PBI-13 は no-go、MRC は保留と判定。後続 **PBI-20 `--ocr-sidecar`** を実装（完了 `49dcad0`・PR #118）。
6. **PBI-16（学習ベース復元・超解像スパイク、Phase 1 no-go）** を実施（完了）。学習ベース研究開発は独立リポジトリ `doc-restoration-rs` の PBI-21〜33 へ移管し、`pdfukei` 統合 PBI-26 は `pdfukei` 0.10.0 以降とする。
7. いずれの段階でも既定の無劣化分割（`I1`）、純Rust（`I3`）、ゼロビルド GUI（`I4`）、CLI/GUI コア共有（`I5`）、CLI-first（`I6`）、ネットワーク境界（`I7`）を破らない。外部の過去問 PDF・抽出画像・権利不明モデルはコミットしない。

## 8. 検証コマンド（実装時）

```bash
# PBI-15 実装後（RUSTC_WRAPPER はサンドボックス環境に応じて前置）
RUSTC_WRAPPER="" make ci
# GUI バンドル確認（環境が許す場合）
make e2e-app
```

- 追加テストは `RUSTC_WRAPPER="" cargo test ...` で個別確認してから `make ci` 全体を通す。
- 性能測定はリリースビルド相当または既存のベンチ/テスト環境で、追加パスの処理時間とピークメモリを記録する。
