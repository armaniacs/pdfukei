# PBI: `src/detector/mod.rs` を設定・表示理由テーブル・並列判定へ分割する

> ステータス: **IMPLEMENTED（PR待ち / レビュー・アーカイブ待ち）**（2026-12-27 分割実装・全CI検証完了）

## ユーザーストーリー
検出アルゴリズムの保守担当として、`src/detector/mod.rs`（総 1,452 行 / 本番 1,202 行 / テスト 250 行）を、設定 enum と `FromStr`（`options.rs`）・`SplitDecision` 表示理由テーブル（`decision.rs`）・並列描画とページ判定エンジン（`analyze.rs`）へ分割したい、なぜなら既存の `direction.rs` / `grid.rs` / `image.rs` と並んで `mod.rs` だけが肥大化しており、CLI オプション定義・文言テーブル・判定ロジックの変更理由が混在しているから

## ビジネス価値
- オプション追加・理由文変更・判定アルゴリズム改修の変更ファイルをそれぞれ 1 モジュールに局所化できる
- 表示理由の単一テーブル（`decision.rs`）を `hayro` / `rayon` 非依存の純粋データ・変換モジュールとして分離し、可読性と保守性を高める
- 検出結果・ログ文言・並列判定・キャンセル挙動は完全に不変（測定方法: `decision_display_parity` / `architecture_guard` / `load_analyze_parity` / `detector` テストの全緑）

## 優先度
- 順位: 6 / 7（ラウンド台帳: [2026-12-27-00-backlog-graphify-structural-refactor.md](2026-12-27-00-backlog-graphify-structural-refactor.md)）
- RICE スコア: **2.40**（Reach=8 / Impact=1 / Confidence=0.90 / Effort=3.0 SP）
- 根拠: 本番 1,202 行で 114 nodes・557 edges を持つが、既存ガード（`decision_display_parity`）が手厚く安全に分割できる反面、緊急度・リスク低減は P0 群より低いため Batch 2
- 依存関係: なし（実行バッチ: **Batch 2**・08/10 と並列可）

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後も検出結果・理由文・ログ整形が完全一致する
  Given 見開き・縦長分割候補・白紙・表グリッドを含むテスト PDF 群
  When analyze_document_with_cancel および SplitDecision の表示関数を実行する
  Then 判定結果・分割位置・reason_code・reason_text・format_log 出力は全バリアントで分割前と 1 文字も変わらず一致する

Scenario: オプション解析と PageOverride 定義が判定エンジンなしで単独検証できる
  Given DirectionMode・PageOverride・SplitAxisMode・VerticalOrder の各文字列表現
  When options.rs の FromStr と as_code を単独で検証する
  Then 正常値は期待 enum へ変換され、不正値は従来どおりのエラーを返し、CLI の --*-pages フラグとの整合ガードも全緑になる

Scenario: rayon 並列判定の順序維持とキャンセル処理が不変である
  Given 複数ページの PDF とキャンセルフラグ
  When キャンセル未設定および設定済みで analyze_document_with_cancel を実行する
  Then 未設定時は決定的な入力ページ順の検出配列が返り、設定済み時は CleanCancelled エラーが返る
```

## 受け入れ基準
- [x] `src/detector/mod.rs` を既存の `direction.rs` / `grid.rs` / `image.rs` と並置する以下の構成へ分割する:
  - `src/detector/options.rs`: `BLANK_PAGE_STDDEV_THRESHOLD`, `DirectionMode`, `DetectedDirection`, `PageOverride`, `SplitAxisMode`, `VerticalOrder`, `DetectorConfig`（`FromStr` / `as_code` / `Default` 含む）
  - `src/detector/decision.rs`: `KeepReason`, `SplitReason`, `DropReason`, `HalfKeepReason`, `SplitDecision`（表示コード・理由文・ログ整形の単一テーブル）、`PageDetection`
  - `src/detector/analyze.rs`: `PageMetrics`, `is_portrait_split_candidate`, `transposed_to_top_bottom`, `DocumentAnalysis`, `OrientationVote`, `RegionBlankness`, `analyze_document`, `analyze_document_with_cancel`, `VisualRenderContext`, `blank_page_decision`, `analyze_spread_regions`, `analyze_single_page`, `refine_wide_page_decision`, `apply_manual_override`
  - `src/detector/mod.rs`: サブモジュール宣言と 100% 互換な `pub use` 再エクスポート
- [x] 3 か所に分散している `#[cfg(test)]` テストブロック（1203 / 1317 / 1422 行・計 7 件）を対応サブモジュール（または `tests.rs`）へ整理し、全件維持する
- [x] `tests/guards/decision_display_parity.rs` が 1 文字の変更もなく全緑である
- [x] `tests/guards/architecture_guard.rs::cli_flags_cover_every_page_override_action` と `tests/guards/load_analyze_parity.rs` が無変更で全緑である
- [x] `analyze_document_with_cancel` の `rayon` 並列実行・キャンセル時 `PdfukeiError::CleanCancelled` 返却・決定的ページ順序維持を崩さない
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の `tests/e2e/e2e_cli.rs` を通じて CLI の検出ログ・分割結果の挙動不変を確認する

### 統合テスト
- `tests/guards/decision_display_parity.rs`、`tests/guards/architecture_guard.rs`、`tests/guards/load_analyze_parity.rs`、`tests/integration/integration_test.rs` を変更なしで全緑維持する

### 単体テスト
- 既存の 3 テストブロック（`portrait_candidate_tests` 等・計 7 件）を対応モジュールへ移設して全件 green にする
- 必要であれば `options.rs` の `FromStr` / `as_code` ラウンドトリップ境界テストを補完する

## 実装アプローチ
- **Outside-In**: まず `decision_display_parity`・`architecture_guard`・`load_analyze_parity`・`--lib detector` をベースライン green にする
- **Red-Green-Refactor**: `mod.rs` の再エクスポート互換を維持したまま、依存のない下位から `options.rs` → `decision.rs` → `analyze.rs` の順に切り出す
- 縦スライス順:
  1. ベースライン確認（`--lib detector`・`decision_display_parity`・`architecture_guard`・`load_analyze_parity`）
  2. `options.rs` を切り出し、`mod.rs` から再エクスポート
  3. `decision.rs` を切り出し、`decision_display_parity` で 1 文字一致を確認
  4. `analyze.rs` とテストブロックを整理し、並列・キャンセル動作を確認
  5. `RUSTC_WRAPPER="" make ci` で全緑を確認

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。外部クレート・公開 API 変更なし
- テスタビリティ: `options.rs` と `decision.rs` は PDF レンダリング（`hayro`）や並列実行（`rayon`）に依存しない純粋モジュールになる
- 非機能要件: 検出精度・並列性能・メモリ使用量・出力文言の完全維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-27）
実行した確認:
```bash
git grep -n "^pub\|^fn \|^struct \|^enum \|^impl " src/detector/mod.rs
git grep -n "#\[cfg(test)\]" src/detector/mod.rs
```
確認結果:
- `src/detector/mod.rs` は総 1,452 行（本番 1,202 行 + テスト 250 行、`#[test]` 7 件）
- 既存サブモジュール: `direction.rs`、`grid.rs`、`image.rs`。`options.rs` / `decision.rs` / `analyze.rs` は未作成
- 本番内訳: 設定・enum（29〜248 行）、`PageMetrics`・判定補助・理由テーブル `SplitDecision`（249〜721 行、うち `impl SplitDecision` が 410〜680 行付近）、並列・単ページ解析（722〜1202 行）
- テストブロックは 1203 / 1317 / 1422 行の 3 か所に存在（末尾は `cancel_tests`）

### 実装手順
1. ベースライン確認: `cargo test -p pdfukei --lib detector`、`--test guards decision_display_parity`、`--test guards architecture_guard`、`--test guards load_analyze_parity`
2. `src/detector/options.rs` を作成し、設定定数・enum・`DetectorConfig` を移動する
3. `src/detector/decision.rs` を作成し、理由 enum・`SplitDecision` 表示テーブル・`PageDetection` を移動する
4. `src/detector/analyze.rs` を作成し、`PageMetrics`・`analyze_document*`・判定ヘルパーを移動し、3 テストブロックを対応モジュールへ整理する
5. `src/detector/mod.rs` から全公開・`pub(crate)` シンボルを再エクスポートし、`RUSTC_WRAPPER="" make ci` を実行する

### 落とし穴
- `tests/guards/decision_display_parity.rs` が全 `SplitDecision` バリアントの `format_log` / `reason_code` / `reason_text` の完全一致を検証しているため、文言・書式を 1 文字も変更しない
- `tests/guards/architecture_guard.rs::cli_flags_cover_every_page_override_action` があるため、`PageOverride` のバリアントや `as_code` を変えない
- `analyze_document_with_cancel` の `rayon` 並列処理後の順序維持と、早期キャンセル時の `PdfukeiError::CleanCancelled` 返却を変えない
- `src/ocr/render.rs:156` の `#[cfg(test)]` から `crate::detector::DirectionMode` が参照されているため、`mod.rs` での再エクスポートを漏らさない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たし、既存テストが変更なしで全緑
- [x] `cargo fmt --all -- --check` と `cargo clippy --workspace --all-targets -- -D warnings` が green
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（表示理由テーブル完全一致・CLI 整合・並列順序を確認）
- [ ] 完了後 `pbi/archive/` へアーカイブし、`pbi/2026-12-05-00-backlog.md` と `pbi/2026-12-27-00-backlog-graphify-structural-refactor.md` を更新する

## 実装結果メモ（2026-12-27）
- `src/detector/mod.rs`（25 行）を再エクスポート専用の薄いファサードへ縮小し、`options.rs`（298 行）・`decision.rs`（381 行）・`analyze.rs`（856 行）へ分割した（`options.rs` と `decision.rs` は `hayro` / `rayon` 非依存）。
- 既存 3 テストブロック（計 7 件）を `analyze.rs` へ移設し、`options.rs` へ `FromStr` / `as_code` ラウンドトリップ境界テスト 4 件を追加した。
- 検証: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`（exit 0: `node --test` 240/240・Python unittest 20/20）、`cargo test --workspace -- --quiet`（exit 0: lib 447 / bin 2 / e2e 77 / guards 45 / integration 159 / gui 67 / doctests 9）。
- `pbi/archive/` への移動および台帳更新は Coordinator 側の Post-Wave Sync で実施する。
