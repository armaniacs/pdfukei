# PBI: super-res バックエンドを包含 panic 後に無効化・再構築する

> ステータス: **READY**（2026-12-31 起票・未着手）
> 種別: fix / 実行順: 9 / RICE: 4.0

## ユーザーストーリー
`--super-res` を複数ファイルのバッチで使う利用者として、あるファイルの処理が包含 panic で失敗した後も、残りのファイルが壊れた推論状態を引き継がず正常に処理されてほしい。なぜなら、OCR バックエンドは `RebuildingOcrBackend` で panic 後にインスタンスを破棄して再構築しているのに、super-res バックエンドだけは同一プロセスキャッシュを再利用し続けており、不安定な状態のまま後続ファイルの処理結果や安定性を損なう恐れがあるから。

## ビジネス価値
- 包含 panic（`with_panic_contained`）後に再利用される super-res バックエンドを、OCR と同じ「panic したインスタンスは使わない」方針へ揃え、バッチ後続ファイルの失敗モードを防御する
- 正常系のモデルロード回数・推論結果・出力 PDF バイト・エラー文言は完全に不変（測定方法: 既存 `make ci` 全件パスと、モックによるロード回数カウントおよび出力バイト比較）

## 優先度
- 順位: 9 / 15（ラウンド台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)）
- RICE スコア: **4.0**（Reach=4 / Impact=3 / Confidence=1.0 / Effort=3.0 SP）
- 依存関係: [PBI 15](2026-12-31-15-refactor-output-finalize-shared.md)（`src/main.rs` を共有するため先行必須。バッチ B4）

## 背景（現状と非対称）

### 現状コード
- `src/clean/super_res.rs:191` の `static CACHED_BACKEND: Mutex<Option<(PathBuf, Arc<DocRestorationBackend>)>>` に対し、`src/clean/super_res.rs:193-208` の `resolve_cached_backend_in_ctx` は同一モデルディレクトリのキーが一致すれば常に同じ `Arc<DocRestorationBackend>` を返し続ける。panic 時にキャッシュを破棄する経路はない。
- `src/clean/super_res.rs:211-217` の `resolve_cached_backend` は `SuperResStoreContext` を既定（ダウンロード許可）で構築し、キャッシュヒット時はロードせず `Arc::clone` するだけ。
- `src/main.rs:262-271` でバッチ開始前に一度だけ `resolve_super_res_reporting_downloads`（`src/main.rs:232-237`）→ `resolve_cached_backend` を呼び、`Arc<DocRestorationBackend>` を `super_res_ref: Option<&dyn SuperResBackend>` として `run_single` / `run_batch` へ渡す。`:737-797` の `run_batch` はこの参照を全ファイルで共有し、`:641-663` の `run_batch_files` が各ファイルの処理を `with_panic_contained`（`:328-333`、`catch_panic`）で包む。panic 後に `&dyn SuperResBackend` が指す `Arc` はそのまま残り、次ファイルも同じインスタンスが使われる。
- 実際の推論呼び出しは `src/clean/enhance/apply.rs:277-281`（直列・並列ページ処理から `apply_super_res_to_page` を経由、`:1012-1023` で `upscale_2x_rgb_owned`）にあり、panic は `doc-restoration` の `Restorer` / tract プラン実行の内部から `RebuildingOcrBackend` 相当の防御なしに `with_panic_contained` まで unwind する。
- GUI バッチ `gui/src-tauri/src/batch.rs:713-717` はファイルごとに `resolve_cached_backend` を呼ぶが、プロセスキャッシュが同じ `Arc` を返すため、GUI でも panic 後の次ファイルが同じインスタンスを再利用する。`gui/src-tauri/src/preview.rs:269` と `src/speculative.rs:753`（`resolve_local_cached_backend`）、`src/clean/enhance/mod.rs:334`（`resolve_cached_backend`）も同じキャッシュを共有する。

### OCR との非対称
- OCR は `src/main.rs:49-182` の `RebuildingOcrBackend` が `catch_unwind` で 3 メソッド（`with_backend` `:104-112`、`recognize_images` `:145-155`、`recognize_page_stream` `:169-180`）を包み、panic 時に `self.backend = None` でインスタンスを破棄し、次回利用時にローカルモデルから再構築する（モデルは直前に使用済みのためダウンロードなし）。単体テストは `src/main.rs:1320-1405` 付近の `rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one` 等。説明コメントは `:35-48` と `:747-753`。
- super-res には同等の破棄・再構築機構がなく、`CACHED_BACKEND` の `Arc` を返し続ける。これが本 PBI で解消する非対称。

## BDD受け入れシナリオ

```gherkin
Scenario: 包含 panic 後に super-res キャッシュが無効化され、次回呼び出しで再構築される
  Given super-res バックエンドがプロセスキャッシュにロード済みである
  And モック推論が最初のファイルで panic する
  When 包含 panic 境界を通してそのファイルを処理する
  Then panic は従来どおり包含され、そのファイルのエラーとして報告される
  And プロセスキャッシュは空になっている
  And 次のファイルの最初の super-res 呼び出しはローカルモデルファイルからバックエンドを再構築し、ダウンロードを行わない
  And 再構築後のファイルは正常に分割・出力される

Scenario: 正常系ではモデルロード回数と出力が変わらない
  Given super-res バックエンドがプロセスキャッシュにロード済みである
  When 複数ファイルを途中で panic させずにバッチ処理する
  Then `DocRestorationBackend::load_from_dir` の呼び出しは初回の 1 回だけである
  And 各ファイルの出力 PDF バイトとレポートは変更前と完全に一致する
```

## 受け入れ基準
- [x] `src/clean/super_res.rs` にプロセスキャッシュを空にする関数（例: `pub fn invalidate_cached_backend()`）を追加し、`CACHED_BACKEND` の `Mutex` を poison しても lock 解除できる既存の `unwrap_or_else(|e| e.into_inner())` 方針を維持して `None` に戻す
- [x] `SuperResBackend` を実装する panic 捕捉ラッパ（例: `RebuildingSuperResBackend` / またはキャッシュ解決側のラッパ）を追加し、`upscale_2x_rgb` と `upscale_2x_rgb_owned` の両呼び出しを `catch_unwind`（`AssertUnwindSafe`）で包み、panic 時に `invalidate_cached_backend()` を呼んで `resume_unwind(payload)` する
- [x] panic 後の次回解決（`resolve_cached_backend` / `resolve_local_cached_backend`）はローカルモデルファイルのみから `DocRestorationBackend::load_from_dir` を再実行し、ダウンロードを発生させない（`allow_download = false` 相当のローカル再読込経路または既存モデルのキャッシュ済みディレクトリ利用で保証し、失敗時は通常の `SuperResModel` エラーとして返す）
- [x] 正常系では `CACHED_BACKEND` のヒット経路・`DocRestorationBackend` のロード回数・推論結果・出力 PDF バイト・エラー文言・JSON 契約を変更しない
- [x] CLI バッチ（`src/main.rs` の `run_batch`）と GUI バッチ（`gui/src-tauri/src/batch.rs`）のどちらでも、panic を包含したファイルの後に再構築済みバックエンドが使われる配線になっている（共通のラッパ/キャッシュ無効化経由。GUI 側の大規模改修は不要）
- [x] `src/main.rs` 変更時は PBI 15 の確定後の構造に沿って最小差分で行い、`cargo clippy --all-targets -- -D warnings` を含む `RUSTC_WRAPPER="" make ci` が全緑
- [x] panic するモックバックエンドで「panic 後にキャッシュが空になり、次回再構築が走る」ことと「正常系のロード回数が 1 回のまま」を検証する単体テストが追加され、負の証明（キャッシュ無効化を外すと失敗する）を確認する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI E2E と GUI バックエンドテストを変更なしで全緑にする（`RUSTC_WRAPPER="" make ci`）。出力 PDF/レポートのバイト・文言差分が出ないことを確認する
- 必要に応じて `--super-res` を使う既存結合テストがモック注入可能なら、panic 後も次ファイルが成功する経路を結合レベルで確認する（実モデル不要な範囲で）

### 統合テスト
- キャッシュを共有する `resolve_cached_backend` / `resolve_local_cached_backend` / `speculative` 経路で、`invalidate_cached_backend` 後にローカル再読込が走り、外部ネットワークアクセスなしで成功することを確認する
- テスト間の並行実行でプロセスグローバルな `CACHED_BACKEND` が干渉しないよう、ロックまたはテスト専用の直列化・`#[serial]` 等の既存慣例に従う

### 単体テスト
- panic するモック `SuperResBackend` で: 1 回目呼び出しが panic し、`catch_unwind` で捕捉後にキャッシュが空になること、2 回目呼び出しで再構築（再ロード）が 1 回走ることを検証する（`RebuildingOcrBackend` の `rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one` と対称なテスト）
- 正常系で複数回呼んでもロード回数が 1 回のままであることを検証する
- `upscale_2x_rgb` と `upscale_2x_rgb_owned` の両メソッド経由で panic 時の無効化が働くことを検証する（owned 経路の取りこぼし防止）

## 実装アプローチ
- **Outside-In**: 先に panic 時再構築・正常系ロード不変の失敗テストを追加（Red）→ 最小実装で Green → リファクタ
- **縦スライス順**:
  1. ベースライン確認（`RUSTC_WRAPPER="" make ci`、PBI 15 のマージ後状態で）
  2. `super_res.rs` にキャッシュ無効化 API と panic 捕捉ラッパ（`upscale_2x_rgb` / `upscale_2x_rgb_owned` の両方）＋単体テストを追加
  3. panic 後の再解決がローカル再読込（DL なし）になるよう `resolve_cached_backend` 側の再構築経路を整え、テストで検証
  4. CLI バッチ（`src/main.rs`）と必要なら GUI バッチ（`gui/src-tauri/src/batch.rs`）の配線を共有ラッパ経由に揃える（PBI 15 の差分と競合しない最小変更）
  5. `RUSTC_WRAPPER="" make ci` で全件確認、負の証明を記録
- 既存の `RebuildingOcrBackend`（PBI 14 で core 化済みの場合はその共有ライフサイクル実装）と設計思想を揃え、重複が大きければ汎用化可能だが、公開 trait 変更や大規模共通化は本 PBI の範囲外（台帳の「`SuperResBackend` の owner メソッド一本化」は別判断）

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: [PBI 15](2026-12-31-15-refactor-output-finalize-shared.md)（`src/main.rs` 共有）。PBI 14 の OCR ライフサイクル core 化が先行済みなら、そのパターン（生成・再利用・panic 時再構築）を参照して整合させる
- **ローカル再読込・ダウンロードなし**: panic 時点でモデルは直前に使用済みでローカルに存在する。再構築はローカルファイルのみから行い、ネットワーク I/O を発生させない（`SuperResStoreContext.allow_download = false` 相当の経路、または既存の `resolve_local_cached_backend` と同等の解決）。ローカルモデルが消えている等で再構築に失敗した場合は、通常の `PdfukeiError::SuperResModel` として次のファイル処理でエラーを返す
- **出力不変**: 正常系の出力 PDF バイト・レポート・JSON キー順・エラー文言・ログ文言を変更しない。panic 後も `resume_unwind` で従来の包含境界（`with_panic_contained`）へ同じ payload を伝えるため、そのファイルのエラー表示は不変
- **スレッド安全・並列**: `SuperResBackend` は `Send + Sync`。Layer 2 はページ並列（`src/clean/enhance/apply.rs:347` 付近）で同一バックエンドを共有し得る。`CACHED_BACKEND` は `Mutex` で保護済みだが、並列ワーカーからの panic はワーカー側の捕捉境界を経由するため、無効化がどのスレッドから呼ばれても安全に `None` 化できること、他スレッドが取得済みの `Arc` を参照中でもデータ競合しないこと（`Arc` の所有権で安全）を確認する
- `CACHED_BACKEND` はプロセスグローバルなので、テストでは状態のリセットと並列実行干渉に注意する。テスト用の生成回数カウンタ注入や `#[cfg(test)]` フックは本番挙動を変えない形にする
- 既存の `ON HOLD` PBI や無関係ファイル（`graphify-out/` 等）には触らない

## 実装者向け注記

### 現状コードの確認（起票時 2026-12-31）
実行した確認:
```bash
sed -n '185,260p' src/clean/super_res.rs
sed -n '45,182p' src/main.rs
sed -n '225,300p' src/main.rs
sed -n '735,800p' src/main.rs
sed -n '1010,1045p' src/clean/enhance/apply.rs
sed -n '705,755p' gui/src-tauri/src/batch.rs
```
確認結果:
- `src/clean/super_res.rs:191` に `CACHED_BACKEND`、`:193-208` に `resolve_cached_backend_in_ctx`、`:211-217` に `resolve_cached_backend`、`:220-226` に `resolve_local_cached_backend`（`allow_download = false`）、`:229-232` に `is_local_super_res_backend_available`
- `src/main.rs:262-277` でバッチ前に super-res を 1 回解決し、`:737-797` の `run_batch` が全ファイルへ同じ参照を渡す。包含 panic 境界は `:328-333` の `with_panic_contained` と `:641-663` の `run_batch_files`
- `src/main.rs:49-182` に `RebuildingOcrBackend`（`with_backend` `:104-112` 等）とテスト `:1320-1405` 付近
- `src/clean/enhance/apply.rs:277-281` で `ctx.super_res_backend` から `apply_super_res_to_page`（`:1012-1050`）を呼び、`:1024` で `upscale_2x_rgb_owned` を実行
- `gui/src-tauri/src/batch.rs:713-717` はファイルごとに `resolve_cached_backend` を呼ぶが、プロセスキャッシュの `Arc` を再利用する。`gui/src-tauri/src/preview.rs:269`、`src/clean/enhance/mod.rs:334`、`src/speculative.rs:753` も同じキャッシュを利用

### 実装手順
1. PBI 15 マージ後の `src/main.rs` を確認し、`RUSTC_WRAPPER="" make ci` でベースライン確認
2. `invalidate_cached_backend()` と panic 捕捉ラッパを `src/clean/super_res.rs` に追加（`upscale_2x_rgb` / `upscale_2x_rgb_owned` 双方を捕捉）
3. panic 後の再構築がローカル再読込（DL なし）になるよう `resolve_cached_backend_in_ctx` 以降の再解決経路を調整（`resolve_cached_backend` がキャッシュミス時にローカル解決を試みる等、設計は PBI 内で一本化）
4. `src/main.rs` のバッチ解決・受け渡しをラッパ経由に変更（最小差分）。GUI バッチは `resolve_cached_backend` が無効化を検知して再構築するなら追加変更不要か確認
5. 単体テスト追加（panic 後の無効化・次回再構築、正常系ロード回数 1 回、両メソッド経由）
6. `RUSTC_WRAPPER="" make ci` 全件実行。負の証明として無効化処理を一時的に外し、新テストが失敗することを確認して元に戻す

### 落とし穴
- `catch_unwind` は `&dyn SuperResBackend` の呼び出しを包む必要がある。ラッパ側で `AssertUnwindSafe` を使い、panic を握りつぶさず `resume_unwind` して既存の `with_panic_contained` のエラー文言・挙動を維持する
- `upscale_2x_rgb_owned` はデフォルト実装で `upscale_2x_rgb` に委譲するが、`DocRestorationBackend` は両方オーバーライドしている。ラッパが片方だけ捕捉すると本番経路（owned）で無効化が漏れる
- キャッシュのキーは canonicalize 済みパス。無効化後の再構築で同じキー・同じローカルファイルから `DocRestorationBackend::load_from_dir` を呼ぶ。`resolve_super_res_model_dir_with_progress` がダウンロードを試みないよう、ローカル再読込用のコンテキスト（`allow_download = false`）を使う
- テストはプロセスグローバルな `CACHED_BACKEND` を共有するため、既存 `super_res.rs` のテストや他クレートのテストと並列実行で干渉しないようロック/直列化する。テスト終了時にキャッシュ状態を復元する
- `src/main.rs` は PBI 14・15 と共有しており、PBI 15 の finalize 変更と行番号がずれる可能性があるため、起票時の行番号を鵜呑みにせずシンボル名で追う
- 並列ページワーカー（`apply.rs:347` 付近）では panic がワーカースレッドから捕捉境界へ伝播する経路がある。panic 時のキャッシュ無効化がワーカー側でも呼ばれるか、ラッパ配置場所を確認する

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑（必要に応じ `make e2e-app` も確認）
- [x] 負の証明（キャッシュ無効化を外すと panic 後再構築テストが失敗する）を確認した
- [ ] コードレビュー完了
- [x] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する
