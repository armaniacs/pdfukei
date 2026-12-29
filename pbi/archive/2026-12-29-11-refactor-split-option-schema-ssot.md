# PBI: split 系オプションの JS schema SSOT 化と `build_split_options` の引数構造体化

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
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
- [x] `tests/fixtures/option_bounds.json` に `ratio` / `overlap` / `gutterThreshold` の default/min/max を追記する（additive のみ・既存 clean 5 フィールドの値を変えない） → ratio/overlap/gutterThreshold の default/min/max を追記（既存 clean 5 フィールドは無変更・コミット `6806f21`）
- [x] `tests/guards/option_bounds_parity.rs` の probe（key mapping・core 側既定値/境界の取り出し）と `gui/tests/option_boundary.test.mjs` の数値 assert を拡張する（additive のみ） → `SPLIT_NUMERIC_FIELDS` を追加: acceptance は snapshot min/max で core 境界を内側から pin、rejection は `out_of_core`（ratio 0.0/-1.0・overlap 0.5/-0.25・gutter -0.1）+ NaN で外側から pin。GUI 値域が core より狭いため clean と同一 rejection は不可能 → その設計を guard ヘッダ doc に記録（GUI 側の狭い境界は JS guard（option_boundary）が同一 snapshot で pin する役務分担）。guard 9 passed（旧 6 + 新 split 3）
- [x] split 系も clean の `CLEAN_OPTION_FIELDS` 同型のフィールドスキーマ（key/kind/default/min/max/domId/cliFlag）へ移行し、`DEFAULT_OPTIONS`・`sanitizeOptions`・DOM 反映/読み取りを 1 表から生成する → gui/dist/settings.js に `SPLIT_OPTION_FIELDS`（key/kind/default/min/max/domId/cliFlag + radioName/outputId/outputPercent/checkedUnlessTrue/rowId/enabledWhen）を新設し、DEFAULT_OPTIONS・sanitizeOptions・`applySplitOptionsToDom`/`readSplitOptionsFromDom` を 1 表から生成（VALID_* 削除）
- [x] `sanitizeOptions` の fallback・クランプ挙動（`isFiniteInRange` の範囲外 fallback）と `DEFAULT_OPTIONS` のキー順が現状と同一であることを既存テスト（`gui/tests/settings.test.mjs:118-126,408-409`）で確認する → pin 先行で等価確認（変更前 baseline → pin 追加で Green 化 → schema 生成化 → 同一テスト無変更で通過）。split 数値はクランプではなく範囲外 fallback・「クランプしていないこと」の明示 pin 追加・sort なし deepEqual のキー順 pin・DEFAULT_OPTIONS.clean の参照同一性は既存 assert が継続保証。`node --test settings.test.mjs option_boundary.test.mjs` 31 passed
- [x] `build_split_options`（`src/output_policy.rs:29-39`）の 9 位置引数を引数構造体（例: `SplitSettings`）へ変更し、内部で網羅的分解する。呼び出しは workspace 内 2 箇所（`src/cli.rs:610`・`gui/src-tauri/src/dto.rs:464`）のみの更新で済む → `SplitSettings`（9 フィールド・旧位置引数順）+ 網羅的分解（`..` なし）化。本番呼び出し点は src/cli.rs（to_split_options）と gui/src-tauri/src/dto.rs（to_core）の 2 箇所。実測で guard/テスト経由の呼び出し 4 箇所（tests/guards/output_policy_unification.rs 3・gui/src-tauri/src/tests.rs 1）を追加確認 → 同コミットで構造体リテラル化
- [x] 構造体化により `#[allow(clippy::too_many_arguments)]` が不要になることを確認し、削除する → 削除（clippy `-D warnings` 通過で確認）
- [x] byte-identical を維持する: CLI/JSON 契約・出力 PDF バイト・プレビュー PNG バイト・エラー文言・ログ文言・設定 JSON キー・DOM ID/class・IPC 名を変えない（README オプション表の値も不変） → pin 先行の同一テスト無変更通過で sanitize 挙動・DEFAULT_OPTIONS キー順等の等価を確認（schema の domId/cliFlag 等は現行値を保持）。`prune.test.mjs`/`redact_hidden.test.mjs` の settings.js ソース文字列 pin は生成後形式へ更新（pin する挙動は不変・表記のみ追従）。README は本コミットで未変更（オプション表の値は不変）
- [x] PBI 05（`SplitOptions` の options.rs 純移動）完了後の土台でのみ実施し、05 の対象ファイル（splitter.rs・options.rs 新設）と同時改変しない → PBI 05 完了後の土台で実施。本コミットの変更は上記ファイル群に留まり、05 の対象（src/splitter.rs・options.rs）への改変なし

## テスト戦略
- **先に pin**: リファクタ前に (a) `gui/tests/settings.test.mjs:118-126` の sanitize 値域テスト・:408-409 のキー集合 assert、(b) `option_boundary.test.mjs` のキー順／sanitize 全体挙動、(c) `build_split_options` の既存単体テスト（output_policy.rs 内・cli.rs 経由）を確認・不足分を追加して Green の状態にする。schema 化・構造体化の後に同一テストが無変更で通ることで byte-identical を検証する
- **guard**: `tests/guards/option_bounds_parity.rs` を fixture 追記に合わせ拡張（probe 対象キー追加・Red → mapping 拡張で Green）＋ `option_boundary.test.mjs` の数値 assert 拡張
- **単体**: `build_split_options` の引数構造体化後の単体テスト（既存テストが pin するので原則無変更・型変更に伴う最小修正のみ許容）
- **byte-identical の検証**: 上記 pin ＋ `RUSTC_WRAPPER="" make ci` 全緑 ＋ `make e2e-app` 全緑（gui/dist・gui/src-tauri を変更するため）
- **負の検証**: 引数構造体にダミーフィールドを追加してコンパイルが落ちることの確認（コミットに含めない）

## 見積もり
- 4 SP（9 箇所の同時変更の構造化・2 言語 3 層の schema 化・sanitize 等価確認・Confidence 0.8 の設計判断を含む）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（GUI 値域 ≡ fixture・clean 5 フィールド継続）= option_bounds guard の `SPLIT_NUMERIC_FIELDS`（acceptance は snapshot min/max で core 境界を内側から pin・rejection は out_of_core + NaN で外側から pin・guard 9 passed）。シナリオ 2（sanitizeOptions 挙動・キー順不変）= pin 先行（変更前 baseline → pin 追加 → schema 生成化 → 同一テスト無変更で通過・`node --test` 31 passed）。シナリオ 3（引数取り違えのコンパイル防止）= SplitSettings 網羅的分解（`..` なし）+ 負の検証（ダミーフィールド追加 → E0027 + E0063 で欠落箇所特定）
- [x] 受け入れ基準をすべて満たす（上記受け入れ基準の evidence 参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存 pin テストは無変更で通過（sanitize 値域・キー順・split predicate 系 pin を維持）。pin の表記更新は 2 種のみ（prune/redact の settings.js ソース文字列 pin → 生成後形式・gui/src-tauri/src/tests.rs の import ブロック走査 pin → 複数ブロック対応・アサーション自体は維持）。追加: option_bounds guard split 3 件（旧 6 → 9）・build_split_options 単体 2 件。ラウンド全体では 969 → 1,001（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（gui/dist と gui/src-tauri を変更するため） → ci 1,001/1,001 passed・EXIT=0（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み）・e2e-app GUI E2E passed・EXIT=0（2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更があれば README.md・CHANGELOG.md を確認。byte-identical のため原則不要だが、確認した上で判断を記録する） → ユーザー向け変更なし（byte-identical: CLI/JSON 契約・設定 JSON キー・DOM ID/class・IPC 名不変を pin で確認）のため README.md・CHANGELOG.md への記載不要と判断（本コミットで README・CHANGELOG 未変更）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- **コミット**: `6806f21`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- **実装 3 部構成**:
  1. `tests/fixtures/option_bounds.json` に ratio/overlap/gutterThreshold の default/min/max を追記（既存 clean 5 フィールド無変更）+ `tests/guards/option_bounds_parity.rs` に `SPLIT_NUMERIC_FIELDS`（acceptance は snapshot min/max で core 境界を内側から pin・rejection は `out_of_core`（ratio 0.0/-1.0・overlap 0.5/-0.25・gutter -0.1）+ NaN で外側から pin）。GUI 値域が core より狭いため clean と同一 rejection は不可能 → その設計を guard ヘッダ doc に記録・GUI 側の狭い境界は JS guard（option_boundary）が同一 snapshot で pin する役務分担
  2. `gui/dist/settings.js` に `SPLIT_OPTION_FIELDS`（key/kind/default/min/max/domId/cliFlag + radioName/outputId/outputPercent/checkedUnlessTrue/rowId/enabledWhen）新設、DEFAULT_OPTIONS・sanitizeOptions・`applySplitOptionsToDom`/`readSplitOptionsFromDom` を 1 表から生成（VALID_* 削除）。**キー順・sanitize fallback 挙動は pin 先行（変更前 baseline → pin 追加で Green 化 → schema 生成化 → 同一テスト無変更で通過）で等価確認**（split 数値はクランプではなく範囲外 fallback・「クランプしていないこと」の明示 pin 追加・sort なし deepEqual のキー順 pin・DEFAULT_OPTIONS.clean の参照同一性は既存 assert が継続保証）
  3. `build_split_options`（src/output_policy.rs）を引数構造体 `SplitSettings`（9 フィールド・旧位置引数順）+ 網羅的分解（`..` なし）化・`#[allow(clippy::too_many_arguments)]` 削除・単体テスト 2 件追加。呼び出し点: src/cli.rs（to_split_options）と gui/src-tauri/src/dto.rs（to_core）
- **検証**: guard `cargo test -p pdfukei --test guards option_bounds` 9 passed（旧 6 + 新 split 3）・`node --test settings.test.mjs option_boundary.test.mjs` 31 passed
- **負の検証**: SplitSettings にダミーフィールド追加 → E0027（output_policy.rs 分解箇所）+ E0063（cli.rs 初期化子）で欠落箇所特定 → revert
- **統合側で実施した機械的修正（同コミットに含む）**: `tests/guards/output_policy_unification.rs` 3 呼び出し点・`gui/src-tauri/src/tests.rs` 1 呼び出し点を SplitSettings 構造体リテラル化（実測で guard/テスト経由の呼び出しが 4 箇所追加存在）・`prune.test.mjs`/`redact_hidden.test.mjs` の settings.js ソース文字列 pin を生成後形式へ更新・`gui/src-tauri/src/tests.rs` の import ブロック走査 pin を複数ブロック対応（dto.rs に SplitSettings import が増えたため・policy 関数の union 必須は維持）
- **後続タスク（台帳に記録済み）**: app.js の split 系 DOM 反映/読み取りを生成関数（applySplitOptionsToDom/readSplitOptionsFromDom）へ結線替え（生成関数は提供・テスト済み・app.js 現行手書き挙動と完全一致するよう実装）
- **検証（ラウンド全体）**: `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（EXIT=0・fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み。ラウンド開始時 969 → +32）・`make e2e-app` GUI E2E passed（EXIT=0）
