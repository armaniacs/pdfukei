# PBI: AI フォールバックとヒューリスティック補正の重複を整理する

ステータス: READY

優先度: 順位9 / RICE 4.0（Reach 4 × Impact 1 × Conf 1.0 / Effort 1）
依存: 02 完了後（`src/ai/mod.rs` を共有）

## ユーザーストーリー

保守担当として、`auto` プロバイダのフォールバック処理とヒューリスティック補正の適用ロジックを 1 箇所にまとめたい、なぜなら現在は同じ `heuristic.suggest(...).expect(...)` が 2 回書かれ、補正の適用も複数経路に重複しているから。

## ビジネス価値

- フォールバック理由（`apple_failed` / `apple_unavailable`）の生成とヒューリスティック補正の適用漏れを防ぐ。
- `ai/mod.rs` の分岐が読みやすくなり、新しいプロバイダ追加時の変更点が明確になる。
- 測定方法: 既存のフォールバック・カテゴリ正規化・補正テストがすべて通り、重複コードがなくなること。

## BDD受け入れシナリオ

```gherkin
Scenario: Apple Intelligence が失敗したときのフォールバックが従来どおり動く
  Given Apple バックエンドがエラーを返す
  When  auto プロバイダでメタデータを提案する
  Then  heuristic の結果が返り、fallback_reason に "apple_failed" が入る

Scenario: Apple Intelligence が使えない環境でも同じ契約を保つ
  Given Apple バックエンドが利用不可（None）である
  When  auto プロバイダでメタデータを提案する
  Then  heuristic の結果が返り、fallback_reason に "apple_unavailable" が入る
  And   provider_used は "heuristic" である

Scenario: ヒューリスティック補正が OpenAI 互換・Apple の両経路で一貫して適用される
  Given heuristic_refine が true である
  When  Apple または OpenAI 互換の提案結果を処理する
  Then  refine_with_heuristic が同じ条件で適用される
```

## 受け入れ基準

- [ ] `suggest_with_fallback` の `None` 側・`Some(Err)` 側で重複しているヒューリスティック呼び出しと `expect` を共通ヘルパー（またはローカル関数）にまとめる
- [ ] `suggest_for_request` と `suggest_for_provider_with_options` で重複している `refine_with_heuristic` 適用条件を 1 箇所に寄せる
- [ ] 既存の `auto_uses_apple_when_it_succeeds` / `auto_falls_back_with_reason_when_apple_fails` / `auto_falls_back_with_reason_when_apple_missing` テストが通る
- [ ] `heuristic_refine` の有無による挙動のテストを必要に応じて追加する
- [ ] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 既存の CLI/GUI の `--suggest-metadata` / AI 提案テストを回帰として通す。

### 統合テスト
- `suggest_for_request` 経由で `Heuristic` / `OpenAiCompat`（設定不足エラー） / `Auto` の分岐を確認する既存テストを維持する。

### 単体テスト
- `suggest_with_fallback` の正常・失敗・未提供の 3 ケース。
- `suggest_for_provider_with_options` の `heuristic_refine: true/false` の差を固定するテストがあれば維持・追加する。

## 実装アプローチ

- Outside-In: 既存テストを先に全 green で確認して契約を固定する。
- Red-Green-Refactor: 振る舞いを変えない純粋なリファクタとして重複を抽出し、テストが green のままであることを確認する。

## 見積もり

1 SP

## 技術的考慮事項

- 依存関係: なし。
- `HeuristicAdvisor` は infallible を前提に `expect` している。抽出する共通関数でもその契約をコメントで明示する。
- `suggest_for_request` の OpenAI 互換分岐は `request.heuristic_refine` を直接見て `refine_with_heuristic` を呼んでいる。非 OpenAI 分岐は `suggest_for_provider_with_options` が同様に補正している。関数の引数・戻り値は変えずに内部だけ整理する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "suggest_with_fallback|refine_with_heuristic|heuristic advisor is infallible" src/ai/mod.rs
sed -n '100,210p' src/ai/mod.rs
sed -n '278,320p' src/ai/mod.rs
```

確認時点の実装:
- `src/ai/mod.rs:298-315` で `heuristic.suggest(context).expect("heuristic advisor is infallible")` が 2 回出現。
- `src/ai/mod.rs:134-138`（OpenAI 分岐）と `199-203`（非 OpenAI 分岐）で `refine_with_heuristic` の適用条件が重複。

### 実装手順

1. 既存テストを実行し green を確認する。
2. `suggest_with_fallback` 内に `fn heuristic_fallback(reason: String) -> MetadataSuggestion` のようなヘルパーを作り、2 箇所から呼ぶ。
3. 補正適用を共通ヘルパー（例: `apply_heuristic_refine(suggestion, context, heuristic_refine) -> MetadataSuggestion`）へ寄せ、OpenAI 分岐と `suggest_for_provider_with_options` の両方から使う。動作上も安全なら OpenAI 分岐を `suggest_for_provider_with_options` に委譲できるか検討する（ただし OpenAI 相当は設定不足エラーを返す現行契約を維持する）。
4. `cargo test`、`make ci` を実行する。

### 落とし穴

- `fallback_reason` の文字列形式は GUI/CLI のテストや利用者に見える可能性があるため変えない。
- `provider_used` の上書きタイミング（`advisor.provider_name()` の設定）を変えない。
- 02 と同じファイルを触るため、02 完了後に着手する。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [ ] `make ci` が通る
- [ ] コードレビュー完了
- [ ] リファクタリング完了
- [ ] ドキュメント更新済み（必要な場合）
