# PBI: preview 公開レンダリング API のバリアント増殖とデッド露出の棚卸し

> **ステータス**: **DONE**（2026-12-29 実装・検証完了）
> **ラウンド**: 大局的コード改善ラウンド6（2026-12-29）— 台帳: [2026-12-29-00-backlog-holistic-improvement.md](2026-12-29-00-backlog-holistic-improvement.md)

## ユーザーストーリー
preview・OCR・splitter の公開 API を使う保守者として、呼ばれていない公開バリアントを降格し「どれが本番経路か」を doc で可視化したい、なぜなら「単数/複数 × bytes/PNG × progress あり/なし × 比較/非比較」の積バリアントが pub のまま残り、プレビューに新パラメータ（進捗の新フィールド・DPI 軸等）を足すたびにバリアントが積で増えて re-export と doc 行が肥大し、デッド pub が読み手に「どれが本番経路か」を毎回 grep させているから

## 優先度
- 台帳: PBI 09（RICE 3.0: R3 I1 C1.0 E1 / 出所: SoC レビュー テーマ1）
- 依存関係: **PBI 07・08 完了後**（チェーン B: 07 → 08 → 09。3 PBI とも preview/render.rs を触るため完全直列・07 のヘルパ化と 08 の cap 適用が済んだ後に降格作業を行う）。splitter.rs も触るため PBI 05 の後でもある。実行順 9・バッチ B4
- 分類: refactor（byte-identical・降格 + doc のみ）

## 背景（レビュー確定事項・2026-12-29 実測）
- PBI-06（2026-12-27-06）で内部は `CleanPreviewRequest<'a>` に統一されたが、公開面は積バリアントが `pub` のまま残り、`src/preview/mod.rs:24-35` が render 14 バリアントを re-export している
- `src/preview/render.rs` の pub バリアント 14: :244, :255, :267, :284, :301, :318, :437, :454, :469, :485, :516, :533, :587, :604 ＋ pub(crate) 2（:501, :626 の backend 注入版）
- **本番使用 3**: `render_page_preview_png`（:244・`gui/src-tauri/src/preview.rs:89`）・`render_cleaned_pages_preview_png_with_progress`（:318・gui :149）・`render_cleaned_comparison_page_preview_png_with_progress`（:454・gui :248）
- **完全デッド**（本番・統合テストとも外部呼び出し 0・非 progress 版実装内からの委譲のみ）: `render_cleaned_page_preview_png_bytes_with_progress`（:533・委譲点 :522）、`render_cleaned_pages_preview_png_bytes_with_progress`（:604・:593）、`render_cleaned_comparison_page_preview_png_bytes_with_progress`（:485・:475）
- 実測補足: `render_cleaned_page_preview_png_with_progress`（:284）も直接呼び出し 0（:273 の非 progress 版実装内委譲のみ・その非 progress 版自体が統合テスト専用）→ 実装時の grep 再確認で分類する
- **統合テスト専用 7 種**: `render_page_preview_png_bytes`（:255・tests/integration/integration_test.rs:361）・`render_cleaned_page_preview_png`（:267・gui tests と clean_single_page_size・clean_geometry_parity）・`render_cleaned_pages_preview_png`（:301・preview/tests.rs:402・gui tests.rs:2238）・`render_cleaned_comparison_page_preview_png`（:437・gui tests.rs:2299/:2315）・`render_cleaned_comparison_page_preview_png_bytes`（:469）・`render_cleaned_page_preview_png_bytes`（:516）・`render_cleaned_pages_preview_png_bytes`（:587）— 後半 3 種は preview/tests.rs が多数使用
- 同型の露出過多（ocr）: `src/ocr/mod.rs` の `extract_ocr_from_pdf_file`（:232・grep 実測で呼び出し 0）→ `extract_ocr_on_split_document`（:254・:245 の未使用関数内委譲のみ・内部で :260 から `_with_progress` に委譲）の完全デッドチェーン。`extract_ocr_on_rendered_pages`（:346）と `extract_ocr_on_rendered_pages_with_cancel`（:357）は ocr/mod.rs 内部からしか呼ばれない（:352 委譲・:304 本番チェーン・inline テスト :478/:551/:583/:650）
- 同型の露出過多（splitter）: `src/splitter.rs:544` `split_pdf_bytes_with_cancel` — 本番呼び出しは :379（`split_pdf_bytes` 実装内の `None` 委譲）のみで、統合テスト（clean_dewarp・speculative・architecture_guard）が生存させている
- 同型の露出過多（speculative）: `src/speculative.rs` の `speculative_thread_count`（:705・本番内部使用 :419）・`ocr_model_ready_locally`（:714・本番 :776）・`empty_split_report`（:800・本番 :821）— `pub` だが本番の外部呼び出し 0（統合テスト tests/integration/speculative.rs:67/:710/:755/:761・gui/src-tauri/src/tests.rs:2365・inline テストが使用）
- 統合テスト専用のその他: `read_page_effective_box`（splitter.rs:861）/ `read_page_rotation`（:874）— 本番チェーン :892/:897 から使用・統合テスト（clean/orientation.rs・clean_dewarp.rs:21）も使用

## ビジネス価値
- 「どれが本番経路か」が doc だけで識別でき、新規参入者の理解コストと毎回の grep 作業が減る（測定方法: preview pub 14 バリアントが「本番 3 + 統合テスト専用（doc 明記）+ pub(crate) 降格」に整理され、re-export（preview/mod.rs:24-35）の対象が縮小したこと）
- プレビューに新パラメータを足すとバリアントが積で増える経路が抑制される（測定方法: 降格後も gui/tests/*.test.mjs・tests/guards/*・golden 全件が green であること、pub 関数の新規増加が 0 であること）

## BDD受け入れシナリオ

```gherkin
Scenario: 完全デッドの公開関数がクレート外から呼べなくなる
  Given 本番・統合テストとも呼び出し 0 の preview 3 種と ocr デッドチェーン・ocr 内部完結 2 種がある
  When それらを pub(crate) に降格する
  Then クレート内の既存委譲とテストは無変更で green する
  And 出力 PDF/PNG バイト・CLI/JSON 契約は 1 バイトも変わらない

Scenario: 統合テスト専用 API の役割が doc で可視化される
  Given 統合テスト専用の pub 関数（preview 7 種・splitter cancel 系・speculative ヘルパー 3 種等）がある
  When doc コメントに一貫形式で「本番経路: XXX ／ 統合テスト用」を追記する
  Then 読み手は doc だけで本番経路 3 種を識別できる
  And 関数のシグネチャ・可視性・呼び出し側は変更されない

Scenario: 本番経路の呼び出しは無変更である
  Given GUI が preview 3 種を直接呼んでいる（gui/src-tauri/src/preview.rs:89・:149・:248）
  When 降格と doc 追記を行う
  Then GUI の呼び出し行と出力 PNG バイトは不変で GUI テストが green する
```

## 受け入れ基準
- [x] 完全デッド（preview 3 種 :485/:533/:604・ocr の :232/:254 チェーン）が `pub(crate)` に降格されている（委譲層としての実装共有は維持） → コミット `82f27c9`。preview 3 種（render_cleaned_page_preview_png_bytes_with_progress・render_cleaned_pages_preview_png_bytes_with_progress・render_cleaned_comparison_page_preview_png_bytes_with_progress）+ ocr 4 種を降格（ocr は `extract_ocr_on_split_document` に加え root `extract_ocr_from_pdf_file` も `pub(crate)` + `#[allow(dead_code)]` に降格・本番・テストとも呼び出し 0 のため・削除候補として doc 記録）。降格対象ごとに rg 全リポジトリで再確認し「定義・doc・実装内委譲点・re-export・inline テスト」のみで外部呼び出し 0 を確認
- [x] ocr 内部完結 2 種（`extract_ocr_on_rendered_pages` :346・`_with_cancel` :357）が `pub(crate)` に降格されている → `extract_ocr_on_rendered_pages` は `#[cfg_attr(not(test), allow(dead_code))]` 付きで降格（inline 単体テストからのみ使用のため非テストビルドの dead_code を抑止）・`extract_ocr_on_rendered_pages_with_cancel` も降格
- [x] 統合テスト専用（`split_pdf_bytes_with_cancel`、`read_page_effective_box` / `read_page_rotation`、speculative ヘルパー 3 種、preview tests 専用 7 種）が `pub` 維持で、doc コメントに一貫形式「本番経路: XXX ／ 統合テスト用」の注記を持つ → 13 種に追記（preview 7 種・splitter 3 種〔split_pdf_bytes_with_cancel＝本番経路 split_pdf_bytes・read_page_effective_box / read_page_rotation＝本番経路 resolve_page_info〕・speculative 3 種〔speculative_thread_count＝SpeculativeManager::new・ocr_model_ready_locally＝run_local_speculative_stage_with_backend・empty_split_report＝本番経路なし〕）
- [x] `render_cleaned_page_preview_png_with_progress`（:284）の分類（降格 or 統合テスト専用 doc）を grep 再確認の上で決定し、判断を記録している → 降格と判断。直接呼び出し 0（:274 の非 progress 版実装内委譲のみ・その非 progress 版自体が統合テスト専用）につき bytes 系 3 種と同型の「pub 統合テスト専用 ← pub(crate) 実装共有」構造に統一（判断記録は下記実装記録・行番号は実装時点 :285）
- [x] 本番 3 種（gui preview.rs:89/:149/:248）の呼び出し・出力 PNG バイトが不変 → gui が参照する本番 3 種は無変更で `cargo check -p pdfukei-gui` 通過。シグネチャ・実装・エラー文言・IPC 名不変（byte-identical）
- [x] gui/tests/*.test.mjs・tests/guards/*・golden 全件が無変更で green → 全体 `RUSTC_WRAPPER="" make ci` 1,001/1,001 passed（JS 335・shell・JSON 検査込み・EXIT=0）+ `make e2e-app` GUI E2E passed（EXIT=0）
- [x] 既存テストの削減・緩和がない（実施前後のテスト件数を記録） → `cargo test -p pdfukei --lib preview::` 26 passed・ocr:: 102 passed（削減・緩和なし）。ラウンド全体は 969 → 1,001 passed（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed（fmt / clippy `-D warnings` / JS 335・shell・JSON 検査込み・EXIT=0）。`make e2e-app` も GUI E2E passed（EXIT=0）

## テスト戦略
- **parity/golden を先に pin してからリファクタする**: 変更前に現行全テストの green をベースライン記録する。降格は可視性のみの変更で出力に触れないため、新規 functional テストは原則不要
- **実装時の grep 再確認手順（「外部呼び出し 0」の証明）**:
  1. 降格候補ごとに `rg -n "<関数名>" src gui/src-tauri tests` を実行する
  2. ヒットが「定義・doc コメント・実装内委譲点・preview/mod.rs の re-export・inline テスト」のみであることを目視確認する
  3. 確認できたものだけを降格する（:284 を含めて再判定し、判断を PBI に記録）
  4. 降格後に `cargo check` が通ること（外部参照残置があればコンパイルエラーで検出される）を確認する
- **guard**: `tests/guards/architecture_guard.rs` は `split_pdf_bytes_with_cancel`（:919・:1097）を使用するため、同関数は降格せず `pub` 維持 + doc 明記とする。`cli_help_parity`・report golden は CLI 契約を pin（本 PBI では無変更）
- **統合**: gui/src-tauri/src/tests.rs が使用する preview 関数（`render_page_preview_png`・`render_cleaned_page_preview_png` 等）は `pub` 維持で影響なし。`gui/tests/*.test.mjs` と golden 全件 green で終了する
- **byte-identical の検証方法**: golden 定数・出力 PDF/PNG の無変更 + `make ci` 全緑。diff が「可視性キーワード（pub → pub(crate)）・doc コメント追記・re-export 行の縮小」のみに収束していることを確認する

## 見積もり
- 1 SP（降格 + doc 追記のみ。設計判断は「どれを降格するか」の分類だけで、既存 grep 実測が対象をほぼ確定させている）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（完全デッドがクレート外から呼べない）= 降格合計 8 種（preview 4 + ocr 4）・クレート内の既存委譲とテストは無変更で green（preview:: 26 passed・ocr:: 102 passed）・シナリオ 2（doc 可視化）= 統合テスト専用 13 種に一貫形式「本番経路: XXX ／ 統合テスト用」を追記・シナリオ 3（本番経路無変更）= gui 本番 3 種無変更で `cargo check -p pdfukei-gui` 通過（IPC 名不変）
- [x] 受け入れ基準をすべて満たす（上記 evidence・下記実装記録参照）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → preview:: 26 passed・ocr:: 102 passed（削減・緩和なし）。ラウンド全体は 969 → 1,001 passed（+32）
- [x] `RUSTC_WRAPPER="" make ci` 全緑 → 1,001/1,001 passed・EXIT=0。`make e2e-app` GUI E2E passed・EXIT=0（いずれも 2026-12-29 実施）
- [x] ドキュメント更新済み（ユーザー向け変更は README.md・CHANGELOG.md を確認・内部 refactor でユーザー向け変更がなければ判断を記録） → 統合テスト専用 13 種に本番経路の doc 注記・デッド API には削除候補を doc 記録。ユーザー向け挙動は不変（byte-identical・IPC 名不変）→ README.md・CHANGELOG.md は更新なしと判断（下記実装記録）
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-29）

- コミット: `82f27c9`（ブランチ feat/holistic-improvement-2026-12-29・作業ツリー クリーン）
- 変更の性質: 可視性キーワード・doc 追記・re-export 縮小 + lint 属性 1 行のみ（byte-identical）
- 降格（pub → pub(crate)）合計 8 種:
  - preview 4 種: render_cleaned_page_preview_png_bytes_with_progress・render_cleaned_pages_preview_png_bytes_with_progress・render_cleaned_comparison_page_preview_png_bytes_with_progress・render_cleaned_page_preview_png_with_progress（:285・判断案件・下記判断記録）
  - ocr 4 種: extract_ocr_on_split_document・extract_ocr_on_rendered_pages（`#[cfg_attr(not(test), allow(dead_code))]` 付き・inline 単体テストからのみ使用のため非テストビルドの dead_code を抑止）・extract_ocr_on_rendered_pages_with_cancel・デッドチェーン root `extract_ocr_from_pdf_file`（:232・本番・テストとも呼び出し 0 のため受け入れ基準どおり `pub(crate)` + `#[allow(dead_code)]` に降格・削除候補として doc 記録）
- re-export 縮小: `src/preview/mod.rs` の re-export から降格 4 名を削除（15 名 → 縮小）
- 判断記録（受け入れ基準の判断案件）: `render_cleaned_page_preview_png_with_progress`（:285）は直接呼び出し 0（:274 の非 progress 版実装内委譲のみ・その非 progress 版自体が統合テスト専用）のため降格と判断。bytes 系 3 種と同型の「pub 統合テスト専用 ← pub(crate) 実装共有」構造に統一
- doc 注記（一貫形式「本番経路: XXX ／ 統合テスト用」）13 種:
  - preview 7 種: render_page_preview_png_bytes・render_cleaned_page_preview_png・render_cleaned_pages_preview_png・render_cleaned_comparison_page_preview_png・render_cleaned_comparison_page_preview_png_bytes・render_cleaned_page_preview_png_bytes・render_cleaned_pages_preview_png_bytes
  - splitter 3 種: split_pdf_bytes_with_cancel（本番経路: split_pdf_bytes）・read_page_effective_box / read_page_rotation（本番経路: resolve_page_info）
  - speculative 3 種: speculative_thread_count（SpeculativeManager::new）・ocr_model_ready_locally（run_local_speculative_stage_with_backend）・empty_split_report（本番経路: なし）
- grep 再確認: rg 全リポジトリで降格対象ごとに実施し、全員「定義・doc・実装内委譲点・re-export・inline テスト」のみで外部呼び出し 0 を確認
- byte-identical: シグネチャ・実装・エラー文言・IPC 名不変。検証: cargo check 0/0・`cargo test -p pdfukei --lib preview::` 26 passed・ocr:: 102 passed（削減緩和なし）・gui が参照する本番 3 種は無変更で `cargo check -p pdfukei-gui` 通過
- ドキュメント判断: ユーザー向け挙動は不変（byte-identical・IPC 名不変）→ README.md・CHANGELOG.md は更新なし
