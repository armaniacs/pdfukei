# PBI: オプション値域ガードの精度向上（プローブ密度・失敗メッセージ・二重 assert 整理）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
テスト保守担当として、クリーンオプションの値域スナップショット（`tests/fixtures/option_bounds.json`）とコア `validate()` の整合ガードが 0.1 未満の境界変更や field set の drift を確実に検出し、失敗時には修正手順が分かるようにしたい、なぜなら現在の拒否プローブは ±0.1 の 1 点のみで境界を僅かに広げる変更を素通りし、失敗メッセージは JSON と NUMERIC_FIELDS 間の往復を誘発するから

## 背景（レビュー確定事項）
行番号は HEAD `ed64379` 時点で検証済み。

- `tests/guards/option_bounds_parity.rs:25`（`OUT_OF_BOUNDS_STEP = 0.1`）と `:181-184` — 拒否プローブは `min - 0.1` / `max + 0.1` の 1 点のみ。コアの境界を 0.1 未満広げる変更（例: whitenStrength/inkStrength/enhanceStrength の max 1.0→1.05、cleanDpi の max 600.0→600.05）は、受理プローブ（スナップショット min/max そのもの、`:154-174`）・拒否プローブ・JS 側スナップショット完全一致（`gui/tests/option_boundary.test.mjs:141-143`）の全ガードを素通りし、スナップショットがコアの実値域を誤記載のまま緑になる。検証済み: コアの validate は `src/clean/mod.rs:309-316` で `(0.0..=1.0)` を直接記述し、strength 系に名前付き MIN/MAX 定数は無い（`option_bounds_parity.rs:18-19` の import も DEFAULT_* のみ）。GUI は `gui/dist/settings.js` のクランプ（`sanitizeCleanField`）で吸収するため実害は「CLI が 1.03 を受理する」点。例外: `dewarpDepth` のみ `:206-231`（`snapshot_matches_named_core_constants`、dewarp 部分は `:218-230`）の名前付き定数照合（MIN/MAX_DEWARP_DEPTH）で保護済み。
- `tests/guards/option_bounds_parity.rs:114` — `assert_eq!(snapshot_keys, expected_keys, "snapshot field set drift");` の失敗メッセージが JSON パス（`tests/fixtures/option_bounds.json`）も更新手順も示さない。真の修正箇所はしばしば `:39-70` の `NUMERIC_FIELDS` 表へのペアエントリ追加だが、JSON を直しては JS 側「missing snapshot entry」（`gui/tests/option_boundary.test.mjs:140`）と往復する。GUI の `gui/dist/settings.js` を同じコミットで変える義務はガードヘッダ `:7-11` の doc コメントからしか推測できない。
- `gui/tests/option_boundary.test.mjs:147-156` — `DEFAULT_CLEAN_OPTIONS` は `gui/dist/settings.js:88-90` で `CLEAN_OPTION_FIELDS` の `field.default` から `Object.fromEntries` で派生され、`settings.js:103` で `DEFAULT_OPTIONS.clean` に同一オブジェクト参照として入るため、2 つの assert は同一データの二重検査。独立して落ちるのは派生構造を壊した場合のみで、その意図がコメントに無い。

## ビジネス価値
- コア値域の僅かな変更（意図的変更も事故も）がガードで止まり、スナップショットの同一コミット更新がレビューで必ず確認される（CLI が GUI と食い違う値域を受理する不整合を防ぐ）
- field set drift 時に「JSON を直すだけ」の誤修正が減り、NUMERIC_FIELDS・スナップショット・`gui/dist/settings.js` の 3 点同期が失敗メッセージから一発で分かる
- 同一データの二重 assert を 1 本に集約し、残す assert の検証意図を明示する

## 優先度
- 順位: 8 / 13（ラウンド台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)、実施順は採番順）
- RICE スコア（ドラフト・要チームでの見積もり）: **1.80**（Reach=4 / Impact=1 / Confidence=0.90 / Effort=2.0 SP）
- 依存関係: なし（台帳の並列候補: 27・32 とファイル重複なし。27 は `gui/tests/batch_stage_boundary.test.mjs`/`batch_controller.test.mjs`、本 PBI は `tests/guards/option_bounds_parity.rs`/`gui/tests/option_boundary.test.mjs` で非重複）

## BDD受け入れシナリオ

```gherkin
Scenario: 0.1 未満の境界緩和はガードが検出する
  Given スナップショットで max=1.0 のフィールド（whitenStrength）のコア境界を 1.05 へ広げ、スナップショットを更新しない
  When option bounds パリティガードを実行する
  Then 広げた区間内の値を拒否プローブが受理してしまい、ガードが失敗する

Scenario: 意図的な境界変更はスナップショット同一コミット更新で緑になる
  Given コア境界を 1.05 へ広げ、tests/fixtures/option_bounds.json を同じ値へ同一コミットで更新する
  When option bounds パリティガードと JS 側境界テストを実行する
  Then 全プローブとスナップショット照合が意図どおり成功する

Scenario: field set の drift 失敗メッセージが修正手順を示す
  Given NUMERIC_FIELDS へのペアエントリ追加なしでスナップショットへ新キーを追加する
  When option bounds パリティガードを実行する
  Then 失敗メッセージがスナップショットの JSON パス・NUMERIC_FIELDS へのペアエントリ追加・gui/dist/settings.js 同期の手順を表示する

Scenario: 派生 clean 既定値の同一データ二重 assert は 1 本に集約される
  Given DEFAULT_CLEAN_OPTIONS が CLEAN_OPTION_FIELDS の既定値から派生し DEFAULT_OPTIONS.clean と同一データである
  When option boundary テストを実行する
  Then 同一データの assert は 1 本に集約され、残す assert の意図（派生構造の逸脱検知）がコメントに記録されている
```

## 受け入れ基準
- [x] `tests/guards/option_bounds_parity.rs` の拒否プローブを、`min - OUT_OF_BOUNDS_STEP` / `max + OUT_OF_BOUNDS_STEP` の 1 点から、0.1 未満の境界緩和を検出できる設計へ強化する（例: 境界外の複数点レーダー、境界外中間点プローブ、フィールドの UI 表示刻みに基づく ε プローブ。設計は実装者が決める）。プローブ密度と根拠をガードの doc コメントへ記録する
- [x] 負の検証: whitenStrength（または inkStrength/enhanceStrength）のコア境界を一時的に 1.0 → 1.05 へ広げた場合にガードが落ちることを実証・記録する。また 1.0 → 1.1（現行プローブで検出される変更）が引き続き落ちることも確認する
- [x] 受理プローブと拒否プローブの役割分担（受理側 = 締め付け検知、拒否側 = 緩み検知）を doc コメントへ明文化し、dewarpDepth の既存保護（`snapshot_matches_named_core_constants` の MIN/MAX_DEWARP_DEPTH 照合、`:206-231`）との整合（名前付き定数あり = 二重保護、なし = プローブ密度で担保）を記録する
- [x] `tests/guards/option_bounds_parity.rs:114` の失敗メッセージを、(1) スナップショットの JSON パス（`tests/fixtures/option_bounds.json`）、(2) `:39-70` `NUMERIC_FIELDS` へのペアエントリ追加手順、(3) `gui/dist/settings.js`（`CLEAN_OPTION_FIELDS`）の同一コミット同期義務、を含む内容へ改善する。他の drift メッセージ（default drift 等）への横展開は実装者が判断し記録する
- [x] `gui/tests/option_boundary.test.mjs:147-156` の DEFAULT_CLEAN_OPTIONS / DEFAULT_OPTIONS.clean 二重 assert を 1 本へ集約し、残す assert の意図（派生構造の逸脱検知 — `gui/dist/settings.js:88-90` の `Object.fromEntries` 派生と `:103` の同一参照が壊れた場合に落ちる）をコメントへ記録する
- [x] 変更は `tests/guards/option_bounds_parity.rs` と `gui/tests/option_boundary.test.mjs`（+ テスト doc コメント）に限定する。`src/**`・`gui/dist/**`・`tests/fixtures/option_bounds.json` は不変更（負の検証の一時変更は必ず revert）。`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` は変更対象外。`RUSTC_WRAPPER="" make ci` 全体の一環として既存どおり全緑であることのみ確認する

### 統合テスト
- ガードテスト `tests/guards/option_bounds_parity.rs` は `make ci` の cargo テスト一環で実行される。強化後の全 `#[test]` が緑であることを確認し、負の検証で意図的に落ちることを確認する
- JS 側は `make ci` 内の `node --test gui/tests/*.test.mjs` で `option_boundary` が通ることを確認する

### 単体テスト
- `tests/guards/option_bounds_parity.rs`: プローブ設計自体の検証は負の検証（境界一時変更で落ちる/正しいスナップショットで緑）で実施。既存 5 テスト（field set・順序・default・受理・拒否・名前付き定数照合）の検証内容は緩めない
- `gui/tests/option_boundary.test.mjs`: 集約後の assert が派生構造の逸脱を検出すること（コメントに記録した意図どおり）

## 実装アプローチ
- **Outside-In**: まず負の検証で「コア境界 1.0→1.05 が全ガードを素通り」することを HEAD で再現して記録（赤の証拠）→ プローブ強化で落ちるようにする（緑）→ メッセージ改善・二重 assert 整理（リファクタ）
- **Red-Green-Refactor**: プローブ 1 点の追加ごとに「緩めたら落ちる・正しければ緑」を確認する
- 縦スライス順:
  1. ベースライン: `RUSTC_WRAPPER="" make ci` 全緑を確認。`src/clean/mod.rs` の validate 境界を一時的に 1.05 へ広げ、現行ガードが素通りすること（= 穴）を記録して revert
  2. プローブ設計を決め（doc コメントに根拠）、`validate_rejects_values_outside_snapshot_bounds`（`:176-203`）を強化。手順 1 の一時変更で今度は落ちることを確認して revert
  3. `:114` の失敗メッセージ改善（スナップショットへのみ新キーを足した一時変更でメッセージ内容が手順を示すことを目視確認して revert）
  4. `gui/tests/option_boundary.test.mjs:147-156` の集約とコメント
  5. `RUSTC_WRAPPER="" make ci`
- 本 PBI はテストのみで完結する前提。strength 系に名前付き MIN/MAX 定数を切って dewarpDepth と同型の保護へ寄せる（= `src/clean/mod.rs` の定数 export を追加する）方が望ましいと判断した場合は、テスト完結しない変更として本節にその旨を明記し、変更範囲を受入基準へ列挙してチーム承認を得ること

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（並列候補: 27・32 とファイル重複なし）
- テスタビリティ: `NUMERIC_FIELDS`（`:39-70`）の get/set 関数ポインタ表が既存の拡張点。プローブ追加は `validate_rejects_values_outside_snapshot_bounds` 内のループ変更で完結する
- 非機能要件: `src/**`（コア validate の本体）は不変更。プローブ追加によるテスト実行時間の増加は 5 フィールド × 数点程度で軽微
- 前例: dewarpDepth は `src/clean/dewarp.rs` の `DEFAULT_/MIN_/MAX_DEWARP_DEPTH` により名前付き定数照合で二重保護済み。strength 系・cleanDpi はプローブ密度での担保が本 PBI の方式

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "OUT_OF_BOUNDS_STEP|snapshot field set drift|validate_rejects_values_outside_snapshot_bounds" tests/guards/option_bounds_parity.rs
rg -n "whiten_strength|ink_strength|enhance_strength" src/clean/mod.rs
rg -n "MIN_DEWARP_DEPTH|MAX_DEWARP_DEPTH|DEFAULT_DEWARP_DEPTH" src/clean/dewarp.rs tests/guards/option_bounds_parity.rs
rg -n "DEFAULT_CLEAN_OPTIONS|CLEAN_OPTION_FIELDS" gui/dist/settings.js
rg -n "missing snapshot entry|DEFAULT_OPTIONS.clean" gui/tests/option_boundary.test.mjs
```
確認結果:
- validate の境界は `src/clean/mod.rs:309-316` に `(0.0..=1.0)` として直接記述（strength 系 3 フィールド）、名前付き MIN/MAX 定数は無い
- `dewarpDepth` のみ `src/clean/dewarp.rs` の DEFAULT_/MIN_/MAX_DEWARP_DEPTH を `option_bounds_parity.rs:206-231` で照合済み
- スナップショットは 5 フィールド（whitenStrength/inkStrength/enhanceStrength/cleanDpi/dewarpDepth、`tests/fixtures/option_bounds.json`）
- `DEFAULT_CLEAN_OPTIONS` は `gui/dist/settings.js:88-90` で派生、`DEFAULT_OPTIONS.clean` は `settings.js:103` で同一参照
- `RUSTC_WRAPPER="" make ci` は現状全緑

### 実装手順
1. ベースライン全緑を確認し、コア境界一時変更（1.0→1.05）で現行ガードが素通しすること（= 穴）を記録して revert
2. プローブ設計を決めて拒否プローブを強化し、手順 1 の一時変更で落ちること・スナップショット整合状態で緑であることを確認して revert
3. `:114` の失敗メッセージを改善（JSON パス・NUMERIC_FIELDS ペアエントリ追加手順・settings.js 同期義務）
4. `gui/tests/option_boundary.test.mjs:147-156` を 1 本へ集約し、意図をコメント
5. 全負の検証を再実行（落ちることの実証）後、一時変更を revert（`git diff -- src/ tests/fixtures/` で差分ゼロまで確認）。`RUSTC_WRAPPER="" make ci`

### 落とし穴
- 拒否プローブを細かくすると「意図的な境界変更時にプローブが落ちる」のは仕様どおり — スナップショットの同一コミット更新が前提であることを失敗メッセージでも繰り返すこと
- ε プローブの浮動小数点: `cleanDpi` はコアが f32（`NUMERIC_FIELDS` の set で f64→f32 キャスト）。既存 `EPSILON`（`:22`、1e-6）は受理側の比較用で、拒否側の ε は丸め誤差より十分大きく取る（例: 1e-2）。ε の根拠（GUI 表示刻み等）を doc コメントに記録する
- 受理プローブ側は既存の「スナップショット min/max そのもの」で締め付け検知はできている（コアが max を 0.99 へ締めれば受理プローブが落ちる）。本 PBI の強化対象は緩み検知（拒否側）が中心
- 負の検証で `src/clean/mod.rs` を一時変更したら必ず revert。コミットに src 変更・スナップショット変更を含めない（含める設計変更になった場合は実装アプローチの規定に従う）
- `:147-156` の集約でどちら側（DEFAULT_CLEAN_OPTIONS / DEFAULT_OPTIONS.clean）を残すかで検証対象が僅かに変わる（前者は派生結果、後者は参照元構造）。残す assert の意図をコメントで明確にし、削った側の検証が丸ごと消えないようにする

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす（負の検証の実証記録を含む）
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [ ] ユーザー向け変更の有無を判定し README.md・CHANGELOG.md を更新済み（テストのみの変更でユーザー向け動作変更がない場合はその判断を本 PBI へ記録）。完了後 `pbi/archive/` へアーカイブし、台帳のステータス表を更新する

## 実装記録（2026-12-28、worktree `test/option-bounds-precision`）

- **プローブ設計**: 拒否プローブを 1 点（±0.1）から coarse→fine の 3 段レーダー（0.1 / 0.05 / 0.01、両側）へ強化。根拠は GUI 実刻み（`gui/dist/index.html`: dewarpDepth スライダー step=0.1、strength スライダー step=0.05、strength 出力表示 `outputDecimals: 2` = 0.01）。0.01 は f32 ULP（cleanDpi 最大値 600.0 で 2^-14 ≈ 6.1e-5）の約 160 倍あり、`cleanDpi` の f64→f32 キャストに飲まれない。**精度下限は 0.01**（0.01 未満の緩和は GUI で視認不可のため設計上素通り）。coarse→fine 順のため、失敗メッセージが「受理された最大の境界外値」を報告し緩和幅の物差しになる
- **負の検証の結果**（詳細は PR 本文）: 旧ガードではコア 1.0→1.05 が全ガード素通り（穴の再現）/ 1.0→1.1 は検出。新ガードでは 1.05・1.1 の両方を検出。一時変更はすべて revert 済み（`git diff -- src/ tests/fixtures/ gui/dist/` 差分ゼロ確認）
- **失敗メッセージの横展開の判断**: field set drift（`:114` 相当）に加え、default drift メッセージにも「スナップショットと settings.js を同一コミットで更新」の指針を追記した。JS 側の min/max drift メッセージ（`option_boundary.test.mjs`）は現状のままとした — Rust 側の新メッセージが JS の失敗モード（"missing snapshot entry"）を名指しするため JSON 単独修正の往復は Rust 側で断てる
- **JS 二重 assert の集約**: 残す側は「派生 map の per-key assert（`Object.fromEntries` 派生の破綻検知）+ `DEFAULT_OPTIONS.clean` の同一参照 assert 1 本」。削った per-key ループの固有検証は参照 assert が引き継ぐ（値が同一のコピーでも落ちる）。負の検証で派生破壊・参照破壊の両方を検出することを確認
- **ユーザー向け変更の有無の判定**: 本 PBI はテストコードのみの変更で、実行時コード（src/**・gui/dist/**・gui/src-tauri/**）は不変更。ユーザー向け動作変更がないため README.md・CHANGELOG.md の更新は不要と判断した（記録はこの節をもって行う）
- **検証**: `RUSTC_WRAPPER="" make ci` 全緑（940 tests run: 940 passed）。初回実行で e2e の golden テスト 1 件が一時 FAIL したが単独再実行で PASS の flaky（並列 worktree ビルドとの資源競合の可能性）であり、全体再実行で全緑を確認
