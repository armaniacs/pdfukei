# PBI: split 系オプションの JS schema SSOT 化と `build_split_options` の引数構造体化

> **ステータス**: `TODO`（未実装）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
split 系オプション（非 clean）を追加・改修する開発者として、JS 側の値域・既定値を 1 つの schema から生成し、core 側の構築も引数構造体に収めたい、なぜなら現在はオプション 1 個の追加が 9 ファイル・約 12 箇所の同時変更になり、数値境界は 4 箇所に手書きされて guard 対象外だから

## 優先度
- 台帳: PBI 11（RICE 1.2: R3 I2 C0.8 E4 / 出所: 拡張性レビュー テーマ1）
- 依存関係: **PBI 05 完了後**（`SplitOptions` が splitter/options.rs へ純移動済みの土台で作業する・依存マップのチェーン A: 05 → 11。05 と同時進行・逆順実施はしない）
- 分類: refactor（byte-identical）
- Confidence 0.8 の根拠: `sanitizeOptions` の fallback・クランプ挙動と `DEFAULT_OPTIONS` のオブジェクトのキー順を現状維持したまま schema 生成へ移行できるかの**等価確認が設計判断として残る**（C 0.8。キー順は settings.js:92-104 の宣言順・`sanitizeOptions({})` のキー集合 assert（settings.test.mjs:408-409）で pin する）

## 背景（レビュー確定事項・2026-12-29 実測）
- 直近に追加された split 系 bool オプション `prune_dropped_pages` の同時変更箇所は **9 ファイル・約 12 箇所**:
  1. `src/splitter.rs:41`（フィールド）＋ `:65`（Default）＋ `:145-162`（validate）＋ 枝刈り本体
  2. `src/output_policy.rs:29-39` `build_split_options` — **9 つの位置引数**（`#[allow(clippy::too_many_arguments)]` 付き）で CLI/GUI 共通の唯一の構築経路。呼び出しは `src/cli.rs:610`・`gui/src-tauri/src/dto.rs:464` の 2 箇所
  3. `src/cli.rs` — clap フィールド＋`to_split_options` 呼び出し引数＋README 表（`tests/guards/cli_help_parity.rs` で保護）
  4. `gui/src-tauri/src/dto.rs:271-290` `GuiSplitOptions` フィールド＋`to_core`（`dto.rs:457-484`）引数
  5. `gui/dist/settings.js:92-104` `DEFAULT_OPTIONS`＋`:255-287` `sanitizeOptions`（手書き）
  6. `gui/dist/index.html:143,151,159` — range slider の min/max 属性（`ratio` 1.0–2.0 / `overlap` 0–0.15 / `gutterThreshold` 5–40 を実測）
  7. `gui/dist/app.js` — el 束縛＋DOM 反映（`:729-736`）＋DOM 読み取り（`:1008-1018,1068`）＋change ハンドラ（`:1004-1069`）
  8. `gui/dist/report.js:62-73` `formatOptions` — 表示用に手書き（`splitAxis`/`verticalOrder`/`redactHidden` は未掲載）
  9. `gui/tests/settings.test.mjs:118-126` — sanitize 値域テストに値域を第 3 回手書き
- 問題の核心は数値境界。`ratio` は core（`src/splitter.rs:146`）が `> 0.0` の一方 GUI は `1.0–2.0`、`overlap` は core `0.0..<0.5` に対し GUI `0.0–0.15`、`gutterThreshold` は core `>= 0.0` に対し GUI `5.0–40.0`。GUI 側の狭い値域が **settings.js / index.html / settings.test.mjs の 3 箇所＋core の 4 箇所目**として手書きされる
- クロス言語 guard（`tests/fixtures/option_bounds.json:5-11` ＋ `tests/guards/option_bounds_parity.rs`）は **clean 数値 5 フィールドのみ**をカバー。split 系はフィールド名パリティのみ（`gui/tests/option_boundary.test.mjs:34-46`）で値域は無保護
- clean 系（`CLEAN_OPTION_FIELDS` 1 行追加で済む）と比べ、同じ「オプション 1 個」の JS 側コストが 3〜4 倍に膨らむ
- 9 位置引数では bool の隣に bool が並ぶため、位置引数の挿入ミスがコンパイル・テスト両方で検知できない

## ビジネス価値
- split オプション 1 個追加の JS 側コストが「DEFAULT_OPTIONS・sanitize・DOM 反映・値域テストの 3〜4 箇所手書き」から「schema 1 行中心」に減り、値域が fixture＋core の 2 箇所の管理に集約される（測定方法: `prune_dropped_pages` 相当のオプション追加手順で触る箇所数を実測比較）
- 9 位置引数での取り違えが構造的に防止され、新 split オプション追加が「構造体フィールド追加＋分解箇所のコンパイルエラー」になる（測定方法: 引数構造体化後の新フィールド追加でコンパイルエラーが欠落箇所を特定すること）
- split 数値オプションの値域が clean 数値オプションと同じ guard 水準で保護される（測定方法: `option_bounds_parity.rs` の probe 対象に split 3 フィールドが入ること）

## BDD受け入れシナリオ

```gherkin
Scenario: split 系数値オプションの GUI 値域が fixture と一致する
  Given tests/fixtures/option_bounds.json に ratio / overlap / gutterThreshold の default/min/max が追記されている
  When Rust core（splitter.rs の validate 既定値）と GUI（settings.js の値域）の probe を実行する
  Then 追記した 3 フィールドが fixture と一致する
  And 既存の clean 数値 5 フィールドの assert は値を変えずに通り続ける

Scenario: sanitizeOptions の挙動が schema 化の前後で不変である
  Given 既存の sanitizeOptions に対する入力テーブル（範囲内・NaN・範囲外・未定義・非 boolean の split 系 bool）と期待値がある
  When split 系をフィールドスキーマからの生成へ移行する
  Then すべての入力で返り値が同一であり、DEFAULT_OPTIONS のキー順も同一である

Scenario: build_split_options の引数取り違えがコンパイルで防止される
  Given CLI（src/cli.rs:610）と GUI（gui/src-tauri/src/dto.rs:464）の 2 呼び出し箇所が引数構造体（例: SplitSettings）を構築している
  When 構造体に新しい split オプションフィールドを追加する
  Then build_split_options 内の網羅的分解がコンパイルエラーになり、取り込むべき箇所が特定できる
```

## 受け入れ基準
- [ ] `tests/fixtures/option_bounds.json` に `ratio` / `overlap` / `gutterThreshold` の default/min/max を追記する（additive のみ・既存 clean 5 フィールドの値を変えない）
- [ ] `tests/guards/option_bounds_parity.rs` の probe（key mapping・core 側既定値/境界の取り出し）と `gui/tests/option_boundary.test.mjs` の数値 assert を拡張する（additive のみ）
- [ ] split 系も clean の `CLEAN_OPTION_FIELDS` 同型のフィールドスキーマ（key/kind/default/min/max/domId/cliFlag）へ移行し、`DEFAULT_OPTIONS`・`sanitizeOptions`・DOM 反映/読み取りを 1 表から生成する
- [ ] `sanitizeOptions` の fallback・クランプ挙動（`isFiniteInRange` の範囲外 fallback）と `DEFAULT_OPTIONS` のキー順が現状と同一であることを既存テスト（`gui/tests/settings.test.mjs:118-126,408-409`）で確認する
- [ ] `build_split_options`（`src/output_policy.rs:29-39`）の 9 位置引数を引数構造体（例: `SplitSettings`）へ変更し、内部で網羅的分解する。呼び出しは workspace 内 2 箇所（`src/cli.rs:610`・`gui/src-tauri/src/dto.rs:464`）のみの更新で済む
- [ ] 構造体化により `#[allow(clippy::too_many_arguments)]` が不要になることを確認し、削除する
- [ ] byte-identical を維持する: CLI/JSON 契約・出力 PDF バイト・プレビュー PNG バイト・エラー文言・ログ文言・設定 JSON キー・DOM ID/class・IPC 名を変えない（README オプション表の値も不変）
- [ ] PBI 05（`SplitOptions` の options.rs 純移動）完了後の土台でのみ実施し、05 の対象ファイル（splitter.rs・options.rs 新設）と同時改変しない

## テスト戦略
- **先に pin**: リファクタ前に (a) `gui/tests/settings.test.mjs:118-126` の sanitize 値域テスト・:408-409 のキー集合 assert、(b) `option_boundary.test.mjs` のキー順／sanitize 全体挙動、(c) `build_split_options` の既存単体テスト（output_policy.rs 内・cli.rs 経由）を確認・不足分を追加して Green の状態にする。schema 化・構造体化の後に同一テストが無変更で通ることで byte-identical を検証する
- **guard**: `tests/guards/option_bounds_parity.rs` を fixture 追記に合わせ拡張（probe 対象キー追加・Red → mapping 拡張で Green）＋ `option_boundary.test.mjs` の数値 assert 拡張
- **単体**: `build_split_options` の引数構造体化後の単体テスト（既存テストが pin するので原則無変更・型変更に伴う最小修正のみ許容）
- **byte-identical の検証**: 上記 pin ＋ `RUSTC_WRAPPER="" make ci` 全緑 ＋ `make e2e-app` 全緑（gui/dist・gui/src-tauri を変更するため）
- **負の検証**: 引数構造体にダミーフィールドを追加してコンパイルが落ちることの確認（コミットに含めない）

## 見積もり
- 4 SP（9 箇所の同時変更の構造化・2 言語 3 層の schema 化・sanitize 等価確認・Confidence 0.8 の設計判断を含む）

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準をすべて満たす
- [ ] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [ ] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist と gui/src-tauri を変更するため）
- [ ] ドキュメント更新済み（ユーザー向け変更があれば README.md・CHANGELOG.md を確認。byte-identical のため原則不要だが、確認した上で判断を記録する）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
