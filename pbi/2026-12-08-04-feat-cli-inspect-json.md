# PBI: CLI inspect露出 + --format json（read-only dry-run）

> **ステータス**: 実装済み（`feat/cli-inspect-json`）。検証: `make check`・`cargo test --workspace`・`make e2e` green。アーカイブは台帳運用に従い後続でバッチ処理。

## ユーザーストーリー
LLMエージェント（および人間CLI利用者）として、書き込み前にページ判定結果を機械可読形式で確認したい、なぜなら無承認の破壊的実行を防ぎ、inspect→承認→split のHITLをCLI上で成立させるためだから

## ビジネス価値
- AIがCLIを制御する際の「書く前の確認」が可能になり、誤分割・誤削除の実行リスクを下げる
- 測定方法: `inspect --format json` の出力JSONが `preview::PageInspection` の全主要フィールド（`action/reason_code/auto_action/manual_override`）を含み、`jq` で機械検証できること

## BDD受け入れシナリオ

```gherkin
Scenario: JSON形式で非破壊検査できる
  Given 見開き混在のスキャンPDFが存在する
  When pdfukei inspect INPUT --format json を実行する
  Then 終了コードは0で、ファイルは一切作成・変更されず、標準出力は input_pages/pages[].reason_code/pages[].action を含む有効なJSONである

Scenario: 不正な引数は非ゼロ終了する
  Given 任意のPDFが存在する
  When pdfukei inspect INPUT --ratio 0 を実行する
  Then 終了コードは非ゼロで、標準エラーに人が読める理由が出て、ファイルは作成されない
```

## 受け入れ基準
- [ ] `inspect` 経路で出力PDFが一切作成されない（read-only）
- [ ] `--format json` 出力が `PageInspection` の主要フィールド（`page_number/aspect_ratio/action/auto_action/reason_code/reason_text/whole_page_blank/left_half_blank/right_half_blank/manual_override` + 文書レベルの `input_pages/split_count/dropped_count/output_pages/detected_direction/effective_rtl/direction_reason`）を含む
- [ ] `--format` 未指定時は従来の人間可読ログと後方互換
- [ ] `README.md` オプション表に新フラグ記載（`tests/cli_help_parity.rs` が通る）
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- フィクスチャPDFに対する `inspect --format json` 実行→終了コード0→`jq` によるキー存在検証→出力ファイル非存在検証

### 統合テスト
- CLIのJSON出力キー集合と `preview::inspect_pdf_bytes` の戻り値フィールドの対応テスト（欠落検出）

### 単体テスト
- JSONシリアライズ（`reason_code`/`action` コード値の安定性）
- 不正引数（`--ratio 0`、`--overlap 0.5`、`--gutter-threshold -1`）のバリデーションエラー

## 実装アプローチ
- **Outside-In**: E2Eテスト（失敗）→統合テスト（失敗）→単体テスト（失敗）→実装→グリーン→リファクタリング
- **Red-Green-Refactor**: TDDサイクルを各レイヤーで適用
- **リファクタリング**: グリーンになるたびに品質改善

## 見積もり
3 （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`src/preview.rs` の既存 `inspect_pdf_file/inspect_pdf_bytes` を再利用）
- テスタビリティ: フィクスチャPDFは `tests/` の既存生成ヘルパーを流用
- 非機能要件: read-only（検査経路で `split_pdf_file` を呼ばない、標準出力以外への書込なし）
- 後方互換: 現行 `pdfukei <INPUT>` 形式を壊さないこと（サブコマンド化は破壊的変更のため旗方式 `--inspect/--dry-run` または `inspect` 互換のいずれかを交渉可能とする）

## 実装者向け注記

### 現状コードの確認
着手前に必ず実行し、既実装の有無を再確認すること（2026-12-08時点でCLI露出なしを確認済み）。

```bash
# CLI側の inspect / format の有無
grep -rn "inspect\|--format\|dry-run\|dry_run" src/cli.rs src/main.rs
# コア側の再利用対象
grep -rn "pub fn inspect_pdf" src/preview.rs
# GUI側の対応実績（参考実装）
grep -n "inspect_pdf_file" gui/src-tauri/src/main.rs | head
```

既実装の可能性がある場合の結論（調査済み）: 検査ロジック自体はコア+GUIに既実装。本PBIは「CLIへの露出」が作業であり、新規判定ロジックの実装ではない。

### 実装手順
1. E2Eテストを書く（`tests/e2e_cli.rs` に追加）→失敗を確認
2. 統合テスト（JSONキー対応）を書く→失敗を確認
3. 単体テスト（シリアライズ・バリデーション）を書く→失敗を確認
4. `src/cli.rs` に検査用フラグ、`src/main.rs` に検査分岐を実装（`preview::inspect_pdf_file` 再利用）
5. `README.md` オプション表を更新→ `make ci` で全通

### 落とし穴
- clapへのサブコマンド追加は `pdfukei <INPUT>` の既存呼び出しを壊す。旗方式（例: `--dry-run --format json`）を優先し、形の最終決定はレビューで交渉可能
- `--quiet` と併用時は根拠ログが消える。LLM経由運用では `quiet` 禁止の方針（監査レポート参照）と整合させる
- GUIの `InspectResponse` とキー名を揃える（`camelCase` ではなくCLI既定に合わせる場合は対応表をREADMEに残す）

## Definition of Done
- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（README + CHANGELOG）
