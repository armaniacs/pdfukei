# PBI: stage 語彙ガードの実効化（誤検知除去・分類網羅・恒真 assert の置換）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
テスト保守担当として、Rust `BatchStage` と JS 側分類（`TERMINAL_STAGES`/`TICKER_STAGES`/log kind）の IPC 契約を守るガードテストに「壊れたら必ず落ちる・無害な変更で誤爆しない」実効性を持たせたい、なぜなら現在のガードは正規表現の走査範囲が広すぎて doc コメント 1 行で誤爆する一方、`TERMINAL_STAGES` への追加忘れやワイルドカード腕の下の variant 追加は素通しで、ガードが緑のまま契約や進捗表示が静かに壊れ得るから

## 背景（レビュー確定事項）
行番号は HEAD `ed64379` 時点で検証済み。実証済みとある項目は、レビュー検証時に一時変更で動作を確認済み。

- `gui/tests/batch_stage_boundary.test.mjs:25-39` — `rustBatchStageValues` が `/impl BatchStage \{[\s\S]*?\n\}/` で impl ブロック全体（行頭 `}` まで）を走査し、as_str 本体に限定していない。
  - 実証済み (a): impl 内に `/// Mapping: Self::Done => "done"` 形式のコメント 1 行追加だけで `Self::(\w+)\s*=>\s*"(\w+)"` がコメント内にも一致し、pair 重複 → `:35-39` の duplicate-arm assert が誤検知で落ちる。
  - 実証済み (b): enum に variant を追加し as_str を `_ => "processing"` ワイルドカード腕で握ると、抽出結果は 7 件のまま変化せず `:43-45` のパリティ assert も素通しする。
- `gui/tests/batch_stage_boundary.test.mjs:95-100` × `gui/dist/batch_controller.js:178-180` — `logKindForPageAction` の返値は実装上必ず `"split"|"keep"` の 2 値のため、`=== "split" || === "keep"` のループ assert は不成立不能の恒真 assert。新 action code（例: `split_diag`）が `keep` に誤分類しても、`:101-105` の既知 8 コード（split/split_tb/keep/left/right/drop/top/bottom）以外は検出しない。
- `gui/dist/batch_controller.js:28-29` — `TERMINAL_STAGES`（= `Set([done, error])`）・`TICKER_STAGES`（= `Set([ai, save])`）への新 stage 追加忘れがガード網外。`batch_stage_boundary.test.mjs:43-45` の deepEqual は `BATCH_STAGE` への追加のみを強制し、`:67-70` の regex は現行 Set 式のテキストをピンするだけ。分類漏れは silent で通り、terminal 扱いされないまま進捗計算 `fileIndex - 1`（`batch_controller.js:70-72`、`computeProgressPercent` 内）が迷走し得る入口になる。
- `gui/tests/batch_controller.test.mjs:96-104` — `Object.values(BATCH_STAGE)` とハードコード配列の deepEqual が stage 語彙の 4 箇所目の管理点（`gui/src-tauri/src/batch.rs` as_str・`gui/dist/batch_controller.js` BATCH_STAGE・`batch_stage_boundary` ガードに加えて）。variant 追加時にここだけ別途更新が必須で、失敗メッセージは理由を説明しない。
- `gui/tests/batch_stage_boundary.test.mjs:67-70` — `TERMINAL_STAGES = new Set([BATCH_STAGE.done, BATCH_STAGE.error])` の完全一致テキストピンは、要素順の入れ替え・改行整形だけで落ちる（振る舞いは同一）。
- `gui/tests/batch_stage_boundary.test.mjs:50` — `ProgressEvent.stage: &'static str` という**フィールド型**まで regex で実字ピン（wire 値不変の `String` 化でも落ちる）。テストコメント `:47-49` に沿った意図的 pin だが、根拠が薄い。

## ビジネス価値
- stage 語彙の追加・変更時に「JS 側の教え忘れ」「TERMINAL/TICKER 分類の記録忘れ」「log kind の誤分類」が必ずガードで停止し、レビューで判断されるようになる（進捗表示の迷走・ログ色分け崩れの未検出リスクを構造的に潰す）
- 無害な変更（doc コメント追記・Set 式の要素順入れ替えや改行整形）でガードが誤って落ちる保守コストをなくす
- stage 語彙の管理点を 4 箇所から実質 1 本（batch_stage_boundary ガード）へ寄せ、variant 追加時の更新漏れを減らす

## 優先度
- 順位: 6 / 13（ラウンド台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)、実施順は採番順）
- RICE スコア（ドラフト・要チームでの見積もり）: **1.20**（Reach=4 / Impact=1 / Confidence=0.90 / Effort=3.0 SP）
- 依存関係: なし（台帳の並列候補: 29・32 とファイル重複なし）。PBI 31 が `gui/dist/batch_controller.js` を編集するため、本 PBI を先に着地させると 31 の変更が強化後のガードで検証される（順序の強制はなし）。ただし PBI 28 も `gui/tests/batch_controller.test.mjs` を編集するため 28 とは並列にしない

## BDD受け入れシナリオ

```gherkin
Scenario: as_str 本体への無害なコメント追加でガードが誤爆しない
  Given gui/src-tauri/src/batch.rs の impl BatchStage 内に「Self::Done => "done"」形式の doc コメントを 1 行追加する
  When stage 語彙ガードテストを実行する
  Then duplicate-arm 誤検知は発生せず全テストが成功する

Scenario: ワイルドカード腕の下に隠れた新 variant はガードが検出する
  Given BatchStage enum に新 variant を追加し、as_str ではリテラル腕を書かず `_ =>` 腕で握りつぶす
  When stage 語彙ガードテストを実行する
  Then ガードは新 variant が as_str で明示的な wire 値を持たないことを検出して失敗する

Scenario: 新 action code の誤分類は対応表で検出される
  Given src/detector/decision.rs の action_code() が新コード（例: split_diag）を返す
  かつ logKindForPageAction がそのコードを keep に誤分類している
  When JS ログ色分けガードを実行する
  Then 期待 kind 対応表との不一致として失敗する

Scenario: 新 stage 値の分類忘れはガードが停止する
  Given BATCH_STAGE に新 stage 値が追加されたが、terminal/ticker/非分類のいずれとして扱うかの記録が無い
  When stage 分類網羅ガードを実行する
  Then 未記録の stage 値を理由にガードが失敗し、分類判断を記録するまで先へ進めない
```

## 受け入れ基準
- [x] `gui/tests/batch_stage_boundary.test.mjs` の `rustBatchStageValues` の抽出を as_str 関数本体に限定し、impl ブロック内のコメントによる duplicate-arm 誤検知をなくす。負の検証: `/// Mapping: Self::Done => "done"` 形式のコメント 1 行を一時追加してもガードが緑であることを実証・記録する
- [x] `enum BatchStage` の全 variant が as_str のリテラル腕（`Self::Xxx => "..."`）として扱われていること、または as_str match 内の `_ =>` 腕を禁止することを検証する。負の検証: variant 追加 + ワイルドカード腕の一時変更でガードが落ちることを実証・記録する
- [x] 恒真 assert（`gui/tests/batch_stage_boundary.test.mjs:95-100`）を廃止し、(1) decision.rs 由来の全 action code ↔ 期待 log kind の対応表による検証（対応表に無い新コードは「対応表への追加」を促す失敗で止まる）、(2) 「未知コードは keep に落ちる（safe-by-default）」の明示 assert、へ置換する。負の検証: 新コード（例: `split_diag`）の keep 誤分類を一時的に作るとガードが落ちることを実証・記録する
- [x] JS stage 分類（TERMINAL/TICKER/それ以外）が全 `BATCH_STAGE` 値を過不足なく記録・カバーする構造的テストを `gui/tests/**` に追加する。`gui/dist/**` は編集しない（Set 初期化式のソースパース、または公開関数 `computeProgressPercent`/`createProgressController` の振る舞い観察で達成）。負の検証: 新 stage 値を分類テーブルへ記録せず追加するとガードが落ちることを実証・記録する
- [x] `gui/tests/batch_controller.test.mjs:96-104` の `Object.values(BATCH_STAGE)` とハードコード配列の deepEqual を削除または導出ベースへ変更し、stage 語彙の検証を batch_stage_boundary に一本化する（`Object.isFrozen(BATCH_STAGE)` の検証を維持する場合は移設先を明記する）
- [x] `gui/tests/batch_stage_boundary.test.mjs:67-70` の TERMINAL_STAGES 完全一致テキストピンを構造的 assert（解決済み要素の集合比較・要素順と改行整形に非依存）へ置換する。TICKER_STAGES（`:71-74`）も同様に扱う。負の検証: 要素欠落（例: `BATCH_STAGE.error` を一時削除）で落ち、要素順入れ替えでは落ちないことを実証・記録する
- [x] `gui/tests/batch_stage_boundary.test.mjs:50` の `stage: &'static str` 型ピンの keep/撤去を判断し、テストコメントに判断根拠（wire 値不変の `String` 化を許すか否かとその理由）を記録する
- [x] 変更は `gui/tests/**` に限定する（`gui/dist/**`・`gui/src-tauri/src/**`・`src/**` は不変更。負の検証の一時変更は必ず revert）。`RUSTC_WRAPPER="" make ci` が全緑である

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e/e2e_cli.rs` は変更対象外。`RUSTC_WRAPPER="" make ci` 全体の一環として既存どおり全緑であることのみ確認する

### 統合テスト
- Rust 側ガード（`tests/guards/**`）は本 PBI では変更しない。GUI テスト一式（`make ci` 内の `node --test gui/tests/*.test.mjs`）で `batch_stage_boundary`・`batch_controller` の全テストが通ることを確認する

### 単体テスト
- `gui/tests/batch_stage_boundary.test.mjs`: as_str 本体限定抽出・enum variant 突合・action code 対応表・safe-by-default assert・stage 分類網羅・Set 構造 assert
- `gui/tests/batch_controller.test.mjs`: 重複 stage リスト deepEqual の削除/移設（`logKindForPageAction` の既存個別 assert は対応表化と重複しないよう整理）

## 実装アプローチ
- **Outside-In**: まず現行ガードへの負の検証（コメント誤検知・ワイルドカード素通し・恒真 assert）を HEAD で再現して穴を記録（赤の証拠）→ ガード修正で落ちるようにする（緑）→ 構造化と重複削除（リファクタ）
- **Red-Green-Refactor**: 各修正ごとに「壊したら落ちる」ことを先に確認してから直す
- 縦スライス順:
  1. ベースライン: `node --test gui/tests/*.test.mjs` 全緑を確認。負の検証 (a) コメント誤検知・(b) ワイルドカード素通しを一時変更で再現し revert
  2. `rustBatchStageValues` を as_str 本体限定 + enum variant 全件との突合へ改修し、(a) が消え (b) が落ちることを確認
  3. `logKindForPageAction` の対応表 + safe-by-default assert へ置換
  4. stage 分類網羅テストを追加
  5. `batch_controller.test.mjs` の重複削除、Set テキストピンの構造化、`&'static str` 型ピンの判断
  6. 全負の検証を再実行（落ちることの確認）して一時変更を revert し、`RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（並列候補: 29・32）。`gui/tests/batch_controller.test.mjs` は PBI 28 も編集するため 27 と 28 は並列にしない
- テスタビリティ: `TERMINAL_STAGES`/`TICKER_STAGES` は export されていないため、Set 内容の検証は (i) `gui/dist/batch_controller.js` のテキストから Set 初期化式をパースして `BATCH_STAGE` 参照を解決する方法、または (ii) 公開関数経由の振る舞い観察（`computeProgressPercent` は terminal/非 terminal で `fileIndex` 扱いが変わる、`createProgressController` + 注入タイマは ticker 挙動を観察できる）で行う。どちらも dist 編集を必要としない
- 非機能要件: 実行時コード（`src/**`・`gui/dist/**`・`gui/src-tauri/**`）は不変更。テストは正規表現・文字列パース中心で実行時間への影響は軽微

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "impl BatchStage|const fn as_str|enum BatchStage" gui/src-tauri/src/batch.rs
rg -n "TERMINAL_STAGES|TICKER_STAGES|BATCH_STAGE" gui/dist/batch_controller.js
rg -n "rustBatchStageValues|TERMINAL_STAGES|'&static str|logKindForPageAction" gui/tests/batch_stage_boundary.test.mjs
rg -n "Object\.values\(BATCH_STAGE\)|Object\.isFrozen" gui/tests/batch_controller.test.mjs
rg -n "pub fn action_code" src/detector/decision.rs
```
確認結果:
- `enum BatchStage` は 7 variant（Processing/Ocr/Model/Ai/Save/Done/Error、`gui/src-tauri/src/batch.rs:62-78`）、as_str は 7 件のリテラル腕（`batch.rs:84-94`、match 本体は 8-space インデント、fn 閉じは 4-space）
- `TERMINAL_STAGES`/`TICKER_STAGES` は `gui/dist/batch_controller.js:28-29` で export されていない
- `logKindForPageAction` は `batch_controller.js:178-180`、`action === "split" || action === "split_tb" ? "split" : "keep"`
- `src/detector/decision.rs:111-122` の `action_code()` は 8 コード（split/keep/left/right/drop/split_tb/top/bottom）
- `node --test gui/tests/*.test.mjs` は現状全緑

### 実装手順
1. ベースライン全緑を確認し、負の検証の再現で現行ガードの穴を記録する
2. `rustBatchStageValues` を改修する: (i) 抽出対象を `const fn as_str` の関数本体へ限定（fn 終端は `\n    \}` で切る手法が `batch_stage_boundary.test.mjs:87-89` の action_code 抽出に前例）、(ii) `enum BatchStage {}` 宣言から variant 一覧を抽出し、全 variant がリテラル腕を持つこと・as_str match 内に `_ =>` が無いことを assert
3. action code 対応表を導入し、`:95-105` を置換する。対応表は decision.rs 抽出コードをキーに期待 kind を値に持ち、未知コードは「対応表への追加」を促す失敗メッセージで落とす。safe-by-default は意図的に未知な哨兵（例: `"__unknown_action__"`）で assert する
4. stage 分類網羅テストを追加する: 期待分類テーブル（terminal/ticker/inFlight の 3 級）をテスト側に持ち、(a) 全 `BATCH_STAGE` 値がテーブルに 1 回だけ出現すること、(b) パースまたは振る舞い観察で得た実分類がテーブルと一致することを assert
5. `batch_controller.test.mjs:95-111` からハードコード配列の deepEqual を削除（isFrozen は維持なら移設）。`batch_stage_boundary.test.mjs:67-74` を Set 初期化式のパース + 要素集合比較へ置換
6. `:50` の型ピンについて keep/撤去を判断しコメントに根拠を記録
7. 全負の検証を実施（落ちることの実証）後、一時変更を revert（`git diff` で確認）。`RUSTC_WRAPPER="" make ci`

### 落とし穴
- as_str 本体の切り出しはインデントに依存する（`batch.rs` は 2-space、fn 閉じは 4-space `\n    }`）。切り出し失敗は assert.ok で落とし「検知側に倒す」こと
- `src/detector/decision.rs` の action_code 抽出（`Self::\w+\(_\) => "(\w+)"`）は同名の穴（新 variant の腕を `Self::New(reason) => ...` と書くと抽出漏れ）を抱える。本 PBI の必須範囲ではないが、対応表化の際に enum variant 突合と同型のチェックを適用するかを判断して記録するとよい
- 対応表化は `gui/tests/batch_controller.test.mjs:106-110`（既存の個別 kind assert）と重複し得る。重複が残る場合はどちらを正本にするか明記し、もう片方を削る
- 負の検証は一時的な手元変更で行い、実証後に必ず revert する。dist への恒久変更は本 PBI では禁止（`BATCH_STAGE` 自体の変更は発生しない）
- 分類網羅テストの期待テーブルは「dist と同じリストの複製」になりやすいが、目的が違う: こちらは「各値の分類判断の記録」であり、`BATCH_STAGE` に新値が出現したときにテーブル更新を強制する失敗メッセージを添えること

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす（負の検証の実証記録を含む）
- [x] `RUSTC_WRAPPER="" make ci` が全緑（2026-12-28 実施: fmt/clippy/JS・Python・shell・JSON 検査 + nextest 940/940 PASS）
- [ ] コードレビュー完了
- [ ] ユーザー向け変更の有無を判定し README.md・CHANGELOG.md を更新済み（テストのみの変更でユーザー向け動作変更がない場合はその判断を本 PBI へ記録）。完了後 `pbi/archive/` へアーカイブし、台帳のステータス表を更新する

## 実装記録（2026-12-28、実装者: PBI 27 担当セッション）

### 負の検証の実証結果（一時変更 → 確認 → 完全 revert、git diff には残さない）

| # | 一時変更 | 旧ガード（HEAD 58839e1） | 新ガード |
|---|---|---|---|
| 1 | `impl BatchStage` 内に `/// Mapping: Self::Done => "done"` を 1 行追加 | ✖ 誤検知: `duplicate as_str() match arm` で落下 | ✔ 7/7 緑（as_str 本体内への追加でも緑。コメント除去後の fn 本体限定抽出のため） |
| 2 | variant `Zombie` 追加 + `_ => "processing"` 腕 | ✔ 素通し（4/4 緑） | ✖ `as_str() must not hide variants behind a \`_ =>\` wildcard arm` で落下（variant↔腕 1:1 突合も失敗） |
| 3 | decision.rs の `split_tb` 腕を一時的に `"split_diag"` に変更（新コードを JS が keep に誤分類する状態を再現） | ✔ 素通し（恒真 assert は不成立不能） | ✖ `unknown action code "split_diag" ... add it to EXPECTED_LOG_KINDS` で落下 |
| 4 | 3 に加え対応表へ `split_diag: "split"` を仮記録 | — | ✖ `action code "split_diag" must map to the recorded log kind "split"` で落下（対応表が kind まで検証） |
| 5 | dist `BATCH_STAGE` に未分類の `zombie` を追加 | ✔ 素通し | ✖ 語彙パリティ＋分類網羅＋実分類一致の 3 テストで落下 |
| 6 | `TERMINAL_STAGES` から `BATCH_STAGE.error` を一時削除 | ✔ 素通し（テキストピンは一致） | ✖ `the dist TERMINAL/TICKER sets must match the recorded STAGE_CLASSIFICATION` で落下 |
| 7 | Set 要素順入れ替え＋改行整形 | ✖ 誤検知（完全一致テキストピンが落下） | ✔ 7/7 緑（解決済み集合比較のため） |

すべての一時変更は検証後に revert 済み（`git diff` は `gui/tests/**` 2 ファイルのみ）。

### 判断の記録
- **`stage: &'static str` 型ピンは撤去**: wire 契約は文字列「値」であり as_str パリティテストが 1:1 で固定する。`&'static str` → `String` は serde 出力が同一のため wire 中立であり、wire 中立な Rust リファクタでガードが落ちるのは誤検知。代わりに JS が構造的に依存する `page_actions: Vec<PageAction>` と `PageAction` の 3 フィールド（喪失すると legacy substring ルールへ静かに退行する）はピンを維持。
- **`Object.isFrozen(BATCH_STAGE)` は batch_controller.test.mjs に維持**: 語彙の値一覧は batch_stage_boundary に一本化したため、同テスト名に「single-sourced in batch_stage_boundary」と明記。個別 `logKindForPageAction` assert（旧 `:106-110`）は対応表（batch_stage_boundary を正本）と重複するため削除。
- **action_code 抽出の補強**（落とし穴への対応）: 腕正規表現を `(?:\([^)]*\))?` へ一般化（タプル payload 名に依存しない）+ 本体内 `Self::` 参照数と抽出腕数の一致 assert（or-pattern/guard で抽出漏れが起きたら fail-safe で落下）+ `_ =>` 腕禁止。variant 突合そのものは Rust の網羅性チェックが担保するためテキスト突合はしない。
- **README/CHANGELOG 判断**: テストのみの変更でユーザー向け動作変更なし → 更新不要。
