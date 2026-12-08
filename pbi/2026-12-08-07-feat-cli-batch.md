# PBI: batch複数ファイル処理のCLI対応（GUI process_batch 相当の露出）

> **ステータス**: 実装済み（`feat/cli-batch`）。検証: `make check`・`cargo test --workspace`・e2e-cli 全 green（`make e2e-gui` はPRマージ前に確認）。アーカイブは台帳運用に従い後続でバッチ処理。

## ユーザーストーリー
LLMエージェント（および人間CLI利用者）として、複数PDFを1回のCLI操作で処理したい、なぜなら batch 処理はGUI（`process_batch`）にしかなく、CLI/AIから使えない逆転があるから

## ビジネス価値
- GUI必須の作業がCLIで完結し、AI操作・バッチ運用・CI組込みが可能になる
- 測定方法: 複数入力→個別出力＋サマリ（成功/失敗件数・件別結果）がCLIから機械可読で得られること

## BDD受け入れシナリオ

```gherkin
Scenario: 複数ファイルを一括処理できる
  Given 2件の有効なPDFが存在する
  When batch 形式でCLI実行する（複数INPUTまたは入力ディレクトリ指定＋出力ディレクトリ指定）
  Then 2件とも出力され、サマリに succeeded=2/failed=0 が機械可読で含まれる

Scenario: 不良ファイルが混ざっても他は継続する
  Given 1件の有効PDFと1件の破損PDFが存在する
  When batch 形式でCLI実行する
  Then 有効分は出力され、サマリに succeeded=1/failed=1 と件別エラーが含まれ、終了コード方針どおりに終わる
```

## 受け入れ基準
- [ ] 複数入力の指定方式が確定している（複数位置引数 または 入力ディレクトリ＋出力ディレクトリ。後方互換を壊さない方式）
- [ ] 1件失敗しても他件を継続し、件別結果（入力/出力/成否/ページ数/エラー）を返す
- [ ] サマリが `--format json` で機械可読（GUIの `BatchResponse` と項目対応）
- [ ] PBI-06の上書きガードと整合（batch 時の既存出力・同名衝突の扱いが定義済み）
- [ ] `README.md` + `tests/cli_help_parity.rs` が通る
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 2件正常→サマリ検証・出力2件検証
- 正常＋破損混在→継続・件別エラー・終了コード検証

### 統合テスト
- CLIサマリとGUI `BatchResponse`/`FileProcessResult` の項目対応テスト

### 単体テスト
- 出力先解決（`default_output_path` / 出力ディレクトリ解決）のテスト
- 終了コード方針（全成功=0、一部失敗=非ゼロ等）のテスト

## 実装アプローチ
- **Outside-In**: E2Eテストから開始し、失敗を確認してから実装
- **Red-Green-Refactor**: TDDサイクルを各レイヤーで適用
- **リファクタリング**: グリーンになるたびに品質改善

## 見積もり
5 （要チームでの見積もり。方式設計を含む）

## 技術的考慮事項
- 依存関係: PBI-04（inspect+JSON）の後に着手推奨（サマリ形式を再利用）。PBI-05/06とは独立だが上書き方針は共有
- テスタビリティ: `tempfile` で入出力隔離。GUIの `resolve_batch_output_path`（`gui/.../main.rs:247`）と解決規則を一致させる
- 非機能要件: 逐次処理でよい（既存 `rayon` 並列は文書内並列に限定）。件数が多い場合のメモリは将来課題
- 方式の交渉点: (a) `pdfukei IN1 IN2 ... --output-dir D` (b) `--input-dir/--output-dir`。現行の単一 `INPUT` 位置引数との互換性を最優先に選ぶ

## 実装者向け注記

### 現状コードの確認
```bash
# CLIは単一INPUTのみのはず
grep -n "pub input\|pub output" src/cli.rs
# GUI batch の実績（件別継続・サマリの参考 구현）
grep -n "process_batch\|FileProcessResult\|BatchResponse" gui/src-tauri/src/main.rs | head -20
# 出力先解決の実績
grep -n "resolve_batch_output_path\|default_output_path" gui/src-tauri/src/main.rs src/cli.rs
```

既実装の可能性がある場合の結論（調査済み）: batch ロジックはGUIに既実装、CLIには未実装。本PBIはCLI露出であり、GUI実装の移植ではない（コア `split_pdf_file` の反復＋サマリ）。

### 実装手順
1. E2Eテスト（2件正常、混在継続）→失敗を確認
2. 統合テスト（サマリ項目対応）→失敗を確認
3. 単体テスト（出力先解決・終了コード）→失敗を確認
4. 方式確定（位置引数複数 vs input-dir）→CLI実装
5. `README.md` 更新→ `make ci`

### 落とし穴
- 単一 `INPUT` の後方互換を壊さない（1件指定は従来どおり動作）
- 出力同名衝突（異なる入力ディレクトリの同名ファイル等）の扱いを上書きガードと一体で定義
- `--format text` 時の人間可読サマリと `--format json` の両立。GUI進捗イベント (`pdfukei://progress`) のCLI相当は標準エラー行で代替可
- batch と `--inspect/--dry-run` の組合せ（検査のみ一括）も検討対象。含めるかは着手時に確定

## Definition of Done
- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（README + CHANGELOG）
