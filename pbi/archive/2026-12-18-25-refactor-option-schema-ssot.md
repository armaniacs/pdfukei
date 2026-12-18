# PBI: オプションスキーマと投機用指紋を単一情報源化し、フィールド追加漏れをコンパイル時に防ぐ

優先度: 実行順位6 / RICE 4.27（Reach 8 × Impact 2 × Conf 0.8 / Effort 3）
依存: なし（並列可）

## ユーザーストーリー

保守担当者として、`CleanOptions` / `SplitOptions` にフィールドを追加したとき、投機キャッシュ指紋・GUI DTO・フロントエンド設定・CLI 引数変換の同期漏れを起こさずに済むようにしてほしい。なぜなら現在は同じオプション項目が Rust core・投機指紋・GUI DTO・JS 設定の各レイヤに手書きで列挙されており、1 箇所の更新漏れが黙った設定無視やキャッシュ衝突を生み得るから。

## ビジネス価値

- stale cache／設定不整合の防止: オプション追加時に投機キャッシュ指紋への反映漏れで異なる設定結果が同一キャッシュキーで再利用される事故を防ぐ。
- 変更波及の削減: 新オプション追加のたびに 4〜5 ファイルの手書き列挙を追う必要をなくし、コンパイルエラーまたはテストで同期漏れを即座に検出する。
- GUI/CLI パリティの保証: GUI の既定値・sanitize・payload 変換・CLI 引数変換が core のバリデーション範囲・既定値と一致していることをテストで固定する。
- 測定方法: 新フィールド追加を模したテスト（または型レベル網羅チェック）で、指紋・DTO・JS のいずれかの同期漏れがコンパイルエラー／テスト失敗として検出されること。

## BDD受け入れシナリオ

```gherkin
Scenario: 新規オプションフィールドを追加して指紋計算を更新し忘れるとコンパイルエラーになる
  Given CleanOptions または SplitOptions に新しいフィールドが追加された
  When  投機指紋を計算する関数をビルドする
  Then  網羅的 destructuring または canonical serialization の更新漏れがコンパイルエラーとして検出される
  And   既存フィールドの指紋出力（golden）は意図した変更以外で変わらない

Scenario: 既存の全オプションが GUI DTO・JS 設定を通じて round-trip する
  Given 既定値および非既定値（autoRotate, adaptiveGutter, marginMode, whiten, whitenStrength, despeckle, cleanMode, cleanDpi 等）を設定した
  When  JS の sanitize → backend payload → GuiCleanOptions/GuiSplitOptions → core へ変換し、再度 JS 表現へ戻す
  Then  すべての値が同じ値で保持される（丸め・clamp は境界で明示的に行われる）
  And   不正値は既存のエラー文言と camelCase 契約に従って拒否または既定値にフォールバックする

Scenario: 投機キャッシュの既存挙動が維持される
  Given 同一の SplitOptions と OcrOptions で 2 回投機実行する
  When  オプションを変更せずに再実行する
  Then  2 回目は初回と同じキャッシュキーでヒットし、出力が一致する
  And   いずれかのオプションフィールドを変更するとキャッシュキーが変化する
```

## 受け入れ基準

- [x] core のオプション定義（`CleanOptions` / `SplitOptions`）から投機用指紋を導出する SSOT を導入する（網羅的 destructuring、または canonical serialization 等。設計は実装時に選択）
- [x] `digest_clean_options` / `digest_split_clean_options` 等の手書きフィールド列挙を廃止し、新フィールド追加時にコンパイルエラーまたは golden test で検出する
- [x] GUI DTO の `to_core` 変換・バリデーション境界を重複なく整理し、既存のエラー文言と serde camelCase 契約を維持する
- [x] `gui/dist/settings.js` / `clean_controls.js` の既定値・sanitize・CLI/payload 変換が core と整合することをテストで固定（将来の追加時にも落ちるテスト）
- [x] 既存の投機実行・GUI テスト・CLI パリティ・`make ci` がパス
- [x] 既存のセッション内キャッシュキー互換性／挙動（永続化されていない点）を説明し、変更範囲を明記
- [x] `CHANGELOG.md` 更新（内部リファクタリングの場合はその旨）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI / GUI の既定オプションと非既定オプションの組み合わせで分割・清書を実行し、`--format json` や GUI 出力がリファクタリング前後で一致すること（parity/golden）。
- 投機実行を有効にした経路で同一オプション再実行時にキャッシュヒットし、オプション変更時に再計算されることを確認する。

### 統合テスト
- `compute_options_digest` / `compute_preview_digest` の golden テストをリファクタリング前に固定し、既存フィールドの変更でダイジェストが期待どおり変化することを検証する。
- `GuiCleanOptions::to_core` / `GuiSplitOptions` 変換の round-trip テスト（全フィールド、境界値、エラー文言・camelCase 入力）を追加する。
- GUI/CLI パリティテスト（`tests/cli_help_parity.rs` 等の既存契約）が維持されることを確認する。

### 単体テスト
- 指紋ダイジェストの SSOT ヘルパーに対する単体テスト（フラグ・enum・数値・map・override の各値で差分が出ること）。
- JS 側の `sanitizeCleanOptions` / `sanitizeOptions` / `cleanOptionsToCliArgs` / `toCleanBackendPayload` の既定型・不正値・round-trip テストを既存 JS テストランナーへ追加する。
- core 側で「新フィールドを追加したら指紋・変換テストが落ちる」ことを模擬するメタテスト、または網羅的 destructuring によるコンパイル時保証を確認する。

## 実装アプローチ

- **現状固定（パリティ先行）**: リファクタリング前に、現行の `compute_preview_digest` / `compute_options_digest` の golden 値（代表的なオプション組合せ）、GUI DTO 変換結果、JS sanitize/CLI/payload 出力をテストとして固定する。
- **Red-Green-Refactor**:
  1. 指紋計算を core オプション構造の網羅的分解または canonical encoder に集約し、フィールド追加時にコンパイルエラーで漏れを検出できるようにする。ダイジェストのバイト列契約は既存と同一に保つ（golden で確認）。
  2. GUI DTO の変換・バリデーションを重複排除しつつ、エラー文言・`rename_all = "camelCase"` 契約を維持する。
  3. JS 設定との同期をテストで固定し、Rust 側定義と齟齬があれば落ちるようにする（可能なら生成または単一のテストで全フィールドを比較）。
  4. `make ci` と GUI 関連テストを通す。

## 見積もり

3 SP

## 技術的考慮事項

- 外部挙動維持: CLI フラグ、JSON 出力、GUI の既定値・エラー文言・camelCase キー名は変更しない。内部リファクタリングとして扱う。
- `CleanOptions` は public API のため、`serde::Serialize` 等のシリアライズ契約を安易に外部公開しない。指紋用の canonical encoding は private ヘルパー／専用 trait に閉じる。
- GUI/CLI の既定値: `DEFAULT_CLEAN_OPTIONS`（`whitenStrength: 0.5`, `cleanDpi: 300`, `marginMode: "keep-size"`, `cleanMode: "auto"` 等）と `CleanOptions::default()`、`GuiCleanOptions::default()` の一致をテストで担保する。`enabled` が `deskew`/`crop_border`/`unify_margins` へ写像される GUI 固有の意味論は維持する。
- JS/Rust の定数同期方法: フロントエンドはゼロビルド方針（`gui/dist/`）を守るため、ビルド時コード生成を導入する場合は静的ファイル検査またはテストでの同期検証に留める。既存の決定論的テスト（Node テストや Rust からの JS ソース検査）を優先し、実行時依存を増やさない。
- 投機キャッシュはセッション内メモリのみで永続化されていない。キー生成方式を変えてもプロセス再起動を跨いだ互換性要件はないが、同一バージョン内の既存テスト・再計算挙動は維持する。
- 変更範囲は `src/speculative.rs`、`src/clean/mod.rs` / `src/splitter.rs`（必要なら網羅的分解用の補助）、`gui/src-tauri/src/main.rs`、`gui/dist/settings.js`、`gui/dist/clean_controls.js` と関連テスト、`CHANGELOG.md` に限定する。

## 実装者向け注記

### Phase 0 確認コマンド例

```bash
sed -n '130,270p' src/speculative.rs
sed -n '130,175p' src/clean/mod.rs
sed -n '20,65p' src/splitter.rs
sed -n '140,360p' gui/src-tauri/src/main.rs
sed -n '1,110p' gui/dist/settings.js
sed -n '350,455p' gui/dist/clean_controls.js
grep -rn "compute_options_digest\|compute_preview_digest\|digest_clean_options\|toCleanBackendPayload\|cleanOptionsToCliArgs" src tests gui
```

### 確認済みの事実

- `src/clean/mod.rs:140-156` の `CleanOptions`、`src/splitter.rs:23-44` の `SplitOptions` が core のオプション定義。
- `src/speculative.rs:117-136` の `digest_split_clean_options`、`src/speculative.rs:153-185` の `compute_options_digest`、`src/speculative.rs:195-262` の `clean_mode_code` / `page_mode_code` / `digest_clean_options` が全フィールドを手書きで列挙している。新フィールドを追加して指紋更新を忘れると、異なる設定の結果が同一キャッシュキーで再利用される。
- GUI 側も `gui/src-tauri/src/main.rs:146-250`（`GuiCleanOptions` と `to_core`）、`gui/src-tauri/src/main.rs:252-287`（`GuiCleanFileOverrides`）、`gui/src-tauri/src/main.rs:294-309`（`GuiSplitOptions`）、`gui/src-tauri/src/main.rs:318-350`（`GuiOcrOptions`）で手書き変換。
- フロントエンドも `gui/dist/settings.js:5-75`（`DEFAULT_CLEAN_OPTIONS` / `sanitizeCleanOptions`）、`gui/dist/clean_controls.js:356-413`（CLI 引数変換）、`gui/dist/clean_controls.js:417-450`（backend payload 変換）に同様の列挙がある。
- 既存 PBI `pbi/archive/2026-12-18-21-fix-layer1-form-page-attributes.md` の形式（日本語、BDD/受け入れ基準/テスト戦略/実装者向け注記）を踏襲している。

### 実装手順

1. Phase 0 コマンドで全列挙箇所とテスト参照を洗い出し、変更前の golden/parity テストを追加してグリーンを確認する。
2. 指紋計算の SSOT を実装する（例: `CleanOptions`/`SplitOptions` を網羅的に分解する関数、または `#[derive]` 不可の場合はフィールド列挙ヘルパー＋silent fallback なしのコンパイルエラー）。digest のバイト列は既存と一致させる。
3. 新フィールド追加を模した compile-fail 確認または境界テストを追加する（既存のテスト規約に合わせる）。
4. GUI DTO の重複変換を整理し、既存のエラー文言・serde camelCase 契約・既定値をテストで固定する。
5. JS 側の定数・sanitize・CLI/payload 変換と core の整合テストを追加し、フィールド追加時に落ちることを確認する。
6. `CHANGELOG.md` を更新し、`make ci`（GUI テスト含む）を通す。

### 落とし穴

- 既存ダイジェストのバイト列を変えるとセッション内キャッシュのキーが変わる。永続化はないが、既存テストの期待値やキャッシュヒット前提のテストを壊さないよう golden で差分を確認する。
- `CleanOptions` / `SplitOptions` に serde derive を安易に追加すると public API のシリアライズ契約が外部化される。canonical encoding は内部専用にする。
- `GuiCleanOptions` の `enabled` → `deskew`/`crop_border`/`unify_margins` の写像や、`GuiCleanFileOverrides::apply_to` のマージ規則（既存値の保持）は GUI 固有の仕様なので、単純化の際に落とさない。
- `GuiSplitOptions` には `noSplit` はなく CLI/JS 側と項目集合が完全同一ではない。テストで比較する際は各 DTO の役割と写像関係を明示する。
- JS の clamp 範囲（`whitenStrength` 0..1、`cleanDpi` 72..600、`ratio` 1..2 等）と Rust の `validate()` 境界を一致させ、境界値テストを含めること。
- ゼロビルド GUI 方針（`tests/architecture_guard.rs`）に反する新規ビルド依存やフレームワークを導入しない。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] 指紋計算のフィールド追加漏れがコンパイルエラーまたはテストで検出される
- [x] GUI DTO・JS 設定・CLI 変換のパリティがテストで固定されている
- [x] `make ci` が通る
- [x] コードレビュー完了
- [x] ドキュメント更新済み（`CHANGELOG.md` の該当箇所）
