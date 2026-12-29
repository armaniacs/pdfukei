# バックログ台帳: 大局的コード改善ラウンド6（2026-12-29）

出所: 2026-12-29 に `holistic-code-review`（DRY / SoC / 拡張性 / 堅牢性・セキュリティ・リソース の 4 観点をサブエージェント並列レビュー）で抽出した改善テーマ 14 件。レビュー詳細レポートは `.holistic-review-tmp/{dry,soc,extensibility,robustness}-2026-12-29.md`（gitignore 済み・file:line 実測済み）。差分スコープ: 直近台帳（2026-12-25〜12-28・13 PBI #177〜#190・graphify 7 PBI・再リファクタ 10 PBI）で処理済みのテーマは再指摘せず、トリガー未発火の保留テーマは触らない。

## スコープと不変条件

- 無劣化クロップ分割（I1）/ ピュア Rust（I3・外部 PDF ライブラリ禁止）/ ゼロビルド GUI（I4・vanilla JS ESM）/ CLI・GUI コアロジック共有（I5）/ CLI ファースト（I6）/ ネットワーク境界（I7）を厳守する。
- fix 型 PBI は「新失敗モードの追加」のみ可（正常系・既存契約は不変）。test 型は実行時コード変更禁止。refactor 型は byte-identical（純移動・re-export・pub(crate) 降格で達成）。
- CLI/JSON 契約、出力 PDF バイト、プレビュー PNG バイト、エラー文言（panic 整形の改善を除く）、ログ文言、DOM ID/class、設定 JSON キー、IPC 名を変更しない。
- 既存の `ON HOLD` PBI（`2026-12-04-01` / `02`）は触らない。
- 未追跡・gitignore 対象の `graphify-out/` と `.holistic-review-tmp/` は変更・コミット対象に含めない。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`。GUI（gui/dist・gui/src-tauri）変更を含む PBI は `make e2e-app` も実行する。

## RICE 表（実行順）

基準（従来ラウンドと統一）: Reach = 1〜10（今後 1 年の保守関与頻度）、Impact = 3 実害 / 2 大 / 1 中 / 0.5 小、Confidence = 1.0 コード確定 / 0.8 設計判断残存、Effort = SP。RICE = R×I×C/E。

| 実行順 | PBI | 候補 | R | I | C | E | RICE | 種別 | 出所 | 状態 |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 01 | GUI バッチ commit 失敗時の speculative cache 復元＋改名幽霊予約解放 | 3 | 3 | 1.0 | 1 | 9.0 | fix | 堅牢性 T3 | **DONE** |
| 2 | 02 | GUI 単一ファイル IPC の panic 包囲（`run_blocking` 足場化） | 3 | 2 | 1.0 | 1 | 6.0 | fix | 堅牢性 T2 | **DONE** |
| 3 | 03 | Layer 2 機能ゲートの網羅的分解化（手書き OR → フラグ構造体） | 2 | 2 | 1.0 | 1 | 4.0 | refactor | 拡張性 T2 | **DONE** |
| 4 | 04 | `OutputFormat` を report.rs へ移動（`report → cli` 依存解消） | 2 | 1 | 1.0 | 1 | 2.0 | refactor | SoC T2 | **DONE** |
| 5 | 05 | `SplitOptions` を splitter/options.rs へ純移動 | 3 | 1 | 1.0 | 1 | 3.0 | refactor | SoC T3 | **DONE** |
| 6 | 06 | `luma_rgb` / `MAX_ANALYSIS_DIM_PX` の detector へ純移動 | 2 | 1 | 1.0 | 1 | 2.0 | refactor | SoC T4 | **DONE** |
| 7 | 07 | hayro レンダリングセッション定形ヘルパ抽出 | 3 | 1 | 1.0 | 2 | 1.5 | refactor | DRY T2 | **DONE** |
| 8 | 08 | レンダースケール上限の統一（巨大 MediaBox abort 貫通防止） | 2 | 3 | 1.0 | 3 | 2.0 | fix | 堅牢性 T1 | **DONE** |
| 9 | 09 | preview 公開 API 棚卸し（デッド pub 降格＋統合テスト用 doc） | 3 | 1 | 1.0 | 1 | 3.0 | refactor | SoC T1 | **DONE** |
| 10 | 10 | GUI バッチ cancel 接続（`cancel_batch` IPC＋停止ボタン） | 4 | 2 | 0.8 | 5 | 1.28 | feat | 堅牢性 T4 | **DONE** |
| 11 | 11 | split 系オプション schema SSOT 化＋`build_split_options` 構造体化 | 3 | 2 | 0.8 | 4 | 1.2 | refactor | 拡張性 T1 | **DONE** |
| 12 | 12 | 逆マッピング回転ジオメトリ＋双線形補間カーネル共有化 | 2 | 1 | 1.0 | 2 | 1.0 | refactor | DRY T1 | **DONE** |
| 13 | 13 | クリーンオプション GUI 結線（el 束縛・イベント配線）の生成化 | 2 | 1 | 0.8 | 3 | 0.53 | refactor | 拡張性 T3 | **DONE** |
| 14 | 14 | OCR 初回ダイアログ radio ≡ `registry()` 一致 guard | 1 | 0.5 | 1.0 | 1 | 0.5 | test | 拡張性 T4 | **DONE** |

## 依存マップと実行順の逸脱理由

純 RICE 順からの逸脱は次の 3 チェーンのみ（依存はスコアより優先）:

- **チェーン A（splitter 系・直列）**: 05 → 11。05 が `SplitOptions` を options.rs へ純移動し、11 がその土台で schema SSOT 化＋`build_split_options` 構造体化を行う。05 (RICE 3.0) は 11 (1.2) より先に実施（先行）。
- **チェーン B（rendering 系・直列）**: 07 → 08 → 09。07 がヘルパ基盤を作り、08（実害 fix・cap 適用）をチェーン内で優先、09（preview/render.rs 降格）を最後に実施。3 PBI とも preview/render.rs を触るため完全直列。09 (3.0) が 08 (2.0) より RICE が上だが、実害 fix のリスク軽減を優先し 08 を先にする。
- **チェーン C（raster.rs・直列）**: 06 → 12。06 が `luma_rgb` を detector へ出し、12 が残った raster.rs に共有カーネルを置く。
- **GUI 依存**: 10 は 02（main.rs）と 01（batch.rs）の後に実施（同ファイル重複）。
- 01 / 02 は gui/src-tauri/src/tests.rs に双方テストを追加しうるため同一バッチにしない。

## バッチ計画（フェーズE・同一ディレクトリ + ファイル排他）

| バッチ | PBI（並列） | 担当ファイルの排他根拠 |
|---|---|---|
| B1 | 02, 03, 04, 06 | gui/main.rs・clean/mod.rs・report.rs+cli.rs・detector/image.rs+enhance/raster.rs — 全排他 |
| B2 | 01, 05, 07 | gui/batch.rs・splitter.rs+options.rs（新設）・rendering 5 ファイル — 全排他 |
| B3 | 08, 10 | rendering 3 ファイル（B2 の 07 完了後）・gui cancel 系（01/02 完了後）— 排他 |
| B4 | 09, 11, 12, 13, 14 | preview 降格・options.rs+output_policy+dto+JS・deskew/post_dewarp/raster・gui/dist JS・guard テスト — 排他 |

- バッチ内境界: 型検査（cargo check）→ lint（clippy `-D warnings` 新規 error 0）→ 担当範囲の軽量テスト。サブエージェントは全体テストを実行しない（同ツリー並走の誤検知防止）。
- 最終ゲート: `RUSTC_WRAPPER="" make ci`（フルスイート）＋ `make e2e-app`（GUI 変更を含むため）。

## 実行結果（2026-12-29）

全 14 PBI をバッチ B1〜B4（B4 は 5 件並列）で実装・統合検証し完了。最終ゲート: `make ci` **1,001/1,001 passed**（ラウンド開始時 969 → **+32**・fmt/clippy `-D warnings`/JS 335/shell/JSON 込み）＋ `make e2e-app` **GUI E2E passed**。既存テストの削除・緩和は 0 件。

- **01（DONE・`50661ab`）**: `process_single_file` の commit Err 時に `restore_consumed_cache` + `RenamedReservation::acquire` bracket（`SingleFileContext::commit` を `&mut self` 化）。GUI テスト +2・負の検証 2 件。正常系の保存名・`_2` 連番契約・出力バイト不変
- **02（DONE・`2de72b7`）**: `run_blocking` を blocking タスク内 `catch_panic` 足場化し、単一ファイル系 IPC 5 種（inspect・preview 3・estimate・suggest ほか付随 2）を包囲。panic 時のみ日本語 Panic 文言＋発生位置へ（新失敗モード）。注入テスト新規・join error テストは新契約へ更新
- **03（DONE・`4a74367`）**: `Layer1/2FeatureFlags` を `CleanOptions` 全 22 フィールド網羅的分解で 1 箇所化（未読フィールドを lint で二重検知）。6,400 組み合わせ pin 無変更で byte-identical、512 組み合わせの Layer1/any pin 追加。ダミーフィールドで E0027・5 箇所特定の負の検証
- **04（DONE・`bb7a62b`）**: `OutputFormat` を report.rs へ純移動（cli.rs に互換 re-export）。`crate::cli` 参照 report.rs 0 件・report golden 13 passed
- **05（DONE・`6b27c4c`）**: `SplitOptions` 群を splitter/options.rs へ逐語純移動（移動区画 diff 完全一致）。テスト無変更 12 passed・splitter.rs 本番 973 → 822 行
- **06（DONE・`bbfe7f3`）**: `luma_rgb`・`MAX_ANALYSIS_DIM_PX` を detector へ純移動し、detector → clean の本番逆参照 2 本を解消（grep 0 件）。clean 側は互換 re-export・利用者コード無変更
- **07（DONE・`2199ed4`）**: `src/render_session.rs` 新設（parse/render/page_at 3 ヘルパ）をコア 5 経路へ適用。`..Default::default()` 複製 6 → 1 箇所。parity pin +3 で byte-identical（variant 2 箇所は不採用を記録）
- **08（DONE・`0cf12aa`）**: `render_scale_for` 共有ヘルパで 3 経路（preview 2400px・orientation 2048px・OCR 4096px）に cap 統一し、16384pt 超での abort 貫通を防止。旧式との sweep 等価（誤差 < 1e-6）で byte-identical・テスト +7・負の検証 3 経路分
- **09（DONE・`82f27c9`）**: preview 4 種・ocr 4 種（デッドチェーン root 含む）を pub(crate) 降格＋「本番経路: XXX ／ 統合テスト用」doc 13 種。シグネチャ・実装・エラー文言不変
- **10（DONE・`7e58507`）**: バッチごと `Arc<AtomicBool>` + `cancel_batch` IPC + 停止ボタン。`take_or_join_cancellable` で join を 50ms ポーリングで協調脱出（負の検証で 32.8s → 即時の差を実証）。JS `batch_cancel.test.mjs` 新規。SIGINT/SIGKILL 時の Drop bypass は台帳限界として併記
- **11（DONE・`6806f21`）**: `SPLIT_OPTION_FIELDS` schema で DEFAULT/sanitize/DOM 生成を SSOT 化、`option_bounds.json` に split 3 フィールド追記（guard 9 passed）、`build_split_options` を `SplitSettings` 構造体化（取り違えを E0027 で検知）。キー順・sanitize 挙動は pin 先行で等価確認。**後続タスク（積み残し記録済み）: split 系の app.js 結線替え**
- **12（DONE・`e1de855`）**: `UprightRotation` + `bilerp4` を `src/clean/resample.rs` へ抽出し deskew/post_dewarp の重複解消。bitwise parity pin +7（172 → 179 green）。f32 サンプラ 2 種は式が異なるため対象外（明記）・raster.rs/protect.rs 無変更
- **13（DONE・`f2a0f87`）**: el 束縛 24 エントリ廃止・change 登録 13 件を schema ループに統合（app.js +15/−47）。行動 pin `clean_binding.test.mjs` 8 件（pin 先行・拡張 schema の自動配線受入テスト込み）。sidebar_ux の旧手束縛 pin 4 箇所は新契約へ更新
- **14（DONE・`dbf805e`）**: `ocr_first_dialog_registry_guard.test.mjs` 新規（実行時コード変更 0）。実チェーン追跡で registry id 集合を抽出する fail-closed 設計・負の検証 2 件

補足コミット: docs 台帳・PBI 14 件（`3add0fe`）・speculative pin 新契約更新（`93babe9`）・rustfmt 全体適用（`355907b`・`362916c`）。テスト件数の内訳はコア lib 594 + guards 96 + 統合 58 + dewarp 160 ほか・gui 83・JS 335。

## 積み残しセクション

本ラウンドのレビューで検査したがテーマ化しなかったもの（次ラウンドの差分レビュー入り口）。詳細は各レポートの「積み残し」節:

- **台帳送り済み・トリガー未発火（触らない）**: AI プロバイダ名語彙の 4 面重複（トリガー: プロバイダ追加・改名）／単一ファイル提案フローの stage 語彙（トリガー: 同語彙の改修時）／`Layer2Job`・`Layer2PageSession` seam 再編（トリガー: Layer 2 の新フィルタ・進捗・テレメトリ追加時、`apply_layer2_pages` 引数追加時）／行数トリガー 4 ファイル（`clean/mod.rs` 842 / `cli.rs` 738 / `ocr/sidecar.rs` 765 / `clean/compose.rs` 754・本番非テスト行。トリガー: 1,100 行）／`ai/heuristic.rs`（トリガー: 仕様変更時）／テストモノリス 4 ファイル（トリガー: 関連改修時）／`gui/dist/app.js` 残責務（トリガー: 1,500 行超過または新機能イベント追加時）／`clean_controls.js` 名前乖離（トリガー: clean 機能改修時）／`speculative.rs` 分割シーム（トリガー: 投機実行キャッシュ方式変更時）／hayro ラスタライズ縁辺の 2 実装（トリガー: レンダリング仕様変更時）／`redact` dict_usize・validate_dimensions パターン散在（トリガー: redact 次回改修時）／ON HOLD 2 PBI（署名・公証）
- **シグナル中断・クラッシュ時の staged 一時ファイル残置**（堅牢性）: StagedFile/OutputBackup は Drop 依存のため SIGINT/SIGKILL/電源断で `.output_single.pdf.tmp-pdfukei-*` やモデル `.part` が残りうる。対策はシグナルハンドラ（新依存）か起動時掃除（挙動追加）でコスト比が悪く見送り。PBI 10 の cancel 導入時に「正常 cancel では Drop が走る」ことを併記する。
- **モデルダウンロード 120 秒グローバルタイムアウト**（堅牢性）: 約 139 MiB の PP-OCRv6 medium が遅回線で失敗しうる。意図的定数のため延長・レジュームはチューニング裁定として見送り。
- **入力 PDF 全体のメモリ内二重保持・`estimate_result_bytes` 過小評価**（堅牢性）: 512MiB 展開上限・256MiB LRU で緩和済み。入力サイズ上限の新設は既存契約に触れるため対象外。
- **split 系 DOM 反映/読み取りの app.js 結線替え**（本ラウンド PBI 11 実装中に判明）: `settings.js` の生成関数 `applySplitOptionsToDom` / `readSplitOptionsFromDom` は提供・テスト済みだが、app.js 側の split change ハンドラは per-element 意味論（`commitSplitOptionChange` のフラグ違い・投機プレビュー即時適用）で一括読み取り経路が存在せず、生成関数への差し替えだけでは挙動が等価にならない。クリーンオプションの PBI 13 と同型の「pin 先行 → 結線替え」後続タスク（トリガー: split 系オプション追加時または GUI 設計改修時）。

## DoD 反映漏れ・重複確認

フェーズ0 で棚卸し済み: `pbi/` 直下の非台帳ファイルで unchecked は ON HOLD 2 件のみ、アーカイブ重複なし、2026-12-29 の先行ファイルなし。
