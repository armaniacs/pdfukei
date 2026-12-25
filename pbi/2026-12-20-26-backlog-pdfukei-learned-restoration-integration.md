# PBI: `pdfukei` の独立文書復元ライブラリ依存・統合（CLI/GUI・モデルストア）

> ステータス: **詳細設計・両スライス実装完了（`pdfukei` 0.10.0 向け）**（2026-12-25: `doc-restoration = "=0.2.0"` 公開を受け、[設計書](../docs/superpowers/specs/2026-12-25-doc-restoration-super-res-design.md) を確定し、[Slice 1: Core+CLI](archive/2026-12-25-01-feat-doc-restoration-super-res-core-and-cli.md)（DONE・アーカイブ済み）と [Slice 2: GUI+同梱](archive/2026-12-25-02-feat-gui-super-res-toggle-and-bundle.md)（DONE・アーカイブ済み）へ分割・実装完了。以下は 2026-12-20 時点の親構想・履歴）

## ユーザーストーリー
`pdfukei` の利用者・メンテナとして、独立公開された `doc-restoration` Rust クレートを `pdfukei` の opt-in 機能として利用し、CLI・GUI からぼやけた日本語スキャンを復元したい、なぜならモデル推論を `pdfukei` 内に複製せず、`orono-tiny` と同じ exact pin 依存・モデルストア・薄いアダプタ構成で、既定の無劣化出力と既存機能を壊さずに利用したいから

## 優先度
- 独立リポジトリ側順位: 6 / 6（`doc-restoration-rs` PBI-25 の公開済みクレートに依存。研究 go 判定後の製品統合。**`pdfukei` 0.10.0 以降で実装**、0.9.9 には含めない）
- RICE 目安: 6.30（Reach=9 / Impact=3.0 / Confidence=0.70 / Effort=3.0）
- 根拠: 研究実装は独立 Rust ライブラリとして公開し、`pdfukei` はそれを利用する方針。本 PBI が `pdfukei` の製品コードを変更する唯一の PBI であり、`orono-tiny = "=0.2.6"` の exact pin + `src/ocr/orono_model_store.rs` と同じパターンを踏襲する。台帳は [研究ラウンド台帳](https://github.com/armaniacs/doc-restoration-rs/blob/main/pbi/2026-12-20-00-backlog-license-clean-document-restoration-research.md)、計画は [研究計画書](https://github.com/armaniacs/doc-restoration-rs/blob/main/docs/superpowers/specs/2026-12-20-license-clean-document-restoration-research-plan.md)。

## ビジネス価値
- 独立ライブラリの研究成果を `pdfukei` の CLI・GUI から使えるようになり、モデル実装・公開・保守をクレート側へ分離できる
- exact pin 依存・モデルストア・薄いアダプタにより、モデル更新やライセンス/SHA-256 検証を独立クレートのリリースと同期して管理できる
- 新オプション未指定時は既存の出力 PDF・`--enhance-text`・OCR/分割/清書契約を完全に不変に保ち、opt-in 利用者だけが学習復元の恩恵を得られる
- 測定方法: `doc-restoration` の公開 API を利用した CLI/GUI E2E（合成 PDF・固定モデルまたはテスト用マニフェスト）、未指定時の既存出力バイト一致回帰、モデル欠落/破損/不正パス時の原子的エラー、`RUSTC_WRAPPER="" make ci` と `make e2e-app` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: pdfukei が独立公開された doc-restoration クレートを opt-in オプションで利用し、元 PDF を変えずに復元出力を得る
  Given PBI-25 で公開された doc-restoration クレートのバージョンと、権利クリアなモデル資産マニフェスト（固定 URL/SHA-256）がある
  And   合成スキャン PDF と利用可能なローカルモデル/キャッシュがある
  When   pdfukei の opt-in 学習復元オプションを付けて CLI（または GUI）で処理する
  Then   pdfukei は独自に推論を再実装せず公開クレートの API を共有コアアダプタ経由で呼び、復元済み PDF を出力する
  And    入力 PDF は不変で、モデルの SHA-256 検証・オフラインキャッシュ・明示モデルディレクトリの挙動が既存 OCR モデルストアと同様に機能する

Scenario: 新オプション未指定・既存機能・純 Rust 制約が完全に不変である
  Given 学習復元オプションを付けない実行と、既存の `--enhance-text`・`--ocr`・`--ocr-sidecar`・既定分割のテストがある
  When 新オプション未指定で合成 PDF を処理し、既存 CI ガードとドキュメント整合テストを実行する
  Then  出力 PDF は本変更前とバイト一致し、既存の OCR JSON/透明テキスト/清書/分割の契約と回帰テストはすべて不変である
  And    `Cargo.toml` は `doc-restoration` を exact pin（既定 feature のみ）で依存し、`Cargo.lock` に `ort`/`onnxruntime` 等のネイティブランタイムが混入せず、`RUSTC_WRAPPER="" make ci` と GUI 変更時は `make e2e-app` が全緑である

Scenario: モデル欠落・破損・SHA-256 不一致・不正オプションでは出力を残さず明確なエラーになる
  Given モデルディレクトリが存在しない、モデルファイルが破損している、SHA-256 がマニフェストと食い違う、または出力先/オプションが不正である
  When  CLI または GUI で学習復元を実行する
  Then  既存の出力先ガードと原子的保存方針に従って処理前に、または PDF/成果物を途中で残さずに明確なエラーを返す
  And    GUI では日本語のエラーメッセージが表示され、CLI では既存のエラー分類・終了コード・ドキュメントに沿ったメッセージになる
```

## 受け入れ基準
- [ ] **独立クレート依存（推論を再実装しない）**:
  - `pdfukei` の `Cargo.toml` に PBI-25 で公開されたクレートを **exact pin** で追加する（`orono-tiny = "=0.2.6"` と同様。例: `doc-restoration = "=x.y.z"`）。既定 feature のみを有効にし、`ort` 等のネイティブランタイム feature を有効化しない
  - モデル推論・前後処理・モデルマニフェスト検証のロジックを `pdfukei` 内に複製せず、公開クレート API を呼ぶ薄いコアアダプタのみを追加する
  - `tests/guards/architecture_guard.rs` の純 Rust・ネイティブランタイム禁止ガードを維持し、`doc-restoration` の既定 feature が純 Rust であること、`Cargo.lock` に禁止ランタイムが混入しないことをテストする
  - `orono-tiny` 等の既存依存・exact pin 方針・モデルマニフェスト検査（`tests/guards/model_manifest_parity.rs` 等）と整合させる
- [ ] **共有コア・CLI 統合**:
  - 学習復元を実行する opt-in の CLI オプションを追加する（名称は実装前に決定し、既存 `--enhance-text` との併用順/排他・モデル指定・モデルディレクトリ指定をヘルプと README に明記する）。未指定時は既存の出力 PDF と完全に同一（バイト一致）である
  - 既存の出力先ガード（入力と同一禁止、既存出力は `--force` なし拒否）、原子保存、`--dry-run`（書き出しなし）、`--ocr` / `--ocr-sidecar` / `--enhance-text` / 分割・清書との相互作用を既存契約に沿って設計・テストする
  - 共有コア（`src/pipeline.rs` 等）に薄いアダプタを置き、CLI と GUI が同じ処理・モデル検証・エラー変換を共有する（`I5`）
- [ ] **モデルストア・オフライン・ライセンス**:
  - `orono_model_store.rs` の既存パターンに合わせ、固定 URL・SHA-256 マニフェスト・OS キャッシュ・明示ローカルディレクトリ・オフライン時の明示エラー・原子的ダウンロード（opt-in の取得経路がある場合）を実装する。既定で暗黙の外部送信をしない
  - モデル資産のライセンス・出所（PBI-21〜24 合成データ学習の自前モデル）・SHA-256・対応クレートバージョンを定数/マニフェストに記録し、クレートとモデルのバージョン不整合を明確にエラーにする
  - GUI でモデルを同梱/ステージングする必要がある場合は、既存 OCR モデル同様に固定 SHA-256 検証付きのビルド/ステージ手順とパッケージテストを整備し、CLI 単体パッケージへ大容量モデルを混入させない
- [ ] **GUI 統合**:
  - `GuiOcrOptions` 等の既存設定パターンに倣い、学習復元を opt-in で有効化する設定・後方互換デフォルト OFF・設定保存/サニタイズ・バッチ実行引数・進捗/エラー表示を追加する（`gui/src-tauri/src/main.rs`, `gui/dist/{ai_metadata.js,app.js,index.html}` 等）
  - モデル準備・処理中・完了/失敗の既存進捗イベント・ログに統合し、モデル欠落/破損/SHA-256 不一致/未対応入力で日本語エラーを表示し、出力を途中で残さない
  - 既存の GUI 契約テスト（JS `node --test`・Rust GUI 単体テスト）を追加・維持する
- [ ] **ドキュメント・互換性・検証**:
  - `README.md` オプション表（`tests/guards/cli_help_parity.rs` と同期）、`docs/cli.html` / `docs/en/cli.html`（`tests/guards/docs_site.rs` と同期）、必要に応じ `docs/guide.html` / `docs/en/guide.html`（日英 `id` 一致）、`CHANGELOG.md` を更新する
  - 未指定時の既存出力 PDF バイト一致、既存 OCR JSON キー・透明テキスト・分割無劣化・清書・sidecar の回帰テストを維持する
  - 新機能の E2E（合成 PDF、固定モデル/テスト用マニフェスト、モデル欠落/破損/不正パス、`--force` 上書き方針、`--dry-run`）、統合テスト、単体テストを追加する。重量級の実モデル E2E は opt-in 環境変数等で分離し、通常 CI はオフライン・高速に保つ
  - `RUSTC_WRAPPER="" make ci` 全緑、GUI 変更を含むため可能な環境で `make e2e-app` も全緑。結果メモと研究ラウンド台帳・メイン台帳を更新する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 合成 PDF に対し、学習復元オプションあり/なしの CLI 実行を比較し、なしは既存出力とバイト一致、ありは公開クレート経由で復元出力が生成され入力 PDF が不変であることを確認する（重い実モデルは opt-in テスト、通常 CI は小さなテスト用モデル/固定マニフェストまたはクレートのテストモードを利用）
- モデルディレクトリ欠落・モデル破損・SHA-256 不一致・不正オプション・既存出力あり（`--force` なし）で、非ゼロ終了し出力 PDF/一時ファイルを残さないことを確認する。`--force` で正しく上書きされ、原子的ロールバックが効くことを確認する
- `--dry-run` で学習復元を指定しても書き出しなし・既存の dry-run JSON 契約が壊れないことを確認する
- GUI の設定/バッチ/進捗/エラー契約テスト（JS と Rust バックエンド）を追加し、`make e2e-app` でバンドル検証する

### 統合テスト
- `pdfukei` の共有コアアダプタが公開クレートのモデル読み込み・SHA-256 検証・復元結果・エラー分類を正しく変換し、CLI/GUI の両経路で同一結果になることを確認する
- モデルストアの固定 URL/マニフェスト定数・オフラインキャッシュ・明示ディレクトリ解決を、既存 OCR モデルストアのテストパターンに倣って検証する。クレート/モデルのバージョン不整合エラーをテストする
- `Cargo.lock` / `Cargo.toml` の guard テストで `doc-restoration` が exact pin・既定 feature のみであり、`ort`/`onnxruntime` 等が混入しないこと、`tests/architecture_guard.rs` の純 Rust 制約が維持されることを確認する
- 既存の未指定時回帰（バイト一致・OCR JSON・透明テキスト・分割・清書・sidecar）を維持する

### 単体テスト
- 共有コアアダプタの入力画像変換・設定変換・モデルバージョン検証・エラー変換・キャンセル/境界値（0 ページ、巨大入力、非有限値等）
- CLI 引数解析・バリデーション・ヘルプ/ドキュメント同期、GUI 設定サニタイズ・デフォルト OFF・後方互換・IPC パラメータ変換
- モデルストアの SHA-256 検証・欠落/破損/未知バージョン・オフラインエラー・原子的取得（該当時）

## 実装アプローチ
- **Outside-In**: まず「未指定時は既存出力バイト一致」と「公開クレートを opt-in で利用すると復元出力が得られる」E2E テストを定義し、次に共有コアアダプタ・CLI を実装、最後に GUI とドキュメントを同期する。
- **Red-Green-Refactor**: モデルストア・アダプタ・CLI オプション・GUI 設定を小さなテスト可能な単位で追加し、`orono-tiny` の exact pin・モデルストア・エラー日本語化パターンを踏襲する。推論ロジックは書かず、公開クレート API の呼び出しに徹する。
- **互換性優先**: 既存の出力先ガード・原子的保存・無劣化既定分割・OCR/清書/sidecar 契約を回帰テストで固定してから新機能を追加する。重量級実モデルテストは opt-in に分離し、通常 CI を遅くしない。

## 見積もり
5 SP（要チームでの見積もり。GUI 統合・モデル同梱ステージング・実モデル E2E の範囲により変動）

## 技術的考慮事項
- 依存関係: PBI-25 で公開されたクレートを exact pin（例: `doc-restoration = "=x.y.z"`）で追加。既定 feature のみ（純 Rust `tract`）を有効化し、`ort` 等のネイティブランタイム feature は使わない。新規の外部 PDF ライブラリ・推論ランタイムを追加しない。`orono-tiny` の exact pin/モデルダイジェスト同期と同様に、モデルマニフェストのバージョン・SHA-256 を定数とガードテストで一致させる。
- モデルストア: 既存 `src/ocr/orono_model_store.rs` の固定 URL・SHA-256 検証・キャッシュ・明示ディレクトリ・原子的取得・オフラインエラーを踏襲する。モデルサイズ・配布先・GUI 同梱要否を計測して決め、CLI パッケージへの不要な大容量同梱を避ける。
- 共有処理: 埋め込み・PDF 保存・進捗通知・エラー処理は既存 `src/pipeline.rs` / CLI / GUI パターンを共有し、学習復元は既存清書/Layer 2 とどう合成するか（オプション名・適用順・排他/併用・`--enhance-text` との関係）を設計書/README に明記する。可能なら既定 OFF・原本保持・出力 PDF の原子保存を維持する。
- オプション名: 仮称は置くが、既存 CLI との一貫性・ヘルプ/ドキュメント同期・`cli_help_parity` ガードを満たす最終名を実装前に確定する。
- 進捗・キャンセル: 長時間のモデルロード/ページ推論に既存の進捗イベント・キャンセル・エラー日本語化を適用する。GUI のバッチ実行・投機キャッシュとの相互作用（学習復元を投機対象にするか）を既存設計に沿って明記する。
- ライセンス: クレートは `MIT OR Apache-2.0`、モデル資産は別ライセンス/SHA-256 を README・NOTICE・CHANGELOG・GUI のライセンス表示に反映する。研究用コード・重みを `pdfukei` パッケージへ混入させない。
- テスト分離: 実モデル推論の重量級 E2E は opt-in 環境変数・固定 SHA-256 モデルで実行し、通常 CI は既存どおりオフライン・高速を維持する。

## 実装者向け注記

### 現状コードの確認（フェーズ0 実施済み・2026-12-20）
```bash
# 独立クレートの既存利用パターン（orono-tiny）
grep -n "orono-tiny\|orono_model_store\|OronoOcr\|model_source" Cargo.toml src/ocr/*.rs | head -80
# 出力保存・共有パイプライン・ガードの確認
grep -n "fn commit_document\|fn split_pdf_file_with_ocr\|ensure_writable_output" src/pipeline.rs src/cli.rs src/main.rs | head -40
grep -n "NATIVE_RUNTIME_CRATES\|ort\|onnxruntime\|pure.rs" tests/guards/architecture_guard.rs | head -60
# GUI 設定・OCR オプションの既存配線
grep -n "GuiOcrOptions\|opt-ocr\|DEFAULT_OCR_SETTINGS\|buildBatchOcrParams" gui/src-tauri/src/main.rs gui/dist/app.js gui/dist/ai_metadata.js gui/dist/index.html | head -80
```
確認済み事実:
- `pdfukei` は `orono-tiny = "=0.2.6"` を exact pin で依存し、`src/ocr/orono_model_store.rs` で固定 SHA-256 検証・キャッシュ・明示ディレクトリ・原子的取得を実装している。独立クレート統合の先例として踏襲する。
- 共有保存処理は `src/pipeline.rs` の `commit_document` / `split_pdf_file_with_ocr`、出力先ガードは `src/cli.rs` の `ensure_writable_output`、GUI エラーは `format_gui_error`（網羅 match で日本語化必須）にある。既存の原子的保存・ロールバック契約を守る。
- `tests/guards/architecture_guard.rs` は純 Rust・外部 PDF ライブラリ禁止・`ort`/`ort-sys`/`onnxruntime` 禁止・GUI ゼロビルド等を検査する。`tests/guards/cli_help_parity.rs` と `docs_site.rs` は README/docs 日英のオプション同期を要求する。
- 2026-12-20 時点で `doc-restoration` クレートの依存・学習復元オプション・GUI 設定は未実装。PBI-25 の公開済みクレートとモデルマニフェストが入力になる。研究計画・PBI-21〜25・任意 PBI-27・PBI-28〜33・研究ラウンド台帳は独立リポジトリ [armaniacs/doc-restoration-rs](https://github.com/armaniacs/doc-restoration-rs) で管理し、本 PBI は `pdfukei` 側の製品統合のみを扱う。
- **実装時期**: オーナー決定（2026-12-20）により、`doc-restoration` の `pdfukei` への利用は **`pdfukei` 0.10.0 以降**とする。PBI-25 完了後に着手条件を確認し、0.9.9 リリースには含めない。0.9.9 では既存の分割・清書・OCR・sidecar のみを提供する。
- 本 PBI は PBI-25 完了後に着手する。`src/`・`gui/`・`Cargo.toml` の変更を伴うが、モデル推論ロジックは書かない。

### 実装手順
1. PBI-25 のクレート公開バージョン・API・`docs/pdfukei-integration.md`・モデルマニフェストを確認し、`Cargo.toml` に exact pin で追加する。CLI/GUI の最終オプション名・`--enhance-text` との関係・適用順を設計メモに固定する。
2. 未指定時の既存出力 PDF バイト一致・既存 OCR/清書/分割/sidecar 回帰テストを先に固定し、モデルストアの定数/検証/オフラインエラーと `Cargo.lock` ネイティブランタイム禁止ガードのテストを追加する。
3. 共有コアアダプタ（公開クレート呼び出し）と CLI オプション・バリデーション・原子的保存・`--dry-run` を実装し、合成 PDF とテスト用モデル/固定マニフェストで E2E を green にする。
4. GUI の設定（既定 OFF・後方互換）・バッチ引数・進捗/エラー・モデルステージング（必要時）を実装し、JS/Rust 契約テストと `make e2e-app` を確認する。
5. README オプション表・`docs/cli.html` / `docs/en/cli.html`・必要に応じ `docs/guide.html` / `docs/en/guide.html`・`CHANGELOG.md` を同期する。
6. 重量級実モデル E2E を opt-in で実行して性能・品質・エラーを記録し、結果メモ・研究ラウンド台帳・メイン台帳を更新する。`RUSTC_WRAPPER="" make ci` と `make e2e-app` を全緑にする。

### 落とし穴
- **推論ロジックの重複・クレート API の無視**: モデル推論や ONNX 処理を `pdfukei` 側に書かない。公開クレートの API・エラー・バージョン検証を使い、薄いアダプタに留める。
- **既定出力の回帰**: 新オプション未指定時に出力 PDF が変わると重大な契約違反。既存の無劣化既定分割・既存 `--enhance-text`・OCR JSON/透明テキスト/sidecar/清書のバイト一致・回帰を必ず確認する。
- **互換でない feature の混入**: `doc-restoration` のネイティブランタイム feature を有効化すると `Cargo.lock`/architecture guard 違反。既定 feature のみを exact pin で使い、lockfile ガードテストを追加する。
- **モデル同梱・ライセンス表記漏れ**: 大容量モデルを CLI パッケージやソースへ不用意に同梱しない。GUI ステージングは固定 SHA-256 検証付きにし、モデル/クレートのライセンス・NOTICE・CHANGELOG を同期する。
- **エラー経路の物残り**: モデルロード・推論・保存の途中失敗で PDF/sidecar/一時ファイルを残さない。既存の原子的保存・ロールバック・`safe_fs` パターンを使う。
- **ドキュメント同期漏れ**: `cli_help_parity` / `docs_site` / 日英 `id` 一致 / GUI 契約テストを忘れず更新する。GUI エラーは `format_gui_error` の網羅 match に追加し日本語化する。
- **重量級テストを通常 CI に混入**: 実モデル E2E は opt-in・固定マニフェスト・環境変数で分離し、通常 CI の速度とオフライン性を維持する。

## Definition of Done
- [ ] `pdfukei` は PBI-25 の公開済み `doc-restoration` クレートを exact pin・既定 feature のみで依存し、推論ロジックを複製せず共有コアアダプタ経由で CLI/GUI から opt-in 利用できる
- [ ] モデルストア（固定 URL/SHA-256/オフラインキャッシュ/明示ディレクトリ/バージョン整合）と、モデル欠落/破損/SHA-256 不一致/不正オプション時の原子的エラー・`--force` 方針・`--dry-run` が実装・テストされている
- [ ] 未指定時の出力 PDF バイト一致・既存 `--enhance-text`/OCR/分割/清書/sidecar 契約不変・純 Rust/ネイティブランタイム禁止ガードがテストで固定されている
- [ ] GUI の設定（既定 OFF・後方互換）・バッチ引数・進捗/エラー・モデルステージング（必要時）が実装され、JS/Rust 契約テストと `make e2e-app` が通る
- [ ] README（オプション表）・`docs/cli.html` / `docs/en/cli.html`・必要に応じ日英 guide・`CHANGELOG.md` が同期され、`RUSTC_WRAPPER="" make ci` が全緑である
- [ ] 結果メモを `pbi/` に記録し、研究ラウンド台帳・メイン台帳を更新している（任意発信 PBI-27 は必要に応じ状態のみ記録）
