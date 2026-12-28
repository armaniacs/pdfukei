# PBI: metadata モジュールの責務境界を文書化しテスト重複を解消する

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
metadata モジュールの保守担当として、公開 API 台帳（re-export 一覧）の規約と共有ヘルパの配置根拠がコードと guard テストに記録され、テストヘルパの重複と非 macOS 分岐の無検査が解消された状態にしたい。なぜなら、現状は規約が PBI アーカイブの属人メモにしかなく、新規 `pub fn` の re-export 忘れが黙って外部から到達不能になったり、非 macOS 分岐の回帰が 3 OS の CI で誰にも気づかれないから

## 優先度
- 台帳: PBI 32 refactor(metadata) 責務境界の文書化と重複解消（発見 V4-1 〜 V4-5）
- 依存関係: なし（台帳の並列候補。PBI 27 / 29 とはファイル重複なし）
- 分類: 純 refactoring（byte-identical・挙動変更なし。可視性変更は doc 目的の最小限）

## 背景（レビュー確定事項・2026-12-28 HEAD `ed64379` で検証済み）

- V4-1: `src/metadata/mod.rs:4-6` の `mod info; mod os_attrs; mod xmp;` は全て非公開で、公開経路は `src/metadata/mod.rs:8-14` の手動 re-export のみ（`src/lib.rs:42` が `pub mod metadata;`）。submodule 内に新規 `pub fn` を足しても mod.rs への追記まで `pdfukei::metadata::` から到達不能で、metadata 内で使われる限り dead_code 警告も出ない。外部利用例は `tests/e2e/e2e_ai_metadata.rs:13`。この「re-export 一覧 = 公開 API 台帳」規約がコードにも guard テストにも記録されていない
- V4-2: `ensure_info_dict_id`（`src/metadata/mod.rs:22`）・`read_info_dict_string`（同 :39）・`read_info_string`（同 :46）が mod.rs 共通部に置かれたまま。使用は非対称（`src/metadata/info.rs:5` が 2/3、`src/metadata/xmp.rs:5` が 3/3）で、配置根拠は PBI アーカイブ（[2026-12-28-19-refactor-metadata-submodules.md:133](archive/2026-12-28-19-refactor-metadata-submodules.md)「info・xmp 両責務から参照されるため、可視性を private のまま保つべく mod.rs 共通部分に配置」）にしかない
- V4-3: `src/metadata/xmp.rs:1` のモジュール doc は「XMP (`/Catalog` `/Metadata`) reading, merging and hand-written XML utilities」だが、実態は `:55-63` で `/Info` の `/Keywords`（:58）・`/Subject`（:61）も書き込み、`:121` に純 `/Info` リーダ `read_info_metadata_string` が同居しており、doc が実態を過小記述している
- V4-4: テストヘルパ `minimal_doc`（`single_page_document("1.7", PageSpec::new(600, 800)).0`）が `src/metadata/info.rs:45-47` と `src/metadata/xmp.rs:524-526` に重複（旧単一ファイル時代は 1 か所のみ・`origin/main:src/metadata.rs:701`）
- V4-5: `src/metadata/os_attrs.rs:24-27` の非 macOS 分岐（`let _ = (input, output);`）は実テストゼロ（テストは `src/metadata/os_attrs.rs:122-145` の macOS cfg 内のみ）で、ubuntu（`.github/workflows/ci.yml:18` ubuntu-latest・:29 clippy -D warnings）と windows（同 :65 windows-latest）の CI で黙って通る。macOS 分岐からのみ呼ぶ新ヘルパを cfg なしで足すと ubuntu/windows の clippy -D warnings が dead_code で落ちるという暗黙規律も未文書化

## ビジネス価値
- 公開 API 台帳規約が guard で強制され、re-export 忘れによる「外部から到達不能な `pub fn`」を追加時に検出できる（測定方法: 新規 guard テストが台帳違反を検出する）
- 非 macOS 分岐が 3 OS のうち ubuntu/windows で実検証され、OS 分岐の回帰が CI で捕捉される（測定方法: 非 macOS no-op テストが ubuntu/windows CI で走る）
- モジュール doc が実態と一致し、配置判断がコードから追跡可能になる（測定方法: mod.rs / xmp.rs の doc 読了で判断が追える。テスト件数・アサーションは同数以上のまま全緑）

## BDD受け入れシナリオ

```gherkin
Scenario: metadata サブモジュールの公開項目は re-export 台帳に全て収載されている
  Given src/metadata 配下の各サブモジュールには pub または pub(crate) のトップレベル関数が定義されている
  When guard テストが mod.rs の re-export 一覧をソースパースで突き合わせる
  Then 未収載の公開項目は 0 件であり台帳が実態と一致する

Scenario: 非 macOS 環境で preserve_file_metadata は何もせず壊さない
  Given 非 macOS 環境でテンポラリの入力ファイルと出力ファイルを用意する
  When preserve_file_metadata を呼び出す
  Then panic もエラーもなく出力ファイルの内容は呼び出し前と同一である

Scenario: テストヘルパ共有化後も metadata テストの検証力は変わらない
  Given info.rs と xmp.rs のテストが同一の minimal_doc を自前定義している
  When 共有ヘルパへ置き換えて metadata のテストを実行する
  Then テスト件数・テスト名・アサーションは削減されず全件が成功する
```

## 受け入れ基準
- [x] `src/metadata/mod.rs` のモジュール doc に「re-export 一覧 = 公開 API 台帳」規約を記録する（新規 `pub fn` / `pub(crate) fn` は mod.rs への re-export 追記が必須であること、追記漏れでも metadata 内利用では dead_code 警告が出ず外部から黙って到達不能になる罠）
- [x] `tests/guards/` に「metadata サブモジュール（info.rs・os_attrs.rs・xmp.rs）の `pub` / `pub(crate)` トップレベル項目が mod.rs の re-export 台帳に全て収載されているか」をソースパースで検証する guard テストを追加し、`tests/guards/main.rs` に登録する（追加直後の現行コードで green であること）
- [x] mod.rs の doc（または当該ヘルパの doc）に `ensure_info_dict_id` / `read_info_dict_string` / `read_info_string` を mod.rs 共通部に置く根拠（info・xmp 両責務から参照するため private のまま共有）を記録する。実装者が info.rs への移転を選択した場合は出力が byte-identical の純移動であることを受入条件に加える
- [x] `src/metadata/xmp.rs` のモジュール doc を実態に合わせ修正する（`/Info` の `/Keywords`・`/Subject` 書き込みと `read_info_metadata_string` に言及）。最小解は doc 修正とし、`/Info` 処理の info.rs への移転は実装者の選択肢（実施する場合は byte-identical の純移動）
- [x] `minimal_doc` の重複を解消する（`crate::test_support` または metadata 内の共有テストモジュールに 1 か所化し、info.rs と xmp.rs のテストから参照する。実装・引数・戻り値は現行どおり）
- [x] `src/metadata/os_attrs.rs` に `#[cfg(not(target_os = "macos"))]` の no-op テストを追加する（テンポラリ入出力で `preserve_file_metadata` が無変更・無 panic であること）
- [x] cfg 規律（macOS 専用ヘルパは `#[cfg(target_os = "macos")]` を付けること、ubuntu/windows の clippy -D warnings がその規律の強制装置であること）を os_attrs.rs または mod.rs の doc に記録する
- [x] 挙動・公開 API・出力 PDF バイト・CLI 出力は一切変更しない（変更は doc comment・テスト・ヘルパ共有のみ。可視性変更は doc 目的の最小限）

## テスト戦略

### E2Eテスト
- 既存 `tests/e2e/*` は変更対象外。`RUSTC_WRAPPER="" make ci` 全体で無劣化性（byte-identical）を含むリグレッションがないことを確認する

### 統合テスト
- `tests/guards/` に metadata 公開 API 台帳 guard を新規追加し `tests/guards/main.rs` へ登録する。mod.rs の `pub use` / `pub(crate) use`（ブレース複数行形式を含む）から台帳を抽出し、各 submodule のトップレベル `pub fn` / `pub(crate) fn` と突き合わせる。glob re-export（`pub use x::*;`）は台帳として無効なので検出したら失敗にする
- 既存 guard・統合テストは無変更

### 単体テスト
- `src/metadata/os_attrs.rs` の tests モジュールに `#[cfg(not(target_os = "macos"))]` の no-op テストを追加する
- `src/metadata/info.rs`・`src/metadata/xmp.rs` の既存テストは件数・名前・アサーション不変のまま `minimal_doc` を共有ヘルパへ差し替える
- 共有ヘルパを `src/test_support.rs` に置く場合は既存 `single_page_document` のラッパとして最小実装にする（重い自己テストは不要・既存テストの全緑が検証）

## 実装アプローチ
- **Outside-In**: まず guard テスト（現行コードで green = ベースライン）と非 macOS no-op テストという外側の検証を固定し、その下で doc と重複解消を進める
- **Red-Green-Refactor**:
  1. Red: 非 macOS no-op テストを追加（macOS ローカルでは cfg により非コンパイルのため、ubuntu/windows CI または `cargo check --target x86_64-unknown-linux-gnu` での型確認を併用）
  2. Green: guard テストを現行コードに対して通し、minimal_doc 共有化と doc 更新で全緑を維持
  3. Refactor: mod.rs / xmp.rs のモジュール doc を規約・根拠・cfg 規律込みで整える
- 縦スライス順:
  1. ベースライン: `cargo test --workspace` の件数記録と全緑確認
  2. `tests/guards/metadata_api_ledger.rs`（新規）+ `tests/guards/main.rs` へ `mod metadata_api_ledger;` 追記
  3. os_attrs.rs の非 macOS no-op テスト追加
  4. minimal_doc 共有化
  5. mod.rs（台帳規約・/Info ヘルパ配置根拠・cfg 規律）と xmp.rs（実態整合）の doc 更新。doc comment は英語・既存スタイル踏襲
  6. `RUSTC_WRAPPER="" make ci`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし。他 PBI と `src/metadata/*` を共有しない。`tests/guards/main.rs` への追記は 1 行
- テスタビリティ: guard は既存 `tests/guards/architecture_guard.rs` と同型のソースパース（`std::fs::read_to_string` + 行頭パターン判定）。`single_page_document` / `PageSpec` は `crate::test_support`（`#[cfg(test)]`）に既存
- 非機能要件: 挙動・公開 API・出力 PDF バイト・CLI 出力は不変。クレートパッケージに `tests/` は含まれないため `ci.yml:32-38` の package 検査と非干渉

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "pub fn|pub\(crate\) fn" src/metadata/info.rs src/metadata/os_attrs.rs src/metadata/xmp.rs
rg -n "^(pub|pub\(crate\)) use" src/metadata/mod.rs
rg -n "minimal_doc" src/metadata/
rg -n "use pdfukei::metadata" tests/
rg -n "preserve_file_metadata" src/metadata/os_attrs.rs
```
確認結果:
- mod.rs の台帳は :8-14。submodule の公開項目 7 件（info: `pdfukei_producer_tag` / `stamp_pdfukei_producer`、os_attrs: `preserve_file_metadata`、xmp: `embed_ai_metadata` / `embed_document_keywords_and_summary` / `read_info_metadata_string` / `read_xmp_metadata`）は全て収載済みで、guard は現行 green から始まる
- `minimal_doc` は info.rs:45-47 と xmp.rs:524-526 の 2 か所で同一実装
- `use pdfukei::metadata::` の外部利用は tests/e2e/e2e_ai_metadata.rs:13
- os_attrs.rs のテストは macOS cfg 内のみ（:122-145）

### 実装手順
1. ベースライン取得（テスト件数・全緑）
2. guard テスト追加（mod.rs の `mod <name>;` 宣言から submodule 一覧を抽出して各ファイルをパースすると、submodule 追加にも追従できる）
3. 非 macOS no-op テスト追加（`tempfile` は dev-dependency で Windows でも使用可。import にも `#[cfg(not(target_os = "macos"))]` を付ける）
4. minimal_doc 共有化
5. doc 更新（mod.rs・xmp.rs・必要なら各ヘルパの doc comment）
6. `RUSTC_WRAPPER="" make ci`（非 macOS 分岐の正本は ubuntu/windows CI）。コミットは git 個別 add・Conventional Commits（日本語・本文は「なぜ」）

### 落とし穴
- guard のソースパースは doc comment や文字列リテラル内の `pub fn` を拾うと誤検知する（台帳 V6-4 の stage ガードと同型の罠）。トリム後の行頭が可視性キーワードで始まる行のみを対象にし、`#[cfg(test)] mod tests` 以降は除外する
- `pub(crate)` 項目は `pub use` ではなく `pub(crate) use` で台帳に載せる（実効可視性を正確に保つ判断・archive 19:136 を踏襲）。guard はこの区別を潰さない
- 非 macOS テストは macOS ローカルではコンパイルすらされない。ローカルでの型確認は `rustup target add x86_64-unknown-linux-gnu && cargo check --target x86_64-unknown-linux-gnu -p pdfukei --all-targets` が可能なら有効（不可能なら ubuntu/windows CI を正本にする）
- macOS 専用ヘルパ（例: `macos_xattr`）を新設する場合は必ず `#[cfg(target_os = "macos")]` を付ける。cfg なしで置くと ubuntu/windows の clippy -D warnings が dead_code で落ちる（この規律自体を doc に記録するのが本 PBI の目的の一つ）
- minimal_doc の共有化で既存テストの引数・期待値を変えない。ヘルパは既存実装（`single_page_document("1.7", PageSpec::new(600, 800)).0`）の移設にとどめる
- 移動（ヘルパ移設・/Info 処理の移転）を行う場合は byte-identical の純移動に限定し、移動と編集を同一コミットに混ぜない

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする（シナリオ 2 は `#[cfg(not(target_os = "macos"))]` のため ubuntu/windows CI が正本の実行環境。macOS ローカルでは cfg 反転による型確認・実行で検証済み）
- [x] 受け入れ基準をすべて満たす（挙動・公開 API・出力 PDF バイトの無変更を含む）
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] ドキュメント更新済み（mod.rs / xmp.rs のモジュール doc。必要に応じ CHANGELOG.md の Unreleased へ内部整理としての 1 行を記載）
- [ ] 完了後 `pbi/archive/` へアーカイブし台帳のステータス表を更新する
