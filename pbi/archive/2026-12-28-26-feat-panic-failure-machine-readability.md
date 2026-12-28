# PBI: panic 失敗の機械可読識別（サマリ件数と panic 発生位置）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
>
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
pdfukei の出力をパイプラインで消費するスクリプト作者・GUI 利用者として、バッチ失敗のうち panic 由来のものを件数と発生位置で機械可読に識別したい、なぜなら 現状は `unexpected panic while processing:` 接頭辞の文字列照合しかなく、どの段階・どのクレートで panic したかが JSON や GUI エラーから追えず障害調査が手作業になるから

## 優先度
- 順位: 採番順（PBI 23・24・25 の後。docs/cli.html は PBI 34 が guard を追加するため本 PBI では内容更新のみ）
- 依存関係: PBI 24・25 の後（`src/main.rs`・`src/report.rs` 共有による直列化）

## 背景（レビュー確定事項）

発見 ID はラウンド台帳準拠。行番号は HEAD `ed64379` で検証済み。

- V1-5: `src/report.rs:404-417`（`batch_error_json`）× `src/error.rs:219` — panic 由来の失敗は `format!("{err:#}")`（`src/main.rs:485` dry-run・:556 実行）で文字列化され `BatchRunFileFailed { error: &str }`（`src/report.rs:74`）として通常失敗と同一スキーマに格納。バッチサマリ JSON（report.rs:226-231）は `total_files` / `succeeded` / `failed` / `results` のみで panic 件数の区別なし。機械可読な識別は `unexpected panic while processing:` 接頭辞の文字列照合のみ
- V1-7: `src/panic_guard.rs:28-36` — `catch_unwind` の payload から文字列のみ抽出し、panic 発生位置（`panicked at src/…:line:col`）は構造化エラーに現れない（payload には位置が含まれないため。stderr のデフォルトフック出力には残る）。どのクレート・どの段階で panic したか JSON や GUI エラー文字列から追えない
- 補足: GUI 側の文言は `gui/src-tauri/src/error_format.rs:141-142`（`処理中に予期しない問題が発生しました: {msg}`）で同様に位置を含まない。網羅テスト（:153）と panic 固有テスト（:315 付近）が文言を pin している
- 本 PBI は意図的な JSON 契約拡張である（ラウンド共通制約「CLI Text/JSON 出力不変」の唯一の例外）。`docs/cli.html#json-output`（docs/cli.html:476-491）の更新・golden 更新・CHANGELOG 記載を受入基準に含める

## ビジネス価値
- バッチ結果をパイプラインで集計する際、panic 由来の失敗を件数として即座に検知でき、壊れやすい文字列照合スクリプトを排除する（測定方法: panic 注入テストでサマリの panic 件数を検証）
- panic 発生位置が構造化エラー・GUI エラー文言に載り、どのクレート・どの段階で落ちたかの初動調査が速くなる

## BDD受け入れシナリオ

```gherkin
Scenario: panic 失敗がサマリ JSON で件数として数えられる
  Given panic を起こすファイルと通常失敗のファイルを含むバッチがある
  When --format json で実行する
  Then サマリ JSON の panic 件数フィールドには panic したファイル数が入る
  And panic しない通常失敗はそのフィールドに数えられない

Scenario: 構造化エラーから panic 発生位置が追える
  Given 不正形 PDF がサードパーティクレートで panic する
  When 失敗が構造化エラーへ変換される
  Then panic メッセージに加えて発生位置（panicked at src/...:line:col）が JSON と GUI エラー文言から確認できる
  And デフォルト panic フックの stderr 出力は変更されない

Scenario: panic が 0 件の JSON は docs の記載どおりである
  Given panic しない正常なバッチがある
  When --format json で実行する
  Then docs に明記された panic 0 件時のフィールド挙動（常時 0 出力または省略）どおりの JSON が出力される
  And その他のキー構成は変更されない
```

## 受け入れ基準
- [x] バッチサマリ JSON に panic 件数を追加する → フィールド名 `panicked`（実装記録参照・`docs/cli.html#json-output` に記載。golden は panic 0 件契約により byte-identical 維持・キー不在 assert を追加）
- [x] panic 発生位置（`panicked at src/…:line:col`）を構造化エラーへ含める → panic hook（既存フックへチェーン・デフォルト stderr 出力不変）+ thread-local 記録、`PdfukeiError::Panic { message, location }` と JSON `panic_location` へ反映（単体 3 件＋注入統合テストで pin）
- [x] `docs/cli.html#json-output` を最新化する → panic 0 件時は `panicked` キー自体を省略する旨を明記（キー並びも記載）
- [x] golden テスト（`tests/e2e/e2e_cli.rs` のバッチ系 golden）を新契約へ更新する → 0 件省略を選んだため golden 定数は 1 バイト未変更（byte-identical）。契約の doc コメント追記＋`panicked` / `panic_location` キー不在 assert を 4 箇所追加
- [x] GUI 側の panic エラー文言（`gui/src-tauri/src/error_format.rs:141-142`）も panic 発生位置を含む形へ更新する → `（発生位置: {location}）` 追記（位置なし時は従来文言）。CLI の Text・エラー文言は不変
- [x] `CHANGELOG.md` に JSON 契約拡張を記載する → `[Unreleased]` に `### Added` を新設。README は JSON キー構成の記載なし → 同期不要（実装記録「README の判断」）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（ci: 962/962 passed・EXIT=0。e2e-app: GUI E2E passed・EXIT=0。いずれも 2026-12-29 実施）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- panic を起こす fixture は不安定なため、e2e では panic 0 件の JSON 契約（既存 golden の更新・`GOLDEN_BATCH_SUCCESS_JSON` e2e_cli.rs:2337 等）と Text 出力の不変を確認する。panic 件数 > 0 の検証は統合（注入）で行う
- GUI 文言変更は `make e2e-app`（.app バンドル E2E）で確認する

### 統合テスト
- panic 注入（PBI 23 で抽出した per-file 単位があれば流用）で、panic 失敗がサマリの panic 件数へ数えられ通常失敗と区別されることを検証する
- panic 発生位置が構造化エラーへ含まれることを注入テストで検証する（位置は注入箇所で決定的だが、環境差に弱い完全 pin は避け「位置情報が取り出せる」レベルの assert も許容）

### 単体テスト
- panic_guard の位置記録（hook / payload ラッパー）の単体テスト: 注入 panic の位置が取り出せること・デフォルトフックの stderr 出力が変わらないこと
- report.rs のサマリ JSON 構築の単体テスト: panic 件数フィールドの有無と値（panic 0 件時を含む）

## 実装アプローチ
- **Outside-In**: docs と golden が要求する JSON 契約（0 件時の挙動を含む）を先に定義 → golden を Red で更新 → panic 件数集計と位置記録の実装で Green → GUI 文言と CHANGELOG で完成
- **Red-Green-Refactor**: サマリ構築（report.rs:221-231）への panic 件数の渡し方は `ReportEvent::BatchSummary` / `RenderedReport` の拡張。位置記録は panic_guard 内で完結させ呼び出し側の変更を最小にする
- 縦スライス順:
  1. ベースライン
  2. JSON 契約の決定（フィールド名・0 件時の挙動）と docs/cli.html 草案
  3. golden 更新（Red）→ panic 件数集計の実装（Green）
  4. panic 発生位置の記録（panic_guard.rs）と構造化エラーへの反映
  5. GUI 文言更新（error_format.rs）→ `make e2e-app`
  6. CHANGELOG 記載 → `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 23・24・25 の後に実施（`src/main.rs`・`src/report.rs` 共有）。`docs/cli.html` は PBI 34 が guard を追加するため本 PBI では内容更新のみ。PBI 30・33 が report.rs / main.rs の re-export と `format!("{err:#}")` の残置を扱うため、本 PBI の実装はその refactor と衝突しない最小構成にする
- テスタビリティ: 位置記録は thread-local + panic hook（または payload ラッパー）で標準ライブラリのみ。新規依存追加禁止
- 非機能要件: 意図的な JSON 契約拡張（Text 出力・既存 CLI エラー文言は不変）。`panic = "abort"` 追加禁止（unwind + hook 前提）

## 実装者向け注記

### 現状コードの確認（レビュー時に確認済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "batch_error_json|BatchSummary|BatchRunFileFailed" src/report.rs
rg -n 'format!\("\{err:#\}"\)' src/main.rs
rg -n "panic_payload_message|catch_unwind" src/panic_guard.rs
rg -n "unexpected panic while processing" src gui/src-tauri/src
rg -n "json-output" docs/cli.html
rg -n "GOLDEN_BATCH" tests/e2e/e2e_cli.rs
```
確認結果:
- サマリ JSON は report.rs:226-231（`total_files` / `succeeded` / `failed` / `results` のみ）。失敗エントリは `batch_error_json`（:404-417）で panic と通常失敗が同型
- panic メッセージは `format!("{err:#}")`（main.rs:485, :556）経由で `PdfukeiError::Panic`（error.rs:219-220・接頭辞付き Display）として文字列化
- GUI 文言は error_format.rs:141-142。網羅テスト（:153）と panic テスト（:315 付近）が pin
- golden は e2e_cli.rs:2337（成功）/ :2351（mixed）/ :2375（dry-run・JSON）。いずれも panic を含まない

### 実装手順
1. ベースライン取得
2. JSON 契約の決定（フィールド名・panic 0 件時の挙動）→ docs/cli.html#json-output 更新
3. golden 更新（Red）→ panic 件数の集計経路実装（Green。`run_batch` から `ReportEvent::BatchSummary` への panic 件数渡しを追加）
4. panic 位置の記録（panic_guard.rs: hook ベースの thread-local または payload ラッパー）と `PdfukeiError::Panic` への反映
5. GUI 文言更新（error_format.rs + 関連テスト）→ `make e2e-app`
6. CHANGELOG 記載 → `RUSTC_WRAPPER="" make ci`

### 落とし穴
- panic 件数フィールドを常時出力にすると panic 0 件の golden（`GOLDEN_BATCH_SUCCESS_JSON` 等）が全て変わる（契約拡張の範囲が大きくなる）。0 件時に省略すれば panic 0 件出力は byte-identical 維持。どちらを選んでも docs に明記し CHANGELOG に記載すること
- 位置情報を message に埋め込む場合、接頭辞 `unexpected panic while processing:` に依存する既存テスト・文字列照合が壊れ得る。接頭辞は維持し位置は追記の形にするか、構造化フィールドにするかを docs に記録する
- thread-local 位置記録は speculative 実行など複数スレッドで「どのスレッドの位置か」が曖昧になる。catch したスレッドの位置を優先する等の方針を doc に記録する
- GUI 文言変更は error_format.rs の網羅テスト（:153）と panic 固有テスト（:315 付近）の更新が必要。CLI 側の文言は変えない（共通制約）
- `make e2e-app` は .app バンドル構成の E2E で時間がかかる。GUI crate 変更時のみ必須
- serde_json のキー順は preserve_order 非有効化に依存する（PBI 34 の V2-10 指摘）。golden 更新時にキー追加位置が可読性に影響する点に注意
- panic 件数の追加で Text 出力を変えないこと（panic 件数は JSON のみ。Text は従来どおり）

## 実装記録（2026-12-29 実装者）

### JSON 契約の決定
- **フィールド名**: サマリに `panicked`（panic で失敗したファイルの件数。`failed` の部分集合）。PBI 例のとおり panic 由来失敗を直接表す名前を採用
- **panic 0 件時の挙動**: **`panicked` キー自体を省略**。根拠: panic を含まない出力（単一入力・正常バッチ・golden 全種）を byte-identical に保てるため、既存消費者・golden への影響が最小になる。PBI 落とし穴節の推奨（省略）に従い、常時出力（契約拡張が panic 0 件の出力すべてに波及）は不採用。docs/cli.html#json-output と CHANGELOG に明記済み
- **panic 発生位置**: per-file 失敗エントリの構造化フィールド `panic_location`（`src/…:line:col` 形式）。**`error` 文字列には埋め込まない**。根拠: Text の `Failed:` 行と CLI エラー文言（`unexpected panic while processing:` 接頭辞）を不変に保つため（文言変更は GUI のみ許容という受け入れ基準）。serde_json 既定（BTreeMap・アルファベット順）のキー並びで、`panicked` は `failed` と `results` の間、`panic_location` は `output_pages` と `split_count` の間に並ぶ（docs に記載済み）

### panic 位置の記録方式
- panic hook（`take_hook`/`set_hook` で既存フックへチェーン・デフォルト stderr 出力は不変）+ thread-local スロット。`catch_panic` が `PdfukeiError::Panic { message, location }` へ載せる。`catch_panic_with` のシグネチャは不変（speculative 等の既存呼び出し元に影響なし）
- **スレッド方針**: 「catch したスレッド上で記録できた位置」のみ帰属。フックは panicking スレッドのスロットに書き、catch 側は自分のスレッドのスロットだけ読む。第三者クレートのワーカースレッドで panic した場合、その位置はワーカーのスロットに留まり、再送出（`join().unwrap()` 等）されて初めて catch 側の再送出位置が記録される。スレッド横断の推測は「誤った位置は位置なしに劣る」ため不採用（`src/panic_guard.rs` のモジュール doc に記載）
- catch 開始時にスロットをクリアし、自クロージャの panic 以外の位置（stale・別スレッド）が混入しない構造。単体テスト 3 件で pin

### RED → GREEN
- RED: 新契約を要求する unit/統合テストを実装前に実行 → 14 件のコンパイルエラー（`BatchSummary` に `panicked` 無し・`batch_error_json` 2 引数・`Panic` が tuple variant 等）を記録
- golden は panic 0 件契約により**無変更**（byte-identical）。したがって「golden 更新が先に落ちる」RED は e2e では発生せず、代わりに golden への panic 0 件キー不在 assert（実装前から Green・byte-identical の正の検証）と、panic > 0 経路の unit/統合テスト（コンパイル RED）で RED/GREEN を記録。0 件省略を選んだ場合の構造的な結果であり、意図的な判断として記録する
- 負の検証 (a): `tally.panicked += 1` を一時無効化 → 注入統合テスト 2 件が「the panic must be counted in the machine-readable panic tally」「only the contained panic counts in panicked」で失敗。復元済み
- 負の検証 (b): hook の位置記録を一時無効化 → panic_guard の位置テスト 3 件が「must record」「second panic must record」等で失敗。復元済み（コミットには含めない）

### テスト件数差分
- 実施前 955 件（workspace 全体・nextest）→ 実施後 962 件（+7: report.rs +2、panic_guard.rs +3、main.rs +1、error_format.rs +1）。既存テストの削除・緩和なし

### golden 更新
- **差分理由**: golden 定数は 1 バイトも変更していない。panic 0 件省略契約により既存出力は不変であり、`GOLDEN_BATCH_SUCCESS_JSON` / `GOLDEN_BATCH_MIXED_JSON` / `GOLDEN_BATCH_DRY_RUN_JSON` の doc コメントに契約を追記し、対応する e2e 4 箇所に `panicked` / `panic_location` キー不在 assert を追加した（新契約の正の検証）

### README の判断
- README に JSON キー構成の記載なし（`--format` オプション説明と各機能の `--dry-run --format json` 言及のみ。キー構成の SSOT は docs/cli.html#json-output）→ 同期不要と判断

### その他
- `ReportEvent` の失敗バリアントに `panic_location: Option<&str>`、`BatchSummary` に `panicked: usize` を追加（report.rs テスト・main.rs テストの構築箇所のみ更新）。`format!("{err:#}")` の位置・形は PBI 33 の対象のため触らない（main.rs への変更は最小限）
- GUI は `error_format.rs` のみ変更（`gui/src-tauri/src/tests.rs` の panic 構成テストは contains ベースのため無変更で通過）。CLI 側の文言・exit コード・Text 出力は不変

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（panic 件数のサマリ集計）= 統合注入テスト `batch_loop_contains_injected_panic_as_per_file_failure_and_continues`（拡張）＋ `batch_summary_distinguishes_panic_failures_from_regular_ones`（新規・main.rs）。シナリオ 2（発生位置の構造化）= panic_guard 単体 3 件（位置記録・スレッド分離・stale 防止）＋ 統合注入テストの位置 assert ＋ GUI 単体 `gui_panic_error_includes_the_recorded_position_and_stays_japanese`。デフォルトフック stderr 不変は実バイナリの既存 e2e（`e2e_cli_*_closed_stdout_print_panic_*` が hook チェーン越しに `failed printing to stdout` を assert）で回帰保護。シナリオ 3（panic 0 件時の docs 挙動）= e2e golden 4 箇所へ `panicked` / `panic_location` キー不在 assert を追加（byte-identical の正の検証）
- [x] 受け入れ基準をすべて満たす（JSON 契約決定の docs 記録を含む・下記実装記録参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前 955 件 → 実施後 962 件・+7。既存テストの削除・緩和なし。golden 定数は panic 0 件契約により 1 バイトも変更せず、assert のみ追加）
- [x] `RUSTC_WRAPPER="" make ci` 全緑・`make e2e-app` 全緑（ci: 962/962 passed・EXIT=0、e2e-app: GUI E2E passed・EXIT=0）
- [x] ドキュメント更新済み（`CHANGELOG.md` に JSON 契約拡張を記載・`docs/cli.html#json-output` 最新化・README は JSON キー構成の記載なしと確認し判断を記録 → 下記実装記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
