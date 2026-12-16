# PBI: `src/redact.rs` を責務別サブモジュールへ分割し共通 PDF ヘルパーへ移行する

ステータス: READY

優先度: 順位3 / RICE 2.5（Reach 5 × Impact 1 × Conf 1.0 / Effort 2）
依存: PBI 16（`src/pdf_obj.rs` の共通ヘルパー）の完了後

## ユーザーストーリー

保守担当として、1,795 行の `src/redact.rs` を「ページ/リソース解決」「ラスター画像処理」「CCITT」「JPEG」「画像ツリー/クリーンアップ」に分けたい。なぜなら次期 Slice 2/3 で部分描画・インライン画像・ステンシル・追加形式を追加すると、単一ファイルでは変更の影響範囲とレビュー負荷が大きすぎるからです。

## ビジネス価値

- 画像形式ごとの追加・修正を独立したサブモジュールで行える。
- ページリソース検査・旧オブジェクト削除の変更をコード全体に波及させずに済む。
- PBI 16 の共通参照解決ヘルパーを使い、`redact.rs:782` の暗黙フォールバックを除去できる。

## BDD受け入れシナリオ

```gherkin
Scenario: 分割後も既存の redact 挙動が完全に同じ
  Given 既存の Flate / PNG predictor / CCITT G4 / JPEG / SMask / 共有 XObject / 回転ページ / エラー系のテストがある
  When  redact モジュールを責務別サブモジュールへ分割する
  Then  既存の 19 件の redaction テストがすべてパスし、出力とエラー文言が変わらない

Scenario: 共通 PDF ヘルパー経由で参照を解決する
  Given redact が PDF ページ/リソース/画像辞書を解決する
  When  共通の PDF 参照解决ヘルパーが失敗した場合
  Then  暗黙に元の Reference を返さず、ページ番号つきのエラーまたは明示的な未解決として扱う
```

## 受け入れ基準

- [ ] `src/redact.rs` を `src/redact/` 配下の責務別モジュール（例: `mod.rs`, `resources.rs`, `raster.rs`, `ccitt.rs`, `jpeg.rs`, `tree.rs`, `cleanup.rs`）に分割する
- [ ] `mod.rs` は公開エントリ `redact_pages` と全体オーケストレーションだけを持つ
- [ ] `redact` 内の PDF 参照解決を PBI 16 の共通ヘルパーへ移行し、`unwrap_or(obj)` の暗黙フォールバックをなくす
- [ ] 既存の redaction 統合テスト・CLI/GUI テスト・エラー文言がすべて不変で通る
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/redact_hidden.rs` の CLI E2E と `tests/e2e_cli.rs` を回帰として通す。

### 統合テスト
- `tests/redact_hidden.rs` の 19 件をそのまま（必要なら最小の import 修正のみ）パスさせる。

### 単体テスト
- サブモジュール境界の公開関数に必要な単体テスト（深さ制限・ヘルパー変換）を各モジュールへ移設する。

## 実装アプローチ

- 挙動を変えない純粋な移動リファクタとして、既存テストを先に全 green で固定してから分割する。
- ファイル移動は `git mv` を使い、モジュール間の可視性を `pub(super)` / `pub(crate)` で最小化する。
- Red-Green-Refactor。

## 見積もり

2 SP

## 技術的考慮事項

- PBI 16 の `src/pdf_obj.rs` を利用する。`redact.rs:782` の `deref_object` は現状未解決参照を握りつぶすため、共通ヘルパー経由でエラー伝播へ変更する（既存の正常系テストとエラー分類を確認）。
- `src/lib.rs` の `mod redact;` は `src/redact/mod.rs` へ置き換えても変更不要。
- テスト内の `#[cfg(test)] mod tests` は `redact` モジュール内に移す。

## 実装者向け注記

### 現状コードの確認

```bash
wc -l src/redact.rs
grep -n "^fn \|^pub(crate) fn \|^struct \|^enum " src/redact.rs
grep -rn "pdf_obj" src/ || true
```

### 実装手順

1. `make ci`（または `cargo test --test redact_hidden`）を green で確認する。
2. 変更理由ごとにサブモジュール境界を決めてコードを移動する。
3. `deref_object` を `pdf_obj` の strict ヘルパーに置き換える。
4. 可視性・import を整理し、`cargo fmt`・`cargo clippy`・`cargo test --test redact_hidden`・`make ci` を実行する。

### 落とし穴

- モジュール分割でエラー文言・ページ番号・走査順序を変えない。
- 画像形式ごとのテスト（特に JPEG の境界ブロックと旧オブジェクト削除）を壊さない。
- `redact_hidden` のテストが `src/redact.rs` の内部関数に依存していないか確認する（現在は統合テストのみ）。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準の全項目を満たす
- [ ] `make ci` が通る
- [ ] コードレビュー完了
