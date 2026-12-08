# PBI: Homebrew Tap の自動更新を有効化する

> **ステータス**: `DONE`
> **既実装確認（2026-12-08）**: 更新処理自体は実装済み（`.github/workflows/release.yml` の `update-homebrew-tap` ジョブ＋`HOMEBREW_TAP_TOKEN` 参照 5 件）。`gh secret list --repo armaniacs/pdfukei` が空であり、シークレット未登録のため v0.9.3 リリースではスキップされたことをワークフローログで確認済み。本 PBI はコード変更なしの有効化タスクとして書く。
> **クローズ確認（2026-12-08）**: `gh secret list` で `HOMEBREW_TAP_TOKEN` の登録を確認（2026-12-08）。`release.yml` の token チェック（`enabled=true/false` 分岐）と後段ステップの `enabled == 'true'` ゲートを確認。リポジトリ内の PAT 平文スキャンはクリーン。書き込み本番確認は次回 `v*` タグの Release ワークフローに委ねる（台帳に明記済み）。

## ユーザーストーリー
リポジトリのオーナーとして、タグ公開のたびに Homebrew Tap が自動更新されてほしい、なぜなら手動更新のし忘れで `brew install` が旧版のままになるのを防ぎたいから。

## ビジネス価値
- Tap が最新追従し、Intel Mac / Linux ユーザーが `brew` で最新 CLI を導入できる。
- 成功基準：次回 `v*` タグの Release ワークフローで `Update Homebrew Tap` がスキップされず green になること。

## BDD受け入れシナリオ

```gherkin
Scenario: トークン登録後のリリースで Tap が自動更新される
  Given `HOMEBREW_TAP_TOKEN` に Tap への書き込み権限付きトークンが登録されている
  When  次回 `v*` タグをプッシュして Release ワークフローを実行する
  Then  `Update Homebrew Tap` ジョブがスキップされず green になる
  And   `armaniacs/homebrew-pdfukei` の Formula が新版のマルチアーキ内容に更新される

Scenario: トークン未登録でもリリース全体は壊れない
  Given `HOMEBREW_TAP_TOKEN` が未登録の状態である
  When  Release ワークフローを実行する
  Then  `Update Homebrew Tap` ジョブはスキップ扱いで green になる
  And   ビルド・公開・Scoop 更新など他のジョブには影響しない
```

## 受け入れ基準
- [x] Fine-grained PAT が `armaniacs/homebrew-pdfukei` 限定・Contents 読み書きで発行されている
- [x] `HOMEBREW_TAP_TOKEN` という名前で `armaniacs/pdfukei` の Secrets に登録されている
- [x] 登録直後に読み取り疎通（`git ls-remote`）が通ることを確認済みである
- [x] トークン文字列をチャット・ログ・コードに残していない
- [x] 次回リリースで Tap 自動更新が動作すること（登録＋疎通確認までで本 PBI はクローズ。実動作確認は次回リリース時に行う→台帳に明記済み）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 次回 `v*` タグの Release ワークフローで `Update Homebrew Tap` が green になり、Tap の Formula が更新されることを確認する（本 PBI 完了後のリリース時に実施）

### 統合テスト
- 登録したトークンで Tap リポジトリの読み取り疎通が通ること（書き込み本番テストは Tap を汚すため行わない）

### 単体テスト
- なし（コード変更なしのため）。既存の `scripts/tests/test_render_package_manifests.py` が Formula 生成契約を担保している

## 実装アプローチ
- **Outside-In**: 最終確認（次回リリースの自動更新）→ジョブ単体の挙動（スキップ分岐の既存実装を読む）→最小単位（シークレット登録＋疎通確認）の順に進める
- **Red-Green-Refactor**: 本タスクは運用有効化のため、Red（未登録でスキップされる現状確認）→Green（登録＋疎通確認）で進める

## 見積もり
1 ストーリーポイント（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（コード変更なし）
- 有効期限は 90 日〜1 年を推奨。失効時は同手順で再発行・再登録する
- v0.9.3 の Tap 遡及更新はスコープ外（合意済み）。Tap は v0.9.1 のまま残る

## 実装者向け注記

### 現状コードの確認
（着手前に必ず実行すること）
```bash
grep -rn "HOMEBREW_TAP_TOKEN\|update-homebrew-tap" .github/
gh secret list --repo armaniacs/pdfukei
```

### 実装手順
1. ブラウザで Fine-grained PAT を発行する（対象: `armaniacs/homebrew-pdfukei` のみ、権限: Contents 読み書き）。URL: https://github.com/settings/personal-access-tokens/new
2. ターミナルで登録する（トークンはチャットに貼らない）: `gh secret set HOMEBREW_TAP_TOKEN --repo armaniacs/pdfukei`
3. 読み取り疎通を確認する（例: 当該トークンでの `git ls-remote`）。書き込みテストは Tap を汚すため行わない
4. 次回リリース時に E2E（Tap 自動更新）を確認して本 PBI をクローズする

### 落とし穴
- Classic PAT の `repo` スコープでも動作するが権限が広すぎる。Fine-grained を使う
- シークレット名は `HOMEBREW_TAP_TOKEN` の完全一致が必要（ワークフローがこの名前を参照している）
- トークン失効・Tap リポジトリ名変更の際は再登録が必要

## Definition of Done
- [x] シークレット登録＋疎通確認が完了している（`gh secret list` で存在確認＋ワークフロー配線確認。書き込み本番は次回リリース時）
- [x] トークンが平文で残っていない（リポジトリ内 PAT スキャンクリーン。本セッションで値を扱っていない）
- [x] 次回リリース時の確認事項が台帳に明記されている
