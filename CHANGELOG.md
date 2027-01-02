# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.11.2] - 2027-01-03

### Changed
- `orono-tiny` を `0.2.9` から `0.2.10` に更新した（検出器 expand 活性化の `TransposeBiasRelu` 融合・LayerNorm affine の `LastAxisAffine` 融合・マスク選択の `WhereScalar` 融合・CTC argmax の NEON 化を取り込み、固定モデルのリビジョン・4 ファイル SHA-256・公開 API・CLI/GUI 契約は不変。固定合成データセットの OCR JSON 3 ケースを含む 31 ケース parity 完全一致。交互 5 ラウンド計測で `ocr16` `6.895 → 6.732s`（1.024x）・CPU -2.3%、`ocr32` `14.162 → 13.763s`（1.029x）・CPU -2.5%）
- 開発用の性能計測スクリプト `tools/perf/bench.py` / `parity.py` の既定データセットパスが `tools/perf-dataset` を指していた誤りを修正し、リポジトリ直下の `perf-dataset/` を参照するようにした（`tools/perf/tests/test_dataset_path.py` と `make check` でガード）
- GUI の複数ファイル OCR バッチ処理で、ファイルごとの OCR バックエンド再構築をやめ、バッチスコープの `GuiBatchOcrSession`（`RebuildingOcrBackend`）で遅延構築・再利用するようにした（包含 panic 時はダウンロードなしのローカルモデル再構築、バッチ終了時にメモリ解放、公開 `OcrBackend` `!Send` 契約維持。4 ファイル実測根拠: 個別起動 `6.4459s / 17.9739s CPU` → 再利用バッチ `5.3398s / 15.8114s CPU`、追加セッションあたり約 `369 ms` wall・`721 ms` CPU 削減）
- GUI の AI メタデータ提案プレビューで OCR 対象ページを `sampled_page_indices`（冒頭 3 ページ＋末尾 2 ページの最大 5 ページ）に限定し、不要な中間ページ OCR を廃止した（提案結果は全ページ OCR 時と同一。`orono-tiny` 16p 実測で wall `6.4147 → 2.4523s` **`2.616x` 高速化**・CPU `36.8897 → 11.3047s` **`3.263x` 削減**・ピーク RSS `-102.16 MiB`）
- Apple Intelligence（`auto` / `apple`）のメタデータ提案経路で、1,500 文字の `metadata_context` による事前切り詰めを廃止し、ページ配列から直接 `sample_apple_context`（ノイズ行除去→上限 900 文字）を呼ぶ `suggest_for_pages` へ統一した。サンプリング対象ページの定義も `sampled_page_indices` の単一情報源へ集約し、ヒューリスティック縮退・OpenAI 互換・後補正は従来どおり `metadata_context` を維持する
- Layer 2 清書の `box_mean` 縦パスを in-place 化し、`--enhance-text` の `y_norm` バッファを水平パス直後に解放することでピーク同時確保バッファを削減した（`enhance_text` 6→3 面、`darken_ink` 4→3 面）。出力 PDF はベースライン（`1353e40`）と 31/31 ケース SHA-256 完全一致のまま、`enhance16` ピーク RSS `-86.8 MiB`（`957.3 → 870.5 MiB`）・`enhance-faded16` `-140.4 MiB`（`988.7 → 848.3 MiB`）・`darken-faded16` `-31.6 MiB`（`867.1 → 835.5 MiB`、静穏再計測）を達成し、wall 時間も同等〜微改善（`1.006〜1.024x`、バイナリサイズ +80 B）

### Fixed
- Apple Intelligence（`--ai-provider auto` / `apple`）が長文の日本語スキャン PDF で 4,096 トークン窓を超過して失敗していた不具合を修正した。ノイズ行除去・行境界切り詰めのオンデバイス向けコンテキスト蒸留（上限 900 文字）、Apple 向けの圧縮指示文（通常 260 文字 / 最小 100 文字）、`maximumResponseTokens = 320` の予約、`SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)` と事前 `availability` 確認、`build.rs` での `.swiftinterface` 能力検出による macOS 26.4+ 実トークン事前予算調整、macOS 26/27 クロス SDK エラー分類と 4 試行の段階縮小リトライ（後半で最小指示とプロンプト内スキーマ省略へ切替）を導入し、二重プレフィックスを廃した 13 種の構造化エラーコード（`apple_unavailable: [<code>]` / `apple_failed: [<code>]`）でフォールバック理由を記録するようにした（`--ai-provider apple` 明示時の非サイレント縮退および `auto` のゼロネットワーク原則は維持）
- ルールベース縮退時の `strip_period_from_line` / `extract_cover_parts` を改善し、行中の年度表記（全角数字・漢数字和暦含む）の重複除去・空括弧除去・連続空白と重複トークンの正規化を追加した
- GUI の AI 提案カードで構造化フォールバック理由を行動可能な日本語案内＋`<details>` 折りたたみ原文表示へ改善し、ファイル名案の入力欄を 2 行 `<textarea>`（改行自動除去・`title` 全文同期）に変更した

## [0.11.1] - 2027-01-01

### Changed
- Layer 2 清書のパイプラインと画素フィルタをさらに並列化・融合し、固定合成データセットの交互 5 ラウンド計測（v0.11.0 比）で `--despeckle` 16p `1.519 → 1.232s`（1.233x）、`--darken-ink` 16p `1.561 → 1.314s`（1.188x）、薄墨 16p の `--despeckle` `1.456 → 1.248s`（1.168x）・`--whiten` `2.167 → 1.881s`（1.152x）・`--enhance-text` `3.379 → 3.013s`（1.122x）・`--darken-ink` `3.000 → 2.720s`（1.103x）、`--whiten` 16p `1.883 → 1.646s`（1.144x）、`--enhance-text` 16p `2.904 → 2.603s`（1.116x）へ短縮した。主な変更は Layer 2 エンコーダの 2 ワーカー化・レンダリング 2 ページ先読み・box mean 2 半径の融合とキャッシュブロック転置・despeckle 連結成分の run-length union-find 化・図版保護 downscale の出力行バンド並列化。出力 PDF は v0.11.0 とバイト完全一致（31 ケース parity 一致、OCR JSON 契約 3 ケースを含む）。ピーク RSS 増は最大 +134 MiB（`--enhance-text` 16p、split / despeckle は微減）、split / OCR / super-res は変更対象外で同等。詳細は `docs/release-metrics/v0.11.1.md` を参照

## [0.11.0] - 2027-01-01

### Changed
- Layer 2 清書の画素カーネル（`--whiten` / `--darken-ink` / `--enhance-text` / `--despeckle`）を行・列・バケット並列化し、照明マップ・図版保護マップの双一次補間を事前計算テーブル化（タプル配列 + `#[inline(always)]`）、図版保護タイル採点と `rgba_premul_to_rgb_on_white` を並列化した。さらに非 super-res 経路をレンダリング先行ワーカー・並列フィルタ・専用エンコードワーカーの 3 段パイプライン化し、JPEG/CCITT エンコードと hayro レンダリングを次ページ処理と重ねた。演算順序・f64/f32 丸め・オブジェクト追加順は旧実装と同一で、固定合成データセット（1p / 16p / 32p / 薄墨 16p / カラーページ / Mono モード）と追加フラグ組み合わせの出力 PDF SHA-256 は v0.10.7 と完全一致。16p の安定時交互計測で `--enhance-text` `11.81 → 3.61s`（3.27x）、`--whiten` `8.32 → 2.29s`（3.64x）、`--darken-ink` `6.00 → 1.98s`（3.04x）・薄墨 `11.12 → 3.74s`（3.18x）、`--despeckle` `4.13 → 1.79s`（2.31x）。ピーク RSS は `--enhance-text` で +22〜80 MiB（16p 最大 833〜845 MiB、旧実装比 <11% 増）、他のフィルタは同等〜微減（parity 単体テスト 3 種と負の証明 3 件を追加）
- `--clean` の傾き検出（`detect_skew_deg`）の投影分散評価を角度並列化し、同点時の先勝ち順序を維持したまま 16p `--clean` を `1.80 → 1.23s`（-32%）へ短縮した（`--clean` / `--clean --whiten` / `--clean --enhance-text` の出力 PDF SHA-256 は v0.10.7 と完全一致）
- `orono-tiny` バックエンドの起動時 warmup を省略した（`plan_cache_capacity` 既定 0 では汎用プランのみで上流 `warmup()` のダミー検出 1 回＋認識 8 回が再利用されないため）。OCR 1p の固定費が `1.54 → 1.28s`（-17%）、16p/32p も -1.7〜-1.9%。あわせて 8 論理コア以上では前景 OCR のページ並列度を 3 から 5（メモリ予算 5 × 352 MiB）へ引き上げ、16p `11.24 → 9.20s`（-18.1%）・32p `22.80 → 19.31s`（-15.3%）と高速化した（ピーク RSS は 16p 924 → 1085 MiB / 32p 958 → 1109 MiB、出力 PDF SHA-256 は v0.10.7 と完全一致）

### Fixed
- AI 通信ログの DailyDir モードに 1 ファイル 8MiB の上限と破損行隔離付きの原子 trim を追加し、肥大化したログファイルは全体を読み込まず末尾の有界範囲だけを解析するようにした。単一行が上限を超える場合は明示的な `AiMetadata` エラーを返す
- super-res バックエンドが包含 panic 後にプロセスキャッシュを無効化し、次回呼び出しでローカルモデルのみから再構築するようにした（ダウンロードへのフォールバックなし、正常時のロード回数・出力は不変）
- Layer 2 の直列レンダラー／エンコーダーワーカーへキャンセルを伝播し、worker panic の発生位置を `Panic` エラーへ引き継ぎ、メイン側の任意の終了経路でチャネルを閉じて worker を join するようにした。並列 `--super-res` は credit 制バックプレッシャと worker panic 時の即時中断を追加
- Layer 2 画素フィルタと図版保護サンプリングテーブルの入口に長さ・乗算・添字ガードを統一し、不正な縮退入力で panic しないようにした

### Changed
- SplitDecision の表示メタデータを単一の網羅表へ集約し、CLI/JSON/GUI の語彙と手動上書き理由文を GUI JS 単一表と parity テストで固定した。判定件数集計は `DecisionCounts` に共有化した
- PDF ストリームの 512MiB デコード上限・エラー写像を `pdf_obj` に統一し、compose/redact のローカル重複を削除した。OCR EngineDescriptor に背景用 factory / variant 対応 ready を追加し中央の ID 特例を削除、OCR 再構築ライフサイクルを `ocr::session` へ共有化した
- 出力予約・finalize protocol を `pipeline::finalize_output_with_reservation` に集約し、CLI 単一・CLI バッチ・GUI バッチで共有した。CLI clean オプションと GUI OCR 既定値・`CleanPageDto` 生成/マージを網羅保護し、画素変換と双一次軸テーブルを中立 `pixel` モジュールへ集約した
- 依存クレートを更新した: `doc-restoration` を exact pin `=0.4.1` から `=0.4.3` へ更新（profile feature・1x BilinearMap fast path・despeckle プレーン再利用・max filter 最適化。公式モデル manifest は不変でモデル SHA-256 再ピン不要）、`cargo update` により `serde_json` 1.0.158・`thiserror` 2.0.28・`syn` 3.0.15・`bitflags` 2.13.4・Tauri 推移依存（`tao` 0.38.1 / `wry` 0.58.3 / wasm-bindgen 系）等を更新した。`tract-onnx` 0.23.11 単一・`orono-tiny = "=0.2.9"`・`serde_json` `preserve_order` 無効・純 Rust は維持し、固定合成データセットの `--super-res`（1p / 16p）と `split`（16p）で出力 PDF SHA-256 完全一致を確認した
- 公開 Rust API の変更（0.11.0）: `EngineDescriptor` に必須フィールド `build_local_speculative` を追加し `is_locally_ready` を解決済み variant を受け取るシグネチャへ変更、`resolve_cached_backend` / `resolve_local_cached_backend` の戻り値を `Arc<RebuildingSuperResBackend>` に変更した

## [0.10.7] - 2026-12-31

### Fixed
- 公式 macOS arm64 配布バイナリ（CLI / `.app`）で `src/ai/apple_bridge.swift` が macOS 26 SDK 非対応の `GenerationOptions(samplingMode:)` でコンパイル失敗し、Apple Intelligence バックエンドがサイレントに stub 化されていた不具合を `GenerationOptions(sampling: .greedy)` へ修正した。あわせて `build.rs` と macOS CI / リリースワークフローに `PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1` 厳格ゲートおよびガードテストを追加し、今後の SDK 破壊をサイレント通過させないようにした（未設定時・Intel Mac・Linux・Windows のフォールバック挙動は維持、PR #206）

### Changed
- リリースワークフロー（`.github/workflows/release.yml`）の macOS ビルドを `build-macos-arm64` と `build-macos-x86_64` の 2 並列ジョブに分割し、macOS arm64・Windows およびローカル `Makefile`（`build` / `release` / `install`）を統一ワークスペースビルド（`-p pdfukei -p pdfukei-gui` / `--workspace`）化して 138/147 クレートの二重コンパイルを解消した。あわせて `scripts/build-macos-app.sh` に `--skip-build` を追加し、タグ push で毎回ミスしていた `Swatinem/rust-cache@v2` を `release.yml` から撤去した（`[profile.release]` の `lto = "thin"` / `codegen-units = 1`・`ci.yml`・全 8 リリースアセット契約は維持、ローカル `make release` 実測 -36.6%、PR #207）

## [0.10.6] - 2026-12-31

### Changed
- `v0.10.4` / `v0.10.5` / `v0.10.6` の定量ベンチマーク結果を `docs/release-metrics/v0.10.6.{md,json}`・`docs/release-metrics/README.md`・`docs/ocr-performance.html`・`docs/en/ocr-performance.html` に記録した（合成多ページ PDF 交互 5 ラウンド比較で OCR 16p `9.082s / 1081.3 MiB → 7.481s / 851.9 MiB` 1.21x・32p `21.018s / 1597.6 MiB → 15.773s / 1009.3 MiB` 1.33x、`--super-res` 16p `55.157s → 35.490s` 1.55x・対 v0.10.4 2.08x・全出力 SHA-256 ビット完全一致、CLI/GUI バイナリ -20.3%/-20.8%）
- `--super-res` の複数ページ処理に有界 2 並列パイプライン（単一 `hayro` プロデューサ → `sync_channel(1)` → 2 ワーカー、`RestorerConfig { threads: 0, use_plan_cache: true }` 維持、`BTreeMap` でページ順厳密反映・単調進捗・キャンセル/エラー時安全停止）と所有バッファ受け渡し（`SuperResBackend::upscale_2x_rgb_owned`）を導入した（Stage 1 実測: 16p `53.0s / 990 MiB` → `32.8s / 1544 MiB`、1.62× 高速化・出力 PDF SHA-256 ビット完全一致）。投機実行・単一ページ・4 コア未満では 1 ワーカーに制限する（`restore_batch` 直接利用は 16p で 3.4 GiB RSS・キャンセル不能のため不採用、`threads: 1` は全並列度で低速のため不採用）
- `orono-tiny` の OCR 経路を全ページ画像の先行一括保持から `mpsc::sync_channel(0)` 経由の遅延ストリーミング供給（`recognize_pages_with`）へ切り替え、ピーク RSS と処理時間を大幅に削減した（Stage 1 実測: 16p で RSS -26.4%・時間 -5.1%、32p で RSS -39.3%・時間 -6.5%、全テキスト SHA-256 一致）。あわせて前景実行を `OcrExecutionProfile::Foreground`（6 コア以上で `concurrency = 3`、`page_memory_budget_bytes = concurrency × 352 MiB`、`detector_threads = None`）、投機実行を `Background`（`concurrency = 1`、`detector_threads = min(avail, 2)`、`page_memory_budget_bytes = None`）で最適化し、`RebuildingOcrBackend` のストリーミング転送と panic 時再構築、`pp-ocrv6` 等の非対応バックエンド向け逐次遅延供給を追加した（`plan_cache_capacity` は Mutex 直列化のため不採用）
- `Cargo.toml` の `[profile.release]` に `lto = "thin"` と `codegen-units = 1` を設定した（Stage 1 実測で CLI バイナリ `53.4 → 42.5 MiB` -20.5%、GUI バイナリ `67.4 → 53.2 MiB` -21.0%、OCR 1p -8.5%・16p -7.0%、split 1p -14.7%、SR 1p -4.2%。`lto = "thin"` 単体・`codegen-units = 16` は効果ゼロのため不採用）

## [0.10.5] - 2026-12-30

### Changed
- 直接・推移的 Rust 依存クレートを互換最新安定版へ更新した（`thiserror` 2.0.27、`ureq` 3.6.1、`flate2` 1.2.0、`tokio` 1.55.1、`proc-macro2` 1.0.113、`syn` 3.0.12、`bitflags` 2.13.3、`bitstream-io` 4.11.0、`pic-scale` 0.7.19、`pxfm` 0.2.5、`plist` 1.11.1、`quick-xml` 0.43.0、`reqwest` 0.13.6、`tower-http` 0.7.1、`zbus` 5.19.2 ほか計 25 件更新・新規推移的 2 件追加。`tract-*` 0.23.11 単一・`serde_json/preserve_order` 無効・プレリリース非混入を維持）
- `doc-restoration` を `0.3.0` から `0.4.1` に更新した（`RowParallelGuard` による行並列平面演算・van Herk / Gil-Werman dilate・run ベース union-find 成分ラベリング・256 行バンド縦 box blur・内製 Catmull-Rom 2x・共有 `bg8` 計算・タイル並列化を取り込み、ONNX 経路が -3.4%〜-8.1%・max RSS -4.2〜-16.0 MB 高速化。`0.4.0` の semver マイナー更新は古典経路・マスク・アップサンプルの丸め差および `mask_stats.mean_weight` 最終 ULP 差による挙動変更で、Rust 公開 API・公式 `v0.1.0` 2x モデルのファイル名・SHA-256・CLI/GUI 契約は互換。`restore_batch` 活用や並列度チューニングは 0.10.6 で検討）
- `orono-tiny` を `0.2.6` から `0.2.9` に更新した（密なページの認識バッチ並列分割・CTC softmax 高速化・行 crop RGB 双一次サンプリング高速経路・`CropGeometry` 共有・RGB8 バッファ借用化・PSE `seeded` 配列廃止・極端な入力寸法での panic 防止を取り込み。固定モデルのリビジョン・4 ファイル SHA-256・CLI/GUI 契約は不変。`page_memory_budget_bytes` 採用・チューニングは 0.10.6 で検討）

## [0.10.4] - 2026-12-30

### Added
- GUI の一括分割に停止ボタンと `cancel_batch` IPC を追加した。停止中は進行中のファイルが既存のキャンセルエラーとして記録され、未着手のファイルは処理されず、完了済みファイルの結果は保持される。停止ラベルは「停止しました: 成功 X / 失敗 Y」で、停止要求が未受理（バッチが既に終了）のときは従来の完了ラベルを維持する
- GUI バッチ実行中に二重に `process_batch` が呼ばれた場合は「別のバッチ処理が実行中です」エラーで拒否し、実行中の停止フラグや他方の実行を上書きしないようにした（フロントエンドの `state.busy` ガードに依存しない単一実行制御）

### Changed
- ライブラリ公開 API の一部を非公開化した（`pub` → `pub(crate)` または削除）: preview の `render_cleaned_page_preview_png_with_progress`・`render_cleaned_page_preview_png_bytes_with_progress`・`render_cleaned_pages_preview_png_bytes_with_progress`・`render_cleaned_comparison_page_preview_png_bytes_with_progress` の 4 種、ocr の `extract_ocr_from_pdf_file`・`extract_ocr_on_split_document`（2 種とも削除）・`extract_ocr_on_rendered_pages`・`extract_ocr_on_rendered_pages_with_cancel`（非公開化）。外部クレートから直接呼んでいた場合は公開済みの通常経路（例: `render_cleaned_page_preview_png_bytes`・`extract_ocr_on_split_document_with_progress_and_cancel`）または CLI/GUI 経由へ移行する必要がある。0.x 系のため互換ラッパーは残さない（`cli::OutputFormat` の互換 re-export とは別判断）

### Fixed
- 巨大または非有限の MediaBox（40 桁整数などで f32 が infinity になるものを含む）を持つ PDF で、プレビュー・方向判定・OCR・解析の描画スケールが上限を超えて巨大 pixmap の確保に失敗しプロセスが abort する問題を修正した。長辺の上限（preview 2400px・方向判定/解析 2048px・OCR 4096px・Layer 2 4200px）と非有限・非正ジオメトリの明示エラー化で abort を防ぐ（上限内の通常ページ出力は byte-identical）
- GUI 単一ファイル系 IPC（検査・プレビュー・dewarp 推定・AI 提案）で第三者クレートの panic が起きた場合、英語の生メッセージ（`Task join error: …`）ではなく既存の日本語エラー文言＋発生位置を返すようにした（GUI バッチ経路と同じ panic 整形）
- GUI バッチで出力保存（commit）に失敗した場合に speculative キャッシュを復元し、rename 予約を解放するようにした。以前は書き込みに到達しなかったファイルの予約が残り、後続の同名提案ファイルに不要な `_2` 接尾辞を強制していた（CLI バッチと同じ予約ガードを GUI 側へ適用）
- GUI バッチの OCR 計測レポートの elapsed にモデルダウンロード・バックエンド初期化の時間が算入されていたのを修正し、従来どおり推論区間のみを計測するようにした

## [0.10.3] - 2026-12-29

### Added
- バッチ `--format json` で panic 由来の失敗を機械可読に識別できるようにした。サマリに `panicked`（panic で失敗したファイルの件数）を追加し、panic 由来の失敗エントリには発生位置 `panic_location`（`src/…:line:col` 形式、位置を特定できた場合のみ）を含める。panic が 0 件のバッチでは `panicked` キー自体を出力せず、従来どおりのキー構成でバイト一致する。GUI の panic エラー文言にも発生位置を表示する（CLI の Text 出力・既存のエラー文言は不変）

### Fixed
- `--apply-rename` バッチで、名前の予約後に書き込みへ到達しなかったファイル（panic を含む全 Err 経路）の予約を解放するようにした。以前は `resolve_renamed_output` が解決時点で `used_names` に予約を残したまま書き込み失敗や panic 包囲を通過するため、存在しない幽霊名が後続の同名提案ファイルに不要な `_2` 接尾辞を強制していた。書き込みを `RenamedReservation` ガードで包囲し、保存成功時のみ `commit()` で予約を確定、drop（unwind を含む）で当該名だけを解放する。書き込みに成功した同名提案どうしの `_2` 衝突回避契約は不変
- CLI バッチの OCR バックエンド再利用で、panic 包囲を通過した推論からの unwind 後にインスタンスを破棄し、次のファイルの最初の利用前にローカルモデルから再構築して再 warmup するようにした（`RebuildingOcrBackend`）。以前は panic が tract・ONNX セッション等の検証されていない内部状態を抜けた後も同一インスタンスを再利用しており、その安全性は「動いたから安全」に依存していた。再構築は panic 発生時のみ 1 回のモデルロードを追加し、正常系のファイル間再利用と warmup 1 回の契約は不変
- CLI 単一入力の panic 包囲（`catch_unwind`）を「untrusted 入力の解析・変換処理」だけに狭めた。以前はレポート出力（`println!`）まで包んでいたため、`pdfukei file.pdf | head -1` のように stdout の読み手が先に終了すると、印刷の EPIPE（Broken pipe）が `unexpected panic while processing` という解析 panic の誤報告になり exit 1 していた。今後はレポート印刷を包囲外に置き、印刷中の panic は生 panic（exit 101、stderr に `failed printing to stdout: Broken pipe`）として単一・バッチ・JSON 出力で一貫して伝わる。出力の切断はユーザー操作であり PDF 解析の異常ではないため、障害調査の誤誘導を防ぐ（正常系の Text/JSON 出力・単一/バッチ・dry-run・golden はバイト一致で不変）
- バッチ `--dry-run` の per-file 検査にも panic 閉じ込め（`catch_unwind`）を適用した。不正形 PDF が dry-run の解析中に panic しても、当該ファイルを既存の dry-run 失敗経路（JSON の per-file エラー・`failed` カウンタ）で記録し、後続ファイルの検査とサマリ出力を継続する。1 ファイルの異常でバッチ全体が異常終了（exit 101）し後続の観測結果を失うことがなくなる（正常系の dry-run 出力・Text の無言契約・JSON 形状・既存エラー文言は不変）
- CLI バッチと GUI バッチの 1 ファイル処理に panic 閉じ込め（`catch_unwind`）を適用し、信頼できない PDF 入力に起因する panic（lopdf・hayro・dct-io・doc-restoration 等の解析中）がプロセス全体を巻き込まないようにした。CLI バッチでは panic したファイルを per-file エラーとして記録して後続ファイルの処理と JSON サマリ出力を継続し、GUI バッチでは成功済み結果を保持したままエラー行を通知する（正常系の出力・契約・既存エラー文言は不変）
- GUI ログパネルの DOM 子ノードに上限（直近 2,000 行）を設け、上限超過分は先頭から削除するようにした。あわせてバッチ完了時の大量ログ一括追加を DocumentFragment 化して再レイアウトを 1 回に集約し、ページ数の多いバッチでログ出力ループが UI を長時間ブロックしたり長時間起動で DOM が無制限に成長したりする問題を防止した（ログの文言・見た目・`recentErrors` の挙動は不変）
- 上記の一括投入（DocumentFragment）化で、バッチ結果の失敗行が `recentErrors` に記録されない回帰を修正した。記録は従来 `appendLog`（1 行ずつの経路）にしかなく、性能改善でバッチ結果が一括投入経路へ切り替わった際に取りこぼされていた。一括投入経路でも `kind: "error"` の行を共通レコーダ（新規の DOM 非依存モジュール `recent_errors.js`）経由で `state.recentErrors` に記録し、全ファイルが失敗したバッチの直後でもレポートダイアログの診断情報に直近 5 件のエラーが自動添付される。20 件キャップの算術は共通レコーダへ 1 箇所に集約し、失敗行の文言・見た目・行順・一括投入 1 回・`recentErrors` の上限挙動は不変
- docs/cli.html と docs/en/cli.html の JSON 出力キー構成を実出力に同期した。`pages[]` の列挙に `split_axis` / `split_frac` / `top_half_blank` / `bottom_half_blank` を追記し、`text_layer`（ドライランの検査結果限定）と `clean`（清書オプション指定時）のオブジェクト構成と付与位置を記載。英語版には日本語版のみ反映されていた `panicked` / `panic_location` の説明も追加した。あわせて docs のキー列挙と golden JSON を突き合わせる docs_site guard、golden の pin 対象（構造 / detector telemetry）の記録、`@@TMP@@` 正規化の macOS `/var` 別名吸収、`serde_json` の `preserve_order` 非有効化前提の記録（`src/report.rs`・CI コメント）を追加した。CLI の Text/JSON 出力・exit code・golden 期待値の byte は一切変更していない

### Changed
- 内部構造を整理した: 出力ポリシー群（`build_split_options`・出力パス解決・上書きガード等）を `src/output_policy.rs` へ分離して `pipeline`/`ai`/GUI からの `cli` 名前空間依存を解消、`metadata.rs`（694 行・3 変更理由）を `metadata/{mod,info,xmp,os_attrs}.rs` へ純移動、CLI レポート組立（Text/JSON）を中間 struct + `src/report.rs` の `render_report` 1 箇所へ集約、GUI バッチの進捗 stage 語彙を `BatchStage` enum 化してページ判定を `FileProcessResult.pageActions` 構造化フィールドへ移行した（CLI 引数・JSON 契約・出力 PDF/PNG バイト・エラー文言・IPC 上の stage 文字列値・GUI の挙動と見た目は不変）

- `src/pdf_text/mod.rs`（1,732 行）を ToUnicode CMap 解析（`cmap.rs`）・抽出/除去（`extract.rs`）・透明テキスト埋め込み（`embed.rs`）・単体テスト（`tests.rs`）へ分割し、`mod.rs` を既存公開 API 再エクスポートの薄いファサードへ整理した（512MiB ストリーム展開上限・インライン `/Resources` 非再利用・CLI/JSON 契約・出力は不変）
- `pdfukei::cli` 名前空間に残っていた output_policy 互換 re-export（`build_split_options`・`default_output_path`・`ensure_writable_output`・`file_name_of`・`find_duplicate_input`・`resolve_batch_output_path`・`resolve_renamed_output` の 7 関数）を撤去し、公開経路を `pdfukei::output_policy` に統一した。これらの関数は `pdfukei::output_policy` 経由でのみ利用できる（公開 API 面の縮小）。リポジトリ内に当該経路の利用者はなく、CLI の引数・Text/JSON 出力・PDF 出力・エラー文言は 1 バイトも変わらない（golden テストで確認）
- CLI の報告契約を `src/report.rs` に集約した: `--apply-rename` の dry-run note を `ReportEvent` / `render_report` 経路（描画フラグメントの stderr 先頭）へ統一して main 側の同一 `eprintln!` 重複（2 箇所）を撤去し、バッチ失敗の JSON `error` 文字列組立（anyhow チェーン形式）を report.rs 側ヘルパへ移設した。あわせて単一実行でも使われていた `BatchFileOutcome` / `BatchDryRunOutcome` を `RunOutcome` / `DryRunOutcome` へリネームして名前虚偽を解消し、note 述語 `apply_rename_dry_run_note` を非公開化した（`pdfukei::report` の公開面変更・互換エイリアスなし。CLI の Text/JSON 出力・エラー文言・JSON キー名は 1 バイトも変わらない。golden テスト無編集で全件パス）

## [0.10.2] - 2026-12-28

### Fixed
- GUI 比較プレビューの Before 側で超解像（`super_res`）が無効化されておらず、前後とも同じ超解像＋白地化が掛かって差が見えなくなり ONNX 推論が 2 回走っていた不具合を修正した。Before 側では `super_res = false` かつバックエンド・進捗コールバック未接続で描画し、湾曲補正（`dewarp`）併用時のみ After と同一の湾曲前レンダリング予算を共有して前後寸法の一致を保つ
- `--darken-ink`（文字を濃くする）と `--enhance-text`（ぼやけた文字を読みやすくする）の併用時に、濃い黒字を含むページ（推定黒点 32 以下）や `--ink-strength 0.0` などで文字濃化が未適用（`ink_applied = false`）になっても、`enhance_text` の暗側ゲインまで `0.0` に潰れて文字がわずかに薄くなっていた不具合を修正した（CLI / GUI バッチ / GUI After・比較プレビュー共通）。未適用時は暗側ゲインを `1.0` に戻し、適用時は実効補正量に応じて `0.25` まで連続減衰させることで淡字ページの二重 USM 過濃化防止を維持する
- `--ocr-sidecar` の出力先検証を単一の純粋検証へ集約し、`StagedSidecar::stage` / `commit` を含む全公開経路で `出力 == 入力` ガード（`OutputSameAsInput`）を適用した。入力名が `*.md` / `*.html` で出力先が同じディレクトリの場合に入力ファイルを上書きし得る問題を防ぎ、既存 sidecar の強制上書き・原子的公開・エラー文言は維持する
- GUI の PDF 検査リクエストに世代管理と in-flight 共有を導入し、オプション変更・ファイル切替を素早く行った際に古い検査結果が新しい表示を上書きしたり同じ PDF を二重検査したりする問題を修正した。再検査時に非選択項目が inspection なしの `ready`/`done` に残る不整合も解消し、未 await 非同期処理の拒否ハンドリングを追加した
- GUI の単一ファイル AI メタデータ提案が清書オプションのページ別上書き（`cleanOverrides`）を送るようにし、清書を設定したファイルでも提案が実際の出力分割と一致するようにした。あわせて `inspect_pdf_file` と `render_page_preview` のエラー変換を共有の日本語エラー整形（`format_gui_error`）へ統一した
- OpenAI 互換プロバイダの監査ログ書き込み・パージ失敗が、成功した AI メタデータ提案を失敗させないようにした。単一ファイルログは 8MiB 上限・7日保持とし、上限超過時は最古の記録から削除、破損行は `.corrupt` へ隔離する（API キーのマスクは維持）
- GUI プレビューの Before / 比較 / After で await 後の失効判定を共通パイプラインへ統一し、モード・ページ切替中に古い高解像度応答が描画やキャッシュを汚染する問題を修正した。プレビューキャッシュはエントリ数・文字数・バイト数に LRU 上限を設けた
- PP-OCRv6 モデルのローカル可用性判定を解決処理と同じレイアウト探索・検証規則（空ファイル拒否・任意 `SHA256SUMS` 検証・キャッシュ SHA-256 検証）へ統一し、壊れたマニフェストや改ざんキャッシュを利用可能と誤判定してオフラインで失敗する問題を修正した
- PDF のテキスト抽出・XMP メタデータ読み取り・`--redact-hidden` の展開上限を共通の 512MiB ヘルパーへ統一し、信頼できない圧縮ストリームによるメモリ枯渇を防止した（上限超過は Result を返す API では上限値付きエラー、best-effort API では安全にスキップ）
- `.github/workflows/ci.yml` に最小権限の `permissions: contents: read` を明示し、Code Scanning の `actions/missing-workflow-permissions` 3件（#1 / #2 / #8）に対応した。権限欠落を検出するガードテストも追加した
- Layer 1 プレビューの `single_kept` 件数不一致を本番経路と同じ `PdfStructure` エラーへ統一した。ページ辞書書き換えの圧縮失敗を黙って破棄せずエラー返却する

### Changed
- プレビュー上部のページ別清書・回転バー（`このページの個別設定`）を既定で折りたたまれた `<details>` に変更し、プレビュー表示領域を広く確保した。分割ページでは選択中の出力ページ名（例: `出力 11・左`）、ページ別上書きがあるときは `変更あり` バッジを `<summary>` に表示する（個別操作の項目・ID・設定挙動は不変）
- 清書パイプラインの内部構造を整理した: Layer 2 を引数文脈 `Layer2Job`・`Layer2PageSession`・純粋な `Layer2RenderPlan` へ分離して `src/clean/enhance/apply.rs` を新設し、Layer 1 の本番/プレビュー計画を共通化、清書オプションの有効判定を SSOT 化してプレビュー変換を `CleanOptions` の網羅的分解へ変更した（CLI 引数・JSON・設定互換・出力 PDF/PNG バイト・エラー文言・進捗は不変）
- GUI フロントエンドの `gui/dist/app.js` からレポート/課題報告ダイアログ、湾曲メッシュ SVG オーバーレイ、プレビューのズーム/パン・スプレッドレイアウト、キュー操作、判定/上書き/清書ページ操作を機能別のゼロビルド ES モジュール（`report_dialog.js` / `dewarp_overlay.js` / `preview_layout.js` / `queue_view.js` / `page_controls.js`）へ抽出し、`app.js` を初期化・状態保持・イベント配線中心に縮小した（DOM・IPC・設定キー・操作挙動は不変）
- Graphify 構造解析に基づき、Rust 側の中核モジュール（`src/ocr/model_store/` 責務別分割・I7 厳格化、`src/ai/comm_log.rs` 監査ログ分離、`src/preview/` 内部要求文脈統一・分割、`src/splitter.rs` 後半 3 ステージ分離、`src/detector/` 設定・表示理由・並列判定分割）を分割し、上位ファイルの重複処理を簡素化した（公開 API・CLI/JSON 契約・出力は不変）
- Tauri バックエンドの `gui/src-tauri/src/main.rs` から DTO と変換・検証を `dto.rs`、`format_gui_error` と表示契約テストを `error_format.rs`、単体テストを `tests.rs` へ分離し、`main.rs` を起動・コマンド登録・薄いハンドラ中心に縮小した（コマンド名・署名・JSON 契約・エラー文言は不変）

## [0.10.1] - 2026-12-26

### Changed
- `doc-restoration` を `0.2.0` から `0.3.0` に更新した（ONNX モデル検証のセッション固定・`ModelSource::VerifiedBytes` による再ハッシュ廃止・`(sha256, tile_size, scale)` プランキャッシュの単一フライト化・`RestorationResult::used_mask` 追加・設定／タイル検証と画像ヘルパの重複解消を取り込み。公式 `v0.1.0` 2x モデルのファイル名・SHA-256・CLI/GUI 契約は不変）
- 直接・推移的依存クレートを互換最新安定版へ更新した（`thiserror` 2.0.24、`libc` 0.2.192、`tokio` 1.55.0、`rustix` 1.1.7、`cc` 1.16.0、`proc-macro2` 1.0.109、`zune-jpeg` 0.5.19、`zune-inflate` 0.2.56、`zune-core` 0.5.6、`kurbo` 0.13.2、`pic-scale` 0.7.18、`pxfm` 0.2.4、`fearless_simd` 1.4.0、`uuid` 1.30.0、`plist` 1.11.0 ほか計 38 件）

## [0.10.0] - 2026-12-26

### Added
- **超解像モデルの明示取得と進捗付き自動取得**: 「スキャン清書」の超解像トグル付近に「超解像モデルを取得」ボタン・状態表示・インライン進捗バーを追加し、Tauri コマンド `provision_super_res_model` でモデルの取得・検証・ウォームアップを明示実行できるようにした（進捗は `pdfukei://super-res-model-progress` イベント、失敗・オフラインは日本語エラー）。プレビュー初回の未取得モデル自動取得は従来どおり維持しつつ、After プレビューおよび比較プレビューの描画経路から進捗コールバックを渡すようにした（キャッシュヒット時は無通知、CLI・JSON 契約は不変）
- **GUI プレビュー清書前後スライダー比較（Before / 比較 / After）**: プレビュー表示切替を 3 択に拡張し、比較モードでは選択中出力ページの Before（Layer 2 の白地化・文字濃化・文字明瞭化・デスペックル・出力モードを OFF、分割・回転・湾曲・Layer 1 の形状は共通）と After（フル清書）を 1 枚のステージに重ねて、中央のスライダーをドラッグ・キーボード操作して左右に開示できるようにした。初期位置は 50% で、2 分割ページでは「出力ページ」セレクタの選択に追従し、ページ・出力ページ・モード切替では位置を保持、新規ファイル選択・クリアで 50% に戻す。比較中は閲覧専用として分割線・削除マスク・版面枠・湾曲ハンドルと手のひらパン／Space 一時パンを無効化し、ズーム・実寸・フィット・ホイールスクロール・高解像度差し替えは維持する。清書オプション・強さスライダー・清書初期化の変更時は比較モードへ自動切替する。コアに `pre_layer2_comparison_options` / `render_cleaned_comparison_page_preview_png[_bytes]`（Before/After の寸法一致を必須とし不一致は描画エラー）を追加し、Tauri コマンド `render_cleaned_comparison_preview` と `gui/dist/preview_view.js` の `clampComparisonPercent`、比較用キャッシュ・180ms デバウンスの高解像度差し替えを実装した。既存の Before / After プレビュー契約と CLI・JSON は不変
- **GUI 超解像の所要時間注意書きと投機実行の ON/OFF**: 「スキャン清書」の超解像トグル直下に「超解像処理は時間がかかります」と断り書きを表示し、「清書詳細設定」に「画像処理を投機的にバックグラウンドで実行する」（既定 ON、旧設定 JSON は ON へ補完）を追加した。ON のときは設定変更から約 10 秒操作がない場合に投機実行を開始し、ローカルにモデルがある場合の超解像も投機対象にする（モデル未取得時はダウンロードせずスキップ）。OFF のときは投機実行をスケジュールせず実行中ジョブをキャンセルする
- **GUI 超解像 ON/OFF トグル・After プレビュー・進捗表示・567 KB モデル同梱**: 「スキャン清書」トップレベルに「超解像で文字をくっきりさせる（2x・背景白化）」（`opt-clean-super-res`、既定 OFF、`CLEAN_OPTION_FIELDS` SSOT・旧設定 JSON 後方互換）を追加し、「写真・図を保護する」活性条件へ連動させた。After プレビューは表示中ページのみをプロセス内キャッシュ経由で描画し、バックグラウンド投機実行（`schedule_speculative_impl` / `run_local_speculative_stage`）は超解像 ON 時にスキップする。バッチ実行では初回モデル取得時の `stage: "model"` とページ単位 `stage: "processing"` 進捗を通知し、不備時は日本語エラーで途中出力を残さない。macOS `.app` および Windows GUI リリースワークフローへ `scripts/restoration-models-doc-restoration.json`（約 567 KB、`MIT OR Apache-2.0`、`scripts/stage-ocr-models.py` の任意 `root_subdir` 拡張）を同梱し、CLI アーカイブおよび crates.io tarball には同梱しない。`tests/guards/model_manifest_parity.rs` で三者一致を強制
- **2x 超解像＋紙地白化コア・モデルストア・CLI (`--super-res` / `--super-res-model-dir`)**: 独立公開クレート `doc-restoration = "=0.2.0"`（exact pin・既定純 Rust `tract` feature のみ、`MIT OR Apache-2.0`）を導入し、公式 2x 文字優先モデル `text-first-2x-t128-v0.1.0` と既定 `BackgroundPolicy::WhitenPaper` による Layer 2 単一パス統合を追加。4 層モデル解決（明示パス → `PDFUKEI_SUPER_RES_MODEL_DIR` → 同梱 `restoration-models/doc-restoration` → OS キャッシュ自動取得・SHA-256 検証、`PDFUKEI_SUPER_RES_OFFLINE=1` でオフライン強制）、入力 DPI 予算（`--clean-dpi` の 1/2・`native_dpi * 1.15` 上限・長辺 2100px 上限で物理 `MediaBox` pt 維持）、`--whiten` 併用時の二重白化回避、`--no-protect-figures` 連動（`TextPrioritized` / `FullPage`）、処理前（`--dry-run` 含む）fail-fast 検証、未指定時出力バイト一致を実装。`CleanSummaryDto` / `CleanPageDto` の既存 JSON スキーマは不変

### Changed
- 湾曲補正の自動推定 `src/clean/dewarp/trace.rs` を段階別モジュール（安全性ガード・輪郭抽出・インク二値化・曲線トレース・ロバスト曲面フィット・テスト）へ分割した（公開 API・閾値・出力メッシュ・アルゴリズム手順は不変）
- 投機実行のデバウンス・キャンセル・有効/無効切替を DOM 非依存の `gui/dist/speculative_scheduler.js` へ抽出し、振る舞いテストを追加した（10 秒デバウンス・IPC・設定互換は不変）
- GUI の投機実行デバウンスを設定変更から約 10 秒に変更し、ローカルにモデルがある場合の超解像も投機実行の対象にした（外部通信・未取得モデルのダウンロードは従来どおり投機実行しない）
- ピン留めモデルストア解決（orono-tiny／doc-restoration）、Layer 2 清書のページ処理、超解像バックエンド解決境界、detector の白紙・見開き判定、GUI バックエンドのオプション変換を内部モジュールへ整理・共通化した（CLI 引数・JSON・設定互換・出力形式・エラー文言・進捗は不変）

### Fixed
- GUI のファイル選択・出力先選択ダイアログ関数（`openPdfDialog` / `chooseOutputDir`）がリファクタリング時に欠落し、ドロップ領域クリック・出力先「変更」が動作しなくなっていた問題を復元し、`gui/tests/sidebar_ux.test.mjs` に回帰テストを追加した

## [0.9.10] - 2026-12-21

### Fixed
- `--redact-hidden` と Layer 2（`--whiten` 等）を併用したとき、非既定 `/UserUnit` を持つページは Layer 2 がスキップされるにもかかわらず Step 2 redaction を省略し、非表示側の画像データが残ることがあった問題を修正。あわせてページ単位の清書・redaction 判定を `src/clean/plan.rs` の単一計画へ集約し、Layer 1/2・湾曲推定・分割・プレビューのスキップ理由と置換判定を統一した

### Changed
- 清書オプションのスキーマ・検証・変換、原子的ファイル公開とバックアップ、Layer 1 幾何計画、GUI のプレビュー・バッチ処理を内部モジュールへ整理・共通化した（CLI 引数・JSON・設定互換・出力形式は不変）

## [0.9.9] - 2026-12-20

### Added
- **OCR 結果からの構造化 Markdown / HTML sidecar (`--ocr-sidecar <DIR>` / GUI)**: 既存のオフライン OCR 結果（`lines` のテキスト・信頼度・`vertical`・`quad` と `vertical_layout`）だけを入力に、純 Rust・決定論的な補助テキストを `<DIR>/<入力名>.md` と `.html` に出力する。見出し・段落/改行・読み順・縦書き `data-writing-mode="vertical-rl"` を保持し、HTML は `lang="ja"`・全テキストエスケープ・`<script>`/外部参照なし、Markdown は外部 URL/絶対リンクを中和する。固定フォールバックとして信頼度 0.85 未満・3×3 以上の短い数値セルグリッド・ASCII 数式/括弧/バックスラッシュ行（信頼度 0.95 以上の純数値等式を除く）を省略し、省略件数を Markdown 引用 / HTML `<aside class="ocr-uncertain">` で明示。ルビ・色・図版は捏造せず原本 PDF を正本とする注記を入れる。CLI は `--ocr` 必須で、`--dry-run` 時は非生成、無効な出力先や既存 sidecar は `--force` なしで処理前に拒否する。PDF 保存と sidecar 公開はステージング＋ロールバックで失敗時に中途半端な成果物を残さず、入力 PDF・既存 OCR JSON・透明テキスト埋め込み・`--ocr` のみの出力 PDF は不変。GUI は OCR 設定に「OCR結果をMarkdown / HTMLでも保存（出力先フォルダ）」を追加し、出力先フォルダ（未指定時は元 PDF と同じフォルダ）へ保存してログにパスを表示する
- **古典的・決定論的な文字明瞭化 (`--enhance-text` / `--enhance-strength`)**: 軽いピンボケ・薄い印字・低コントラストの文字中心スキャン向けに、純 Rust・O(W×H)・決定論的な Layer 2 文字明瞭化を追加。既存の 1/8 照明マップで照明正規化した輝度へ、3×3（重み 0.7）と 7×7（重み 0.3）の合成局所平均に対する固定デッドゾーン 3.0 の非対称多スケール USM（暗側ゲイン 1.4・明側ゲイン 1.0）を適用し、出力上限を推定紙地背景 `min(255, max(Y, bg))` に厳密クランプして紙地超えの白ハローを防ぐ。`chroma_ink_weight` を共有し、色相保持スケーリング・無彩色厳密一致・`luma < 1e-6` ゼロ除算ガード・W1 保護ブレンドに対応。単独 `--enhance-text` でも既定 ON の図版保護マップを生成・共有し、同時 full-res `f32` バッファは 3 本以内。`--whiten --darken-ink --enhance-text` は PBI-11 の暗側 3×3 USM をスキップして同一 Layer 2 RGB パスで統合し、二重 USM による過濃化を防ぐ。`--enhance-text --enhance-strength 0.0` 単独では Layer 2 をスキップして元画像 XObject の SHA-256 を不変に保ち（I1）、他 Layer 2 併用時の強度 0 は厳密 no-op。`GuiCleanOptions` は `enhanceText` / `enhanceStrength` を後方互換補完（`false` / `0.5`）し、GUI 詳細設定のチェックボックス・強度スライダー・変更ありバッジ・保護トグル活性条件・CLI 引数変換・After プレビューと投機実行に配線。`CleanPageDto` / `--dry-run --format json` の既存キーは不変。
- **GUI After プレビューの 2 面同時表示**: 左右 2 分割（LTR/RTL）・上下 2 分割（`ttb`/`btt`）の After プレビューを Before と同じ空間配置の 2 枚ページカードで同時表示し、クリックした面へ再描画なしで選択枠・版面枠ドラッグ・湾曲メッシュ表示・上部ページ別設定バー・「出力ページ」セレクタ（方向付き表記）を切り替えるようにした。コア（`src/clean/compose.rs`, `src/clean/enhance.rs`, `src/preview.rs`）に複数出力ページを 1 パスで描画する `render_cleaned_pages_preview_png[_bytes]` と Tauri IPC `render_cleaned_pages_preview`（投機キャッシュをページ単位参照＋未命中分のみ一括描画）を追加し、フロントのプレビューキャッシュも出力ページ単位の個別オーバーライドで分離した。
- **GUI 写真・図版自動保護トグル**: 「スキャン清書」詳細設定に「写真・図を保護する」（既定 ON、`whiten || darkenInk` 有効時のみ活性）を追加し、切り替え時の「変更あり」バッジ表示・After プレビュー更新・投機実行のキャンセル／再スケジュールに対応した。`GuiCleanOptions` は `protectFigures`（`#[serde(default = "default_true")]`）をコア `CleanOptions::protect_figures` へそのまま渡し、`gui/dist/settings.js` は旧設定 JSON に `protectFigures: true` を補完する。
- **写真・図版の自動保護（連続保護マップ）と `--no-protect-figures`**: Layer 2（`--whiten` / `--darken-ink`）有効時に既定で純 Rust・追加モデル 0 MB の `SignalFigureProtectionEstimator`（`src/clean/protect.rs`）を実行し、自然写真・網点写真・淡灰色塗りつぶし図・高輝度カラー図を連続保護重み `protect(x, y) ∈ [0, 1]` で保護する。`--darken-ink` は非保護・非紙画素の 20%ile（`S2_20`、疎テキスト／全面写真ガード付き）で黒点を推定して暗写真による黒点乗っ取りと白紙ドリフトを解消し、`--whiten` は `lerp(orig, whitened, 1 - p)` と高輝度彩度保護（`chroma_gate`）で淡灰図・黄色の白飛びと境界ハローを抑える。`--dry-run --format json` の `clean.pages[]` に `figure_protected_ratio` を追加（解除・スキップ・非適用時は省略、既存キー不変）。`--clean-mode mono` は最終 1-bit 符号化で階調が失われるため、写真混在ページは `auto` / `gray` 推奨。
- Layer 2 に文字濃度補正を追加（`--darken-ink` / `--ink-strength` 0.0..=1.0）。`--whiten` と同じ照明正規化後の解析画像からページごとの黒点（輝度の低パーセンタイル）を推定し、輝度のみを 0 側へ引き下げるトーンカーブを適用する。黒点が十分低いページは補正せず、色相（赤字・蛍光ペン）は保持する。`--dry-run --format json` の `clean.pages[]` に `ink_black_point` / `ink_applied` を追加（既存キーは不変）
- **GUI 文字濃度補正**: 「清書詳細設定」に「文字を濃くする」チェックボックスと強さスライダー（0.0〜1.0、オフ時は無効）を追加し、After プレビューと投機実行を設定変更に追従させた。`GuiCleanOptions` は `darkenInk` / `inkStrength`（範囲外は拒否）を受け取り、`gui/dist/settings.js` は旧設定 JSON に `darkenInk: false`・`inkStrength: 0.5` を補完する。投機指紋は文字濃度補正の有無と強さの変更で更新される
- **GUI プレビューのズームと閲覧操作**: プレビューを実際の PDF の縦横比で表示し、初期状態は領域にフィットさせた。プレビュー領域右上の浮動ズームバーから縮小・実寸（1pt = 96/72 CSS px の 100%）・拡大（25〜400% プリセット）・フィット・手のひらツールを操作できる。2 本指スクロール、Shift + ホイールの横スクロール、手のひらボタンと Space 押下中のドラッグ移動に対応し、高倍率時は 960 / 1600 / 2400px の高解像度プレビューをデバウンス付きで差し替える。`gui/dist/preview_view.js` に DOM 非依存の計算を集約し、プレビュー応答にページの物理寸法（`pageWidthPt` / `pageHeightPt`）を追加した
- **GUI 上下 2 分割対応**: ページ判定バーに「左右 | 上下」軸トグルを追加し、6 択を「上下2分割 / 上のみ / 下のみ」に切り替え可能にした。プレビューは赤い水平破線・左右端の目印・削除側マスク・「出力 1・上」「出力・下」「削除・上」等のバッジを表示し、分割位置は検出した `splitFrac`（未指定時 50%）に追従する。サイドバー詳細設定に「分割方向」「上下分割の出力順」を追加（旧設定 JSON は `auto` / `ttb` で補完）。「分割のみ」絞り込みは上下分割ページを含み、`--redact-hidden` の GUI 文言は片面出力全般（左/右/上/下のみ）に更新。表示ロジックは DOM 非依存の `gui/dist/split_controls.js` に集約。
- **上下見開きの安全自動検出 (`--split-axis <auto|lr|tb>`)**: 縦長ページを 90° 転置した画像に既存のノド判定（解答用紙グリッド保護・中央横断図表保護・適応ノド・白紙片面判定）をそのまま適用し、水平ノドを持つ上下見開きだけを `split_tb`（白紙片面は `top` / `bottom`）として検出。`auto` は大判（短辺 680pt 以上かつ長辺 950pt 以上）・同ファイル内の半分サイズ一致（±15%）・高さ/幅 1.85 以上のページに限定し、A4/B5/Letter/US Legal の単ページは分割しない。`--no-visual` の `auto` は縦長を分割しない。
- **上下 2 分割（手動指定・片面保持）**: `--split-tb-pages` / `--top-pages` / `--bottom-pages` / `--vertical-order <ttb|btt>` を追加。`/Rotate` 0/90/180/270 に対応した表示基準の上下クロップ分割を CropBox の書き換えのみで行い（再圧縮なし）、`--overlap`・`--adaptive-gutter`（水平ノド位置）・`--redact-hidden`（上のみ／下のみで外した側の画像データ除去）と併用できる。`--dry-run --format json` の各ページに `splitAxis`（`lr` / `tb`）・`splitFrac`・`topHalfBlank`・`bottomHalfBlank` を追加（既存キーは不変）。
- **GUI 湾曲補正メッシュエディタ**: サイドバー「スキャン清書」に「湾曲を補正する（ノド湾曲・撮影歪み）」と奥行き係数スライダを追加し、プレビューに青い格子メッシュ＋ドラッグ可能な赤い制御点（上下曲線・四隅）、出力ページ別の 自動 / 手動メッシュ / オフ 切替、リセット、Before / After 連携を実装。DOM 非依存の `gui/dist/dewarp_mesh.js`（単調 3 次スプライン補間・非交差クランプ・`--dewarp-mesh` 等価変換）と Tauri IPC `estimate_dewarp_mesh`（1 出力ページの推定メッシュ・曲率のみを返す軽量コマンド）を追加し、`GuiCleanOptions` / `GuiCleanPageOverride` / `GuiCleanFileOverrides` をコア `CleanOptions` の `dewarp` / `dewarpDepth` / `dewarpMode` / `dewarpMesh` へ厳密変換。`gui/dist/settings.js` は旧設定 JSON から `dewarp=false` / `dewarpDepth=2.0` を後方互換補完し、投機実行は `dewarp`・手動メッシュ変更時に指紋を変えて旧ジョブを協調キャンセル（ドラッグ中は SVG 再描画のみ、`pointerup` で 1 回だけ IPC 再スケジュール）
- **湾曲自動推定 CLI & 平坦ページ無劣化フォールバック (`--dewarp`, `--dewarp-pages`)**: Apache-2.0 クリーンルーム純 Rust 実装の `GeometricDewarpEstimator`（`src/clean/dewarp/trace.rs`）を追加し、150 DPI 解析画像（長辺上限 `2048px`）上で暗背景撮影ページの上下端エッジ追跡・縦書き/横書き日本語文字行曲線トレース（`analyze_writing_direction_vote` 統合＋水平罫線マスク後の垂直 RLSA）・ロバスト IRLS 曲面フィット・曲率保存マージン拡張を実行。平坦ページ・剛体スキュー・解答用紙外枠罫線・白紙グラデーションは `DewarpStatus::FlatSkipped` として再エンコードせず無劣化保持し、`--dry-run --format json` の `clean.pages[]` に `dewarp_status` / `dewarp_curvature` / `dewarp_mesh` を出力（`--dewarp-mesh` 手動指定は `auto` より優先、`--dewarp-pages P:off` は個別スキップ）。
- **湾曲補正コア & 手動メッシュ CLI (`--dewarp-mesh`, `--dewarp-depth`)**: 純 Rust の円筒曲面モデル（上下 natural cubic spline・4点射影ホモグラフィ・256分割弧長 LUT・Catmull-Rom 補間）を Layer 2 パイプラインに統合し、対象ページのみを単一パスで補正・無劣化ページ保持を実現（`--clean` 系オプションおよび `--rotate-pages` / `--redact-hidden` / `--ocr` と整合）。
- GUI 投機実行（バックグラウンド先読み）を追加（`src/speculative.rs` に `SpeculativeKey` 指紋・`SpeculativeCache` 最大 2 件 / 推定 256MB LRU・`AtomicBool` 協調キャンセル・`take_or_join` 途中合流・専用 rayon プール `(論理コア/2).max(1)` を実装。PDF 登録後 300ms デバウンスでローカル分割・清書・取得済みモデルのローカル OCR のみ先読みし、設定変更・ページ上書き・ファイル削除・ウィンドウ終了で即時キャンセル・キャッシュ解放。OpenAI 互換 API や未取得 OCR モデルのダウンロードは投機実行せず、実行ボタン押下前に出力先へファイルを作成しない。「分割を実行」はキャッシュ再利用／進行中ジョブへの合流を行い、After プレビューも投機キャッシュを再利用）
- GUI に「スキャン清書」統合を追加（サイドバーの無劣化清書・背景白地化チェックと「清書詳細設定」、プレビューの Before / After 切替トグル、ページ単位の 90° 左右回転・版面枠 4 辺ドラッグ＋リセット・無劣化清書オフ・白地化モード上書き。バックエンドに `GuiCleanOptions` / `GuiCleanPageOverride` / `GuiCleanFileOverrides` と `render_cleaned_page_preview` IPC を追加し、対象 1 ページだけを解析・エンコードする高速プレビューを提供。`gui/dist/settings.js` は旧設定 JSON からの `clean` 既定値補完と範囲サニタイズに対応し、DOM 非依存の `gui/dist/clean_controls.js` と Node 単体テストを追加）
- Layer 2 にモノクロ CCITT G4 出力・保守的デスペックル・ページ別モード上書きを追加（`--clean-mode mono` で積分画像相当の O(W×H) Sauvola 局所適応二値化＋既存 `fax` クレートによる `/CCITTFaxDecode` `/K -1` `/BlackIs1 false` 1bit 出力、`--despeckle` で 300 DPI 換算 3×3 px 以下の完全孤立黒点のみ除去し句読点・濁点・ルビを保護、`--clean-mode-pages <P:auto|gray|mono|off,...>` で出力ページごとにモード切替／`off` スキップ。`off` ページは `--redact-hidden` と併用時に Step 2 の無劣化 redaction 対象として保護）
- オプトインの Layer 2 背景白地化を追加（`--whiten` / `--whiten-strength <0.0..1.0>` / `--clean-mode <auto|gray>` / `--clean-dpi <72..=600>`）。`hayro` で 1 パス ラスタライズ後に 1/8 縮小画像の単調デキュー閉操作で照明面を推定し、周辺減光・ノド影・薄グレー地色を純白 `#FFFFFF` へ正規化しつつ赤字・中間調の色相と階調を保持する。`auto` は無彩色ページを `/DeviceGray`、カラー要素を含むページを `/DeviceRGB` の純 Rust JPEG でエンコードし、旧 Form・旧画像を含む未到達オブジェクトを `lopdf` 到達性走査で除去する（`--redact-hidden` 併用時は Step 4 で物理置換されるページの Step 2 redaction を省き、`/Annots` などのスキップ対象ページは従来どおり Step 2 で保護）
- 無劣化 Layer 1 清書を追加（`--clean` / `--deskew` / `--crop-border` / `--unify-margins` / `--margin-mode <keep-size|trim|a4|b5>` / `--content-box <P:X0,Y0,X1,Y1>` / `--no-clean-pages <PAGES>`。元画像ストリームを再圧縮せず Form XObject + CTM + クリップパスで傾き補正・外周黒枠除去・解答外枠保護・余白サイズ統一を実行し、`/Annots` を含むページは安全スキップして `--dry-run --format json` の `clean` フィールドへ記録）
- 入力ページ向き補正・適応ノド分割を追加（`--auto-rotate` で 90°/270° 横倒し孤立ページの向きを多数派・文字方向へ自動統一、`--rotate-pages <P:DEG,...>` で既存 `/Rotate` への時計回り追加回転を手動指定、`--adaptive-gutter` で中央 ±5% 範囲の最小分散ノド位置へ分割を微調整。無劣化クロップ分割を維持し、オプション未指定時は従来動作と完全互換）

### Changed
- 実機 Apple Intelligence に依存する E2E テストを `PDFUKEI_TEST_REAL_APPLE=1` の opt-in にし、通常の `make test` / `make ci` から除外。`make e2e-real-apple` で実機検証を実行でき、プロバイダ解決には `AppleProvider` 注入 seam を追加して `apple` 明示時の silent fallback 禁止・`auto` の非通信フォールバックを決定論的に検証するようにした
- OCR のローカル準備判定を `EngineDescriptor::is_locally_ready` へ移し、`src/speculative.rs` のエンジンID分岐とレイアウト再実装を削除した（`orono-tiny` / `pp-ocrv6` の探索規則は既存挙動を維持）
- `CleanOptions` / `SplitOptions` / `OcrOptions` に投機指紋計算メソッドを追加し、網羅的destructuringで新規オプション追加時の指紋漏れをコンパイルエラーにするようにした。あわせて GUI のローテーション・ページ上書き変換を共通ヘルパーへ集約した
- 出力ページ・CropBox・RTL順・redaction 対象の計画を `splitter::plan_output_pages` に集約し、preview の text-layer 要約と本体分割が同じ計画関数を使用するようにした（既存の出力 PDF バイト列は維持）
- 1ファイル処理の共通段階として `pipeline::split_pdf_file_with_ocr` / `resolve_rename_decision` / `resolve_output_path` / `suggest_metadata_for_pages` / `validate_output_target` / `commit_document` を追加し、CLI と GUI の分割・OCR・リネーム・埋め込み・保存処理を共有パイプラインへ寄せた

### Fixed
- `--whiten` と `--darken-ink` 併用時の文字濃化を単一照明正規化パスに統合し、紙地を保護したまま広域パワーガンマ＋`[210..236]` のソフト減衰テールと暗側専用 3×3 USM で明朝体の細画・ルビの白飛び（カスレ）を解消した。小凡例・色マーク向けの彩度減衰ゲートで高彩度の小要素を保持し、紙地テール限定の白地化と高輝度有彩色保護で暖色紙地・高輝度黄色・薄い裏写りの階調を維持する。Layer 2 の JPEG 再エンコード品質を 85 から 92 へ引き上げ、細画周辺のモスキートノイズを低減した
- Layer 2 の `auto` 色判定しきい値を 0.1% から 0.05% に下げ、地図の赤線などページの一部にしかない色要素もグレースケール化されずカラーで保持するようにした

## [0.9.8] - 2026-12-17

### Changed
- `orono-tiny` を 0.2.6 に更新（公開 API・通常出力・CER は変更なし。RGB ページからの行 crop 直接サンプリング、推論ロジットのフルコピー廃止、letterbox リサイズの行ストリーミング化による速度・メモリ改善と、入力サイズ上限・panicから`OronoError`への変換・ダウンロード一時ファイルの安全化を取り込み。固定モデルのリビジョンと SHA-256 は 0.2.5 と同一）
- `orono-tiny` を 0.2.5 に更新（公開 API・出力・CER は変更なし。ページ RGB 変換の共有、ランタイム能力定義の集約、tract plan 事前構築のキャッシュ残容量制限の修正を取り込み。固定モデルダイジェストは 0.2.4 と同一）
- `fax` を 0.3.0 に更新（CCITT の幅・高さが `u32` 化された API 変更に追従）
- 推移的依存を更新（`brotli` 9.1.6、`ctor` 1.0.15、`inventory` 0.3.26、`jobserver` 0.1.36、`link-section` 0.19.5、`zune-jpeg` 0.5.17）
- OpenAI 互換エンドポイントの `--ai-base-url` は `https://` を必須にし、`http://` はローカル開発用（`localhost` / `127.0.0.1` / `[::1]`）のみ許可するようにした。URL に userinfo・query・fragment を含む場合は拒否し、通信ログやデバッグ出力へ資格情報が出ないよう保護した

### Added
- `--redact-hidden` と GUI の「左のみ／右のみで外した側の画像データを除去」を追加。`--left-pages` / `--right-pages` や白紙片面の自動削除で外した側の画像データを出力 PDF から除去する（既定オフ）。Flate / CCITT G4 / JPEG baseline（ページ全体の単一画像と SMask/Mask）に対応し、未対応の形式・配置・既存テキスト層・注釈は成功扱いにせず理由つきエラーにする

### Fixed
- `--redact-hidden` の対応形式を検証メモに明文化し、generic 画像の CMYK / 16bit Gray / Indexed を可逆除去テストで固定した。progressive JPEG・4コンポーネント CMYK JPEG・JPEG 2000・JBIG2・CCITT G3 は理由付き fail-closed にするようエラーを明示化した
- `--redact-hidden` がページの `/Thumb` に加えて `/Metadata` も除去し、到達性走査で旧メタデータオブジェクトを掃除するようにした。OCR 透明テキストを含む既存テキスト演算子は非表示側テキスト除去に未対応である旨を明示し、理由付き fail-closed を維持・テストで固定した
- `--redact-hidden` を部分描画・ページ外はみ出し・複数画像・タイル・CCITT ステンシル・鏡像/90°配置・Flate インライン画像へ拡張し、共有 XObject はページごとに独立複製するようにした。CCITT の右側 crop / 回転後行 crop で crop 済み行をエンコードへ渡していなかった既存バグを修正し、抽出不能なインライン CCITT 等は理由付きで fail-closed にする
- preview の text-layer 要約で Layer 2 有効＋`--redact-hidden` 時に splitter と同じ「Layer 2 が物理置換するページは Step 2 redaction をスキップする」条件を使うように修正し、検査結果と本体出力の判断差を解消した
- 入力解析（向き補正・`analyze_document`）と `--redact-hidden` の redaction ページループへ協調キャンセルを伝播し、ページ境界で `CleanCancelled` を返すようにした（`analyze_document_with_cancel` / `redact_pages_with_cancel` を追加し既存 API は互換ラッパー維持）
- `--clean --unify-margins` の keep-size 中央値計算から `/Annots`・`--no-clean-pages`・非既定 `/UserUnit` のスキップページを除外し、After プレビュー側も同じ除外条件で統一サイズを計算するよう修正した
- `--whiten` の照明面推定で、通常の紙面・滑らかな周辺減光ページでは大面積前景向けの 4 回の曲面フィット反復をスキップする早期判定を追加した（大面積前景ページでは従来どおり補正し、空/1x1/NaN マップも安全に処理）
- Layer 1 の Form XObject 化でページの `/Group` を Form XObject 側へ移動して透明合成を一度だけ適用し、非既定の `/UserUnit` を持つページは `CleanSkipReason::UserUnit` として元ページを保持したまま明示スキップ・警告するようにした
- OCR 有効時の After プレビューが投機キャッシュを再利用できるよう、キャッシュ参照を OCR オプションを除いた分割/清書指紋で照合するようにした。`render_cached_preview` はマネージャのロックを解放してからドキュメントをシリアライズ・描画する
- GUI バッチ処理で上書きガードや AI メタデータ提案が失敗した場合に、消費済みの投機キャッシュ結果を保持・復元して再試行で再利用できるようにした（`SpeculativeManager::restore_cached` を追加し、OCR テキスト層埋め込みを最終検証後へ移動）
- GUI の After プレビューで 2 分割ページの出力ページ（前半/後半）を選択できるようにし、選択した出力ページ番号をプレビュー要求・版面枠・白地化モード・無清書上書きの状態キーと実行ペイロードへ一貫して反映するようにした
- 投機実行で設定を A→B→A と素早く切り替えると、キャンセル済み旧ジョブが running マップに残って新 A が `AlreadyRunning` になり処理が走らない問題を修正し、旧キーを running から除去して世代 ID で旧結果のキャッシュ汚染を防いだ。あわせて投機ジョブ内 panic を捕捉して join 待機を有限時間でエラー解除し、後続ジョブを実行可能にした
- 投機実行のメモリ推定が一律 4MiB/出力ページだったため 64 ページ超のスキャン PDF が常に 256MiB 上限を超えて即追い出され、`take_or_join` が eviction エラーになる問題を修正。推定を実ドキュメントのストリーム量と小さなオーバーヘッドに基づく現実的な値へ見直し、キャッシュに収まらない単一結果や LRU 追い出し後でも合流済みの呼び出し元へ結果を返せるよう共有結果スロットを導入した
- 清書・プレビューの PDF 処理で、`/Contents` ストリームの展開サイズに上限（512MiB）を設けて圧縮爆弾によるメモリ枯渇を防ぎ、極端に大きい `/MediaBox` や 0 幅・非有限のページ寸法を描画・解析前に検証・長辺上限（検出 2048px / Layer 1 解析 2048px / Layer 2 4200px）へ制限するようにした。壊れた PDF でも OOM・panic せずエラーまたは制限された出力になる
- `--whiten` が全面写真や大面積のカラーマップページで用紙背景を誤推定し、色・階調を純白へ飛ばしていた問題を修正。明るく低彩度な用紙候補画素の比率が閾値未満のページは白地化をスキップして元の色調を保持するようにした
- `--clean-mode mono` / `--despeckle` の Sauvola 二値化で、平均輝度が 128 未満の平坦領域を画素値にかかわらず暗部扱いしていたため、強い周辺減光で紙面が暗くなった隅が黒ベタ化する問題を修正し、暗い紙面境界と太い文字内部保護のテストを追加。あわせて CCITT G4 エンコーダの幅・高さ 0 入力で `chunks(0)` panic しないよう防御した
- 投機キャッシュが Ready の状態で 0 ページの After プレビューを要求すると `output_page_number - 1` の減算 panic に到達し得る問題を修正し、キャッシュ参照・低レベルプレビュー描画の入口で `ZeroPageNumber` を返すようにした
- Layer 2 清書の描画スケール上限が 4.0 倍（288 DPI）に固定され、`--clean-dpi 300`（既定）や最大 600 DPI の指定が反映されない問題を修正し、指定 DPI（72..600）どおりにラスタライズするようにした
- スキャン清書の余白統一（`--clean` / `--unify-margins` の既定 `keep-size`）で、単ページ維持（`KeepSingle`）になった解答用紙などのページを他ページの分割後サイズへ縮小・変形していた問題を修正。単ページ維持ページは元の表示サイズを保持し、分割由来ページのみ中央値サイズへ揃える（`--margin-mode a4` 等の明示指定は従来どおり全ページに適用）
- OpenAI 互換プロバイダの HTTPS 通信が rustls の provider 未設定で panic する問題を修正し、モデルダウンロードと共通の HTTP エージェント設定を使うようにした
- AI メタデータ応答の JSON 抽出が閉じ括弧→開き括弧の順序の出力で panic する問題を修正した
- モデルディレクトリの `SHA256SUMS` がディレクトリ外のパスを指す場合に拒否し、不一致エラーに実ファイルのハッシュ値を含めないようにした。モデルダウンロードにはサイズ上限を追加した
- PDF 分割の一時ファイル、通信ログ、モデルダウンロードの `.part` を `create_new` と一意な名前で安全に作成し、通信ログを Unix では作成時点から `0600` にした
- `--redact-hidden` で極端な画像寸法・非有限値・演算オーバーフローを含む PDF が panic や過大なメモリ確保を起こさないよう検査を追加した
- OCR 透明テキスト埋め込みの本番 `unwrap` を除去し、壊れた PDF でも panic せずエラーを返すようにした。Apple Intelligence ブリッジのエラー経路のメモリリークも修正した
- GUI の PDF 検査が同じファイルを二重に読み込み・解析していたのを 1 回にまとめた
- GUI のエラー表示のうち英語のままだったもの（I/O・PDF 解析・保存・OCR エンジン/モデル・重複入力など）を日本語化した
- GUI の OCR 計測記録が、バッチ後の AI 提案プレビューで OCR を実行すると件数が混ざる問題を修正し、直近のバッチ分だけを集計するようにした

## [0.9.7] - 2026-12-16

### Changed
- GUI の分割設定にある細かなパラメータ調整（アスペクト比しきい値・中央ノドの重なり・ノド標準偏差の上限）を、既定で閉じた「詳細設定」アコーディオンに折りたたみ、既定値から変更がある場合は「変更あり」バッジを表示するようにした
- 解答用紙・グリッド判定をピュア Rust の古典的画像処理（積分画像による局所適応二値化・方向別モルフォロジー細線抽出・閉じた空枠セル面積と中央横断罫線・非罫線文字密度の解析）へ刷新し、地図や棒グラフを含む問題見開きの誤維持を抑えつつ、薄色・点線罫線や左右2段組・中央貫通原稿用紙・中央跨ぎ訂正枠の解答用紙を単ページ維持できるようにした
- `orono-tiny` を 0.2.4 に更新し、検出・認識の高速化（aarch64 の検出器 `ReduceMax` の NEON 化を含む）と内部のエラー処理・ページ並列判定の修正を取り込んだ。複数ページの OCR は `orono-tiny` の並列ページ API（`PagesOptions` 既定 concurrency 2）で処理する
- README とドキュメント（日英）に、`--left-pages` / `--right-pages` と白紙側を落とす自動判定（左のみ／右のみ）は `CropBox` を書き換えるだけで、表示されない側の画像データが PDF に残る旨の注意書きを追加
- README と CLI ドキュメント（日英）に、ページ削除オプション（`--drop-pages` / `--drop-blank`）の違い、ページ番号の基準、`--dry-run --format json` での確認方法、`--left-pages` / `--right-pages` は削除用途ではない旨を追記
- GitHub Pages（日英）に OCR 性能の変遷ページを追加し、OCR 有効時の速度・ピーク RSS の実測、技術的背景、バージョンごとの変化、リリース間比較の方法をまとめた。あわせて `docs/release-metrics/` に初回の計測記録とリリース時の計測手順を追加
- 依存ライブラリを更新: `hayro` 0.9 → 0.10、`lopdf` 0.47 → 0.48（`Object::Real` の f64 化に追従）、`base64` 0.22 → 0.23、Tauri 2.13.1 ほか lockfile 内の互換更新

### Added
- GUI の左上のタイトルロゴ（`pdfukei`）に公式サイト（GitHub Pages）へのリンクを追加
- CLI `--prune-dropped-pages` と GUI の「削除対象のページを出力PDFから完全に削除」を追加。`--drop-pages` / `--drop-blank` 等で削除したページのオブジェクトと未参照オブジェクトを出力 PDF から物理的に除去する（既定は従来どおりページツリーから外すのみで、データはファイルに残る）

### Fixed
- 片面が白紙の表紙見開きで左右合算の輝度標準偏差が薄まりページ全体が誤削除される不具合、および余白の広い記述問題ページが誤って白紙判定される不具合を修正（見開きの白紙判定を左右独立評価にし、局所コントラスト連結成分ガードを追加）
- GUI の一括処理で AI 提案段階が常に 95% 固定となり、終わっていないように見える問題を修正。AI 提案中と保存中は 99% を維持して段階メッセージを更新し、AI 応答待ちと保存中は経過秒数を表示する

## [0.9.6] - 2026-12-14

### Changed
- 既定の OCR エンジンを `pp-ocrv6` から `orono-tiny` に変更。`--ocr` のみの実行は orono-tiny を使う。従来の動作に戻すには `--ocr-engine pp-ocrv6` か環境変数 `PDFUKEI_OCR_ENGINE=pp-ocrv6` を指定する。`--ocr-model medium` / `small` は pp-ocrv6 専用のため、`--ocr-engine pp-ocrv6` を併記する。`--help` と `--list-ocr-engines` で orono-tiny を推奨と表示する
- GUI の OCR 既定を orono-tiny にし、初めて OCR を有効にしたときにエンジン選択ダイアログ（orono-tiny を推奨表示）を出す。選択は GUI 設定（`ocr.engineChosen`）に保存され、次回以降は出ない。OCR を有効にした履歴のある既存設定は選択済みとして扱い、従来のエンジンを維持する
- GUI 配布物の同梱モデルを PP-OCRv6 `small`（約31MB）から orono-tiny（約22MB）に変更。既定エンジンが初回起動から完全オフラインで動く。PP-OCRv6 の `small` / `medium` は選択時に初回ダウンロードで取得する（同梱から外れるため、オフライン環境で PP-OCRv6 を使い続けるには事前にキャッシュするか `--ocr-model-dir` を指定する）。Windows の配布物も同じステージスクリプトで組み立てる
- orono-tiny を 0.2.0 に更新（モデルの固定リビジョンと SHA-256 は変更なし）

### Added
- GUI の OCR 設定に「OCRの計測記録を送る…」を追加。直近のバッチの匿名の計測記録を既存の報告ダイアログに差し込み、利用者が内容を確認・編集してから GitHub の issue 作成画面を開く（自動送信なし）
- `--ocr-report`: OCR 後に匿名の計測記録（エンジン、ページ数、行数、平均信頼度、1 ページあたりの秒数、ピーク RSS）を stderr に Markdown で出力する。認識テキスト・ファイル名・パスは含まず、何も送信しない。品質や性能の報告を issue に貼るためのもの
- OCR エンジン `orono-tiny`（縦書き・横書き混在向けの日本語 OCR、純 Rust・`tract` 推論）。`--ocr-engine orono-tiny` で選択でき、`--list-ocr-engines` と GUI のエンジン選択にも表示される。モデル 4 ファイル（約22MB）は初回に固定リビジョンから取得して SHA-256 を検証し、OS 標準キャッシュに保存する。`--ocr-model-dir` での明示指定、`PDFUKEI_ORONO_MODEL_BASE_URL` でのミラー指定にも対応する。`PDFUKEI_OCR_MODEL_DIR` はエンジン間で共有されるため、orono-tiny を選ぶときは PP-OCRv6 のレイアウトのディレクトリを別の場所に向けるか、`orono-tiny/` サブディレクトリを用意する。
- 初回のモデル取得中も進捗（ファイル番号・受信量）を GUI のプログレスバーと CLI の stderr に表示する。キャッシュ済みのモデルでは何も表示しない

## [0.9.5] - 2026-12-12

### Added
- OCR エンジンの選択機構（`--ocr-engine <ID>`・環境変数 `PDFUKEI_OCR_ENGINE`・`--list-ocr-engines`）。`--ocr-model` は選択中エンジン内のバリアント名になり、不正な組み合わせは有効な候補つきでエラーにする。`--format json` の `ocr` に `engine` を追加（既存の `model` / `model_source` は不変）
- GUI の OCR 設定にエンジン選択（組み込みエンジンが複数あるときのみ表示）。IPC に任意の `engine` を追加し、省略時は `pp-ocrv6`

### Changed
- BREAKING（ライブラリ API）: `OcrOptions.model` を `Option<String>`（エンジン既定は `None`）に変更し `engine: String` を追加。`PureOnnxOcrBackend::from_options` を `ocr::build_backend` に置き換え、`OcrDocumentResult.model` は `String`、`engine` を追加

## [0.9.4] - 2026-12-11

### Added
- CLI の一括処理（複数 `<INPUT>`＋`--output-dir`。件別継続・サマリ出力。GUI `process_batch` 相当を CLI/API から利用可能に）
- CLI の上書きガードと `--force`（既存出力への黙示上書きを拒否。入力と同じパスの指定は `--force` でも常に拒否）
- CLI の `--left-pages` / `--right-pages`（片面だけ残す指定。コアの 5 種上書きが CLI からすべて到達可能になり CLI ファースト parity を回復）
- CLI の `--dry-run`（出力ファイルを作らず判定だけ表示）と `--format json`（検査結果の機械可読出力）。LLMエージェントやスクリプトが分割前に判定を確認できる。`docs/cli.html`・`docs/en/cli.html` のオプション表も同期
- CLI の `--ocr` によるオンデバイス日本語 OCR 抽出（PP-OCRv6 `small`/`medium`＋`hayro` 分割後ラスタライズ。`--no-split`・`--ocr-model`・`--ocr-model-dir`・`--ocr-min-score` 対応。`--dry-run --format json` の `ocr` オブジェクトにページ別テキスト・ポリゴン座標・信頼度を出力。外部通信なし）
- CLI の実出力時 `--ocr` による無劣化・透明テキスト PDF 埋め込み（極小 Glyphless フォント＋`ToUnicode` CMap＋`CropBox`/`Rotate` 整合の不可視テキスト追記。元画像・元コンテンツは無改変、既存テキスト層ページはスキップ、`--force-ocr` で置き換え。同一ディレクトリ一時書き込み＋アトミックリネーム保存）
- CLI の `--suggest-metadata` による AI メタデータ提案（ファイル名案・カテゴリ・要約の `metadata` 出力。`--ai-provider auto` は Apple Intelligence（macOS 26+ 対応環境のオンデバイス推論、外部通信なし）→内蔵ヒューリスティック自動フォールバック、`apple`/`heuristic` で明示選択可。`--apply-rename` で出力名へ反映（入力不変・上書きガード・同名連番））
- GUI の OCR・AI 支援統合（PBI-12: 透明テキストOCRトグル・AIメタデータ提案カード・承認/却下つきリネーム・OpenAI互換の通信中バッジと7日間保持の通信ログ閲覧。PP-OCRv6 `small` モデルを macOS `.app`・Windows 配布物に同梱し初回からオフライン動作。ロジックはコア共有・ゼロビルド維持、秘密情報は保存しない）
- AI メタデータ提案時の PDF XMP・`/Info` 埋め込み（CLI `--suggest-metadata`・GUI AI 提案での実出力時に、固定12カテゴリを XMP `dc:subject` `<rdf:Bag>` 先頭および `pdf:Keywords`・`/Info` `/Keywords` へ、要約を `dc:description`・`/Info` `/Subject` へ同期書き込み。既存の XMP プロパティ・既存タグを重複排除しつつ保持し、既存 `/Metadata` ストリームはインプレース置換）
- CLI の `--ai-provider openai-compat` によるユーザー選択式 OpenAI 互換プロバイダ連携（`--ai-base-url`/`--ai-model`/`--ai-api-key-env` 環境変数経由。`auto`/`apple`/`heuristic` では環境変数があっても通信しない。stderr 通信中インジケータ表示＋7日保持のマスク済み JSONL 通信ログ＋失敗時の元 PDF 無改変保証）

### Changed
- BREAKING: `--force-ocr` now *replaces* the embedded text layer instead of overlaying on top of it. There is no overlay mode anymore; omit the flag to keep the original text
- AI メタデータ提案（ファイル名・カテゴリ・要約）の品質を大幅向上：カテゴリ体系を用途・文書形態ベースの12種（`試験・評価` / `教材・学習資料` / `契約・法務` / `会計・経理` / `公的・行政・手続き` / `業務・企画・会議` / `マニュアル・仕様書・手順書` / `論文・調査レポート` / `一般書籍` / `技術書` / `漫画・コミック` / `その他・一時保管`）へ拡張し全プロバイダで単一正本化。ページ構造を保持する冒頭＋末尾ゾーン抽出（`sample_context`）、Apple Intelligence の `DynamicGenerationSchema` 制約付き日本語構造化出力、OpenAI 互換プロンプト統一、年度・漢数字和暦・複数行表紙統合対応ヒューリスティック、AI プロバイダ（`apple` / `openai-compat`）出力への既定オンのヒューリスティック補正（漢数字和暦→算用数字正規化・表紙年度補完・CLI `--no-ai-heuristic` / GUI トグルで無効化可）、および既 OCR 済み・デジタル日本語 PDF 向けの `ToUnicode` CMap テキスト復号を実装
- オンデバイス OCR の精度を大幅向上：デフォルトモデルを `medium`（PP-OCRv6）に変更し、モデル公式の検出後処理設定（`det_postprocess_from_model_config(true)`）・`det_limit_side_len=1536`・250 DPI（上限 4096px）を有効化。さらに極小ルビ（ふりがな）行の除外、非 JIS X 0208 簡体字→日本新字体正規化（例: `满`→`満`）、見出し混在時の行クラスタリングおよび段組ページ番号の読み順を改善
- GUI の「選択中の提案を確認」実行中にスピナー・処理ステップ（PDF 解析→OCR モデル準備→ページ別 OCR 進捗バー→AI 推論）とボタン無効化表示を追加し、一括処理でも全 AI プロバイダで AI 提案生成ステージを表示
- GUI の対象ファイル一覧で変換完了後に元ファイル名の隣へ変換後ファイル名（`元.pdf → 変換後.pdf`）を表示するように改善
- `README.md` および GitHub Pages（日英 `index.html` / `guide.html` / `cli.html`）を最新の GUI 機能（OCR・AI 提案カード、段階進捗スピナー、12 カテゴリ＋XMP 埋め込み、変換後ファイル名表示、既存テキスト層の可視化と置換、上書き保護）と `v0.9.3` の最新画面スナップショット 8 枚で全面更新
- GUI の OCR・AI 支援がベータ版である旨を明示（サイドバーの見出しにベータバッジ＋注意書き、`README.md` の GUI 節も「ベータ」表記に更新）

### Fixed
- GUI の進捗バーで単一ファイル処理時や OCR 実行中（例: `15/16ページ`）に完了ファイル数ではなく 1 始まりの現在ファイル番号を割っていたため最初から `100%` と表示される不具合を修正（ファイル内ページ進捗を反映し、完了までは最大 `99%` とする）
- 透明テキスト埋め込みで `Tf` と `Tm` の二重スケールにより実効フォントサイズが爆発し、`pdftotext` や macOS プレビュー等で文字が欠落・バラバラな順序で抽出される問題を修正（`1 Tf`＋表示空間基底ベクトルに基づく 4 回転×縦横統一 `Tm` 計算へ刷新し、`Deg180` の Y 座標反転バグも解消）
- OCR を有効にすると2ページ目以降が白紙になる問題を修正（透明テキスト埋め込み時にインライン `/Resources` を全ページで使い回し、各ページ固有の `/XObject` 画像参照が失われていた。参照共有の場合のみ再利用し、インライン辞書はページごとに書き直す。回帰テスト付き）
- GUI の「選択中の提案を確認」で AI プロバイダが自動（オンデバイス）のまま実行するとアプリが異常終了する問題を修正（Apple Intelligence ブリッジの Swift 連携フラグが GUI バイナリに引き継がれず、初回のオンデバイス推論で SIGABRT していた。`gui/src-tauri/build.rs` でも弱リンク＋ランタイムパスを付与し、 linkage の CLI/GUI  parity を `architecture_guard` で固定）
- GUI の一括処理でも既存出力ファイルへの黙示上書きを拒否し、CLI と同一の上書きガードを適用（入力と同一パスの指定は常に拒否）
- バッチの重複入力を事前に検出して理由つきで拒否し、同一実体（シンボリックリンク経由を含む）の入出力指定を見逃さないようにした
- GUI の上書き拒否を日本語で案内し、アプリ内で上書き可否を選べるようにした
- CLI のバッチ／`--dry-run` の JSON 出力キー構成を `docs/cli.html`（日英）へ文書化した

## [0.9.3] - 2026-12-08

### Added
- GUI の「要望・不具合を送る」ボタンから診断情報付きの GitHub issue 下書きを開く機能（送信前確認・編集、パス・ファイル名・ユーザー名の自動伏せ、宛先固定 `issues/new`、長文・起動失敗時のクリップボード案内。アプリ自身はネットワーク通信なし）
- Linux（x86_64 / aarch64）・Intel Mac（x86_64）向けビルド済み CLI アーカイブ（次回リリース以降。`release.yml` に `build-linux` ジョブと macOS クロスコンパイルを追加し、Homebrew Formula を `on_macos` / `on_linux` のマルチアーキ対応へ刷新）
- GitHub Pages 利用ガイドの GUI スナップショットを現行 UI で撮り直し、issue 報告ダイアログのシーンを追加（ダークモード・`v0.9.2`）
- `cargo install pdfukei` による CLI 導入手段（`Cargo.toml` の `homepage`・`exclude` 整備、タグ公開時の crates.io 自動公開 `publish-crates-io` ジョブ追加。初回のみオーナーによる手動公開と Trusted Publishing 登録が必要）

### Fixed
- 診断情報の CPU アーキテクチャ表示がバックエンド取得になり、Apple Silicon で `x64` と誤表示されていた問題を修正

### Changed
- GitHub Pages を日英別の「概要」「利用ガイド」「CLI」の 3 ページ構成に刷新し、困ったときの対処と GitHub issue の案内を追加
- README を CLI 利用者向けに整理し、開発・リリース手順を CONTRIBUTING へ移動

## [0.9.2] - 2026-12-07

### Added
- エージェント向け不変条件の自動ガードテスト（`tests/architecture_guard.rs`: 無劣化・純 Rust・ゼロビルド GUI・CLI/GUI ロジック共有、`tests/cli_help_parity.rs`: CLI と README オプション表の同期検証）
- 簡潔なドメイン要約メモ（`docs/domain-notes.md`: 不変条件 5 項、テストコードへのポインタ付き）

### Changed
- `AGENTS.md`・`CONTRIBUTING.md` を最小ポインタ構成に縮小し、`docs/architecture.md` を削除（各記述はテストコードを正本化）
- GUI の分割オプションおよび出力先フォルダの自動保存・復元機能（不正データや削除済み出力先フォルダへの安全フォールバック付き）
- GitHub Pages (`docs/index.html`, `docs/guide.html`) への Homebrew / Scoop 導入導線を追加
- Homebrew Tap (`armaniacs/homebrew-pdfukei`: CLI Formula + GUI Cask) および本リポジトリ直下の Scoop Bucket (`bucket/pdfukei.json`, `bucket/pdfukei-gui.json`) を整備
- マニフェスト生成スクリプト (`scripts/render-package-manifests.py`) とリリースワークフロー (`.github/workflows/release.yml`) によるタグ公開時の Scoop / Homebrew Tap 自動更新連携を追加（`HOMEBREW_TAP_TOKEN` 未設定時は安全にスキップ）

## [0.9.1] - 2026-12-04

### Added
- Windows 版アプリ用アイコン生成 (`gui/src-tauri/icons/icon.ico`)
- Windows GUI で出力 PDF をエクスプローラー表示する機能 (`explorer /select,`)
- GitHub Actions CI (`check-workspace-windows`) および Release (`build-windows`) の Windows 自動ビルド対応
- GitHub Releases 公開時の `SHA256SUMS.txt` 生成および `actions/attest-build-provenance@v2` によるビルド来歴証明
- GitHub Pages への最新 Release 直接ダウンロード導線および初回起動手順（macOS Gatekeeper / Windows SmartScreen / チェックサム・Attestation 検証）の追加

### Changed
- `thiserror` による型付きドメインエラー (`PdfukeiError`) を導入し、CLI・GUI・コアライブラリ間で設定バリデーションを共有化
- 肥大化していた `detector` をサブモジュール（`mod.rs` / `image.rs` / `direction.rs`）へ分割し、試験解答用紙グリッド検出を行方向の単一シーケンシャル走査へ最適化
- PDF `/Producer` 記録と macOS `xattr` 処理を `metadata.rs` へ分離して全 `unsafe` 不変条件を明文化し、`&SplitOptions` / `&'static str` 中心の借用 API・結合テスト・doctest を強化
- `README.md`・`CONTRIBUTING.md`・`AGENTS.md`・`docs/architecture.md`・GitHub Pages に macOS / Windows / Linux の動作条件・配布構成を明記し、日本語表現を推敲

## [0.9.0] - 2026-12-04

### Added
- PDF 全体の縦書き（右開き）/ 横書き（左開き）自動検出（`/ViewerPreferences`・縦書き CMap フォント・スキャン画像プロジェクション異方性解析）および CLI `--direction <auto|ltr|rtl>`
- 日本の試験問題・解答用紙（原稿用紙のマス目グリッド・中央を横断する罫線・狭い隙間）を単ページとして自動維持する高度な判定ロジック
- 特定ページの「分割する / 分割しない」手動オーバーライド機能（GUI プレビュー上の切替コントロールおよび CLI `--keep-pages` / `--split-pages` / `--drop-pages`）
- ほぼ白紙のページおよび見開きのほぼ白紙な片面（表紙＋白紙裏表紙など）の自動検出・自動削除機能（GUI「ほぼ白紙のページ・片面を自動削除」・プレビュー斜線削除マスク・左のみ/右のみ/削除切替、CLI `--drop-blank`）
- 分割後 PDF への `pdfukei <version>` メタデータ記録（PDF `/Info` `/Producer` に既存値を保持して追記）および macOS 拡張属性（`kMDItemWhereFroms`「入手先」・Finder タグ・Finder コメント）の自動引き継ぎ
- GUI ヘッダー（タイトル横）へのバージョン番号表示（`get_app_version` コマンド経由で `CARGO_PKG_VERSION` を自動反映）
- 日英バイリンガル対応の GitHub Pages サイト（`docs/index.html`・`docs/guide.html`、合成サンプル PDF から撮影した GUI スナップショット 5 シーン付きの完全利用ガイド）
- `Makefile`（`build`/`release` 分離、`check`、`test`、`e2e`、`ci`、`~/.local/bin` への `install-cli`、`/Applications` への `install-app`、`uninstall`）
- CLI 実バイナリ E2E テスト (`tests/e2e_cli.rs`)、GUI バックエンドテスト、macOS `.app` バンドル E2E 検証スクリプト (`scripts/e2e-gui.sh`)

### Changed
- macOS GUI (`gui/dist/`) を製本・印刷所の校正台テーマに刷新（ネストカード廃止、厳格な 3 段階タイポグラフィ、印刷トンボ付き分割ガイド、セグメントラジオ絞り込み）

### Fixed
- GUI プレビューステージで `hidden` 属性が CSS の `display: flex` に上書きされ、待機画面・ローディング・プレビュー画像が同時に並んでいた表示不具合を修正

## [0.1.0] - 2026-12-04

### Added
- CLI (`pdfukei`)
  - 2 段階の見開き自動判定（アスペクト比判定 + ピュア Rust PDF レンダラ `hayro` と `rayon` による 72dpi グレースケール中央ノド検出）
  - `lopdf` による無劣化 `CropBox` クロップ分割（`/Rotate` 0/90/180/270°、親 `/Pages` 継承属性、`--rtl` 右開き、`--overlap` ノド重なり対応）
  - 全 CLI オプション（`-o/--output`, `--rtl`, `--ratio`, `--overlap`, `--no-visual`, `--gutter-threshold`, `-q/--quiet`）
  - 混在ダミー PDF を動的生成するユニットテスト・結合テスト一式
- macOS GUI (`pdfukei-gui`)
  - Tauri v2 + ゼロビルド Vanilla HTML/CSS/ES Modules デスクトップアプリ
  - 複数 PDF ドラッグ＆ドロップ一括処理、オプション設定 UI、分割ライン＆重なり帯ビジュアルプレビュー、ページ別判定ログ、リアルタイム進捗、Finder 表示
  - アプリアイコン生成スクリプト (`scripts/generate-icon.py`) および macOS `.app` バンドル作成スクリプト (`scripts/build-macos-app.sh`)
- 開発基盤
  - Apache-2.0 ライセンス、`AGENTS.md`、`CONTRIBUTING.md`、`docs/architecture.md`、GitHub Actions CI/Release ワークフロー
