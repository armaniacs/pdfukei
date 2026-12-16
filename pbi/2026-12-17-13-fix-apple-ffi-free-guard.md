# PBI: Apple Intelligence FFI の戻り値を RAII ガードで解放し、エラー経路のメモリリークを防ぐ

ステータス: READY

優先度: 順位13 / RICE 2.0（Reach 2 × Impact 1 × Conf 1.0 / Effort 1）
依存: なし（他と並列可）

## ユーザーストーリー

Apple Intelligence を使う利用者・保守担当として、Swift ブリッジから返された文字列を成功・失敗どちらの経路でも確実に解放したい、なぜなら現在は UTF-8 変換に失敗した早期リターンで `pdfukei_fm_free` が呼ばれずメモリがリークするから。

## ビジネス価値

- FFI 境界のメモリ所有権が RAII で保証され、エラー経路でもリークしない。
- 将来の編集で解放漏れが起きにくくなり、安全性コメントと実装が一致する。
- 測定方法: 解放処理が早期リターンに依存しない構造になり、ガードの Drop を検証するテストが通ること。

## BDD受け入れシナリオ

```gherkin
Scenario: ブリッジが不正な UTF-8 を返しても解放される
  Given Swift ブリッジが NUL 終端された不正な UTF-8 文字列を返す
  When  Rust 側が文字列を Rust の String に変換する
  Then  UTF-8 エラーを返し、その前に返却ポインタは同じ回数だけ解放される

Scenario: 正常な JSON 文字列は従来どおり返る
  Given Swift ブリッジが正常な UTF-8 の JSON 文字列を返す
  When  Rust 側が文字列を変換する
  Then  内容は従来どおりで、返却ポインタも 1 回だけ解放される

Scenario: NULL が返ったときは解放しない
  Given Swift ブリッジが NULL を返す
  When  Rust 側が結果を受け取る
  Then  利用不可エラーを返し、解放処理は呼ばない
```

## 受け入れ基準

- [ ] `src/ai/apple.rs` の `bridge::bridge_suggest` で、非 NULL の返却ポインタを `Drop` で `pdfukei_fm_free` する RAII ガードに包む
- [ ] `CStr::from_ptr` / `to_str` の失敗経路でもガードの Drop により解放される
- [ ] ガードの所有者・NULL 不変条件・二重解放防止を SAFETY コメントに明記する
- [ ] ガードの Drop を検証できるテスト（テスト用フリーフックまたは同等の仕組み）を追加するか、FFI 呼び出しなしで再利用可能なガードとして単体テストする
- [ ] 既存の Apple バックエンド関連テストと `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の macOS Apple Intelligence 条件付きテストと AI 提案テストを回帰として通す（cfg の有無両方でビルド確認）。

### 統合テスト
- `AppleAdvisor::suggest` の公開経路は既存テストの範囲で回帰確認する。

### 単体テスト
- 解放処理を関数ポインタまたは小型トレイトにしたガードの単体テストで、エラー変換時・成功時・NULL 時に解放回数が期待どおり（1 回または 0 回）であることを確認する。
- 可能なら `cfg(pdfukei_apple_intelligence)` の有無でコンパイルが通ることを `cargo check` で確認する。

## 実装アプローチ

- Outside-In: ガードの解放回数テストを先に書く（または既存コードのリークをテストで再現する）。
- Red-Green-Refactor: `OwnedFmString` のようなガードを導入して `bridge_suggest` を書き換え、早期リターンをなくす。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- `pdfukei_fm_suggest` は NULL を返す場合がある。ガードは NULL を保持しない、または Drop で NULL チェックする設計にする。
- `CStr::from_ptr` の安全性は、Swift 側が有効な NUL 終端文字列を返す契約に依存する。既存コメントの SAFETY を維持・拡充する。
- `cfg(not(pdfukei_apple_intelligence))` のスタブ側には影響しない。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "pdfukei_fm_suggest|pdfukei_fm_free|bridge_suggest|to_str" src/ai/apple.rs
sed -n '59,120p' src/ai/apple.rs
```

確認時点の実装: `src/ai/apple.rs:87-100` の `bridge_suggest`。
- `pdfukei_fm_suggest` の結果が NULL ならエラー。
- `CStr::from_ptr(out).to_str().map_err(...)?` が失敗すると `?` で早期リターンし、`pdfukei_fm_free(out)`（99 行目）に到達しない。
- 正常時のみ 99 行目で解放している。

### 実装手順

1. `src/ai/apple.rs` に、非 NULL ポインタを所有し Drop で `pdfukei_fm_free` を呼ぶガード構造体を追加する（テスト可能性のため解放関数を差し替え可能にするか、テスト用の内部コンストラクタを用意する）。
2. `pdfukei_fm_suggest` の戻り値をガードに包み、`out.is_null()` のチェック後はガード経由で参照する。早期リターン時も自動で Drop されるようにする。
3. ガードの単体テストを追加する。
4. `cfg(pdfukei_apple_intelligence)` あり・なし両方で `cargo check` / `cargo test` を実行し、`make ci` を通す。

### 落とし穴

- ガード作成後に `pdfukei_fm_free` を手動で呼ぶと二重解放になる。手動呼び出しを完全に削除する。
- NULL は解放してはならない（Swift 側の `pdfukei_fm_free` は NULL を無視するが、契約としてガードでも扱いを明確にする）。
- `cfg` の切り替えで未使用警告が出る場合は `#[cfg(pdfukei_apple_intelligence)]` の範囲を適切に調整し、clippy `-D warnings` を維持する。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
