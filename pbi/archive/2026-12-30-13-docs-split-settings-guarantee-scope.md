# PBI: `SplitSettings` 保証スコープと `SplitOptions` 情報源 doc の整理

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の保守担当として、`SplitSettings` の網羅的分解が保証する範囲を doc から正確に読み取りたい、なぜなら doc は「Adding a split option means adding a field here; the exhaustive destructuring ... turns every missed thread-through into a compile error」と読めるのに、`no_split` / `split_axis` / `vertical_order` / `clean` は CLI と GUI が個別に後付けしており、`SplitSettings` に足しても compile error にならないうえ、`SplitOptions` の doc も「単一情報源」を自称して情報源が二重宣言に見えるから。

## 優先度
- 台帳: PBI 13（RICE 1.0: R2 I0.5 C1.0 E1 / 出所: PR #193 レビュー Suggestion 12）
- 依存関係: なし
- 分類: docs（doc コメントのみ）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `src/output_policy.rs:19-39` `SplitSettings` doc: 「Resolved split-option inputs shared by the CLI and the GUI before validation and before each frontend's own extras (`no_split`, `split_axis`, `vertical_order`, `clean`) are layered on.」と書きつつ、「Adding a split option means adding a field here; the exhaustive destructuring in `build_split_options` then turns every missed thread-through into a compile error.」
  - 実際の保証は `SplitSettings` の 9 フィールド（`direction_mode` / `ratio` / `overlap` / `no_visual` / `gutter_threshold` / `drop_blank_pages` / `prune_dropped_pages` / `redact_hidden` / `page_overrides`）を増やした場合のみ。`SplitOptions` の `no_split` / `split_axis` / `vertical_order` / `clean` は `src/cli.rs:617-621` と `gui/src-tauri/src/dto.rs:477-483` が個別に設定する
- `src/splitter/options.rs:1-4` のモジュール doc: 「[`SplitOptions`] is the single source of truth for the options shared by the CLI and the GUI」— `SplitSettings`（CLI/GUI が共有する入力）と `SplitOptions`（core 表現）の役割分担が読めず、情報源の二重宣言に見える
- `src/output_policy.rs:49-74` `build_split_options` の doc も同様の網羅的分解説明がある

## ビジネス価値
- doc が保証する範囲と実際のコンパイル時保証の範囲が一致し、保守担当が「新 split オプションをどこに足せば compile error で漏れを検知できるか」を誤解しない（測定方法: doc 文言の確認）
- doc のみの変更で挙動・契約・テストは不変（測定方法: `make ci` 全件が無変更で green）

## BDD受け入れシナリオ

```gherkin
Scenario: 保証範囲が doc で正確に示される
  Given SplitSettings と SplitOptions の 2 層がある
  When output_policy.rs と splitter/options.rs の doc を読む
  Then SplitSettings の網羅的分解が保証するのは SplitSettings フィールドのみであり、no_split / split_axis / vertical_order / clean は各フロントエンドが後付けする旨が明記されている

Scenario: doc 変更のみで挙動・契約は不変
  Given doc コメントのみを変更する
  When make ci を実行する
  Then 全テストが無変更で green である
```

## 受け入れ基準
- [x] `src/output_policy.rs` の `SplitSettings` / `build_split_options` doc に、網羅的分解の保証対象が `SplitSettings` のフィールドに限られること（`SplitOptions` のフロントエンド固有フィールドは対象外）を明記する → `SplitSettings` doc に「網羅的分解の保証は `SplitSettings` フィールドに限られ、`SplitOptions` の `no_split`/`split_axis`/`vertical_order`/`clean` は各フロントエンドが後付けで対象外」を明記、`build_split_options` doc に「網羅的分解が保護するのは `SplitSettings` フィールドのみ、残り 4 フィールドは対象外」を追記（コミット d466760）
- [x] `src/splitter/options.rs`（または `src/splitter.rs` の re-export doc）の「single source of truth」表現を、`SplitSettings`（共有入力）と `SplitOptions`（core 表現）の役割分担が読める表現に整理する → `src/splitter/options.rs` のモジュール doc を「core split-option representation。`SplitOptions` は共有入力 `crate::output_policy::SplitSettings` と各 frontend の extras から生成される検証済み core 表現」という役割分担表現へ変更（「single source of truth」の二重宣言を整理）
- [x] doc 変更のみ（コード・テスト変更なし） → doc のみのため新規テストなし・コード/シグネチャ変更なし・既存テスト無変更
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → 既存テスト無変更。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（EXIT=0）・`make e2e-app` GUI E2E passed（EXIT=0）

## テスト戦略
- doc のみのため新規テスト不要。`cargo doc` 相当の型検査（`cargo check`）・既存 doc テスト・`make ci` 全件が無変更で green であることを確認する
- e2e: `make e2e-app`（最終ゲート）

## 見積もり
- 1 SP（根拠: doc コメント 2 ファイルの文言修正のみ）

## 実装者向け注記

### 現状コードの確認
```bash
sed -n '18,75p' src/output_policy.rs
sed -n '1,15p' src/splitter/options.rs
sed -n '600,625p' src/cli.rs
sed -n '455,485p' gui/src-tauri/src/dto.rs
```
既実装確認済み（2026-12-30 実測）: 二重宣言に読める doc 文言が `src/output_policy.rs:25-26,49-52` と `src/splitter/options.rs:3-5` に現存（未対処）。

### 実装手順
1. Outside-In: まず cli.rs / dto.rs の後付けフィールド（`no_split`・`split_axis`・`vertical_order`・`clean`）の現況を確認し、doc に書く事実を確定する
2. `output_policy.rs` の doc を保証範囲が読める文言に修正する
3. `splitter/options.rs` / `splitter.rs` の doc を役割分担が読める文言に修正する
4. `cargo check -p pdfukei -p pdfukei-gui` → `make ci`

### 落とし穴
- doc リンク（``[`SplitSettings`]`` 等）の rustdoc intra-doc link を壊さない（clippy 対象外だが `cargo doc` の警告に注意）
- 実装の挙動・型・シグネチャには触らない（docs 型 PBI）
- 前ラウンド PBI 2026-12-29-11 の受け入れ基準（`SplitSettings` 構造体化）は変えない。あくまで doc の保証範囲表現の整理

## Definition of Done
- [x] BDD シナリオが doc 文言の確認として満たされ、テスト不要の理由を記録する → シナリオ 1（保証範囲が doc で正確に示される）は `output_policy.rs` と `splitter/options.rs` の doc 文言で満たし、シナリオ 2（doc 変更のみで挙動・契約は不変）は `make ci` 全件 green で確認。doc コメントのみの変更で実行時挙動・型・シグネチャに変更がないため自動テストは不要
- [x] 受け入れ基準をすべて満たす → 上記受け入れ基準 4 件すべて `[x]`（output_policy.rs の保証範囲明記・splitter/options.rs の役割分担表現整理・doc 変更のみ・全緑）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → 既存テスト無変更（doc のみ）。`RUSTC_WRAPPER="" make ci` 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → ci: 1,011/1,011 passed（EXIT=0）・e2e-app: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新済み（doc コメントの修正） → `src/output_policy.rs` の `SplitSettings` / `build_split_options` doc と `src/splitter/options.rs` のモジュール doc を修正
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット d466760・doc のみ）
- `src/output_policy.rs` の `SplitSettings` doc に「網羅的分解の保証は `SplitSettings` フィールドに限られ、`SplitOptions` の `no_split`/`split_axis`/`vertical_order`/`clean` は各フロントエンドが後付けで対象外」を明記
- `build_split_options` doc にも「網羅的分解が保護するのは `SplitSettings` フィールドのみ、残り 4 フィールドは対象外」を追記
- `src/splitter/options.rs` のモジュール doc を「core split-option representation。`SplitOptions` は共有入力 `crate::output_policy::SplitSettings` と各 frontend の extras から生成される検証済み core 表現」という役割分担表現へ変更（「single source of truth」の二重宣言を整理）

### テスト・検証
- doc only のため新規テストなし・コード/シグネチャ変更なし・既存テスト無変更
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（PR #193 レビュー時 1,001 → +10・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み・EXIT=0）
- `make e2e-app`: GUI E2E passed（EXIT=0）
- ラウンド台帳: `pbi/2026-12-30-00-backlog-pr193-review-fixes.md`
