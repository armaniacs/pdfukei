# PBI: OCR EngineDescriptor に背景用 factory と variant-aware ready を追加する

優先度: 実行順6 / RICE 5.0（Reach 5 × Impact 2 × Conf 1.0 / Effort 2）
依存: なし
種別: refactor
状態: READY

## ユーザーストーリー

OCR エンジンを追加・保守する開発者として、エンジン固有の「バックグラウンド用ローカル構築」と「指定 variant のローカル準備判定」を `EngineDescriptor` に登録する形にしたい。なぜなら現在は `src/ocr/engine.rs:122-131` の `build_local_speculative_backend` が `orono_tiny::ENGINE_ID` 特例分岐で `Background` プロファイルのバックエンドを組み立てており、新エンジンを追加時にこの中央分岐を直さないと投機実行のスロットルが黙って適用されないから。また `is_locally_ready` が解決済み variant を受け取れず、`src/ocr/engines/pp_ocrv6.rs:27-37` が `options.model` と既定値をもう一度解釈しており、エンジン追加・variant 変更時の知識が複数箇所に散らばっているから。

## ビジネス価値

- OCR エンジン追加時の変更点が `EngineDescriptor` リテラル 1 箇所に閉じ、フィールド追加漏れはコンパイルエラー（E0063）で強制される。中央の ID 分岐を忘れて背景スロットルが効かない状態を型で防ぐ。
- variant 解決が `resolve_engine` の 1 経路に集約され、準備判定とバックエンド構築で variant 解釈がずれる余地をなくす。
- 既存 2 エンジン（orono-tiny / pp-ocrv6）の通常実行・投機実行の挙動、出力、エラー文言は完全に不変。

## 背景（確認済み事実）

- `src/ocr/engine.rs:30-40` の `EngineDescriptor` は `id` / `variants` / `default_variant` / `build` / `build_local` / `is_locally_ready: fn(&OcrOptions) -> bool` を持つ。背景実行用の factory フィールドを持たない。
- `src/ocr/engine.rs:122-131` の `build_local_speculative_backend` は `resolve_engine` 後、`if desc.id == super::engines::orono_tiny::ENGINE_ID` で `orono_tiny::build_speculative_local_backend(options)` を呼び、それ以外は `(desc.build_local)(options, variant, None)` を呼ぶ ID 特例分岐になっている。
- `src/ocr/engines/orono_tiny.rs:26-33` の `DESCRIPTOR` は `build_local` に `build_backend_local`（`Foreground` 相当の `OronoBackend::from_dir`）を登録し、`Background` プロファイルを使う `build_speculative_local_backend`（`src/ocr/engines/orono_tiny.rs:121-130`）は `DESCRIPTOR` から参照されていない。`OcrExecutionProfile::Background` の調整値は `compute_orono_tuning`（`src/ocr/engines/orono_tiny.rs:88-119`）と単体テスト（`:441-475`）で固定済み。
- `src/ocr/engines/pp_ocrv6.rs:18-25` の `DESCRIPTOR`、`:27-37` の `is_locally_ready` は `options.model.as_deref().unwrap_or(DESCRIPTOR.default_variant)` を再解決して `OcrModelVariant` へパースしており、`resolve_engine`（`src/ocr/engine.rs:51-79`）の結果を利用していない。
- `src/speculative.rs:714-724` の `ocr_model_ready_locally` は `resolve_engine` の `_variant` を捨てて `(desc.is_locally_ready)(options)` を呼ぶ。`:776-778` で `ocr_model_ready_locally` の後に `build_local_speculative_backend(ocr_opts)` を呼ぶ。
- テスト用 `DUMMY` は `src/ocr/engine.rs:209-216`。関数ポインタ型のため `const` 初期化でクロージャは使えず、通常の `fn` を登録している。
- 既存の互換呼び出し元: `src/speculative.rs:777`、`src/speculative.rs:965-1004` の単体テスト、`gui/src-tauri/src/tests.rs:2793`。

## BDD受け入れシナリオ

```gherkin
Scenario: 背景用 factory が登録された descriptor を通じて投機実行バックエンドが構築される
  Given 背景用 factory と通常ローカル factory が別々に記録されるテスト用 dummy エンジンが registry に注入されている
  When  build_local_backend と build_local_speculative_backend を同じ options で呼ぶ
  Then  build_local_backend は build_local 側の factory を 1 回呼び
  And   build_local_speculative_backend は背景用 factory 側を 1 回呼び、中央のエンジン ID 分岐には依存しない

Scenario: 準備判定が解決済み variant を受け取る
  Given pp-ocrv6 の model を small に指定した options がある
  When  ocr_model_ready_locally または descriptor の準備判定を呼ぶ
  Then  判定関数へ resolve_engine が解決した "small" variant が渡され、options.model や既定値を再解釈しない

Scenario: orono-tiny の投機実行は Background プロファイルを維持する
  Given orono-tiny のモデルがローカルに存在する
  When  build_local_speculative_backend で orono-tiny を構築する
  Then  OronoBackend は OcrExecutionProfile::Background の調整値（page_concurrency 1・detector_threads 上限 2）で構成される

Scenario: 未知エンジン・サポート外 variant の挙動が変わらない
  Given 未知の engine id またはサポート外 model を持つ options がある
  When  build_local_speculative_backend と ocr_model_ready_locally を呼ぶ
  Then  既存と同じ UnknownOcrEngine / UnsupportedOcrModel エラー（準備判定は false）になり panic しない
```

## 受け入れ基準

- [ ] `EngineDescriptor` に背景実行用 factory フィールド（例: `build_local_speculative: BackendFactory`）を追加し、`orono_tiny::DESCRIPTOR` には `Background` プロファイルで構築する関数、`pp_ocrv6::DESCRIPTOR` には `build_local` と同等の関数、`test_support::DUMMY` にはテスト用関数を登録する
- [ ] `is_locally_ready` の契約を解決済み variant を受け取る形（例: `fn(&OcrOptions, &str) -> bool`）に変更し、`pp_ocrv6.rs` は `options.model` / 既定値の再解釈をやめて渡された variant を使い、`orono_tiny.rs` は variant 未使用を明示する
- [ ] `src/ocr/engine.rs:122-131` の `build_local_speculative_backend` から `orono_tiny::ENGINE_ID` 特例分岐を削除し、`resolve_engine` の結果と `desc.build_local_speculative` を呼ぶだけにする
- [ ] `src/speculative.rs:714-724` の `ocr_model_ready_locally` は `resolve_engine` の variant を descriptor の準備判定へ渡す（未知エンジン・サポート外 variant は従来どおり false）
- [ ] 既存 2 エンジンの挙動・エラー文言・既存テストフィクスチャは不変（orono-tiny の投機実行は `Background` プロファイル、pp-ocrv6 の背景実行はローカル factory と同一挙動）
- [ ] factory dispatch と variant 受け渡し、背景プロファイル維持、未知エンジン/variant の単体テストを追加し、既存の `speculative.rs` / `engine.rs` / エンジン単体テストがすべて通る
- [ ] 第三エンジン追加時に新フィールド未設定で E0063 になることを確認する（コード上の構造で保証し、テストまたは注記で示す）
- [ ] `RUSTC_WRAPPER="" make ci` が全緑、必要なら `CHANGELOG.md` に内部改善を追記する

## テスト戦略

### E2Eテスト

- 既存の投機実行ステージテスト（`src/speculative.rs` の `ocr_model_ready_locally` 周辺テスト群と `tests/` の speculative 経路）をそのまま通す。外部挙動・出力・スキップ条件が不変であることを確認する。

### 統合テスト

- `build_local_speculative_backend` が dummy descriptor の背景用 factory を選び、`build_local_backend` が `build_local` を選ぶことを記録用カウンタで確認する（ID 文字列に依存しない dispatch の証明）。
- 未知エンジン・サポート外 variant で `build_local_speculative_backend` が従来エラーを返し、`ocr_model_ready_locally` が false を返すことを確認する。

### 単体テスト

- `pp_ocrv6` の `is_locally_ready` に variant を直接渡したとき、`options.model` が未設定/別値でも渡された variant で判定されることを確認する（variant-aware 化の証明）。
- `orono_tiny` の背景用 factory が `Background` プロファイルの調整値（`page_concurrency: 1`・`detector_threads: Some(avail.min(2))`・`page_memory_budget_bytes: None`）を維持する既存テストを緑のまま保つ。
- `test_support::DUMMY` に新フィールドを設定し、エンジン registry の全 descriptor がコンパイルできることを確認する。

## 実装アプローチ

- **pin 先行**: 既存の `ocr_model_ready_locally` と `build_local_speculative_backend` の挙動（orono-tiny の背景プロファイル、pp-ocrv6 の variant 別判定、未知エンジン/variant）をテストで固定し、リファクタ前の Green を確認する。
- **型で強制する Red-Green-Refactor**:
  1. `EngineDescriptor` に `build_local_speculative: BackendFactory` を追加し、`DESCRIPTOR` 2 件と `DUMMY` を更新する（未更新箇所は E0063 で検出される）。
  2. `is_locally_ready` を `fn(&OcrOptions, &str) -> bool` に変更し、`orono_tiny.rs` / `pp_ocrv6.rs` / `DUMMY` の実装を更新する。`pp_ocrv6.rs` は variant 文字列を `OcrModelVariant` へパースしてローカル可用性を判定し、`options.model` へのフォールバックを削除する。
  3. `build_local_speculative_backend` の ID 分岐を削除し `(desc.build_local_speculative)(options, variant, None)` へ置換する。`orono_tiny.rs` の `build_speculative_local_backend` は背景用 factory として `DESCRIPTOR` から参照する（シグネチャを `BackendFactory` に合わせる）。
  4. `speculative.rs` の `ocr_model_ready_locally` で `_variant` を `variant` に変えて渡す。
- **互換維持**: `build_local_backend` / `build_local_speculative_backend` / `ocr_model_ready_locally` の公開シグネチャと挙動は変えない。`orono_tiny::build_speculative_local_backend` の公開範囲は必要に応じて `pub(crate)` のままか関数ポインタ登録に合わせて調整する。

## 見積もり

2 SP

## 技術的考慮事項

- **第三エンジン追加時の E0063 強制**: `EngineDescriptor` は全フィールドを構造体リテラルで初期化する `const DESCRIPTOR` 群で構成されるため、`build_local_speculative` / 変更後の `is_locally_ready` を追加すると、新エンジンの descriptor で未設定フィールドが E0063 としてコンパイルエラーになる。テストや実行時警告に頼らず追加漏れを型で防ぐ。
- **speculative の Background プロファイル維持**: orono-tiny の背景用 factory は必ず `OcrExecutionProfile::Background` で `OronoBackend::from_dir_with_profile` を呼び、`page_concurrency = 1` / `detector_threads = Some(avail.min(2))` / `page_memory_budget_bytes = None` を維持する。通常の `build_local` は `Foreground` のまま。`build_local_speculative_backend` を `build_local` に委譲してしまうとスロットルが黙って消えるため、テストで両 factory の分離を固定する。
- **関数ポインタと const 初期化**: `EngineDescriptor` は `const` 初期化のためクロージャは使えない。通常の `fn` を定義して登録する。`is_locally_ready` の variant 引数は `resolve_engine` が検証済みの `&'static str` だが、`pp_ocrv6` 側の `OcrModelVariant` パースは失敗時 false を返す既存の防御を残す。
- **variant の一元解決**: `resolve_engine` の `Some(m)` 検証（`UnsupportedOcrModel`）と `None -> default_variant` 解決を唯一の経路とし、判定関数・factory は渡された variant を再解釈しない。これにより `options.model` が `None` のときの既定 variant 解決も `resolve_engine` に一本化される。
- **エラー文言不変**: `UnknownOcrEngine` / `UnsupportedOcrModel` / `validate_bounds` の順序・文言は変更しない。`ocr_model_ready_locally` は解決失敗時に従来どおり false を返す。
- **ネットワーク禁止**: 背景用 factory はローカル限定（ダウンロードなし）を維持する。`orono_tiny` の `context_with_download_policy(options, false)`、`pp_ocrv6` の `build_backend_local` の `allow_download = false` を変えない。
- **影響範囲**: `src/ocr/engine.rs`、`src/ocr/engines/orono_tiny.rs`、`src/ocr/engines/pp_ocrv6.rs`、`src/speculative.rs` の 4 ファイル（＋テスト）。台帳の B1 バッチで他 PBI とファイル排他（13: ocr engine/engines/speculative）。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
rg -n "EngineDescriptor|is_locally_ready|build_local_speculative_backend|build_speculative_local_backend" src gui tests
sed -n '1,140p' src/ocr/engine.rs
sed -n '1,140p' src/ocr/engines/orono_tiny.rs
sed -n '1,80p' src/ocr/engines/pp_ocrv6.rs
sed -n '700,800p' src/speculative.rs
cargo test ocr::engine
cargo test ocr::engines
cargo test speculative
```

### 確認済み事実

- `EngineDescriptor` は `src/ocr/engine.rs:30-40`、`registry()` は `:43-49`、`resolve_engine` は `:51-79`、`build_local_speculative_backend` は `:122-131`、`test_support::DUMMY` は `:209-216`。
- `orono_tiny::DESCRIPTOR` は `src/ocr/engines/orono_tiny.rs:26-33`、`build_speculative_local_backend` は `:121-130`、`compute_orono_tuning` は `:88-119`、テストは `:441-475`。
- `pp_ocrv6::DESCRIPTOR` は `src/ocr/engines/pp_ocrv6.rs:18-25`、`is_locally_ready` の variant 再解釈は `:27-37`。
- `ocr_model_ready_locally` は `src/speculative.rs:714-724`、投機ステージからの呼び出しは `:776-778`。
- 既存テスト参照: `src/speculative.rs:965-1004`、`gui/src-tauri/src/tests.rs:2793`。

### 実装手順

1. 既存挙動の pin テストを追加し Green を確認する（dummy で factory dispatch、pp-ocrv6 の variant 判定、orono の背景プロファイル）。
2. `EngineDescriptor` に `build_local_speculative: BackendFactory` と variant を受ける `is_locally_ready` を追加し、`orono_tiny.rs` / `pp_ocrv6.rs` / `DUMMY` を更新する。`orono_tiny.rs` の背景用 factory を `DESCRIPTOR` に登録する。
3. `build_local_speculative_backend` の ID 分岐を削除して `desc.build_local_speculative` 呼び出しに置換し、`speculative.rs` の準備判定へ解決済み variant を渡す。
4. 単体・統合テストを追加し、`RUSTC_WRAPPER="" make ci` を通す。第三エンジン追加時に E0063 になることを、一時的な descriptor 追加または型検査の注記で確認する（確認用の一時変更はコミットしない）。
5. 必要なら `CHANGELOG.md` `[Unreleased]` に内部改善（OCR エンジン背景 factory と variant-aware ready 判定の集約）を追記する。

### 落とし穴

- `build_local_speculative_backend` を単に `build_local` 呼び出しへ寄せると orono-tiny の `Background` プロファイルが失われる。必ず背景用 factory を別フィールドとして登録し、`Foreground` と分離したままにする。
- `pp_ocrv6::is_locally_ready` から `options.model` フォールバックを消す際、`OcrOptions` の `model` が `None` の場合に既定 variant（`medium`）が渡るのは `resolve_engine` 経由のみ。直接関数を呼ぶテストでは variant 引数を明示する。
- `DUMMY` を更新し忘れると E0063 で落ちるが、`#[cfg(test)]` 側なので `cargo check` だけでは検出されない場合がある。`cargo test --no-run` または `make ci` で確認する。
- 環境変数（`from_process_env`）を読むテストは `model_dir` 明示またはロックで干渉を避ける。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後、中央 ID 分岐が削除されている）
- [ ] ドキュメント更新済み（必要なら `CHANGELOG.md`）
