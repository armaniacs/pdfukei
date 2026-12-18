# PBI: GUI バッチ処理で上書きガード・AI 提案失敗時に投機キャッシュを消費しないよう修正する

優先度: 順位13 / RICE 4.5（Reach 5 × Impact 1 × Conf 0.9 / Effort 1）
依存: 15 完了後（GUI `main.rs` を共有）

## ユーザーストーリー

GUI でバッチ分割を実行する利用者として、既存ファイル上書きガードで止まった場合や AI メタデータ提案が失敗した場合でも、投機実行で先読みした重い分割・清書結果を無駄にせず、設定を直して再実行したときにキャッシュから再利用してほしい。なぜなら現在の `process_single_file` は `ensure_writable_output` や AI 提案より前に `speculative.take_or_join` でキャッシュを消費してしまうため、その後の失敗でエラーを返した時点で計算済み結果が失われ、再試行時に最初から計算し直しになるから。

## ビジネス価値

- 上書き確認や一時的な AI 通信失敗からの再試行時に、投機先読みの結果が保持され待ち時間を削減できる。
- 失敗した実行でキャッシュを無駄に捨てず、投機実行の価値を保つ。
- 測定方法: 投機キャッシュ Ready の状態で出力先に既存ファイルがあり `force=false` で失敗させた後、キャッシュが Ready のまま残り、`force=true` の再実行で再計算なしに同じ結果が使われること。

## BDD受け入れシナリオ

```gherkin
Scenario: 上書きガードで失敗しても投機キャッシュが残り再試行で再利用される
  Given 投機キャッシュに Ready な分割・清書結果があり、出力先には既存ファイルが存在する
  When  force=false でバッチ実行し上書きガードで失敗する
  Then  エラーが返るが投機キャッシュのエントリは Ready のまま消費されない
  And    続けて force=true で再実行すると再計算せずキャッシュ結果から保存される

Scenario: AI メタデータ提案の失敗後も分割・清書キャッシュが利用できる
  Given 投機キャッシュに Ready な結果があり、OpenAI 互換プロバイダ等の AI 提案が失敗する設定である
  When  バッチ実行して AI 提案段階で失敗する
  Then  エラーが返るが分割・清書の結果はキャッシュまたは復元可能な状態に保持される
  And    次の実行で同じ分割・清書を再計算しない

Scenario: 正常な実行では従来どおりキャッシュを 1 回だけ消費する
  Given 投機キャッシュに Ready な結果があり、出力先が書き込み可能である
  When  バッチ実行が成功する
  Then  キャッシュは 1 回消費され、同じ結果を 2 回目の実行で使い回さず通常実行になる
```

## 受け入れ基準

- [ ] `gui/src-tauri/src/main.rs` の `process_single_file` が、`ensure_writable_output` 等の失敗し得る事前検証（および可能なら AI 提案段階）より前に投機キャッシュを消費しないよう、`take_or_join` の呼び出し位置または結果返却・復元フローを変更する
- [ ] 上書きガード失敗・AI 提案失敗のどちらでも投機キャッシュが失われず、再試行時に再利用される（またはエラー時に結果を manager へ戻す）
- [ ] 正常成功時は結果を 1 回だけ消費し、既存のプロセス保存契約（`save_document`・原子的保存・上書きガード順序）を維持する
- [ ] 上書きガード失敗後のキャッシュ再利用、AI 失敗後の再利用、正常消費のテストを GUI バックエンドまたは `SpeculativeManager` の結合テストで固定する
- [ ] 既存の GUI バックエンドテスト・投機テストがパスし、`RUSTC_WRAPPER="" make ci` が全通する
- [ ] `CHANGELOG.md` に修正を記載する

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- GUI バックエンドの `process_batch` は AppHandle 依存のため、`process_single_file` の検証可能な部分（キャッシュ取得・事前検証順序）を純粋ヘルパーへ分離してテストする。可能なら Tauri テストランタイムなしの単体/統合テストで上書きガード失敗→再試行フローを検証する。

### 統合テスト
- `SpeculativeManager` に Ready エントリを入れ、`process_single_file` 相当の事前検証失敗（既存出力ファイル・`force=false`）を発生させた後に `status` が `Ready` のままであること、続く `force=true` で `take_or_join` が同じ結果を返すことを検証する。
- AI 提案失敗を模したエラー経路でも同様にキャッシュが残ることを検証する。

### 単体テスト
- 事前検証とキャッシュ取得の順序を固定するヘルパー単体テスト（`validate_before_consume` 相当）で、検証エラー時にキャッシュが消費されないことを確認する。

## 実装アプローチ

- **Outside-In**: 既存出力がある状態で失敗→再試行するテストを先に追加し、現状キャッシュが消費されて再計算になることを確認する。
- **Red-Green-Refactor**: 出力パス検証（`ensure_writable_output`）をキャッシュ取得前へ移動し、AI 提案失敗時は結果を保持/復元できるよう `SpeculativeManager` に返却 API を検討する。正常時の二重消費防止テストを追加する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: 15 完了後（GUI `main.rs` と投機プレビュー修正の共有があるため直列）。
- 注意: `split_pdf_bytes` の結果は AI メタデータ提案のページテキスト収集にも使われるため、単純に「先に検証してから split」へ変えると AI 提案の入力が変わる可能性がある。事前検証は `resolve_batch_output_path` / `ensure_writable_output` で行い、AI 失敗時は manager へ結果を返却（または再挿入）する設計を検討する。
- 上書きガードの既存エラーメッセージ・日本語表示テストを壊さない。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "fn process_single_file\|speculative.take_or_join\|ensure_writable_output\|suggest_for_request\|save_document" gui/src-tauri/src/main.rs | head -30
```

確認済みの事実:
- `gui/src-tauri/src/main.rs:1333-1348`: `process_single_file` は関数冒頭で `SpeculativeKey::new(...).and_then(|key| speculative.take_or_join(&key))` を実行し、成功結果をローカル変数へ移す。
- 同関数内の `ensure_writable_output` はその後（出力パス確定後）にあり、`suggest_for_request`（AI 提案）もキャッシュ消費後に実行される。
- キャッシュは `take_or_join` で `cache.take` されるため、後続が `Err` を返しても結果はローカル変数と共に破棄される。

### 実装手順

1. 出力先に既存ファイルがある状態で `force=false` 実行→`force=true` 再実行するテスト（または純粋ヘルパー経由）を追加し、現状再計算になることを確認する。
2. `process_single_file` の検証順序を見直し、`ensure_writable_output` をキャッシュ消費前に実行できるよう整理する。AI 提案失敗時は、取得した結果を `SpeculativeManager` へ戻す API（例: `put_back_cached` またはキャッシュに再挿入）で保持するか、AI 提案の前に消費しない設計にする。
3. 正常成功時は 1 回だけ消費し、再実行で再利用されない契約をテストする。
4. `CHANGELOG.md` を更新し、`RUSTC_WRAPPER="" make ci` を通す。

### 落とし穴

- AI 提案は分割後ドキュメントのテキスト抽出を入力にするため、提案をキャッシュ取得より前に実行すると入力が変わる。検証（上書きガード）と AI 提案の順序・依存関係を壊さないこと。
- キャッシュへ結果を戻す際は LRU 上限（最大 2 件/256MB）を尊重し、戻した結果が別ファイルのキャッシュを不当に追い出さないよう `insert` を使う。
- エラー返却後に doc を再保存しない（出力先にファイルを残さない）契約を維持する。

## Definition of Done

- [ ] 全BDDシナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `RUSTC_WRAPPER="" make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了（グリーン後）
- [ ] ドキュメント更新済み（`CHANGELOG.md`）
