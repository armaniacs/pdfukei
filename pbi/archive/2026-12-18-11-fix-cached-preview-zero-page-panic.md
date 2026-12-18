# PBI: 投機キャッシュ経由の After プレビューで 0 ページ指定が panic する問題を修正する

優先度: 順位2 / RICE 15.0（Reach 5 × Impact 3 × Conf 1.0 / Effort 1）
依存: なし

## ユーザーストーリー

GUI のプレビュー画面や検証ツールから After プレビューを呼び出す開発者・利用者として、誤った 0 ページ番号を渡してもプロセスが panic せず、明確なページ範囲エラー（`ZeroPageNumber`）が返ってほしい。なぜなら投機キャッシュが Ready のときだけ `render_cached_preview` 経由で `output_page_number - 1` の減算 panic に到達する経路があり、debug ビルドやテストでアプリが落ちるため。

## ビジネス価値

- After プレビュー IPC / コア API の異常入力で panic せず、通常のエラー応答として扱える。
- 投機キャッシュの有無によって 0 ページの挙動が変わる（キャッシュヒット時だけ panic する）不整合をなくす。
- 測定方法: キャッシュ Ready 状態で `render_cached_preview(key, 0, ...)` と `render_pdf_bytes_to_preview(..., 0, ...)` を呼び、panic せず `PdfukeiError::ZeroPageNumber` が返るテストが通ること。

## BDD受け入れシナリオ

```gherkin
Scenario: 投機キャッシュが Ready の状態で 0 ページを要求しても panic しない
  Given SpeculativeManager に Ready なキャッシュ結果が 1 件ある
  When  render_cached_preview に output_page_number = 0 を渡す
  Then  panic せず PdfukeiError::ZeroPageNumber が返る
  And   キャッシュは消費・破損されない

Scenario: クリーン済みプレビューの低レベル描画入口も 0 ページを拒否する
  Given 任意の合成 PDF がある
  When  render_pdf_bytes_to_preview / render_cleaned_page_preview_png_bytes に 0 ページを渡す
  Then  いずれも出力画像を作らず ZeroPageNumber を返す
  And    1 ページ以上の有効なページ指定では従来どおり PNG が返る
```

## 受け入れ基準

- [x] `src/preview.rs` の `render_pdf_bytes_to_preview`（または公開入口の検証済みラッパー）が `page_number == 0` を `PdfukeiError::ZeroPageNumber` として拒否する
- [x] `src/speculative.rs` の `SpeculativeManager::render_cached_preview` が `output_page_number == 0` を描画前に拒否し、キャッシュを消費しない
- [x] GUI の `render_cleaned_page_preview` 経由（キャッシュヒット・フォールバック両方）で 0 ページが panic しない
- [x] `tests/speculative.rs` と GUI バックエンドテストに 0 ページ拒否の自動テストが追加されている
- [x] 既存の `render_cleaned_page_preview` / `render_cached_preview` テストがパスする
- [x] `RUSTC_WRAPPER="" make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドの `render_cleaned_page_preview` 相当テストで、キャッシュ Ready 状態を用意して outputPageNumber=0 を呼んでも panic せずエラー文字列になることを確認する。

### 統合テスト
- `tests/speculative.rs` で `insert_cached` 後に `render_cached_preview(&key, 0, 480.0)` が `Some(Err(PdfukeiError::ZeroPageNumber { .. }))` を返し、`status(&key)` が Ready のままであることを検証する。
- 有効ページ 1 では従来どおり PNG が返ることを回帰確認する。

### 単体テスト
- `src/preview.rs` の `render_pdf_bytes_to_preview` に 0 ページを渡したときのエラーを単体テストで固定する（既存の `render_page_preview_png_bytes` の 0 ページ検証と重複しない入口で担保）。

## 実装アプローチ

- **Outside-In**: `tests/speculative.rs` に 0 ページ呼び出しテストを追加し、現状の debug panic（減算オーバーフロー）を確認する。
- **Red-Green-Refactor**: 公開入口（`render_cached_preview` と `render_pdf_bytes_to_preview`）に 0 ページ検証を追加し、エラー型・メッセージを統一する。重複検証はヘルパー化する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- エラー種別: 既存の `PdfukeiError::ZeroPageNumber { flag: "output_page_number" }` / `"page_number"` を使い、新規バリアントは追加しない。
- 非機能要件: release ビルドでは減算がラップして `PageOutOfRange` になる可能性があるが、debug/release で挙動を一致させ `ZeroPageNumber` に統一する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "fn render_cached_preview\|render_pdf_bytes_to_preview\|pages.get(page_number - 1)" src/speculative.rs src/preview.rs
```

確認済みの事実:
- `src/speculative.rs:653-671`: `render_cached_preview` は `output_page_number` を検証せず `render_pdf_bytes_to_preview` へ渡す。
- `src/preview.rs:377-388`: `render_pdf_bytes_to_preview` は `pages.get(page_number - 1)` を実行する。公開ラッパー側の 0 ページ検証はあるが、`render_cached_preview` はこのヘルパーを直接呼ぶ。
- `tests/speculative.rs` のキャッシュプレビューテストはページ 1 のみを検証している。

### 実装手順

1. `tests/speculative.rs` に `manager_renders_cached_preview_rejects_zero_page` を追加し、現状失敗（panic）を確認する。
2. `render_cached_preview` の入口で `output_page_number == 0` を `Err(PdfukeiError::ZeroPageNumber { flag: "output_page_number" })` として返す（キャッシュを take/peek 更新しない）。
3. `render_pdf_bytes_to_preview` の入口にも 0 ページ検証を置き、`render_cleaned_page_preview_png_bytes` 等との整合を確認する。テストを追加する。
4. 有効ページの既存テストと `RUSTC_WRAPPER="" make ci` を実行する。

### 落とし穴

- `render_cached_preview` は `Option<Result<...>>` を返す契約なので、0 ページは `None` ではなく `Some(Err(ZeroPageNumber))` として返す（キャッシュミスと異常入力を区別する）。
- キャッシュの `peek_mut` を呼ぶ前に検証し、0 ページ呼び出しで LRU 順序やエントリを変化させないこと。
- release/debug の差が出ないよう、減算前に検証する。

## Definition of Done

- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `RUSTC_WRAPPER="" make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [x] ドキュメント更新済み（必要な場合: `CHANGELOG.md` に内部 panic 修正を記載）
