# PBI: OCR のローカル準備判定を EngineDescriptor へ移し speculative のエンジンID分岐を解消する

優先度: 実行順位5 / RICE 7.20（Reach 4 × Impact 2 × Conf 0.9 / Effort 1）
依存: なし（並列可）

## ユーザーストーリー

OCR エンジン追加・モデルレイアウト変更を行う開発者として、エンジン固有知識を1か所（エンジン登録）に閉じ込め、投機実行側が自動的に同じローカル準備判定を使うようにしてほしい。なぜなら現在の投機実行は `speculative.rs` 内でエンジンIDごとにモデルファイル名と探索順を再実装しており、新エンジン追加時やレイアウト変更時に通常実行と投機実行の解決結果がずれ得るから。

## ビジネス価値

- OCR エンジン追加・モデルレイアウト変更時の変更波及を削減する（エンジン登録に判定を追加するだけで投機実行が追従する）。
- 投機実行と通常実行でモデル解決規則が一致し、「通常実行では見つかるのに投機実行だけ OCR をスキップする」不整合を防ぐ。
- 投機実行のローカル準備判定がネットワーク/download を一切使わない契約を型・テストで明確化する。

## 背景（確認済み事実）

- `src/ocr/engine.rs:21-37` の `EngineDescriptor` は `id` / `variants` / `default_variant` / `build` / `build_local` を持つが、ローカル準備判定を持たない。
- `src/speculative.rs:863-956` の `ocr_model_ready_locally` が `match options.engine.as_str()` で `"orono-tiny"`（`src/speculative.rs:871`）と `"pp-ocrv6"`（`src/speculative.rs:902`）をハードコード分岐し、必須ファイル名や探索順（explicit → env → bundled → cache、サブディレクトリ名、SHA マニフェスト確認の有無）を再実装している。
- 実際のモデル側知識は `src/ocr/orono_model_store.rs:106-130`（`has_all_assets` / `find_layout` / `validate_files`）、`src/ocr/orono_model_store.rs:166-190`（`resolve_orono_model_dir_with_progress` / tiered 解決）、`src/ocr/model_store.rs:556-580`（`resolve_model_paths_with_progress`）、`src/ocr/model_store.rs:666-678`（`assets_present_in_dir` / `validate_stage_files` 相当）にある。
- 新エンジン追加時に `speculative.rs` も編集しないと投機実行だけモデルを見つけられない。また投機実行側判定はネットワーク/download なしでローカル FS のみを見る契約が必要。
- 既存呼び出し箇所: `src/speculative.rs:978`（`run_local_speculative_stage` 内）、`tests/speculative.rs:672,678`、`gui/src-tauri/src/main.rs:3425`。

## BDD受け入れシナリオ

```gherkin
Scenario: orono-tiny のローカルモデル有無で正しく判定する
  Given 一時ディレクトリに orono-tiny の必須4ファイル（koume_int8_light.onnx / kibinago_v_int8.onnx / kibinago_h_int8.onnx / vocab.json）が非空ファイルとして存在する
  When  ocr_model_ready_locally を model_dir もしくは環境変数経由でそのディレクトリを指して呼ぶ
  Then  ローカル準備済みとして true を返す
  And   いずれか1ファイルを欠落・空にしたディレクトリでは false を返す

Scenario: pp-ocrv6 のローカルモデル有無をバリアント別レイアウトで正しく判定する
  Given 一時ディレクトリに pp-ocrv6 の medium（または small）向け det/rec の inference.onnx と inference.yml が公式レイアウトで存在する
  When  ocr_model_ready_locally を該当 engine・variant・model_dir で呼ぶ
  Then  ローカル準備済みとして true を返す
  And   別バリアント（例: small 指定で medium のみ配置）や別レイアウトで必須ファイルが欠落している場合は false を返す

Scenario: 未知エンジンや存在しないディレクトリで panic せず false を返す
  Given 未知の engine id、サポート外 variant、存在しない model_dir、空ディレクトリのいずれかがある
  When  ocr_model_ready_locally を呼ぶ
  Then  panic せず false を返す

Scenario: ローカル準備判定はネットワークへ一切アクセスしない
  Given モデルファイルを欠いた一時ディレクトリを model_dir に指定する（または cache ディレクトリに未取得の状態）
  When  ocr_model_ready_locally および run_local_speculative_stage を実行する
  Then  ダウンロード・HTTP 通信を発生させずに false / OCR スキップとなり、ファイルを作成しない
```

## 受け入れ基準

- [x] `EngineDescriptor` にローカル準備判定の関数（例: `is_locally_ready: fn(&OcrOptions) -> bool` または variant を渡す契約）を追加し、各エンジンのモジュール（`orono_tiny.rs` / `pp_ocrv6.rs`）が自エンジンの判定を実装する
- [x] `src/speculative.rs:863-956` のエンジン ID `match` とレイアウト・必須ファイル名の再実装を削除し、registry の descriptor 経由で判定する
- [x] 既存 `ocr_model_ready_locally` の public API は互換ラッパーとして維持する（または利用箇所を更新し、既存の呼び出し元テストが通る）
- [x] 既存のモデルストア探索規則・`SHA256SUMS` 検証・明示ディレクトリ優先順位を変えない（parity テストで固定）
- [x] 両エンジンのローカル準備済み/未準備、未知エンジン、空/存在しないディレクトリのテストを追加する
- [x] 既存の `tests/speculative.rs` / OCR テスト / `make ci` がパスする
- [x] `CHANGELOG.md` を更新する（ユーザー向け挙動変更がなければリファクタリング/内部改善の記載）

## テスト戦略（t_wadaスタイル）

### E2Eテスト

- `run_local_speculative_stage` でモデル未取得ディレクトリを指定して OCR がスキップされ、出力先・キャッシュにファイルが作られないこと（既存テストの延長）。
- 必要なら GUI / CLI 経由で投機ステージの結果がローカルモデル有無で変わらないことを確認する。

### 統合テスト

- `tests/speculative.rs` に両エンジンのローカルモデル配置（orono-tiny のフラット配置/ `orono-tiny/` サブ配置、pp-ocrv6 の公式レイアウト/ variant サブ配置/ 直接 det+rec、env 経由・explicit `model_dir` 優先順位）を捏造 FS で用意し、`ocr_model_ready_locally` と `build_local_backend` の成功可否が一致することを確認する。
- 未知エンジン・未知 variant・存在しないディレクトリ・空ファイルで `false` かつ panic しないこと。

### 単体テスト

- 各エンジンモジュールの `is_locally_ready` 関数単体テストと、`engine.rs` の registry が全 descriptor に判定関数を登録していること（ダミーエンジンでの dispatch 確認）を検証する。
- 共有のファイル存在判定ヘルパー（非空 regular file 判定、ステージ検証）の境界ケース（空ファイル・ディレクトリ・シンボリックリンク等）を単体テストする。

## 実装アプローチ

- **Outside-In / リファクタリング**: まず既存 `ocr_model_ready_locally` の挙動を parity テスト（両エンジンの配置パターン・未準備・未知エンジン・優先順位）で固定する（Green 確認）。
- **Red-Green-Refactor**: `EngineDescriptor` に `is_locally_ready` を追加し、`orono_tiny.rs` / `pp_ocrv6.rs` の各モジュールへ判定を移設する。`speculative.rs` は registry 解決＋descriptor 呼び出しの薄いラッパーに置き換える。
- 判定は `build_local_backend` と整合させるため、モデルストア側の「ローカル限定解決」とファイル検証ヘルパーを共有し、二重実装を解消する。ただし `build_local_backend` はバックエンド構築（モデルロード）まで行う責務、`is_locally_ready` は FS 上の準備有無だけを返す軽量判定とする責務分担を保つ。

## 見積もり

1 SP

## 技術的考慮事項

- **既存 API 互換**: `ocr_model_ready_locally(&OcrOptions) -> bool` は `tests/speculative.rs` と GUI (`gui/src-tauri/src/main.rs:3425`) から参照される。互換ラッパーとして残し、内部のみ descriptor 委譲にする。`EngineDescriptor` は `const` 初期化されるため、関数ポインタ型（`fn(&OcrOptions, &str) -> bool` など）を追加し、`test_support::DUMMY` と全 `DESCRIPTOR` の初期化を更新する。
- **`OcrOptions` 検証**: `validate_bounds` / `resolve_engine` の失敗は panic せず `false` にする。未知 variant・不正 engine は既存同様 false。
- **ネットワーク禁止**: 判定関数は `resolve_*_model_paths/with_progress` を download なしコンテキスト（`allow_download = false` 相当）または読み取り専用の FS 探索ヘルパーで行い、`ensure_cached` 等のダウンロード経路に入らない。`run_local_speculative_stage` は現状どおり `build_local_backend` を使う。
- **OS別パス**: `Path::join` / `PathBuf::is_file` / `metadata` を使い、Windows の区切り文字やケース差に依存しない。
- **`build_local_backend` との責務分担**: `is_locally_ready` はモデルファイルの存在・非空・配置確認のみ（高速・副作用なし）。実ロードや SHA 検証の重い処理は `build_local_backend` 側に残す。ただし既存の `validate_files` / `SHA256SUMS` 検証規則を判定に含めるかは parity テストで現行 `ocr_model_ready_locally` の挙動と一致させる（挙動変更を混ぜない）。
- **CLI/GUI ドキュメント**: 挙動変更なしなら README のオプション表変更は不要。`CHANGELOG.md` の Unreleased へ内部改善として追記する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
rg -n "ocr_model_ready_locally|EngineDescriptor|struct OcrOptions" src gui tests
sed -n '1,60p' src/ocr/engines/orono_tiny.rs
sed -n '1,60p' src/ocr/engines/pp_ocrv6.rs
sed -n '850,990p' src/speculative.rs
sed -n '1,200p' src/ocr/orono_model_store.rs
sed -n '540,700p' src/ocr/model_store.rs
cargo test --test speculative
```

### 確認済み事実

- `EngineDescriptor` の全フィールドは `src/ocr/engine.rs:21-37`、`DUMMY` は `src/ocr/engine.rs:181-187`、実エンジン descriptor は `src/ocr/engines/orono_tiny.rs:21-27` と `src/ocr/engines/pp_ocrv6.rs:18-24`。
- `src/speculative.rs:863-956` は engine 文字列で分岐し、`"orono-tiny"` 用に4ファイル名、`"pp-ocrv6"` 用に `inference.onnx` / `inference.yml` と3種レイアウトを再実装している。
- `src/ocr/orono_model_store.rs:106-130` に `has_all_assets` / `find_layout` / `validate_files`、`src/ocr/orono_model_store.rs:166-190` に tiered 解決がある。
- `src/ocr/model_store.rs:556-580` に `resolve_model_paths_with_progress`、`src/ocr/model_store.rs:666-678` に `assets_present_in_dir` / `validate_stage_files` がある。
- `tests/speculative.rs:649-707` が投機ステージの副作用なし・モデル未取得時 OCR スキップを検証している。

### 実装手順

1. 現行 `ocr_model_ready_locally` の挙動（orono-tiny の explicit/env/bundled/cache、pp-ocrv6 の variant 別レイアウト、未知エンジン）を parity テストとして追加し、現行実装で通ることを確認する。
2. `EngineDescriptor` にローカル準備判定関数を追加し、`orono_tiny.rs` / `pp_ocrv6.rs` に判定実装を移設する。共通のファイル検証ロジックはモデルストアのヘルパーへ寄せる。
3. `src/speculative.rs` の `match options.engine.as_str()` を削除し、`resolve_engine` で得た descriptor の判定関数を呼ぶ形へ置き換える。`ocr_model_ready_locally` は互換ラッパーとして維持する。
4. 単体・統合テスト（未知エンジン、空/存在しないディレクトリ、非空ファイル検証）を追加し、`make ci` を通す。
5. `CHANGELOG.md` の `[Unreleased]` に内部改善（エンジン固有のローカル準備判定を `EngineDescriptor` へ集約）を追記する。

### 落とし穴

- 判定関数を `EngineDescriptor` の関数ポインタにすると `const` 初期化のためクロージャは使えない。通常の `fn` を定義して登録する。
- 既存の `ocr_model_ready_locally` は `SHA256SUMS` 検証を行わずファイル存在・非空のみを見ている。移設時に検証を増やすと挙動変更になるため、parity を優先し、仕様変更は別 PBI とする。
- pp-ocrv6 は「variant 指定と実ファイル配置が一致するか」および「explicit/env は直接 `det`+`rec` を許可、bundled は不許可」という既存の探索差を落とさないこと。
- `build_local_backend` はモデルを実ロードするため、準備判定に使うと重くエラー文言も変わる。必ず軽量な FS 判定を分離する。
- 環境変数（`OronoStoreContext::from_process_env` / `ModelStoreContext::from_process_env`）を読むため、並列テストで環境変数を変更する場合はロックまたは `model_dir` 明示でテスト間干渉を避ける。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（`CHANGELOG.md`）
