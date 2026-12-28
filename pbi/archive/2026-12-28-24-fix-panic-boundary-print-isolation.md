# PBI: panic 包囲境界の単位整合（印刷の包囲分離）

> ステータス: **DONE**（2026-12-28 実装・検証完了）
>
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
CLI をパイプやページャに繋いで使うユーザーとして、stdout の読み手が先に終了しても `unexpected panic while processing` という誤った panic 報告を見たくない、なぜなら 出力の切断はユーザー操作であり解析対象 PDF の異常ではないため、誤報告は障害調査を誤誘導するから

## 優先度
- 順位: 採番順（PBI 23 の後・PBI 25・26 の前に実施）
- 依存関係: PBI 23 の後（`src/main.rs` 共有による直列化）

## 背景（レビュー確定事項）

発見 ID はラウンド台帳準拠。行番号は HEAD `ed64379` で検証済み。

- V1-6（条件付き実証）: `src/main.rs:131-140` — `with_panic_contained` が `run_single` 全体を包み、内部の `emit_report_now` → `print_report_lines` の複数 `println!`（:252-271）まで含む。Rust は SIGPIPE を無視するため stdout の読み手が先に終了すると印刷が EPIPE panic になり、`unexpected panic while processing: failed printing to stdout: Broken pipe (os error 32)` として誤報告され exit 1（レビュー時に `| true` で実証。`| head -1` は出力が 64KB パイプバッファ以下だと確定的に再現しない）
- V1-6（不整合）: 一方バッチ側の `emit_batch_entry`（`src/main.rs:284-289`）は未包囲で、同一の印刷 panic が生 panic exit 101 になる。包囲の単位が「untrusted 入力に触る処理」ではなく呼び出し側の都合で決まっている
- V1-6（doc 矛盾）: `src/panic_guard.rs:1-4` の doc は対象を "untrusted-input processing" と宣言しており、印刷まで包む現状と矛盾する
- 補足: GUI（`gui/src-tauri/src/batch.rs:435-457`）は解析処理（`process_single_file`）のみを包囲し、報告は ProgressEvent 経由で CLI と印刷経路が異なる。単一・バッチ・GUI の整合の判断材料として本 PBI で扱いを明文化する

## ビジネス価値
- 出力切断（パイプ・ページャの早期終了）が panic 誤報告や不正な終了コードに化けず、障害調査の誤誘導を防ぐ（測定方法: パイプ早期切断 e2e で誤報告文字列が出ないことを確認）
- panic 包囲の単位が doc と全境界（単一・バッチ・GUI）で一致し、次回以降のレビューで同じ指摘が再発しない

## BDD受け入れシナリオ

```gherkin
Scenario: stdout の読み手が先に終了しても誤った panic 報告をしない
  Given 単一入力の実行で stdout がパイプ接続され読み手が先に終了する
  When レポート出力の書き込みが EPIPE になる
  Then "unexpected panic while processing" の誤報告を出さず doc に明文化された意図した終了挙動で終わる

Scenario: 包囲の単位が doc と全実行境界で一致する
  Given panic_guard.rs の doc は包囲の対象を untrusted 入力の解析・変換処理と定義している
  When 単一・バッチ・GUI の各実行境界を確認する
  Then レポート出力・印刷が包囲内か包囲外かが doc と一致し、単一とバッチで印刷系 panic の挙動が整合する
```

## 受け入れ基準
- [x] 包囲の単位を「untrusted 入力の解析・変換処理」に狭める（レポート出力・print を包囲外へ）か、EPIPE を明示的にハンドルして clean に終了する。選択した方針と理由を doc コメントに記録する → **包囲を狭める方針を採用**。`run_single` を解析（`inspect_dry_run` / split+resolve+save ブロック）と表示に分離し、バッチ `work` クロージャと同一の seam のみを包囲。方針と EPIPE 明示ハンドル不採用の理由は `src/panic_guard.rs` モジュール doc・`with_panic_contained` doc に記録
- [x] 正常系の出力は変更前とバイト一致する（単一・バッチ・Text/JSON・dry-run・既存 golden 全部） → `tests/e2e/e2e_cli.rs` の golden 固定テスト（Text/JSON・単一/バッチ・dry-run）を無編集で通過（`RUSTC_WRAPPER="" make ci` 全緑で確認）
- [x] レポート出力中の panic が生 panic（exit 101）で一貫するのか、意図的なエラー終了なのかを doc とテストで明文化する → **生 panic（exit 101）で一貫**。`src/panic_guard.rs` doc・`with_panic_contained` doc・`print_report_lines` doc に明文化し、e2e 3 本（単一 Text / バッチ Text / 単一 JSON）が exit 101 をアサート
- [x] 単一・バッチ・GUI で印刷系 panic の扱いが整合することを確認する → 単一（`emit_report_now`）とバッチ（`emit_batch_entry`）の印刷 panic を e2e で比較し両者とも生 panic exit 101・誤報告なしを確認。GUI は CLI と印刷経路が異なる（ProgressEvent 経由・解析のみ包囲）ことを `src/panic_guard.rs` doc に記録
- [x] `src/panic_guard.rs:1-4` の doc を包囲の単位の実態と一致させる → モジュール doc を全面更新し「untrusted 入力の解析・変換処理」の範囲定義・包囲外（レポート描画と印刷）・境界一覧（単一 / バッチ `work` / GUI）を明記
- [x] stdout を先に閉じる再現テスト（`| true` 相当）を追加し、誤報告文字列が出ないこと・終了コードが意図どおりであることを検証する。`RUSTC_WRAPPER="" make ci` 全緑 → `std::io::pipe` で読み手を spawn 前に閉じて EPIPE を決定化した e2e 3 本を追加（誤報告文字列なし・exit 101・生 panic メッセージ `failed printing to stdout` をアサート）。make ci 全緑

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- stdout をパイプで受け、読み手を早期に終了させる e2e（`Command` + piped stdout を drop、`| true` 相当）を `tests/e2e/e2e_cli.rs` に追加する。誤報告文字列（`unexpected panic while processing` + `Broken pipe`）が stderr に出ないこと・終了コードが doc どおりであることを検証する
- 出力が 64KB パイプバッファ以下だと確定的に再現しないため、出力を 64KB 超にする（多数ページ fixture など）か読み手終了を確定的にする構成にする

### 統合テスト
- バッチ側の印刷経路（`emit_batch_entry`）と単一側の印刷経路（`print_report_lines`）が同じ包囲単位に置かれることを、抽出した単位または fixture でのテストで確認する

### 単体テスト
- `print_report_lines` / `emit_report_now` が包囲外に置かれたことの構造確認、または EPIPE ハンドル実装の単体テスト
- `src/panic_guard.rs` の既存単体テスト（:38-87）は維持

## 実装アプローチ
- **Outside-In**: パイプ早期切断 e2e を Red で追加（現行は誤報告で要求どおりに終わらない）→ 包囲単位の変更または EPIPE ハンドルで Green → バッチ・GUI との整合確認と doc 更新を Refactor
- **Red-Green-Refactor**: 包囲を狭める場合は `run_single` 内の解析部分と報告部分を分離して解析のみを包囲。EPIPE をハンドルする場合は書き込みエラーを意図的なエラー終了へ変換する
- 縦スライス順:
  1. ベースライン（テスト件数・`RUSTC_WRAPPER="" make ci` 全緑・golden 固定）
  2. パイプ早期切断 e2e を Red で追加
  3. 方針決定（包囲を狭める / EPIPE ハンドル）と実装 → Green
  4. バッチ側・GUI 側との整合確認と doc 更新（`src/panic_guard.rs`・必要に応じて `src/error.rs`）
  5. `RUSTC_WRAPPER="" make ci`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 23 の後に実施（`src/main.rs` 共有）。PBI 25・26 は本 PBI の後に `src/main.rs` を変更する
- テスタビリティ: パイプ早期切断は標準ライブラリのみで構成可能（新規依存不要）。64KB 超の出力は既存 e2e PDF 生成ヘルパのページ数を増やす等で対応できる
- 非機能要件: 正常系出力 byte-identical・既存エラー文言不変。`panic = "abort"` 追加禁止（unwind 維持）。SIGPIPE 無視は Rust 標準の挙動であり、OS シグナル操作（sigaction 等）は行わない

## 実装者向け注記

### 現状コードの確認（レビュー時に確認済み 2026-12-28・HEAD ed64379）
実行した確認:
```bash
rg -n "with_panic_contained|emit_report_now|print_report_lines|emit_batch_entry" src/main.rs
rg -n "untrusted-input processing" src/panic_guard.rs src/error.rs
rg -n "Broken pipe|EPIPE" src tests
rg -n "catch_panic" gui/src-tauri/src/batch.rs
```
確認結果:
- 包囲は `src/main.rs:131-140`（単一・`run_single` 全体）と :497-534（バッチ実行 per-file）。印刷は :252-271（単一）が包囲内、:284-289（バッチ）が包囲外
- GUI は解析（gui/src-tauri/src/batch.rs:435-457）のみ包囲し報告は包囲外。CLI 単一だけが「解析 + 報告」を包んでいる
- 既存テストに EPIPE / Broken pipe 関連はなし

### 実装手順
1. ベースライン取得
2. パイプ早期切断 e2e を Red で追加（誤報告なし・意図した終了コードを要求）
3. 方針決定と実装。包囲を狭める場合は `run_single` を解析部分と報告部分に分けて解析のみを `with_panic_contained` で包む。EPIPE ハンドルの場合は書き込み失敗を意図的なエラー終了へ変換する
4. バッチ・GUI との整合を doc 化し、`src/panic_guard.rs` の doc を更新
5. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- `| head -1` では 64KB パイプバッファに収まる出力だと確定的に再現しない。テストは出力サイズか読み手終了のタイミングを制御すること
- 包囲を狭めると解析後の報告組み立て（`render_report`）・印刷中の panic が生 panic になる。これを「意図」として doc とテストで明文化しないと次のレビューで再指摘される
- JSON モードは `RenderedReport::Json` を `println!` する（main.rs:278）。Text と JSON の印刷経路が `print_report_lines` / `println!` に集約されていることを確認してから包囲を外す
- バッチ側の印刷 panic は現行が生 panic（exit 101）。整合の方向（バッチを正にするか単一側を正にするか）はどちらでもよいが、受入基準の整合を満たし doc に記録すること
- GUI は CLI と印刷経路が異なる（ProgressEvent 経由）。無理に CLI と同じテストを書かず doc で扱いを明記する程度でよい（判断を記録）
- EPIPE ハンドルを選ぶ場合、stderr への書き込み（`eprintln!`）の扱いも考慮する。stdout と stderr で扱いを分けるかどうかを doc に記録

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする（シナリオ 1: stdout 先閉じ e2e 2 本が誤報告なし・exit 101 を検証、シナリオ 2: 単一/バッチ/JSON 印刷 panic e2e 3 本 + `panic_guard.rs` doc の範囲定義 + PBI 23 のバッチ注入 unit テストが包囲単位の一致を検証）
- [x] 受け入れ基準をすべて満たす（方針決定の doc 記録を含む）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数差分: 943 → 946、`tests/e2e/e2e_cli.rs` は +130/-0 の純追加）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（946 tests run: 946 passed, 0 skipped）
- [x] ドキュメント更新済み（`CHANGELOG.md`。CLI オプション・出力契約は不変のため README・docs/cli.html の同期は不要）
- [ ] コードレビュー完了
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する
