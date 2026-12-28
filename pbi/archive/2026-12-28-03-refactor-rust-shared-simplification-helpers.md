# PBI: Rust 横断のキャンセル判定・`CleanPageDto` 生成・dewarp 状態・境界定数を共有ヘルパへ集約する

> ステータス: **DONE**（2026-12-28 起票・挙動不変リファクタリング）

## ユーザーストーリー
メンテナとして、キャンセル判定・`CleanPageDto` の全フィールド生成・dewarp 適用状態判定・全領域コンテンツボックス/境界閾値の重複を共有ヘルパへ集約したい、なぜなら同じ条件が 7〜9 箇所に散在しており、フィールド追加や条件変更のたびに漏れとドリフトが起きるから

## ビジネス価値
- `CleanPageDto` のフィールド追加・変更時に全生成サイトを一度で追従でき、テレメトリ出力の欠落を防ぐ
- キャンセル応答（`PdfukeiError::CleanCancelled`）と dewarp 適用判定の意味を 1 箇所で保証する
- 既存の出力 PDF・JSON・エラー文言・ログは完全に不変（測定方法: 既存テスト全緑 + 追加単体テスト）

## 優先度
- 順位: 1 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **5.70**（Reach=9 / Impact=2 / Confidence=0.95 / Effort=3.0 SP）
- 依存関係: なし（Batch 1 先頭）

## BDD受け入れシナリオ

```gherkin
Scenario: キャンセルフラグが立っているとき全パイプライン段階が同じエラーを返す
  Given 任意の処理段階で共有キャンセルヘルパに AtomicBool が渡されている
  When 別スレッドがフラグを true に設定して処理を続行する
  Then ヘルパは従来どおり PdfukeiError::CleanCancelled を返し、フラグ未設定または None のときは Ok(()) を返す

Scenario: CleanPageDto の生成結果が従来の全フィールドと一致する
  Given 出力ページレイアウトとスキップ/実行/レイヤー2処理の各文脈がある
  When 共有コンストラクタで CleanPageDto を生成し、必要なフィールドだけ上書きする
  Then シリアライズされる camelCase/snake_case フィールドと値は変更前と完全に一致する

Scenario: dewarp 適用済みのページが従来同じ扱いを受ける
  Given dewarp の status と mesh 有無が異なる複数ページがある
  When 共有の適用判定ヘルパで Layer 1 / Layer 2 の分岐を評価する
  Then compose 側（mesh なしでも Applied を扱う）と enhance 側（Applied かつ mesh 必須）の既存の意味の差を保ったまま同じ分岐になる
```

## 受け入れ基準
- [x] `AtomicBool` キャンセル判定の重複コピーを crate 共通ヘルパ（例: `src/cancel.rs` の `pub(crate) fn check_cancel(Option<&AtomicBool>) -> Result<()>`）へ統合し、以下の呼び出し元を移行する（挙動・`Ordering::Relaxed` 維持）: `src/splitter.rs:376-381`, `src/ocr/mod.rs:312-317`, `src/ocr/render.rs:57-62`, `src/clean/compose.rs:464-469`, `src/clean/orientation.rs:76-81`, `src/clean/dewarp/mod.rs:147-152`, `src/clean/dewarp/trace/guard.rs:147-152`, `src/clean/enhance/mod.rs:328-333`, `src/detector/analyze.rs:170-172`, `220-222`, `src/redact/mod.rs:79-81`, `89-91`
- [x] `CleanPageDto` に共有コンストラクタ（例: `CleanPageDto::empty(layout)`）を追加し、以下の全フィールド列挙リテラルを置換する: `src/clean/compose.rs:253-267`, `275-289`, `311-330`, `src/clean/mod.rs:622-638`, `src/clean/enhance/mod.rs:354-369`, `376-390`, `src/clean/enhance/apply.rs:350-364`
- [x] `ResolvedPageDewarp` に意図命名のコンストラクタ/判定ヘルパ（`skipped` / `applied` / `is_applied()` / `has_applied_mesh()` 等）を追加し、`src/clean/dewarp/mod.rs:190-226`, `284-291`、`src/clean/compose.rs:184-186`, `270-272`, `435-437`、`src/clean/enhance/mod.rs:249-251`、`src/clean/enhance/apply.rs:165-167`, `268-270` を移行する。enhance 側だけ mesh 必須である現状の差は変えない
- [x] `FULL_CONTENT_BOX` リテラル重複（`src/clean/border.rs:28-33` ほか）を `src/clean/geometry_plan.rs:10-15` の定数再利用に寄せ、`src/clean/border.rs:38-47` と `src/clean/deskew.rs:29-38` の 5% 内側マージン＋閾値式を共有ヘルパにする（数値・丸め・クランプは完全一致）
- [x] 公開 API シグネチャ、ログ/エラー文言、`serde` 属性、JSON キーを変更しない
- [x] 単体テストでキャンセルヘルパ、`CleanPageDto::empty` と既存生成結果の等価、dewarp 判定ヘルパ、境界閾値の数値等価を固定する
- [x] `RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の既存 CLI シナリオ（clean 有効時・キャンセル含む）を変更なしで実行し、出力 PDF/JSON が一致することを確認する

### 統合テスト
- `tests/integration/clean_*.rs`、`tests/integration/clean_dewarp.rs`、`tests/integration/redact_hidden.rs` を変更なしで全緑にする
- `tests/guards/architecture_guard.rs` の不変条件（純 Rust・無劣化等）を維持する

### 単体テスト
- キャンセル: `None` / false / true の 3 ケース、複数モジュール呼び出しからの同一エラーを確認
- `CleanPageDto::empty` と従来の「空 DTO」の `serde_json::to_value` 等価、skip/dewarp/processed の上書き結果等価
- `ResolvedPageDewarp` の `status == Applied` かつ `mesh == None` で compose と enhance の判定差が維持されること
- border の閾値式・マージン計算が旧実装とビット一致すること

## 実装アプローチ
- **Outside-In**: 既存の Rust テストをベースライン green にし、共有ヘルパの振る舞いテストを先に追加してから置換する
- **Red-Green-Refactor**: ヘルパ追加→1 ファイルずつ置換→各段階で `cargo test` 対象を実行
- 縦スライス順:
  1. ベースライン確認（`RUSTC_WRAPPER="" make ci` または対象テスト）
  2. キャンセルヘルパを追加し 9 箇所を移行
  3. `CleanPageDto::empty(layout)` を追加し 7 箇所を移行
  4. `ResolvedPageDewarp` ヘルパを追加し呼び出し元を移行
  5. border/deskew の定数・閾値ヘルパを共有化
  6. 単体テスト追加 → `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: 各ヘルパは純粋関数または構造体メソッドとして単体テスト可能
- 非機能要件: `CleanCancelled` バリアントと文言を維持。キャンセルチェックの `Ordering` を変えない。`I3` 純 Rust 維持

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "fn check_.*cancel" src --glob '*.rs'
rg -n "CleanPageDto \{" src/clean --glob '*.rs'
rg -n "DewarpStatus::Applied" src/clean --glob '*.rs'
rg -n "FULL_CONTENT_BOX|0\.5 \* .*stddev|stddev" src/clean --glob '*.rs'
```
確認結果:
- キャンセル判定は 9 ファイル・12 箇所に同一実装が存在（上記受け入れ基準の行番号）
- `CleanPageDto` の全フィールド列挙は 7 箇所
- `ResolvedPageDewarp` のリテラルは `dewarp/mod.rs` に 4 箇所、適用判定は 6 箇所
- `FULL_CONTENT_BOX` は `geometry_plan.rs` に定義済みだが `border.rs` でリテラル再定義、閾値式は `deskew.rs` と `border.rs` に同型が存在

### 実装手順
1. 共有キャンセルヘルパを新設し、`#[cfg(test)]` を含む単体テストを追加
2. 9 ファイルのラッパ関数を共有呼び出しへ置換（必要なら private 関数は削除）
3. `CleanPageDto::empty` と `ResolvedPageDewarp` のヘルパを実装し、既存テストの出力等価を確認しながら置換
4. `border.rs` を `geometry_plan::FULL_CONTENT_BOX` と共有閾値ヘルパへ寄せる
5. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- enhance 側の dewarp 判定は `status == Applied && mesh.is_some()` で、compose 側は mesh を要求しない。ヘルパ統合でこの差を潰さない（`is_applied` と `has_applied_mesh` を分ける）
- `CleanPageDto` の `dewarp_*` フィールドは `Option` かつ `skip_serializing_if` 付き。`empty` で `Some` を入れない
- `border.rs` の閾値は `mean - 0.5 * stddev.max(12).min(220)` の順序が重要。丸め/クランプ順を変えない
- エラー文言・バリアントを変更しない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了（出力 PDF/JSON・エラー文言不変の確認を含む）
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果（2026-12-28）
### 変更ファイル
- 新設: `src/cancel.rs` — `pub(crate) fn check_cancel(Option<&AtomicBool>) -> Result<()>`（`Ordering::Relaxed` 維持）と単体テスト（None / false / true / 別スレッド設定 / エラー文言固定）
- `src/lib.rs` — `pub(crate) mod cancel;` 登録
- キャンセル判定移行: `src/splitter.rs`, `src/ocr/mod.rs`, `src/ocr/render.rs`, `src/clean/compose.rs`, `src/clean/orientation.rs`, `src/clean/dewarp/mod.rs`, `src/clean/dewarp/trace/guard.rs`（`pub(super) use crate::cancel::check_cancel;` で既存呼び出し互換を維持）, `src/clean/enhance/mod.rs`, `src/clean/enhance/apply.rs`, `src/detector/analyze.rs`（2 箇所）, `src/redact/mod.rs`（2 箇所）
- `src/clean/mod.rs` — `CleanPageDto::empty(layout)` を実装し `empty_clean_page_dto` を置換。等価・上書き・`serde` JSON テスト追加
- `CleanPageDto::empty` 移行: `src/clean/compose.rs`（3 箇所）, `src/clean/enhance/mod.rs`（2 箇所）, `src/clean/enhance/apply.rs`（1 箇所）
- `src/clean/dewarp/mod.rs` — `ResolvedPageDewarp::{skipped,applied,with_mesh,is_applied,has_applied_mesh}` を追加し 4 リテラルを移行。compose と enhance の mesh 必須差を単体テストで固定
- dewarp 判定移行: `src/clean/compose.rs`（3 箇所・`is_applied`）, `src/clean/enhance/mod.rs`（1 箇所・`has_applied_mesh`）, `src/clean/enhance/apply.rs`（2 箇所・`has_applied_mesh`）
- `src/clean/border.rs` — `FULL_CONTENT_BOX` を `geometry_plan` から再利用、`inner_margin_region` / `adaptive_dark_threshold` を利用。旧式とのビット一致テスト追加
- `src/clean/deskew.rs` — `INNER_STATS_MARGIN_FRAC` と `inner_margin_region` / `adaptive_dark_threshold` を共有化。丸め・クランプ順を保つビット一致テスト追加
- `src/clean/compose.rs` — ローカル `full_box` リテラルも `FULL_CONTENT_BOX` に統一
- 注記: `src/clean/enhance/apply.rs` は所有ファイル一覧に無かったが、PBI 受け入れ基準が明示的に指定する DTO リテラル・dewarp 判定・キャンセル呼び出しの移行先のため最小限の変更を実施した

### テスト結果
- 対象: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target cargo test --lib` → 460 passed
- 全体: `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci` → fmt / clippy `-D warnings` / 検査 / 全 Rust テスト 811 passed, 0 skipped で全緑
