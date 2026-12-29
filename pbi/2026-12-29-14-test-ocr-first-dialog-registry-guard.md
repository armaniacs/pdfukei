# PBI: OCR 初回エンジン選択ダイアログの radio 値集合 ≡ `registry()` 一致 guard を追加する

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
OCR エンジンを新規追加する開発者として、初回起動時のエンジン選択ダイアログに新エンジンが漏れたことを guard テストで検知したい、なぜなら現在は設定の dropdown は自動追従するのに初回ダイアログだけ静的に取りこぼされ、既存テストはすべて通ってしまうから

## 優先度
- 台帳: PBI 14（RICE 0.5: R1 I0.5 C1.0 E1 / 出所: 拡張性レビュー テーマ4）
- 依存関係: なし（バッチ B4・guard テストの追加のみ）
- 分類: test（実行時コード変更禁止）

## 背景（レビュー確定事項・2026-12-29 実測）
- OCR エンジン追加の中核コストは registry 設計で 2 箇所（`EngineDescriptor` の DESCRIPTOR 定義＋`registry()` 追記・`src/ocr/engine.rs:21-39`）に収まっており、GUI のエンジン dropdown も動的（`list_ocr_engines`、`gui/dist/ocr_ai_controller.js:78-83`）で自動追従する。これは本リポジトリで最も良い拡張点の一つ
- ただし**初回起動時のエンジン選択ダイアログだけが registry の外**にある: `gui/dist/index.html:731-760` が orono-tiny / pp-ocrv6 の radio・日本語説明・モデルサイズ（約22MB / 約31MB・約139MB）をハードコードしている
- 新エンジンを追加すると、設定の dropdown は自動追従するのに初回ダイアログだけ出現せず、追加者は HTML 手修正と説明文の管理を強いられる（選択肢の SSOT が存在しない）
- `EngineDescriptor` には説明用フィールドがなく、`format_engine_list`（`src/ocr/engine.rs:112-130`）の出力とも語彙が別管理
- 本 PBI は**最小構成（test 型）**: HTML は現状維持し、guard テストの追加のみ行う。`EngineDescriptor` に `description` を追加して初期化時に registry から radio を生成する構造化は**行わない**（現行 HTML と同一マークアップ・同一文言を byte-identical に生成する等価確認コストが guard の価値を上回るため）。将来の再検討トリガーとしてラウンド台帳の積み残しに記録する

## ビジネス価値
- 新 OCR エンジン追加時に「初回ダイアログの取りこぼし」が guard の失敗で気づけるようになる（測定方法: registry 側にのみダミー id を加えた負の検証で guard が落ちること）
- 初回ダイアログと registry の不一致が、ユーザーが実際に新エンジンを使い始めた時点ではなくレビュー時点で発覚する（測定方法: guard が `make ci` スイートに組み込まれ、不一致時に必ず失敗すること）

## BDD受け入れシナリオ

```gherkin
Scenario: 初回ダイアログの radio 値集合が registry と一致する
  Given gui/dist/index.html の ocr-engine-dialog に name="ocr-engine-choice" の radio がある
  When radio の value 集合を抽出し registry() の id 集合と比較する
  Then 両集合が一致する（現行は orono-tiny と pp-ocrv6）

Scenario: registry への新エンジン追加で初回ダイアログが未追記だと guard が落ちる
  Given registry の id 集合にダミーの新エンジン id を加えた状態がある
  When guard テストを実行する
  Then radio 値集合と registry id 集合の不一致で失敗し、index.html への追記が必要なことがわかる

Scenario: guard は実行時コードを変更しない
  Given 本 PBI の変更はテスト・fixture・guard の追加のみである
  When 実装してスイートを実行する
  Then gui/dist/index.html・src/ocr/engine.rs・gui/dist 配下の実行時 JS に差分が生じない
```

## 受け入れ基準
- [ ] 「初回ダイアログの radio 値集合 ≡ `registry()` の id 集合」を検査する additive ガードテストを追加する（JS または Rust のいずれか）
- [ ] guard は registry の id 集合を信頼できる経路から取り出す（Rust 側 guard なら `registry()` を直接呼ぶ・JS 側なら fixture または実行時エクスポート経由。実行時コード変更禁止のため JS 側で実行時エクスポート追加はしない）
- [ ] guard は `gui/dist/index.html` の `ocr-engine-dialog`（:731-760）から radio の `value` 集合を機械的に抽出する（手書きの期待値リストとの照合ではない）
- [ ] 実行時コード（`gui/dist/index.html`・`src/ocr/engine.rs`・`gui/dist` 配下の実行時 JS）に差分がない
- [ ] 負の検証: ダミー id の追加（テスト内でのみ・コミットに含めない）で guard が失敗することを確認する
- [ ] `EngineDescriptor` への `description` 追加・registry からの HTML 生成（構造化）は行わない。将来の再検討トリガーとしてラウンド台帳に記録した旨を PR 説明に記す
- [ ] `RUSTC_WRAPPER="" make ci` 全緑（guard が ci スイートに組み込まれること）

## テスト戦略
- **guard 配置**: Rust 側なら `tests/guards/`（既存 `option_bounds_parity.rs` 等と同構成・`gui/dist/index.html` をファイル読み取りして radio value を抽出し `registry()` の id 集合と照合）、JS 側なら `gui/tests/`（node:test・HTML を文字列として読み取り抽出）。Rust 側を推奨（`registry()` を直接呼べて単一経路になる）
- **実行時コード変更禁止**: テスト・fixture・guard の追加のみ。golden/parity 更新は不要（実行時出力が変わらないため）
- **負の検証**: テスト内のダミー集合で失敗経路を確認（コミットに含めない）

## 見積もり
- 1 SP（単一 guard・実行時コード変更なし・registry は既存関数で取得可能）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑（実行時 GUI コードを変更しないため `make e2e-app` は不要）
- [ ] ドキュメント更新済み（ユーザー向け変更なし・README.md・CHANGELOG.md への記載不要を確認。guard 追加のみのため）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
