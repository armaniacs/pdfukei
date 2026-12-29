# PBI: OCR 初回エンジン選択ダイアログの radio 値集合 ≡ `registry()` 一致 guard を追加する

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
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
- [x] 「初回ダイアログの radio 値集合 ≡ `registry()` の id 集合」を検査する additive ガードテストを追加する（JS または Rust のいずれか） → **JS（node:test）**で追加: `gui/tests/ocr_first_dialog_registry_guard.test.mjs`（新規 1 ファイルのみ・実行時コード変更 0・コミット `dbf805e`）。JS 採用理由は実装記録参照（`tests/guards/` は単一ハーネス構成のため新規 Rust ファイルだけではコンパイルされない・`Makefile:65` のワイルドカードで make ci に自動組み込み）
- [x] guard は registry の id 集合を信頼できる経路から取り出す（Rust 側 guard なら `registry()` を直接呼ぶ・JS 側なら fixture または実行時エクスポート経由。実行時コード変更禁止のため JS 側で実行時エクスポート追加はしない） → fixture 方式は「registry だけ更新した場合」を検知できず不採用 → **実チェーン追跡**: `src/ocr/engine.rs` の `registry()` の `vec![...]` 内 `::DESCRIPTOR` 参照 → super::/crate:: モジュールパス解決 → 各エンジンファイルの `pub const DESCRIPTOR` の id（リテラルまたは ENGINE_ID 定数）。実行時エクスポート追加なし
- [x] guard は `gui/dist/index.html` の `ocr-engine-dialog`（:731-760）から radio の `value` 集合を機械的に抽出する（手書きの期待値リストとの照合ではない） → HTML から radio value 集合を機械抽出（手書き期待値リスト不使用・抽出パターンが崩れたら落ちる fail-closed 設計）
- [x] 実行時コード（`gui/dist/index.html`・`src/ocr/engine.rs`・`gui/dist` 配下の実行時 JS）に差分がない → 新規 1 ファイル（guard テスト）のみ追加・実行時コード差分なし（負の検証の復元後に SHA-256 一致確認つきで正例 PASS）
- [x] 負の検証: ダミー id の追加（テスト内でのみ・コミットに含めない）で guard が失敗することを確認する → 負の検証 2 件: (A) 抽出 radio 集合から 1 つ削除 → 失敗し「→ #ocr-engine-dialog に radio を追記してください: orono-tiny」と不足エンジンと対処箇所を表示 (B) registry id 集合に dummy-engine 追加 → 失敗（BDD シナリオ 2 再現）。復元後 SHA-256 一致確認・正例 PASS（検証コードはコミットに含めず）
- [x] `EngineDescriptor` への `description` 追加・registry からの HTML 生成（構造化）は行わない。将来の再検討トリガーとしてラウンド台帳に記録した旨を PR 説明に記す → 構造化（description 追加・HTML 生成化）は不実施。将来の再検討トリガー（`#[cfg(feature)]` で registry を条件分岐させるエンジンは guard 対象外）は 5 Whys 記録済み
- [x] `RUSTC_WRAPPER="" make ci` 全緑（guard が ci スイートに組み込まれること） → ci 1,001/1,001 passed・EXIT=0（`Makefile:65` の `node --test gui/tests/*.test.mjs` ワイルドカードで ci スイートに自動組み込み・JS 335 含む。2026-12-29 実施）

## テスト戦略
- **guard 配置**: Rust 側なら `tests/guards/`（既存 `option_bounds_parity.rs` 等と同構成・`gui/dist/index.html` をファイル読み取りして radio value を抽出し `registry()` の id 集合と照合）、JS 側なら `gui/tests/`（node:test・HTML を文字列として読み取り抽出）。Rust 側を推奨（`registry()` を直接呼べて単一経路になる）
- **実行時コード変更禁止**: テスト・fixture・guard の追加のみ。golden/parity 更新は不要（実行時出力が変わらないため）
- **負の検証**: テスト内のダミー集合で失敗経路を確認（コミットに含めない）

## 見積もり
- 1 SP（単一 guard・実行時コード変更なし・registry は既存関数で取得可能）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（radio 値集合 ≡ registry id 集合）= guard 正例 PASS。シナリオ 2（registry 側のみの更新で guard が落ちる）= 負の検証 B（registry id 集合に dummy-engine 追加 → 失敗）。シナリオ 3（実行時コード不変）= 新規 1 ファイルのみの追加・負の検証復元後の SHA-256 一致確認
- [x] 受け入れ基準をすべて満たす（上記受け入れ基準の evidence 参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 追加のみ（新規 guard 1 ファイル・既存テストの変更・削除なし）。ラウンド全体では 969 → 1,001（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（実行時 GUI コードを変更しないため `make e2e-app` は不要） → ci 1,001/1,001 passed・EXIT=0（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。guard は `Makefile:65` のワイルドカードで ci スイートに組み込み済み。2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更なし・README.md・CHANGELOG.md への記載不要を確認。guard 追加のみのため） → ユーザー向け変更なし（guard 追加のみ・実行時コード差分なし）のため README.md・CHANGELOG.md への記載不要と判断
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- **コミット**: `dbf805e`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- **実装（新規 1 ファイルのみ・実行時コード変更 0）**: `gui/tests/ocr_first_dialog_registry_guard.test.mjs` — 初回ダイアログ（#ocr-engine-dialog）の radio 値集合 ≡ `registry()` id 集合を検査する guard
- **採用方式: JS（node:test）**。理由: (1) 実測で `tests/guards/` は単一ハーネス構成（`tests/guards/main.rs` が唯一の cargo テストターゲット・他ファイルは mod 宣言で組み込み）のため新規 Rust ファイルだけではコンパイルされず、既存 main.rs への mod 追加が必要 = 「既存ファイル読み取りのみ」制約と競合 (2) `Makefile:65` の `node --test gui/tests/*.test.mjs` ワイルドカードで make ci に自動組み込み (3) fixture 方式は「registry だけ更新した場合」を検知できず不採用 → **実チェーン追跡**: `src/ocr/engine.rs` の `registry()` の `vec![...]` 内 `::DESCRIPTOR` 参照 → super::/crate:: モジュールパス解決 → 各エンジンファイルの `pub const DESCRIPTOR` の id（リテラルまたは ENGINE_ID 定数）。抽出パターンが崩れたら落ちる fail-closed 設計
- **非実施（PBI が禁じる構造化）**: `EngineDescriptor` への description 追加・registry からの HTML 生成化は不実施
- **負の検証 2 件**: (A) 抽出 radio 集合から 1 つ削除 → 失敗し「→ #ocr-engine-dialog に radio を追記してください: orono-tiny」と不足エンジンと対処箇所を表示 (B) registry id 集合に dummy-engine 追加 → 失敗（BDD シナリオ 2 再現）。復元後 SHA-256 一致確認・正例 PASS
- **限界（5 Whys 記録済み）**: 将来 `#[cfg(feature)]` で registry を条件分岐させるエンジンは対象外（その際は guard を意図的に更新）
- **検証（ラウンド全体）**: `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（EXIT=0・fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。ラウンド開始時 969 → +32）
