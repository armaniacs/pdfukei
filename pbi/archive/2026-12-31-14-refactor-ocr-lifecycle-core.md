# PBI: OCR バックエンドの再構築ライフサイクルを core へ共有化する

> **ステータス**: **READY**
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）— 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)
> **実行順**: 7 / **RICE**: 2.0（R6 I1 C1.0 E3） / **種別**: refactor / **候補**: 5
> **依存**: PBI 13（OCR EngineDescriptor 変更後のチェーン。13 → 14 → 15 の順）

## ユーザーストーリー

CLI と GUI の両方を保守する開発者として、OCR バックエンドの panic 時再構築ライフサイクルを CLI バイナリ（`src/main.rs`）ではなく共有コア（`src/ocr/session.rs` 等）に置きたい、なぜなら 現在 `RebuildingOcrBackend` と 3 メソッド分の `catch_unwind` 手書きが `src/main.rs` に閉じており、OCR Backend の契約変更・メソッド追加のたびに CLI バイナリ内のラッパーを手で追従させなければならず、GUI 側のような他の呼び出し元が同じ安全境界を再利用できないから。

## 優先度

- 台帳: PBI 14（RICE 2.0: R6 I1 C1.0 E3 / 出所: DRY・SoC レビュー 候補5）
- 依存関係: **PBI 13 に依存**（`src/ocr/engine.rs` / `src/ocr/engines/` を変更する PBI 13 の後チェーン。13 → 14 → 15。本 PBI は `src/ocr/session.rs` 新設と `src/main.rs`・`src/ocr/mod.rs` が主担当、バッチ B2）
- 分類: refactor（外部挙動・エラー文言・ログ文言・panic 包囲契約は不変）

## 背景（現状と file:line・2026-12-31 実測）

- `src/main.rs:49-182` に `RebuildingOcrBackend<R>` が CLI バイナリ内の private 型として定義されている。
  - 構造体と doc コメント: `src/main.rs:35-59`（`backend: Option<Box<dyn OcrBackend>>`、凍結した `engine: (String, String, OcrModelSource)`、`supports_page_stream: bool`、`rebuild: R`）
  - `new` / `ensure_backend`: `src/main.rs:61-91`（`rebuild` 失敗は `PdfukeiError::OcrModel("OCR backend rebuild failed: {err:#}")` に写像）
  - `with_backend`: `src/main.rs:97-113`（`catch_unwind(AssertUnwindSafe(...))` で panic 時に `self.backend = None` にして `resume_unwind(payload)`）
  - `impl OcrBackend`: `src/main.rs:116-182`。ラベル系 3 メソッドは凍結値・`supports_page_stream` 転送、`warmup_once`（`:129-131`）と `recognize_image`（`:133-135`）は `with_backend` 経由、`recognize_images`（`:137-156`）と `recognize_page_stream`（`:162-181`）は**同じ panic 処理を `catch_unwind` で手書き**している（`:145-155`、`:169-180`）。`recognize_images` の `Option<Result<...>>` を返す都合で `with_backend` の `Result<T>` シグネチャに乗らず、3 メソッド分の unwind 処理が分散している。
- 利用箇所: `src/main.rs:747-755` のバッチループで `RebuildingOcrBackend::new(backend, move || build_backend_reporting_downloads(&ocr_options))` として包む（`build_backend_reporting_downloads` は `src/main.rs:240-243`）。単一ファイル経路（`src/main.rs:273-297`）と dry-run 経路（`:760-775`）はこのラッパーをそのまま `&mut dyn OcrBackend` として使う。
- 既存テスト: `src/main.rs:1320-1367`（`rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one`、`FakeLoopOcrBackend` は `:1216-1233`）と `src/main.rs:1406-1449`（`rebuilding_ocr_backend_forwards_page_stream_and_drops_on_panic`、`FakeStreamingOcrBackend` は `:1369-1404`）。どちらも `#[cfg(test)] mod tests` 内で `RebuildingOcrBackend` を直接構築しており、CLI バイナリのテストでしか pin されていない。
- コア側: `src/ocr/mod.rs:196-248` に `OcrBackend` trait（`model_source` / `engine_id` / `model_variant` / `warmup_once` / `recognize_image` / `recognize_images` / `supports_page_stream` / `recognize_page_stream`）。`src/ocr/` 配下に `session.rs` は未存在（`engine.rs` / `engines/` / `measurement.rs` / `model_store.rs` / `orono_model_store.rs` / `reading_order.rs` / `render.rs` / `sidecar.rs` / `text_normalize.rs` / `mod.rs` のみ）。`src/ocr/mod.rs:1-42` が `pub mod` 宣言と re-export を持つ。
- `src/lib.rs:45` に `pub mod ocr;`、`src/lib.rs:47` に `pub mod panic_guard;`（`catch_panic` は `src/main.rs:328-333` の `with_panic_contained` 経由で利用）。
- GUI 側: `gui/src-tauri/src/ocr.rs:108-133`（`extract_with_progress_and_cancel`）は呼び出しごとに `build_backend_with_progress` で新規構築しており、再利用も panic 時再構築も行っていない。**GUI の再利用変更は本 PBI の対象外**（別途判断）。
- `CHANGELOG.md:28,60` と `pbi/archive/2026-12-28-25-fix-apply-rename-ghost-reservation.md:44`・`pbi/archive/2026-12-30-18-feat-orono-tiny-streaming-tuning.md:46` が `RebuildingOcrBackend` の panic 時再構築契約を pin している。

## ビジネス価値

- CLI バイナリからライフサイクル実装が消え、`src/main.rs` の OCR 関心事が「オプションからの backend 構築（`build_backend_reporting_downloads`）とバッチへの配線」だけになる（測定方法: `src/main.rs` の削減行数と `RebuildingOcrBackend` 定義の消失、`make ci` 全緑）
- 3 メソッド（`warmup_once` / `recognize_image` / `recognize_images` / `recognize_page_stream` のうち unwind 保護対象）の panic 時ドロップ処理が 1 つのヘルパーに集約され、`OcrBackend` にメソッドを追加した際の panic ガード実装漏れが起きにくくなる（測定方法: `catch_unwind` 出現箇所が core の 1 箇所に集約されることの grep 確認）
- `RebuildingOcrBackend` が `pdfukei::ocr` の公開（または `pub` モジュール）API としてライブラリテストで固定され、CLI/GUI 共有コアの一員になる（測定方法: `src/ocr/session.rs` の単体テストで既存 2 契約＋追加ケースが通ること）
- 後続 PBI 15（出力予約・finalize 共有化）が `src/main.rs` を触る前に `main.rs` から OCR ライフサイクルを分離しておくことで、バッチ配線変更とのコンフリクト面を減らす（測定方法: バッチ B2 内の担当ファイル排他）

## BDD受け入れシナリオ

```gherkin
Scenario: panic した OCR インスタンスが破棄され、次回利用で遅延再構築される
  Given RebuildingOcrBackend が panic_on_recognize=true のバックエンドを保持している
  When 1 ファイル目の warmup_once が成功した後に recognize_image が panic する
  Then panic は resume_unwind で再送出され catch_panic を通じて per-file エラーになる
  And その時点では再構築は行われず backend は None になっている
  And 2 ファイル目の最初の利用で rebuild が 1 回呼ばれ新しいインスタンスが再 warmup される
  And 古いインスタンスは二度と参照されない

Scenario: ページストリーミング転送と常時ラベル維持の契約が保たれる
  Given supports_page_stream=true のバックエンドをラップしている
  When recognize_page_stream が panic する
  Then panic は再送出されインスタンスは破棄されるが supports_page_stream は true のまま返る
  And 次回 recognize_page_stream 呼び出しで再構築されたバックエンドへ転送され、進捗コールバックとキャンセルフラグがそのまま渡る

Scenario: 再構築失敗と通常エラーは既存のエラー写像のまま返る
  Given rebuild クロージャが Err を返す、またはバックエンドが Result::Err を返す
  When warmup_once / recognize_image / recognize_images / recognize_page_stream を呼ぶ
  Then rebuild 失敗は PdfukeiError::OcrModel("OCR backend rebuild failed: {err:#}") として返る
  And recognize_images / recognize_page_stream の None（未対応）と Some(Err(..)) の区別は移設前と同じである

Scenario: CLI の利用・再利用・panic 時再構築の挙動が変わらない
  Given --ocr 付きのバッチ実行で複数ファイルが連続処理される
  When core 移設後の CLI を実行する
  Then 正常ファイル間では同一バックエンドが再利用され warmup は先頭 1 回だけで、panic を包囲したファイルの次でローカルモデルから再構築される（ダウンロードは走らない）
```

## 受け入れ基準

- [x] `RebuildingOcrBackend`（構造体・`new`・`ensure_backend`・`with_backend`・`OcrBackend` 実装、現在の `src/main.rs:35-182` 相当）が `src/ocr/session.rs`（新設）へ移設され、`src/ocr/mod.rs` からモジュール宣言と必要な re-export が行われている。`src/main.rs` からは private 定義と専用 import（`OcrBackendSlot` の周辺を除く）が消え、`pdfukei::ocr::session::RebuildingOcrBackend`（または re-export 経路）を参照してバッチループ（`src/main.rs:747-755`）で従来どおり `new(backend, move || build_backend_reporting_downloads(&ocr_options))` と包む
- [x] `warmup_once` / `recognize_image` / `recognize_images` / `recognize_page_stream` の unwind 保護が `with_backend` 系の 1 本の共有処理（例: `with_backend` を `Option<Result<...>>` 返却メソッドも扱える形、または `with_backend` + `with_backend_optional` の薄い共有コア）へ統合され、`catch_unwind` と `self.backend = None` / `resume_unwind` の重複が解消されている。panic 時の `AssertUnwindSafe` と再送出セマンティクスは不変
- [x] CLI の挙動不変: 正常ファイル間のバックエンド再利用（warmup は先頭 1 回）、panic を `with_panic_contained` が包囲した後の遅延再構築＋再 warmup、`rebuild` 失敗時のエラー文言 `OCR backend rebuild failed: {err:#}`、凍結ラベル（`engine_id` / `model_variant` / `model_source` / `supports_page_stream`）の報告、`recognize_images` の `None` フォールバック — これらすべてが移設前と同一（既存 CLI テスト・E2E・golden が無変更で green）
- [x] `rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one`（`src/main.rs:1320-1367`）と `rebuilding_ocr_backend_forwards_page_stream_and_drops_on_panic`（`src/main.rs:1406-1449`）の検証内容が `src/ocr/session.rs` の単体テストへ移設（または同等以上で再現）され、`src/main.rs` 側の重複テストは残さない。必要に応じて `recognize_images` 経路の panic ドロップと rebuild 失敗メッセージのテストを追加する
- [x] GUI の再利用変更は行わない: `gui/src-tauri/src/ocr.rs:108-133` は毎回新規構築のまま変更せず、`RebuildingOcrBackend` の GUI 配線も追加しない（別途判断）
- [x] 公開 API の扱いが明記され、`RebuildingOcrBackend` が `#[cfg(test)]` 限定にならず core モジュールとしてコンパイルされる（テスト専用ではなく CLI 本番経路で使うため）。`src/lib.rs` / `src/ocr/mod.rs` のモジュール doc に `ocr::session` の責務が 1 行で追記される
- [x] `RUSTC_WRAPPER="" make ci` が全緑（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）。`tests/guards/architecture_guard.rs` の無劣化・ピュア Rust・CLI/GUI ロジック共有ガードが無変更で green

## テスト戦略

- **移設前ベースライン**: 変更前に既存テスト件数と `make ci` の green、CLI E2E golden を記録する。`RebuildingOcrBackend` の 2 テストが現在どのアサーションを pin しているか（warmup 回数・rebuild の遅延性・`supports_page_stream` の凍結・panic メッセージ）を一覧化する。
- **Red → Green**: まず `src/ocr/session.rs` にモジュールとテスト（既存 2 本の移設＋`recognize_images` の panic 後ドロップ、`rebuild` 失敗時の `OcrModel` 写像、`recognize_images`/`recognize_page_stream` が `None` を返すバックエンドでのフォールバック透過）を追加して失敗を確認し、実装を移設して通す。
- **単体**: `src/ocr/session.rs` 内のモック `OcrBackend`（既存の `FakeLoopOcrBackend` / `FakeStreamingOcrBackend` 相当）で、panic → ドロップ → 遅延再構築 → 再 warmup、エラー伝播、ラベル凍結を検証する。panic は `pdfukei::panic_guard::catch_panic` 経由で捕捉し、既存の再送出契約（`resume_unwind`）を変えないことを確認する。
- **CLI 回帰**: `src/main.rs` の `batch_apply_rename_releases_reservation_when_write_never_happens`（`:1235-1318`、`FakeLoopOcrBackend` を `run_batch` へ注入）および CLI E2E / golden をそのまま green に保つ。必要なら `main.rs` 側に「バッチで panic したファイルの次に再構築される」配線テストを 1 本残す（実体ロジックのテストは session.rs 側へ集約）。
- **ガード**: `tests/guards/architecture_guard.rs` と `cli_help_parity` が無変更で通ることを確認する。`grep -n "catch_unwind\|RebuildingOcrBackend" src/main.rs` で定義・重複 unwind 処理が消えていることを確認する。
- 検証コマンド: `RUSTC_WRAPPER="" make ci`（最終ゲートは `make ci`。GUI 実装は変更しないが、必要に応じ `make build` でバイナリビルドを確認）。

## 実装アプローチ

1. **現状の契約をテストで固定**: 既存 2 テストの内容と `RebuildingOcrBackend` の全メソッド（`model_source` / `engine_id` / `model_variant` / `warmup_once` / `recognize_image` / `recognize_images` / `supports_page_stream` / `recognize_page_stream`）の転送内容を読み、移設先テストの期待値を確定する。
2. **`src/ocr/session.rs` を新設**: doc コメント（`main.rs:35-48` の設計意図: 再利用・panic 時ドロップ・遅延ローカル再構築・`ocr_measurement` には触れない）ごと `RebuildingOcrBackend<R>` を移設する。型・フィールド・可視性は必要最小限で公開する（例: `pub struct RebuildingOcrBackend<R>`、`pub fn new(...)`、メソッド）。`src/ocr/mod.rs` に `pub mod session;` と必要なら `pub use session::RebuildingOcrBackend;` を追加し、`src/lib.rs:15` の ocr モジュール doc と `src/ocr/mod.rs` 先頭 doc の記述を 1 行整合させる。
3. **unwind 処理の共有化**: `with_backend<T>`（`Result<T>` 返却用）と `recognize_images` / `recognize_page_stream`（`Option<Result<...>>` 返却用）の重複を、内部の単一ヘルパー（例: `fn guard<T>(&mut self, f: impl FnOnce(&mut dyn OcrBackend) -> T) -> T` 相当で panic 時に `backend = None` + `resume_unwind` する形、`ensure_backend` の失敗は既存どおり `Result` で返す）に集約する。`recognize_images` の「rebuild 失敗は `Some(Err(OcrModel(..)))`、バックエンドの `None` は `None` のまま」という分岐を壊さないこと。panic 時の `AssertUnwindSafe` と `resume_unwind(payload)`、ドロップのタイミング（panic 直後・rebuild は遅延）を厳密に維持する。
4. **`src/main.rs` を配線のみに**: 定義ブロック（`:35-182`）を削除し、`use pdfukei::ocr::session::RebuildingOcrBackend;`（または re-export 経由）へ置換。`run_batch` の `RebuildingOcrBackend::new(...)`（`:747-755`）とコメント参照（`:749`）を維持・更新する。`OcrBackendSlot`（`:32-33`）は main.rs に残す。
5. **テスト移設**: `FakeLoopOcrBackend` / `FakeStreamingOcrBackend` の必要なものを `src/ocr/session.rs` の `#[cfg(test)] mod tests` へ移し、既存 2 テスト＋追加テストを通す。`main.rs` のテストからラッパー単体テストを除き、バッチ配線の回帰テスト（`:1235-1318`）は残す。
6. **検証**: `RUSTC_WRAPPER="" make ci` 全緑を確認し、`git diff` が `src/ocr/session.rs` 新設・`src/ocr/mod.rs`・`src/main.rs`・`src/lib.rs` doc（任意）に収束していることを確認する。

## 見積もり

- 3 SP（約 150 行の型移設＋unwind ヘルパー 1 本への統合＋既存テスト 2 本の移設と追加テスト。新規依存・外部仕様変更なし。`OcrBackend` trait 自体は変更しない）

## 技術的考慮事項

- **panic 後の状態**: `Recognize_images` / `recognize_page_stream` は `Option<Result<Vec<Vec<OcrRawLine>>>>` を返すため、`with_backend<T>` の `Result<T>` にそのまま乗らない。ヘルパー設計は戻り値型を汎用 `T` にするか、`Result` 系と `Option<Result>` 系で薄い 2 関数を共有コア 1 本の上に置く。どちらでも `self.backend = None` と `resume_unwind(payload)` の 1 箇所化を優先する。
- **rebuild の遅延性**: panic 直後に rebuild を呼んではならない（`rebuilds.get() == 0` の既存アサーション）。次回の `ensure_backend` で初めて再構築し、`rebuild` 失敗は `PdfukeiError::OcrModel(format!("OCR backend rebuild failed: {err:#}"))` に写像する文言を変えない。
- **ラベルの凍結**: `new` 時に `engine_id` / `model_variant` / `model_source` / `supports_page_stream` を読み取り、panic で `backend = None` の間も凍結値を返す。再構築後も同じ `OcrOptions` を使う前提であり、`new` 時の凍結を移設後も維持する。
- **`OcrOptions` とエラー型**: core 側は `crate::{PdfukeiError, Result}` と `crate::ocr::{OcrBackend, OcrModelSource, OcrOptions...}` を直接使えるので、main.rs にあった `pdfukei::` パス表記を core 内の相対パスへ直す。`rebuild` クロージャの境界は main.rs の `use anyhow::Result;` により `R: FnMut() -> anyhow::Result<Box<dyn OcrBackend>>` であり（`main.rs:3,61,80-85`）、`anyhow` は core の通常依存（`Cargo.toml:34`）なので移設後も境界を同値に保てば `main.rs:752-754` の閉包をそのまま渡せる。`PdfukeiError::OcrModel(format!("OCR backend rebuild failed: {err:#}"))` への写像は保つ。
- **`ocr_measurement` は触らない**: `RebuildingOcrBackend` のリセットは測定スロットに触れない既存の契約（`main.rs:46-48`）を維持する。
- **GUI**: `gui/src-tauri/src/ocr.rs:108-133` は毎回構築のまま。GUI 側の再利用は別途判断であり、本 PBI で `extract_with_progress_and_cancel` のシグネチャや挙動を変えない。
- **依存チェーン**: PBI 13 が `src/ocr/engine.rs` / `src/ocr/engines/` を触るため、本 PBI はその後に着手する（同じ `src/ocr/mod.rs` の宣言追加と競合しうるため rebase 時に `pub mod session;` の位置だけ確認する）。PBI 15 が `src/main.rs` を触るため、`RebuildingOcrBackend` の削除で `main.rs` の差分を先に確定させる。

## 実装者向け注記

- `src/main.rs` の `#[cfg(test)] mod tests` は `use super::*;` で `RebuildingOcrBackend` を使っているため、定義削除後にコンパイルエラーが出たら `FakeLoopOcrBackend` / `FakeStreamingOcrBackend` の移動先と `use` を整理する。`batch_apply_rename_releases_reservation_when_write_never_happens` は `FakeLoopOcrBackend` を直接 `run_batch` へ渡しているので、`main.rs` 側に残すなら最小限のモック定義（`panic_on_recognize: false` 固定）だけ残すか、テストサポート側へ寄せる。
- `recognize_page_stream` は `on_page_done` と `cancel` をそのまま転送すること（移設前 `main.rs:171`）。`recognize_images` も `images` と `on_page_done` をそのまま転送する（`:147`）。
- 既存テストの負の検証コメント（`main.rs:1322-1325`: `self.backend = None` が無いと再構築されず失敗する）は移設先にも残し、テストが実際にドロップ→再構築を検証していることを明示する。
- `src/ocr/mod.rs:28` の re-export 群に `RebuildingOcrBackend` を加えるかは公開 API の広さで決める。少なくとも `pub mod session;` でパスは安定させる。
- 変更後、`grep -pn "catch_unwind" src/main.rs src/ocr/session.rs` で `main.rs` から unwind 手書きが消え、`session.rs` に集約されていることを確認する。
- ユーザー向けの挙動変更はないため、内部 refactor として `README.md` / `CHANGELOG.md` は原則更新不要（判断を実装記録に残す）。`CHANGELOG.md:28,60` の既存記述は移設後も `RebuildingOcrBackend` の名称・挙動が同じなので修正不要。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする（session.rs の単体テスト＋既存 CLI 回帰テスト＋`make ci` 全緑で検証）
- [x] 受け入れ基準をすべて満たす（移設後の `src/ocr/session.rs`、`src/main.rs` の差分、テスト移設・追加結果を記録）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録。移設 2 本は session.rs 側で同等以上のアサーションを維持）
- [x] `RUSTC_WRAPPER="" make ci` 全緑
- [x] ドキュメント更新済み、または内部 refactor でユーザー向け変更がないため更新不要と判断を記録（`src/ocr/mod.rs`・`src/lib.rs` のモジュール doc の整合を確認）
- [ ] コードレビュー完了（PR で実施）
- [x] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）
