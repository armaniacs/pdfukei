# PBI: split 値域 guard の内部点プローブと `out_of_core` 範囲外 assert

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の保守担当として、split 数値オプションの受理域が連続区間として guard で検査されていてほしい、なぜなら `split_validate_accepts_snapshot_min_and_max_bounds` は snapshot の min/max 端点だけを受理プローブし、コア `SplitOptions::validate` が GUI 範囲の内部だけを拒否する変更をしても全テスト green のまま通り、`out_of_core` プローブ値が本当に snapshot 範囲の外側にあることも assert されていないから。

## 優先度
- 台帳: PBI 11（RICE 0.5: R1 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 11）
- 依存関係: なし
- 分類: test（テストのみ・実行時コード変更なし）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `tests/guards/option_bounds_parity.rs:307-331` `split_validate_accepts_snapshot_min_and_max_bounds` は `for bound in [snapshot.min, snapshot.max]` の 2 点だけを `SplitOptions::validate` に通して受理を確認する
- 同 `:332-355` `split_validate_rejects_values_outside_core_bounds` は `SPLIT_NUMERIC_FIELDS`（`:140-186`）の `out_of_core` 値だけを拒否確認する。`out_of_core` が `[snapshot.min, snapshot.max]` の外側にあることは assert されていない（doc コメントの「GUI 値域が core 境界より狭い」前提の検証なし）
- 影響例: core の `validate` が `ratio` の `(1.1, 1.9)` だけを拒否する変更をしても、端点 1.0 / 2.0 は受理・`out_of_core`（0.0, -1.0）は拒否のままなので全テスト緑。スライダー内部の値が全部エラーになるのに guard が気づかない
- snapshot: `tests/fixtures/option_bounds.json` の `ratio` 1.0..=2.0 / `overlap` 0.0..=0.15 / `gutterThreshold` 5.0..=40.0

## ビジネス価値
- GUI スライダー範囲内の受理が内部サンプル含めて検査され、内部の締め付け・`out_of_core` 設定ミスを guard が fail-closed で検知する（測定方法: validate を一時的に内部拒否へ変更して FAIL する負の検証）
- テストのみの変更で実行時挙動・契約は不変

## BDD受け入れシナリオ

```gherkin
Scenario: GUI スライダー範囲の内側すべてで core が受理する
  Given split 3 フィールドの snapshot min/max がある
  When min・中点・max（および等間隔の内部サンプル）で SplitOptions::validate を呼ぶ
  Then すべて受理される

Scenario: core 拒否プローブが GUI 範囲の外側にある
  Given 各フィールドの out_of_core 値がある
  When snapshot min/max と比較する
  Then すべての out_of_core 値が snapshot 範囲の外側であり、validate が拒否する
```

## 受け入れ基準
- [x] 受理プローブを端点 2 点のみから内部サンプル（中点・等間隔の複数点）へ拡張する → `tests/guards/option_bounds_parity.rs` の `split_validate_accepts_snapshot_min_and_max_bounds` を 5 サンプル（min, min+span*0.25, min+span*0.5, min+span*0.75, max）へ拡張（コミット f0612dd）
- [x] `out_of_core` の各値が `[snapshot.min, snapshot.max]` の外側であることを assert する → `split_validate_rejects_values_outside_core_bounds` に各 `out_of_core` が `< min || > max` であることの assert を追加（doc の「GUI 値域が core 境界より狭い」前提の検証）
- [x] 負の検証: `SplitOptions::validate` を一時的に「ratio が (1.1, 1.9) を拒否」する変更へ → 内部点 probe が FAIL（修正前は green の穴を実証）→ 復元後 PASS（コミットには含めない） → `src/splitter/options.rs` の `SplitOptions::validate` に一時的に `if (1.1..1.9).contains(&self.ratio) { return Err(...) }` を追加 → 内部サンプル（1.25 等）で受理プローブが FAIL（`tests/guards/option_bounds_parity.rs:324`）→ 復元後 PASS（旧端点のみのプローブでは 1.0/2.0 が範囲外なので検知できない穴の実証）
- [x] 既存テストの削減・緩和なし（既存 9 件の assert は維持・拡張のみ）・`RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → `cargo test -p pdfukei --test guards option_bounds` 9 passed（既存 9 件の assert を維持・拡張、削減なし）。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- 単体（guard）: `tests/guards/option_bounds_parity.rs` の受理プローブを内部サンプルへ拡張。snapshot bounds から内部点を生成する（例: min と max の間を 4 等分した 3 点＋中点）
- 負の検証: 上記のとおり内部拒否の一時変更で FAIL を確認 → 復元
- 回帰: `cargo test -p pdfukei --test guards option_bounds`（9 件が拡張後も green）＋`make ci`

## 見積もり
- 1 SP（根拠: guard テストファイル 1 本のプローブ拡張のみ。実行時コード変更なし）

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '140,190p' tests/guards/option_bounds_parity.rs
sed -n '300,360p' tests/guards/option_bounds_parity.rs
cat tests/fixtures/option_bounds.json
grep -n "fn validate" -A 30 src/splitter/options.rs
```
既実装確認済み（2026-12-30 実測）: 端点のみの受理プローブと `out_of_core` の範囲外未 assert が現存（未対処）。

### 実装手順
1. Outside-In: 内部拒否の一時変更で FAIL する RED テストを先に書く（まず追加プローブを入れ、現行 validate では当然 green → 一時変更で FAIL を確認して穴を立証）
2. min/mid/max のサンプル生成と `out_of_core` が `v < snapshot.min || v > snapshot.max` であることの assert を追加する
3. 負の検証を実施して記録し、復元する
4. `cargo test -p pdfukei --test guards option_bounds` → `make ci`

### 落とし穴
- `overlap` の core 境界は `0.0 <= overlap < 0.5`（`0.5` は拒否）。snapshot max 0.15 は内側。境界の数値は `src/splitter/options.rs` の現行 validate を確認する
- `out_of_core` の値を変更する必要はない（0.0 / -1.0、0.5 / -0.25、-0.1 はすべて snapshot 範囲外）
- 内部サンプルの浮動小数丸めで `gutterThreshold` 等の比較が境界に接触しないよう、中点ベースの等間隔点にする
- 既存 `clean` 数値フィールドの guard は触らない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（GUI スライダー範囲の内側すべてで core が受理する）= `split_validate_accepts_snapshot_min_and_max_bounds` の 5 サンプル受理プローブ。シナリオ 2（core 拒否プローブが GUI 範囲の外側にある）= `split_validate_rejects_values_outside_core_bounds` の `< min || > max` assert＋拒否確認。`cargo test -p pdfukei --test guards option_bounds` 9 passed
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準 4 件すべて `[x]`（プローブ 5 サンプル化・範囲外 assert 追加・負の検証で FAIL 実証→復元 PASS・既存 9 件維持で全緑）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → `option_bounds` 9 件の assert を維持・拡張のみ（削減なし）。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（テストのみ・ユーザー向け変更なしを確認） → テストのみ・実行時コード変更なし・ユーザー向け変更なしのためドキュメント更新不要と判断
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット f0612dd）
- `tests/guards/option_bounds_parity.rs` のみ変更・実行時コード変更なし
- `split_validate_accepts_snapshot_min_and_max_bounds` の受理プローブを端点 2 点から 5 サンプル（min, min+span*0.25, min+span*0.5, min+span*0.75, max）へ拡張
- `split_validate_rejects_values_outside_core_bounds` に各 `out_of_core` が `[snapshot.min, snapshot.max]` の外側（`< min || > max`）であることの assert を追加（doc の「GUI 値域が core 境界より狭い」前提の検証）

### 負の検証
- `src/splitter/options.rs` の `SplitOptions::validate` に一時的に `if (1.1..1.9).contains(&self.ratio) { return Err(...) }` を追加 → 内部サンプル（1.25 等）で受理プローブが FAIL（`tests/guards/option_bounds_parity.rs:324`）→ 復元後 PASS（旧端点のみのプローブでは 1.0/2.0 が範囲外なので検知できない穴の実証）

### テスト・検証
- `cargo test -p pdfukei --test guards option_bounds` 9 passed（既存 9 件の assert を維持・拡張、削減なし）
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み・EXIT=0）
- `make e2e-app`: GUI E2E passed（EXIT=0）
- ラウンド台帳: `pbi/2026-12-30-00-backlog-pr193-review-fixes.md`
