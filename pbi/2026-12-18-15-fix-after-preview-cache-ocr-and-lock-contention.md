# PBI: OCR 有効時の After プレビューで投機キャッシュを再利用し、描画中のマネージャロック保持を解消する

優先度: 順位7 / RICE 6.8（Reach 8 × Impact 2 × Conf 0.85 / Effort 2）
依存: 14 完了後（`src/speculative.rs` / GUI `main.rs` を共有）

## ユーザーストーリー

OCR を有効にしている GUI 利用者として、投機実行完了後の After プレビューが常にキャッシュ済み結果から高速に表示され、別ファイルの投機スケジュールを待たせないでほしい。なぜなら現在は After プレビューのキャッシュキーが OCR を `None` 固定で作るため、OCR 有効時の投機ジョブ（キーに OCR オプションを含む）と一致せず毎回フォールバック再計算になり、さらに `render_cached_preview` がマネージャの Mutex を保持したままドキュメント全体をシリアライズして他の投機処理をブロックするから。

## ビジネス価値

- OCR を有効にしていても After プレビューが投機キャッシュを再利用し、ページ送り・設定確認の待ち時間が短縮される。
- プレビュー描画が他ファイルの投機スケジュールをブロックせず、UI の応答性が保たれる。
- 測定方法: OCR オプション付きで Ready な投機結果がある状態で After プレビューを呼んだとき、再計算なしで同じ結果が返ること、かつ描画中に別キーの `schedule` / `status` がロック待ちで停滞しないこと。

## BDD受け入れシナリオ

```gherkin
Scenario: OCR 有効の投機結果を After プレビューが再利用する
  Given OCR オプション（例: orono-tiny）付きでキャッシュが Ready になっている
  When  render_cleaned_page_preview で同じ入力・分割清書設定の After 画像を要求する
  Then  投機キャッシュの結果から PNG が返り、分割・清書の再計算が行われない
  And    キャッシュエントリは消費されず Ready のまま残る

Scenario: プレビュー描画中も別の投機スケジュールがブロックされない
  Given 大きめのキャッシュ済みドキュメントがある
  When  After プレビューの描画が進行している間に別ファイルの schedule / status を呼ぶ
  Then  マネージャのロックはシリアライズ・描画中に保持されず、呼び出しが完了する
  And    通常実行（render_cleaned_page_preview のフォールバック）は従来どおり単一ページのみ処理する
```

## 受け入れ基準

- [ ] After プレビュー用のキャッシュ参照キーが OCR オプション有無に依存せず、入力ファイル指紋・分割/清書オプション・ページ上書き・バージョンにだけ敏感なプレビュー用指紋（または描画済みプレビュー PNG キャッシュ）を定義する。OCR オプション変更でプレビューが不要に再計算されず、清書/分割系の変更では無効化される
- [ ] `SpeculativeManager::render_cached_preview` がマネージャの Mutex を保持したまま `Document::save_to` / レンダリングを行わない（必要なスナップショット取得や参照を短いロック区間で済ませ、重い処理をロック外へ出す）
- [ ] `gui/src-tauri/src/main.rs` の `render_cleaned_page_preview` が OCR 有効時もキャッシュヒットし、キャッシュミス時は既存の単一ページフォールバックを使う
- [ ] OCR 有効 Ready 状態での After プレビューキャッシュヒット、および描画中の別キー schedule/status 非ブロックを検証するテストが追加されている
- [ ] 既存の投機実行テスト・GUI バックエンドテスト・`make ci` が全パスする
- [ ] `CHANGELOG.md` に修正を記載する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドテストで好みの OCR オプション付きの投機ジョブを Ready にし、`render_cleaned_page_preview` 相当のキャッシュ参照がヒットして PNG が返ることを確認する（フォールバック側を呼ばないことをカウンタ/構造で確認）。

### 統合テスト
- `tests/speculative.rs` で OCR 付きで schedule した結果に対し、プレビュー用の検索がヒットし、キャッシュが消費されない（status Ready のまま）ことを確認する。
- 別スレッドで `render_cached_preview` を実行中に `manager.status/schedule` が返ることをチャネル/バリアで検証する（ロック保持中ならタイムアウトする決定的テストにする）。

### 単体テスト
- プレビュー用の指紋計算が OCR オプションの有無で変わらず、CleanOptions/SplitOptions/ファイル mtime 変更では変わることを検証する。
- `render_cached_preview` が 0 ページを拒否する既存テスト（PBI 11）と有効ページで PNG を返す回帰を確認する。

## 実装アプローチ

- **Outside-In**: OCR 有効で Ready なキャッシュ + After プレビュー要求のテストを追加し、現状キャッシュミスになること、ロック保持のテストで別キー操作が停滞することを確認する。
- **Red-Green-Refactor**: プレビュー用キー（OCR を除外した指紋）またはページプレビューキャッシュを導入し、`render_cached_preview` はロック内でバイト列/軽量ハンドルを取得してロック外で描画する。GUI 側を新しい参照 API へ接続する。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: 14 完了後（同じ `speculative.rs` の状態管理修正と直列）。
- 代替設計: `SpeculativeResult` にページごとの描画済み PNG キャッシュを追加する、または `SpeculativeKey` のプレビュー用ダイジェスト計算関数を分ける。どちらでもよいが、OCR オプション変更でキャッシュが無効化されないこと、Clean/Split の指紋変更では無効化されることをテストで固定する。
- 非機能要件: ロック保持中に PDF シリアライズや hayro 描画を行わない。キャッシュ LRU 上限（PBI 13 の修正後）を超えない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "render_cached_preview\|SpeculativeKey::new(&p\|render_cleaned_page_preview" src/speculative.rs src/preview.rs gui/src-tauri/src/main.rs
```

確認済みの事実:
- `gui/src-tauri/src/main.rs:988-991`: `SpeculativeKey::new(&p, &core_opts, None)` で参照するため、投機ジョブが `local_ocr.as_ref()` を含むキーで保存されていると一致しない。
- `src/speculative.rs:653-671`: `render_cached_preview` は `self.lock_inner()` のガードを保持したまま `cached.document.save_to(&mut bytes)` を実行している。
- `src/speculative.rs:659-666` のロック区間でキャッシュの `peek_mut` と全体シリアライズを同時に行っている。
- `gui/src-tauri/src/main.rs` の `schedule_speculative_impl` は `SpeculativeKey::new(&path_buf, &core_opts, local_ocr.as_ref())` を使う。

### 実装手順

1. `tests/speculative.rs` に OCR オプション付きの投機結果を Ready にし、After プレビュー参照がヒットしない現状を確認するテストを追加する。
2. プレビュー用指紋（例: `preview_digest = compute_options_digest` から OCR 部分を除いたもの＋ファイルメタデータ）を定義し、`render_cached_preview` / GUI 側の参照を新しい指紋に切り替える。必要ならキャッシュにプレビュー用キーでも引ける補助 API を追加する。
3. `render_cached_preview` で重いシリアライズ/描画をロック外で行うように変更する（例: 必要な Document のクローン/シリアライズを短いロック区間で取り出す、または呼び出し側でロック外描画）。並行呼び出しテストを追加する。
4. GUI バックエンドテストを更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- OCR オプションを単純に無視するだけなら、OCR の engine/model 変更で保存結果に影響する場合（投機結果に OCR を含む）は正しくキーを分ける必要がある。プレビュー用途では分割・清書画像が同じなら再利用してよいが、実行時の保存では従来どおり OCR 付きキーで照合すること。
- キャッシュ参照で `Document` をロック外へ clone するコストが大きすぎる場合は、シリアライズ済み PDF バイト列をキャッシュに持つ/ページ PNG をキャッシュする方式を選ぶ。
- `render_cached_preview` がキャッシュを take しないこと（Ready のまま残る）を既存テストと同様に確認する。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`）
