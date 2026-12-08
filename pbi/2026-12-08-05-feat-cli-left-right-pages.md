# PBI: --left-pages / --right-pages 追加（CLIとコア5種の parity 回復）

> **ステータス**: 実装済み（`feat/cli-left-right-pages`）。検証: `make check`・`cargo test --workspace`・e2e-cli 全 green（`make e2e-gui` はPRマージ前に確認）。アーカイブは台帳運用に従い後続でバッチ処理。

## ユーザーストーリー
LLMエージェント（および人間CLI利用者）として、左右片面のみ残す指定をCLIから行いたい、なぜならコア（`PageOverride` 5種）とGUIは対応済みなのにCLIだけ3種（keep/split/drop）で、AIが制御できない操作がある逆転を解消するためだから

## ビジネス価値
- GUIでできることがCLIでもできる状態に戻り（CLIファースト）、AI操作面に死角がなくなる
- 測定方法: `PageOverride::as_code()` の全5コード（split/keep/left/right/drop）がCLIフラグ経由で到達可能になること

## BDD受け入れシナリオ

```gherkin
Scenario: 左半分のみ残す指定ができる
  Given 右半分が白紙の見開きPDFが存在する
  When pdfukei INPUT -o OUT --right-pages 2 のような指定で実行する（※旗名は仮、left/right いずれか）
  Then 2ページ目は左半分のみの1ページとして出力され、inspect の action が left になる

Scenario: 競合指定はエラーになる
  Given 任意のPDFが存在する
  When 同一ページを --keep-pages と --left-pages の両方に指定する
  Then ConflictingPageOverride として非ゼロ終了し、出力ファイルは作成されない
```

## 受け入れ基準
- [ ] `--left-pages` / `--right-pages`（旗名は交渉可能）が `PageOverride::ForceLeftOnly/ForceRightOnly` に正しく写像される
- [ ] 既存の競合検出（`cli.rs` の `ConflictingPageOverride`）が5種すべてに適用される
- [ ] `0` 指定は `ZeroPageNumber` エラーになる（既存3種と同等）
- [ ] `README.md` + `tests/cli_help_parity.rs` が通る
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- フィクスチャPDFへの left/right 指定実行→出力ページ数・CropBox の検証

### 統合テスト
- CLIフラグ集合 ⊇ `PageOverride::as_code()` 全5コードの parity テスト（`architecture_guard.rs` に追加）

### 単体テスト
- `page_overrides()` の写像テスト（left/right 正常系）
- 競合（keep×left、split×right 等）と `0` ページの異常系テスト

## 実装アプローチ
- **Outside-In**: E2Eテストから開始し、失敗を確認してから実装
- **Red-Green-Refactor**: TDDサイクルを各レイヤーで適用
- **リファクタリング**: グリーンになるたびに品質改善

## 見積もり
2 （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-04（inspect+JSON）と独立に着手可能。ただしJSON出力に left/right が出る点で連携する
- テスタビリティ: `src/cli.rs:112-133` の `page_overrides()` の groups 配列に2要素足すだけの小差分
- 非機能要件: 既存の決定論的分割ロジック（`splitter.rs` の `KeepLeftOnly/KeepRightOnly`）を流用し、新規判定は書かない

## 実装者向け注記

### 現状コードの確認
```bash
# CLI側（3種のみのはず）
grep -n "keep-pages\|split-pages\|drop-pages\|left-pages\|right-pages" src/cli.rs
# コア側（5種あり）
grep -n "ForceSplit\|ForceKeep\|ForceLeftOnly\|ForceRightOnly\|ForceDrop" src/detector/mod.rs
# GUI側（5種対応済みのはず）
grep -n '"split"\|"keep"\|"left"\|"right"\|"drop"' gui/dist/app.js | head
```

既実装の可能性がある場合の結論（調査済み）: コア判定・GUI操作は既実装。本PBIはCLI露出のみ。

### 実装手順
1. E2Eテスト（left/right 指定の出力検証）→失敗を確認
2. parity テスト（CLI旗 ⊇ 5コード）→失敗を確認
3. 単体テスト（写像・競合・ゼロ）→失敗を確認
4. `src/cli.rs` の groups に `--left-pages` / `--right-pages` を追加
5. `README.md` 更新→ `make ci`

### 落とし穴
- 旗名（`--left-pages` 等）は仮。既存命名（keep/split/drop-pages）と揃えること
- GUIの `file_overrides` と意味を一致させる（left=左残し=右削除）。逆の解釈をしないようE2Eで実物確認
- `--direction rtl` との相互作用は既存ロジックに委ね、新分岐を作らない

## Definition of Done
- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（README + CHANGELOG）
