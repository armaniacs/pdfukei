# PBI: CI ワークフローに最小限の GITHUB_TOKEN 権限を設定する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド 2・順位 7・Python 20 passed、PyYAML 構文確認済み）

## ユーザーストーリー
リポジトリ保守担当として、CI の GITHUB_TOKEN が既定権限で広がらず最小権限に明示され、Code Scanning の警告を解消してほしい、なぜなら `.github/workflows/ci.yml` には `permissions` がなく、リポジトリ設定が変わると過剰権限になり得るから

## 優先度
- 順位: 7 / 10。RICE 3.00（Reach=3 / Impact=1 / Confidence=1.00 / Effort=1.0）
- 依存: なし
- 対象: `.github/workflows/ci.yml`（必要なら permission ガードテスト）

## 背景（レビュー実測）
GitHub Code Scanning の未解決アラート3件はすべて `actions/missing-workflow-permissions`（severity: warning / security_severity_level: medium）:

- alert #1: `.github/workflows/ci.yml:14-39`（`check-core-linux` ジョブ）
- alert #2: `.github/workflows/ci.yml:40-60`（`check-workspace-macos` ジョブ）
- alert #8: `.github/workflows/ci.yml:61-73`（`check-workspace-windows` ジョブ）

`ci.yml` は `permissions:` を一切持たない。`release.yml` には既に `permissions:` があり、CI 側だけ方針が未適用。各ジョブは checkout / toolchain / nextest / rust-cache / cargo check・test のみで、書き込み権限を必要としない。

## BDD シナリオ
1. Given `.github/workflows/ci.yml`、When GitHub Actions が解析する、Then ワークフローの GITHUB_TOKEN 権限は `contents: read` に限定され、3 ジョブすべてに継承される。
2. Given CI の各ジョブ、When checkout・rust-toolchain・nextest・rust-cache・cargo fmt/clippy/test を実行する、Then 従来どおり成功する（権限不足による失敗がない）。
3. Given 将来 `permissions` が削除された変更、When リポジトリの検証を実行する、Then ガードテストが失敗して Code Scanning 回帰を防ぐ。

## 受け入れ基準
- [x] `.github/workflows/ci.yml` のワークフローまたは各ジョブに最小権限 `permissions`（`contents: read`）が明示され、Code Scanning アラート #1/#2/#8 の条件を満たす
- [x] 既存ジョブの名前・トリガー・手順は変更しない（`release.yml` は既存権限を維持）
- [x] `permissions` 欠落を検出する軽量なガードテストを既存テスト群へ追加する（ネットワーク不要・既存 `make check` / `make test` で実行）
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- 既存のガードテスト（`tests/guards/` または `scripts/tests/`）に `ci.yml` を読み取り、ルート/ジョブの `permissions` に `contents: read` 以上が明記され、`write-all` や過剰な `write` が無いことを検証するテストを追加
- 変更後の workflow YAML をローカルで構文確認（`python3` 等）し、`make ci` を実行

## 実装アプローチ
- `ci.yml` の `on:` / `env:` 付近にルート `permissions: contents: read` を追加（CodeQL の推奨最小構成）。必要ならジョブ単位のコメントで理由を明記
- ガードテストは UTF-8 改行非依存で比較

## 見積もり
- SP: 1
- Definition of Done:
  - [x] 受け入れ基準を満たし、テストが追加されている
  - [x] `RUSTC_WRAPPER="" make ci` が全緑
  - [x] 完了後 `pbi/archive/` へアーカイブし台帳を更新
