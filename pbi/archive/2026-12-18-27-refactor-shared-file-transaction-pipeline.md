# PBI: CLI/GUI に二重実装された1ファイル処理トランザクションを共有パイプラインへ抽出する

優先度: 実行順位8 / RICE 2.88（Reach 8 × Impact 2 × Conf 0.9 / Effort 5）
依存: PBI-25（オプション境界整理後）・PBI-26（出力ページ計画の整理後）推奨だがソフト依存。単独着手も可

## ユーザーストーリー

保守担当者として、分割→OCR→AI提案→リネーム→上書き検証→埋め込み→保存という1ファイル処理の流れを core の1箇所で管理し、CLI と GUI の挙動差分や修正漏れをなくしてほしい。なぜなら同じ処理が両フロントエンドに個別実装され、片方だけに修正が入る差分が実際に発生しており、進捗・キャンセル・キャッシュ・エラー処理の変更が複数箇所に分散しているからだ。

## 背景

- CLI 側は `src/main.rs` の `run_single`（`src/main.rs:127-216`）、`resolve_suggestion` / `resolve_real_output`（`src/main.rs:239-311`）、`inspect_dry_run`（`src/main.rs:322-374`）、`run_batch`（`src/main.rs:375-552`）、`split_and_extract_ocr` / `embed_and_save`（`src/main.rs:554-608`）が1ファイル処理を個別に実装している。
- GUI 側は `gui/src-tauri/src/main.rs` の `process_single_file`（`gui/src-tauri/src/main.rs:1309-1605`）、`suggest_metadata_impl`（`gui/src-tauri/src/main.rs:1714-1840`）、`process_batch`（`gui/src-tauri/src/main.rs:1025-1214`）が同じ流れを独自実装している。PBI-18（`pbi/archive/2026-12-18-18-fix-gui-cache-consumed-before-guards.md`）では GUI だけに投機キャッシュ復元・上書きガード順序・OCR 埋め込み順序の修正が入った。
- 共有層 `src/pipeline.rs:23-75` は `extract_ocr_after_split` / `embed_ocr_text_layer` / `apply_ai_metadata` / `save_document` / `metadata_pages` という薄いラッパーのみで、処理順序・検証・キャッシュ復元・失敗時のロールバックを管理していない。
- 結果として、上書きガードのタイミング、AI リネーム後の最終検証、AI/OCR 失敗時の投機キャッシュ復元、透明テキストの埋め込み順序、エラー文言・進捗通知の規則が CLI と GUI に重複し、片方の修正がもう片方へ伝播しない。

## ビジネス価値

- CLI と GUI で同じ入力・オプション・AI/OCR 設定に対して同じ出力 PDF・メタデータ・上書き拒否結果が得られ、挙動差分による利用者混乱とサポート負担をなくす。
- 1ファイル処理の順序・検証・失敗時ロールバック（投機キャッシュ復元を含む）の変更が core の1箇所で完結し、今後の機能追加やバグ修正の伝播漏れを防ぐ。
- 進捗・キャンセル・通知・保存を注入点（コールバック/trait）に分離することで、Tauri の `AppHandle` に依存せず core ロジックを単体・統合テストしやすくする。
- 測定方法: 共有トランザクションの統合テストで CLI/GUI 両アダプタが同一結果・同一エラー種別・同一キャッシュ状態遷移を返すこと、`make ci` の既存 E2E/パリティテストが継続してパスすること。

## BDD受け入れシナリオ

```gherkin
Scenario: CLI と GUI が同じ入力・オプション・AI/OCR設定で同じ結果を返す
  Given 同じ見開き混在 PDF、同じ分割・清書・OCR・AI 提案設定がある
  When  CLI の単体/バッチ実行と GUI の単体/バッチ処理をそれぞれ実行する
  Then  出力 PDF のページ構成・画像 SHA-256・埋め込みメタデータ・OCR 透明テキストが一致する
  And    上書き拒否時はどちらも同じ検証順序と同じ拒否結果になる

Scenario: 上書きガード失敗や AI 失敗時に投機キャッシュが復元される
  Given 投機キャッシュに Ready な分割・清書結果があり、出力先には既存ファイルがあるか AI 提案が失敗する設定である
  When  共有トランザクションが最終上書き検証または AI 提案で失敗する
  Then  エラーが呼び出し元へ返り、消費した投機キャッシュは元のキー・内容で復元される
  And    同じ入力での再試行は再計算せず復元済みキャッシュを再利用する

Scenario: キャンセル・進捗が共有処理からフロントエンドへ通知される
  Given 複数ファイルまたは複数ページの処理を実行中である
  When  共有トランザクションが分割・OCR・AI 提案・保存の各段階を進める
  Then  注入された進捗コールバックを通じて CLI はテキスト/JSON 契約を、GUI は既存の進捗イベント名・ページ数・メッセージを従来どおり受け取る
  And    注入されたキャンセル判定が真になった時点で処理が中断され、途中保存や壊れた出力ファイルが残らない
```

## 受け入れ基準

- [x] 1ファイル処理の中心フロー（入力読込・投機キャッシュ取得→分割→OCR抽出→AI提案・リネーム→上書き検証→OCR/AI埋め込み→保存）を `src/pipeline.rs` または配下の core モジュールへ抽出する
- [x] Tauri の `AppHandle` や CLI の表示処理に依存しないよう、進捗・キャンセル・通知・キャッシュ復元・エラー整形を trait またはコールバック等の注入点にする
- [x] CLI の `run_single` / `run_batch` / `inspect_dry_run` と GUI の `process_single_file` / `suggest_metadata_impl` は薄いアダプタへ置換し、既存のエラー文言・進捗イベント・日本語メッセージ・JSON 契約を維持する
- [x] 上書きガード順序（既定出力の事前検証、AI リネーム後の最終検証）、AI 失敗時のキャッシュ復元、OCR 埋め込み順序、投機キャッシュの1回消費契約を統合テストで固定する
- [x] 既存の CLI/GUI テスト、`tests/e2e_cli.rs`、`tests/speculative.rs`、`tests/architecture_guard.rs`、`make ci` がすべてパスする
- [x] `CHANGELOG.md` を更新する（内部リファクタリングで外部挙動が変わらない場合はその旨を明記する）

## テスト戦略

### E2Eテスト

- CLI の単体・バッチ・`--dry-run`（text/json）で、代表的な PDF に対する出力一覧・メタデータ・エラー文言・終了コードが変更前と一致することを `tests/e2e_cli.rs` 等で確認する。
- GUI バッチ/単体処理の既存 E2E・バックエンドテスト（可能な範囲）で、進捗イベント列・完了メッセージ・エラー文言・`BatchResponse` の JSON 形が変更前と一致することを確認する。

### 統合テスト

- 同じ入力・オプション・OCR/AI 設定（テスト用スタブバックエンド/提案）を CLI アダプタと GUI アダプタへ渡し、出力 PDF のページ構成・画像無劣化（SHA-256）・埋め込みメタデータ・エラー種別が一致するパリティテストを追加する。
- 投機キャッシュ Ready 状態で、既定出力上書きガード失敗・AI リネーム後の最終上書きガード失敗・AI 提案失敗のそれぞれを発生させ、キャッシュが復元され再試行で再利用されること、成功時は1回だけ消費されることを検証する（`tests/speculative.rs` 拡張）。
- 進捗コールバックとキャンセル判定を注入し、段階通知の順序とキャンセル時に保存されないことを検証する。
- `--dry-run` と GUI の提案プレビュー（`suggest_metadata_impl`）の差分仕様（dry-run は外部 AI 提案を表示、GUI プレビューは測定値を汚染しない等）が維持されることを検証する。

### 単体テスト

- 共有トランザクションの段階遷移・上書きガード順序・リネーム解決・エラー時キャッシュ復元を、フロントエンド依存なしのフェイク注入点で単体テストする。
- `OcrMeasurement` の集計（GUI バッチはファイル横断で集計、提案プレビューはローカル計測）と `metadata_pages` の優先規則（OCR 結果優先、なければ PDF 埋め込みテキスト）を単体テストする。
- `tests/architecture_guard.rs` の純 Rust・外部 PDF ライブラリ禁止・GUI ゼロビルド等の不変条件を維持する。

## 実装アプローチ

- **Outside-In / パリティ固定先行**: まず CLI `run_single` / `run_batch` / `inspect_dry_run` と GUI `process_single_file` / `suggest_metadata_impl` の現行挙動を、共有トランザクションへ渡す入力・出力・エラー・進捗・キャッシュ状態のパリティテストで固定する。
- **Red-Green-Refactor を段階分割**: 一度に全部置換せず、(1) 入力読込・分割・出力パス計画と上書き検証順序の共通化、(2) OCR 抽出・埋め込み・AI 提案/メタデータ適用の共通化、(3) 投機キャッシュ取得/復元と進捗・キャンセル注入の共通化、の順で小さく抽出する。各段階で CLI/GUI アダプタは既存シグネチャとメッセージ整形を保ち、内部呼び出しだけを差し替える。
- 共有トランザクションは「処理計画 → 実行 → 失敗時ロールバック」を明示的な型（計画・結果・注入トレイト/コールバック）で表現し、`AppHandle` や `println!`/`eprintln!` を含めない。CLI はテキスト/JSON 出力、GUI は Tauri イベント発火をアダプタ側の注入実装として渡す。
- リファクタリング完了後、重複した旧ヘルパー（`src/main.rs` 側の `split_and_extract_ocr` / `embed_and_save` 等）を整理し、`src/pipeline.rs` を単一の入口にする。

## 見積もり

5 SP

## 技術的考慮事項

- 外部挙動の維持: CLI の `--format json` / text 出力、終了コード、日本語エラーメッセージ、`--dry-run` の `note:` 出力、GUI の Tauri 進捗イベント（ステージ名・`done/total`・メッセージ文言）と `BatchResponse` / `FileProcessResult` の JSON 契約を変えない。
- エラー型と文言: core は `PdfukeiError`（および処理固有エラー）を返し、GUI アダプタは既存の `format_gui_error` を通した文字列整形を維持する。エラー文言のテストがあるため文言の移動だけで変わらないよう注意する。
- 投機キャッシュ: `SpeculativeKey` はオプション境界（PBI-25 の SSOT 化後）と整合させ、`take_or_join` の1回消費契約、失敗時の `restore_cached`、`approx_bytes` 保持、`precomputed_ocr` の受け渡しを共有トランザクション内で明示する。AI 提案がある場合は既定出力の事前検証をスキップし、リネーム後の最終検証で行う順序を守る。
- OCR 計測: `OcrMeasurement` のバッチ集計（GUI は `LAST_BATCH_MEASUREMENT` へ保存）と、提案プレビューがバッチ計測を汚染しないローカル計測の扱いを注入点または戻り値で区別する。
- キャンセル: 既存の GUI キャンセル機構（アプリ終了・リクエスト中断）と CLI の中断点を、キャンセル判定コールバックとして共有処理へ渡す。途中で中断した場合に半端な出力ファイルを作らない（保存は最終段階で原子的に行う既存契約を維持）。
- `--dry-run` と GUI 提案プレビューの差分: dry-run は `SuggestAndRename` を実実行専用として無視し注記を出す、GUI の `suggest_metadata_impl` は提案のみで保存しない等、既存の異なる契約を共有関数へ無理に押し込まず、共有するのは「分割→テキスト取得→文脈抽出→提案解決」の範囲に留める。
- 依存追加の回避: 新規クレート・Tauri 以外の依存は追加しない。`gui/src-tauri` は core クレート `pdfukei` を利用し、共有処理は `pdfukei` 側に置く（GUI 側に core ロジックを残さない）。純 Rust・外部 PDF ライブラリ禁止・GUI ゼロビルドの不変条件を守る。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
grep -n "fn run_single\|fn resolve_suggestion\|fn resolve_real_output\|fn inspect_dry_run\|fn run_batch\|fn split_and_extract_ocr\|fn embed_and_save" src/main.rs
grep -n "fn process_batch\|fn process_single_file\|fn suggest_metadata_impl\|pre_cache_ensure_writable\|restore_cached\|embed_ocr_text_layer" gui/src-tauri/src/main.rs
sed -n '1,80p' src/pipeline.rs
grep -n "take_or_join\|restore_cached\|SpeculativeKey" src/speculative.rs tests/speculative.rs
RUSTC_WRAPPER="" make ci
```

### 確認済みの事実

- CLI の1ファイル処理は `src/main.rs:127-216`（`run_single`）、`src/main.rs:239-311`（`resolve_suggestion` / `resolve_real_output`）、`src/main.rs:322-374`（`inspect_dry_run`）、`src/main.rs:375-552`（`run_batch`）、`src/main.rs:554-608`（`split_and_extract_ocr` / `embed_and_save`）に分散している。
- GUI 側は `gui/src-tauri/src/main.rs:1025-1214`（`process_batch`）、`gui/src-tauri/src/main.rs:1309-1605`（`process_single_file`）、`gui/src-tauri/src/main.rs:1714-1840`（`suggest_metadata_impl`）に同じ流れが独自実装されている。
- `src/pipeline.rs:23-75` は OCR 抽出・透明テキスト埋め込み・AI メタデータ適用・保存・`metadata_pages` の薄いラッパーのみで、処理順序・検証・キャッシュ復元は持たない。
- GUI の `process_single_file` は `pre_cache_ensure_writable` で AI の有無に応じて事前検証を分岐し、`take_or_join` で取得した投機キャッシュを OCR 抽出失敗・AI 提案/リネーム失敗・最終 `ensure_writable_output` 失敗の各経路で `restore_cached` している（PBI-18 の修正）。CLI にはこの投機キャッシュ復元経路がない。
- `tests/speculative.rs`・`tests/e2e_cli.rs`・`tests/architecture_guard.rs` が既存回帰ゲートとして存在する。

### 実装手順

1. 現行 CLI/GUI の挙動（出力・エラー文言・進捗・キャッシュ消費/復元・OCR 計測）を固定するパリティ/回帰テストを先に追加または既存テストの対象を確認する。
2. `src/pipeline.rs` に共有トランザクションの入力計画・結果・注入点（進捗/キャンセル/通知/キャッシュストア）の型を定義し、フェイク注入点で単体テストを書く（Red）。
3. 上書き検証とリネーム解決、分割・OCR 抽出、AI 提案、埋め込み順序、保存、失敗時キャッシュ復元を共有処理へ移し、CLI `run_single` / `run_batch` を薄いアダプタへ置換する（Green）。
4. GUI `process_single_file` / `process_batch` / `suggest_metadata_impl` を同じ共有処理のアダプタへ置換し、Tauri の進捗イベント発火とエラー文字列整形を GUI 側に残す（Green）。
5. 不要になった重複ヘルパーを整理し、`CHANGELOG.md` を更新して `RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- 上書きガードは「AI 提案・リネームが無い場合はキャッシュ消費前に既定出力を検証」「AI リネームがある場合はリネーム後の最終出力を検証」の2段階。順序を入れ替えると投機キャッシュを失敗時に失う（PBI-18 の回帰）。
- `embed_ocr_text_layer` と `apply_ai_metadata` の呼び出し順序、および OCR 抽出を埋め込みより前に行う順序を崩さない。埋め込み順序が変わると出力 PDF の内容や透明テキスト配置が変わる。
- GUI の提案プレビュー（`suggest_metadata_impl`）は出力を書かず、`LAST_BATCH_MEASUREMENT` を汚染しないようローカル計測を使う。共有処理へ寄せる際にバッチ計測を共有すると測定レポートが壊れる。
- GUI の日本語メッセージ・ステージ名（`prepare` / `ocr_model` / `ocr` / `ai` / `save` / `done` 等）とページ数付き進捗はフロントエンド契約。共有 core は文言を持たず、アダプタが組み立てる。
- `run_batch` の JSON は失敗時も `results` に `batch_error_json` を積み、最後に `failed > 0` でエラーを返す。共有化で早期 return して結果配列が欠けないようにする。
- CLI の dry-run は `SuggestAndRename` を無視して text 時に注記を出す。GUI 提案と同一視して外部 AI 呼び出しが増えないようにする。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] 受け入れ基準の全項目を満たす
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後、重複ヘルパー整理済み）
- [x] ドキュメント更新済み（`CHANGELOG.md` の該当箇所）
